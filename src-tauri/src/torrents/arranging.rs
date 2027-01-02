use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use librqbit::{ManagedTorrent, TorrentStats, TorrentStatsState};

use super::AppState;
use crate::domain::automation::{AppSettings, AutomationStatus, Progress, Slot, Step};
use crate::domain::queue::Activity;

/// What `arrange` found out about the torrents.
struct Arranged {
    progresses: Vec<(String, Progress)>,
    /// Whether there is something to download now.
    downloading: bool,
}

#[derive(Debug, PartialEq)]
pub struct Tick {
    pub step: Step,
    /// Whether going to sleep now would stop a download, or an action that is about to happen.
    pub keep_awake: bool,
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

    /// Changes the priority of a torrent, which is its place in the list.
    pub async fn move_to(&self, info_hash: &str, index: usize, slot: Slot) -> anyhow::Result<()> {
        let _changing = self.changing.lock().await;
        self.db.move_to(info_hash, index)?;
        self.arrange(&self.db.app_settings()?, slot, Instant::now())
            .await?;
        Ok(())
    }

    /// Applies the schedule and the queue to every torrent, and tells what to do about the end of
    /// the downloads. It has to be called every second.
    pub async fn tick(&self, slot: Slot, now: Instant) -> anyhow::Result<Tick> {
        let _changing = self.changing.lock().await;
        if let Err(error) = self.discard_leftovers() {
            self.report(error);
        }
        let settings = self.db.app_settings()?;
        let arranged = self.arrange(&settings, slot, now).await?;
        let mut batch = self.batch();
        let step = batch.update(arranged.progresses, settings.after_downloads, now);
        Ok(Tick {
            step,
            keep_awake: arranged.downloading || batch.seconds_left(now).is_some(),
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
        let mut downloading = false;
        for stored in self.db.list()? {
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
                let unsaved = matches!(stats.state, TorrentStatsState::Live)
                    && self.db.resume(&stored.info_hash)?.is_none();
                if unsaved || is_settled(&stats) {
                    if let Err(error) = self.save(&handle, false).await {
                        let saving = format!("saving the progress of {}", stored.name);
                        self.report(error.context(saving));
                    }
                }
                let allowed = !self.closing.load(Ordering::Relaxed)
                    && !stored.paused
                    && settings.allows(slot, stats.finished);
                torrents.push((stored, handle, stats, allowed));
            }
        }
        let downloads = torrents
            .iter()
            .filter(|(_, _, stats, allowed)| *allowed && !stats.finished)
            .filter_map(|(stored, _, stats, _)| Some((stored.info_hash.clone(), activity(stats)?)))
            .collect();
        let chosen = self.queue().choose(downloads, settings.max_downloads, now);

        for (stored, handle, stats, allowed) in torrents {
            let runs = allowed && (stats.finished || chosen.contains(&stored.info_hash));
            if let Err(error) = self.reconcile(&handle, &stats, runs).await {
                self.report(error.context(format!("pausing or resuming {}", stored.name)));
            }
            let progress = progress(&stats, stored.paused);
            downloading |= allowed && matches!(progress, Progress::Checking | Progress::Unfinished);
            progresses.push((stored.info_hash, progress));
        }
        Ok(Arranged {
            progresses,
            downloading,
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
        Ok(AutomationStatus {
            after_downloads: self.db.app_settings()?.after_downloads,
            seconds_left: self.batch().seconds_left(now),
            failure: self.failure().take(),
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
            assert_eq!(
                tick_now,
                Tick {
                    step: Step::CountdownStarted,
                    keep_awake: true,
                }
            );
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
