use std::num::NonZeroU32;

use anyhow::ensure;
use serde::{Deserialize, Serialize};

// Peers exchange 16 KiB blocks, and librqbit fails every block that is larger than the limit.
pub const MIN_BYTES_PER_SECOND: u32 = 16 * 1024;

pub fn validate_speed_limit(limit: Option<NonZeroU32>) -> anyhow::Result<()> {
    if let Some(limit) = limit {
        ensure!(
            limit.get() >= MIN_BYTES_PER_SECOND,
            "a speed limit cannot be lower than 16 KiB/s"
        );
    }
    Ok(())
}

/// What the user chose for one torrent. `None` means no limit, or every file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct TorrentSettings {
    /// In bytes per second.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub download_limit: Option<NonZeroU32>,
    /// In bytes per second.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub upload_limit: Option<NonZeroU32>,
    /// Positions in the file list of the torrent.
    pub only_files: Option<Vec<usize>>,
}

impl TorrentSettings {
    pub fn validate(&self, file_count: usize) -> anyhow::Result<()> {
        validate_speed_limit(self.download_limit)?;
        validate_speed_limit(self.upload_limit)?;
        if let Some(files) = &self.only_files {
            ensure!(!files.is_empty(), "choose at least one file");
            ensure!(
                files.iter().all(|&file| file < file_count),
                "the torrent does not have all of the chosen files"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_download_limit(bytes_per_second: u32) -> TorrentSettings {
        TorrentSettings {
            download_limit: NonZeroU32::new(bytes_per_second),
            ..Default::default()
        }
    }

    fn with_files(files: &[usize]) -> TorrentSettings {
        TorrentSettings {
            only_files: Some(files.to_vec()),
            ..Default::default()
        }
    }

    #[test]
    fn rejects_limits_smaller_than_a_block() {
        assert!(with_download_limit(16 * 1024 - 1).validate(1).is_err());
        assert!(with_download_limit(16 * 1024).validate(1).is_ok());
        assert!(TorrentSettings::default().validate(1).is_ok());

        let slow_upload = TorrentSettings {
            upload_limit: NonZeroU32::new(1),
            ..Default::default()
        };
        assert!(slow_upload.validate(1).is_err());
    }

    #[test]
    fn reads_the_settings_the_frontend_sends() {
        let settings: TorrentSettings = serde_json::from_value(serde_json::json!({
            "downloadLimit": 65536,
            "uploadLimit": null,
            "onlyFiles": [0, 2],
        }))
        .unwrap();

        assert_eq!(
            settings,
            TorrentSettings {
                download_limit: NonZeroU32::new(65536),
                upload_limit: None,
                only_files: Some(vec![0, 2]),
            }
        );
    }

    #[test]
    fn reads_settings_saved_before_a_field_existed() {
        let settings: TorrentSettings = serde_json::from_str("{}").unwrap();

        assert_eq!(settings, TorrentSettings::default());
    }

    #[test]
    fn rejects_files_the_torrent_does_not_have() {
        assert!(with_files(&[]).validate(2).is_err());
        assert!(with_files(&[2]).validate(2).is_err());
        assert!(with_files(&[0, 1]).validate(2).is_ok());
    }
}
