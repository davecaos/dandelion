use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use librqbit::spawn_utils::BlockingSpawner;
use librqbit::{
    create_torrent, AddTorrent, AddTorrentOptions, CreateTorrentOptions, ListenerOptions,
    ManagedTorrent, Session, SessionOptions, TorrentStats, TorrentStatsState,
};
use tauri::async_runtime;

use super::files::to_text;
use super::{AppState, Start, TorrentState, TorrentView};
use crate::adapters::db::{Db, StoredTorrent};
use crate::adapters::relocation::Relocation;
use crate::adapters::resume;
use crate::domain::automation::{AfterDownloads, AppSettings, Slot, SlotMode, Step};

pub(super) fn stored() -> StoredTorrent {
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

pub(super) fn stats(state: TorrentStatsState, finished: bool) -> TorrentStats {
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

/// Stands in for the Trash, so that the tests do not fill the one of the user.
pub(super) fn delete(path: &Path) -> anyhow::Result<()> {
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
        opened_links: Mutex::default(),
        changing: async_runtime::Mutex::default(),
        relocating: async_runtime::RwLock::default(),
        closing: Arc::default(),
        queue: Mutex::default(),
        batch: Mutex::default(),
        seeding: Mutex::default(),
        failures: Mutex::default(),
    }
}

pub(super) const PIECE: u32 = 16 * 1024;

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

    pub(super) fn handle(&self) -> Arc<ManagedTorrent> {
        self.state.loaded_handle(&self.info_hash).unwrap()
    }

    pub(super) fn view(&self) -> TorrentView {
        self.state.list(Slot::now()).unwrap().remove(0)
    }
}

impl Drop for Show {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub(super) async fn add_over_its_files(state: &AppState, torrent: &Path, info_hash: &str) {
    state.add(torrent.to_str().unwrap()).await.unwrap();
    state.reuse_files(info_hash).await.unwrap();
}

/// Writes a .torrent file next to `content`, and returns its path and info hash.
pub(super) async fn write_torrent(content: &Path) -> (PathBuf, String) {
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

/// Answers every HTTP request with `body`, and returns the address.
pub(super) fn serve(status: &'static str, body: Vec<u8>) -> String {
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

/// Shares the files of `show`. Returns the session that does it and a magnet link that leads to it.
pub(super) async fn share(show: &Show) -> (Arc<Session>, String) {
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
pub(super) fn magnet(info_hash: &str, port: u16) -> String {
    let mut peers = b"d8:intervali60e5:peers6:".to_vec();
    peers.extend(Ipv4Addr::LOCALHOST.octets());
    peers.extend(port.to_be_bytes());
    peers.push(b'e');
    let tracker = serve("200 OK", peers);
    format!("magnet:?xt=urn:btih:{info_hash}&tr={tracker}/")
}

/// Loads a torrent as the app does when it starts, without saving its progress first.
pub(super) async fn restart(state: &AppState, info_hash: &str) {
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

pub(super) fn names(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).unwrap();
    let mut names: Vec<_> = entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// Changes a file so that only reading it tells that it is not the same.
pub(super) fn change_unnoticed(file: &Path) {
    let modified = file.metadata().unwrap().modified().unwrap();
    let mut content = std::fs::read(file).unwrap();
    content[0] ^= 1;
    std::fs::write(file, content).unwrap();
    let file = fs::File::options().write(true).open(file).unwrap();
    file.set_modified(modified).unwrap();
}

pub(super) async fn tick_until(state: &AppState, expected: TorrentState) {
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
pub(super) async fn receiver(show: &Show) -> AppState {
    let received = show.dir.join("received");
    std::fs::create_dir(&received).unwrap();
    offline_state(&received).await
}

pub(super) fn schedule(mode: SlotMode) -> AppSettings {
    AppSettings {
        after_downloads: AfterDownloads::Quit,
        schedule_enabled: true,
        schedule: [[mode; 24]; 7],
        ..Default::default()
    }
}

pub(super) async fn tick(state: &AppState) -> Step {
    let tick = state.tick(Slot::now(), Instant::now()).await.unwrap();
    tick.step
}
