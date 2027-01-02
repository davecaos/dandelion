use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use librqbit::{ManagedTorrent, TorrentStats, TorrentStatsState};

use super::{AppState, Start};
use crate::domain::automation::{AppSettings, AutomationStatus, Progress, Slot, Step};
use crate::domain::queue::Activity;

const BYTES_PER_MEBIBYTE: f64 = 1024.0 * 1024.0;

/// What `arrange` found out about the torrents.
struct Arranged {
    progresses: Vec<(String, Progress)>,
    names: HashMap<String, String>,
    /// Whether there is something to download now.
    downloading: bool,
    aggregate_progress: Option<f64>,
    total_download_speed: u64,
    total_upload_speed: u64,
    active_count: usize,
}

#[derive(Debug, PartialEq)]
pub struct Tick {
    pub step: Step,
    /// Whether going to sleep now would stop a download, or an action that is about to happen.
    pub keep_awake: bool,
    /// Display names of torrents that finished downloading in this tick.
    pub newly_completed: Vec<String>,
    /// Aggregate 0..=1 progress across active downloading torrents (`None` when none active).
    pub aggregate_progress: Option<f64>,
    pub total_download_speed: u64,
    pub total_upload_speed: u64,
    pub active_count: usize,
}

/// `None` when the queue has nothing to decide about the torrent.
fn activity(stats: &TorrentStats) -> Option<Activity> {
    match stats.state {
        TorrentStatsState::Paused => Some(Activity::Waiting),
        TorrentStatsState::Live => {
            let live = stats.live.as_ref();
            let receiving = live.is_some_and(|live| live.download_speed.mbps > 0.0);
            Some(if receiving {
                Activity::Receiving
            } else {
                Activity::Idle
            })
        }
        TorrentStatsState::Initializing { .. } | TorrentStatsState::Error => None,
    }
}

fn progress(stats: &TorrentStats, paused_by_user: bool) -> Progress {
    match stats.state {
        _ if paused_by_user => Progress::Stopped,
        TorrentStatsState::Error => Progress::Stopped,
        TorrentStatsState::Initializing { .. } => Progress::Checking,
        _ if stats.finished => Progress::Finished,
        _ => Progress::Unfinished,
    }
}

/// Whether the files of a torrent do not change until it is resumed or removed.
fn is_settled(stats: &TorrentStats) -> bool {
    match stats.state {
        TorrentStatsState::Paused => true,
        TorrentStatsState::Live => stats.finished,
        TorrentStatsState::Initializing { .. } | TorrentStatsState::Error => false,
    }
}

impl AppState {
    pub async fn set_paused(
        &self,
        info_hash: &str,
        paused: bool,
        slot: Slot,
    ) -> anyhow::Result<()> {
        let _changing = self.changing.lock().await;
        self.loaded_handle(info_hash)?;
        self.db.set_paused(info_hash, paused)?;
        self.arrange(&self.db.app_settings()?, slot, Instant::now())
            .await?;
        Ok(())
    }

    pub async fn pause_all(&self, slot: Slot) -> anyhow::Result<()> {
        let _changing = self.changing.lock().await;
        for stored in self.db.list()? {
            if stored.link.is_none() && !stored.paused && self.handle(&stored.info_hash)?.is_some()
            {
                self.db.set_paused(&stored.info_hash, true)?;
            }
        }
        self.arrange(&self.db.app_settings()?, slot, Instant::now())
            .await?;
        Ok(())
    }

    pub async fn resume_all(&self, slot: Slot) -> anyhow::Result<()> {
        let _changing = self.changing.lock().await;
        for stored in self.db.list()? {
            if stored.link.is_none() && stored.paused && self.handle(&stored.info_hash)?.is_some() {
                self.db.set_paused(&stored.info_hash, false)?;
            }
        }
        self.arrange(&self.db.app_settings()?, slot, Instant::now())
            .await?;
        Ok(())
    }

    /// Clears saved resume stamps and reloads the torrent so librqbit verifies every piece on disk.
    pub async fn recheck(&self, info_hash: &str) -> anyhow::Result<()> {
        let _changing = self.changing.lock().await;
        let handle = self.loaded_handle(info_hash)?;
        let paused = self.db.torrent(info_hash)?.paused;
        self.unload(&handle).await?;
        self.db.set_resume(info_hash, None)?;
        let start = Start {
            paused,
            ..Default::default()
        };
        self.load(info_hash, start).await
    }

    /// Changes the priority of a torrent, which is its place in the list.
    pub async fn move_to(&self, info_hash: &str, index: usize, slot: Slot) -> anyhow::Result<()> {
        let _changing = self.changing.lock().await;
        self.db.move_to(info_hash, index)?;
        self.arrange(&self.db.app_settings()?, slot, Instant::now())
            .await?;
        Ok(())
    }

    /// Applies the schedule, speed limits, seeding rules and queue to every torrent, and tells what
    /// to do about the end of the downloads. It has to be called every second.
    pub async fn tick(&self, slot: Slot, now: Instant) -> anyhow::Result<Tick> {
        let _changing = self.changing.lock().await;
        if let Err(error) = self.discard_leftovers() {
            self.report(error);
        }
        let settings = self.db.app_settings()?;
        let (down, up) = settings.effective_limits(slot);
        self.session.ratelimits.set_download_bps(down);
        self.session.ratelimits.set_upload_bps(up);

        let arranged = self.arrange(&settings, slot, now).await?;
        let mut batch = self.batch();
        let update = batch.update(arranged.progresses, settings.after_downloads, now);
        let newly_completed = update
            .newly_completed
            .into_iter()
            .filter_map(|hash| arranged.names.get(&hash).cloned())
            .collect();
        Ok(Tick {
            step: update.step,
            keep_awake: arranged.downloading || batch.seconds_left(now).is_some(),
            newly_completed,
            aggregate_progress: arranged.aggregate_progress,
            total_download_speed: arranged.total_download_speed,
            total_upload_speed: arranged.total_upload_speed,
            active_count: arranged.active_count,
        })
    }

    /// Pauses and resumes torrents until they are as the user, the schedule and the queue want
    /// them. The caller has to hold `changing`.
    async fn arrange(
        &self,
        settings: &AppSettings,
        slot: Slot,
        now: Instant,
    ) -> anyhow::Result<Arranged> {
        let mut torrents = Vec::new();
        let mut progresses = Vec::new();
        let mut names = HashMap::new();
        let mut seeding = Vec::new();
        let mut downloading = false;
        let mut dl_done_bytes: u64 = 0;
        let mut dl_total_bytes: u64 = 0;
        let mut total_download_speed: u64 = 0;
        let mut total_upload_speed: u64 = 0;
        let mut active_count: usize = 0;

        for (stored, has_resume) in self.db.list_with_resume()? {
            names.insert(stored.info_hash.clone(), stored.name.clone());
            if let Some(link) = &stored.link {
                self.follow_search(&stored, link).await;
                continue;
            }
            if self.copying(&stored.info_hash).is_some() {
                downloading = true;
                progresses.push((stored.info_hash, Progress::Checking));
                continue;
            }
            let handle = self.follow_folder(&stored).await.unwrap_or_else(|error| {
                self.report(error.context(format!("looking for the folder of {}", stored.name)));
                None
            });
            if let Some(handle) = handle {
                let stats = handle.stats();
                // The first time also while it downloads, so that `save` can tell later if another
                // app changed a file that was already complete.
                let unsaved = matches!(stats.state, TorrentStatsState::Live) && !has_resume;
                if unsaved || is_settled(&stats) {
                    if let Err(error) = self.save(&handle, false).await {
                        let saving = format!("saving the progress of {}", stored.name);
                        self.report(error.context(saving));
                    }
                }
                if matches!(stats.state, TorrentStatsState::Live) {
                    active_count += 1;
                    if let Some(live) = &stats.live {
                        total_download_speed +=
                            (live.download_speed.mbps * BYTES_PER_MEBIBYTE) as u64;
                        total_upload_speed += (live.upload_speed.mbps * BYTES_PER_MEBIBYTE) as u64;
                    }
                    if stats.finished {
                        seeding.push((
                            stored.info_hash.clone(),
                            stats.uploaded_bytes,
                            stats.total_bytes,
                        ));
                    } else {
                        dl_done_bytes += stats.progress_bytes;
                        dl_total_bytes += stats.total_bytes;
                    }
                }
                let allowed = !self.closing.load(Ordering::Relaxed)
                    && !stored.paused
                    && settings.allows(slot, stats.finished);
                torrents.push((stored, handle, stats, allowed));
            }
        }

        let seed_limit_reached = self.seeding().check(
            &seeding,
            settings.max_seed_ratio,
            settings.max_seed_minutes,
            now,
        );
        for info_hash in &seed_limit_reached {
            tracing::info!(%info_hash, "seeding limit reached, pausing torrent");
            if let Err(error) = self.db.set_paused(info_hash, true) {
                self.report(error.context("pausing torrent after seeding limit"));
            }
        }

        let downloads = torrents
            .iter()
            .filter(|(_, _, stats, allowed)| *allowed && !stats.finished)
            .filter_map(|(stored, _, stats, _)| Some((stored.info_hash.clone(), activity(stats)?)))
            .collect();
        let chosen = self.queue().choose(downloads, settings.max_downloads, now);

        for (mut stored, handle, stats, mut allowed) in torrents {
            if seed_limit_reached.contains(&stored.info_hash) {
                stored.paused = true;
                allowed = false;
            }
            let runs = allowed && (stats.finished || chosen.contains(&stored.info_hash));
            if let Err(error) = self.reconcile(&handle, &stats, runs).await {
                self.report(error.context(format!("pausing or resuming {}", stored.name)));
            }
            let progress = progress(&stats, stored.paused);
            downloading |= allowed && matches!(progress, Progress::Checking | Progress::Unfinished);
            progresses.push((stored.info_hash, progress));
        }

        let aggregate_progress = (dl_total_bytes > 0)
            .then(|| (dl_done_bytes as f64 / dl_total_bytes as f64).clamp(0.0, 1.0));

        Ok(Arranged {
            progresses,
            names,
            downloading,
            aggregate_progress,
            total_download_speed,
            total_upload_speed,
            active_count,
        })
    }

    /// Pauses or resumes a torrent if it is not as it should be. One that is being checked is left
    /// for the next `tick`, because whether it is finished is not known yet.
    async fn reconcile(
        &self,
        handle: &Arc<ManagedTorrent>,
        stats: &TorrentStats,
        runs: bool,
    ) -> anyhow::Result<()> {
        match stats.state {
            TorrentStatsState::Live if !runs => self.stop(handle, stats).await,
            TorrentStatsState::Paused if runs => self.session.unpause(handle).await,
            _ => Ok(()),
        }
    }

    pub fn automation_status(&self, now: Instant) -> anyhow::Result<AutomationStatus> {
        let mut queue = self.failures();
        let failure = if queue.is_empty() {
            None
        } else {
            Some(queue.drain(..).collect::<Vec<_>>().join("\n"))
        };
        Ok(AutomationStatus {
            after_downloads: self.db.app_settings()?.after_downloads,
            seconds_left: self.batch().seconds_left(now),
            failure,
        })
    }

    pub fn cancel_countdown(&self) {
        self.batch().cancel_countdown();
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use super::*;
    use crate::adapters::db::StoredTorrent;
    use crate::domain::automation::SlotMode;
    use crate::torrents::test_support::{restart, schedule, stats, stored, tick, Show};
    use crate::torrents::TorrentState;

    #[test]
    fn a_torrent_waiting_for_the_schedule_is_still_unfinished() {
        let waiting = stats(TorrentStatsState::Paused, false);
        let failed = stats(TorrentStatsState::Error, false);
        let checking = stats(TorrentStatsState::Initializing { paused: false }, false);

        assert_eq!(progress(&waiting, false), Progress::Unfinished);
        assert_eq!(progress(&waiting, true), Progress::Stopped);
        assert_eq!(progress(&failed, false), Progress::Stopped);
        assert_eq!(progress(&checking, false), Progress::Checking);
        assert_eq!(progress(&checking, true), Progress::Stopped);
    }

    #[test]
    fn keeps_the_computer_awake_only_while_something_downloads() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("awake").await;
            let state = &show.state;
            let keep_awake = async || {
                let tick = state.tick(Slot::now(), Instant::now()).await.unwrap();
                tick.keep_awake
            };
            assert!(!keep_awake().await);

            let movie = show.add_unfinished("movie.mkv", 3).await;
            assert!(keep_awake().await);

            state
                .set_app_settings(&schedule(SlotMode::Seeding))
                .unwrap();
            assert!(!keep_awake().await);

            state.set_app_settings(&AppSettings::default()).unwrap();
            state.set_paused(&movie, true, Slot::now()).await.unwrap();
            assert!(!keep_awake().await);
        });
    }

    #[test]
    fn pauses_and_resumes_a_torrent_and_remembers_it() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("pause").await;
            let stored_as_paused = || show.state.db.list().unwrap()[0].paused;
            assert_eq!(show.view().state, TorrentState::Seeding);

            show.state
                .set_paused(&show.info_hash, true, Slot::now())
                .await
                .unwrap();
            assert_eq!(show.view().state, TorrentState::Paused);
            assert!(stored_as_paused());

            show.state
                .set_paused(&show.info_hash, false, Slot::now())
                .await
                .unwrap();
            assert_eq!(show.view().state, TorrentState::Seeding);
            assert!(!stored_as_paused());
        });
    }

    #[test]
    fn pauses_and_resumes_all_torrents_at_once() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("pause-all").await;
            show.add_unfinished("movie.mkv", 3).await;

            show.state.pause_all(Slot::now()).await.unwrap();
            let states: Vec<_> = show
                .state
                .list(Slot::now())
                .unwrap()
                .into_iter()
                .map(|v| v.state)
                .collect();
            assert_eq!(states, [TorrentState::Paused, TorrentState::Paused]);

            show.state.resume_all(Slot::now()).await.unwrap();
            let states: Vec<_> = show
                .state
                .list(Slot::now())
                .unwrap()
                .into_iter()
                .map(|v| v.state)
                .collect();
            assert_eq!(states, [TorrentState::Seeding, TorrentState::Downloading]);
        });
    }

    #[test]
    fn rechecks_a_torrent_and_detects_modified_files() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("recheck").await;
            tick(&show.state).await;
            assert!(show.state.db.resume(&show.info_hash).unwrap().is_some());

            let episode = show.dir.join("show/2.mkv");
            crate::torrents::test_support::change_unnoticed(&episode);

            show.state.recheck(&show.info_hash).await.unwrap();
            show.handle().wait_until_initialized().await.unwrap();
            assert_eq!(show.view().state, TorrentState::Downloading);
        });
    }

    #[test]
    fn follows_the_schedule_without_forgetting_what_the_user_paused() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("schedule").await;
            let state = &show.state;
            let set_paused = |paused| state.set_paused(&show.info_hash, paused, Slot::now());

            state
                .set_app_settings(&schedule(SlotMode::Downloading))
                .unwrap();
            tick(state).await;
            assert_eq!(show.view().state, TorrentState::Scheduled);
            tick(state).await;
            assert_eq!(
                state.automation_status(Instant::now()).unwrap().failure,
                None
            );

            set_paused(true).await.unwrap();
            assert_eq!(show.view().state, TorrentState::Paused);
            set_paused(false).await.unwrap();
            assert_eq!(show.view().state, TorrentState::Scheduled);

            state
                .set_app_settings(&schedule(SlotMode::Seeding))
                .unwrap();
            tick(state).await;
            assert_eq!(show.view().state, TorrentState::Seeding);

            set_paused(true).await.unwrap();
            tick(state).await;
            assert_eq!(show.view().state, TorrentState::Paused);
        });
    }

    #[test]
    fn downloads_first_what_is_at_the_top_of_the_list() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("queue").await;
            let state = &show.state;
            show.add_unfinished("first.mkv", 3).await;
            let second = show.add_unfinished("second.mkv", 4).await;
            let states = || {
                let list = state.list(Slot::now()).unwrap();
                let states = list.into_iter().map(|view| (view.name, view.state));
                states.collect::<Vec<_>>()
            };
            let row = |name: &str, state| (name.to_owned(), state);
            state
                .set_app_settings(&AppSettings {
                    max_downloads: NonZeroU32::new(1),
                    ..Default::default()
                })
                .unwrap();

            tick(state).await;
            assert_eq!(
                states(),
                [
                    row("show", TorrentState::Seeding),
                    row("first.mkv", TorrentState::Downloading),
                    row("second.mkv", TorrentState::Queued),
                ]
            );

            state.move_to(&second, 0, Slot::now()).await.unwrap();
            assert_eq!(
                states(),
                [
                    row("second.mkv", TorrentState::Downloading),
                    row("show", TorrentState::Seeding),
                    row("first.mkv", TorrentState::Queued),
                ]
            );

            state.set_paused(&second, true, Slot::now()).await.unwrap();
            assert_eq!(states()[2], row("first.mkv", TorrentState::Downloading));
            assert!(state.move_to("missing", 0, Slot::now()).await.is_err());
        });
    }

    #[test]
    fn counts_down_when_the_last_missing_file_is_there() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("countdown").await;
            let state = &show.state;
            let seconds_left = || {
                let status = state.automation_status(Instant::now()).unwrap();
                status.seconds_left
            };
            state.set_app_settings(&schedule(SlotMode::Active)).unwrap();
            assert_eq!(tick(state).await, Step::Wait);

            let missing = show.dir.join("show/1.mkv");
            let content = std::fs::read(&missing).unwrap();
            std::fs::write(&missing, vec![0; content.len()]).unwrap();
            restart(state, &show.info_hash).await;
            assert_eq!(show.view().state, TorrentState::Downloading);
            assert_eq!(tick(state).await, Step::Wait);
            assert_eq!(seconds_left(), None);

            std::fs::write(&missing, content).unwrap();
            restart(state, &show.info_hash).await;
            let tick_now = state.tick(Slot::now(), Instant::now()).await.unwrap();
            assert_eq!(tick_now.step, Step::CountdownStarted);
            assert!(tick_now.keep_awake);
            assert_eq!(tick_now.newly_completed, ["show"]);
            assert_eq!(seconds_left(), Some(60));

            state.cancel_countdown();
            assert_eq!(tick(state).await, Step::Wait);
            assert_eq!(seconds_left(), None);
        });
    }

    #[test]
    fn applies_the_schedule_even_if_another_torrent_could_not_be_restored() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("unrestored").await;
            let broken = StoredTorrent {
                info_hash: "a".repeat(40),
                ..stored()
            };
            show.state.db.insert(&broken, b"broken").unwrap();
            show.state
                .set_app_settings(&schedule(SlotMode::Off))
                .unwrap();

            assert_eq!(tick(&show.state).await, Step::Wait);

            assert!(show.handle().is_paused());
        });
    }
}
