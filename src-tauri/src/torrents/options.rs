use librqbit::{Api, ManagedTorrent};

use super::files::{chosen_folder, with_files};
use super::{AppState, PeerInfo, Start, TorrentDetails, TorrentFile, TorrentOptions};
use crate::domain::settings::TorrentSettings;

fn percent_encode(input: &str) -> String {
    let mut encoded = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn build_magnet_uri(info_hash: &str, name: &str, trackers: &[String]) -> String {
    let mut uri = format!(
        "magnet:?xt=urn:btih:{info_hash}&dn={}",
        percent_encode(name)
    );
    for tracker in trackers {
        uri.push_str("&tr=");
        uri.push_str(&percent_encode(tracker));
    }
    uri
}

fn torrent_files(
    handle: &ManagedTorrent,
    file_progress: &[u64],
) -> anyhow::Result<Vec<TorrentFile>> {
    handle.with_metadata(|metadata| {
        metadata
            .file_infos
            .iter()
            .enumerate()
            .filter(|(_, file)| !file.attrs.padding)
            .map(|(id, file)| TorrentFile {
                id,
                path: file.relative_filename.clone(),
                bytes: file.len,
                downloaded_bytes: file_progress.get(id).copied().unwrap_or(0),
            })
            .collect()
    })
}

impl AppState {
    pub fn options(&self, info_hash: &str) -> anyhow::Result<TorrentOptions> {
        let handle = self.loaded_handle(info_hash)?;
        let stats = handle.stats();
        let files = torrent_files(&handle, &stats.file_progress)?;
        Ok(TorrentOptions {
            settings: self.db.settings(info_hash)?,
            folder: chosen_folder(&handle)?,
            files,
        })
    }

    pub fn details(&self, info_hash: &str) -> anyhow::Result<TorrentDetails> {
        let stored = self.db.torrent(info_hash)?;
        let handle = self.loaded_handle(info_hash)?;
        let stats = handle.stats();
        let files = torrent_files(&handle, &stats.file_progress)?;
        let (piece_length, piece_count) = handle.with_metadata(|metadata| {
            let lengths = metadata.lengths();
            (
                lengths.default_piece_length(),
                lengths.total_pieces() as usize,
            )
        })?;
        let mut trackers: Vec<String> = handle
            .shared()
            .trackers
            .iter()
            .map(ToString::to_string)
            .collect();
        trackers.sort();
        let magnet_uri = build_magnet_uri(info_hash, &stored.name, &trackers);
        let api = Api::new(self.session.clone(), None);
        let mut peers: Vec<PeerInfo> = api
            .api_peer_stats(handle.id().into(), Default::default())
            .map(|snapshot| {
                snapshot
                    .peers
                    .into_iter()
                    .map(|(addr, peer)| PeerInfo {
                        addr,
                        state: peer.state.to_owned(),
                        client: peer.client_name,
                        downloaded_bytes: peer.counters.fetched_bytes,
                        uploaded_bytes: peer.counters.uploaded_bytes,
                        errors: peer.counters.errors,
                    })
                    .collect()
            })
            .unwrap_or_default();
        peers.sort_by(|a, b| a.addr.cmp(&b.addr));
        let ratio = if stats.total_bytes > 0 {
            stats.uploaded_bytes as f64 / stats.total_bytes as f64
        } else {
            0.0
        };
        Ok(TorrentDetails {
            info_hash: stored.info_hash,
            name: stored.name,
            magnet_uri,
            folder: chosen_folder(&handle)?,
            total_bytes: stats.total_bytes,
            progress_bytes: stats.progress_bytes,
            uploaded_bytes: stats.uploaded_bytes,
            ratio,
            piece_length,
            piece_count,
            trackers,
            peers,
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
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::domain::automation::Slot;
    use crate::torrents::test_support::{
        add_over_its_files, change_unnoticed, names, offline_state, restart, write_torrent, Show,
        PIECE,
    };
    use crate::torrents::{TorrentState, TorrentView};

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

    #[cfg(windows)]
    #[test]
    fn tells_windows_to_hide_the_folder() {
        use std::os::windows::fs::MetadataExt;

        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;

        use crate::adapters::storage::hidden_folder;

        tauri::async_runtime::block_on(async {
            let show = Show::new("attribute").await;
            let state = offline_state(&show.dir).await;
            let album = Album::new(&state, &show.dir).await;
            album.hide_second().await;

            let hidden = album.folder.join(hidden_folder(&album.info_hash));
            let attributes = hidden.metadata().unwrap().file_attributes();
            assert_ne!(attributes & FILE_ATTRIBUTE_HIDDEN, 0);
        });
    }
}
