//! What the app does with its torrents. `AppState` is here, and each thing it does has a file.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::Context;
use librqbit::dht::Id20;
use librqbit::{
    DhtSessionConfig, ListOnlyResponse, ListenerOptions, ManagedTorrent, Session, SessionOptions,
};
use serde::Serialize;
use tauri::async_runtime;

use crate::adapters::db::Db;
use crate::adapters::discard;
use crate::adapters::relocation::{Copy, Relocation, Rename};
use crate::adapters::resume;
use crate::domain::automation::Batch;
use crate::domain::file_kind::FileKind;
use crate::domain::queue::Queue;
use crate::domain::settings::TorrentSettings;

mod adding;
mod arranging;
mod asking;
mod files;
mod listing;
mod loading;
mod moving;
mod options;
mod preferences;
mod removing;
mod searching;
#[cfg(test)]
pub(crate) mod test_support;

const LISTEN_PORTS: Range<u16> = 4240..4260;

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum TorrentState {
    Checking,
    Downloading,
    Seeding,
    /// Waiting for the schedule to let it run.
    Scheduled,
    /// Waiting for the downloads above it.
    Queued,
    Paused,
    /// Waiting for another peer to send the list of files of a magnet link.
    Searching,
    /// Waiting for the user to choose what to do with the files that are already there.
    Asking,
    /// Its files are being copied to another disk.
    Moving,
    Error,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TorrentView {
    info_hash: String,
    name: String,
    kind: FileKind,
    state: TorrentState,
    /// `None` until the files of a magnet link are known.
    total_bytes: Option<u64>,
    progress_bytes: u64,
    download_speed: u64,
    upload_speed: u64,
    peers: u32,
    eta: Option<String>,
    error: Option<String>,
}

#[derive(Serialize)]
struct TorrentFile {
    id: usize,
    path: PathBuf,
    bytes: u64,
}

#[derive(Serialize)]
pub struct TorrentOptions {
    settings: TorrentSettings,
    /// The one that was chosen for the torrent.
    folder: PathBuf,
    files: Vec<TorrentFile>,
}

/// The folder that was chosen for a torrent is not there, which happens when its disk is not
/// connected.
#[derive(Debug)]
struct MissingFolder(PathBuf);

impl fmt::Display for MissingFolder {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        write!(
            formatter,
            "the folder {} is not there, connect its disk to continue",
            self.0.display()
        )
    }
}

impl std::error::Error for MissingFolder {}

/// Some files of a torrent are already in its folder, where it would overwrite them.
#[derive(Debug)]
struct ExistingFiles {
    folder: PathBuf,
    first: PathBuf,
    count: usize,
}

impl fmt::Display for ExistingFiles {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        let folder = self.folder.display();
        let first = self.first.display();
        match self.count {
            1 => write!(formatter, "{first} is already in {folder}"),
            count => write!(
                formatter,
                "{count} of its files are already in {folder}, such as {first}"
            ),
        }
    }
}

impl std::error::Error for ExistingFiles {}

/// Why a torrent of the list is not in the session.
struct Unloaded {
    reason: String,
    /// The torrent is loaded again when this folder is back.
    missing_folder: Option<PathBuf>,
    /// Whether the user has to choose what to do with the files that are already there.
    asking: bool,
    copying: Option<Arc<Copying>>,
}

impl From<&anyhow::Error> for Unloaded {
    fn from(error: &anyhow::Error) -> Self {
        let missing = error.downcast_ref::<MissingFolder>();
        Self {
            reason: format!("{error:#}"),
            missing_folder: missing.map(|MissingFolder(folder)| folder.clone()),
            asking: error.is::<ExistingFiles>(),
            copying: None,
        }
    }
}

/// The files of a torrent that are being copied to another disk.
struct Copying {
    kind: FileKind,
    /// The old ones and the copies.
    files: Vec<PathBuf>,
    done: AtomicU64,
    total: u64,
}

/// How to load a torrent.
#[derive(Default)]
struct Start {
    paused: bool,
    /// Whether the user accepted that the files which are already there are overwritten.
    reuse: bool,
    /// The peers that are already known.
    peers: Vec<SocketAddr>,
}

type Search = async_runtime::JoinHandle<anyhow::Result<ListOnlyResponse>>;

pub struct AppState {
    session: Arc<Session>,
    /// Where the session looks for the pieces of its torrents.
    session_folder: PathBuf,
    /// The Downloads folder of the system, which the session uses by default.
    default_folder: PathBuf,
    db: Db,
    unloaded: Mutex<HashMap<String, Unloaded>>,
    /// The magnet links whose files are being looked for, by info hash.
    searches: Mutex<HashMap<String, Search>>,
    /// Gets rid of a file or folder the user does not want.
    discard: fn(&Path) -> anyhow::Result<()>,
    rename: Rename,
    copy: Copy,
    /// A link that was clicked in another app, until the UI takes it.
    opened_link: Mutex<Option<String>>,
    /// Held while torrents are added, paused, resumed, moved, reloaded or removed, so that `tick`
    /// never sees one halfway.
    changing: async_runtime::Mutex<()>,
    /// Held to read while the files of a torrent go to another folder, which releases `changing`
    /// while it copies them.
    relocating: async_runtime::RwLock<()>,
    /// Stops the copies.
    closing: Arc<AtomicBool>,
    queue: Mutex<Queue>,
    batch: Mutex<Batch>,
    failure: Mutex<Option<String>>,
}

fn first_free_port(mut ports: Range<u16>) -> Option<u16> {
    ports.find(|&port| TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).is_ok())
}

impl AppState {
    pub async fn new(db_path: &Path, download_dir: PathBuf) -> anyhow::Result<Self> {
        let db = Db::open(db_path)?;
        let port = first_free_port(LISTEN_PORTS)
            .with_context(|| format!("no free TCP port in {LISTEN_PORTS:?}"))?;
        let session_folder = db_path.with_file_name("session");
        let session = Session::new_with_opts(
            download_dir.clone(),
            SessionOptions {
                dht: Some(DhtSessionConfig {
                    persistence: None,
                    ..Default::default()
                }),
                listen: Some(ListenerOptions {
                    listen_addr: (Ipv4Addr::UNSPECIFIED, port).into(),
                    enable_upnp_port_forwarding: true,
                    ..Default::default()
                }),
                ..resume::session_options(&session_folder)?
            },
        )
        .await
        .context("starting the torrent session")?;

        let state = Self {
            session,
            session_folder,
            default_folder: download_dir,
            db,
            unloaded: Mutex::default(),
            searches: Mutex::default(),
            discard: discard::move_to_trash,
            rename: |from, to| fs::rename(from, to),
            copy: Relocation::copy,
            opened_link: Mutex::default(),
            changing: async_runtime::Mutex::default(),
            relocating: async_runtime::RwLock::default(),
            closing: Arc::default(),
            queue: Mutex::default(),
            batch: Mutex::default(),
            failure: Mutex::default(),
        };
        // Each search asks many peers at a time, and macOS only lets an app open 256 files and sockets.
        if let Err(error) = librqbit::try_increase_nofile_limit() {
            state.report(error.context("raising the limit of open files"));
        }
        state.load_stored().await?;
        Ok(state)
    }

    /// Loads the torrents of the list, except the magnet links whose files are not known yet.
    async fn load_stored(&self) -> anyhow::Result<()> {
        for stored in self.db.list()? {
            if stored.link.is_some() {
                continue;
            }
            let start = Start {
                paused: stored.paused,
                ..Default::default()
            };
            // The list shows the reason next to a torrent that fails.
            let _ = self.load(&stored.info_hash, start).await;
        }
        Ok(())
    }

    /// Shows an error of something the user did not start.
    pub fn report(&self, error: anyhow::Error) {
        *self.failure() = Some(to_message(error));
    }

    fn unloaded(&self) -> MutexGuard<'_, HashMap<String, Unloaded>> {
        self.unloaded.lock().expect("unloaded mutex poisoned")
    }

    fn searches(&self) -> MutexGuard<'_, HashMap<String, Search>> {
        self.searches.lock().expect("searches mutex poisoned")
    }

    fn opened_link(&self) -> MutexGuard<'_, Option<String>> {
        self.opened_link.lock().expect("link mutex poisoned")
    }

    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().expect("queue mutex poisoned")
    }

    fn batch(&self) -> MutexGuard<'_, Batch> {
        self.batch.lock().expect("batch mutex poisoned")
    }

    fn failure(&self) -> MutexGuard<'_, Option<String>> {
        self.failure.lock().expect("failure mutex poisoned")
    }

    fn copying(&self, info_hash: &str) -> Option<Arc<Copying>> {
        self.unloaded().get(info_hash)?.copying.clone()
    }

    /// Saves the progress of every torrent before the app ends. Nothing can change them afterwards.
    pub async fn close(&self) {
        self.closing.store(true, Ordering::Relaxed);
        // The app does not wait long, and undoing a copy can take more than that.
        let changing = self.changing.lock().await;
        self.stop_all().await;
        drop(changing);
        let relocating = self.relocating.write().await;
        let changing = self.changing.lock().await;
        self.stop_all().await;
        std::mem::forget((relocating, changing));
    }

    async fn stop_all(&self) {
        for handle in self.handles() {
            // Nobody can read the error, and its files are only checked again.
            let _ = self.stop(&handle, &handle.stats()).await;
        }
    }

    fn handles(&self) -> Vec<Arc<ManagedTorrent>> {
        self.session
            .with_torrents(|torrents| torrents.map(|(_, handle)| handle.clone()).collect())
    }

    fn loaded_handle(&self, info_hash: &str) -> anyhow::Result<Arc<ManagedTorrent>> {
        self.handle(info_hash)?
            .with_context(|| format!("torrent {info_hash} is not loaded"))
    }

    fn handle(&self, info_hash: &str) -> anyhow::Result<Option<Arc<ManagedTorrent>>> {
        let id =
            Id20::from_str(info_hash).with_context(|| format!("invalid info hash {info_hash}"))?;
        Ok(self.session.get(id.into()))
    }
}

pub fn to_message(error: anyhow::Error) -> String {
    format!("{error:#}")
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::torrents::test_support::{change_unnoticed, offline_state, restart, Show, PIECE};

    #[test]
    fn skips_ports_that_are_in_use() {
        let taken = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let port = taken.local_addr().unwrap().port();

        assert_eq!(first_free_port(port..port + 1), None);
        drop(taken);
        // A program that another test launches can hold the port for a moment.
        let deadline = Instant::now() + Duration::from_secs(1);
        let mut free = first_free_port(port..port + 1);
        while free.is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            free = first_free_port(port..port + 1);
        }
        assert_eq!(free, Some(port));
    }

    #[test]
    fn saves_the_progress_of_a_download_when_the_app_ends() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("close").await;
            let Show {
                state, info_hash, ..
            } = &show;
            let missing = show.dir.join("show/1.mkv");
            std::fs::write(&missing, vec![0; PIECE as usize]).unwrap();
            restart(state, info_hash).await;
            assert_eq!(state.db.resume(info_hash).unwrap(), None);

            state.close().await;

            change_unnoticed(&show.dir.join("show/2.mkv"));
            restart(state, info_hash).await;
            assert_eq!(show.view().progress_bytes, 2 * u64::from(PIECE));
        });
    }

    #[test]
    fn reports_a_background_failure_once() {
        tauri::async_runtime::block_on(async {
            let state = offline_state(&std::env::temp_dir()).await;
            state.report(anyhow::anyhow!("no permission").context("shutting down"));

            let failure = || state.automation_status(Instant::now()).unwrap().failure;
            assert_eq!(failure().as_deref(), Some("shutting down: no permission"));
            assert_eq!(failure(), None);
        });
    }
}
