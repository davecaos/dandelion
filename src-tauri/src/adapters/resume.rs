use std::fs::{self, OpenOptions};
use std::io::ErrorKind;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use anyhow::Context;
use librqbit::{SessionOptions, SessionPersistenceConfig};
use serde::{Deserialize, Serialize};

/// The progress of a torrent, which is worth nothing once its files have changed.
#[derive(Debug, PartialEq)]
pub struct Resume {
    /// One bit for each piece that is on disk, from the highest of each byte.
    pub pieces: Vec<u8>,
    /// Of every file of the torrent, `None` if it was not there.
    pub stamps: Vec<Option<Stamp>>,
}

impl Resume {
    /// Whether a file that already had all its `pieces` is not as it was, given the stamps that the
    /// files have now. A download never writes in it, so another app did. Once there are no stamps
    /// it is always true, because they cannot tell what changed before.
    pub fn is_outdated(&self, stamps: &[Option<Stamp>], pieces: &[Range<u32>]) -> bool {
        let files = self.stamps.iter().zip(stamps).zip(pieces);
        self.stamps.len() != stamps.len()
            || files.into_iter().any(|((saved, now), pieces)| {
                saved != now && pieces.clone().all(|piece| self.has(piece))
            })
    }

    fn has(&self, piece: u32) -> bool {
        let byte = self.pieces.get(piece as usize / 8);
        byte.is_some_and(|byte| byte & (0b1000_0000 >> (piece % 8)) != 0)
    }
}

/// What a file is like without reading it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stamp {
    bytes: u64,
    /// The time since 1970, or the time left until then.
    modified: Result<Duration, Duration>,
}

impl Stamp {
    fn of(file: &Path) -> anyhow::Result<Option<Self>> {
        let reading = || format!("reading {}", file.display());
        let metadata = match file.metadata() {
            Ok(metadata) if metadata.is_file() => metadata,
            Ok(_) => return Ok(None),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).with_context(reading),
        };
        let modified = metadata.modified().with_context(reading)?;
        Ok(Some(Self {
            bytes: metadata.len(),
            modified: modified
                .duration_since(UNIX_EPOCH)
                .map_err(|error| error.duration()),
        }))
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }
}

pub fn stamps(files: &[PathBuf]) -> anyhow::Result<Vec<Option<Stamp>>> {
    files.iter().map(|file| Stamp::of(file)).collect()
}

/// Waits until the files that changed since `previous` are on disk. Without it, a power cut could
/// leave a file that looks the same and has lost some pieces.
pub fn flushed_stamps(
    files: &[PathBuf],
    previous: &[Option<Stamp>],
) -> anyhow::Result<Vec<Option<Stamp>>> {
    // Before they are flushed: what is written meanwhile may not be on disk, so it has to count as a
    // change the next time.
    let stamps = stamps(files)?;
    for (index, (file, stamp)) in files.iter().zip(&stamps).enumerate() {
        if stamp.is_some() && previous.get(index) != Some(stamp) {
            let flush = || OpenOptions::new().write(true).open(file)?.sync_all();
            flush().with_context(|| format!("saving {}", file.display()))?;
        }
    }
    Ok(stamps)
}

/// The options of a session that reads the pieces of its torrents from `folder`. What the last
/// session left there is deleted, because librqbit would add its torrents by itself.
pub fn session_options(folder: &Path) -> anyhow::Result<SessionOptions> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            return Err(error).with_context(|| format!("deleting {}", folder.display()));
        }
        _ => {}
    }
    Ok(SessionOptions {
        fastresume: true,
        persistence: Some(SessionPersistenceConfig::Json {
            folder: Some(folder.to_owned()),
        }),
        ..Default::default()
    })
}

/// Tells librqbit which pieces a torrent has before it is added, or to check its files.
pub fn give_pieces(
    session_folder: &Path,
    info_hash: &str,
    pieces: Option<&[u8]>,
) -> anyhow::Result<()> {
    let file = session_folder.join(format!("{info_hash}.bitv"));
    let given = match pieces {
        Some(pieces) => fs::write(&file, pieces),
        None => match fs::remove_file(&file) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            removed => removed,
        },
    };
    given.with_context(|| format!("changing {}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(test: &str) -> Self {
            let name = format!("dandelion-resume-{test}-{}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn set_modified(file: &Path, modified: std::time::SystemTime) {
        let file = OpenOptions::new().write(true).open(file).unwrap();
        file.set_modified(modified).unwrap();
    }

    #[test]
    fn notices_that_a_file_changed() {
        let dir = TempDir::new("changed");
        let file = dir.0.join("1.mkv");
        let files = [file.clone(), dir.0.join("missing.mkv"), dir.0.clone()];
        fs::write(&file, "one").unwrap();
        let before = stamps(&files).unwrap();
        let modified = file.metadata().unwrap().modified().unwrap();
        assert!(before[0].is_some());
        assert_eq!(before[1..], [None, None]);
        assert_eq!(stamps(&files).unwrap(), before);

        set_modified(&file, modified + Duration::from_nanos(1_000));
        assert_ne!(stamps(&files).unwrap(), before);
        fs::write(&file, "three").unwrap();
        set_modified(&file, modified);
        assert_ne!(stamps(&files).unwrap(), before);
        fs::write(&file, "two").unwrap();
        set_modified(&file, modified);
        assert_eq!(stamps(&files).unwrap(), before);
    }

    #[test]
    fn notices_that_a_complete_file_changed_while_others_were_downloading() {
        let stamp = |bytes| {
            Some(Stamp {
                bytes,
                modified: Ok(Duration::ZERO),
            })
        };
        // The first file has nine pieces, and the last one shares its first piece with it.
        let saved = Resume {
            pieces: vec![0b1111_1111, 0b1000_0000],
            stamps: vec![stamp(1), stamp(1), None],
        };
        let pieces = [0..9, 8..10, 9..10];
        let is_outdated = |stamps: &[_]| saved.is_outdated(stamps, &pieces);

        assert!(!is_outdated(&[stamp(1), stamp(1), None]));
        assert!(!is_outdated(&[stamp(1), stamp(2), stamp(2)]));
        assert!(is_outdated(&[stamp(2), stamp(1), None]));
        assert!(is_outdated(&[None, stamp(1), None]));

        let unknown = Resume {
            stamps: Vec::new(),
            ..saved
        };
        assert!(unknown.is_outdated(&[stamp(1), stamp(1), None], &pieces));
    }

    #[test]
    fn keeps_the_stamps_of_the_files_it_flushes() {
        let dir = TempDir::new("flush");
        let files = [dir.0.join("1.mkv"), dir.0.join("missing.mkv")];
        fs::write(&files[0], "one").unwrap();
        let expected = stamps(&files).unwrap();

        assert_eq!(flushed_stamps(&files, &[]).unwrap(), expected);
        assert_eq!(flushed_stamps(&files, &expected).unwrap(), expected);
    }

    #[test]
    fn stores_dates_before_1970() {
        let old = Stamp {
            bytes: 1,
            modified: Err(Duration::from_millis(1)),
        };

        let json = serde_json::to_string(&old).unwrap();

        assert_eq!(serde_json::from_str::<Stamp>(&json).unwrap(), old);
    }

    #[test]
    fn starts_a_session_without_what_the_last_one_left() {
        let dir = TempDir::new("session");
        let folder = dir.0.join("session");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("session.json"), "{}").unwrap();

        session_options(&folder).unwrap();
        assert!(!folder.exists());

        session_options(&folder).unwrap();
    }

    #[test]
    fn replaces_and_takes_back_the_pieces_of_a_torrent() {
        let dir = TempDir::new("pieces");
        let file = dir.0.join("aaaa.bitv");

        give_pieces(&dir.0, "aaaa", None).unwrap();
        give_pieces(&dir.0, "aaaa", Some(&[0b1000_0000])).unwrap();
        give_pieces(&dir.0, "aaaa", Some(&[0b1100_0000])).unwrap();
        assert_eq!(fs::read(&file).unwrap(), [0b1100_0000]);

        give_pieces(&dir.0, "aaaa", None).unwrap();
        assert!(!file.exists());
    }
}
