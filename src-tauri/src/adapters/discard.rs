use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::Context;

/// The Finder writes it in the folders it shows.
pub const FINDER_FILE: &str = ".DS_Store";

#[derive(Debug, Default, PartialEq)]
pub struct Found {
    /// The files, and the folders that have nothing else in them.
    pub entries: Vec<PathBuf>,
    /// Folders that are where a file should be, so they are not ours.
    pub unexpected: Vec<PathBuf>,
}

pub fn move_to_trash(path: &Path) -> anyhow::Result<()> {
    #[allow(unused_mut)]
    let mut context = trash::TrashContext::new();
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        // The default one asks for permission to control the Finder.
        context.set_delete_method(DeleteMethod::NsFileManager);
    }
    Ok(context.delete(path)?)
}

/// Finds what to discard to get rid of `files`, which are relative to `root`. It never includes
/// `root`, and the files that are not there are left out.
pub fn find(root: &Path, files: &[PathBuf]) -> anyhow::Result<Found> {
    let mut found = Found::default();
    let files: Vec<_> = files.iter().map(PathBuf::as_path).collect();
    find_in(root, &files, &mut found)?;
    Ok(found)
}

/// Returns how many entries of `folder` can be discarded whole, or `None` if one cannot.
fn find_in(folder: &Path, files: &[&Path], found: &mut Found) -> anyhow::Result<Option<usize>> {
    let mut children: BTreeMap<&OsStr, Vec<&Path>> = BTreeMap::new();
    for file in files {
        let mut parts = file.components();
        if let Some(name) = parts.next() {
            let inside = children.entry(name.as_os_str()).or_default();
            if !parts.as_path().as_os_str().is_empty() {
                inside.push(parts.as_path());
            }
        }
    }

    let mut count = 0;
    let mut whole = true;
    for (name, inside) in children {
        let path = folder.join(name);
        let metadata = match path.symlink_metadata() {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
        };
        count += 1;
        match (inside.is_empty(), path.is_dir()) {
            (true, false) => found.entries.push(path),
            (true, true) if metadata.is_dir() => {
                found.unexpected.push(path);
                whole = false;
            }
            // A link to a folder.
            (true, true) => found.entries.push(path),
            (false, false) => whole = false,
            (false, true) => {
                let before = found.entries.len();
                let discarded = find_in(&path, &inside, found)?;
                // Discarding a link to a folder would leave the files where they are.
                if metadata.is_dir() && discarded == Some(count_entries(&path)?) {
                    found.entries.truncate(before);
                    found.entries.push(path);
                } else {
                    whole = false;
                }
            }
        }
    }
    Ok(whole.then_some(count))
}

/// Names are not compared, because some disks write their accents in another way.
fn count_entries(folder: &Path) -> anyhow::Result<usize> {
    let mut count = 0;
    for entry in folder
        .read_dir()
        .with_context(|| format!("reading {}", folder.display()))?
    {
        if entry?.file_name() != FINDER_FILE {
            count += 1;
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Root(PathBuf);

    impl Root {
        fn new(test: &str, files: &[&str]) -> Self {
            let root =
                std::env::temp_dir().join(format!("dandelion-{test}-{}", std::process::id()));
            for file in files {
                let path = root.join(file);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, "").unwrap();
            }
            Self(root)
        }

        fn find(&self, files: &[&str]) -> Found {
            let files: Vec<_> = files.iter().map(PathBuf::from).collect();
            find(&self.0, &files).unwrap()
        }

        fn paths(&self, names: &[&str]) -> Vec<PathBuf> {
            names.iter().map(|name| self.0.join(name)).collect()
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn finds_whole_folders_and_single_files() {
        let files = ["show/a/1.mkv", "show/a/2.mkv", "show/b/3.mkv"];
        let all = [&files[..], &["show/b/.DS_Store", "other.txt"]].concat();
        let root = Root::new("discard-whole", &all);
        assert_eq!(root.find(&files).entries, root.paths(&["show"]));

        std::fs::write(root.0.join("show/a/notes.txt"), "").unwrap();
        assert_eq!(
            root.find(&files).entries,
            root.paths(&["show/a/1.mkv", "show/a/2.mkv", "show/b"])
        );
    }

    #[test]
    fn never_finds_the_root() {
        let root = Root::new("discard-root", &["movie.mkv"]);

        let found = root.find(&["movie.mkv"]);

        assert_eq!(found.entries, root.paths(&["movie.mkv"]));
    }

    #[test]
    fn leaves_out_files_that_are_not_there() {
        let root = Root::new("discard-missing", &["show/1.mkv"]);

        let found = root.find(&["show/1.mkv", "show/2.mkv", "lost/3.mkv"]);

        assert_eq!(found.entries, root.paths(&["show"]));
        assert_eq!(found.unexpected, root.paths(&[]));
    }

    #[test]
    fn keeps_a_folder_that_is_where_a_file_should_be() {
        let root = Root::new("discard-folder", &["show/1.mkv/mine.txt", "show/2.mkv"]);

        let found = root.find(&["show/1.mkv", "show/2.mkv"]);

        assert_eq!(found.entries, root.paths(&["show/2.mkv"]));
        assert_eq!(found.unexpected, root.paths(&["show/1.mkv"]));
    }

    #[cfg(unix)]
    #[test]
    fn finds_the_files_behind_a_link_and_not_the_link() {
        let root = Root::new("discard-link", &["disk/1.mkv"]);
        std::os::unix::fs::symlink(root.0.join("disk"), root.0.join("show")).unwrap();

        let found = root.find(&["show/1.mkv"]);

        assert_eq!(found.entries, root.paths(&["show/1.mkv"]));
    }
}
