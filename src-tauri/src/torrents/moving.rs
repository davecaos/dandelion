use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, ensure, Context};
use librqbit::{ManagedTorrent, TorrentStatsState};
use tauri::async_runtime;

use super::files::{check_folder, chosen_folder, locations, own_files, resolve, to_text};
use super::listing::file_kind;
use super::{AppState, Copying, Start, Unloaded};
use crate::adapters::relocation::Relocation;
use crate::adapters::resume::{self, Resume};

/// Long enough for a torrent that was just loaded again and whose files have not changed, unless it
/// waits for others: librqbit checks three at a time.
const CHECK_TIMEOUT: Duration = Duration::from_secs(5);

impl AppState {
    /// Moves the files of a torrent to another folder. They are copied if it is in another disk, and
    /// the old ones are only deleted when all of them are there.
    pub async fn move_files(&self, info_hash: &str, folder: &Path) -> anyhow::Result<()> {
        let handle = self.loaded_handle(info_hash)?;
        // The state is looked at again below.
        let _ = tokio::time::timeout(CHECK_TIMEOUT, handle.wait_until_initialized()).await;
        let _relocating = self.relocating.read().await;
        let changing = self.changing.lock().await;
        let handle = self.loaded_handle(info_hash)?;
        check_folder(folder)?;
        let root = chosen_folder(&handle)?;
        ensure!(
            folder != root,
            "the files are already in {}",
            root.display()
        );
        let checking = matches!(handle.stats().state, TorrentStatsState::Initializing { .. });
        ensure!(!checking, "wait until the files of the torrent are checked");
        let own = handle.output_folder().strip_prefix(&root)?;
        // `join` would end it with a slash if the torrent has no folder of its own.
        let new_folder: PathBuf = folder.iter().chain(own).collect();
        let new_folder = to_text(&new_folder)?;
        if let Some((file, name)) = self.shared_file(&handle)? {
            bail!(
                "the files were not moved, because another torrent in the list ({name}) also uses {}",
                file.display()
            );
        }
        let old_files = locations(&handle)?;
        let new_files = old_files
            .iter()
            .map(|file| Ok(folder.join(file.strip_prefix(&root)?)))
            .collect::<anyhow::Result<Vec<_>>>()?;
        self.ensure_not_copying(info_hash, &new_files)?;
        let mut relocation = Relocation::new(&root, folder, &own_files(&handle, &root)?)?;
        let kind = handle.with_metadata(|metadata| file_kind(&metadata.file_infos))?;
        let start = Start {
            paused: handle.is_paused(),
            ..Default::default()
        };
        self.unload(&handle).await?;

        // From here on, the torrent has to be loaded again whatever happens.
        let (relocated, _changing) = match relocation.rename(self.rename) {
            Ok(true) => (Ok(relocation), changing),
            Ok(false) => {
                let copying = Arc::new(Copying {
                    kind,
                    files: [&old_files[..], &new_files].concat(),
                    done: AtomicU64::default(),
                    total: relocation.bytes(),
                });
                let unloaded = Unloaded {
                    reason: "its files are being moved".to_owned(),
                    missing_folder: None,
                    asking: false,
                    copying: Some(copying.clone()),
                };
                self.unloaded().insert(info_hash.to_owned(), unloaded);
                drop(changing);
                let closing = self.closing.clone();
                let copy = self.copy;
                let copy = move || copy(relocation, &copying.done, &closing);
                let copied = async_runtime::spawn_blocking(copy).await;
                let copied = copied.map_err(anyhow::Error::from).flatten();
                (copied, self.changing.lock().await)
            }
            Err(error) => (Err(error), changing),
        };
        let finished = relocated.and_then(|mut relocation| {
            if let Err(error) = self.db.set_folder(info_hash, Some(&new_folder)) {
                relocation.undo().with_context(|| format!("{error:#}"))?;
                return Err(error);
            }
            if let Err(error) = self.follow_copies(info_hash, &old_files, &new_files) {
                // The files are only checked again.
                self.report(error.context("saving the progress of a torrent"));
            }
            Ok(relocation.finish(&root))
        });
        let loaded = self.load(info_hash, start).await;
        let failures = finished?;
        ensure!(
            failures.is_empty(),
            "the files were moved, but these could not be deleted from the old folder: {}",
            failures.join(", ")
        );
        loaded
    }

    /// A file of a torrent that another one also uses, and the name of that one.
    pub(super) fn shared_file(
        &self,
        owner: &ManagedTorrent,
    ) -> anyhow::Result<Option<(PathBuf, String)>> {
        let files: HashSet<_> = resolve(&locations(owner)?).collect();
        for other in self.handles() {
            if other.id() == owner.id() {
                continue;
            }
            if let Some(file) = resolve(&locations(&other)?).find(|file| files.contains(file)) {
                return Ok(Some((file, other.name().unwrap_or_default())));
            }
        }
        Ok(None)
    }

    /// Fails if one of `files` is being copied for another torrent, because either the old one or the
    /// copy will be deleted.
    pub(super) fn ensure_not_copying(
        &self,
        info_hash: &str,
        files: &[PathBuf],
    ) -> anyhow::Result<()> {
        let files: HashSet<_> = resolve(files).collect();
        for (other, unloaded) in self.unloaded().iter() {
            let copying = unloaded.copying.as_ref().filter(|_| other != info_hash);
            if copying.is_some_and(|other| resolve(&other.files).any(|file| files.contains(&file)))
            {
                let name = self.db.torrent(other)?.name;
                bail!("wait until the files of {name} are in the other folder");
            }
        }
        Ok(())
    }

    /// Accepts the copies of the files of a torrent as they are, if the files have not changed since
    /// its progress was saved. Their dates can differ, because some disks store them less exactly.
    pub(super) fn follow_copies(
        &self,
        info_hash: &str,
        files: &[PathBuf],
        copies: &[PathBuf],
    ) -> anyhow::Result<()> {
        let Some(saved) = self.db.resume(info_hash)? else {
            return Ok(());
        };
        if saved.stamps != resume::stamps(files)? {
            return Ok(());
        }
        let stamps = resume::stamps(copies)?;
        self.db
            .set_resume(info_hash, Some(&Resume { stamps, ..saved }))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::ErrorKind;
    use std::num::NonZeroU32;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::OnceLock;
    use std::time::Instant;

    use super::*;
    use crate::domain::automation::{Slot, SlotMode, Step};
    use crate::domain::file_kind::FileKind;
    use crate::domain::settings::TorrentSettings;
    use crate::torrents::arranging::Tick;
    use crate::torrents::test_support::{
        add_over_its_files, change_unnoticed, names, restart, schedule, tick, write_torrent, Show,
        PIECE,
    };
    use crate::torrents::{TorrentState, TorrentView};

    #[test]
    fn moves_the_files_of_a_torrent_to_another_folder() {
        tauri::async_runtime::block_on(async {
            let mut show = Show::new("move").await;
            let movie_hash = show.add_unfinished("movie.mkv", 3).await;
            let [first, second] = ["first", "second"].map(|name| show.dir.join(name));
            for folder in [&first, &second] {
                std::fs::create_dir(folder).unwrap();
            }
            // As those of the first versions.
            show.state.db.set_folder(&show.info_hash, None).unwrap();
            restart(&show.state, &show.info_hash).await;
            change_unnoticed(&show.dir.join("show/2.mkv"));

            for (from, to) in [(&show.dir, &first), (&first, &second)] {
                let state = &show.state;
                for info_hash in [&show.info_hash, &movie_hash] {
                    let options = state.options(info_hash).unwrap();
                    assert_eq!(options.folder, *from);
                    let limit = options.settings.download_limit.map_or(PIECE, |_| 2 * PIECE);
                    let settings = TorrentSettings {
                        download_limit: NonZeroU32::new(limit),
                        ..options.settings
                    };
                    state.update_settings(info_hash, settings).await.unwrap();
                    state.move_files(info_hash, to).await.unwrap();
                    restart(state, info_hash).await;
                    assert_eq!(state.options(info_hash).unwrap().folder, *to);
                }
                let views = state.list(Slot::now()).unwrap().into_iter();
                let states: Vec<_> = views.map(|view| view.state).collect();
                assert_eq!(states, [TorrentState::Seeding, TorrentState::Downloading]);
                assert_eq!(names(to), ["movie.mkv", "show"]);
                assert_eq!(names(&to.join("show")), ["1.mkv", "2.mkv"]);
                assert!(!from.join("show").exists());
                assert!(!from.join("movie.mkv").exists());
                // The second time, as if it was another disk.
                show.state.rename = |_, _| Err(ErrorKind::CrossesDevices.into());
            }
            assert!(first.exists());
        });
    }

    #[test]
    fn leaves_the_torrent_where_it_was_if_it_cannot_be_moved() {
        tauri::async_runtime::block_on(async {
            let mut show = Show::new("move-fails").await;
            show.state.rename = |_, _| Err(ErrorKind::CrossesDevices.into());
            let Show {
                state, info_hash, ..
            } = &show;
            let folder = show.dir.join("other");
            let move_files = async |folder: &Path| {
                let moved = state.move_files(info_hash, folder).await;
                let error = moved.unwrap_err().to_string();
                show.handle().wait_until_initialized().await.unwrap();
                assert_eq!(show.view().state, TorrentState::Seeding);
                assert_eq!(names(&show.dir.join("show")), ["1.mkv", "2.mkv"]);
                error
            };

            assert!(move_files(&show.dir).await.contains("already in"));
            assert!(move_files(&folder).await.contains("is not there"));

            std::fs::create_dir_all(folder.join("show")).unwrap();
            std::fs::write(folder.join("show/2.mkv"), "mine").unwrap();
            assert!(move_files(&folder).await.contains("already there"));
            assert_eq!(names(&folder.join("show")), ["2.mkv"]);

            std::fs::remove_dir_all(folder.join("show")).unwrap();
            state.closing.store(true, Ordering::Relaxed);
            assert!(move_files(&folder).await.contains("closed"));
            assert_eq!(names(&folder), [""; 0]);
        });
    }

    #[test]
    fn does_not_take_the_files_of_another_torrent() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("shared").await;
            let Show {
                state, info_hash, ..
            } = &show;
            let folder = show.dir.join("show");
            std::fs::write(folder.join("3.mkv"), vec![3; PIECE as usize]).unwrap();
            let (torrent, other) = write_torrent(&folder).await;
            add_over_its_files(state, &torrent, &other).await;
            let new_folder = show.dir.join("other");
            std::fs::create_dir(&new_folder).unwrap();

            let error = state.move_files(info_hash, &new_folder).await.unwrap_err();
            assert!(error.to_string().contains("(show) also uses"), "{error}");
            assert_eq!(names(&folder), ["1.mkv", "2.mkv", "3.mkv"]);
            assert_eq!(show.view().state, TorrentState::Seeding);

            state.remove(&other, false).await.unwrap();
            state.move_files(info_hash, &new_folder).await.unwrap();
            assert_eq!(names(&folder), ["3.mkv"]);
        });
    }

    #[cfg(unix)]
    #[test]
    fn does_not_take_the_files_that_another_torrent_uses_through_a_link() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("shared-link").await;
            let Show {
                state, info_hash, ..
            } = &show;
            let folder = show.dir.join("show");
            std::fs::write(folder.join("3.mkv"), vec![3; PIECE as usize]).unwrap();
            let (torrent, other) = write_torrent(&folder).await;
            let [link, new_folder] = ["link", "other"].map(|name| show.dir.join(name));
            std::os::unix::fs::symlink(&show.dir, &link).unwrap();
            state.set_download_folder(link).unwrap();
            add_over_its_files(state, &torrent, &other).await;
            std::fs::create_dir(&new_folder).unwrap();

            let error = state.move_files(info_hash, &new_folder).await.unwrap_err();

            assert!(error.to_string().contains("(show) also uses"), "{error}");
            assert_eq!(names(&folder), ["1.mkv", "2.mkv", "3.mkv"]);
        });
    }

    async fn wait_until(done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done() {
            assert!(Instant::now() < deadline, "it takes too long");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Waits until every file of the torrent was copied.
    async fn wait_for_the_copy(show: &Show) -> TorrentView {
        let is_copied = |view: TorrentView| {
            view.state == TorrentState::Moving && view.total_bytes == Some(view.progress_bytes)
        };
        wait_until(|| is_copied(show.view())).await;
        show.view()
    }

    fn wait_for(done: &AtomicBool) {
        tauri::async_runtime::block_on(wait_until(|| done.load(Ordering::Relaxed)));
    }

    #[test]
    fn waits_for_the_files_that_are_being_copied() {
        static SEEN: AtomicBool = AtomicBool::new(false);
        tauri::async_runtime::block_on(async {
            let mut show = Show::new("copying").await;
            show.state.rename = |_, _| Err(ErrorKind::CrossesDevices.into());
            show.state.copy = |relocation, done, closing| {
                let copied = relocation.copy(done, closing);
                wait_for(&SEEN);
                copied
            };
            let Show {
                state, info_hash, ..
            } = &show;
            let movie_hash = show.add_unfinished("movie.mkv", 3).await;
            state.set_app_settings(&schedule(SlotMode::Active)).unwrap();
            tick(state).await;
            let folder = show.dir.join("other");
            std::fs::create_dir(&folder).unwrap();

            let watch = async {
                let view = wait_for_the_copy(&show).await;
                assert_eq!(view.kind, FileKind::Folder);
                assert_eq!(view.progress_bytes, 3 * u64::from(PIECE));
                assert_eq!(view.error, None);
                let movie = vec![3; PIECE as usize];
                std::fs::write(show.dir.join("movie.mkv"), movie).unwrap();
                restart(state, &movie_hash).await;
                let now = Instant::now();
                let waiting = Tick {
                    step: Step::Wait,
                    keep_awake: true,
                };
                assert_eq!(state.tick(Slot::now(), now).await.unwrap(), waiting);
                assert!(state.remove(info_hash, false).await.is_err());
                SEEN.store(true, Ordering::Relaxed);
            };
            let (moved, ()) = tokio::join!(state.move_files(info_hash, &folder), watch);

            moved.unwrap();
            show.handle().wait_until_initialized().await.unwrap();
            assert_eq!(tick(state).await, Step::CountdownStarted);
        });
    }

    #[test]
    fn does_not_load_a_torrent_over_files_that_are_being_copied() {
        static SEEN: AtomicBool = AtomicBool::new(false);
        tauri::async_runtime::block_on(async {
            let mut show = Show::new("copying-shared").await;
            show.state.rename = |_, _| Err(ErrorKind::CrossesDevices.into());
            show.state.copy = |relocation, done, closing| {
                let copied = relocation.copy(done, closing);
                wait_for(&SEEN);
                copied
            };
            let Show {
                state, info_hash, ..
            } = &show;
            let (old, folder) = (show.dir.join("show"), show.dir.join("other"));
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(old.join("3.mkv"), vec![3; PIECE as usize]).unwrap();
            let (torrent, other) = write_torrent(&old).await;

            let watch = async {
                wait_for_the_copy(&show).await;
                state.add(torrent.to_str().unwrap()).await.unwrap();
                let over_the_old_ones = state.reuse_files(&other).await;
                state.change_folder(&other, &folder).await.unwrap();
                let over_the_copies = state.reuse_files(&other).await;
                SEEN.store(true, Ordering::Relaxed);
                [over_the_old_ones, over_the_copies]
            };
            let (moved, loaded) = tokio::join!(state.move_files(info_hash, &folder), watch);

            moved.unwrap();
            for result in loaded {
                let error = result.unwrap_err().to_string();
                assert!(error.contains("wait until the files of show"), "{error}");
            }
            assert_eq!(names(&old), ["3.mkv"]);
            assert_eq!(names(&folder.join("show")), ["1.mkv", "2.mkv"]);
            state.reuse_files(&other).await.unwrap();
        });
    }

    #[test]
    fn does_not_move_a_torrent_to_where_another_is_being_copied() {
        static SEEN: AtomicBool = AtomicBool::new(false);
        tauri::async_runtime::block_on(async {
            let mut show = Show::new("copying-there").await;
            show.state.rename = |_, _| Err(ErrorKind::CrossesDevices.into());
            show.state.copy = |relocation, done, closing| {
                wait_for(&SEEN);
                relocation.copy(done, closing)
            };
            let Show {
                state, info_hash, ..
            } = &show;
            let [season, folder] = ["season", "other"].map(|name| show.dir.join(name));
            std::fs::create_dir(&folder).unwrap();
            std::fs::create_dir_all(season.join("show")).unwrap();
            for name in ["2.mkv", "3.mkv"] {
                std::fs::write(season.join("show").join(name), "another").unwrap();
            }
            let (torrent, other) = write_torrent(&season.join("show")).await;
            state.set_download_folder(season.clone()).unwrap();
            add_over_its_files(state, &torrent, &other).await;

            let watch = async {
                wait_until(|| show.view().state == TorrentState::Moving).await;
                let moved = state.move_files(&other, &folder).await;
                SEEN.store(true, Ordering::Relaxed);
                moved.unwrap_err().to_string()
            };
            let (moved, error) = tokio::join!(state.move_files(info_hash, &folder), watch);

            moved.unwrap();
            assert!(error.contains("wait until the files of show"), "{error}");
            assert!(state.loaded_handle(&other).is_ok());
            assert_eq!(names(&season.join("show")), ["2.mkv", "3.mkv"]);
            assert_eq!(names(&folder.join("show")), ["1.mkv", "2.mkv"]);
        });
    }

    #[test]
    fn saves_the_other_torrents_before_it_undoes_a_copy() {
        static SAVED: AtomicBool = AtomicBool::new(false);
        tauri::async_runtime::block_on(async {
            let mut show = Show::new("close-copying").await;
            show.state.rename = |_, _| Err(ErrorKind::CrossesDevices.into());
            show.state.copy = |relocation, done, closing| {
                let mut copied = relocation.copy(done, &AtomicBool::default())?;
                wait_for(closing);
                wait_for(&SAVED);
                copied.undo()?;
                bail!("Dandelion was closed");
            };
            let Show {
                state, info_hash, ..
            } = &show;
            let movie_hash = show.add_unfinished("movie.mkv", 3).await;
            let folder = show.dir.join("other");
            std::fs::create_dir(&folder).unwrap();

            let close = async {
                wait_for_the_copy(&show).await;
                assert_eq!(state.db.resume(&movie_hash).unwrap(), None);
                state.close().await;
                assert_eq!(names(&folder), [""; 0]);
            };
            let watch = async {
                wait_until(|| state.db.resume(&movie_hash).unwrap().is_some()).await;
                tick(state).await;
                let movie = state.loaded_handle(&movie_hash).unwrap();
                assert!(movie.is_paused());
                SAVED.store(true, Ordering::Relaxed);
            };
            let moving = state.move_files(info_hash, &folder);
            let (moved, (), ()) = tokio::join!(moving, close, watch);

            assert!(moved.unwrap_err().to_string().contains("closed"));
            assert_eq!(names(&show.dir.join("show")), ["1.mkv", "2.mkv"]);
        });
    }

    #[test]
    fn does_not_check_the_copies_if_only_their_dates_changed() {
        static COPY: OnceLock<PathBuf> = OnceLock::new();
        tauri::async_runtime::block_on(async {
            let mut show = Show::new("dates").await;
            let [first, second] = ["first", "second"].map(|name| show.dir.join(name));
            for folder in [&first, &second] {
                std::fs::create_dir(folder).unwrap();
            }
            tick(&show.state).await;
            COPY.set(first.join("show/2.mkv")).unwrap();
            show.state.rename = |_, _| Err(ErrorKind::CrossesDevices.into());
            show.state.copy = |relocation, done, closing| {
                let copied = relocation.copy(done, closing)?;
                let copy = fs::File::options().write(true).open(COPY.get().unwrap())?;
                copy.set_modified(std::time::UNIX_EPOCH)?;
                Ok(copied)
            };
            let info_hash = &show.info_hash;
            show.state.move_files(info_hash, &first).await.unwrap();
            change_unnoticed(COPY.get().unwrap());
            restart(&show.state, info_hash).await;
            assert_eq!(show.view().state, TorrentState::Seeding);

            show.state.copy = Relocation::copy;
            let file = fs::File::options().write(true).open(COPY.get().unwrap());
            let now = std::time::SystemTime::now();
            file.unwrap().set_modified(now).unwrap();
            show.state.move_files(info_hash, &second).await.unwrap();
            show.handle().wait_until_initialized().await.unwrap();
            assert_eq!(show.view().progress_bytes, 2 * u64::from(PIECE));
        });
    }
}
