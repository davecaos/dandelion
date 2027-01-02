use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{ensure, Context};
use librqbit::limits::LimitsConfig;
use librqbit::storage::StorageFactoryExt;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, Api, ListOnlyResponse, ManagedTorrent,
    Session, TorrentStats, TorrentStatsState,
};
use tauri::async_runtime;

use super::asking::check_existing_files;
use super::files::{chosen_folder, chosen_for, locations, to_text};
use super::{AppState, MissingFolder, Start, Unloaded};
use crate::adapters::db::StoredTorrent;
use crate::adapters::resume::{self, Resume, Stamp};
use crate::adapters::storage::{self, Factory, Files};
use crate::domain::settings::TorrentSettings;

fn delete_if_empty(file: &Path) -> anyhow::Result<()> {
    let metadata = file.symlink_metadata();
    if metadata.is_ok_and(|metadata| metadata.is_file() && metadata.len() == 0) {
        fs::remove_file(file).with_context(|| format!("deleting {}", file.display()))?;
    }
    Ok(())
}

fn limits(settings: &TorrentSettings) -> LimitsConfig {
    LimitsConfig {
        download_bps: settings.download_limit,
        upload_bps: settings.upload_limit,
    }
}

impl AppState {
    /// Unloads a torrent when its folder is no longer there, because its open files are of no use
    /// when the disk is connected again, and loads it when the folder is back. Returns the torrent if
    /// it is loaded.
    pub(super) async fn follow_folder(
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

    /// Adds a torrent of the list to the session, or keeps the reason why it could not.
    pub(super) async fn load(&self, info_hash: &str, start: Start) -> anyhow::Result<()> {
        let loaded = self.try_load(info_hash, start).await;
        match &loaded {
            Ok(()) => self.unloaded().remove(info_hash),
            Err(error) => self.unloaded().insert(info_hash.to_owned(), error.into()),
        };
        loaded
    }

    pub(super) async fn try_load(&self, info_hash: &str, start: Start) -> anyhow::Result<()> {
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
            ratelimits: limits(&settings),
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
        // From here on, this torrent uses it.
        let hidden = folder.join(storage::hidden_folder(info_hash));
        self.db.forget_leftover(&to_text(&hidden)?)?;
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
        // It fails if there is no hidden file, or in a disk that cannot do it, where the folder shows.
        #[cfg(windows)]
        let _ = files.hide_folder();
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
    pub(super) async fn save(
        &self,
        handle: &Arc<ManagedTorrent>,
        changed: bool,
    ) -> anyhow::Result<()> {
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
    pub(super) async fn stop(
        &self,
        handle: &Arc<ManagedTorrent>,
        stats: &TorrentStats,
    ) -> anyhow::Result<()> {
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
    pub(super) async fn unload(&self, handle: &Arc<ManagedTorrent>) -> anyhow::Result<()> {
        if let Err(error) = self.stop(handle, &handle.stats()).await {
            // Its files are only checked again.
            self.report(error.context("saving the progress of a torrent"));
        }
        let delete_files = false;
        self.session.delete(handle.id().into(), delete_files).await
    }
}

/// Finds out the files of a torrent without adding it.
pub(super) async fn inspect(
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

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;
    #[cfg(unix)]
    use std::time::Instant;

    use super::*;
    use crate::domain::automation::Slot;
    #[cfg(unix)]
    use crate::torrents::test_support::add_over_its_files;
    use crate::torrents::test_support::{
        change_unnoticed, offline_state, restart, stored, tick, Show, PIECE,
    };
    use crate::torrents::TorrentState;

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
}
