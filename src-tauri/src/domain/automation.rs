use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::ensure;
use chrono::{Datelike, Local, Timelike};
use serde::{Deserialize, Serialize};

use crate::domain::settings::validate_speed_limit;

const COUNTDOWN: Duration = Duration::from_secs(60);
const DEFAULT_MAX_DOWNLOADS: Option<NonZeroU32> = NonZeroU32::new(3);
const MIN_LISTEN_PORT: u16 = 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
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
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum SlotMode {
    #[default]
    Active,
    /// Download and seed using the reduced speed limits.
    Slow,
    Downloading,
    Seeding,
    Off,
}

fn default_true() -> bool {
    true
}

/// What the user chose for the whole app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(default, rename_all = "camelCase")]
pub struct AppSettings {
    pub after_downloads: AfterDownloads,
    pub schedule_enabled: bool,
    /// By day, starting on Monday, and then by hour, in local time.
    #[cfg_attr(test, ts(type = "SlotMode[][]"))]
    pub schedule: [[SlotMode; 24]; 7],
    /// How many torrents download at the same time. `None` means no limit.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub max_downloads: Option<NonZeroU32>,
    /// Where new torrents download to. `None` until the user answers.
    #[cfg_attr(test, ts(type = "string | null"))]
    pub download_folder: Option<PathBuf>,
    /// Global download limit in bytes per second. `None` means no limit.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub global_download_limit: Option<NonZeroU32>,
    /// Global upload limit in bytes per second. `None` means no limit.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub global_upload_limit: Option<NonZeroU32>,
    /// Alternative download limit in bytes per second during `SlotMode::Slow` hours.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub alt_download_limit: Option<NonZeroU32>,
    /// Alternative upload limit in bytes per second during `SlotMode::Slow` hours.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub alt_upload_limit: Option<NonZeroU32>,
    /// Pause a seeding torrent once its share ratio reaches this value.
    pub max_seed_ratio: Option<f64>,
    /// Pause a seeding torrent once it has seeded for this many minutes.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub max_seed_minutes: Option<NonZeroU32>,
    /// Keep running in the system tray when closing the main window.
    pub minimize_to_tray: bool,
    /// Show a desktop notification when a torrent finishes downloading.
    #[serde(default = "default_true")]
    pub notify_on_complete: bool,
    /// Fixed TCP listen port (`None` picks the first free port in 4240..4259). Takes effect on restart.
    pub listen_port: Option<u16>,
    /// Ask the router to forward the listen port over UPnP. Takes effect on restart.
    #[serde(default = "default_true")]
    pub enable_upnp: bool,
    /// Enable DHT for finding peers without trackers. Takes effect on restart.
    #[serde(default = "default_true")]
    pub enable_dht: bool,
    /// Network interface to bind to (e.g. a VPN tunnel like `utun4` or `tun0`). Takes effect on restart.
    pub bind_interface: Option<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            after_downloads: AfterDownloads::default(),
            schedule_enabled: false,
            schedule: Default::default(),
            max_downloads: DEFAULT_MAX_DOWNLOADS,
            download_folder: None,
            global_download_limit: None,
            global_upload_limit: None,
            alt_download_limit: None,
            alt_upload_limit: None,
            max_seed_ratio: None,
            max_seed_minutes: None,
            minimize_to_tray: false,
            notify_on_complete: true,
            listen_port: None,
            enable_upnp: true,
            enable_dht: true,
            bind_interface: None,
        }
    }
}

impl AppSettings {
    pub fn validate(&self) -> anyhow::Result<()> {
        validate_speed_limit(self.global_download_limit)?;
        validate_speed_limit(self.global_upload_limit)?;
        validate_speed_limit(self.alt_download_limit)?;
        validate_speed_limit(self.alt_upload_limit)?;
        if let Some(ratio) = self.max_seed_ratio {
            ensure!(
                ratio.is_finite() && ratio > 0.0,
                "seed ratio must be greater than 0"
            );
        }
        if let Some(port) = self.listen_port {
            ensure!(
                port >= MIN_LISTEN_PORT,
                "listen port must be at least {MIN_LISTEN_PORT}"
            );
        }
        if let Some(interface) = &self.bind_interface {
            ensure!(
                !interface.trim().is_empty(),
                "network interface name cannot be blank"
            );
        }
        Ok(())
    }

    pub fn allows(&self, slot: Slot, finished: bool) -> bool {
        if !self.schedule_enabled {
            return true;
        }
        match self.schedule[slot.day][slot.hour] {
            SlotMode::Active | SlotMode::Slow => true,
            SlotMode::Downloading => !finished,
            SlotMode::Seeding => finished,
            SlotMode::Off => false,
        }
    }

    /// The global (download, upload) byte/s limits active for `slot`.
    pub fn effective_limits(&self, slot: Slot) -> (Option<NonZeroU32>, Option<NonZeroU32>) {
        if self.schedule_enabled && self.schedule[slot.day][slot.hour] == SlotMode::Slow {
            (
                self.alt_download_limit.or(self.global_download_limit),
                self.alt_upload_limit.or(self.global_upload_limit),
            )
        } else {
            (self.global_download_limit, self.global_upload_limit)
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

#[derive(Debug, PartialEq)]
pub struct BatchUpdate {
    pub step: Step,
    /// Info hashes that transitioned from unfinished to finished in this tick.
    pub newly_completed: Vec<String>,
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
    ) -> BatchUpdate {
        let mut checking = false;
        let mut unfinished = HashSet::new();
        let mut newly_completed = Vec::new();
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
                Progress::Finished => {
                    if was_unfinished {
                        self.any_completed = true;
                        newly_completed.push(info_hash);
                    }
                }
                Progress::Stopped => {}
            }
        }
        self.unfinished = unfinished;

        let step = if checking || !self.unfinished.is_empty() {
            self.deadline = None;
            Step::Wait
        } else if !self.any_completed || action == AfterDownloads::Nothing {
            self.end();
            Step::Wait
        } else {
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
        };

        BatchUpdate {
            step,
            newly_completed,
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

/// Tracks active seeding durations and evaluates seeding stop rules.
#[derive(Default)]
pub struct SeedingTracker {
    started_at: HashMap<String, Instant>,
}

impl SeedingTracker {
    /// Returns info hashes of actively seeding torrents that reached ratio or time limits.
    pub fn check(
        &mut self,
        seeding: &[(String, u64, u64)],
        max_ratio: Option<f64>,
        max_minutes: Option<NonZeroU32>,
        now: Instant,
    ) -> Vec<String> {
        let active: HashSet<&str> = seeding.iter().map(|(h, _, _)| h.as_str()).collect();
        self.started_at
            .retain(|hash, _| active.contains(hash.as_str()));

        let mut reached = Vec::new();
        for (info_hash, uploaded_bytes, total_bytes) in seeding {
            let started = *self.started_at.entry(info_hash.clone()).or_insert(now);
            let ratio_reached = max_ratio.is_some_and(|limit| {
                *total_bytes > 0 && (*uploaded_bytes as f64 / *total_bytes as f64) >= limit
            });
            let time_reached = max_minutes.is_some_and(|minutes| {
                now.duration_since(started) >= Duration::from_secs(u64::from(minutes.get()) * 60)
            });
            if ratio_reached || time_reached {
                reached.push(info_hash.clone());
                self.started_at.remove(info_hash);
            }
        }
        reached
    }
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct AutomationStatus {
    pub after_downloads: AfterDownloads,
    /// Until the action is done. `None` when there is no countdown.
    #[cfg_attr(test, ts(type = "number | null"))]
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
            (SlotMode::Slow, true, true),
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
    fn uses_alternative_speed_limits_during_slow_hours() {
        let mut settings = AppSettings {
            schedule_enabled: true,
            global_download_limit: NonZeroU32::new(500 * 1024),
            global_upload_limit: NonZeroU32::new(200 * 1024),
            alt_download_limit: NonZeroU32::new(100 * 1024),
            alt_upload_limit: None,
            ..Default::default()
        };
        settings.schedule[0][1] = SlotMode::Slow;

        assert_eq!(
            settings.effective_limits(MONDAY_1AM),
            (NonZeroU32::new(100 * 1024), NonZeroU32::new(200 * 1024))
        );
        assert_eq!(
            settings.effective_limits(Slot { day: 1, hour: 0 }),
            (NonZeroU32::new(500 * 1024), NonZeroU32::new(200 * 1024))
        );
    }

    #[test]
    fn validates_app_settings_limits_ratio_and_port() {
        assert!(AppSettings::default().validate().is_ok());
        assert!(AppSettings {
            global_download_limit: NonZeroU32::new(1024),
            ..Default::default()
        }
        .validate()
        .is_err());
        assert!(AppSettings {
            max_seed_ratio: Some(0.0),
            ..Default::default()
        }
        .validate()
        .is_err());
        assert!(AppSettings {
            listen_port: Some(80),
            ..Default::default()
        }
        .validate()
        .is_err());
        assert!(AppSettings {
            bind_interface: Some("   ".to_owned()),
            ..Default::default()
        }
        .validate()
        .is_err());
        assert!(AppSettings {
            global_download_limit: NonZeroU32::new(64 * 1024),
            max_seed_ratio: Some(1.5),
            listen_port: Some(51413),
            bind_interface: Some("utun4".to_owned()),
            ..Default::default()
        }
        .validate()
        .is_ok());
    }

    #[test]
    fn stops_seeding_when_ratio_or_time_is_reached() {
        let mut tracker = SeedingTracker::default();
        let start = Instant::now();
        let seeding = vec![("a".to_owned(), 2000, 1000), ("b".to_owned(), 500, 1000)];

        let reached = tracker.check(&seeding, Some(2.0), NonZeroU32::new(10), start);
        assert_eq!(reached, ["a"]);

        let later = start + Duration::from_secs(600);
        let reached = tracker.check(
            &[("b".to_owned(), 500, 1000)],
            Some(2.0),
            NonZeroU32::new(10),
            later,
        );
        assert_eq!(reached, ["b"]);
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
            "globalDownloadLimit": 131072,
            "globalUploadLimit": 65536,
            "altDownloadLimit": 32768,
            "altUploadLimit": 16384,
            "maxSeedRatio": 2.0,
            "maxSeedMinutes": 120,
            "minimizeToTray": true,
            "notifyOnComplete": false,
            "listenPort": 51413,
            "enableUpnp": false,
            "enableDht": false,
            "bindInterface": "utun4",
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
                global_download_limit: NonZeroU32::new(131072),
                global_upload_limit: NonZeroU32::new(65536),
                alt_download_limit: NonZeroU32::new(32768),
                alt_upload_limit: NonZeroU32::new(16384),
                max_seed_ratio: Some(2.0),
                max_seed_minutes: NonZeroU32::new(120),
                minimize_to_tray: true,
                notify_on_complete: false,
                listen_port: Some(51413),
                enable_upnp: false,
                enable_dht: false,
                bind_interface: Some("utun4".to_owned()),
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

        fn see_update(&mut self, torrents: &[Progress], action: AfterDownloads) -> BatchUpdate {
            let torrents = torrents
                .iter()
                .enumerate()
                .map(|(id, &progress)| (id.to_string(), progress))
                .collect();
            self.batch.update(torrents, action, self.now)
        }

        fn see_with(&mut self, torrents: &[Progress], action: AfterDownloads) -> Step {
            self.see_update(torrents, action).step
        }

        fn seconds_left(&self) -> Option<u64> {
            self.batch.seconds_left(self.now)
        }
    }

    #[test]
    fn reports_newly_completed_torrents_once() {
        let mut clock = Clock::new();
        assert!(clock
            .see_update(&[Unfinished, Unfinished], AfterDownloads::Nothing)
            .newly_completed
            .is_empty());
        assert_eq!(
            clock
                .see_update(&[Finished, Unfinished], AfterDownloads::Nothing)
                .newly_completed,
            ["0"]
        );
        assert!(clock
            .see_update(&[Finished, Unfinished], AfterDownloads::Nothing)
            .newly_completed
            .is_empty());
        assert_eq!(
            clock
                .see_update(&[Finished, Finished], AfterDownloads::Nothing)
                .newly_completed,
            ["1"]
        );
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
