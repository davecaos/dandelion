use std::collections::HashMap;
use std::fmt;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context};
use librqbit::dht::Id20;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, DhtSessionConfig, FileInfos,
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
use crate::settings::TorrentSettings;

const LISTEN_PORTS: Range<u16> = 4240..4260;
const MAX_TORRENT_FILE_BYTES: u64 = 10 * 1024 * 1024;
const LINK_TIMEOUT: Duration = Duration::from_secs(60);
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
    Error,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TorrentView {
    info_hash: String,
    name: String,
    kind: FileKind,
    state: TorrentState,
    total_bytes: u64,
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
    files: Vec<TorrentFile>,
}

impl TorrentView {
    fn new(
        stored: StoredTorrent,
        kind: FileKind,
        stats: Result<TorrentStats, String>,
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
            Err(reason) => (
                TorrentState::Error,
                stored.total_bytes,
                0,
                Some(reason),
                None,
            ),
        };
        let live = live.as_ref();
        Self {
            info_hash: stored.info_hash,
            name: stored.name,
            kind,
            state,
            total_bytes,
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

/// Why a torrent of the list is not in the session.
struct Unloaded {
    reason: String,
    /// The torrent is loaded again when this folder is back.
    missing_folder: Option<PathBuf>,
}

impl From<&anyhow::Error> for Unloaded {
    fn from(error: &anyhow::Error) -> Self {
        let missing = error.downcast_ref::<MissingFolder>();
        Self {
            reason: format!("{error:#}"),
            missing_folder: missing.map(|MissingFolder(folder)| folder.clone()),
        }
    }
}

/// What a link leads to.
struct Found {
    torrent_file: Vec<u8>,
    /// The peers that were found on the way.
    peers: Vec<SocketAddr>,
    /// The files a magnet link asks for. `None` means every file.
    only_files: Option<Vec<usize>>,
}

impl Found {
    fn new(torrent_file: Vec<u8>) -> Self {
        Self {
            torrent_file,
            peers: Vec::new(),
            only_files: None,
        }
    }
}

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
        "the download folder {} is not there, choose another one in the preferences",
        folder.display()
    );
    Ok(())
}

/// Relative to `root`, which has to be the folder that was chosen for the torrent.
fn downloaded_files(handle: &ManagedTorrent, root: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let own = handle.output_folder().strip_prefix(root)?;
    handle.with_metadata(|metadata| {
        metadata
            .file_infos
            .iter()
            .filter(|file| !file.attrs.padding)
            .map(|file| own.join(&file.relative_filename))
            .collect()
    })
}

fn bytes_per_second(mebibytes_per_second: f64) -> u64 {
    (mebibytes_per_second * BYTES_PER_MEBIBYTE) as u64
}

fn first_free_port(mut ports: Range<u16>) -> Option<u16> {
    ports.find(|&port| TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).is_ok())
}

pub struct AppState {
    session: Arc<Session>,
    /// The Downloads folder of the system, which the session uses by default.
    default_folder: PathBuf,
    db: Db,
    unloaded: Mutex<HashMap<String, Unloaded>>,
    /// Gets rid of a file or folder the user does not want.
    discard: fn(&Path) -> anyhow::Result<()>,
    /// A link that was clicked in another app, until the UI takes it.
    opened_link: Mutex<Option<String>>,
    /// Held while torrents are paused, resumed, moved, reloaded or removed, so that `tick` never sees
    /// one halfway.
    changing: async_runtime::Mutex<()>,
    queue: Mutex<Queue>,
    batch: Mutex<Batch>,
    failure: Mutex<Option<String>>,
}

impl AppState {
    pub async fn new(db_path: &Path, download_dir: PathBuf) -> anyhow::Result<Self> {
        let db = Db::open(db_path)?;
        let port = first_free_port(LISTEN_PORTS)
            .with_context(|| format!("no free TCP port in {LISTEN_PORTS:?}"))?;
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
                ..Default::default()
            },
        )
        .await
        .context("starting the torrent session")?;

        let state = Self {
            session,
            default_folder: download_dir,
            db,
            unloaded: Mutex::default(),
            discard: discard::move_to_trash,
            opened_link: Mutex::default(),
            changing: async_runtime::Mutex::default(),
            queue: Mutex::default(),
            batch: Mutex::default(),
            failure: Mutex::default(),
        };
        for stored in state.db.list()? {
            // The list shows the reason next to a torrent that fails.
            let _ = state.load(&stored.info_hash, stored.paused).await;
        }
        Ok(state)
    }

    pub async fn add(&self, path: &str) -> anyhow::Result<()> {
        let size = std::fs::metadata(path)
            .with_context(|| format!("reading {path}"))?
            .len();
        ensure!(
            size <= MAX_TORRENT_FILE_BYTES,
            "{path} is too large to be a torrent file"
        );
        let torrent_file = std::fs::read(path).with_context(|| format!("reading {path}"))?;
        self.add_file(Found::new(torrent_file)).await
    }

    /// Adds the torrent of a magnet link, of an info hash or of the address of a .torrent file.
    pub async fn add_link(&self, link: &str) -> anyhow::Result<()> {
        let found = tokio::time::timeout(LINK_TIMEOUT, self.find(link))
            .await
            .with_context(|| {
                let seconds = LINK_TIMEOUT.as_secs();
                format!("nobody sent this torrent in {seconds} seconds, try again later")
            })??;
        self.add_file(found).await
    }

    /// Keeps a link for the UI. It is not added yet, because any web page can open one.
    pub fn open_link(&self, link: String) {
        *self.opened_link() = Some(link);
    }

    pub fn take_link(&self) -> Option<String> {
        self.opened_link().take()
    }

    async fn find(&self, link: &str) -> anyhow::Result<Found> {
        if link.starts_with("http://") || link.starts_with("https://") {
            return Ok(Found::new(download_torrent_file(link).await?));
        }
        let info_hash = Magnet::parse(link).ok().and_then(|magnet| magnet.as_id20());
        if let Some(info_hash) = info_hash {
            ensure!(self.session.get(info_hash.into()).is_none(), ALREADY_ADDED);
        }
        let options = AddTorrentOptions {
            list_only: true,
            ..Default::default()
        };
        match self
            .session
            .add_torrent(AddTorrent::from_url(link), Some(options))
            .await?
        {
            AddTorrentResponse::ListOnly(found) => Ok(Found {
                torrent_file: found.torrent_bytes.to_vec(),
                peers: found.seen_peers,
                only_files: found.only_files,
            }),
            _ => unreachable!("list_only is set"),
        }
    }

    async fn add_file(&self, found: Found) -> anyhow::Result<()> {
        let Found {
            torrent_file,
            peers,
            only_files,
        } = found;
        let folder = self.folder_for(&torrent_file).await?;
        let folder = folder
            .to_str()
            .with_context(|| format!("{} is not valid UTF-8", folder.display()))?;
        let options = AddTorrentOptions {
            overwrite: true,
            output_folder: Some(folder.to_owned()),
            initial_peers: Some(peers),
            only_files: only_files.clone(),
            ..Default::default()
        };
        let handle = match self
            .session
            .add_torrent(AddTorrent::from_bytes(torrent_file.clone()), Some(options))
            .await?
        {
            AddTorrentResponse::Added(_, handle) => handle,
            AddTorrentResponse::AlreadyManaged(..) => bail!(ALREADY_ADDED),
            AddTorrentResponse::ListOnly(_) => unreachable!("list_only is not set"),
        };

        let info_hash = handle.info_hash();
        let torrent = StoredTorrent {
            info_hash: info_hash.as_string(),
            name: handle.name().unwrap_or_else(|| info_hash.as_string()),
            total_bytes: handle.stats().total_bytes,
            paused: false,
            folder: Some(folder.to_owned()),
        };
        if let Err(error) = self.save(&torrent, &torrent_file, only_files) {
            let removed = self.session.delete(info_hash.into(), false).await;
            return Err(match removed {
                Ok(()) => error,
                Err(remove_error) => {
                    error.context(format!("and it is still downloading: {remove_error:#}"))
                }
            });
        }
        Ok(())
    }

    fn save(
        &self,
        torrent: &StoredTorrent,
        torrent_file: &[u8],
        only_files: Option<Vec<usize>>,
    ) -> anyhow::Result<()> {
        self.db.insert(torrent, torrent_file)?;
        if only_files.is_none() {
            return Ok(());
        }
        let settings = TorrentSettings {
            only_files,
            ..Default::default()
        };
        if let Err(error) = self.db.set_settings(&torrent.info_hash, &settings) {
            self.db.delete(&torrent.info_hash)?;
            return Err(error);
        }
        Ok(())
    }

    /// Where a new torrent downloads to. librqbit only gives a torrent with several files a folder of
    /// its own inside the default one, so this moves it to the one the user chose.
    async fn folder_for(&self, torrent_file: &[u8]) -> anyhow::Result<PathBuf> {
        let found = inspect(&self.session, torrent_file).await?;
        let Some(chosen) = self.db.app_settings()?.download_folder else {
            return Ok(found.output_folder);
        };
        check_folder(&chosen)?;
        let own = found.output_folder.strip_prefix(&self.default_folder)?;
        Ok(chosen.join(own))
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
                    Err(self.unloaded().get(&stored.info_hash).map_or_else(
                        || "this torrent is not loaded".to_owned(),
                        |unloaded| unloaded.reason.clone(),
                    )),
                ),
            };
            views.push(TorrentView::new(stored, kind, stats, &settings, slot));
        }
        Ok(views)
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
        for stored in self.db.list()? {
            let handle = self.follow_folder(&stored).await.unwrap_or_else(|error| {
                self.report(error.context(format!("looking for the folder of {}", stored.name)));
                None
            });
            if let Some(handle) = handle {
                let stats = handle.stats();
                let allowed = !stored.paused && settings.allows(slot, stats.finished);
                torrents.push((stored, handle, stats, allowed));
            }
        }
        let downloads = torrents
            .iter()
            .filter(|(_, _, stats, allowed)| *allowed && !stats.finished)
            .filter_map(|(stored, _, stats, _)| Some((stored.info_hash.clone(), activity(stats)?)))
            .collect();
        let chosen = self.queue().choose(downloads, settings.max_downloads, now);

        let mut progresses = Vec::new();
        let mut downloading = false;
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
            // The list shows the reason if it fails.
            if folder.is_some_and(|folder| folder.is_dir())
                && self.load(info_hash, stored.paused).await.is_ok()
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

    /// Adds a torrent of the list to the session, or keeps the reason why it could not.
    async fn load(&self, info_hash: &str, paused: bool) -> anyhow::Result<()> {
        let loaded = load(&self.session, &self.db, info_hash, paused).await;
        match &loaded {
            Ok(()) => self.unloaded().remove(info_hash),
            Err(error) => self.unloaded().insert(info_hash.to_owned(), error.into()),
        };
        loaded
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
            TorrentStatsState::Live if !runs => self.session.pause(handle).await,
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

    pub async fn remove(&self, info_hash: &str, delete_files: bool) -> anyhow::Result<()> {
        let _changing = self.changing.lock().await;
        let handle = self.handle(info_hash)?;
        ensure!(
            handle.is_some() || !delete_files,
            "the torrent is not loaded, so its files cannot be deleted"
        );
        if let Some(handle) = &handle {
            self.session.delete(handle.id().into(), false).await?;
        }
        self.db.delete(info_hash)?;
        self.unloaded().remove(info_hash);

        if let Some(handle) = handle.filter(|_| delete_files) {
            let failures = self
                .discard_files(&handle)
                .context("the torrent was removed, but its files were not")?;
            ensure!(
                failures.is_empty(),
                "the torrent was removed, but these files could not be moved to the Trash: {}",
                failures.join(", ")
            );
        }
        Ok(())
    }

    /// Returns what went wrong.
    fn discard_files(&self, handle: &ManagedTorrent) -> anyhow::Result<Vec<String>> {
        // librqbit would also delete the folder the user chose, if nothing else is in it.
        let root = chosen_folder(handle)?;
        let found = discard::find(&root, &downloaded_files(handle, &root)?)?;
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

    /// The first file or folder of the torrent inside the folder it downloads to.
    pub fn first_entry(&self, info_hash: &str) -> anyhow::Result<PathBuf> {
        let handle = self.loaded_handle(info_hash)?;
        let entry = handle.with_metadata(|metadata| {
            let file = metadata.file_infos.first()?;
            Some(PathBuf::from(file.relative_filename.iter().next()?))
        })?;
        let entry = entry.with_context(|| format!("torrent {info_hash} has no files"))?;
        Ok(handle.output_folder().join(entry))
    }

    pub fn options(&self, info_hash: &str) -> anyhow::Result<TorrentOptions> {
        let files = self.loaded_handle(info_hash)?.with_metadata(|metadata| {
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
        self.db.set_settings(info_hash, &settings)?;

        let ready = matches!(
            handle.stats().state,
            TorrentStatsState::Live | TorrentStatsState::Paused
        );
        if ready && settings.limits() == previous.limits() {
            let files = match settings.only_files {
                Some(files) => files.into_iter().collect(),
                None => (0..file_count).collect(),
            };
            self.session.update_only_files(&handle, &files).await
        } else {
            // librqbit only takes the limits of a torrent when it is added.
            let paused = handle.is_paused();
            let delete_files = false;
            self.session
                .delete(handle.id().into(), delete_files)
                .await?;
            self.load(info_hash, paused).await
        }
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

/// Reads a torrent file without adding the torrent.
async fn inspect(session: &Arc<Session>, torrent_file: &[u8]) -> anyhow::Result<ListOnlyResponse> {
    let options = AddTorrentOptions {
        list_only: true,
        ..Default::default()
    };
    let torrent = AddTorrent::from_bytes(torrent_file.to_vec());
    match session.add_torrent(torrent, Some(options)).await? {
        AddTorrentResponse::ListOnly(found) => Ok(found),
        _ => unreachable!("list_only is set"),
    }
}

async fn load(
    session: &Arc<Session>,
    db: &Db,
    info_hash: &str,
    paused: bool,
) -> anyhow::Result<()> {
    let torrent_file = db.torrent_file(info_hash)?;
    let settings = db.settings(info_hash)?;
    let folder = db.folder(info_hash)?;
    if let Some(folder) = &folder {
        let found = inspect(session, &torrent_file).await?;
        let file_count = found.info.iter_file_lengths().count();
        let chosen = chosen_for(Path::new(folder), file_count)?;
        // librqbit would make the folder again, in the disk of the system.
        ensure!(chosen.is_dir(), MissingFolder(chosen));
    }
    let options = AddTorrentOptions {
        overwrite: true,
        paused,
        output_folder: folder,
        ratelimits: settings.limits(),
        only_files: settings.only_files,
        ..Default::default()
    };
    session
        .add_torrent(AddTorrent::from_bytes(torrent_file), Some(options))
        .await?;
    Ok(())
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
    use std::io::{BufRead, BufReader, Write};
    use std::num::NonZeroU32;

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
            Err("could not be loaded".to_owned()),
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
        let session = Session::new_with_opts(
            download_dir.to_owned(),
            SessionOptions {
                dht: None,
                disable_local_service_discovery: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        AppState {
            session,
            default_folder: download_dir.to_owned(),
            db: Db::open(Path::new(":memory:")).unwrap(),
            unloaded: Mutex::default(),
            discard: delete,
            opened_link: Mutex::default(),
            changing: async_runtime::Mutex::default(),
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
            state.add(torrent_path.to_str().unwrap()).await.unwrap();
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
            let path = torrent_path.to_str().unwrap();
            self.state.add(path).await.unwrap();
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
            assert_eq!(show.view().total_bytes, 3 * u64::from(PIECE));

            state
                .update_settings(info_hash, settings.clone())
                .await
                .unwrap();
            assert_eq!(show.view().total_bytes, 2 * u64::from(PIECE));

            settings.download_limit = NonZeroU32::new(PIECE);
            let before = show.handle();
            state
                .update_settings(info_hash, settings.clone())
                .await
                .unwrap();
            assert!(!Arc::ptr_eq(&before, &show.handle()));
            show.handle().wait_until_initialized().await.unwrap();
            assert_eq!(show.view().total_bytes, 2 * u64::from(PIECE));
            assert_eq!(state.options(info_hash).unwrap().settings, settings);

            settings.only_files = Some(vec![2]);
            assert!(state.update_settings(info_hash, settings).await.is_err());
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
        load(&seeder, &show.state.db, &show.info_hash, false)
            .await
            .unwrap();
        let port = seeder.listen_addr().unwrap().port();
        let mut peers = b"d8:intervali60e5:peers6:".to_vec();
        peers.extend(Ipv4Addr::LOCALHOST.octets());
        peers.extend(port.to_be_bytes());
        peers.push(b'e');
        let tracker = serve("200 OK", peers);
        let magnet = format!("magnet:?xt=urn:btih:{}&tr={tracker}/", show.info_hash);
        (seeder, magnet)
    }

    async fn wait_until_completed(handle: &Arc<ManagedTorrent>) {
        let done = handle.wait_until_completed();
        tokio::time::timeout(Duration::from_secs(30), done)
            .await
            .unwrap()
            .unwrap();
    }

    #[test]
    fn downloads_a_magnet_link_and_can_load_it_again() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("magnet").await;
            let (_seeder, magnet) = share(&show).await;
            let state = offline_state(&show.dir.join("received")).await;

            state.add_link(&magnet).await.unwrap();

            let handle = state.loaded_handle(&show.info_hash).unwrap();
            wait_until_completed(&handle).await;
            assert_eq!(state.db.list().unwrap()[0].name, "show");
            let received = std::fs::read(show.dir.join("received/show/2.mkv")).unwrap();
            assert_eq!(received, vec![2; 2 * PIECE as usize]);

            state
                .session
                .delete(handle.id().into(), false)
                .await
                .unwrap();
            load(&state.session, &state.db, &show.info_hash, false)
                .await
                .unwrap();
        });
    }

    #[test]
    fn downloads_only_the_files_a_magnet_link_asks_for() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("magnet-files").await;
            let (_seeder, magnet) = share(&show).await;
            let files = show.state.options(&show.info_hash).unwrap().files;
            let smallest = files.iter().min_by_key(|file| file.bytes).unwrap().id;
            let state = offline_state(&show.dir.join("received")).await;

            state
                .add_link(&format!("{magnet}&so={smallest}"))
                .await
                .unwrap();

            let handle = state.loaded_handle(&show.info_hash).unwrap();
            wait_until_completed(&handle).await;
            let view = state.list(Slot::now()).unwrap().remove(0);
            assert_eq!(view.total_bytes, u64::from(PIECE));
            let settings = state.options(&show.info_hash).unwrap().settings;
            assert_eq!(settings.only_files, Some(vec![smallest]));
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
            state
                .add(show.torrent_path.to_str().unwrap())
                .await
                .unwrap();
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
            assert!(state.load(&show.info_hash, false).await.is_err());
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
            let recheck = async |download_limit| {
                let settings = TorrentSettings {
                    download_limit: NonZeroU32::new(download_limit),
                    ..Default::default()
                };
                state
                    .update_settings(&show.info_hash, settings)
                    .await
                    .unwrap();
                show.handle().wait_until_initialized().await.unwrap();
            };
            recheck(PIECE).await;
            assert_eq!(show.view().state, TorrentState::Downloading);
            assert_eq!(tick(state).await, Step::Wait);
            assert_eq!(seconds_left(), None);

            std::fs::write(&missing, content).unwrap();
            recheck(2 * PIECE).await;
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

            add(&song_torrent).await.unwrap();
            state.set_download_folder(chosen.clone()).unwrap();
            add(&show.torrent_path).await.unwrap();
            add(&movie_torrent).await.unwrap();

            assert_eq!(folder_of(&song_hash), show.dir);
            assert_eq!(folder_of(&show.info_hash), chosen.join("show"));
            assert_eq!(folder_of(&movie_hash), chosen);

            state.set_download_folder(show.dir.clone()).unwrap();
            for info_hash in [&song_hash, &show.info_hash, &movie_hash] {
                let before = folder_of(info_hash);
                let handle = state.loaded_handle(info_hash).unwrap();
                handle.wait_until_initialized().await.unwrap();
                let id = handle.id().into();
                state.session.delete(id, false).await.unwrap();
                load(&state.session, &state.db, info_hash, false)
                    .await
                    .unwrap();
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

            load(&state.session, &state.db, &show.info_hash, false)
                .await
                .unwrap();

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
            let error = state.add(path).await.unwrap_err().to_string();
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
            show.state
                .add(movie_torrent.to_str().unwrap())
                .await
                .unwrap();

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
            let reason = to_message(state.load(&info_hash, false).await.unwrap_err());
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
