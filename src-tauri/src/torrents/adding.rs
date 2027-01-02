use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use anyhow::{ensure, Context};
use librqbit::{AddTorrent, ListOnlyResponse, Magnet};

use super::files::{check_folder, to_text};
use super::loading::inspect;
use super::{AppState, ExistingFiles, Start, MAX_QUEUED_LINKS};
use crate::adapters::db::StoredTorrent;

const MAX_TORRENT_FILE_BYTES: u64 = 10 * 1024 * 1024;

const LINK_TIMEOUT: Duration = Duration::from_secs(60);

pub(super) const ALREADY_ADDED: &str = "this torrent is already in the list";

impl AppState {
    pub async fn add(&self, path: &str) -> anyhow::Result<()> {
        let size = tokio::fs::metadata(path)
            .await
            .with_context(|| format!("reading {path}"))?
            .len();
        ensure!(
            size <= MAX_TORRENT_FILE_BYTES,
            "{path} is too large to be a torrent file"
        );
        let torrent_file = tokio::fs::read(path)
            .await
            .with_context(|| format!("reading {path}"))?;
        self.add_file(torrent_file).await
    }

    /// Adds the torrent of a magnet link, of an info hash or of the address of a .torrent file. The
    /// files of the first two are looked for later, by `tick`.
    pub async fn add_link(&self, link: &str) -> anyhow::Result<()> {
        if link.starts_with("http://") || link.starts_with("https://") {
            let download = tokio::time::timeout(LINK_TIMEOUT, download_torrent_file(link));
            let torrent_file = download.await.with_context(|| {
                let seconds = LINK_TIMEOUT.as_secs();
                format!("{link} did not send the torrent in {seconds} seconds, try again later")
            })??;
            return self.add_file(torrent_file).await;
        }
        ensure!(
            link.starts_with("magnet:") || is_info_hash(link),
            "unsupported URL {link:?}, use a magnet link, an info hash or the address of a .torrent file"
        );
        let magnet = Magnet::parse(link).context("the magnet link is not valid")?;
        let info_hash = magnet
            .as_id20()
            .context("this magnet link is only for BitTorrent v2, which is not supported")?
            .as_string();

        let _changing = self.changing.lock().await;
        ensure!(!self.db.contains(&info_hash)?, ALREADY_ADDED);
        let torrent = StoredTorrent {
            name: magnet.name.unwrap_or_else(|| info_hash.clone()),
            info_hash,
            total_bytes: 0,
            paused: false,
            folder: Some(to_text(&self.download_folder()?)?),
            link: Some(link.to_owned()),
            started: false,
            reused: false,
        };
        self.db.insert(&torrent, &[])
    }

    /// Queues a link for the UI. It is not added yet, because any web page can open one.
    pub fn open_link(&self, link: String) {
        let mut queue = self.opened_links();
        if queue.len() >= MAX_QUEUED_LINKS {
            queue.pop_front();
        }
        queue.push_back(link);
    }

    pub fn take_link(&self) -> Option<String> {
        self.opened_links().pop_front()
    }

    async fn add_file(&self, torrent_file: Vec<u8>) -> anyhow::Result<()> {
        let _changing = self.changing.lock().await;
        let found = inspect(&self.session, AddTorrent::from_bytes(torrent_file.clone())).await?;
        let torrent = self.new_torrent(&found, &self.download_folder()?)?;
        let info_hash = &torrent.info_hash;
        ensure!(!self.db.contains(info_hash)?, ALREADY_ADDED);
        self.db.insert(&torrent, &torrent_file)?;
        match self.load(info_hash, Start::default()).await {
            Err(error) if !error.is::<ExistingFiles>() => {
                self.unloaded().remove(info_hash);
                let deleted = self.db.delete(info_hash);
                deleted.with_context(|| format!("{error:#}"))?;
                Err(error)
            }
            _ => Ok(()),
        }
    }

    /// Where new torrents download to.
    fn download_folder(&self) -> anyhow::Result<PathBuf> {
        let chosen = self.db.app_settings()?.download_folder;
        let folder = chosen.unwrap_or_else(|| self.default_folder.clone());
        check_folder(&folder).context("choose another download folder in the preferences")?;
        Ok(folder)
    }

    pub(super) fn new_torrent(
        &self,
        found: &ListOnlyResponse,
        root: &Path,
    ) -> anyhow::Result<StoredTorrent> {
        for file in found.info.iter_file_details() {
            let path = file.filename.to_pathbuf();
            let stays_inside = path
                .components()
                .all(|part| matches!(part, Component::Normal(_)));
            ensure!(stays_inside, "unsafe file path {}", path.display());
        }
        let info_hash = found.info_hash.as_string();
        let name = found.info.name();
        Ok(StoredTorrent {
            name: name.map_or_else(|| info_hash.clone(), |name| name.into_owned()),
            info_hash,
            total_bytes: found.info.lengths().total_length(),
            paused: false,
            folder: Some(to_text(&self.own_folder(found, root)?)?),
            link: None,
            started: false,
            reused: false,
        })
    }

    /// Where a torrent downloads to when `root` is chosen for it. librqbit only gives a torrent with
    /// several files a folder of its own inside the default one, so this moves it to the chosen one.
    pub(super) fn own_folder(
        &self,
        found: &ListOnlyResponse,
        root: &Path,
    ) -> anyhow::Result<PathBuf> {
        let own = found.output_folder.strip_prefix(&self.default_folder)?;
        Ok(root.iter().chain(own).collect())
    }
}

fn is_info_hash(link: &str) -> bool {
    link.len() == 40 && link.bytes().all(|byte| byte.is_ascii_hexdigit())
}

async fn download_torrent_file(url: &str) -> anyhow::Result<Vec<u8>> {
    let mut response = reqwest::get(url).await?.error_for_status()?;
    let mut torrent_file = Vec::new();
    // A link to something else, such as a movie, has to stop before it fills the memory.
    while let Some(chunk) = response.chunk().await? {
        torrent_file.extend_from_slice(&chunk);
        ensure!(
            torrent_file.len() as u64 <= MAX_TORRENT_FILE_BYTES,
            "{url} is too large to be a torrent file"
        );
    }
    ensure!(
        torrent_file.starts_with(b"d"),
        "{url} is not the address of a .torrent file"
    );
    Ok(torrent_file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::automation::Slot;
    use crate::torrents::test_support::{offline_state, receiver, serve, Show};
    use crate::torrents::to_message;

    #[test]
    fn adds_a_torrent_only_once() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("twice").await;

            let error = show
                .state
                .add(show.torrent_path.to_str().unwrap())
                .await
                .unwrap_err();

            assert_eq!(error.to_string(), "this torrent is already in the list");
            assert_eq!(show.state.list(Slot::now()).unwrap().len(), 1);
        });
    }

    #[test]
    fn rejects_files_that_are_not_torrents() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("invalid").await;
            let too_large = show.dir.join("large.torrent");
            std::fs::File::create(&too_large)
                .unwrap()
                .set_len(MAX_TORRENT_FILE_BYTES + 1)
                .unwrap();

            let add = async |path: &Path| show.state.add(path.to_str().unwrap()).await;
            let error = add(&too_large).await.unwrap_err();
            assert!(error.to_string().contains("too large"), "{error}");
            assert!(add(&show.dir.join("show/1.mkv")).await.is_err());
            assert!(add(&show.dir.join("missing.torrent")).await.is_err());
            assert_eq!(show.state.list(Slot::now()).unwrap().len(), 1);
        });
    }

    /// librqbit refuses `..`, but not with the byte order mark that it drops when it reads the name.
    #[test]
    fn rejects_a_torrent_that_writes_outside_its_folder() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("outside").await;
            let notes = show.dir.join("notes.txt");
            std::fs::write(&notes, "mine").unwrap();
            let up = b"5:\xEF\xBB\xBF..";
            let torrent = [
                b"d4:infod5:filesld6:lengthi4e4:pathl3:new".as_slice(),
                up,
                up,
                b"9:notes.txteed6:lengthi1e4:pathl1:aeee",
                b"4:name4:pack12:piece lengthi16384e6:pieces20:",
                &[0; 20],
                b"ee",
            ]
            .concat();
            let path = show.dir.join("outside.torrent");
            std::fs::write(&path, torrent).unwrap();

            let error = show.state.add(path.to_str().unwrap()).await.unwrap_err();

            assert!(error.to_string().contains("unsafe file path"), "{error}");
            assert_eq!(std::fs::read_to_string(&notes).unwrap(), "mine");
            assert_eq!(show.state.list(Slot::now()).unwrap().len(), 1);
        });
    }

    #[test]
    fn adds_the_torrent_file_a_link_leads_to() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("url").await;
            let state = offline_state(&show.dir).await;
            let torrent_file = std::fs::read(&show.torrent_path).unwrap();

            state
                .add_link(&serve("200 OK", torrent_file))
                .await
                .unwrap();

            let added = state.db.list().unwrap();
            assert_eq!(added.len(), 1);
            assert_eq!(added[0].info_hash, show.info_hash);
        });
    }

    #[test]
    fn rejects_links_that_do_not_lead_to_a_new_torrent() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("links").await;
            let too_large = vec![0; MAX_TORRENT_FILE_BYTES as usize + 1];
            let magnet = format!("magnet:?xt=urn:btih:{}", show.info_hash);
            let cases = [
                (serve("200 OK", too_large), "too large"),
                (serve("404 Not Found", Vec::new()), "404"),
                (serve("200 OK", b"<html>".to_vec()), "not the address"),
                ("ftp://example.com/a.torrent".to_owned(), "unsupported URL"),
                ("magnet:?dn=nothing".to_owned(), "magnet"),
                (format!("magnet:?xt=urn:btmh:1220{}", "a".repeat(64)), "v2"),
                (magnet, ALREADY_ADDED),
                (show.info_hash.clone(), ALREADY_ADDED),
            ];

            for (link, expected) in cases {
                let error = to_message(show.state.add_link(&link).await.unwrap_err());
                assert!(error.contains(expected), "{link}: {error}");
            }
            assert_eq!(show.state.list(Slot::now()).unwrap().len(), 1);
        });
    }

    #[test]
    fn does_not_keep_a_torrent_file_that_could_not_be_added() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("add-fails").await;
            let state = receiver(&show).await;
            let in_the_way = show.dir.join("received/show/1.mkv");
            std::fs::create_dir_all(&in_the_way).unwrap();

            let path = show.torrent_path.to_str().unwrap();
            let error = to_message(state.add(path).await.unwrap_err());

            assert!(error.ends_with("1.mkv is a folder"), "{error}");
            assert!(state.list(Slot::now()).unwrap().is_empty());
            assert!(state.unloaded().is_empty());
            std::fs::remove_dir(&in_the_way).unwrap();
            state.add(path).await.unwrap();
        });
    }
}
