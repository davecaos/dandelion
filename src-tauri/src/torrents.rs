use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, ensure, Context};
use librqbit::{AddTorrent, AddTorrentOptions, AddTorrentResponse, Session, SessionOptions};
use tauri::State;

use crate::db::{Db, StoredTorrent};

const MAX_TORRENT_FILE_BYTES: u64 = 10 * 1024 * 1024;

pub struct AppState {
    session: Arc<Session>,
    db: Db,
}

impl AppState {
    pub async fn new(db_path: &Path, download_dir: PathBuf) -> anyhow::Result<Self> {
        let db = Db::open(db_path)?;
        let session = Session::new_with_opts(
            download_dir,
            SessionOptions {
                disable_dht_persistence: true,
                listen_port_range: Some(4240..4260),
                enable_upnp_port_forwarding: true,
                ..Default::default()
            },
        )
        .await
        .context("starting the torrent session")?;
        Ok(Self { session, db })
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
}

fn to_message(error: anyhow::Error) -> String {
    format!("{error:#}")
}

#[tauri::command]
pub async fn add_torrent(path: String, state: State<'_, AppState>) -> Result<(), String> {
    state.add(&path).await.map_err(to_message)
}
