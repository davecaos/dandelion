use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use anyhow::{anyhow, ensure, Context};
use diesel::connection::SimpleConnection;
use diesel::dsl::{exists, max, select};
use diesel::migration::MigrationSource;
use diesel::prelude::*;
use diesel::sqlite::Sqlite;
use diesel_migrations::{embed_migrations, EmbeddedMigrations, MigrationHarness};

use crate::adapters::resume::Resume;
use crate::adapters::schema::{app_settings, leftovers, torrent_settings, torrents};
use crate::domain::automation::AppSettings;
use crate::domain::settings::TorrentSettings;

const MIGRATIONS: EmbeddedMigrations = embed_migrations!();
const APP_SETTINGS_ID: i32 = 1;

#[derive(Debug, PartialEq, Queryable, Selectable)]
#[diesel(table_name = torrents)]
pub struct StoredTorrent {
    pub info_hash: String,
    pub name: String,
    #[diesel(deserialize_as = i64)]
    pub total_bytes: u64,
    pub paused: bool,
    /// Where its files are. `None` in those added before the folder could be chosen.
    pub folder: Option<String>,
    /// The magnet link it was added with, until another peer sends the list of its files.
    pub link: Option<String>,
    /// Whether it was loaded before. Until then, the files in its folder are not its own.
    pub started: bool,
    /// Whether it uses files that were there before it, which the user can need for something else.
    pub reused: bool,
}

pub struct Db {
    conn: Mutex<SqliteConnection>,
}

impl Db {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        Ok(Self {
            conn: Mutex::new(connect(path, MIGRATIONS)?),
        })
    }

    pub fn insert(&self, torrent: &StoredTorrent, torrent_file: &[u8]) -> anyhow::Result<()> {
        let saving = || format!("saving torrent {}", torrent.info_hash);
        let conn = &mut *self.conn();
        let last: Option<i64> = torrents::table
            .select(max(torrents::position))
            .first(conn)
            .with_context(saving)?;
        diesel::insert_into(torrents::table)
            .values((
                torrents::info_hash.eq(&torrent.info_hash),
                torrents::name.eq(&torrent.name),
                torrents::torrent_file.eq(torrent_file),
                torrents::total_bytes.eq(i64::try_from(torrent.total_bytes)?),
                torrents::paused.eq(torrent.paused),
                torrents::folder.eq(&torrent.folder),
                torrents::link.eq(&torrent.link),
                torrents::started.eq(torrent.started),
                torrents::reused.eq(torrent.reused),
                torrents::position.eq(last.map_or(0, |last| last + 1)),
            ))
            .execute(conn)
            .with_context(saving)?;
        Ok(())
    }

    /// From the highest priority to the lowest.
    pub fn list(&self) -> anyhow::Result<Vec<StoredTorrent>> {
        torrents::table
            .select(StoredTorrent::as_select())
            .order(torrents::position)
            .load(&mut *self.conn())
            .context("reading the torrents table")
    }

    /// Like `list`, plus whether each torrent already has saved resume pieces in the database.
    pub fn list_with_resume(&self) -> anyhow::Result<Vec<(StoredTorrent, bool)>> {
        torrents::table
            .select((StoredTorrent::as_select(), torrents::pieces.is_not_null()))
            .order(torrents::position)
            .load(&mut *self.conn())
            .context("reading the torrents table")
    }

    pub fn torrent_file(&self, info_hash: &str) -> anyhow::Result<Vec<u8>> {
        torrents::table
            .find(info_hash)
            .select(torrents::torrent_file)
            .first(&mut *self.conn())
            .with_context(|| format!("reading the torrent file of {info_hash}"))
    }

    pub fn torrent(&self, info_hash: &str) -> anyhow::Result<StoredTorrent> {
        torrents::table
            .find(info_hash)
            .select(StoredTorrent::as_select())
            .first(&mut *self.conn())
            .with_context(|| format!("reading torrent {info_hash}"))
    }

    pub fn contains(&self, info_hash: &str) -> anyhow::Result<bool> {
        select(exists(torrents::table.find(info_hash)))
            .get_result(&mut *self.conn())
            .with_context(|| format!("looking for torrent {info_hash}"))
    }

    pub fn set_paused(&self, info_hash: &str, paused: bool) -> anyhow::Result<()> {
        let rows = diesel::update(torrents::table.find(info_hash))
            .set(torrents::paused.eq(paused))
            .execute(&mut *self.conn());
        ensure_updated(info_hash, rows)
    }

    pub fn set_started(&self, info_hash: &str, started: bool) -> anyhow::Result<()> {
        let rows = diesel::update(torrents::table.find(info_hash))
            .set(torrents::started.eq(started))
            .execute(&mut *self.conn());
        ensure_updated(info_hash, rows)
    }

    pub fn set_reused(&self, info_hash: &str, reused: bool) -> anyhow::Result<()> {
        let rows = diesel::update(torrents::table.find(info_hash))
            .set(torrents::reused.eq(reused))
            .execute(&mut *self.conn());
        ensure_updated(info_hash, rows)
    }

    pub fn set_folder(&self, info_hash: &str, folder: Option<&str>) -> anyhow::Result<()> {
        let rows = diesel::update(torrents::table.find(info_hash))
            .set(torrents::folder.eq(folder))
            .execute(&mut *self.conn());
        ensure_updated(info_hash, rows)
    }

    /// Replaces the magnet link of a torrent with what it led to.
    pub fn set_found(&self, found: &StoredTorrent, torrent_file: &[u8]) -> anyhow::Result<()> {
        let rows = diesel::update(torrents::table.find(&found.info_hash))
            .set((
                torrents::name.eq(&found.name),
                torrents::torrent_file.eq(torrent_file),
                torrents::total_bytes.eq(i64::try_from(found.total_bytes)?),
                torrents::folder.eq(&found.folder),
                torrents::link.eq(None::<String>),
            ))
            .execute(&mut *self.conn());
        ensure_updated(&found.info_hash, rows)
    }

    /// Moves a torrent to a place in the list, counting from 0. Past the end is the last place.
    pub fn move_to(&self, info_hash: &str, index: usize) -> anyhow::Result<()> {
        self.conn().transaction(|conn| {
            let mut order: Vec<String> = torrents::table
                .select(torrents::info_hash)
                .order(torrents::position)
                .load(conn)
                .context("reading the torrents table")?;
            let from = order
                .iter()
                .position(|other| other == info_hash)
                .with_context(|| format!("torrent {info_hash} is not in the database"))?;
            let moved = order.remove(from);
            order.insert(index.min(order.len()), moved);
            for (position, info_hash) in (0_i64..).zip(&order) {
                diesel::update(torrents::table.find(info_hash))
                    .set(torrents::position.eq(position))
                    .execute(conn)
                    .with_context(|| format!("moving torrent {info_hash}"))?;
            }
            Ok(())
        })
    }

    pub fn settings(&self, info_hash: &str) -> anyhow::Result<TorrentSettings> {
        let json: Option<String> = torrent_settings::table
            .find(info_hash)
            .select(torrent_settings::settings)
            .first(&mut *self.conn())
            .optional()
            .with_context(|| format!("reading the settings of {info_hash}"))?;
        match json {
            Some(json) => serde_json::from_str(&json)
                .with_context(|| format!("reading the settings of {info_hash}")),
            None => Ok(TorrentSettings::default()),
        }
    }

    pub fn set_settings(&self, info_hash: &str, settings: &TorrentSettings) -> anyhow::Result<()> {
        let json = serde_json::to_string(settings)?;
        diesel::insert_into(torrent_settings::table)
            .values((
                torrent_settings::info_hash.eq(info_hash),
                torrent_settings::settings.eq(&json),
            ))
            .on_conflict(torrent_settings::info_hash)
            .do_update()
            .set(torrent_settings::settings.eq(&json))
            .execute(&mut *self.conn())
            .with_context(|| format!("saving the settings of {info_hash}"))?;
        Ok(())
    }

    /// The progress of a torrent when it was last saved, or `None` if its files have to be checked.
    pub fn resume(&self, info_hash: &str) -> anyhow::Result<Option<Resume>> {
        let reading = || format!("reading the progress of {info_hash}");
        let saved: (Option<Vec<u8>>, Option<String>) = torrents::table
            .find(info_hash)
            .select((torrents::pieces, torrents::file_stamps))
            .first(&mut *self.conn())
            .with_context(reading)?;
        let (Some(pieces), Some(json)) = saved else {
            return Ok(None);
        };
        let stamps = serde_json::from_str(&json).with_context(reading)?;
        Ok(Some(Resume { pieces, stamps }))
    }

    pub fn set_resume(&self, info_hash: &str, resume: Option<&Resume>) -> anyhow::Result<()> {
        let stamps = resume.map(|resume| serde_json::to_string(&resume.stamps));
        let rows = diesel::update(torrents::table.find(info_hash))
            .set((
                torrents::pieces.eq(resume.map(|resume| &resume.pieces)),
                torrents::file_stamps.eq(stamps.transpose()?),
            ))
            .execute(&mut *self.conn());
        ensure_updated(info_hash, rows)
    }

    pub fn delete(&self, info_hash: &str) -> anyhow::Result<()> {
        let deleted = diesel::delete(torrents::table.find(info_hash))
            .execute(&mut *self.conn())
            .with_context(|| format!("deleting torrent {info_hash}"))?;
        ensure!(deleted == 1, "torrent {info_hash} is not in the database");
        Ok(())
    }

    /// The hidden folders of the torrents that were removed while their disk was not connected.
    pub fn leftovers(&self) -> anyhow::Result<Vec<String>> {
        leftovers::table
            .select(leftovers::folder)
            .load(&mut *self.conn())
            .context("reading the leftovers table")
    }

    pub fn add_leftover(&self, folder: &str) -> anyhow::Result<()> {
        diesel::insert_into(leftovers::table)
            .values(leftovers::folder.eq(folder))
            .on_conflict_do_nothing()
            .execute(&mut *self.conn())
            .with_context(|| format!("saving the leftover {folder}"))?;
        Ok(())
    }

    /// Does nothing if it is not one.
    pub fn forget_leftover(&self, folder: &str) -> anyhow::Result<()> {
        diesel::delete(leftovers::table.find(folder))
            .execute(&mut *self.conn())
            .with_context(|| format!("forgetting the leftover {folder}"))?;
        Ok(())
    }

    pub fn app_settings(&self) -> anyhow::Result<AppSettings> {
        let json: Option<String> = app_settings::table
            .find(APP_SETTINGS_ID)
            .select(app_settings::settings)
            .first(&mut *self.conn())
            .optional()
            .context("reading the preferences")?;
        match json {
            Some(json) => serde_json::from_str(&json).context("reading the preferences"),
            None => Ok(AppSettings::default()),
        }
    }

    pub fn set_app_settings(&self, settings: &AppSettings) -> anyhow::Result<()> {
        let json = serde_json::to_string(settings)?;
        diesel::insert_into(app_settings::table)
            .values((
                app_settings::id.eq(APP_SETTINGS_ID),
                app_settings::settings.eq(&json),
            ))
            .on_conflict(app_settings::id)
            .do_update()
            .set(app_settings::settings.eq(&json))
            .execute(&mut *self.conn())
            .context("saving the preferences")?;
        Ok(())
    }

    fn conn(&self) -> MutexGuard<'_, SqliteConnection> {
        self.conn.lock().expect("database mutex poisoned")
    }
}

fn ensure_updated(info_hash: &str, rows: QueryResult<usize>) -> anyhow::Result<()> {
    let rows = rows.with_context(|| format!("updating torrent {info_hash}"))?;
    ensure!(rows == 1, "torrent {info_hash} is not in the database");
    Ok(())
}

fn connect(
    path: &Path,
    migrations: impl MigrationSource<Sqlite>,
) -> anyhow::Result<SqliteConnection> {
    let opening = || format!("opening database {}", path.display());
    let url = path
        .to_str()
        .context("the path is not valid UTF-8")
        .with_context(opening)?;
    let mut conn = SqliteConnection::establish(url).with_context(opening)?;
    // With foreign keys on, a migration that rebuilds `torrents` would delete every setting.
    conn.batch_execute("PRAGMA busy_timeout = 5000; PRAGMA foreign_keys = OFF;")
        .with_context(opening)?;
    if url != ":memory:" {
        conn.batch_execute("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")
            .with_context(opening)?;
    }
    conn.run_pending_migrations(migrations)
        .map_err(|error| anyhow!(error))
        .with_context(|| format!("updating database {}", path.display()))?;
    conn.batch_execute("PRAGMA foreign_keys = ON;")
        .with_context(opening)?;
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;
    use std::path::PathBuf;

    use diesel_migrations::FileBasedMigrations;

    use super::*;
    use crate::adapters::resume::stamps;
    use crate::domain::automation::{AfterDownloads, SlotMode};

    fn memory_db() -> Db {
        Db::open(Path::new(":memory:")).unwrap()
    }

    fn torrent(info_hash: &str) -> StoredTorrent {
        StoredTorrent {
            info_hash: info_hash.to_owned(),
            name: format!("{info_hash}.iso"),
            total_bytes: 4096,
            paused: false,
            folder: None,
            link: None,
            started: true,
            reused: true,
        }
    }

    #[test]
    fn lists_torrents_in_the_order_they_were_added() {
        let db = memory_db();
        db.insert(&torrent("bbbb"), b"second file").unwrap();
        db.insert(&torrent("aaaa"), b"first file").unwrap();

        assert_eq!(db.list().unwrap(), [torrent("bbbb"), torrent("aaaa")]);
    }

    fn order(db: &Db) -> Vec<String> {
        let torrents = db.list().unwrap();
        torrents
            .into_iter()
            .map(|stored| stored.info_hash)
            .collect()
    }

    #[test]
    fn moves_a_torrent_up_and_down() {
        let db = memory_db();
        for info_hash in ["a", "b", "c"] {
            db.insert(&torrent(info_hash), b"file").unwrap();
        }

        db.move_to("c", 0).unwrap();
        assert_eq!(order(&db), ["c", "a", "b"]);
        db.move_to("c", 1).unwrap();
        assert_eq!(order(&db), ["a", "c", "b"]);
        db.move_to("a", 9).unwrap();
        assert_eq!(order(&db), ["c", "b", "a"]);

        assert!(db.move_to("d", 0).is_err());
        assert_eq!(order(&db), ["c", "b", "a"]);
    }

    #[test]
    fn adds_torrents_at_the_end_after_moving_and_deleting_others() {
        let db = memory_db();
        for info_hash in ["a", "b", "c"] {
            db.insert(&torrent(info_hash), b"file").unwrap();
        }
        db.move_to("a", 2).unwrap();
        db.delete("b").unwrap();

        db.insert(&torrent("d"), b"file").unwrap();

        assert_eq!(order(&db), ["c", "a", "d"]);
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
    fn stores_the_folder_of_each_torrent() {
        let db = memory_db();
        let elsewhere = StoredTorrent {
            folder: Some("/disk/movies".to_owned()),
            ..torrent("bbbb")
        };
        db.insert(&torrent("aaaa"), b"first file").unwrap();
        db.insert(&elsewhere, b"second file").unwrap();

        assert_eq!(db.torrent("aaaa").unwrap(), torrent("aaaa"));
        assert_eq!(db.torrent("bbbb").unwrap(), elsewhere);
        assert!(db.torrent("cccc").is_err());
        assert_eq!(db.list().unwrap(), [torrent("aaaa"), elsewhere]);

        db.set_folder("aaaa", Some("/disk/music")).unwrap();
        let folder = db.torrent("aaaa").unwrap().folder;
        assert_eq!(folder.as_deref(), Some("/disk/music"));
        assert!(db.set_folder("cccc", None).is_err());
    }

    #[test]
    fn knows_which_torrents_are_stored() {
        let db = memory_db();
        db.insert(&torrent("aaaa"), b"file").unwrap();

        assert!(db.contains("aaaa").unwrap());
        assert!(!db.contains("bbbb").unwrap());
    }

    #[test]
    fn stores_whether_a_torrent_was_started_and_reused_files() {
        let db = memory_db();
        let waiting = StoredTorrent {
            started: false,
            reused: false,
            ..torrent("aaaa")
        };
        db.insert(&waiting, b"file").unwrap();
        assert_eq!(db.list().unwrap(), [waiting]);

        db.set_started("aaaa", true).unwrap();
        assert!(!db.torrent("aaaa").unwrap().reused);
        db.set_reused("aaaa", true).unwrap();

        assert_eq!(db.list().unwrap(), [torrent("aaaa")]);
        assert!(db.set_started("bbbb", true).is_err());
        assert!(db.set_reused("bbbb", true).is_err());
    }

    #[test]
    fn stores_the_progress_of_a_torrent_until_it_is_cleared() {
        let dir = TempDir::new("progress");
        let file = dir.0.join("1.mkv");
        std::fs::write(&file, "one").unwrap();
        let resume = || Resume {
            pieces: vec![0b1010_0000],
            stamps: stamps(&[file.clone(), dir.0.join("missing.mkv")]).unwrap(),
        };
        let db = memory_db();
        db.insert(&torrent("aaaa"), b"file").unwrap();
        assert_eq!(db.resume("aaaa").unwrap(), None);

        db.set_resume("aaaa", Some(&resume())).unwrap();
        assert_eq!(db.resume("aaaa").unwrap(), Some(resume()));

        db.set_resume("aaaa", None).unwrap();
        assert_eq!(db.resume("aaaa").unwrap(), None);
        assert!(db.set_resume("bbbb", None).is_err());
        assert!(db.resume("bbbb").is_err());
    }

    #[test]
    fn replaces_a_magnet_link_with_the_torrent_it_led_to() {
        let db = memory_db();
        let searching = StoredTorrent {
            name: "aaaa".to_owned(),
            total_bytes: 0,
            paused: true,
            link: Some("magnet:?xt=urn:btih:aaaa".to_owned()),
            started: false,
            ..torrent("aaaa")
        };
        db.insert(&searching, b"").unwrap();
        db.insert(&torrent("bbbb"), b"second file").unwrap();
        assert_eq!(db.torrent("aaaa").unwrap(), searching);

        let found = StoredTorrent {
            folder: Some("/disk/movies".to_owned()),
            started: false,
            ..torrent("aaaa")
        };
        db.set_found(&found, b"first file").unwrap();

        let still_paused = StoredTorrent {
            paused: true,
            ..found
        };
        assert_eq!(db.list().unwrap(), [still_paused, torrent("bbbb")]);
        assert_eq!(db.torrent_file("aaaa").unwrap(), b"first file");
        assert!(db.set_found(&torrent("cccc"), b"file").is_err());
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
    fn stores_the_settings_of_each_torrent() {
        let db = memory_db();
        db.insert(&torrent("aaaa"), b"first file").unwrap();
        db.insert(&torrent("bbbb"), b"second file").unwrap();
        let mut settings = TorrentSettings {
            download_limit: NonZeroU32::new(65536),
            upload_limit: None,
            only_files: Some(vec![0, 2]),
        };

        db.set_settings("bbbb", &settings).unwrap();
        assert_eq!(db.settings("bbbb").unwrap(), settings);
        assert_eq!(db.settings("aaaa").unwrap(), TorrentSettings::default());

        settings.only_files = None;
        db.set_settings("bbbb", &settings).unwrap();
        assert_eq!(db.settings("bbbb").unwrap(), settings);
    }

    #[test]
    fn forgets_the_settings_of_a_deleted_torrent() {
        let db = memory_db();
        db.insert(&torrent("aaaa"), b"file").unwrap();
        let settings = TorrentSettings {
            only_files: Some(vec![1]),
            ..Default::default()
        };
        db.set_settings("aaaa", &settings).unwrap();

        db.delete("aaaa").unwrap();
        db.insert(&torrent("aaaa"), b"file").unwrap();

        assert_eq!(db.settings("aaaa").unwrap(), TorrentSettings::default());
        assert!(db.set_settings("bbbb", &settings).is_err());
    }

    #[test]
    fn stores_each_leftover_until_it_is_forgotten() {
        let db = memory_db();
        for folder in ["/disk/a", "/disk/b", "/disk/a"] {
            db.add_leftover(folder).unwrap();
        }
        assert_eq!(db.leftovers().unwrap(), ["/disk/a", "/disk/b"]);

        db.forget_leftover("/disk/a").unwrap();
        db.forget_leftover("/disk/c").unwrap();
        assert_eq!(db.leftovers().unwrap(), ["/disk/b"]);
    }

    #[test]
    fn stores_the_preferences() {
        let db = memory_db();
        assert_eq!(db.app_settings().unwrap(), AppSettings::default());

        let mut settings = AppSettings {
            after_downloads: AfterDownloads::Sleep,
            schedule_enabled: true,
            ..Default::default()
        };
        settings.schedule[6][23] = SlotMode::Off;
        db.set_app_settings(&settings).unwrap();
        assert_eq!(db.app_settings().unwrap(), settings);

        settings.after_downloads = AfterDownloads::Quit;
        db.set_app_settings(&settings).unwrap();
        assert_eq!(db.app_settings().unwrap(), settings);
    }

    #[test]
    fn fails_to_read_broken_preferences() {
        let db = memory_db();
        diesel::insert_into(app_settings::table)
            .values((
                app_settings::id.eq(APP_SETTINGS_ID),
                app_settings::settings.eq("{ broken"),
            ))
            .execute(&mut *db.conn())
            .unwrap();

        assert!(db.app_settings().is_err());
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

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(test: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("dandelion-db-{test}-{}", std::process::id()));
            std::fs::create_dir(&dir).unwrap();
            Self(dir)
        }

        fn db_path(&self) -> PathBuf {
            self.0.join("torrents.db")
        }

        /// A migration that a later version of the app could have.
        fn migration(&self, sql: &str) -> FileBasedMigrations {
            let migrations = self.0.join("migrations");
            let migration = migrations.join("2999-01-01-000000_later");
            std::fs::create_dir_all(&migration).unwrap();
            std::fs::write(migration.join("up.sql"), sql).unwrap();
            FileBasedMigrations::from_path(migrations).unwrap()
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn some_settings() -> TorrentSettings {
        TorrentSettings {
            only_files: Some(vec![1]),
            ..Default::default()
        }
    }

    #[test]
    fn keeps_torrents_after_reopening_the_database() {
        let dir = TempDir::new("reopen");
        Db::open(&dir.db_path())
            .unwrap()
            .insert(&torrent("aaaa"), b"file")
            .unwrap();

        let reopened = Db::open(&dir.db_path()).unwrap();

        assert_eq!(reopened.list().unwrap(), [torrent("aaaa")]);
    }

    #[test]
    fn opens_a_database_made_before_the_app_had_migrations() {
        let dir = TempDir::new("legacy");
        SqliteConnection::establish(dir.db_path().to_str().unwrap())
            .unwrap()
            .batch_execute(
                r#"CREATE TABLE torrents (
                    info_hash TEXT PRIMARY KEY NOT NULL,
                    name TEXT NOT NULL,
                    torrent_file BLOB NOT NULL,
                    total_bytes INTEGER NOT NULL,
                    paused INTEGER NOT NULL DEFAULT 0,
                    added_at INTEGER NOT NULL DEFAULT (unixepoch())
                );
                CREATE TABLE torrent_settings (
                    info_hash TEXT PRIMARY KEY NOT NULL
                        REFERENCES torrents (info_hash) ON DELETE CASCADE,
                    settings TEXT NOT NULL
                );
                INSERT INTO torrents
                    VALUES ('cccc', 'cccc.iso', x'66696c65', 4096, 0, 20),
                        ('bbbb', 'bbbb.iso', x'66696c65', 4096, 0, 20),
                        ('aaaa', 'aaaa.iso', x'66696c65', 4096, 1, 10);
                INSERT INTO torrent_settings
                    VALUES ('aaaa', '{"downloadLimit":null,"uploadLimit":null,"onlyFiles":[1]}');"#,
            )
            .unwrap();

        let db = Db::open(&dir.db_path()).unwrap();

        let paused = StoredTorrent {
            paused: true,
            ..torrent("aaaa")
        };
        assert_eq!(
            db.list().unwrap(),
            [paused, torrent("cccc"), torrent("bbbb")]
        );
        assert_eq!(db.torrent_file("aaaa").unwrap(), b"file");
        assert_eq!(db.settings("aaaa").unwrap(), some_settings());
        assert_eq!(db.app_settings().unwrap(), AppSettings::default());
        assert!(!db.conn().has_pending_migration(MIGRATIONS).unwrap());
    }

    #[test]
    fn keeps_the_settings_when_a_migration_rebuilds_the_torrents_table() {
        let dir = TempDir::new("rebuild");
        let db = Db::open(&dir.db_path()).unwrap();
        db.insert(&torrent("aaaa"), b"file").unwrap();
        db.set_settings("aaaa", &some_settings()).unwrap();
        drop(db);
        let rebuild = dir.migration(
            "CREATE TABLE new_torrents (
                info_hash TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                torrent_file BLOB NOT NULL,
                total_bytes INTEGER NOT NULL,
                paused INTEGER NOT NULL DEFAULT 0,
                added_at INTEGER NOT NULL DEFAULT (unixepoch()),
                position INTEGER NOT NULL DEFAULT 0,
                folder TEXT,
                link TEXT,
                started INTEGER NOT NULL DEFAULT 1,
                pieces BLOB,
                file_stamps TEXT,
                reused INTEGER NOT NULL DEFAULT 1,
                comment TEXT
            );
            INSERT INTO new_torrents SELECT *, NULL FROM torrents;
            DROP TABLE torrents;
            ALTER TABLE new_torrents RENAME TO torrents;",
        );

        connect(&dir.db_path(), rebuild).unwrap();

        let db = Db::open(&dir.db_path()).unwrap();
        assert_eq!(db.list().unwrap(), [torrent("aaaa")]);
        assert_eq!(db.settings("aaaa").unwrap(), some_settings());
        db.delete("aaaa").unwrap();
        assert_eq!(db.settings("aaaa").unwrap(), TorrentSettings::default());
    }

    #[test]
    fn undoes_a_migration_that_fails_halfway() {
        let dir = TempDir::new("failure");
        Db::open(&dir.db_path())
            .unwrap()
            .insert(&torrent("aaaa"), b"file")
            .unwrap();
        let broken = dir.migration("DELETE FROM torrents; ALTER TABLE missing ADD COLUMN x TEXT;");

        assert!(connect(&dir.db_path(), broken).is_err());

        let db = Db::open(&dir.db_path()).unwrap();
        assert_eq!(db.list().unwrap(), [torrent("aaaa")]);
    }
}
