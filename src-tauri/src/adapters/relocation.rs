use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use anyhow::{ensure, Context};

use crate::adapters::discard::FINDER_FILE;
use crate::adapters::resume;
use crate::adapters::storage::is_there;

/// Small enough to stop soon when the app is closed.
const COPIED_AT_ONCE: u64 = 4 * 1024 * 1024;

pub type Rename = fn(&Path, &Path) -> io::Result<()>;
pub type Copy = fn(Relocation, &AtomicU64, &AtomicBool) -> anyhow::Result<Relocation>;

/// Files that go to another folder. They can go back until `finish`.
#[derive(Debug)]
pub struct Relocation {
    /// From where to where.
    files: Vec<(PathBuf, PathBuf)>,
    bytes: u64,
    /// How many of them were started.
    started: usize,
    /// Whether they are still in the old folder too.
    copied: bool,
    /// The folders that were made, the outer ones first.
    folders: Vec<PathBuf>,
}

impl Relocation {
    /// `files` are relative to both folders, and those that are not there are left out.
    pub fn new(from: &Path, to: &Path, files: &[PathBuf]) -> anyhow::Result<Self> {
        let mut relocation = Self {
            files: Vec::new(),
            bytes: 0,
            started: 0,
            copied: false,
            folders: Vec::new(),
        };
        for file in files {
            let (old, new) = (from.join(file), to.join(file));
            ensure_free(&new)?;
            if is_there(&old) {
                let metadata = old.metadata();
                let metadata = metadata.with_context(|| format!("reading {}", old.display()))?;
                relocation.bytes += metadata.len();
                relocation.files.push((old, new));
            }
        }
        Ok(relocation)
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Renames every file. Returns false, with all of them where they were, if the folders are in
    /// different disks.
    pub fn rename(&mut self, rename: Rename) -> anyhow::Result<bool> {
        for index in 0..self.files.len() {
            if let Err(error) = self.rename_one(index, rename) {
                self.undo().with_context(|| format!("{error:#}"))?;
                let cause = error.downcast_ref::<io::Error>();
                if cause.is_some_and(|cause| cause.kind() == ErrorKind::CrossesDevices) {
                    return Ok(false);
                }
                return Err(error);
            }
        }
        Ok(true)
    }

    fn rename_one(&mut self, index: usize, rename: Rename) -> anyhow::Result<()> {
        let (old, new) = self.files[index].clone();
        self.make_folder_of(&new)?;
        ensure_free(&new)?;
        rename(&old, &new)
            .with_context(|| format!("moving {} to {}", old.display(), new.display()))?;
        self.started = index + 1;
        Ok(())
    }

    /// Copies every file, or none if it fails. The old ones stay until `finish`.
    pub fn copy(mut self, done: &AtomicU64, cancelled: &AtomicBool) -> anyhow::Result<Self> {
        self.copied = true;
        if let Err(error) = self.copy_all(done, cancelled) {
            self.undo().with_context(|| format!("{error:#}"))?;
            return Err(error);
        }
        Ok(self)
    }

    fn copy_all(&mut self, done: &AtomicU64, cancelled: &AtomicBool) -> anyhow::Result<()> {
        let old_files: Vec<_> = self.files.iter().map(|(old, _)| old.clone()).collect();
        let stamps = resume::stamps(&old_files)?;
        for index in 0..self.files.len() {
            self.copy_one(index, done, cancelled)?;
        }
        // The copies do not have the change, and `finish` would delete it.
        ensure!(
            resume::stamps(&old_files)? == stamps,
            "another app changed a file while it was being copied"
        );
        Ok(())
    }

    fn copy_one(
        &mut self,
        index: usize,
        done: &AtomicU64,
        cancelled: &AtomicBool,
    ) -> anyhow::Result<()> {
        let (old, new) = self.files[index].clone();
        let copying = || format!("copying {} to {}", old.display(), new.display());
        self.make_folder_of(&new)?;
        let mut source = File::open(&old).with_context(copying)?;
        let modified = source.metadata().and_then(|metadata| metadata.modified());
        let mut target = File::create_new(&new).with_context(copying)?;
        self.started = index + 1;
        loop {
            ensure!(!cancelled.load(Ordering::Relaxed), "Dandelion was closed");
            let mut part = source.by_ref().take(COPIED_AT_ONCE);
            let bytes = io::copy(&mut part, &mut target).with_context(copying)?;
            if bytes == 0 {
                // If it fails, the files are checked again.
                let _ = modified.map(|modified| target.set_modified(modified));
                return target.sync_all().with_context(copying);
            }
            done.fetch_add(bytes, Ordering::Relaxed);
        }
    }

    fn make_folder_of(&mut self, file: &Path) -> anyhow::Result<()> {
        let folders = file.ancestors().skip(1);
        let missing: Vec<_> = folders.take_while(|folder| !folder.exists()).collect();
        for folder in missing.into_iter().rev() {
            fs::create_dir(folder).with_context(|| format!("making {}", folder.display()))?;
            self.folders.push(folder.to_owned());
        }
        Ok(())
    }

    /// Leaves everything as it was.
    pub fn undo(&mut self) -> anyhow::Result<()> {
        for (old, new) in self.files[..self.started].iter().rev() {
            let undone = if self.copied {
                fs::remove_file(new)
            } else {
                fs::rename(new, old)
            };
            undone.with_context(|| format!("undoing the move of {}", new.display()))?;
        }
        self.started = 0;
        for folder in self.folders.drain(..).rev() {
            remove_if_empty(&folder).with_context(|| format!("deleting {}", folder.display()))?;
        }
        Ok(())
    }

    /// Deletes the files that were copied, and the folders inside `from` that are empty now. Returns
    /// what went wrong.
    pub fn finish(self, from: &Path) -> Vec<String> {
        let mut failures = Vec::new();
        let mut check = |path: &Path, deleted: io::Result<()>| {
            if let Err(error) = deleted {
                failures.push(format!("{}: {error}", path.display()));
            }
        };
        let mut folders = BTreeSet::new();
        for (old, _) in &self.files {
            if self.copied {
                check(old, fs::remove_file(old));
            }
            let inside = |folder: &&Path| *folder != from;
            folders.extend(old.ancestors().skip(1).take_while(inside));
        }
        // The inner ones first.
        for folder in folders.into_iter().rev() {
            check(folder, remove_if_empty(folder));
        }
        failures
    }
}

fn ensure_free(path: &Path) -> anyhow::Result<()> {
    ensure!(!is_there(path), "{} is already there", path.display());
    Ok(())
}

fn remove_if_empty(folder: &Path) -> io::Result<()> {
    // A link to a folder is not ours.
    if !folder.symlink_metadata()?.is_dir() {
        return Ok(());
    }
    let names = fs::read_dir(folder)?.map(|entry| Ok(entry?.file_name()));
    let names = names.collect::<io::Result<Vec<_>>>()?;
    if names.iter().any(|name| name != FINDER_FILE) {
        return Ok(());
    }
    if !names.is_empty() {
        fs::remove_file(folder.join(FINDER_FILE))?;
    }
    fs::remove_dir(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folders {
        root: PathBuf,
        from: PathBuf,
        to: PathBuf,
    }

    impl Folders {
        /// With `show/1.mkv` and `show/extras/2.mkv` in the old folder.
        fn new(test: &str) -> Self {
            let name = format!("dandelion-relocation-{test}-{}", std::process::id());
            let root = std::env::temp_dir().join(name);
            let (from, to) = (root.join("from"), root.join("to"));
            fs::create_dir_all(from.join("show/extras")).unwrap();
            fs::create_dir(&to).unwrap();
            fs::write(from.join("show/1.mkv"), "one").unwrap();
            fs::write(from.join("show/extras/2.mkv"), "second").unwrap();
            Self { root, from, to }
        }

        fn relocation(&self) -> anyhow::Result<Relocation> {
            let files = ["show/1.mkv", "show/extras/2.mkv", "show/missing.mkv"];
            Relocation::new(&self.from, &self.to, &files.map(PathBuf::from))
        }
    }

    impl Drop for Folders {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    /// Everything inside `folder`, with the content of the files.
    fn tree(folder: &Path) -> Vec<(String, String)> {
        let mut found = Vec::new();
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            if path.is_dir() {
                let inside = tree(&path).into_iter();
                found.extend(inside.map(|(inner, text)| (format!("{name}/{inner}"), text)));
                found.push((name, String::new()));
            } else {
                found.push((name, fs::read_to_string(&path).unwrap()));
            }
        }
        found.sort();
        found
    }

    fn show() -> Vec<(String, String)> {
        let entries = [
            ("show", ""),
            ("show/1.mkv", "one"),
            ("show/extras", ""),
            ("show/extras/2.mkv", "second"),
        ];
        entries
            .map(|(name, text)| (name.to_owned(), text.to_owned()))
            .to_vec()
    }

    const RENAME: Rename = |from, to| fs::rename(from, to);

    /// Fails with the second file.
    fn rename_one(from: &Path, to: &Path, error: ErrorKind) -> io::Result<()> {
        if from.ends_with("2.mkv") {
            return Err(error.into());
        }
        fs::rename(from, to)
    }

    fn copy(relocation: Relocation) -> anyhow::Result<Relocation> {
        relocation.copy(&AtomicU64::default(), &AtomicBool::default())
    }

    #[test]
    fn renames_the_files_and_deletes_the_folders_they_leave_empty() {
        let folders = Folders::new("rename");
        fs::write(folders.from.join("show").join(FINDER_FILE), "finder").unwrap();
        let mut relocation = folders.relocation().unwrap();

        assert!(relocation.rename(RENAME).unwrap());
        assert_eq!(relocation.finish(&folders.from), [""; 0]);

        assert_eq!(tree(&folders.to), show());
        assert_eq!(tree(&folders.from), []);
    }

    #[test]
    fn leaves_the_files_that_are_not_part_of_it() {
        let folders = Folders::new("others");
        fs::write(folders.from.join("show/extras/notes.txt"), "mine").unwrap();
        let mut relocation = folders.relocation().unwrap();

        relocation.rename(RENAME).unwrap();
        relocation.finish(&folders.from);

        assert_eq!(
            fs::read_to_string(folders.from.join("show/extras/notes.txt")).unwrap(),
            "mine"
        );
    }

    #[test]
    fn copies_every_file_if_one_is_in_another_disk() {
        let folders = Folders::new("copy");
        let old = folders.from.join("show/1.mkv");
        let modified = fs::metadata(&old).unwrap().modified().unwrap();
        let mut relocation = folders.relocation().unwrap();

        let renamed = relocation.rename(|from, to| rename_one(from, to, ErrorKind::CrossesDevices));
        assert!(!renamed.unwrap());
        assert_eq!(tree(&folders.from), show());
        assert_eq!(tree(&folders.to), []);

        let done = AtomicU64::default();
        assert_eq!(relocation.bytes(), 9);
        let relocation = relocation.copy(&done, &AtomicBool::default()).unwrap();
        assert_eq!(done.into_inner(), 9);
        assert_eq!(tree(&folders.from), show());

        assert_eq!(relocation.finish(&folders.from), [""; 0]);
        assert_eq!(tree(&folders.to), show());
        assert_eq!(tree(&folders.from), []);
        let new = fs::metadata(folders.to.join("show/1.mkv")).unwrap();
        assert_eq!(new.modified().unwrap(), modified);
    }

    #[test]
    fn puts_the_files_back_if_one_cannot_be_renamed() {
        let folders = Folders::new("undo-rename");
        let mut relocation = folders.relocation().unwrap();

        let renamed =
            relocation.rename(|from, to| rename_one(from, to, ErrorKind::PermissionDenied));

        assert!(renamed.is_err());
        assert_eq!(tree(&folders.from), show());
        assert_eq!(tree(&folders.to), []);
    }

    #[test]
    fn deletes_the_copies_if_it_is_cancelled_or_undone() {
        let folders = Folders::new("undo-copy");
        let cancelled = AtomicBool::new(true);
        let relocation = folders.relocation().unwrap();
        let copied = relocation.copy(&AtomicU64::default(), &cancelled);
        assert!(copied.is_err());
        assert_eq!(tree(&folders.from), show());
        assert_eq!(tree(&folders.to), []);

        let mut copied = copy(folders.relocation().unwrap()).unwrap();
        assert_eq!(tree(&folders.to), show());
        copied.undo().unwrap();
        assert_eq!(tree(&folders.from), show());
        assert_eq!(tree(&folders.to), []);
    }

    #[cfg(unix)]
    #[test]
    fn keeps_a_file_that_changes_while_the_others_are_copied() {
        let folders = Folders::new("changed");
        let [first, second] =
            ["show/1.mkv", "show/extras/2.mkv"].map(|file| folders.from.join(file));
        // Copying a pipe waits until something writes in it.
        fs::remove_file(&second).unwrap();
        let made = std::process::Command::new("mkfifo").arg(&second).status();
        assert!(made.unwrap().success());
        let relocation = folders.relocation().unwrap();
        let changed = first.clone();
        std::thread::spawn(move || {
            let _pipe = File::options().write(true).open(second).unwrap();
            fs::write(changed, "changed").unwrap();
        });

        let error = copy(relocation).unwrap_err();

        assert!(error.to_string().contains("another app changed"), "{error}");
        assert_eq!(fs::read_to_string(first).unwrap(), "changed");
        assert_eq!(tree(&folders.to), []);
    }

    #[test]
    fn never_overwrites_a_file() {
        let folders = Folders::new("overwrite");
        let relocation = folders.relocation().unwrap();
        fs::create_dir(folders.to.join("show")).unwrap();
        let taken = folders.to.join("show/missing.mkv");
        fs::write(&taken, "mine").unwrap();
        let error = folders.relocation().unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("{} is already there", taken.display())
        );

        // One that appears after looking for them.
        fs::create_dir(folders.to.join("show/extras")).unwrap();
        fs::write(folders.to.join("show/extras/2.mkv"), "mine").unwrap();
        assert!(copy(relocation).is_err());
        let mut relocation =
            Relocation::new(&folders.from, &folders.to, &[PathBuf::from("show/1.mkv")]).unwrap();
        fs::write(folders.to.join("show/1.mkv"), "mine").unwrap();
        assert!(relocation.rename(RENAME).is_err());

        assert_eq!(tree(&folders.from), show());
        let mine = ["1.mkv", "extras/2.mkv", "missing.mkv"];
        for name in mine {
            let file = folders.to.join("show").join(name);
            assert_eq!(fs::read_to_string(file).unwrap(), "mine");
        }
    }
}
