use std::path::{Path, PathBuf};

use anyhow::{ensure, Context};
use librqbit::ManagedTorrent;
use tauri::async_runtime;

use super::files::{chosen_folder, own_files, to_text};
use super::AppState;
use crate::adapters::discard;
use crate::adapters::storage;

/// Whether the folder that was chosen for a torrent is there, by its `hidden` one. Only torrents with
/// several files hide some, and those have a folder of their own inside the one that was chosen.
fn is_disk_there(hidden: &Path) -> bool {
    hidden.ancestors().nth(2).is_some_and(Path::is_dir)
}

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
                .await
                .context("the torrent was removed, but its files were not")?;
            ensure!(
                failures.is_empty(),
                "the torrent was removed, but these files could not be moved to the Trash: {}",
                failures.join(", ")
            );
            return Ok(());
        }
        let Some(folder) = folder else {
            return Ok(());
        };
        let hidden = folder.join(storage::hidden_folder(info_hash));
        let discarded = if storage::is_there(&hidden) {
            let discard = self.discard;
            let path = hidden.clone();
            async_runtime::spawn_blocking(move || discard(&path))
                .await
                .map_err(anyhow::Error::from)
                .flatten()
        } else if is_disk_there(&hidden) {
            Ok(())
        } else {
            to_text(&hidden).and_then(|hidden| self.db.add_leftover(&hidden))
        };
        discarded.with_context(|| {
            let hidden = hidden.display();
            format!("the torrent was removed, but {hidden} could not be moved to the Trash")
        })
    }

    /// Gets rid of what was hidden of the torrents that were removed while their disk was not
    /// connected, if it is now. The caller has to hold `changing`.
    pub(super) fn discard_leftovers(&self) -> anyhow::Result<()> {
        let mut failures = Vec::new();
        for leftover in self.db.leftovers()? {
            let hidden = Path::new(&leftover);
            if !is_disk_there(hidden) {
                continue;
            }
            if storage::is_there(hidden) {
                if let Err(error) = (self.discard)(hidden) {
                    failures.push(format!("{leftover}: {error:#}"));
                }
            }
            // Also if it failed, so that it is not tried again every second.
            self.db.forget_leftover(&leftover)?;
        }
        ensure!(
            failures.is_empty(),
            "these folders of torrents that were removed could not be moved to the Trash: {}",
            failures.join(", ")
        );
        Ok(())
    }

    /// Returns what went wrong.
    async fn discard_files(&self, handle: &ManagedTorrent) -> anyhow::Result<Vec<String>> {
        // librqbit would also delete the folder the user chose, if nothing else is in it.
        let root = chosen_folder(handle)?;
        let own = own_files(handle, &root)?;
        let discard = self.discard;
        async_runtime::spawn_blocking(move || {
            let found = discard::find(&root, &own)?;
            let mut failures: Vec<_> = found
                .unexpected
                .iter()
                .map(|path| format!("{}: it is a folder", path.display()))
                .collect();
            for path in found.entries {
                if let Err(error) = discard(&path) {
                    failures.push(format!("{}: {error:#}", path.display()));
                }
            }
            Ok(failures)
        })
        .await
        .map_err(anyhow::Error::from)
        .flatten()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Instant;

    use crate::adapters::db::StoredTorrent;
    use crate::adapters::storage::hidden_folder;
    use crate::domain::automation::Slot;
    use crate::domain::settings::TorrentSettings;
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

    /// Removes the torrent while its disk is not connected, and connects it afterwards. Returns the
    /// hidden folder, which has a part of the second file.
    async fn remove_unplugged(show: &Show) -> PathBuf {
        let Show {
            state, info_hash, ..
        } = show;
        let folder = show.dir.join("disk/show");
        state.unload(&show.handle()).await.unwrap();
        state.db.set_folder(info_hash, folder.to_str()).unwrap();
        assert!(state.load(info_hash, Start::default()).await.is_err());

        state.remove(info_hash, false).await.unwrap();
        tick(state).await;

        let hidden = folder.join(hidden_folder(info_hash));
        std::fs::create_dir_all(&hidden).unwrap();
        std::fs::write(hidden.join("1"), "part").unwrap();
        hidden
    }

    #[test]
    fn deletes_the_hidden_files_of_a_removed_torrent_when_its_disk_is_back() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("leftover").await;
            let hidden = remove_unplugged(&show).await;
            let mine = hidden.with_file_name("1.mkv");
            std::fs::write(&mine, "mine").unwrap();

            tick(&show.state).await;

            assert!(!hidden.exists());
            assert!(mine.exists());
            assert_eq!(show.state.db.leftovers().unwrap(), [""; 0]);
            let status = show.state.automation_status(Instant::now()).unwrap();
            assert_eq!(status.failure, None);
        });
    }

    #[test]
    fn tells_once_that_the_hidden_files_of_a_removed_torrent_could_not_be_deleted() {
        tauri::async_runtime::block_on(async {
            let mut show = Show::new("leftover-fails").await;
            show.state.discard = |_| anyhow::bail!("there is no Trash");
            let hidden = remove_unplugged(&show).await;
            let failure = async || {
                tick(&show.state).await;
                let status = show.state.automation_status(Instant::now());
                status.unwrap().failure
            };

            let error = failure().await.unwrap();

            assert!(error.contains(hidden.to_str().unwrap()), "{error}");
            assert!(error.contains("there is no Trash"), "{error}");
            assert_eq!(failure().await, None);
            assert!(hidden.exists());
        });
    }

    #[test]
    fn forgets_a_torrent_without_hidden_files_when_its_disk_is_back() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("leftover-none").await;
            let hidden = remove_unplugged(&show).await;
            std::fs::remove_dir_all(hidden.parent().unwrap()).unwrap();
            assert_eq!(show.state.db.leftovers().unwrap().len(), 1);

            tick(&show.state).await;

            assert_eq!(show.state.db.leftovers().unwrap(), [""; 0]);
        });
    }

    #[test]
    fn keeps_the_hidden_files_of_a_torrent_that_was_added_again() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("leftover-again").await;
            let Show {
                state, info_hash, ..
            } = &show;
            let hidden = remove_unplugged(&show).await;

            state.set_download_folder(show.dir.join("disk")).unwrap();
            state
                .add(show.torrent_path.to_str().unwrap())
                .await
                .unwrap();
            show.handle().wait_until_initialized().await.unwrap();
            let settings = TorrentSettings {
                only_files: Some(vec![0]),
                ..Default::default()
            };
            state.update_settings(info_hash, settings).await.unwrap();
            tick(state).await;

            assert!(hidden.join("1").exists());
        });
    }
}
