use std::collections::hash_map::Entry;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use librqbit::{AddTorrent, ListOnlyResponse, Session};
use tauri::async_runtime;

use super::loading::inspect;
use super::{AppState, Search, Start};
use crate::adapters::db::StoredTorrent;
use crate::domain::settings::TorrentSettings;

/// librqbit asks each peer it finds only once, so a search starts again to ask those that were busy.
const SEARCH_ROUND: Duration = Duration::from_secs(5 * 60);

impl AppState {
    /// Looks for the files of a magnet link, and loads the torrent when another peer has sent their
    /// list. The list shows the reason if it fails, until the app starts again.
    pub(super) async fn follow_search(&self, stored: &StoredTorrent, link: &str) {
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

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::net::{Ipv4Addr, TcpListener, TcpStream};
    use std::time::Instant;

    use super::*;
    use crate::adapters::db::Db;
    use crate::domain::automation::Slot;
    use crate::torrents::adding::ALREADY_ADDED;
    use crate::torrents::test_support::{
        magnet, names, offline_state, receiver, restart, share, tick, tick_until, Show, PIECE,
    };
    use crate::torrents::TorrentState;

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
}
