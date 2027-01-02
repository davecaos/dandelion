use std::path::Path;
use std::sync::atomic::Ordering;

use librqbit::{FileInfos, TorrentStats, TorrentStatsState};

use super::{AppState, TorrentState, TorrentView};
use crate::adapters::db::StoredTorrent;
use crate::domain::automation::{AppSettings, Slot};
use crate::domain::file_kind::FileKind;

// librqbit reports speeds in MiB/s.
const BYTES_PER_MEBIBYTE: f64 = 1024.0 * 1024.0;

impl TorrentView {
    fn new(
        stored: StoredTorrent,
        kind: FileKind,
        stats: Result<TorrentStats, (TorrentState, Option<String>)>,
        settings: &AppSettings,
        slot: Slot,
    ) -> Self {
        let (state, total_bytes, progress_bytes, uploaded_bytes, error, live) = match stats {
            Ok(stats) => (
                torrent_state(&stats, stored.paused, settings.allows(slot, stats.finished)),
                stats.total_bytes,
                stats.progress_bytes,
                stats.uploaded_bytes,
                stats.error,
                stats.live,
            ),
            Err((state, reason)) => (state, stored.total_bytes, 0, 0, reason, None),
        };
        let ratio = if total_bytes > 0 {
            uploaded_bytes as f64 / total_bytes as f64
        } else {
            0.0
        };
        let live = live.as_ref();
        Self {
            info_hash: stored.info_hash,
            name: stored.name,
            kind,
            state,
            total_bytes: stored.link.is_none().then_some(total_bytes),
            progress_bytes,
            uploaded_bytes,
            ratio,
            download_speed: live.map_or(0, |live| bytes_per_second(live.download_speed.mbps)),
            upload_speed: live.map_or(0, |live| bytes_per_second(live.upload_speed.mbps)),
            peers: live.map_or(0, |live| live.snapshot.peer_stats.live),
            eta: live
                .and_then(|live| live.time_remaining.as_ref())
                .map(ToString::to_string),
            error,
        }
    }
}

fn torrent_state(stats: &TorrentStats, paused_by_user: bool, scheduled_now: bool) -> TorrentState {
    match stats.state {
        TorrentStatsState::Initializing { .. } => TorrentState::Checking,
        TorrentStatsState::Paused if paused_by_user => TorrentState::Paused,
        TorrentStatsState::Paused if scheduled_now => TorrentState::Queued,
        TorrentStatsState::Paused => TorrentState::Scheduled,
        TorrentStatsState::Live if stats.finished => TorrentState::Seeding,
        TorrentStatsState::Live => TorrentState::Downloading,
        TorrentStatsState::Error => TorrentState::Error,
    }
}

pub(super) fn file_kind(files: &FileInfos) -> FileKind {
    match files.as_slice() {
        [file] => FileKind::from_file_name(&file.relative_filename),
        _ => FileKind::Folder,
    }
}

fn bytes_per_second(mebibytes_per_second: f64) -> u64 {
    (mebibytes_per_second * BYTES_PER_MEBIBYTE) as u64
}

impl AppState {
    pub fn list(&self, slot: Slot) -> anyhow::Result<Vec<TorrentView>> {
        let settings = self.db.app_settings()?;
        let mut views = Vec::new();
        for stored in self.db.list()? {
            let (kind, stats) = match self.handle(&stored.info_hash)? {
                Some(handle) => (
                    handle.with_metadata(|metadata| file_kind(&metadata.file_infos))?,
                    Ok(handle.stats()),
                ),
                None => (
                    FileKind::from_file_name(Path::new(&stored.name)),
                    Err(self.unloaded_state(&stored)),
                ),
            };
            let copying = self.copying(&stored.info_hash);
            let mut view = TorrentView::new(stored, kind, stats, &settings, slot);
            if let Some(copying) = copying {
                view.kind = copying.kind;
                view.total_bytes = Some(copying.total);
                view.progress_bytes = copying.done.load(Ordering::Relaxed);
            }
            views.push(view);
        }
        Ok(views)
    }

    /// The state of a torrent that is not in the session, and why it is not.
    fn unloaded_state(&self, stored: &StoredTorrent) -> (TorrentState, Option<String>) {
        match self.unloaded().get(&stored.info_hash) {
            Some(unloaded) if unloaded.copying.is_some() => (TorrentState::Moving, None),
            Some(unloaded) => {
                let state = if unloaded.asking {
                    TorrentState::Asking
                } else {
                    TorrentState::Error
                };
                (state, Some(unloaded.reason.clone()))
            }
            None if stored.link.is_some() => (TorrentState::Searching, None),
            None => (
                TorrentState::Error,
                Some("this torrent is not loaded".to_owned()),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::torrents::test_support::{stats, stored};

    #[test]
    fn maps_session_states_to_the_states_shown_in_the_list() {
        const BY_USER: bool = true;
        const ALLOWED: bool = true;
        let checking = TorrentStatsState::Initializing { paused: false };
        let cases = [
            (checking, false, !BY_USER, TorrentState::Checking),
            (
                TorrentStatsState::Live,
                false,
                !BY_USER,
                TorrentState::Downloading,
            ),
            (
                TorrentStatsState::Live,
                true,
                !BY_USER,
                TorrentState::Seeding,
            ),
            (
                TorrentStatsState::Paused,
                false,
                BY_USER,
                TorrentState::Paused,
            ),
            (
                TorrentStatsState::Paused,
                true,
                BY_USER,
                TorrentState::Paused,
            ),
            (
                TorrentStatsState::Paused,
                false,
                !BY_USER,
                TorrentState::Scheduled,
            ),
            (
                TorrentStatsState::Error,
                false,
                !BY_USER,
                TorrentState::Error,
            ),
        ];
        for (state, finished, paused, expected) in cases {
            assert_eq!(
                torrent_state(&stats(state, finished), paused, !ALLOWED),
                expected
            );
        }
        let waiting = stats(TorrentStatsState::Paused, false);
        assert_eq!(
            torrent_state(&waiting, !BY_USER, ALLOWED),
            TorrentState::Queued
        );
        assert_eq!(
            torrent_state(&waiting, BY_USER, ALLOWED),
            TorrentState::Paused
        );
    }

    #[test]
    fn shows_a_torrent_that_is_not_in_the_session_as_an_error() {
        let view = TorrentView::new(
            stored(),
            FileKind::DiskImage,
            Err((TorrentState::Error, Some("could not be loaded".to_owned()))),
            &AppSettings::default(),
            Slot::now(),
        );

        assert_eq!(view.state, TorrentState::Error);
        assert_eq!(view.error.as_deref(), Some("could not be loaded"));
        assert_eq!(view.progress_bytes, 0);
    }

    #[test]
    fn serializes_with_the_field_names_the_frontend_reads() {
        let view = TorrentView::new(
            stored(),
            FileKind::DiskImage,
            Ok(stats(TorrentStatsState::Live, false)),
            &AppSettings::default(),
            Slot::now(),
        );

        assert_eq!(
            serde_json::to_value(view).unwrap(),
            serde_json::json!({
                "infoHash": "aaaa",
                "name": "debian.iso",
                "kind": "diskImage",
                "state": "downloading",
                "totalBytes": 4096,
                "progressBytes": 1024,
                "uploadedBytes": 0,
                "ratio": 0.0,
                "downloadSpeed": 0,
                "uploadSpeed": 0,
                "peers": 0,
                "eta": null,
                "error": null,
            })
        );
    }
}
