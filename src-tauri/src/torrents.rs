use std::collections::hash_map::{Entry, HashMap};
use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context};
use librqbit::dht::Id20;
use librqbit::storage::StorageFactoryExt;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, Api, DhtSessionConfig, FileInfos,
    ListOnlyResponse, ListenerOptions, Magnet, ManagedTorrent, Session, SessionOptions,
    TorrentStats, TorrentStatsState,
};
use serde::Serialize;
use tauri::async_runtime;

use crate::automation::{AppSettings, AutomationStatus, Batch, Progress, Slot, Step};
use crate::db::{Db, StoredTorrent};
use crate::discard;
use crate::file_kind::FileKind;
use crate::queue::{Activity, Queue};
use crate::relocation::{Copy, Relocation, Rename};
use crate::resume::{self, Resume, Stamp};
use crate::settings::TorrentSettings;
use crate::storage::{self, Factory, Files};

const LISTEN_PORTS: Range<u16> = 4240..4260;
const MAX_TORRENT_FILE_BYTES: u64 = 10 * 1024 * 1024;
const LINK_TIMEOUT: Duration = Duration::from_secs(60);
/// librqbit asks each peer it finds only once, so a search starts again to ask those that were busy.
const SEARCH_ROUND: Duration = Duration::from_secs(5 * 60);
/// Long enough for a torrent that was just loaded again and whose files have not changed, unless it
/// waits for others: librqbit checks three at a time.
const CHECK_TIMEOUT: Duration = Duration::from_secs(5);
const ALREADY_ADDED: &str = "this torrent is already in the list";
// librqbit reports speeds in MiB/s.
const BYTES_PER_MEBIBYTE: f64 = 1024.0 * 1024.0;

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

impl TorrentView {
    fn new(
        stored: StoredTorrent,
        kind: FileKind,
        stats: Result<TorrentStats, (TorrentState, Option<String>)>,
        settings: &AppSettings,
        slot: Slot,
    ) -> Self {
        let (state, total_bytes, progress_bytes, error, live) = match stats {
            Ok(stats) => (
                torrent_state(&stats, stored.paused, settings.allows(slot, stats.finished)),
                stats.total_bytes,
                stats.progress_bytes,
                stats.error,
                stats.live,
            ),
            Err((state, reason)) => (state, stored.total_bytes, 0, reason, None),
        };
        let live = live.as_ref();
        Self {
            info_hash: stored.info_hash,
            name: stored.name,
            kind,
            state,
            total_bytes: stored.link.is_none().then_some(total_bytes),
            progress_bytes,
            download_speed: live.map_or(0, |live| bytes_per_second(live.download_speed.mbps)),
            upload_speed: live.map_or(0, |live| bytes_per_second(live.upload_speed.mbps)),
            peers: live.map_or(0, |live| live.snapshot.peer_stats.live),
            eta: live
                .and_then(|live| live.time_remaining.as_ref())
                .map(ToString::to_string),
            error,
        }
    }
}

fn torrent_state(stats: &TorrentStats, paused_by_user: bool, scheduled_now: bool) -> TorrentState {
    match stats.state {
        TorrentStatsState::Initializing { .. } => TorrentState::Checking,
        TorrentStatsState::Paused if paused_by_user => TorrentState::Paused,
        TorrentStatsState::Paused if scheduled_now => TorrentState::Queued,
        TorrentStatsState::Paused => TorrentState::Scheduled,
        TorrentStatsState::Live if stats.finished => TorrentState::Seeding,
        TorrentStatsState::Live => TorrentState::Downloading,
        TorrentStatsState::Error => TorrentState::Error,
    }
}

/// `None` when the queue has nothing to decide about the torrent.
fn activity(stats: &TorrentStats) -> Option<Activity> {
    match stats.state {
        TorrentStatsState::Paused => Some(Activity::Waiting),
        TorrentStatsState::Live => {
            let live = stats.live.as_ref();
            let receiving = live.is_some_and(|live| live.download_speed.mbps > 0.0);
            Some(if receiving {
                Activity::Receiving
            } else {
                Activity::Idle
            })
        }
        TorrentStatsState::Initializing { .. } | TorrentStatsState::Error => None,
    }
}

fn progress(stats: &TorrentStats, paused_by_user: bool) -> Progress {
    match stats.state {
        _ if paused_by_user => Progress::Stopped,
        TorrentStatsState::Error => Progress::Stopped,
        TorrentStatsState::Initializing { .. } => Progress::Checking,
        _ if stats.finished => Progress::Finished,
        _ => Progress::Unfinished,
    }
}

fn file_kind(files: &FileInfos) -> FileKind {
    match files.as_slice() {
        [file] => FileKind::from_file_name(&file.relative_filename),
        _ => FileKind::Folder,
    }
}

fn chosen_folder(handle: &ManagedTorrent) -> anyhow::Result<PathBuf> {
    let file_count = handle.with_metadata(|metadata| metadata.file_infos.len())?;
    chosen_for(handle.output_folder(), file_count)
}

/// The folder that was chosen for a torrent. One with several files has its own inside it.
fn chosen_for(output_folder: &Path, file_count: usize) -> anyhow::Result<PathBuf> {
    if file_count < 2 {
        return Ok(output_folder.to_owned());
    }
    let parent = output_folder.parent();
    Ok(parent.context("the torrent has no folder")?.to_owned())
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

/// What `arrange` found out about the torrents.
struct Arranged {
    progresses: Vec<(String, Progress)>,
    /// Whether there is something to download now.
    downloading: bool,
}

#[derive(Debug, PartialEq)]
pub struct Tick {
    pub step: Step,
    /// Whether going to sleep now would stop a download, or an action that is about to happen.
    pub keep_awake: bool,
}

fn check_folder(folder: &Path) -> anyhow::Result<()> {
    ensure!(
        folder.is_absolute() && folder.is_dir(),
        "the folder {} is not there",
        folder.display()
    );
    Ok(())
}

fn check_existing_files(found: &ListOnlyResponse, folder: &Path) -> anyhow::Result<()> {
    let mut existing = Vec::new();
    for file in found.info.iter_file_details() {
        if file.attrs().padding {
            continue;
        }
        let name = file.filename.to_pathbuf();
        let path = folder.join(&name);
        match path.symlink_metadata() {
            Ok(metadata) => {
                ensure!(!metadata.is_dir(), "{} is a folder", path.display());
                existing.push(name);
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("looking for {}", path.display()));
            }
        }
    }
    let count = existing.len();
    match existing.into_iter().next() {
        Some(first) => bail!(ExistingFiles {
            folder: folder.to_owned(),
            first,
            count,
        }),
        None => Ok(()),
    }
}

fn delete_if_empty(file: &Path) -> anyhow::Result<()> {
    let metadata = file.symlink_metadata();
    if metadata.is_ok_and(|metadata| metadata.is_file() && metadata.len() == 0) {
        fs::remove_file(file).with_context(|| format!("deleting {}", file.display()))?;
    }
    Ok(())
}

fn to_text(folder: &Path) -> anyhow::Result<String> {
    let text = folder.to_str();
    let text = text.with_context(|| format!("{} is not valid UTF-8", folder.display()))?;
    Ok(text.to_owned())
}

/// Gives `read` the files of a torrent, as if only `chosen` were chosen.
fn with_files<T>(
    handle: &ManagedTorrent,
    chosen: Option<&[usize]>,
    read: impl Fn(Files) -> T,
) -> anyhow::Result<T> {
    let info_hash = handle.info_hash().as_string();
    handle.with_metadata(|metadata| {
        read(Files {
            info: &metadata.info,
            info_hash: &info_hash,
            folder: handle.output_folder(),
            chosen,
        })
    })
}

/// The place of each file of a torrent, by its position in it.
fn locations(handle: &ManagedTorrent) -> anyhow::Result<Vec<PathBuf>> {
    with_files(handle, handle.only_files().as_deref(), |files| {
        files.locations()
    })
}

/// `files` without links and spelled as in the disk, to compare them. Those that are not there stay
/// as they are.
fn resolve(files: &[PathBuf]) -> impl Iterator<Item = PathBuf> + '_ {
    let resolve = |file: &PathBuf| file.canonicalize().unwrap_or_else(|_| file.clone());
    files.iter().map(resolve)
}

/// The files of a torrent, relative to `root`, which has to be the folder that was chosen for it.
fn own_files(handle: &ManagedTorrent, root: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let locations = locations(handle)?;
    handle.with_metadata(|metadata| {
        let files = metadata.file_infos.iter().zip(&locations);
        files
            .filter(|(file, _)| !file.attrs.padding)
            .map(|(_, location)| Ok(location.strip_prefix(root)?.to_owned()))
            .collect()
    })?
}

/// Whether the files of a torrent do not change until it is resumed or removed.
fn is_settled(stats: &TorrentStats) -> bool {
    match stats.state {
        TorrentStatsState::Paused => true,
        TorrentStatsState::Live => stats.finished,
        TorrentStatsState::Initializing { .. } | TorrentStatsState::Error => false,
    }
}

fn bytes_per_second(mebibytes_per_second: f64) -> u64 {
    (mebibytes_per_second * BYTES_PER_MEBIBYTE) as u64
}

fn first_free_port(mut ports: Range<u16>) -> Option<u16> {
    ports.find(|&port| TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).is_ok())
}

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

    pub async fn add(&self, path: &str) -> anyhow::Result<()> {
        let size = fs::metadata(path)
            .with_context(|| format!("reading {path}"))?
            .len();
        ensure!(
            size <= MAX_TORRENT_FILE_BYTES,
            "{path} is too large to be a torrent file"
        );
        let torrent_file = fs::read(path).with_context(|| format!("reading {path}"))?;
        self.add_file(torrent_file).await
    }

    /// Adds the torrent of a magnet link, of an info hash or of the address of a .torrent file. The
    /// files of the first two are looked for later, by `tick`.
    pub async fn add_link(&self, link: &str) -> anyhow::Result<()> {
        if link.starts_with("http://") || link.starts_with("https://") {
            let download = tokio::time::timeout(LINK_TIMEOUT, download_torrent_file(link));
            let torrent_file = download.await.with_context(|| {
                let seconds = LINK_TIMEOUT.as_secs();
                format!("{link} did not send the torrent in {seconds} seconds, try again later")
            })??;
            return self.add_file(torrent_file).await;
        }
        ensure!(
            link.starts_with("magnet:") || is_info_hash(link),
            "unsupported URL {link:?}, use a magnet link, an info hash or the address of a .torrent file"
        );
        let magnet = Magnet::parse(link).context("the magnet link is not valid")?;
        let info_hash = magnet
            .as_id20()
            .context("this magnet link is only for BitTorrent v2, which is not supported")?
            .as_string();

        let _changing = self.changing.lock().await;
        ensure!(!self.db.contains(&info_hash)?, ALREADY_ADDED);
        let torrent = StoredTorrent {
            name: magnet.name.unwrap_or_else(|| info_hash.clone()),
            info_hash,
            total_bytes: 0,
            paused: false,
            folder: Some(to_text(&self.download_folder()?)?),
            link: Some(link.to_owned()),
            started: false,
            reused: false,
        };
        self.db.insert(&torrent, &[])
    }

    /// Keeps a link for the UI. It is not added yet, because any web page can open one.
    pub fn open_link(&self, link: String) {
        *self.opened_link() = Some(link);
    }

    pub fn take_link(&self) -> Option<String> {
        self.opened_link().take()
    }

    async fn add_file(&self, torrent_file: Vec<u8>) -> anyhow::Result<()> {
        let _changing = self.changing.lock().await;
        let found = inspect(&self.session, AddTorrent::from_bytes(torrent_file.clone())).await?;
        let torrent = self.new_torrent(&found, &self.download_folder()?)?;
        let info_hash = &torrent.info_hash;
        ensure!(!self.db.contains(info_hash)?, ALREADY_ADDED);
        self.db.insert(&torrent, &torrent_file)?;
        match self.load(info_hash, Start::default()).await {
            Err(error) if !error.is::<ExistingFiles>() => {
                self.unloaded().remove(info_hash);
                let deleted = self.db.delete(info_hash);
                deleted.with_context(|| format!("{error:#}"))?;
                Err(error)
            }
            _ => Ok(()),
        }
    }

    /// Where new torrents download to.
    fn download_folder(&self) -> anyhow::Result<PathBuf> {
        let chosen = self.db.app_settings()?.download_folder;
        let folder = chosen.unwrap_or_else(|| self.default_folder.clone());
        check_folder(&folder).context("choose another download folder in the preferences")?;
        Ok(folder)
    }

    fn new_torrent(&self, found: &ListOnlyResponse, root: &Path) -> anyhow::Result<StoredTorrent> {
        for file in found.info.iter_file_details() {
            let path = file.filename.to_pathbuf();
            let stays_inside = path
                .components()
                .all(|part| matches!(part, Component::Normal(_)));
            ensure!(stays_inside, "unsafe file path {}", path.display());
        }
        let info_hash = found.info_hash.as_string();
        let name = found.info.name();
        Ok(StoredTorrent {
            name: name.map_or_else(|| info_hash.clone(), |name| name.into_owned()),
            info_hash,
            total_bytes: found.info.lengths().total_length(),
            paused: false,
            folder: Some(to_text(&self.own_folder(found, root)?)?),
            link: None,
            started: false,
            reused: false,
        })
    }

    /// Where a torrent downloads to when `root` is chosen for it. librqbit only gives a torrent with
    /// several files a folder of its own inside the default one, so this moves it to the chosen one.
    fn own_folder(&self, found: &ListOnlyResponse, root: &Path) -> anyhow::Result<PathBuf> {
        let own = found.output_folder.strip_prefix(&self.default_folder)?;
        Ok(root.iter().chain(own).collect())
    }

    pub fn list(&self, slot: Slot) -> anyhow::Result<Vec<TorrentView>> {
        let settings = self.db.app_settings()?;
        let mut views = Vec::new();
        for stored in self.db.list()? {
            let (kind, stats) = match self.handle(&stored.info_hash)? {
                Some(handle) => (
                    handle.with_metadata(|metadata| file_kind(&metadata.file_infos))?,
                    Ok(handle.stats()),
                ),
                None => (
                    FileKind::from_file_name(Path::new(&stored.name)),
                    Err(self.unloaded_state(&stored)),
                ),
            };
            let copying = self.copying(&stored.info_hash);
            let mut view = TorrentView::new(stored, kind, stats, &settings, slot);
            if let Some(copying) = copying {
                view.kind = copying.kind;
                view.total_bytes = Some(copying.total);
                view.progress_bytes = copying.done.load(Ordering::Relaxed);
            }
            views.push(view);
        }
        Ok(views)
    }

    /// The state of a torrent that is not in the session, and why it is not.
    fn unloaded_state(&self, stored: &StoredTorrent) -> (TorrentState, Option<String>) {
        match self.unloaded().get(&stored.info_hash) {
            Some(unloaded) if unloaded.copying.is_some() => (TorrentState::Moving, None),
            Some(unloaded) => {
                let state = if unloaded.asking {
                    TorrentState::Asking
                } else {
                    TorrentState::Error
                };
                (state, Some(unloaded.reason.clone()))
            }
            None if stored.link.is_some() => (TorrentState::Searching, None),
            None => (
                TorrentState::Error,
                Some("this torrent is not loaded".to_owned()),
            ),
        }
    }

    fn copying(&self, info_hash: &str) -> Option<Arc<Copying>> {
        self.unloaded().get(info_hash)?.copying.clone()
    }

    pub async fn set_paused(
        &self,
        info_hash: &str,
        paused: bool,
        slot: Slot,
    ) -> anyhow::Result<()> {
        let _changing = self.changing.lock().await;
        self.loaded_handle(info_hash)?;
        self.db.set_paused(info_hash, paused)?;
        self.arrange(&self.db.app_settings()?, slot, Instant::now())
            .await?;
        Ok(())
    }

    /// Changes the priority of a torrent, which is its place in the list.
    pub async fn move_to(&self, info_hash: &str, index: usize, slot: Slot) -> anyhow::Result<()> {
        let _changing = self.changing.lock().await;
        self.db.move_to(info_hash, index)?;
        self.arrange(&self.db.app_settings()?, slot, Instant::now())
            .await?;
        Ok(())
    }

    /// Applies the schedule and the queue to every torrent, and tells what to do about the end of
    /// the downloads. It has to be called every second.
    pub async fn tick(&self, slot: Slot, now: Instant) -> anyhow::Result<Tick> {
        let _changing = self.changing.lock().await;
        let settings = self.db.app_settings()?;
        let arranged = self.arrange(&settings, slot, now).await?;
        let mut batch = self.batch();
        let step = batch.update(arranged.progresses, settings.after_downloads, now);
        Ok(Tick {
            step,
            keep_awake: arranged.downloading || batch.seconds_left(now).is_some(),
        })
    }

    /// Pauses and resumes torrents until they are as the user, the schedule and the queue want
    /// them. The caller has to hold `changing`.
    async fn arrange(
        &self,
        settings: &AppSettings,
        slot: Slot,
        now: Instant,
    ) -> anyhow::Result<Arranged> {
        let mut torrents = Vec::new();
        let mut progresses = Vec::new();
        let mut downloading = false;
        for stored in self.db.list()? {
            if let Some(link) = &stored.link {
                self.follow_search(&stored, link).await;
                continue;
            }
            if self.copying(&stored.info_hash).is_some() {
                downloading = true;
                progresses.push((stored.info_hash, Progress::Checking));
                continue;
            }
            let handle = self.follow_folder(&stored).await.unwrap_or_else(|error| {
                self.report(error.context(format!("looking for the folder of {}", stored.name)));
                None
            });
            if let Some(handle) = handle {
                let stats = handle.stats();
                // The first time also while it downloads, so that `save` can tell later if another
                // app changed a file that was already complete.
                let unsaved = matches!(stats.state, TorrentStatsState::Live)
                    && self.db.resume(&stored.info_hash)?.is_none();
                if unsaved || is_settled(&stats) {
                    if let Err(error) = self.save(&handle, false).await {
                        let saving = format!("saving the progress of {}", stored.name);
                        self.report(error.context(saving));
                    }
                }
                let allowed = !self.closing.load(Ordering::Relaxed)
                    && !stored.paused
                    && settings.allows(slot, stats.finished);
                torrents.push((stored, handle, stats, allowed));
            }
        }
        let downloads = torrents
            .iter()
            .filter(|(_, _, stats, allowed)| *allowed && !stats.finished)
            .filter_map(|(stored, _, stats, _)| Some((stored.info_hash.clone(), activity(stats)?)))
            .collect();
        let chosen = self.queue().choose(downloads, settings.max_downloads, now);

        for (stored, handle, stats, allowed) in torrents {
            let runs = allowed && (stats.finished || chosen.contains(&stored.info_hash));
            if let Err(error) = self.reconcile(&handle, &stats, runs).await {
                self.report(error.context(format!("pausing or resuming {}", stored.name)));
            }
            let progress = progress(&stats, stored.paused);
            downloading |= allowed && matches!(progress, Progress::Checking | Progress::Unfinished);
            progresses.push((stored.info_hash, progress));
        }
        Ok(Arranged {
            progresses,
            downloading,
        })
    }

    /// Unloads a torrent when its folder is no longer there, because its open files are of no use
    /// when the disk is connected again, and loads it when the folder is back. Returns the torrent if
    /// it is loaded.
    async fn follow_folder(
        &self,
        stored: &StoredTorrent,
    ) -> anyhow::Result<Option<Arc<ManagedTorrent>>> {
        let info_hash = &stored.info_hash;
        let Some(handle) = self.handle(info_hash)? else {
            let folder = self
                .unloaded()
                .get(info_hash)
                .and_then(|unloaded| unloaded.missing_folder.clone());
            let start = Start {
                paused: stored.paused,
                ..Default::default()
            };
            // The list shows the reason if it fails.
            if folder.is_some_and(|folder| folder.is_dir())
                && self.load(info_hash, start).await.is_ok()
            {
                return self.handle(info_hash);
            }
            return Ok(None);
        };
        let folder = chosen_folder(&handle)?;
        if folder.is_dir() {
            return Ok(Some(handle));
        }
        self.session.delete(handle.id().into(), false).await?;
        let missing = Unloaded::from(&MissingFolder(folder).into());
        self.unloaded().insert(info_hash.clone(), missing);
        Ok(None)
    }

    /// Looks for the files of a magnet link, and loads the torrent when another peer has sent their
    /// list. The list shows the reason if it fails, until the app starts again.
    async fn follow_search(&self, stored: &StoredTorrent, link: &str) {
        let info_hash = &stored.info_hash;
        if self.unloaded().contains_key(info_hash) {
            return;
        }
        let Some(search) = self.finished_search(info_hash, link) else {
            return;
        };
        let found = search.await.map_err(anyhow::Error::from).flatten();
        match found.and_then(|found| self.store_found(stored, found)) {
            Ok(peers) => {
                let start = Start {
                    paused: stored.paused,
                    peers,
                    ..Default::default()
                };
                let _ = self.load(info_hash, start).await;
            }
            Err(error) => {
                self.unloaded().insert(info_hash.clone(), (&error).into());
            }
        }
    }

    /// Returns the peers that were found on the way.
    fn store_found(
        &self,
        stored: &StoredTorrent,
        found: ListOnlyResponse,
    ) -> anyhow::Result<Vec<SocketAddr>> {
        let root = stored
            .folder
            .as_ref()
            .context("the torrent has no folder")?;
        let torrent = self.new_torrent(&found, Path::new(root))?;
        if found.only_files.is_some() {
            let settings = TorrentSettings {
                only_files: found.only_files,
                ..Default::default()
            };
            self.db.set_settings(&stored.info_hash, &settings)?;
        }
        self.db.set_found(&torrent, &found.torrent_bytes)?;
        Ok(found.seen_peers)
    }

    /// Starts to look for the files of a magnet link if it had not started.
    fn finished_search(&self, info_hash: &str, link: &str) -> Option<Search> {
        match self.searches().entry(info_hash.to_owned()) {
            Entry::Vacant(entry) => {
                let search = search(self.session.clone(), link.to_owned(), SEARCH_ROUND);
                entry.insert(async_runtime::spawn(search));
                None
            }
            Entry::Occupied(entry) => entry.get().inner().is_finished().then(|| entry.remove()),
        }
    }

    /// Adds a torrent of the list to the session, or keeps the reason why it could not.
    async fn load(&self, info_hash: &str, start: Start) -> anyhow::Result<()> {
        let loaded = self.try_load(info_hash, start).await;
        match &loaded {
            Ok(()) => self.unloaded().remove(info_hash),
            Err(error) => self.unloaded().insert(info_hash.to_owned(), error.into()),
        };
        loaded
    }

    async fn try_load(&self, info_hash: &str, start: Start) -> anyhow::Result<()> {
        let stored = self.db.torrent(info_hash)?;
        let torrent_file = self.db.torrent_file(info_hash)?;
        let settings = self.db.settings(info_hash)?;
        let torrent = AddTorrent::from_bytes(torrent_file.clone());
        let found = inspect(&self.session, torrent).await?;
        let folder = stored
            .folder
            .map_or(found.output_folder.clone(), PathBuf::from);
        let chosen = chosen_for(&folder, found.info.iter_file_lengths().count())?;
        // librqbit would make the folder again, in the disk of the system.
        ensure!(chosen.is_dir(), MissingFolder(chosen));
        let is_new = !stored.started && !start.reuse;
        if is_new {
            check_existing_files(&found, &folder)?;
        }
        let files = Files {
            info: &found.info,
            info_hash,
            folder: &folder,
            chosen: settings.only_files.as_deref(),
        };
        files.show_chosen()?;
        let locations = files.locations();
        self.ensure_not_copying(info_hash, &locations)?;
        self.give_progress(info_hash, &locations)?;
        let options = AddTorrentOptions {
            overwrite: true,
            paused: start.paused,
            output_folder: Some(to_text(&folder)?),
            ratelimits: settings.limits(),
            only_files: settings.only_files.clone(),
            initial_peers: Some(start.peers),
            storage_factory: Some(
                Factory {
                    locations: locations.clone(),
                }
                .boxed(),
            ),
            ..Default::default()
        };
        // Before librqbit makes the files, so that they are never taken for someone else's.
        self.db.set_started(info_hash, true)?;
        if start.reuse {
            self.db.set_reused(info_hash, true)?;
        }
        let torrent = AddTorrent::from_bytes(torrent_file);
        if let Err(error) = self.session.add_torrent(torrent, Some(options)).await {
            let restored = self.db.set_started(info_hash, stored.started);
            let restored = restored.and_then(|()| self.db.set_reused(info_hash, stored.reused));
            restored.with_context(|| format!("{error:#}"))?;
            if is_new {
                // librqbit leaves the files that it made before the one that failed.
                for file in &locations {
                    delete_if_empty(file).with_context(|| format!("{error:#}"))?;
                }
                files.remove_hidden_folder();
            }
            return Err(error);
        }
        Ok(())
    }

    /// Tells the session which pieces of a torrent are on disk, if its files are as they were when
    /// that was saved. Otherwise the session checks them.
    fn give_progress(&self, info_hash: &str, locations: &[PathBuf]) -> anyhow::Result<()> {
        let saved = self.db.resume(info_hash)?;
        let stamps = resume::stamps(locations)?;
        let pieces = saved
            .as_ref()
            .filter(|saved| saved.stamps == stamps)
            .map(|saved| saved.pieces.as_slice());
        if saved.is_some() && pieces.is_none() {
            self.db.set_resume(info_hash, None)?;
        }
        resume::give_pieces(&self.session_folder, info_hash, pieces)
    }

    /// Saves which pieces of a torrent are on disk. Its files can have changed with the same pieces
    /// if it was downloading, and then `changed` has to be true.
    async fn save(&self, handle: &Arc<ManagedTorrent>, changed: bool) -> anyhow::Result<()> {
        let info_hash = handle.info_hash().as_string();
        let api = Api::new(self.session.clone(), None);
        let (pieces, _) = api.api_dump_haves(handle.id().into())?;
        let pieces = pieces.as_raw_slice().to_vec();
        let saved = self.db.resume(&info_hash)?;
        if !changed && saved.as_ref().is_some_and(|saved| saved.pieces == pieces) {
            return Ok(());
        }
        let progress = handle.stats().file_progress;
        let (downloaded, file_pieces): (Vec<_>, Vec<_>) = handle.with_metadata(|metadata| {
            let files = metadata.file_infos.iter().zip(&progress);
            // The padding is never on disk.
            let files = files.map(|(file, &bytes)| match file.attrs.padding {
                true => (0, file.piece_range.clone()),
                false => (bytes, file.piece_range.clone()),
            });
            files.unzip()
        })?;
        let locations = locations(handle)?;
        let previous = saved.as_ref().map(|saved| saved.stamps.clone());
        let flush = move || resume::flushed_stamps(&locations, &previous.unwrap_or_default());
        let mut stamps = async_runtime::spawn_blocking(flush).await??;
        let mut files = stamps.iter().zip(downloaded);
        let is_cut = files.any(|(stamp, bytes)| stamp.as_ref().map_or(0, Stamp::bytes) < bytes);
        if is_cut || saved.is_some_and(|saved| saved.is_outdated(&stamps, &file_pieces)) {
            // Another app changed a file. Without stamps, they are checked the next time.
            stamps.clear();
        }
        self.db
            .set_resume(&info_hash, Some(&Resume { pieces, stamps }))
    }

    /// Pauses a torrent and saves its progress.
    async fn stop(&self, handle: &Arc<ManagedTorrent>, stats: &TorrentStats) -> anyhow::Result<()> {
        match stats.state {
            TorrentStatsState::Live => {
                self.session.pause(handle).await?;
                self.save(handle, !stats.finished).await
            }
            TorrentStatsState::Paused => self.save(handle, false).await,
            TorrentStatsState::Initializing { .. } | TorrentStatsState::Error => Ok(()),
        }
    }

    /// Takes a torrent out of the session. The caller has to load it again or to tell why not.
    async fn unload(&self, handle: &Arc<ManagedTorrent>) -> anyhow::Result<()> {
        if let Err(error) = self.stop(handle, &handle.stats()).await {
            // Its files are only checked again.
            self.report(error.context("saving the progress of a torrent"));
        }
        let delete_files = false;
        self.session.delete(handle.id().into(), delete_files).await
    }

    /// Pauses or resumes a torrent if it is not as it should be. One that is being checked is left
    /// for the next `tick`, because whether it is finished is not known yet.
    async fn reconcile(
        &self,
        handle: &Arc<ManagedTorrent>,
        stats: &TorrentStats,
        runs: bool,
    ) -> anyhow::Result<()> {
        match stats.state {
            TorrentStatsState::Live if !runs => self.stop(handle, stats).await,
            TorrentStatsState::Paused if runs => self.session.unpause(handle).await,
            _ => Ok(()),
        }
    }

    pub fn app_settings(&self) -> anyhow::Result<AppSettings> {
        self.db.app_settings()
    }

    pub fn set_app_settings(&self, settings: &AppSettings) -> anyhow::Result<()> {
        let folder = &settings.download_folder;
        // The saved one can be in a disk that is not connected now.
        if *folder != self.db.app_settings()?.download_folder {
            folder.as_deref().map_or(Ok(()), check_folder)?;
        }
        self.db.set_app_settings(settings)
    }

    pub fn set_download_folder(&self, folder: PathBuf) -> anyhow::Result<()> {
        self.set_app_settings(&AppSettings {
            download_folder: Some(folder),
            ..self.db.app_settings()?
        })
    }

    pub fn automation_status(&self, now: Instant) -> anyhow::Result<AutomationStatus> {
        Ok(AutomationStatus {
            after_downloads: self.db.app_settings()?.after_downloads,
            seconds_left: self.batch().seconds_left(now),
            failure: self.failure().take(),
        })
    }

    pub fn cancel_countdown(&self) {
        self.batch().cancel_countdown();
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

    /// Loads a torrent that asks what to do with the files that are already there, and keeps the
    /// parts of them that match.
    pub async fn reuse_files(&self, info_hash: &str) -> anyhow::Result<()> {
        let _changing = self.changing.lock().await;
        self.ensure_asking(info_hash)?;
        let start = Start {
            reuse: true,
            ..Default::default()
        };
        self.try_load(info_hash, start).await?;
        self.unloaded().remove(info_hash);
        Ok(())
    }

    /// Loads a torrent that asks what to do with the files that are already there in another folder.
    /// It asks again if that one has them too.
    pub async fn change_folder(&self, info_hash: &str, folder: &Path) -> anyhow::Result<()> {
        let _changing = self.changing.lock().await;
        self.ensure_asking(info_hash)?;
        check_folder(folder)?;
        let previous = self.db.torrent(info_hash)?.folder;
        let torrent_file = AddTorrent::from_bytes(self.db.torrent_file(info_hash)?);
        let found = inspect(&self.session, torrent_file).await?;
        let folder = to_text(&self.own_folder(&found, folder)?)?;
        self.db.set_folder(info_hash, Some(&folder))?;
        match self.try_load(info_hash, Start::default()).await {
            Ok(()) => self.unloaded().remove(info_hash),
            Err(error) if error.is::<ExistingFiles>() => self
                .unloaded()
                .insert(info_hash.to_owned(), (&error).into()),
            Err(error) => {
                let restored = self.db.set_folder(info_hash, previous.as_deref());
                restored.with_context(|| format!("{error:#}"))?;
                return Err(error);
            }
        };
        Ok(())
    }

    fn ensure_asking(&self, info_hash: &str) -> anyhow::Result<()> {
        let unloaded = self.unloaded();
        let asking = unloaded
            .get(info_hash)
            .is_some_and(|torrent| torrent.asking);
        ensure!(asking, "torrent {info_hash} is not waiting for an answer");
        Ok(())
    }

    pub async fn remove(&self, info_hash: &str, delete_files: bool) -> anyhow::Result<()> {
        let _changing = self.changing.lock().await;
        ensure!(
            self.copying(info_hash).is_none(),
            "wait until the files of the torrent are in the other folder"
        );
        let handle = self.handle(info_hash)?;
        ensure!(
            handle.is_some() || !delete_files,
            "the torrent is not loaded, so its files cannot be deleted"
        );
        let folder = match &handle {
            Some(handle) => Some(handle.output_folder().to_owned()),
            None => self.db.torrent(info_hash)?.folder.map(PathBuf::from),
        };
        if let Some(handle) = &handle {
            self.session.delete(handle.id().into(), false).await?;
        }
        self.db.delete(info_hash)?;
        self.unloaded().remove(info_hash);
        if let Some(search) = self.searches().remove(info_hash) {
            search.abort();
        }

        if let Some(handle) = handle.filter(|_| delete_files) {
            let failures = self
                .discard_files(&handle)
                .context("the torrent was removed, but its files were not")?;
            ensure!(
                failures.is_empty(),
                "the torrent was removed, but these files could not be moved to the Trash: {}",
                failures.join(", ")
            );
            return Ok(());
        }
        let hidden = folder.map(|folder| folder.join(storage::hidden_folder(info_hash)));
        if let Some(hidden) = hidden.filter(|hidden| storage::is_there(hidden)) {
            (self.discard)(&hidden).with_context(|| {
                let hidden = hidden.display();
                format!("the torrent was removed, but {hidden} could not be moved to the Trash")
            })?;
        }
        Ok(())
    }

    /// Returns what went wrong.
    fn discard_files(&self, handle: &ManagedTorrent) -> anyhow::Result<Vec<String>> {
        // librqbit would also delete the folder the user chose, if nothing else is in it.
        let root = chosen_folder(handle)?;
        let found = discard::find(&root, &own_files(handle, &root)?)?;
        let mut failures: Vec<_> = found
            .unexpected
            .iter()
            .map(|path| format!("{}: it is a folder", path.display()))
            .collect();
        for path in found.entries {
            if let Err(error) = (self.discard)(&path) {
                failures.push(format!("{}: {error:#}", path.display()));
            }
        }
        Ok(failures)
    }

    /// The first file or folder of the torrent that is in the folder it downloads to.
    pub fn first_entry(&self, info_hash: &str) -> anyhow::Result<PathBuf> {
        let handle = self.loaded_handle(info_hash)?;
        let folder = handle.output_folder();
        let entry = handle.with_metadata(|metadata| {
            let files = metadata.file_infos.iter();
            let mut entries = files.filter_map(|file| file.relative_filename.iter().next());
            entries.find_map(|entry| Some(folder.join(entry)).filter(|path| path.exists()))
        })?;
        entry.with_context(|| format!("no file of the torrent is in {}", folder.display()))
    }

    pub fn options(&self, info_hash: &str) -> anyhow::Result<TorrentOptions> {
        let handle = self.loaded_handle(info_hash)?;
        let files = handle.with_metadata(|metadata| {
            metadata
                .file_infos
                .iter()
                .enumerate()
                .filter(|(_, file)| !file.attrs.padding)
                .map(|(id, file)| TorrentFile {
                    id,
                    path: file.relative_filename.clone(),
                    bytes: file.len,
                })
                .collect()
        })?;
        Ok(TorrentOptions {
            settings: self.db.settings(info_hash)?,
            folder: chosen_folder(&handle)?,
            files,
        })
    }

    pub async fn update_settings(
        &self,
        info_hash: &str,
        settings: TorrentSettings,
    ) -> anyhow::Result<()> {
        let _changing = self.changing.lock().await;
        let handle = self.loaded_handle(info_hash)?;
        let file_count = handle.with_metadata(|metadata| metadata.file_infos.len())?;
        settings.validate(file_count)?;
        let previous = self.db.settings(info_hash)?;
        if settings == previous {
            return Ok(());
        }
        let chosen = settings.only_files.as_deref();
        with_files(&handle, chosen, |files| files.ensure_can_show())??;
        let is_own = !self.db.torrent(info_hash)?.reused && self.shared_file(&handle)?.is_none();
        self.db.set_settings(info_hash, &settings)?;

        // librqbit only takes the limits of a torrent, and the place of its files, when it is added.
        let paused = handle.is_paused();
        let downloaded = handle.stats().file_progress;
        self.unload(&handle).await?;
        if is_own {
            let hidden = with_files(&handle, chosen, |files| {
                files.hide_unfinished(previous.only_files.as_deref(), &downloaded)
            });
            if let Err(error) = hidden.flatten() {
                self.report(error.context("hiding the files that are not chosen"));
            }
        }
        let start = Start {
            paused,
            ..Default::default()
        };
        self.load(info_hash, start).await
    }

    /// Moves the files of a torrent to another folder. They are copied if it is in another disk, and
    /// the old ones are only deleted when all of them are there.
    pub async fn move_files(&self, info_hash: &str, folder: &Path) -> anyhow::Result<()> {
        let handle = self.loaded_handle(info_hash)?;
        // The state is looked at again below.
        let _ = tokio::time::timeout(CHECK_TIMEOUT, handle.wait_until_initialized()).await;
        let _relocating = self.relocating.read().await;
        let changing = self.changing.lock().await;
        let handle = self.loaded_handle(info_hash)?;
        check_folder(folder)?;
        let root = chosen_folder(&handle)?;
        ensure!(
            folder != root,
            "the files are already in {}",
            root.display()
        );
        let checking = matches!(handle.stats().state, TorrentStatsState::Initializing { .. });
        ensure!(!checking, "wait until the files of the torrent are checked");
        let own = handle.output_folder().strip_prefix(&root)?;
        // `join` would end it with a slash if the torrent has no folder of its own.
        let new_folder: PathBuf = folder.iter().chain(own).collect();
        let new_folder = to_text(&new_folder)?;
        if let Some((file, name)) = self.shared_file(&handle)? {
            bail!(
                "the files were not moved, because another torrent in the list ({name}) also uses {}",
                file.display()
            );
        }
        let old_files = locations(&handle)?;
        let new_files = old_files
            .iter()
            .map(|file| Ok(folder.join(file.strip_prefix(&root)?)))
            .collect::<anyhow::Result<Vec<_>>>()?;
        self.ensure_not_copying(info_hash, &new_files)?;
        let mut relocation = Relocation::new(&root, folder, &own_files(&handle, &root)?)?;
        let kind = handle.with_metadata(|metadata| file_kind(&metadata.file_infos))?;
        let start = Start {
            paused: handle.is_paused(),
            ..Default::default()
        };
        self.unload(&handle).await?;

        // From here on, the torrent has to be loaded again whatever happens.
        let (relocated, _changing) = match relocation.rename(self.rename) {
            Ok(true) => (Ok(relocation), changing),
            Ok(false) => {
                let copying = Arc::new(Copying {
                    kind,
                    files: [&old_files[..], &new_files].concat(),
                    done: AtomicU64::default(),
                    total: relocation.bytes(),
                });
                let unloaded = Unloaded {
                    reason: "its files are being moved".to_owned(),
                    missing_folder: None,
                    asking: false,
                    copying: Some(copying.clone()),
                };
                self.unloaded().insert(info_hash.to_owned(), unloaded);
                drop(changing);
                let closing = self.closing.clone();
                let copy = self.copy;
                let copy = move || copy(relocation, &copying.done, &closing);
                let copied = async_runtime::spawn_blocking(copy).await;
                let copied = copied.map_err(anyhow::Error::from).flatten();
                (copied, self.changing.lock().await)
            }
            Err(error) => (Err(error), changing),
        };
        let finished = relocated.and_then(|mut relocation| {
            if let Err(error) = self.db.set_folder(info_hash, Some(&new_folder)) {
                relocation.undo().with_context(|| format!("{error:#}"))?;
                return Err(error);
            }
            if let Err(error) = self.follow_copies(info_hash, &old_files, &new_files) {
                // The files are only checked again.
                self.report(error.context("saving the progress of a torrent"));
            }
            Ok(relocation.finish(&root))
        });
        let loaded = self.load(info_hash, start).await;
        let failures = finished?;
        ensure!(
            failures.is_empty(),
            "the files were moved, but these could not be deleted from the old folder: {}",
            failures.join(", ")
        );
        loaded
    }

    /// A file of a torrent that another one also uses, and the name of that one.
    fn shared_file(&self, owner: &ManagedTorrent) -> anyhow::Result<Option<(PathBuf, String)>> {
        let files: HashSet<_> = resolve(&locations(owner)?).collect();
        for other in self.handles() {
            if other.id() == owner.id() {
                continue;
            }
            if let Some(file) = resolve(&locations(&other)?).find(|file| files.contains(file)) {
                return Ok(Some((file, other.name().unwrap_or_default())));
            }
        }
        Ok(None)
    }

    /// Fails if one of `files` is being copied for another torrent, because either the old one or the
    /// copy will be deleted.
    fn ensure_not_copying(&self, info_hash: &str, files: &[PathBuf]) -> anyhow::Result<()> {
        let files: HashSet<_> = resolve(files).collect();
        for (other, unloaded) in self.unloaded().iter() {
            let copying = unloaded.copying.as_ref().filter(|_| other != info_hash);
            if copying.is_some_and(|other| resolve(&other.files).any(|file| files.contains(&file)))
            {
                let name = self.db.torrent(other)?.name;
                bail!("wait until the files of {name} are in the other folder");
            }
        }
        Ok(())
    }

    /// Accepts the copies of the files of a torrent as they are, if the files have not changed since
    /// its progress was saved. Their dates can differ, because some disks store them less exactly.
    fn follow_copies(
        &self,
        info_hash: &str,
        files: &[PathBuf],
        copies: &[PathBuf],
    ) -> anyhow::Result<()> {
        let Some(saved) = self.db.resume(info_hash)? else {
            return Ok(());
        };
        if saved.stamps != resume::stamps(files)? {
            return Ok(());
        }
        let stamps = resume::stamps(copies)?;
        self.db
            .set_resume(info_hash, Some(&Resume { stamps, ..saved }))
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

fn is_info_hash(link: &str) -> bool {
    link.len() == 40 && link.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Finds out the files of a torrent without adding it.
async fn inspect(
    session: &Arc<Session>,
    torrent: AddTorrent<'_>,
) -> anyhow::Result<ListOnlyResponse> {
    let options = AddTorrentOptions {
        list_only: true,
        ..Default::default()
    };
    match session.add_torrent(torrent, Some(options)).await? {
        AddTorrentResponse::ListOnly(found) => Ok(found),
        _ => unreachable!("list_only is set"),
    }
}

/// Goes on until another peer sends the list of files of a magnet link, or the link is not valid.
async fn search(
    session: Arc<Session>,
    link: String,
    round: Duration,
) -> anyhow::Result<ListOnlyResponse> {
    loop {
        let inspect = inspect(&session, AddTorrent::from_url(&link));
        if let Ok(found) = tokio::time::timeout(round, inspect).await {
            return found;
        }
    }
}

async fn download_torrent_file(url: &str) -> anyhow::Result<Vec<u8>> {
    let mut response = reqwest::get(url).await?.error_for_status()?;
    let mut torrent_file = Vec::new();
    // A link to something else, such as a movie, has to stop before it fills the memory.
    while let Some(chunk) = response.chunk().await? {
        torrent_file.extend_from_slice(&chunk);
        ensure!(
            torrent_file.len() as u64 <= MAX_TORRENT_FILE_BYTES,
            "{url} is too large to be a torrent file"
        );
    }
    ensure!(
        torrent_file.starts_with(b"d"),
        "{url} is not the address of a .torrent file"
    );
    Ok(torrent_file)
}

pub fn to_message(error: anyhow::Error) -> String {
    format!("{error:#}")
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpStream;
    use std::num::NonZeroU32;
    use std::sync::OnceLock;
    #[cfg(unix)]
    use std::{fs::Permissions, os::unix::fs::PermissionsExt};

    use librqbit::{create_torrent, spawn_utils::BlockingSpawner, CreateTorrentOptions};

    use super::*;
    use crate::automation::{AfterDownloads, SlotMode};

    fn stored() -> StoredTorrent {
        StoredTorrent {
            info_hash: "aaaa".to_owned(),
            name: "debian.iso".to_owned(),
            total_bytes: 4096,
            paused: false,
            folder: None,
            link: None,
            started: true,
            reused: true,
        }
    }

    fn stats(state: TorrentStatsState, finished: bool) -> TorrentStats {
        TorrentStats {
            state,
            file_progress: Vec::new(),
            error: None,
            progress_bytes: 1024,
            uploaded_bytes: 0,
            total_bytes: 4096,
            finished,
            live: None,
        }
    }

    #[test]
    fn maps_session_states_to_the_states_shown_in_the_list() {
        const BY_USER: bool = true;
        const ALLOWED: bool = true;
        let checking = TorrentStatsState::Initializing { paused: false };
        let cases = [
            (checking, false, !BY_USER, TorrentState::Checking),
            (
                TorrentStatsState::Live,
                false,
                !BY_USER,
                TorrentState::Downloading,
            ),
            (
                TorrentStatsState::Live,
                true,
                !BY_USER,
                TorrentState::Seeding,
            ),
            (
                TorrentStatsState::Paused,
                false,
                BY_USER,
                TorrentState::Paused,
            ),
            (
                TorrentStatsState::Paused,
                true,
                BY_USER,
                TorrentState::Paused,
            ),
            (
                TorrentStatsState::Paused,
                false,
                !BY_USER,
                TorrentState::Scheduled,
            ),
            (
                TorrentStatsState::Error,
                false,
                !BY_USER,
                TorrentState::Error,
            ),
        ];
        for (state, finished, paused, expected) in cases {
            assert_eq!(
                torrent_state(&stats(state, finished), paused, !ALLOWED),
                expected
            );
        }
        let waiting = stats(TorrentStatsState::Paused, false);
        assert_eq!(
            torrent_state(&waiting, !BY_USER, ALLOWED),
            TorrentState::Queued
        );
        assert_eq!(
            torrent_state(&waiting, BY_USER, ALLOWED),
            TorrentState::Paused
        );
    }

    #[test]
    fn a_torrent_waiting_for_the_schedule_is_still_unfinished() {
        let waiting = stats(TorrentStatsState::Paused, false);
        let failed = stats(TorrentStatsState::Error, false);
        let checking = stats(TorrentStatsState::Initializing { paused: false }, false);

        assert_eq!(progress(&waiting, false), Progress::Unfinished);
        assert_eq!(progress(&waiting, true), Progress::Stopped);
        assert_eq!(progress(&failed, false), Progress::Stopped);
        assert_eq!(progress(&checking, false), Progress::Checking);
        assert_eq!(progress(&checking, true), Progress::Stopped);
    }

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
    fn shows_a_torrent_that_is_not_in_the_session_as_an_error() {
        let view = TorrentView::new(
            stored(),
            FileKind::DiskImage,
            Err((TorrentState::Error, Some("could not be loaded".to_owned()))),
            &AppSettings::default(),
            Slot::now(),
        );

        assert_eq!(view.state, TorrentState::Error);
        assert_eq!(view.error.as_deref(), Some("could not be loaded"));
        assert_eq!(view.progress_bytes, 0);
    }

    #[test]
    fn serializes_with_the_field_names_the_frontend_reads() {
        let view = TorrentView::new(
            stored(),
            FileKind::DiskImage,
            Ok(stats(TorrentStatsState::Live, false)),
            &AppSettings::default(),
            Slot::now(),
        );

        assert_eq!(
            serde_json::to_value(view).unwrap(),
            serde_json::json!({
                "infoHash": "aaaa",
                "name": "debian.iso",
                "kind": "diskImage",
                "state": "downloading",
                "totalBytes": 4096,
                "progressBytes": 1024,
                "downloadSpeed": 0,
                "uploadSpeed": 0,
                "peers": 0,
                "eta": null,
                "error": null,
            })
        );
    }

    /// Stands in for the Trash, so that the tests do not fill the one of the user.
    fn delete(path: &Path) -> anyhow::Result<()> {
        if path.is_dir() {
            std::fs::remove_dir_all(path)?;
        } else {
            std::fs::remove_file(path)?;
        }
        Ok(())
    }

    pub(crate) async fn offline_state(download_dir: &Path) -> AppState {
        static SESSIONS: AtomicU64 = AtomicU64::new(0);
        let session = SESSIONS.fetch_add(1, Ordering::Relaxed);
        let session_folder = download_dir.join(format!(
            "dandelion-session-{}-{session}",
            std::process::id()
        ));
        let session = Session::new_with_opts(
            download_dir.to_owned(),
            SessionOptions {
                dht: None,
                disable_local_service_discovery: true,
                ..resume::session_options(&session_folder).unwrap()
            },
        )
        .await
        .unwrap();
        AppState {
            session,
            session_folder,
            default_folder: download_dir.to_owned(),
            db: Db::open(Path::new(":memory:")).unwrap(),
            unloaded: Mutex::default(),
            searches: Mutex::default(),
            discard: delete,
            rename: |from, to| fs::rename(from, to),
            copy: Relocation::copy,
            opened_link: Mutex::default(),
            changing: async_runtime::Mutex::default(),
            relocating: async_runtime::RwLock::default(),
            closing: Arc::default(),
            queue: Mutex::default(),
            batch: Mutex::default(),
            failure: Mutex::default(),
        }
    }

    const PIECE: u32 = 16 * 1024;

    /// A torrent in the list, with its two files already downloaded.
    pub(crate) struct Show {
        pub(crate) dir: PathBuf,
        pub(crate) torrent_path: PathBuf,
        pub(crate) info_hash: String,
        pub(crate) state: AppState,
    }

    impl Show {
        pub(crate) async fn new(test: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("dandelion-{test}-{}", std::process::id()));
            let show = dir.join("show");
            std::fs::create_dir_all(&show).unwrap();
            std::fs::write(show.join("1.mkv"), vec![1; PIECE as usize]).unwrap();
            std::fs::write(show.join("2.mkv"), vec![2; 2 * PIECE as usize]).unwrap();
            let (torrent_path, info_hash) = write_torrent(&show).await;
            let state = offline_state(&dir).await;
            add_over_its_files(&state, &torrent_path, &info_hash).await;
            let show = Self {
                dir,
                torrent_path,
                info_hash,
                state,
            };
            show.handle().wait_until_initialized().await.unwrap();
            show
        }

        /// Adds a torrent of one file whose content is not there yet.
        pub(crate) async fn add_unfinished(&self, name: &str, byte: u8) -> String {
            let file = self.dir.join(name);
            std::fs::write(&file, vec![byte; PIECE as usize]).unwrap();
            let (torrent_path, info_hash) = write_torrent(&file).await;
            std::fs::write(&file, vec![0; PIECE as usize]).unwrap();
            add_over_its_files(&self.state, &torrent_path, &info_hash).await;
            let handle = self.state.loaded_handle(&info_hash).unwrap();
            handle.wait_until_initialized().await.unwrap();
            info_hash
        }

        fn handle(&self) -> Arc<ManagedTorrent> {
            self.state.loaded_handle(&self.info_hash).unwrap()
        }

        fn view(&self) -> TorrentView {
            self.state.list(Slot::now()).unwrap().remove(0)
        }
    }

    impl Drop for Show {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    async fn add_over_its_files(state: &AppState, torrent: &Path, info_hash: &str) {
        state.add(torrent.to_str().unwrap()).await.unwrap();
        state.reuse_files(info_hash).await.unwrap();
    }

    /// Writes a .torrent file next to `content`, and returns its path and info hash.
    async fn write_torrent(content: &Path) -> (PathBuf, String) {
        let torrent = create_torrent(
            content,
            CreateTorrentOptions {
                piece_length: Some(PIECE),
                ..Default::default()
            },
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        let path = content.with_extension("torrent");
        std::fs::write(&path, torrent.as_bytes().unwrap()).unwrap();
        (path, torrent.info_hash().as_string())
    }

    #[test]
    fn applies_the_settings_of_a_torrent_and_keeps_them_when_it_is_loaded_again() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("settings").await;
            let Show {
                state, info_hash, ..
            } = &show;

            let files = state.options(info_hash).unwrap().files;
            let largest = files.iter().max_by_key(|file| file.bytes).unwrap();
            let mut settings = TorrentSettings {
                only_files: Some(vec![largest.id]),
                ..Default::default()
            };
            assert_eq!(files.len(), 2);
            assert_eq!(show.view().total_bytes, Some(3 * u64::from(PIECE)));

            state
                .update_settings(info_hash, settings.clone())
                .await
                .unwrap();
            show.handle().wait_until_initialized().await.unwrap();
            assert_eq!(show.view().total_bytes, Some(2 * u64::from(PIECE)));

            settings.download_limit = NonZeroU32::new(PIECE);
            state
                .update_settings(info_hash, settings.clone())
                .await
                .unwrap();
            show.handle().wait_until_initialized().await.unwrap();
            assert_eq!(show.view().total_bytes, Some(2 * u64::from(PIECE)));
            assert_eq!(state.options(info_hash).unwrap().settings, settings);

            settings.only_files = Some(vec![2]);
            assert!(state.update_settings(info_hash, settings).await.is_err());
        });
    }

    #[test]
    fn checks_the_files_again_only_if_they_changed() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("resume").await;
            let Show {
                state, info_hash, ..
            } = &show;
            let episode = show.dir.join("show/2.mkv");
            tick(state).await;

            change_unnoticed(&episode);
            restart(state, info_hash).await;
            assert_eq!(show.view().state, TorrentState::Seeding);

            let settings = TorrentSettings {
                upload_limit: NonZeroU32::new(PIECE),
                ..Default::default()
            };
            state.update_settings(info_hash, settings).await.unwrap();
            show.handle().wait_until_initialized().await.unwrap();
            assert_eq!(show.view().state, TorrentState::Seeding);

            let file = fs::File::options().write(true).open(&episode).unwrap();
            file.set_modified(std::time::SystemTime::now()).unwrap();
            tick(state).await;
            restart(state, info_hash).await;
            assert_eq!(show.view().state, TorrentState::Downloading);
            assert_eq!(show.view().progress_bytes, 2 * u64::from(PIECE));
        });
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
    fn saves_the_progress_only_once_while_it_downloads() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("save-once").await;
            let state = &show.state;
            let movie_hash = show.add_unfinished("movie.mkv", 3).await;
            tick(state).await;
            assert!(state.db.resume(&movie_hash).unwrap().is_some());

            let older = Resume {
                pieces: vec![0b1000_0000],
                stamps: Vec::new(),
            };
            state.db.set_resume(&movie_hash, Some(&older)).unwrap();
            tick(state).await;

            assert_eq!(state.db.resume(&movie_hash).unwrap(), Some(older));
        });
    }

    #[test]
    fn notices_that_another_app_changed_a_file_while_downloading() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("changed-meanwhile").await;
            let Show {
                state, info_hash, ..
            } = &show;
            let missing = show.dir.join("show/1.mkv");
            std::fs::write(&missing, vec![0; PIECE as usize]).unwrap();
            restart(state, info_hash).await;
            let pause = async |paused| {
                let paused = state.set_paused(info_hash, paused, Slot::now()).await;
                paused.unwrap();
            };
            tick(state).await;

            let episode = show.dir.join("show/2.mkv");
            let mut content = std::fs::read(&episode).unwrap();
            content[0] ^= 1;
            std::fs::write(&episode, content).unwrap();
            pause(true).await;
            pause(false).await;
            state.close().await;

            restart(state, info_hash).await;
            assert_eq!(show.view().progress_bytes, u64::from(PIECE));
        });
    }

    #[test]
    fn notices_that_a_file_was_deleted_while_downloading() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("deleted-meanwhile").await;
            let Show {
                state, info_hash, ..
            } = &show;
            let missing = show.dir.join("show/1.mkv");
            std::fs::write(&missing, vec![0; PIECE as usize]).unwrap();
            restart(state, info_hash).await;

            std::fs::remove_file(show.dir.join("show/2.mkv")).unwrap();
            state.close().await;

            restart(state, info_hash).await;
            assert_eq!(show.view().progress_bytes, 0);
        });
    }

    /// Adds a torrent of two songs, and downloads both.
    struct Album<'a> {
        state: &'a AppState,
        folder: PathBuf,
        info_hash: String,
        song: Vec<u8>,
        /// In the order of the torrent.
        names: [PathBuf; 2],
    }

    impl<'a> Album<'a> {
        async fn new(state: &'a AppState, dir: &Path) -> Self {
            let folder = dir.join("album");
            std::fs::create_dir(&folder).unwrap();
            // The second piece has the end of a file and the start of the other.
            let song = vec![5; PIECE as usize * 3 / 2];
            let paths = ["1.mp3", "2.mp3"].map(|name| folder.join(name));
            for path in &paths {
                std::fs::write(path, &song).unwrap();
            }
            let (torrent, info_hash) = write_torrent(&folder).await;
            std::fs::remove_dir_all(&folder).unwrap();
            state.add(torrent.to_str().unwrap()).await.unwrap();
            let handle = state.loaded_handle(&info_hash).unwrap();
            handle.wait_until_initialized().await.unwrap();
            for path in &paths {
                std::fs::write(path, &song).unwrap();
            }
            restart(state, &info_hash).await;
            let files = state.options(&info_hash).unwrap().files;
            Self {
                state,
                folder,
                info_hash,
                song,
                names: [0, 1].map(|id| files[id].path.clone()),
            }
        }

        async fn choose(&self, only_files: Option<Vec<usize>>) -> anyhow::Result<TorrentView> {
            let settings = TorrentSettings {
                only_files,
                ..Default::default()
            };
            self.state
                .update_settings(&self.info_hash, settings)
                .await?;
            let handle = self.state.loaded_handle(&self.info_hash)?;
            handle.wait_until_initialized().await?;
            Ok(self.state.list(Slot::now())?.remove(0))
        }

        /// Loses the end of the second song and hides it. Returns what is left of it.
        async fn hide_second(&self) -> Vec<u8> {
            let mut partial = self.song.clone();
            partial[PIECE as usize / 2..].fill(0);
            std::fs::write(self.folder.join(&self.names[1]), &partial).unwrap();
            restart(self.state, &self.info_hash).await;
            let view = self.choose(Some(vec![0])).await.unwrap();
            assert_eq!(view.state, TorrentState::Seeding);
            partial
        }
    }

    #[test]
    fn hides_a_file_that_is_not_chosen_any_more_until_it_is_chosen_again() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("choose").await;
            let state = offline_state(&show.dir).await;
            let album = Album::new(&state, &show.dir).await;
            let [first, second] = &album.names;

            let view = album.choose(Some(vec![0])).await.unwrap();
            assert_eq!(view.state, TorrentState::Seeding);
            assert_eq!(names(&album.folder), ["1.mp3", "2.mp3"]);
            let view = album.choose(None).await.unwrap();
            assert_eq!(view.state, TorrentState::Seeding);

            let partial = album.hide_second().await;
            assert!(!album.folder.join(second).exists());
            let content = std::fs::read(album.folder.join(first)).unwrap();
            assert_eq!(content, album.song);

            let moved = show.dir.join("moved");
            std::fs::create_dir(&moved).unwrap();
            state.move_files(&album.info_hash, &moved).await.unwrap();
            assert!(!album.folder.exists());

            let moved = moved.join("album");
            change_unnoticed(&moved.join(first));
            let view = album.choose(None).await.unwrap();
            assert_eq!(view.state, TorrentState::Downloading);
            assert_eq!(view.progress_bytes, 2 * u64::from(PIECE));
            assert_eq!(names(&moved), ["1.mp3", "2.mp3"]);
            assert_eq!(std::fs::read(moved.join(second)).unwrap(), partial);
        });
    }

    #[test]
    fn leaves_a_file_that_is_in_the_place_of_a_hidden_one() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("taken").await;
            let state = offline_state(&show.dir).await;
            let album = Album::new(&state, &show.dir).await;
            let [first, second] = &album.names;
            album.hide_second().await;
            let mine = album.folder.join(second);
            std::fs::write(&mine, "mine").unwrap();

            let Err(error) = album.choose(None).await else {
                panic!("it was chosen");
            };
            assert!(error.to_string().contains("is already there"), "{error}");
            let settings = state.options(&album.info_hash).unwrap().settings;
            assert_eq!(settings.only_files, Some(vec![0]));

            let moved = show.dir.join("moved");
            std::fs::create_dir(&moved).unwrap();
            state.move_files(&album.info_hash, &moved).await.unwrap();
            assert_eq!(std::fs::read(&mine).unwrap(), b"mine");
            assert!(!album.folder.join(first).exists());

            let mine = moved.join("album").join(second);
            std::fs::write(&mine, "mine").unwrap();
            state.remove(&album.info_hash, true).await.unwrap();
            assert_eq!(names(mine.parent().unwrap()), [second.to_str().unwrap()]);
            assert_eq!(std::fs::read(&mine).unwrap(), b"mine");
        });
    }

    #[test]
    fn does_not_start_over_a_file_that_is_in_the_place_of_a_hidden_one() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("taken-start").await;
            let state = offline_state(&show.dir).await;
            let album = Album::new(&state, &show.dir).await;
            let info_hash = &album.info_hash;
            album.hide_second().await;
            let mine = album.folder.join(&album.names[1]);
            std::fs::write(&mine, "mine").unwrap();

            // As if the app had ended while the file was being chosen.
            let settings = TorrentSettings::default();
            state.db.set_settings(info_hash, &settings).unwrap();
            let handle = state.loaded_handle(info_hash).unwrap();
            state.unload(&handle).await.unwrap();
            let error = state.load(info_hash, Start::default()).await.unwrap_err();

            assert!(error.to_string().contains("is already there"), "{error}");
            assert_eq!(std::fs::read(&mine).unwrap(), b"mine");
            std::fs::remove_file(&mine).unwrap();
            state.load(info_hash, Start::default()).await.unwrap();
            assert!(mine.exists());
        });
    }

    #[test]
    fn never_hides_the_files_it_reused() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("reused").await;
            let Show {
                state, info_hash, ..
            } = &show;
            let episode = show.dir.join("show/2.mkv");
            let mut partial = std::fs::read(&episode).unwrap();
            partial[PIECE as usize..].fill(0);
            std::fs::write(&episode, &partial).unwrap();
            restart(state, info_hash).await;
            let files = state.options(info_hash).unwrap().files;
            let first = files.iter().find(|file| file.path.ends_with("1.mkv"));

            let settings = TorrentSettings {
                only_files: Some(vec![first.unwrap().id]),
                ..Default::default()
            };
            state.update_settings(info_hash, settings).await.unwrap();
            show.handle().wait_until_initialized().await.unwrap();
            assert_eq!(show.view().state, TorrentState::Seeding);
            state.remove(info_hash, false).await.unwrap();

            assert_eq!(names(&show.dir.join("show")), ["1.mkv", "2.mkv"]);
            assert_eq!(std::fs::read(&episode).unwrap(), partial);
        });
    }

    #[test]
    fn never_hides_the_files_that_another_torrent_uses() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("shared-hide").await;
            let state = offline_state(&show.dir).await;
            let album = Album::new(&state, &show.dir).await;
            std::fs::write(album.folder.join("3.mp3"), &album.song).unwrap();
            let (torrent, other) = write_torrent(&album.folder).await;
            add_over_its_files(&state, &torrent, &other).await;

            let partial = album.hide_second().await;

            let second = album.folder.join(&album.names[1]);
            assert_eq!(std::fs::read(second).unwrap(), partial);
        });
    }

    #[test]
    fn deletes_what_it_hid_of_a_torrent_that_is_not_loaded() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("hidden-unloaded").await;
            let state = offline_state(&show.dir).await;
            let album = Album::new(&state, &show.dir).await;
            album.hide_second().await;
            assert_eq!(names(&album.folder).len(), 2);
            let handle = state.loaded_handle(&album.info_hash).unwrap();
            state.unload(&handle).await.unwrap();

            state.remove(&album.info_hash, false).await.unwrap();

            let first = album.names[0].to_str().unwrap();
            assert_eq!(names(&album.folder), [first]);
        });
    }

    #[test]
    fn moves_the_files_of_a_torrent_to_another_folder() {
        tauri::async_runtime::block_on(async {
            let mut show = Show::new("move").await;
            let movie_hash = show.add_unfinished("movie.mkv", 3).await;
            let [first, second] = ["first", "second"].map(|name| show.dir.join(name));
            for folder in [&first, &second] {
                std::fs::create_dir(folder).unwrap();
            }
            // As those of the first versions.
            show.state.db.set_folder(&show.info_hash, None).unwrap();
            restart(&show.state, &show.info_hash).await;
            change_unnoticed(&show.dir.join("show/2.mkv"));

            for (from, to) in [(&show.dir, &first), (&first, &second)] {
                let state = &show.state;
                for info_hash in [&show.info_hash, &movie_hash] {
                    let options = state.options(info_hash).unwrap();
                    assert_eq!(options.folder, *from);
                    let limit = options.settings.download_limit.map_or(PIECE, |_| 2 * PIECE);
                    let settings = TorrentSettings {
                        download_limit: NonZeroU32::new(limit),
                        ..options.settings
                    };
                    state.update_settings(info_hash, settings).await.unwrap();
                    state.move_files(info_hash, to).await.unwrap();
                    restart(state, info_hash).await;
                    assert_eq!(state.options(info_hash).unwrap().folder, *to);
                }
                let views = state.list(Slot::now()).unwrap().into_iter();
                let states: Vec<_> = views.map(|view| view.state).collect();
                assert_eq!(states, [TorrentState::Seeding, TorrentState::Downloading]);
                assert_eq!(names(to), ["movie.mkv", "show"]);
                assert_eq!(names(&to.join("show")), ["1.mkv", "2.mkv"]);
                assert!(!from.join("show").exists());
                assert!(!from.join("movie.mkv").exists());
                // The second time, as if it was another disk.
                show.state.rename = |_, _| Err(ErrorKind::CrossesDevices.into());
            }
            assert!(first.exists());
        });
    }

    #[test]
    fn leaves_the_torrent_where_it_was_if_it_cannot_be_moved() {
        tauri::async_runtime::block_on(async {
            let mut show = Show::new("move-fails").await;
            show.state.rename = |_, _| Err(ErrorKind::CrossesDevices.into());
            let Show {
                state, info_hash, ..
            } = &show;
            let folder = show.dir.join("other");
            let move_files = async |folder: &Path| {
                let moved = state.move_files(info_hash, folder).await;
                let error = moved.unwrap_err().to_string();
                show.handle().wait_until_initialized().await.unwrap();
                assert_eq!(show.view().state, TorrentState::Seeding);
                assert_eq!(names(&show.dir.join("show")), ["1.mkv", "2.mkv"]);
                error
            };

            assert!(move_files(&show.dir).await.contains("already in"));
            assert!(move_files(&folder).await.contains("is not there"));

            std::fs::create_dir_all(folder.join("show")).unwrap();
            std::fs::write(folder.join("show/2.mkv"), "mine").unwrap();
            assert!(move_files(&folder).await.contains("already there"));
            assert_eq!(names(&folder.join("show")), ["2.mkv"]);

            std::fs::remove_dir_all(folder.join("show")).unwrap();
            state.closing.store(true, Ordering::Relaxed);
            assert!(move_files(&folder).await.contains("closed"));
            assert_eq!(names(&folder), [""; 0]);
        });
    }

    #[test]
    fn does_not_take_the_files_of_another_torrent() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("shared").await;
            let Show {
                state, info_hash, ..
            } = &show;
            let folder = show.dir.join("show");
            std::fs::write(folder.join("3.mkv"), vec![3; PIECE as usize]).unwrap();
            let (torrent, other) = write_torrent(&folder).await;
            add_over_its_files(state, &torrent, &other).await;
            let new_folder = show.dir.join("other");
            std::fs::create_dir(&new_folder).unwrap();

            let error = state.move_files(info_hash, &new_folder).await.unwrap_err();
            assert!(error.to_string().contains("(show) also uses"), "{error}");
            assert_eq!(names(&folder), ["1.mkv", "2.mkv", "3.mkv"]);
            assert_eq!(show.view().state, TorrentState::Seeding);

            state.remove(&other, false).await.unwrap();
            state.move_files(info_hash, &new_folder).await.unwrap();
            assert_eq!(names(&folder), ["3.mkv"]);
        });
    }

    #[cfg(unix)]
    #[test]
    fn does_not_take_the_files_that_another_torrent_uses_through_a_link() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("shared-link").await;
            let Show {
                state, info_hash, ..
            } = &show;
            let folder = show.dir.join("show");
            std::fs::write(folder.join("3.mkv"), vec![3; PIECE as usize]).unwrap();
            let (torrent, other) = write_torrent(&folder).await;
            let [link, new_folder] = ["link", "other"].map(|name| show.dir.join(name));
            std::os::unix::fs::symlink(&show.dir, &link).unwrap();
            state.set_download_folder(link).unwrap();
            add_over_its_files(state, &torrent, &other).await;
            std::fs::create_dir(&new_folder).unwrap();

            let error = state.move_files(info_hash, &new_folder).await.unwrap_err();

            assert!(error.to_string().contains("(show) also uses"), "{error}");
            assert_eq!(names(&folder), ["1.mkv", "2.mkv", "3.mkv"]);
        });
    }

    async fn wait_until(done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done() {
            assert!(Instant::now() < deadline, "it takes too long");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Waits until every file of the torrent was copied.
    async fn wait_for_the_copy(show: &Show) -> TorrentView {
        let is_copied = |view: TorrentView| {
            view.state == TorrentState::Moving && view.total_bytes == Some(view.progress_bytes)
        };
        wait_until(|| is_copied(show.view())).await;
        show.view()
    }

    fn wait_for(done: &AtomicBool) {
        tauri::async_runtime::block_on(wait_until(|| done.load(Ordering::Relaxed)));
    }

    #[test]
    fn waits_for_the_files_that_are_being_copied() {
        static SEEN: AtomicBool = AtomicBool::new(false);
        tauri::async_runtime::block_on(async {
            let mut show = Show::new("copying").await;
            show.state.rename = |_, _| Err(ErrorKind::CrossesDevices.into());
            show.state.copy = |relocation, done, closing| {
                let copied = relocation.copy(done, closing);
                wait_for(&SEEN);
                copied
            };
            let Show {
                state, info_hash, ..
            } = &show;
            let movie_hash = show.add_unfinished("movie.mkv", 3).await;
            state.set_app_settings(&schedule(SlotMode::Active)).unwrap();
            tick(state).await;
            let folder = show.dir.join("other");
            std::fs::create_dir(&folder).unwrap();

            let watch = async {
                let view = wait_for_the_copy(&show).await;
                assert_eq!(view.kind, FileKind::Folder);
                assert_eq!(view.progress_bytes, 3 * u64::from(PIECE));
                assert_eq!(view.error, None);
                let movie = vec![3; PIECE as usize];
                std::fs::write(show.dir.join("movie.mkv"), movie).unwrap();
                restart(state, &movie_hash).await;
                let now = Instant::now();
                let waiting = Tick {
                    step: Step::Wait,
                    keep_awake: true,
                };
                assert_eq!(state.tick(Slot::now(), now).await.unwrap(), waiting);
                assert!(state.remove(info_hash, false).await.is_err());
                SEEN.store(true, Ordering::Relaxed);
            };
            let (moved, ()) = tokio::join!(state.move_files(info_hash, &folder), watch);

            moved.unwrap();
            show.handle().wait_until_initialized().await.unwrap();
            assert_eq!(tick(state).await, Step::CountdownStarted);
        });
    }

    #[test]
    fn does_not_load_a_torrent_over_files_that_are_being_copied() {
        static SEEN: AtomicBool = AtomicBool::new(false);
        tauri::async_runtime::block_on(async {
            let mut show = Show::new("copying-shared").await;
            show.state.rename = |_, _| Err(ErrorKind::CrossesDevices.into());
            show.state.copy = |relocation, done, closing| {
                let copied = relocation.copy(done, closing);
                wait_for(&SEEN);
                copied
            };
            let Show {
                state, info_hash, ..
            } = &show;
            let (old, folder) = (show.dir.join("show"), show.dir.join("other"));
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(old.join("3.mkv"), vec![3; PIECE as usize]).unwrap();
            let (torrent, other) = write_torrent(&old).await;

            let watch = async {
                wait_for_the_copy(&show).await;
                state.add(torrent.to_str().unwrap()).await.unwrap();
                let over_the_old_ones = state.reuse_files(&other).await;
                state.change_folder(&other, &folder).await.unwrap();
                let over_the_copies = state.reuse_files(&other).await;
                SEEN.store(true, Ordering::Relaxed);
                [over_the_old_ones, over_the_copies]
            };
            let (moved, loaded) = tokio::join!(state.move_files(info_hash, &folder), watch);

            moved.unwrap();
            for result in loaded {
                let error = result.unwrap_err().to_string();
                assert!(error.contains("wait until the files of show"), "{error}");
            }
            assert_eq!(names(&old), ["3.mkv"]);
            assert_eq!(names(&folder.join("show")), ["1.mkv", "2.mkv"]);
            state.reuse_files(&other).await.unwrap();
        });
    }

    #[test]
    fn does_not_move_a_torrent_to_where_another_is_being_copied() {
        static SEEN: AtomicBool = AtomicBool::new(false);
        tauri::async_runtime::block_on(async {
            let mut show = Show::new("copying-there").await;
            show.state.rename = |_, _| Err(ErrorKind::CrossesDevices.into());
            show.state.copy = |relocation, done, closing| {
                wait_for(&SEEN);
                relocation.copy(done, closing)
            };
            let Show {
                state, info_hash, ..
            } = &show;
            let [season, folder] = ["season", "other"].map(|name| show.dir.join(name));
            std::fs::create_dir(&folder).unwrap();
            std::fs::create_dir_all(season.join("show")).unwrap();
            for name in ["2.mkv", "3.mkv"] {
                std::fs::write(season.join("show").join(name), "another").unwrap();
            }
            let (torrent, other) = write_torrent(&season.join("show")).await;
            state.set_download_folder(season.clone()).unwrap();
            add_over_its_files(state, &torrent, &other).await;

            let watch = async {
                wait_until(|| show.view().state == TorrentState::Moving).await;
                let moved = state.move_files(&other, &folder).await;
                SEEN.store(true, Ordering::Relaxed);
                moved.unwrap_err().to_string()
            };
            let (moved, error) = tokio::join!(state.move_files(info_hash, &folder), watch);

            moved.unwrap();
            assert!(error.contains("wait until the files of show"), "{error}");
            assert!(state.loaded_handle(&other).is_ok());
            assert_eq!(names(&season.join("show")), ["2.mkv", "3.mkv"]);
            assert_eq!(names(&folder.join("show")), ["1.mkv", "2.mkv"]);
        });
    }

    #[test]
    fn saves_the_other_torrents_before_it_undoes_a_copy() {
        static SAVED: AtomicBool = AtomicBool::new(false);
        tauri::async_runtime::block_on(async {
            let mut show = Show::new("close-copying").await;
            show.state.rename = |_, _| Err(ErrorKind::CrossesDevices.into());
            show.state.copy = |relocation, done, closing| {
                let mut copied = relocation.copy(done, &AtomicBool::default())?;
                wait_for(closing);
                wait_for(&SAVED);
                copied.undo()?;
                bail!("Dandelion was closed");
            };
            let Show {
                state, info_hash, ..
            } = &show;
            let movie_hash = show.add_unfinished("movie.mkv", 3).await;
            let folder = show.dir.join("other");
            std::fs::create_dir(&folder).unwrap();

            let close = async {
                wait_for_the_copy(&show).await;
                assert_eq!(state.db.resume(&movie_hash).unwrap(), None);
                state.close().await;
                assert_eq!(names(&folder), [""; 0]);
            };
            let watch = async {
                wait_until(|| state.db.resume(&movie_hash).unwrap().is_some()).await;
                tick(state).await;
                let movie = state.loaded_handle(&movie_hash).unwrap();
                assert!(movie.is_paused());
                SAVED.store(true, Ordering::Relaxed);
            };
            let moving = state.move_files(info_hash, &folder);
            let (moved, (), ()) = tokio::join!(moving, close, watch);

            assert!(moved.unwrap_err().to_string().contains("closed"));
            assert_eq!(names(&show.dir.join("show")), ["1.mkv", "2.mkv"]);
        });
    }

    #[test]
    fn does_not_check_the_copies_if_only_their_dates_changed() {
        static COPY: OnceLock<PathBuf> = OnceLock::new();
        tauri::async_runtime::block_on(async {
            let mut show = Show::new("dates").await;
            let [first, second] = ["first", "second"].map(|name| show.dir.join(name));
            for folder in [&first, &second] {
                std::fs::create_dir(folder).unwrap();
            }
            tick(&show.state).await;
            COPY.set(first.join("show/2.mkv")).unwrap();
            show.state.rename = |_, _| Err(ErrorKind::CrossesDevices.into());
            show.state.copy = |relocation, done, closing| {
                let copied = relocation.copy(done, closing)?;
                let copy = fs::File::options().write(true).open(COPY.get().unwrap())?;
                copy.set_modified(std::time::UNIX_EPOCH)?;
                Ok(copied)
            };
            let info_hash = &show.info_hash;
            show.state.move_files(info_hash, &first).await.unwrap();
            change_unnoticed(COPY.get().unwrap());
            restart(&show.state, info_hash).await;
            assert_eq!(show.view().state, TorrentState::Seeding);

            show.state.copy = Relocation::copy;
            let file = fs::File::options().write(true).open(COPY.get().unwrap());
            let now = std::time::SystemTime::now();
            file.unwrap().set_modified(now).unwrap();
            show.state.move_files(info_hash, &second).await.unwrap();
            show.handle().wait_until_initialized().await.unwrap();
            assert_eq!(show.view().progress_bytes, 2 * u64::from(PIECE));
        });
    }

    #[test]
    fn adds_a_torrent_only_once() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("twice").await;

            let error = show
                .state
                .add(show.torrent_path.to_str().unwrap())
                .await
                .unwrap_err();

            assert_eq!(error.to_string(), "this torrent is already in the list");
            assert_eq!(show.state.list(Slot::now()).unwrap().len(), 1);
        });
    }

    #[test]
    fn rejects_files_that_are_not_torrents() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("invalid").await;
            let too_large = show.dir.join("large.torrent");
            std::fs::File::create(&too_large)
                .unwrap()
                .set_len(MAX_TORRENT_FILE_BYTES + 1)
                .unwrap();

            let add = async |path: &Path| show.state.add(path.to_str().unwrap()).await;
            let error = add(&too_large).await.unwrap_err();
            assert!(error.to_string().contains("too large"), "{error}");
            assert!(add(&show.dir.join("show/1.mkv")).await.is_err());
            assert!(add(&show.dir.join("missing.torrent")).await.is_err());
            assert_eq!(show.state.list(Slot::now()).unwrap().len(), 1);
        });
    }

    /// librqbit refuses `..`, but not with the byte order mark that it drops when it reads the name.
    #[test]
    fn rejects_a_torrent_that_writes_outside_its_folder() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("outside").await;
            let notes = show.dir.join("notes.txt");
            std::fs::write(&notes, "mine").unwrap();
            let up = b"5:\xEF\xBB\xBF..";
            let torrent = [
                b"d4:infod5:filesld6:lengthi4e4:pathl3:new".as_slice(),
                up,
                up,
                b"9:notes.txteed6:lengthi1e4:pathl1:aeee",
                b"4:name4:pack12:piece lengthi16384e6:pieces20:",
                &[0; 20],
                b"ee",
            ]
            .concat();
            let path = show.dir.join("outside.torrent");
            std::fs::write(&path, torrent).unwrap();

            let error = show.state.add(path.to_str().unwrap()).await.unwrap_err();

            assert!(error.to_string().contains("unsafe file path"), "{error}");
            assert_eq!(std::fs::read_to_string(&notes).unwrap(), "mine");
            assert_eq!(show.state.list(Slot::now()).unwrap().len(), 1);
        });
    }

    /// Answers every HTTP request with `body`, and returns the address.
    fn serve(status: &'static str, body: Vec<u8>) -> String {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                BufReader::new(&stream)
                    .lines()
                    .map_while(Result::ok)
                    .take_while(|line| !line.is_empty())
                    .for_each(drop);
                let length = body.len();
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
                );
                // The client hangs up on a body that is too large.
                let _ = stream
                    .write_all(head.as_bytes())
                    .and_then(|()| stream.write_all(&body));
            }
        });
        format!("http://{address}")
    }

    #[test]
    fn adds_the_torrent_file_a_link_leads_to() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("url").await;
            let state = offline_state(&show.dir).await;
            let torrent_file = std::fs::read(&show.torrent_path).unwrap();

            state
                .add_link(&serve("200 OK", torrent_file))
                .await
                .unwrap();

            let added = state.db.list().unwrap();
            assert_eq!(added.len(), 1);
            assert_eq!(added[0].info_hash, show.info_hash);
        });
    }

    #[test]
    fn rejects_links_that_do_not_lead_to_a_new_torrent() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("links").await;
            let too_large = vec![0; MAX_TORRENT_FILE_BYTES as usize + 1];
            let magnet = format!("magnet:?xt=urn:btih:{}", show.info_hash);
            let cases = [
                (serve("200 OK", too_large), "too large"),
                (serve("404 Not Found", Vec::new()), "404"),
                (serve("200 OK", b"<html>".to_vec()), "not the address"),
                ("ftp://example.com/a.torrent".to_owned(), "unsupported URL"),
                ("magnet:?dn=nothing".to_owned(), "magnet"),
                (format!("magnet:?xt=urn:btmh:1220{}", "a".repeat(64)), "v2"),
                (magnet, ALREADY_ADDED),
                (show.info_hash.clone(), ALREADY_ADDED),
            ];

            for (link, expected) in cases {
                let error = to_message(show.state.add_link(&link).await.unwrap_err());
                assert!(error.contains(expected), "{link}: {error}");
            }
            assert_eq!(show.state.list(Slot::now()).unwrap().len(), 1);
        });
    }

    /// Shares the files of `show`. Returns the session that does it and a magnet link that leads to it.
    async fn share(show: &Show) -> (Arc<Session>, String) {
        let seeder = Session::new_with_opts(
            show.dir.clone(),
            SessionOptions {
                dht: None,
                disable_local_service_discovery: true,
                listen: Some(ListenerOptions {
                    listen_addr: (Ipv4Addr::LOCALHOST, 0).into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let torrent_file = show.state.db.torrent_file(&show.info_hash).unwrap();
        let options = AddTorrentOptions {
            overwrite: true,
            output_folder: Some(to_text(&show.dir.join("show")).unwrap()),
            ..Default::default()
        };
        seeder
            .add_torrent(AddTorrent::from_bytes(torrent_file), Some(options))
            .await
            .unwrap();
        let port = seeder.listen_addr().unwrap().port();
        (seeder, magnet(&show.info_hash, port))
    }

    /// A link whose tracker sends to the peer that listens in `port`.
    fn magnet(info_hash: &str, port: u16) -> String {
        let mut peers = b"d8:intervali60e5:peers6:".to_vec();
        peers.extend(Ipv4Addr::LOCALHOST.octets());
        peers.extend(port.to_be_bytes());
        peers.push(b'e');
        let tracker = serve("200 OK", peers);
        format!("magnet:?xt=urn:btih:{info_hash}&tr={tracker}/")
    }

    /// Loads a torrent as the app does when it starts, without saving its progress first.
    async fn restart(state: &AppState, info_hash: &str) {
        let handle = state.loaded_handle(info_hash).unwrap();
        handle.wait_until_initialized().await.unwrap();
        let paused = handle.is_paused();
        let id = handle.id().into();
        state.session.delete(id, false).await.unwrap();
        let start = Start {
            paused,
            ..Default::default()
        };
        state.load(info_hash, start).await.unwrap();
        let handle = state.loaded_handle(info_hash).unwrap();
        handle.wait_until_initialized().await.unwrap();
    }

    fn names(folder: &Path) -> Vec<String> {
        let entries = std::fs::read_dir(folder).unwrap();
        let mut names: Vec<_> = entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Changes a file so that only reading it tells that it is not the same.
    fn change_unnoticed(file: &Path) {
        let modified = file.metadata().unwrap().modified().unwrap();
        let mut content = std::fs::read(file).unwrap();
        content[0] ^= 1;
        std::fs::write(file, content).unwrap();
        let file = fs::File::options().write(true).open(file).unwrap();
        file.set_modified(modified).unwrap();
    }

    async fn tick_until(state: &AppState, expected: TorrentState) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            tick(state).await;
            let view = state.list(Slot::now()).unwrap().remove(0);
            if view.state == expected {
                return;
            }
            let TorrentView { state, error, .. } = view;
            assert!(Instant::now() < deadline, "{state:?}, {error:?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// The state of an app whose downloads go to an empty folder inside `show`.
    async fn receiver(show: &Show) -> AppState {
        let received = show.dir.join("received");
        std::fs::create_dir(&received).unwrap();
        offline_state(&received).await
    }

    #[test]
    fn downloads_a_magnet_link_and_can_load_it_again() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("magnet").await;
            let (_seeder, magnet) = share(&show).await;
            let state = receiver(&show).await;
            let later = show.dir.join("later");
            std::fs::create_dir(&later).unwrap();

            state.add_link(&magnet).await.unwrap();
            state.set_download_folder(later).unwrap();

            tick_until(&state, TorrentState::Seeding).await;
            assert_eq!(state.db.list().unwrap()[0].name, "show");
            let received = std::fs::read(show.dir.join("received/show/2.mkv")).unwrap();
            assert_eq!(received, vec![2; 2 * PIECE as usize]);

            restart(&state, &show.info_hash).await;
        });
    }

    #[test]
    fn downloads_only_the_files_a_magnet_link_asks_for() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("magnet-files").await;
            let (_seeder, magnet) = share(&show).await;
            let files = show.state.options(&show.info_hash).unwrap().files;
            let smallest = files.iter().min_by_key(|file| file.bytes).unwrap().id;
            let state = receiver(&show).await;

            state
                .add_link(&format!("{magnet}&so={smallest}"))
                .await
                .unwrap();

            tick_until(&state, TorrentState::Seeding).await;
            let view = state.list(Slot::now()).unwrap().remove(0);
            assert_eq!(view.total_bytes, Some(u64::from(PIECE)));
            let settings = state.options(&show.info_hash).unwrap().settings;
            assert_eq!(settings.only_files, Some(vec![smallest]));
            let folder = show.dir.join("received/show");
            assert!(!folder.join("2.mkv").exists());

            state.remove(&show.info_hash, false).await.unwrap();
            assert_eq!(names(&folder), ["1.mkv"]);
        });
    }

    #[test]
    fn keeps_looking_for_the_files_of_a_magnet_link_after_a_restart() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("search").await;
            let (_seeder, magnet) = share(&show).await;
            let db_path = show.dir.join("torrents.db");
            let received = show.dir.join("received");
            std::fs::create_dir(&received).unwrap();
            let open = async || AppState {
                db: Db::open(&db_path).unwrap(),
                ..offline_state(&received).await
            };
            let state = open().await;

            state
                .add_link(&format!("{magnet}&dn=Some+show"))
                .await
                .unwrap();
            let tick_now = state.tick(Slot::now(), Instant::now()).await.unwrap();

            let view = state.list(Slot::now()).unwrap().remove(0);
            assert_eq!(view.state, TorrentState::Searching);
            assert_eq!(view.name, "Some show");
            assert_eq!(view.total_bytes, None);
            assert_eq!(view.error, None);
            assert!(!tick_now.keep_awake);

            drop(state);
            let state = open().await;
            state.load_stored().await.unwrap();
            let view = state.list(Slot::now()).unwrap().remove(0);
            assert_eq!(view.state, TorrentState::Searching);
            tick_until(&state, TorrentState::Seeding).await;
            let view = state.list(Slot::now()).unwrap().remove(0);
            assert_eq!(view.name, "show");
            assert_eq!(view.total_bytes, Some(3 * u64::from(PIECE)));
            assert!(received.join("show/1.mkv").is_file());
            assert!(state.searches().is_empty());
        });
    }

    #[test]
    fn asks_again_the_peers_that_did_not_send_the_list_of_files() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("rounds").await;
            let (seeder, _) = share(&show).await;
            let sharing = (Ipv4Addr::LOCALHOST, seeder.listen_addr().unwrap().port());
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            std::thread::spawn(move || {
                let _silent = listener.accept().unwrap();
                for stream in listener.incoming() {
                    let (peer, seeder) = (stream.unwrap(), TcpStream::connect(sharing).unwrap());
                    let copies = [
                        (peer.try_clone().unwrap(), seeder.try_clone().unwrap()),
                        (seeder, peer),
                    ];
                    for (mut from, mut to) in copies {
                        std::thread::spawn(move || std::io::copy(&mut from, &mut to));
                    }
                }
            });
            let state = receiver(&show).await;

            let round = Duration::from_secs(1);
            let link = magnet(&show.info_hash, port);
            let search = search(state.session.clone(), link, round);
            let found = tokio::time::timeout(Duration::from_secs(30), search).await;

            let found = found.unwrap().unwrap();
            assert_eq!(found.info_hash.as_string(), show.info_hash);
        });
    }

    #[test]
    fn stops_looking_for_the_files_of_a_removed_magnet_link() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("search-removed").await;
            let silent = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let link = magnet(&show.info_hash, silent.local_addr().unwrap().port());
            let state = receiver(&show).await;
            state.add_link(&link).await.unwrap();
            tick(&state).await;
            assert_eq!(state.searches().len(), 1);
            let (mut peer, _) = silent.accept().unwrap();

            let add = state.add(show.torrent_path.to_str().unwrap()).await;
            assert_eq!(add.unwrap_err().to_string(), ALREADY_ADDED);
            let add = state.add_link(&show.info_hash).await;
            assert_eq!(add.unwrap_err().to_string(), ALREADY_ADDED);
            let pause = state.set_paused(&show.info_hash, true, Slot::now());
            assert!(pause.await.is_err());
            state.remove(&show.info_hash, false).await.unwrap();

            tick(&state).await;
            assert!(state.searches().is_empty());
            assert!(state.list(Slot::now()).unwrap().is_empty());
            let timeout = Duration::from_secs(5);
            peer.set_read_timeout(Some(timeout)).unwrap();
            let closed = peer.read_to_end(&mut Vec::new());
            assert!(closed.is_ok(), "the search goes on: {closed:?}");
        });
    }

    #[test]
    fn shows_why_a_magnet_link_cannot_be_downloaded() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("search-fails").await;
            let (_seeder, magnet) = share(&show).await;
            let state = receiver(&show).await;
            state.add_link(&format!("{magnet}&so=99")).await.unwrap();

            tick_until(&state, TorrentState::Error).await;

            for _ in 0..2 {
                let view = state.list(Slot::now()).unwrap().remove(0);
                assert_eq!(view.state, TorrentState::Error);
                assert_eq!(view.total_bytes, None);
                assert!(view.error.is_some());
                assert!(state.searches().is_empty());
                tick(&state).await;
            }
            state.remove(&show.info_hash, false).await.unwrap();
            state.add_link(&magnet).await.unwrap();
            let view = state.list(Slot::now()).unwrap().remove(0);
            assert_eq!(view.state, TorrentState::Searching);
        });
    }

    #[test]
    fn asks_before_a_magnet_link_overwrites_files() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("search-asks").await;
            let (_seeder, magnet) = share(&show).await;
            let state = receiver(&show).await;
            let episode = show.dir.join("received/show/1.mkv");
            std::fs::create_dir(episode.parent().unwrap()).unwrap();
            std::fs::write(&episode, "notes").unwrap();

            state.add_link(&magnet).await.unwrap();
            tick_until(&state, TorrentState::Asking).await;

            assert_eq!(std::fs::read(&episode).unwrap(), b"notes");
            assert!(!show.dir.join("received/show/2.mkv").exists());
            let view = state.list(Slot::now()).unwrap().remove(0);
            assert_eq!(view.total_bytes, Some(3 * u64::from(PIECE)));
            state.reuse_files(&show.info_hash).await.unwrap();
            tick_until(&state, TorrentState::Seeding).await;
            assert_eq!(std::fs::read(&episode).unwrap(), vec![1; PIECE as usize]);
        });
    }

    #[test]
    fn asks_before_overwriting_a_file_that_is_already_there() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("asks").await;
            let state = receiver(&show).await;
            let movie = show.dir.join("movie.mkv");
            std::fs::write(&movie, vec![3; PIECE as usize]).unwrap();
            let (torrent, info_hash) = write_torrent(&movie).await;
            let existing = show.dir.join("received/movie.mkv");
            let notes = vec![9; 2 * PIECE as usize];
            std::fs::write(&existing, &notes).unwrap();

            state.add(torrent.to_str().unwrap()).await.unwrap();

            for _ in 0..2 {
                let view = state.list(Slot::now()).unwrap().remove(0);
                assert_eq!(view.state, TorrentState::Asking);
                let error = view.error.unwrap();
                assert!(error.starts_with("movie.mkv is already in"), "{error}");
                let tick_now = state.tick(Slot::now(), Instant::now()).await.unwrap();
                assert!(!tick_now.keep_awake);
                // As when the app is opened again.
                let load = state.load(&info_hash, Start::default());
                assert!(load.await.is_err());
                assert_eq!(std::fs::read(&existing).unwrap(), notes);
            }

            state.reuse_files(&info_hash).await.unwrap();

            let handle = state.loaded_handle(&info_hash).unwrap();
            handle.wait_until_initialized().await.unwrap();
            let length = existing.metadata().unwrap().len();
            assert_eq!(length, u64::from(PIECE));
            assert!(state.reuse_files(&info_hash).await.is_err());
            // It does not ask about its own files.
            let id = handle.id().into();
            state.session.delete(id, false).await.unwrap();
            state.load(&info_hash, Start::default()).await.unwrap();
        });
    }

    #[cfg(unix)]
    #[test]
    fn does_not_remember_as_reused_the_files_it_could_not_reuse() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("reuse-fails").await;
            let state = receiver(&show).await;
            let movie = show.dir.join("movie.mkv");
            std::fs::write(&movie, vec![3; PIECE as usize]).unwrap();
            let (torrent, info_hash) = write_torrent(&movie).await;
            let existing = show.dir.join("received/movie.mkv");
            std::fs::write(&existing, "notes").unwrap();
            std::fs::set_permissions(&existing, Permissions::from_mode(0o444)).unwrap();
            state.add(torrent.to_str().unwrap()).await.unwrap();

            let error = to_message(state.reuse_files(&info_hash).await.unwrap_err());

            assert!(error.contains("Permission denied"), "{error}");
            let stored = state.db.torrent(&info_hash).unwrap();
            assert!(!stored.started && !stored.reused);
        });
    }

    #[test]
    fn downloads_to_another_folder_instead_of_overwriting() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("another-folder").await;
            let state = offline_state(&show.dir).await;
            let info_hash = &show.info_hash;
            state
                .add(show.torrent_path.to_str().unwrap())
                .await
                .unwrap();
            let [taken, blocked, empty] = ["taken", "blocked", "empty"].map(|name| {
                let folder = show.dir.join(name);
                std::fs::create_dir(&folder).unwrap();
                folder
            });
            std::fs::create_dir(taken.join("show")).unwrap();
            std::fs::write(taken.join("show/2.mkv"), "notes").unwrap();
            std::fs::write(blocked.join("show"), "notes").unwrap();
            let asks_about = |folder: &Path| {
                let view = state.list(Slot::now()).unwrap().remove(0);
                assert_eq!(view.state, TorrentState::Asking);
                let (error, folder) = (view.error.unwrap(), folder.join("show"));
                assert!(error.contains(folder.to_str().unwrap()), "{error}");
                let stored = state.db.torrent(info_hash).unwrap();
                assert_eq!(stored.folder.as_deref(), folder.to_str());
                assert!(!stored.started);
            };
            asks_about(&show.dir);

            for folder in [&blocked, &show.dir.join("missing")] {
                assert!(state.change_folder(info_hash, folder).await.is_err());
                asks_about(&show.dir);
            }
            state.change_folder(info_hash, &taken).await.unwrap();
            asks_about(&taken);
            state.change_folder(info_hash, &empty).await.unwrap();

            let handle = state.loaded_handle(info_hash).unwrap();
            handle.wait_until_initialized().await.unwrap();
            assert_eq!(handle.output_folder(), empty.join("show"));
            assert!(state.change_folder(info_hash, &taken).await.is_err());
            state.remove(info_hash, true).await.unwrap();
            assert!(empty.exists());
            assert!(!empty.join("show").exists());
            assert!(!taken.join("show/1.mkv").exists());
            assert_eq!(std::fs::read(taken.join("show/2.mkv")).unwrap(), b"notes");
            let episode = std::fs::read(show.dir.join("show/1.mkv")).unwrap();
            assert_eq!(episode, vec![1; PIECE as usize]);
        });
    }

    #[cfg(unix)]
    #[test]
    fn still_asks_if_the_other_folder_is_read_only() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("read-only").await;
            let state = offline_state(&show.dir).await;
            let info_hash = &show.info_hash;
            state
                .add(show.torrent_path.to_str().unwrap())
                .await
                .unwrap();
            let read_only = show.dir.join("read-only");
            std::fs::create_dir(&read_only).unwrap();
            std::fs::set_permissions(&read_only, Permissions::from_mode(0o555)).unwrap();

            let change = state.change_folder(info_hash, &read_only).await;

            let error = to_message(change.unwrap_err());
            assert!(error.contains("Permission denied"), "{error}");
            let view = state.list(Slot::now()).unwrap().remove(0);
            assert_eq!(view.state, TorrentState::Asking);
            let stored = state.db.torrent(info_hash).unwrap();
            assert_eq!(stored.folder.as_deref(), show.dir.join("show").to_str());
            assert!(!stored.started);
        });
    }

    #[cfg(unix)]
    #[test]
    fn does_not_ask_about_the_files_of_an_attempt_that_failed() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("attempt-fails").await;
            let pack = show.dir.join("pack");
            std::fs::create_dir_all(pack.join("sub")).unwrap();
            std::fs::write(pack.join("1.mkv"), vec![3; PIECE as usize]).unwrap();
            std::fs::write(pack.join("sub/2.mkv"), vec![4; PIECE as usize]).unwrap();
            let torrent = write_torrent(&pack).await.0;
            let state = receiver(&show).await;
            let received = show.dir.join("received/pack");
            let sub = received.join("sub");
            std::fs::create_dir_all(&sub).unwrap();
            std::fs::set_permissions(&sub, Permissions::from_mode(0o555)).unwrap();

            let add = state.add(torrent.to_str().unwrap()).await;

            std::fs::set_permissions(&sub, Permissions::from_mode(0o755)).unwrap();
            let error = to_message(add.unwrap_err());
            assert!(error.contains("Permission denied"), "{error}");
            assert!(!received.join("1.mkv").exists());
            state.add(torrent.to_str().unwrap()).await.unwrap();
            assert!(state.unloaded().is_empty());
        });
    }

    #[test]
    fn asks_when_two_new_torrents_have_a_file_with_the_same_name() {
        let (show, state, torrents) = tauri::async_runtime::block_on(async {
            let show = Show::new("same-name").await;
            let mut torrents = Vec::new();
            for (folder, byte) in [("a", 3), ("b", 4)] {
                let movie = show.dir.join(folder).join("movie.mkv");
                std::fs::create_dir(movie.parent().unwrap()).unwrap();
                std::fs::write(&movie, vec![byte; PIECE as usize]).unwrap();
                torrents.push(write_torrent(&movie).await.0);
            }
            let state = receiver(&show).await;
            (show, state, torrents)
        });

        std::thread::scope(|scope| {
            for torrent in &torrents {
                let add = state.add(torrent.to_str().unwrap());
                scope.spawn(|| tauri::async_runtime::block_on(add).unwrap());
            }
        });

        let views = state.list(Slot::now()).unwrap();
        let asking = views
            .iter()
            .filter(|view| view.state == TorrentState::Asking);
        assert_eq!((views.len(), asking.count()), (2, 1));
        drop(show);
    }

    #[test]
    fn does_not_keep_a_torrent_file_that_could_not_be_added() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("add-fails").await;
            let state = receiver(&show).await;
            let in_the_way = show.dir.join("received/show/1.mkv");
            std::fs::create_dir_all(&in_the_way).unwrap();

            let path = show.torrent_path.to_str().unwrap();
            let error = to_message(state.add(path).await.unwrap_err());

            assert!(error.ends_with("1.mkv is a folder"), "{error}");
            assert!(state.list(Slot::now()).unwrap().is_empty());
            assert!(state.unloaded().is_empty());
            std::fs::remove_dir(&in_the_way).unwrap();
            state.add(path).await.unwrap();
        });
    }

    // Windows does not let a folder be renamed while its files are open.
    #[cfg(unix)]
    #[test]
    fn loads_a_torrent_again_when_its_disk_is_back() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("disk").await;
            let state = offline_state(&show.dir).await;
            let (disk, unplugged) = (show.dir.join("disk"), show.dir.join("unplugged"));
            std::fs::create_dir(&disk).unwrap();
            state.set_download_folder(disk.clone()).unwrap();
            std::fs::rename(show.dir.join("show"), disk.join("show")).unwrap();
            add_over_its_files(&state, &show.torrent_path, &show.info_hash).await;
            let view = || state.list(Slot::now()).unwrap().remove(0);
            let wait = async || {
                let handle = state.loaded_handle(&show.info_hash).unwrap();
                handle.wait_until_initialized().await.unwrap();
            };
            wait().await;
            assert_eq!(view().state, TorrentState::Seeding);

            std::fs::rename(&disk, &unplugged).unwrap();
            for _ in 0..2 {
                tick(&state).await;
                assert_eq!(view().state, TorrentState::Error);
                let error = view().error.unwrap();
                assert!(error.contains(disk.to_str().unwrap()), "{error}");
            }
            // As when the app is opened without the disk.
            assert!(state.load(&show.info_hash, Start::default()).await.is_err());
            assert!(!disk.exists());

            std::fs::rename(&unplugged, &disk).unwrap();
            tick(&state).await;
            wait().await;
            assert_eq!(view().state, TorrentState::Seeding);
            assert_eq!(
                state.automation_status(Instant::now()).unwrap().failure,
                None
            );
        });
    }

    #[test]
    fn keeps_the_computer_awake_only_while_something_downloads() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("awake").await;
            let state = &show.state;
            let keep_awake = async || {
                let tick = state.tick(Slot::now(), Instant::now()).await.unwrap();
                tick.keep_awake
            };
            assert!(!keep_awake().await);

            let movie = show.add_unfinished("movie.mkv", 3).await;
            assert!(keep_awake().await);

            state
                .set_app_settings(&schedule(SlotMode::Seeding))
                .unwrap();
            assert!(!keep_awake().await);

            state.set_app_settings(&AppSettings::default()).unwrap();
            state.set_paused(&movie, true, Slot::now()).await.unwrap();
            assert!(!keep_awake().await);
        });
    }

    #[test]
    fn pauses_and_resumes_a_torrent_and_remembers_it() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("pause").await;
            let stored_as_paused = || show.state.db.list().unwrap()[0].paused;
            assert_eq!(show.view().state, TorrentState::Seeding);

            show.state
                .set_paused(&show.info_hash, true, Slot::now())
                .await
                .unwrap();
            assert_eq!(show.view().state, TorrentState::Paused);
            assert!(stored_as_paused());

            show.state
                .set_paused(&show.info_hash, false, Slot::now())
                .await
                .unwrap();
            assert_eq!(show.view().state, TorrentState::Seeding);
            assert!(!stored_as_paused());
        });
    }

    fn schedule(mode: SlotMode) -> AppSettings {
        AppSettings {
            after_downloads: AfterDownloads::Quit,
            schedule_enabled: true,
            schedule: [[mode; 24]; 7],
            ..Default::default()
        }
    }

    async fn tick(state: &AppState) -> Step {
        let tick = state.tick(Slot::now(), Instant::now()).await.unwrap();
        tick.step
    }

    #[test]
    fn follows_the_schedule_without_forgetting_what_the_user_paused() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("schedule").await;
            let state = &show.state;
            let set_paused = |paused| state.set_paused(&show.info_hash, paused, Slot::now());

            state
                .set_app_settings(&schedule(SlotMode::Downloading))
                .unwrap();
            tick(state).await;
            assert_eq!(show.view().state, TorrentState::Scheduled);
            tick(state).await;
            assert_eq!(
                state.automation_status(Instant::now()).unwrap().failure,
                None
            );

            set_paused(true).await.unwrap();
            assert_eq!(show.view().state, TorrentState::Paused);
            set_paused(false).await.unwrap();
            assert_eq!(show.view().state, TorrentState::Scheduled);

            state
                .set_app_settings(&schedule(SlotMode::Seeding))
                .unwrap();
            tick(state).await;
            assert_eq!(show.view().state, TorrentState::Seeding);

            set_paused(true).await.unwrap();
            tick(state).await;
            assert_eq!(show.view().state, TorrentState::Paused);
        });
    }

    #[test]
    fn downloads_first_what_is_at_the_top_of_the_list() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("queue").await;
            let state = &show.state;
            show.add_unfinished("first.mkv", 3).await;
            let second = show.add_unfinished("second.mkv", 4).await;
            let states = || {
                let list = state.list(Slot::now()).unwrap();
                let states = list.into_iter().map(|view| (view.name, view.state));
                states.collect::<Vec<_>>()
            };
            let row = |name: &str, state| (name.to_owned(), state);
            state
                .set_app_settings(&AppSettings {
                    max_downloads: NonZeroU32::new(1),
                    ..Default::default()
                })
                .unwrap();

            tick(state).await;
            assert_eq!(
                states(),
                [
                    row("show", TorrentState::Seeding),
                    row("first.mkv", TorrentState::Downloading),
                    row("second.mkv", TorrentState::Queued),
                ]
            );

            state.move_to(&second, 0, Slot::now()).await.unwrap();
            assert_eq!(
                states(),
                [
                    row("second.mkv", TorrentState::Downloading),
                    row("show", TorrentState::Seeding),
                    row("first.mkv", TorrentState::Queued),
                ]
            );

            state.set_paused(&second, true, Slot::now()).await.unwrap();
            assert_eq!(states()[2], row("first.mkv", TorrentState::Downloading));
            assert!(state.move_to("missing", 0, Slot::now()).await.is_err());
        });
    }

    #[test]
    fn counts_down_when_the_last_missing_file_is_there() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("countdown").await;
            let state = &show.state;
            let seconds_left = || {
                let status = state.automation_status(Instant::now()).unwrap();
                status.seconds_left
            };
            state.set_app_settings(&schedule(SlotMode::Active)).unwrap();
            assert_eq!(tick(state).await, Step::Wait);

            let missing = show.dir.join("show/1.mkv");
            let content = std::fs::read(&missing).unwrap();
            std::fs::write(&missing, vec![0; content.len()]).unwrap();
            restart(state, &show.info_hash).await;
            assert_eq!(show.view().state, TorrentState::Downloading);
            assert_eq!(tick(state).await, Step::Wait);
            assert_eq!(seconds_left(), None);

            std::fs::write(&missing, content).unwrap();
            restart(state, &show.info_hash).await;
            let tick_now = state.tick(Slot::now(), Instant::now()).await.unwrap();
            assert_eq!(
                tick_now,
                Tick {
                    step: Step::CountdownStarted,
                    keep_awake: true,
                }
            );
            assert_eq!(seconds_left(), Some(60));

            state.cancel_countdown();
            assert_eq!(tick(state).await, Step::Wait);
            assert_eq!(seconds_left(), None);
        });
    }

    #[test]
    fn applies_the_schedule_even_if_another_torrent_could_not_be_restored() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("unrestored").await;
            let broken = StoredTorrent {
                info_hash: "a".repeat(40),
                ..stored()
            };
            show.state.db.insert(&broken, b"broken").unwrap();
            show.state
                .set_app_settings(&schedule(SlotMode::Off))
                .unwrap();

            assert_eq!(tick(&show.state).await, Step::Wait);

            assert!(show.handle().is_paused());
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

    #[test]
    fn keeps_the_downloaded_files_of_a_removed_torrent() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("remove").await;

            show.state.remove(&show.info_hash, false).await.unwrap();

            assert!(show.state.list(Slot::now()).unwrap().is_empty());
            assert!(show.state.handle(&show.info_hash).unwrap().is_none());
            assert!(show.dir.join("show/1.mkv").exists());
            assert!(show.dir.join("show/2.mkv").exists());
        });
    }

    #[test]
    fn deletes_only_the_files_of_the_torrent() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("delete").await;
            let notes = show.dir.join("show/notes.txt");
            std::fs::write(&notes, "not in the torrent").unwrap();

            show.state.remove(&show.info_hash, true).await.unwrap();

            assert!(show.state.list(Slot::now()).unwrap().is_empty());
            assert!(!show.dir.join("show/1.mkv").exists());
            assert!(!show.dir.join("show/2.mkv").exists());
            assert!(notes.exists());
            assert!(show.torrent_path.exists());
        });
    }

    #[test]
    fn deletes_the_folder_of_the_torrent_when_nothing_else_is_in_it() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("delete-folder").await;

            show.state.remove(&show.info_hash, true).await.unwrap();

            assert!(!show.dir.join("show").exists());
            assert!(show.dir.exists());
        });
    }

    #[test]
    fn downloads_new_torrents_to_the_chosen_folder_and_leaves_the_others_where_they_are() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("folder").await;
            let state = offline_state(&show.dir).await;
            let add = async |path: &Path| state.add(path.to_str().unwrap()).await;
            let folder_of = |info_hash: &str| {
                let handle = state.loaded_handle(info_hash).unwrap();
                handle.output_folder().to_owned()
            };
            let movie = show.dir.join("movie.mkv");
            std::fs::write(&movie, vec![3; PIECE as usize]).unwrap();
            let (movie_torrent, movie_hash) = write_torrent(&movie).await;
            let song = show.dir.join("song.mp3");
            std::fs::write(&song, vec![4; PIECE as usize]).unwrap();
            let (song_torrent, song_hash) = write_torrent(&song).await;
            let chosen = show.dir.join("chosen");
            std::fs::create_dir(&chosen).unwrap();

            add_over_its_files(&state, &song_torrent, &song_hash).await;
            state.set_download_folder(chosen.clone()).unwrap();
            add(&show.torrent_path).await.unwrap();
            add(&movie_torrent).await.unwrap();

            assert_eq!(folder_of(&song_hash), show.dir);
            assert_eq!(folder_of(&show.info_hash), chosen.join("show"));
            assert_eq!(folder_of(&movie_hash), chosen);

            state.set_download_folder(show.dir.clone()).unwrap();
            for info_hash in [&song_hash, &show.info_hash, &movie_hash] {
                let before = folder_of(info_hash);
                restart(&state, info_hash).await;
                assert_eq!(folder_of(info_hash), before);
            }
        });
    }

    #[test]
    fn loads_a_torrent_without_a_folder_from_the_default_one() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("old-row").await;
            let state = offline_state(&show.dir).await;
            let old = StoredTorrent {
                info_hash: show.info_hash.clone(),
                ..stored()
            };
            let torrent_file = std::fs::read(&show.torrent_path).unwrap();
            state.db.insert(&old, &torrent_file).unwrap();

            let loaded = state.load(&show.info_hash, Start::default());
            loaded.await.unwrap();

            let handle = state.loaded_handle(&show.info_hash).unwrap();
            assert_eq!(handle.output_folder(), show.dir.join("show"));
        });
    }

    #[test]
    fn keeps_the_chosen_folder_when_deleting_files_leaves_it_empty() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("empty-folder").await;
            let state = &show.state;
            let movie = show.dir.join("movie.mkv");
            std::fs::write(&movie, vec![3; PIECE as usize]).unwrap();
            let (movie_torrent, movie_hash) = write_torrent(&movie).await;
            let chosen = show.dir.join("chosen");
            std::fs::create_dir(&chosen).unwrap();
            state.set_download_folder(chosen.clone()).unwrap();
            state.add(movie_torrent.to_str().unwrap()).await.unwrap();
            let handle = state.loaded_handle(&movie_hash).unwrap();
            handle.wait_until_initialized().await.unwrap();
            assert!(chosen.join("movie.mkv").exists());

            state.remove(&movie_hash, true).await.unwrap();

            assert!(!chosen.join("movie.mkv").exists());
            assert!(chosen.exists());
            assert!(movie.exists());
        });
    }

    #[test]
    fn rejects_a_download_folder_that_is_not_there() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("lost-folder").await;
            let state = offline_state(&show.dir).await;
            let chosen = show.dir.join("chosen");
            assert!(state.set_download_folder(chosen.clone()).is_err());
            assert!(state.set_download_folder("show".into()).is_err());
            assert_eq!(state.app_settings().unwrap().download_folder, None);

            std::fs::create_dir(&chosen).unwrap();
            state.set_download_folder(chosen.clone()).unwrap();
            std::fs::remove_dir(&chosen).unwrap();

            let path = show.torrent_path.to_str().unwrap();
            let error = to_message(state.add(path).await.unwrap_err());
            assert!(error.contains("in the preferences"), "{error}");
            assert!(error.contains("is not there"), "{error}");
            assert!(!chosen.exists());
            let settings = AppSettings {
                max_downloads: None,
                ..state.app_settings().unwrap()
            };
            state.set_app_settings(&settings).unwrap();
        });
    }

    #[test]
    fn reports_the_files_that_could_not_be_deleted() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("delete-fails").await;
            let blocked = show.dir.join("show/1.mkv");
            std::fs::remove_file(&blocked).unwrap();
            std::fs::create_dir(&blocked).unwrap();

            let error = show.state.remove(&show.info_hash, true).await.unwrap_err();

            assert!(error.to_string().contains("1.mkv"), "{error}");
            assert!(!error.to_string().contains("2.mkv"), "{error}");
            assert!(show.state.list(Slot::now()).unwrap().is_empty());
        });
    }

    #[test]
    fn reveals_a_file_in_the_folder_the_torrent_downloads_to() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("reveal").await;
            let movie = show.dir.join("movie.mkv");
            std::fs::write(&movie, vec![3; PIECE as usize]).unwrap();
            let (movie_torrent, movie_hash) = write_torrent(&movie).await;
            add_over_its_files(&show.state, &movie_torrent, &movie_hash).await;

            let first_entry = |info_hash| show.state.first_entry(info_hash).unwrap();
            let episode = first_entry(&show.info_hash);
            assert!(episode.is_file());
            assert_eq!(episode.parent(), Some(show.dir.join("show").as_path()));
            assert_eq!(first_entry(&movie_hash), movie);
            let kinds: Vec<_> = show
                .state
                .list(Slot::now())
                .unwrap()
                .iter()
                .map(|v| v.kind)
                .collect();
            assert_eq!(kinds, [FileKind::Folder, FileKind::Video]);
        });
    }

    #[test]
    fn lists_and_removes_a_torrent_that_could_not_be_restored() {
        tauri::async_runtime::block_on(async {
            let info_hash = "a".repeat(40);
            let state = offline_state(&std::env::temp_dir()).await;
            let torrent = StoredTorrent {
                info_hash: info_hash.clone(),
                ..stored()
            };
            state.db.insert(&torrent, b"broken").unwrap();
            let reason = to_message(state.load(&info_hash, Start::default()).await.unwrap_err());
            tick(&state).await;

            let view = state.list(Slot::now()).unwrap().remove(0);
            assert_eq!(view.state, TorrentState::Error);
            assert_eq!(view.error, Some(reason));
            assert!(state
                .set_paused(&info_hash, true, Slot::now())
                .await
                .is_err());

            assert!(state.remove(&info_hash, true).await.is_err());
            assert_eq!(state.list(Slot::now()).unwrap().len(), 1);
            state.remove(&info_hash, false).await.unwrap();
            assert!(state.list(Slot::now()).unwrap().is_empty());
        });
    }
}
