use std::path::PathBuf;

use super::files::check_folder;
use super::AppState;
use crate::domain::automation::{AppSettings, Slot};

impl AppState {
    pub fn app_settings(&self) -> anyhow::Result<AppSettings> {
        self.db.app_settings()
    }

    pub fn set_app_settings(&self, settings: &AppSettings) -> anyhow::Result<()> {
        settings.validate()?;
        let folder = &settings.download_folder;
        // The saved one can be in a disk that is not connected now.
        if *folder != self.db.app_settings()?.download_folder {
            folder.as_deref().map_or(Ok(()), check_folder)?;
        }
        self.db.set_app_settings(settings)?;
        let (down, up) = settings.effective_limits(Slot::now());
        self.session.ratelimits.set_download_bps(down);
        self.session.ratelimits.set_upload_bps(up);
        Ok(())
    }

    pub fn set_download_folder(&self, folder: PathBuf) -> anyhow::Result<()> {
        self.set_app_settings(&AppSettings {
            download_folder: Some(folder),
            ..self.db.app_settings()?
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::torrents::test_support::{
        add_over_its_files, offline_state, restart, write_torrent, Show, PIECE,
    };
    use crate::torrents::to_message;

    #[test]
    fn downloads_new_torrents_to_the_chosen_folder_and_leaves_the_others_where_they_are() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("folder").await;
            let state = offline_state(&show.dir).await;
            let add = async |path: &Path| state.add(path.to_str().unwrap()).await;
            let folder_of = |info_hash: &str| {
                let handle = state.loaded_handle(info_hash).unwrap();
                handle.output_folder().to_owned()
            };
            let movie = show.dir.join("movie.mkv");
            std::fs::write(&movie, vec![3; PIECE as usize]).unwrap();
            let (movie_torrent, movie_hash) = write_torrent(&movie).await;
            let song = show.dir.join("song.mp3");
            std::fs::write(&song, vec![4; PIECE as usize]).unwrap();
            let (song_torrent, song_hash) = write_torrent(&song).await;
            let chosen = show.dir.join("chosen");
            std::fs::create_dir(&chosen).unwrap();

            add_over_its_files(&state, &song_torrent, &song_hash).await;
            state.set_download_folder(chosen.clone()).unwrap();
            add(&show.torrent_path).await.unwrap();
            add(&movie_torrent).await.unwrap();

            assert_eq!(folder_of(&song_hash), show.dir);
            assert_eq!(folder_of(&show.info_hash), chosen.join("show"));
            assert_eq!(folder_of(&movie_hash), chosen);

            state.set_download_folder(show.dir.clone()).unwrap();
            for info_hash in [&song_hash, &show.info_hash, &movie_hash] {
                let before = folder_of(info_hash);
                restart(&state, info_hash).await;
                assert_eq!(folder_of(info_hash), before);
            }
        });
    }

    #[test]
    fn rejects_a_download_folder_that_is_not_there() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("lost-folder").await;
            let state = offline_state(&show.dir).await;
            let chosen = show.dir.join("chosen");
            assert!(state.set_download_folder(chosen.clone()).is_err());
            assert!(state.set_download_folder("show".into()).is_err());
            assert_eq!(state.app_settings().unwrap().download_folder, None);

            std::fs::create_dir(&chosen).unwrap();
            state.set_download_folder(chosen.clone()).unwrap();
            std::fs::remove_dir(&chosen).unwrap();

            let path = show.torrent_path.to_str().unwrap();
            let error = to_message(state.add(path).await.unwrap_err());
            assert!(error.contains("in the preferences"), "{error}");
            assert!(error.contains("is not there"), "{error}");
            assert!(!chosen.exists());
            let settings = AppSettings {
                max_downloads: None,
                ..state.app_settings().unwrap()
            };
            state.set_app_settings(&settings).unwrap();
        });
    }
}
