use std::path::{Path, PathBuf};

use anyhow::{ensure, Context};
use librqbit::ManagedTorrent;

use super::AppState;
use crate::adapters::storage::Files;

pub(super) fn chosen_folder(handle: &ManagedTorrent) -> anyhow::Result<PathBuf> {
    let file_count = handle.with_metadata(|metadata| metadata.file_infos.len())?;
    chosen_for(handle.output_folder(), file_count)
}

/// The folder that was chosen for a torrent. One with several files has its own inside it.
pub(super) fn chosen_for(output_folder: &Path, file_count: usize) -> anyhow::Result<PathBuf> {
    if file_count < 2 {
        return Ok(output_folder.to_owned());
    }
    let parent = output_folder.parent();
    Ok(parent.context("the torrent has no folder")?.to_owned())
}

pub(super) fn check_folder(folder: &Path) -> anyhow::Result<()> {
    ensure!(
        folder.is_absolute() && folder.is_dir(),
        "the folder {} is not there",
        folder.display()
    );
    Ok(())
}

pub(super) fn to_text(folder: &Path) -> anyhow::Result<String> {
    let text = folder.to_str();
    let text = text.with_context(|| format!("{} is not valid UTF-8", folder.display()))?;
    Ok(text.to_owned())
}

/// Gives `read` the files of a torrent, as if only `chosen` were chosen.
pub(super) fn with_files<T>(
    handle: &ManagedTorrent,
    chosen: Option<&[usize]>,
    read: impl Fn(Files) -> T,
) -> anyhow::Result<T> {
    let info_hash = handle.info_hash().as_string();
    handle.with_metadata(|metadata| {
        read(Files {
            info: &metadata.info,
            info_hash: &info_hash,
            folder: handle.output_folder(),
            chosen,
        })
    })
}

/// The place of each file of a torrent, by its position in it.
pub(super) fn locations(handle: &ManagedTorrent) -> anyhow::Result<Vec<PathBuf>> {
    with_files(handle, handle.only_files().as_deref(), |files| {
        files.locations()
    })
}

/// `files` without links and spelled as in the disk, to compare them. Those that are not there stay
/// as they are.
pub(super) fn resolve(files: &[PathBuf]) -> impl Iterator<Item = PathBuf> + '_ {
    let resolve = |file: &PathBuf| file.canonicalize().unwrap_or_else(|_| file.clone());
    files.iter().map(resolve)
}

/// The files of a torrent, relative to `root`, which has to be the folder that was chosen for it.
pub(super) fn own_files(handle: &ManagedTorrent, root: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let locations = locations(handle)?;
    handle.with_metadata(|metadata| {
        let files = metadata.file_infos.iter().zip(&locations);
        files
            .filter(|(file, _)| !file.attrs.padding)
            .map(|(_, location)| Ok(location.strip_prefix(root)?.to_owned()))
            .collect()
    })?
}

impl AppState {
    /// The first file or folder of the torrent that is in the folder it downloads to.
    pub fn first_entry(&self, info_hash: &str) -> anyhow::Result<PathBuf> {
        let handle = self.loaded_handle(info_hash)?;
        let folder = handle.output_folder();
        let entry = handle.with_metadata(|metadata| {
            let files = metadata.file_infos.iter();
            let mut entries = files.filter_map(|file| file.relative_filename.iter().next());
            entries.find_map(|entry| Some(folder.join(entry)).filter(|path| path.exists()))
        })?;
        entry.with_context(|| format!("no file of the torrent is in {}", folder.display()))
    }
}

#[cfg(test)]
mod tests {
    use crate::domain::automation::Slot;
    use crate::domain::file_kind::FileKind;
    use crate::torrents::test_support::{add_over_its_files, write_torrent, Show, PIECE};

    #[test]
    fn reveals_a_file_in_the_folder_the_torrent_downloads_to() {
        tauri::async_runtime::block_on(async {
            let show = Show::new("reveal").await;
            let movie = show.dir.join("movie.mkv");
            std::fs::write(&movie, vec![3; PIECE as usize]).unwrap();
            let (movie_torrent, movie_hash) = write_torrent(&movie).await;
            add_over_its_files(&show.state, &movie_torrent, &movie_hash).await;

            let first_entry = |info_hash| show.state.first_entry(info_hash).unwrap();
            let episode = first_entry(&show.info_hash);
            assert!(episode.is_file());
            assert_eq!(episode.parent(), Some(show.dir.join("show").as_path()));
            assert_eq!(first_entry(&movie_hash), movie);
            let kinds: Vec<_> = show
                .state
                .list(Slot::now())
                .unwrap()
                .iter()
                .map(|v| v.kind)
                .collect();
            assert_eq!(kinds, [FileKind::Folder, FileKind::Video]);
        });
    }
}
