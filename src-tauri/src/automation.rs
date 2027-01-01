use std::collections::HashSet;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, Timelike};
use serde::{Deserialize, Serialize};

const COUNTDOWN: Duration = Duration::from_secs(60);
const DEFAULT_MAX_DOWNLOADS: Option<NonZeroU32> = NonZeroU32::new(3);

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AfterDownloads {
    #[default]
    Nothing,
    Quit,
    Sleep,
    ShutDown,
}

/// What torrents may do during one hour of the week.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SlotMode {
    #[default]
    Active,
    Downloading,
    Seeding,
    Off,
}

/// What the user chose for the whole app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppSettings {
    pub after_downloads: AfterDownloads,
    pub schedule_enabled: bool,
    /// By day, starting on Monday, and then by hour, in local time.
    pub schedule: [[SlotMode; 24]; 7],
    /// How many torrents download at the same time. `None` means no limit.
    pub max_downloads: Option<NonZeroU32>,
    /// Where new torrents download to. `None` until the user answers.
    pub download_folder: Option<PathBuf>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            after_downloads: AfterDownloads::default(),
            schedule_enabled: false,
            schedule: Default::default(),
            max_downloads: DEFAULT_MAX_DOWNLOADS,
            download_folder: None,
        }
    }
}

impl AppSettings {
    pub fn allows(&self, slot: Slot, finished: bool) -> bool {
        if !self.schedule_enabled {
            return true;
        }
        match self.schedule[slot.day][slot.hour] {
            SlotMode::Active => true,
            SlotMode::Downloading => !finished,
            SlotMode::Seeding => finished,
            SlotMode::Off => false,
        }
    }
}

/// One hour of the week.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    day: usize,
    hour: usize,
}

impl Slot {
    pub fn now() -> Self {
        Self::at(Local::now())
    }

    fn at(time: impl Datelike + Timelike) -> Self {
        Self {
            day: time.weekday().num_days_from_monday() as usize,
            hour: time.hour() as usize,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Progress {
    /// Whether it is finished is not known until its files are checked.
    Checking,
    /// Downloading, or waiting for the schedule or the queue to let it download.
    Unfinished,
    Finished,
    /// Paused by the user or failed, so it is not going to finish by itself.
    Stopped,
}

#[derive(Debug, PartialEq)]
pub enum Step {
    Wait,
    CountdownStarted,
    Act,
}

/// The torrents that download together, until none is left to finish.
#[derive(Default)]
pub struct Batch {
    unfinished: HashSet<String>,
    any_completed: bool,
    deadline: Option<Instant>,
}

impl Batch {
    pub fn update(
        &mut self,
        torrents: Vec<(String, Progress)>,
        action: AfterDownloads,
        now: Instant,
    ) -> Step {
        let mut checking = false;
        let mut unfinished = HashSet::new();
        for (info_hash, progress) in torrents {
            let was_unfinished = self.unfinished.contains(&info_hash);
            match progress {
                Progress::Checking => {
                    checking = true;
                    if was_unfinished {
                        unfinished.insert(info_hash);
                    }
                }
                Progress::Unfinished => {
                    unfinished.insert(info_hash);
                }
                Progress::Finished => self.any_completed |= was_unfinished,
                Progress::Stopped => {}
            }
        }
        self.unfinished = unfinished;

        if checking || !self.unfinished.is_empty() {
            self.deadline = None;
            return Step::Wait;
        }
        if !self.any_completed || action == AfterDownloads::Nothing {
            self.end();
            return Step::Wait;
        }
        match self.deadline {
            None => {
                self.deadline = Some(now + COUNTDOWN);
                Step::CountdownStarted
            }
            Some(deadline) if now >= deadline => {
                self.end();
                Step::Act
            }
            Some(_) => Step::Wait,
        }
    }

    pub fn cancel_countdown(&mut self) {
        if self.deadline.is_some() {
            self.end();
        }
    }

    pub fn seconds_left(&self, now: Instant) -> Option<u64> {
        let left = self.deadline?.saturating_duration_since(now);
        Some(left.as_secs_f64().ceil() as u64)
    }

    fn end(&mut self) {
        self.any_completed = false;
        self.deadline = None;
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationStatus {
    pub after_downloads: AfterDownloads,
    /// Until the action is done. `None` when there is no countdown.
    pub seconds_left: Option<u64>,
    /// Something that went wrong in the background. Each failure is reported once.
    pub failure: Option<String>,
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::Progress::*;
    use super::*;

    const MONDAY_1AM: Slot = Slot { day: 0, hour: 1 };

    #[test]
    fn follows_the_mode_of_each_hour() {
        let cases = [
            (SlotMode::Active, true, true),
            (SlotMode::Downloading, true, false),
            (SlotMode::Seeding, false, true),
            (SlotMode::Off, false, false),
        ];
        for (mode, downloads, seeds) in cases {
            let mut settings = AppSettings {
                schedule_enabled: true,
                ..Default::default()
            };
            settings.schedule[0][1] = mode;

            assert_eq!(settings.allows(MONDAY_1AM, false), downloads, "{mode:?}");
            assert_eq!(settings.allows(MONDAY_1AM, true), seeds, "{mode:?}");
            assert!(settings.allows(Slot { day: 1, hour: 0 }, false));
        }
    }

    #[test]
    fn counts_the_days_from_monday() {
        let slot = |day, hour, minute| {
            let date = NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
            Slot::at(date.and_hms_opt(hour, minute, 0).unwrap())
        };

        assert_eq!(slot(28, 0, 0), Slot { day: 0, hour: 0 });
        assert_eq!(slot(27, 23, 59), Slot { day: 6, hour: 23 });
    }

    #[test]
    fn ignores_the_schedule_when_it_is_disabled() {
        let settings = AppSettings {
            schedule: [[SlotMode::Off; 24]; 7],
            ..Default::default()
        };

        assert!(settings.allows(MONDAY_1AM, false));
    }

    #[test]
    fn reads_the_preferences_the_frontend_sends() {
        let settings: AppSettings = serde_json::from_value(serde_json::json!({
            "afterDownloads": "shutDown",
            "scheduleEnabled": true,
            "schedule": vec![["off"; 24]; 7],
            "maxDownloads": null,
            "downloadFolder": "/disk/movies",
        }))
        .unwrap();

        assert_eq!(
            settings,
            AppSettings {
                after_downloads: AfterDownloads::ShutDown,
                schedule_enabled: true,
                schedule: [[SlotMode::Off; 24]; 7],
                max_downloads: None,
                download_folder: Some("/disk/movies".into()),
            }
        );
    }

    #[test]
    fn rejects_a_schedule_that_is_not_a_whole_week() {
        let six_days = serde_json::json!({ "schedule": vec![["off"; 24]; 6] });

        assert!(serde_json::from_value::<AppSettings>(six_days).is_err());
    }

    #[test]
    fn reads_preferences_saved_before_a_field_existed() {
        let settings: AppSettings = serde_json::from_str("{}").unwrap();

        assert_eq!(settings, AppSettings::default());
    }

    /// A batch whose clock only moves when a test says so.
    struct Clock {
        batch: Batch,
        now: Instant,
    }

    impl Clock {
        fn new() -> Self {
            Self {
                batch: Batch::default(),
                now: Instant::now(),
            }
        }

        fn wait(&mut self, seconds: u64) {
            self.now += Duration::from_secs(seconds);
        }

        fn see(&mut self, torrents: &[Progress]) -> Step {
            self.see_with(torrents, AfterDownloads::Quit)
        }

        fn see_with(&mut self, torrents: &[Progress], action: AfterDownloads) -> Step {
            let torrents = torrents
                .iter()
                .enumerate()
                .map(|(id, &progress)| (id.to_string(), progress))
                .collect();
            self.batch.update(torrents, action, self.now)
        }

        fn seconds_left(&self) -> Option<u64> {
            self.batch.seconds_left(self.now)
        }
    }

    #[test]
    fn acts_a_minute_after_the_last_download_finishes() {
        let mut clock = Clock::new();
        assert_eq!(clock.see(&[Unfinished, Unfinished]), Step::Wait);
        assert_eq!(clock.see(&[Finished, Unfinished]), Step::Wait);
        assert_eq!(clock.seconds_left(), None);

        assert_eq!(clock.see(&[Finished, Finished]), Step::CountdownStarted);
        assert_eq!(clock.seconds_left(), Some(60));
        clock.wait(59);
        assert_eq!(clock.see(&[Finished, Finished]), Step::Wait);
        assert_eq!(clock.seconds_left(), Some(1));
        clock.wait(1);
        assert_eq!(clock.see(&[Finished, Finished]), Step::Act);

        assert_eq!(clock.see(&[Finished, Finished]), Step::Wait);
        assert_eq!(clock.seconds_left(), None);
    }

    #[test]
    fn does_nothing_when_every_torrent_was_already_finished() {
        let mut clock = Clock::new();

        assert_eq!(clock.see(&[Checking, Checking]), Step::Wait);
        assert_eq!(clock.see(&[Finished, Checking]), Step::Wait);
        assert_eq!(clock.see(&[Finished, Finished]), Step::Wait);
        assert_eq!(clock.see(&[]), Step::Wait);
    }

    #[test]
    fn waits_for_torrents_that_are_being_checked() {
        let mut clock = Clock::new();
        clock.see(&[Unfinished, Unfinished]);

        assert_eq!(clock.see(&[Finished, Checking]), Step::Wait);
        assert_eq!(clock.see(&[Finished, Finished]), Step::CountdownStarted);
    }

    #[test]
    fn counts_a_download_that_was_checked_again_before_finishing() {
        let mut clock = Clock::new();
        clock.see(&[Unfinished]);

        assert_eq!(clock.see(&[Checking]), Step::Wait);
        assert_eq!(clock.see(&[Finished]), Step::CountdownStarted);
    }

    #[test]
    fn does_not_wait_for_stopped_torrents_but_needs_one_to_finish() {
        let mut clock = Clock::new();
        clock.see(&[Unfinished, Unfinished]);
        assert_eq!(clock.see(&[Stopped, Stopped]), Step::Wait);

        clock.see(&[Unfinished, Unfinished]);
        assert_eq!(clock.see(&[Finished, Stopped]), Step::CountdownStarted);
    }

    #[test]
    fn removing_a_download_does_not_count_as_finishing_it() {
        let mut clock = Clock::new();
        clock.see(&[Unfinished]);
        assert_eq!(clock.see(&[]), Step::Wait);

        clock.see(&[Unfinished, Unfinished]);
        clock.see(&[Finished, Unfinished]);
        assert_eq!(clock.see(&[Finished]), Step::CountdownStarted);
    }

    #[test]
    fn cancelling_lasts_until_another_download_finishes() {
        let mut clock = Clock::new();
        clock.see(&[Unfinished]);
        clock.see(&[Finished]);

        clock.batch.cancel_countdown();
        clock.wait(120);
        assert_eq!(clock.see(&[Finished]), Step::Wait);
        assert_eq!(clock.seconds_left(), None);

        clock.see(&[Finished, Unfinished]);
        assert_eq!(clock.see(&[Finished, Finished]), Step::CountdownStarted);
    }

    #[test]
    fn a_new_download_stops_the_countdown() {
        let mut clock = Clock::new();
        clock.see(&[Unfinished]);
        clock.see(&[Finished]);
        clock.wait(120);

        assert_eq!(clock.see(&[Finished, Unfinished]), Step::Wait);
        assert_eq!(clock.seconds_left(), None);
        assert_eq!(clock.see(&[Finished, Finished]), Step::CountdownStarted);
        assert_eq!(clock.seconds_left(), Some(60));
    }

    #[test]
    fn choosing_an_action_does_not_count_downloads_that_finished_before() {
        let mut clock = Clock::new();
        clock.see_with(&[Unfinished], AfterDownloads::Nothing);
        clock.see_with(&[Finished], AfterDownloads::Nothing);

        assert_eq!(clock.see(&[Finished]), Step::Wait);
    }

    #[test]
    fn choosing_to_do_nothing_stops_the_countdown() {
        let mut clock = Clock::new();
        clock.see(&[Unfinished]);
        clock.see(&[Finished]);

        clock.see_with(&[Finished], AfterDownloads::Nothing);

        assert_eq!(clock.seconds_left(), None);
    }
}
