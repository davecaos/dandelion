use std::io::ErrorKind;
use std::path::Path;

use anyhow::{bail, ensure, Context};
use librqbit::{AddTorrent, ListOnlyResponse};

use super::files::{check_folder, to_text};
use super::loading::inspect;
use super::{AppState, ExistingFiles, Start};

pub(super) fn check_existing_files(found: &ListOnlyResponse, folder: &Path) -> anyhow::Result<()> {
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

impl AppState {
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
}

#[cfg(test)]
mod tests {
    use std::time::Instant;
    #[cfg(unix)]
    use std::{fs::Permissions, os::unix::fs::PermissionsExt};

    use super::*;
    use crate::domain::automation::Slot;
    use crate::torrents::test_support::{
        offline_state, receiver, share, tick_until, write_torrent, Show, PIECE,
    };
    #[cfg(unix)]
    use crate::torrents::to_message;
    use crate::torrents::TorrentState;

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
}
