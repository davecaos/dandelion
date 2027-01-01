use std::path::PathBuf;

use anyhow::{ensure, Context};
use librqbit::ManagedTorrent;

use super::files::{chosen_folder, own_files};
use super::AppState;
use crate::adapters::discard;
use crate::adapters::storage;

impl AppState {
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
}

#[cfg(test)]
mod tests {
    use crate::adapters::db::StoredTorrent;
    use crate::domain::automation::Slot;
    use crate::torrents::test_support::{offline_state, stored, tick, write_torrent, Show, PIECE};
    use crate::torrents::{to_message, Start, TorrentState};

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
