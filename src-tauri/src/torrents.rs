use std::collections::HashMap;
use std::net::{Ipv4Addr, TcpListener};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;

use anyhow::{bail, ensure, Context};
use librqbit::dht::Id20;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, DhtSessionConfig, FileInfos,
    ListenerOptions, ManagedTorrent, Session, SessionOptions, TorrentStats, TorrentStatsState,
};
use serde::Serialize;
use tauri::State;

use crate::db::{Db, StoredTorrent};
use crate::file_kind::FileKind;
use crate::settings::TorrentSettings;

const LISTEN_PORTS: Range<u16> = 4240..4260;
const MAX_TORRENT_FILE_BYTES: u64 = 10 * 1024 * 1024;
// librqbit reports speeds in MiB/s.
const BYTES_PER_MEBIBYTE: f64 = 1024.0 * 1024.0;

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum TorrentState {
    Checking,
    Downloading,
    Seeding,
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
    fn new(stored: StoredTorrent, kind: FileKind, stats: Result<TorrentStats, String>) -> Self {
        let (state, total_bytes, progress_bytes, error, live) = match stats {
            Ok(stats) => (
                torrent_state(&stats),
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

fn torrent_state(stats: &TorrentStats) -> TorrentState {
    match stats.state {
        TorrentStatsState::Initializing { .. } => TorrentState::Checking,
        TorrentStatsState::Paused => TorrentState::Paused,
        TorrentStatsState::Live if stats.finished => TorrentState::Seeding,
        TorrentStatsState::Live => TorrentState::Downloading,
        TorrentStatsState::Error => TorrentState::Error,
    }
}

fn file_kind(files: &FileInfos) -> FileKind {
    match files.as_slice() {
        [file] => FileKind::from_file_name(&file.relative_filename),
        _ => FileKind::Folder,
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
    db: Db,
    restore_errors: HashMap<String, String>,
}

impl AppState {
    pub async fn new(db_path: &Path, download_dir: PathBuf) -> anyhow::Result<Self> {
        let db = Db::open(db_path)?;
        let port = first_free_port(LISTEN_PORTS)
            .with_context(|| format!("no free TCP port in {LISTEN_PORTS:?}"))?;
        let session = Session::new_with_opts(
            download_dir,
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

        let mut restore_errors = HashMap::new();
        for stored in db.list()? {
            if let Err(error) = load(&session, &db, &stored.info_hash, stored.paused).await {
                restore_errors.insert(stored.info_hash, to_message(error));
            }
        }
        Ok(Self {
            session,
            db,
            restore_errors,
        })
    }

    async fn add(&self, path: &str) -> anyhow::Result<()> {
        let size = std::fs::metadata(path)
            .with_context(|| format!("reading {path}"))?
            .len();
        ensure!(
            size <= MAX_TORRENT_FILE_BYTES,
            "{path} is too large to be a torrent file"
        );
        let torrent_file = std::fs::read(path).with_context(|| format!("reading {path}"))?;

        let options = AddTorrentOptions {
            overwrite: true,
            ..Default::default()
        };
        let handle = match self
            .session
            .add_torrent(AddTorrent::from_bytes(torrent_file.clone()), Some(options))
            .await?
        {
            AddTorrentResponse::Added(_, handle) => handle,
            AddTorrentResponse::AlreadyManaged(..) => bail!("this torrent is already in the list"),
            AddTorrentResponse::ListOnly(_) => unreachable!("list_only is not set"),
        };

        let info_hash = handle.info_hash();
        let torrent = StoredTorrent {
            info_hash: info_hash.as_string(),
            name: handle.name().unwrap_or_else(|| info_hash.as_string()),
            total_bytes: handle.stats().total_bytes,
            paused: false,
        };
        if let Err(error) = self.db.insert(&torrent, &torrent_file) {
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

    fn list(&self) -> anyhow::Result<Vec<TorrentView>> {
        let mut views = Vec::new();
        for stored in self.db.list()? {
            let (kind, stats) = match self.handle(&stored.info_hash)? {
                Some(handle) => (
                    handle.with_metadata(|metadata| file_kind(&metadata.file_infos))?,
                    Ok(handle.stats()),
                ),
                None => (
                    FileKind::from_file_name(Path::new(&stored.name)),
                    Err(self
                        .restore_errors
                        .get(&stored.info_hash)
                        .cloned()
                        .unwrap_or_else(|| "this torrent is not loaded".to_owned())),
                ),
            };
            views.push(TorrentView::new(stored, kind, stats));
        }
        Ok(views)
    }

    async fn set_paused(&self, info_hash: &str, paused: bool) -> anyhow::Result<()> {
        let handle = self.loaded_handle(info_hash)?;
        if paused {
            self.session.pause(&handle).await?;
        } else {
            self.session.unpause(&handle).await?;
        }
        self.db.set_paused(info_hash, paused)
    }

    async fn remove(&self, info_hash: &str) -> anyhow::Result<()> {
        if let Some(handle) = self.handle(info_hash)? {
            let delete_files = false;
            self.session
                .delete(handle.id().into(), delete_files)
                .await?;
        }
        self.db.delete(info_hash)
    }

    /// The first file or folder of the torrent inside the folder it downloads to.
    fn first_entry(&self, info_hash: &str) -> anyhow::Result<PathBuf> {
        let handle = self.loaded_handle(info_hash)?;
        let entry = handle.with_metadata(|metadata| {
            let file = metadata.file_infos.first()?;
            Some(PathBuf::from(file.relative_filename.iter().next()?))
        })?;
        let entry = entry.with_context(|| format!("torrent {info_hash} has no files"))?;
        Ok(handle.output_folder().join(entry))
    }

    fn options(&self, info_hash: &str) -> anyhow::Result<TorrentOptions> {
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

    async fn update_settings(
        &self,
        info_hash: &str,
        settings: TorrentSettings,
    ) -> anyhow::Result<()> {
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
            load(&self.session, &self.db, info_hash, paused).await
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

async fn load(
    session: &Arc<Session>,
    db: &Db,
    info_hash: &str,
    paused: bool,
) -> anyhow::Result<()> {
    let torrent_file = db.torrent_file(info_hash)?;
    let settings = db.settings(info_hash)?;
    let options = AddTorrentOptions {
        overwrite: true,
        paused,
        ratelimits: settings.limits(),
        only_files: settings.only_files,
        ..Default::default()
    };
    session
        .add_torrent(AddTorrent::from_bytes(torrent_file), Some(options))
        .await?;
    Ok(())
}

fn to_message(error: anyhow::Error) -> String {
    format!("{error:#}")
}

#[tauri::command]
pub async fn add_torrent(path: String, state: State<'_, AppState>) -> Result<(), String> {
    state.add(&path).await.map_err(to_message)
}

#[tauri::command]
pub async fn list_torrents(state: State<'_, AppState>) -> Result<Vec<TorrentView>, String> {
    state.list().map_err(to_message)
}

#[tauri::command]
pub async fn pause_torrent(info_hash: String, state: State<'_, AppState>) -> Result<(), String> {
    state.set_paused(&info_hash, true).await.map_err(to_message)
}

#[tauri::command]
pub async fn resume_torrent(info_hash: String, state: State<'_, AppState>) -> Result<(), String> {
    state
        .set_paused(&info_hash, false)
        .await
        .map_err(to_message)
}

#[tauri::command]
pub async fn remove_torrent(info_hash: String, state: State<'_, AppState>) -> Result<(), String> {
    state.remove(&info_hash).await.map_err(to_message)
}

#[tauri::command]
pub async fn reveal_torrent(info_hash: String, state: State<'_, AppState>) -> Result<(), String> {
    let path = state.first_entry(&info_hash).map_err(to_message)?;
    // Opening the path instead would run a torrent that is named like an app bundle.
    tauri_plugin_opener::reveal_item_in_dir(&path)
        .with_context(|| format!("showing {}", path.display()))
        .map_err(to_message)
}

#[tauri::command]
pub async fn torrent_options(
    info_hash: String,
    state: State<'_, AppState>,
) -> Result<TorrentOptions, String> {
    state.options(&info_hash).map_err(to_message)
}

#[tauri::command]
pub async fn update_torrent_settings(
    info_hash: String,
    settings: TorrentSettings,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .update_settings(&info_hash, settings)
        .await
        .map_err(to_message)
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use librqbit::{create_torrent, spawn_utils::BlockingSpawner, CreateTorrentOptions};

    use super::*;

    fn stored() -> StoredTorrent {
        StoredTorrent {
            info_hash: "aaaa".to_owned(),
            name: "debian.iso".to_owned(),
            total_bytes: 4096,
            paused: false,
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
        let cases = [
            (
                TorrentStatsState::Initializing { paused: false },
                false,
                TorrentState::Checking,
            ),
            (TorrentStatsState::Live, false, TorrentState::Downloading),
            (TorrentStatsState::Live, true, TorrentState::Seeding),
            (TorrentStatsState::Paused, false, TorrentState::Paused),
            (TorrentStatsState::Paused, true, TorrentState::Paused),
            (TorrentStatsState::Error, false, TorrentState::Error),
        ];
        for (state, finished, expected) in cases {
            assert_eq!(torrent_state(&stats(state, finished)), expected);
        }
    }

    #[test]
    fn skips_ports_that_are_in_use() {
        let taken = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let port = taken.local_addr().unwrap().port();

        assert_eq!(first_free_port(port..port + 1), None);
        drop(taken);
        assert_eq!(first_free_port(port..port + 1), Some(port));
    }

    #[test]
    fn shows_a_torrent_that_is_not_in_the_session_as_an_error() {
        let view = TorrentView::new(
            stored(),
            FileKind::DiskImage,
            Err("could not be loaded".to_owned()),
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

    async fn offline_state(download_dir: &Path) -> AppState {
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
            db: Db::open(Path::new(":memory:")).unwrap(),
            restore_errors: HashMap::new(),
        }
    }

    #[test]
    fn applies_the_settings_of_a_torrent_and_keeps_them_when_it_is_loaded_again() {
        const PIECE: u32 = 16 * 1024;
        let dir = std::env::temp_dir().join(format!("dandelion-settings-{}", std::process::id()));
        let show = dir.join("show");
        std::fs::create_dir_all(&show).unwrap();
        std::fs::write(show.join("1.mkv"), vec![1; PIECE as usize]).unwrap();
        std::fs::write(show.join("2.mkv"), vec![2; 2 * PIECE as usize]).unwrap();

        tauri::async_runtime::block_on(async {
            let torrent = create_torrent(
                &show,
                CreateTorrentOptions {
                    piece_length: Some(PIECE),
                    ..Default::default()
                },
                &BlockingSpawner::new(1),
            )
            .await
            .unwrap();
            let info_hash = torrent.info_hash().as_string();
            let torrent_path = dir.join("show.torrent");
            std::fs::write(&torrent_path, torrent.as_bytes().unwrap()).unwrap();
            let state = offline_state(&dir).await;
            state.add(torrent_path.to_str().unwrap()).await.unwrap();
            let loaded = || state.loaded_handle(&info_hash).unwrap();
            loaded().wait_until_initialized().await.unwrap();

            let files = state.options(&info_hash).unwrap().files;
            let largest = files.iter().max_by_key(|file| file.bytes).unwrap();
            let mut settings = TorrentSettings {
                only_files: Some(vec![largest.id]),
                ..Default::default()
            };
            assert_eq!(files.len(), 2);
            assert_eq!(state.list().unwrap()[0].total_bytes, 3 * u64::from(PIECE));

            state
                .update_settings(&info_hash, settings.clone())
                .await
                .unwrap();
            assert_eq!(state.list().unwrap()[0].total_bytes, 2 * u64::from(PIECE));

            settings.download_limit = NonZeroU32::new(PIECE);
            let before = loaded();
            state
                .update_settings(&info_hash, settings.clone())
                .await
                .unwrap();
            assert!(!Arc::ptr_eq(&before, &loaded()));
            loaded().wait_until_initialized().await.unwrap();
            assert_eq!(state.list().unwrap()[0].total_bytes, 2 * u64::from(PIECE));
            assert_eq!(state.options(&info_hash).unwrap().settings, settings);

            settings.only_files = Some(vec![2]);
            assert!(state.update_settings(&info_hash, settings).await.is_err());
        });
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
