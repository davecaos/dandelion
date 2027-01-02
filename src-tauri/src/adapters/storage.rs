use std::any::TypeId;
use std::fs;
#[cfg(windows)]
use std::io;
use std::io::IoSlice;
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context};
use librqbit::storage::filesystem::{FilesystemStorage, FilesystemStorageFactory};
use librqbit::storage::{BoxStorageFactory, StorageFactory, StorageFactoryExt, TorrentStorage};
use librqbit::{ByteBufOwned, ManagedTorrentShared, TorrentMetadata, ValidatedTorrentMetaV1Info};

/// Where the files of a torrent are. Those that are not chosen can still get some data, because
/// peers send whole pieces and a piece can have the end of a file and the start of the next one.
/// They are kept out of sight, unless they were already in the folder of the torrent.
pub struct Files<'a> {
    pub info: &'a ValidatedTorrentMetaV1Info<ByteBufOwned>,
    pub info_hash: &'a str,
    pub folder: &'a Path,
    /// `None` means every file.
    pub chosen: Option<&'a [usize]>,
}

struct File {
    visible: PathBuf,
    hidden: PathBuf,
    chosen: bool,
    bytes: u64,
}

impl Files<'_> {
    /// The place of each file, by its position in the torrent.
    pub fn locations(&self) -> Vec<PathBuf> {
        let location = |file: File| {
            if file.chosen || (is_there(&file.visible) && !is_there(&file.hidden)) {
                file.visible
            } else {
                file.hidden
            }
        };
        self.each().map(location).collect()
    }

    /// Fails if a hidden file is chosen now and there is another one in its place.
    pub fn ensure_can_show(&self) -> anyhow::Result<()> {
        for file in self.each() {
            ensure!(
                !file.chosen || !is_there(&file.hidden) || !is_there(&file.visible),
                "{} is already there",
                file.visible.display()
            );
        }
        Ok(())
    }

    /// Puts the files that are chosen now in the folder of the torrent.
    pub fn show_chosen(&self) -> anyhow::Result<()> {
        self.ensure_can_show()?;
        for file in self.each() {
            if file.chosen && is_there(&file.hidden) {
                rename(&file.hidden, &file.visible)?;
            }
        }
        self.remove_hidden_folder();
        Ok(())
    }

    /// Only if it is empty.
    pub fn remove_hidden_folder(&self) {
        let _ = fs::remove_dir(self.folder.join(hidden_folder(self.info_hash)));
    }

    /// The other systems hide it because its name starts with a dot.
    #[cfg(windows)]
    pub fn hide_folder(&self) -> io::Result<()> {
        use std::os::windows::ffi::OsStrExt;
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN};

        let folder = self.folder.join(hidden_folder(self.info_hash));
        let attributes = folder.metadata()?.file_attributes() | FILE_ATTRIBUTE_HIDDEN;
        let path: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: the path ends in null.
        if unsafe { SetFileAttributesW(path.as_ptr(), attributes) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// Hides the files that were chosen and are not now, except those that are complete.
    /// `downloaded` has the bytes of each file that are on disk.
    pub fn hide_unfinished(
        &self,
        previous: Option<&[usize]>,
        downloaded: &[u64],
    ) -> anyhow::Result<()> {
        for ((index, file), &downloaded) in self.each().enumerate().zip(downloaded) {
            if !file.chosen
                && previous.is_none_or(|files| files.contains(&index))
                && downloaded < file.bytes
                && is_there(&file.visible)
                && !is_there(&file.hidden)
            {
                rename(&file.visible, &file.hidden)?;
            }
        }
        Ok(())
    }

    fn each(&self) -> impl Iterator<Item = File> + '_ {
        let files = self.info.iter_file_details().enumerate();
        files.map(|(index, file)| File {
            visible: self.folder.join(file.filename.to_pathbuf()),
            hidden: self.folder.join(hidden_file(self.info_hash, index)),
            // The padding is never written.
            chosen: file.attrs().padding || self.chosen.is_none_or(|files| files.contains(&index)),
            bytes: file.len,
        })
    }
}

/// Relative to the folder of the torrent.
pub fn hidden_folder(info_hash: &str) -> PathBuf {
    format!(".dandelion-{info_hash}").into()
}

/// Relative to the folder of the torrent.
pub fn hidden_file(info_hash: &str, index: usize) -> PathBuf {
    hidden_folder(info_hash).join(index.to_string())
}

pub fn is_there(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

fn rename(from: &Path, to: &Path) -> anyhow::Result<()> {
    let folder = to.parent().context("the file has no folder")?;
    fs::create_dir_all(folder)
        .and_then(|()| fs::rename(from, to))
        .with_context(|| format!("moving {} to {}", from.display(), to.display()))
}

/// Makes librqbit use the files in `locations` instead of those in the folder of the torrent.
#[derive(Clone)]
pub struct Factory {
    /// Absolute, by the position of the file in the torrent.
    pub locations: Vec<PathBuf>,
}

impl StorageFactory for Factory {
    type Storage = Storage;

    fn create(
        &self,
        shared: &ManagedTorrentShared,
        metadata: &TorrentMetadata,
    ) -> anyhow::Result<Storage> {
        Ok(Storage {
            files: FilesystemStorageFactory::default().create(shared, metadata)?,
            locations: self.locations.clone(),
        })
    }

    // With persistence on, librqbit refuses to add a torrent that does not use its own storage.
    fn is_type_id(&self, type_id: TypeId) -> bool {
        type_id == TypeId::of::<FilesystemStorageFactory>()
    }

    fn clone_box(&self) -> BoxStorageFactory {
        self.clone().boxed()
    }
}

/// Only used while a torrent is checked, because `take` returns the files themselves.
pub struct Storage {
    files: FilesystemStorage,
    locations: Vec<PathBuf>,
}

impl TorrentStorage for Storage {
    fn init(
        &mut self,
        shared: &ManagedTorrentShared,
        metadata: &TorrentMetadata,
    ) -> anyhow::Result<()> {
        let mut file_infos = metadata.file_infos.clone();
        for (file, location) in file_infos.iter_mut().zip(&self.locations) {
            file.relative_filename.clone_from(location);
        }
        let metadata = TorrentMetadata {
            info: metadata.info.clone(),
            torrent_bytes: metadata.torrent_bytes.clone(),
            info_bytes: metadata.info_bytes.clone(),
            file_infos,
        };
        self.files.init(shared, &metadata)
    }

    fn pread_exact(&self, file_id: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        self.files.pread_exact(file_id, offset, buf)
    }

    fn pwrite_all(&self, file_id: usize, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        self.files.pwrite_all(file_id, offset, buf)
    }

    fn pwrite_all_vectored(
        &self,
        file_id: usize,
        offset: u64,
        bufs: [IoSlice<'_>; 2],
    ) -> anyhow::Result<usize> {
        self.files.pwrite_all_vectored(file_id, offset, bufs)
    }

    fn remove_file(&self, file_id: usize, filename: &Path) -> anyhow::Result<()> {
        self.files.remove_file(file_id, filename)
    }

    fn remove_directory_if_empty(&self, path: &Path) -> anyhow::Result<()> {
        self.files.remove_directory_if_empty(path)
    }

    fn ensure_file_length(&self, file_id: usize, length: u64) -> anyhow::Result<()> {
        // macOS changes the modification time even if the length stays the same.
        if fs::metadata(&self.locations[file_id])?.len() == length {
            return Ok(());
        }
        self.files.ensure_file_length(file_id, length)
    }

    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        self.files.take()
    }
}
