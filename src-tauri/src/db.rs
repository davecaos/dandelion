use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use anyhow::{ensure, Context};
use rusqlite::{params, Connection};

#[derive(Debug, PartialEq)]
pub struct StoredTorrent {
    pub info_hash: String,
    pub name: String,
    pub total_bytes: u64,
    pub paused: bool,
}

pub struct Db {
    conn: Mutex<Connection>,
}

impl Db {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let conn = Connection::open(path)
            .with_context(|| format!("opening database {}", path.display()))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS torrents (
                info_hash TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                torrent_file BLOB NOT NULL,
                total_bytes INTEGER NOT NULL,
                paused INTEGER NOT NULL DEFAULT 0,
                added_at INTEGER NOT NULL DEFAULT (unixepoch())
            )",
        )
        .context("creating the torrents table")?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn insert(&self, torrent: &StoredTorrent, torrent_file: &[u8]) -> anyhow::Result<()> {
        self.conn()
            .execute(
                "INSERT INTO torrents (info_hash, name, torrent_file, total_bytes, paused)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    torrent.info_hash,
                    torrent.name,
                    torrent_file,
                    torrent.total_bytes,
                    torrent.paused
                ],
            )
            .with_context(|| format!("saving torrent {}", torrent.info_hash))?;
        Ok(())
    }

    pub fn list(&self) -> anyhow::Result<Vec<StoredTorrent>> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT info_hash, name, total_bytes, paused FROM torrents ORDER BY added_at, rowid",
        )?;
        let torrents = statement
            .query_map([], |row| {
                Ok(StoredTorrent {
                    info_hash: row.get(0)?,
                    name: row.get(1)?,
                    total_bytes: row.get(2)?,
                    paused: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
            .context("reading the torrents table")?;
        Ok(torrents)
    }

    pub fn torrent_file(&self, info_hash: &str) -> anyhow::Result<Vec<u8>> {
        self.conn()
            .query_row(
                "SELECT torrent_file FROM torrents WHERE info_hash = ?1",
                [info_hash],
                |row| row.get(0),
            )
            .with_context(|| format!("reading the torrent file of {info_hash}"))
    }

    pub fn set_paused(&self, info_hash: &str, paused: bool) -> anyhow::Result<()> {
        let updated = self
            .conn()
            .execute(
                "UPDATE torrents SET paused = ?1 WHERE info_hash = ?2",
                params![paused, info_hash],
            )
            .with_context(|| format!("updating torrent {info_hash}"))?;
        ensure!(updated == 1, "torrent {info_hash} is not in the database");
        Ok(())
    }

    pub fn delete(&self, info_hash: &str) -> anyhow::Result<()> {
        let deleted = self
            .conn()
            .execute("DELETE FROM torrents WHERE info_hash = ?1", [info_hash])
            .with_context(|| format!("deleting torrent {info_hash}"))?;
        ensure!(deleted == 1, "torrent {info_hash} is not in the database");
        Ok(())
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().expect("database mutex poisoned")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory_db() -> Db {
        Db::open(Path::new(":memory:")).unwrap()
    }

    fn torrent(info_hash: &str) -> StoredTorrent {
        StoredTorrent {
            info_hash: info_hash.to_owned(),
            name: format!("{info_hash}.iso"),
            total_bytes: 4096,
            paused: false,
        }
    }

    #[test]
    fn lists_torrents_in_the_order_they_were_added() {
        let db = memory_db();
        db.insert(&torrent("bbbb"), b"second file").unwrap();
        db.insert(&torrent("aaaa"), b"first file").unwrap();

        assert_eq!(db.list().unwrap(), [torrent("bbbb"), torrent("aaaa")]);
    }

    #[test]
    fn rejects_a_torrent_that_is_already_stored() {
        let db = memory_db();
        db.insert(&torrent("aaaa"), b"file").unwrap();

        assert!(db.insert(&torrent("aaaa"), b"file").is_err());
        assert_eq!(db.list().unwrap(), [torrent("aaaa")]);
    }

    #[test]
    fn returns_the_torrent_file_that_was_stored() {
        let db = memory_db();
        db.insert(&torrent("aaaa"), b"first file").unwrap();
        db.insert(&torrent("bbbb"), b"second file").unwrap();

        assert_eq!(db.torrent_file("bbbb").unwrap(), b"second file");
        assert!(db.torrent_file("cccc").is_err());
    }

    #[test]
    fn stores_whether_a_torrent_is_paused() {
        let db = memory_db();
        db.insert(&torrent("aaaa"), b"first file").unwrap();
        db.insert(&torrent("bbbb"), b"second file").unwrap();

        db.set_paused("bbbb", true).unwrap();
        let paused = StoredTorrent {
            paused: true,
            ..torrent("bbbb")
        };
        assert_eq!(db.list().unwrap(), [torrent("aaaa"), paused]);

        db.set_paused("bbbb", false).unwrap();
        assert_eq!(db.list().unwrap(), [torrent("aaaa"), torrent("bbbb")]);
    }

    #[test]
    fn fails_to_pause_a_torrent_that_is_not_stored() {
        let db = memory_db();
        db.insert(&torrent("aaaa"), b"file").unwrap();

        assert!(db.set_paused("bbbb", true).is_err());
        assert_eq!(db.list().unwrap(), [torrent("aaaa")]);
    }

    #[test]
    fn deletes_only_the_requested_torrent() {
        let db = memory_db();
        db.insert(&torrent("aaaa"), b"first file").unwrap();
        db.insert(&torrent("bbbb"), b"second file").unwrap();

        db.delete("aaaa").unwrap();

        assert_eq!(db.list().unwrap(), [torrent("bbbb")]);
    }

    #[test]
    fn fails_to_delete_a_torrent_that_is_not_stored() {
        let db = memory_db();
        db.insert(&torrent("aaaa"), b"file").unwrap();

        assert!(db.delete("bbbb").is_err());
        assert_eq!(db.list().unwrap(), [torrent("aaaa")]);
    }

    #[test]
    fn keeps_torrents_after_reopening_the_database() {
        let path =
            std::env::temp_dir().join(format!("tauri-torrent-test-{}.db", std::process::id()));
        Db::open(&path)
            .unwrap()
            .insert(&torrent("aaaa"), b"file")
            .unwrap();

        let reopened = Db::open(&path).unwrap().list().unwrap();
        std::fs::remove_file(&path).unwrap();

        assert_eq!(reopened, [torrent("aaaa")]);
    }
}
