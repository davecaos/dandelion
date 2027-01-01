use std::fs;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context};
use serde::Serialize;
use tauri::{AppHandle, Runtime};

use crate::power::execute;

const INSTALLED: &str = "/Applications/Dandelion.app";
const APPLICATIONS_ICON: &str =
    "/System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/ApplicationsFolderIcon.icns";
const QUIT_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Serialize)]
pub struct Installer {
    /// Whether there is already a Dandelion in Applications.
    replaces: bool,
}

/// `None` when the app can run from where it is.
pub fn installer() -> Option<Installer> {
    let executable = std::env::current_exe().ok()?;
    disk_image_bundle(&executable)?;
    Some(Installer {
        replaces: Path::new(INSTALLED).exists(),
    })
}

/// The icon of the Applications folder in this version of macOS, as a PNG. It belongs to Apple, so
/// the app does not include a copy.
pub fn applications_icon() -> anyhow::Result<Vec<u8>> {
    let png = std::env::temp_dir().join(format!("dandelion-{}.png", std::process::id()));
    execute(
        Command::new("/usr/bin/sips")
            .args(["-s", "format", "png", "--resampleWidth", "512"])
            .args([APPLICATIONS_ICON, "--out"])
            .arg(&png),
    )?;
    let bytes = fs::read(&png).context("reading the Applications icon")?;
    fs::remove_file(&png).context("deleting the temporary icon")?;
    Ok(bytes)
}

/// Copies the app to Applications. An older one that is open goes on until `open_installed`.
pub fn install() -> anyhow::Result<()> {
    let executable = std::env::current_exe()?;
    let bundle = disk_image_bundle(&executable).context("Dandelion is already installed")?;
    replace(bundle, Path::new(INSTALLED))
}

/// Opens the copy in Applications, and quits this one and the older one.
pub fn open_installed<R: Runtime>(app: &AppHandle<R>) -> anyhow::Result<()> {
    // Two copies running at once would download the same torrents into the same files.
    quit(Path::new(INSTALLED))?;
    execute(Command::new("/usr/bin/open").args(["-n", INSTALLED]))?;
    app.exit(0);
    Ok(())
}

/// The bundle of the executable, if it is at the top of a mounted disk. macOS runs a downloaded app
/// from a random `AppTranslocation` folder until it is installed, so that counts too.
fn disk_image_bundle(executable: &Path) -> Option<&Path> {
    let bundle = executable
        .ancestors()
        .find(|path| path.extension().is_some_and(|extension| extension == "app"))?;
    let mounted = bundle.parent()?.parent() == Some(Path::new("/Volumes"));
    let translocated = bundle
        .iter()
        .any(|component| component == "AppTranslocation");
    (mounted || translocated).then_some(bundle)
}

/// Returns when no program of the bundle is running.
fn quit(bundle: &Path) -> anyhow::Result<()> {
    // Without the ^, this would also quit an editor that has a file of the bundle open.
    let program = format!("^{}/", bundle.display());
    let matches = |tool: &str| -> anyhow::Result<bool> {
        let output = Command::new(tool)
            .args(["-f", &program])
            .output()
            .with_context(|| format!("running {tool}"))?;
        match output.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => bail!("{}", String::from_utf8_lossy(&output.stderr).trim()),
        }
    };
    matches("/usr/bin/pkill")?;
    let deadline = Instant::now() + QUIT_TIMEOUT;
    while matches("/usr/bin/pgrep")? {
        ensure!(
            Instant::now() < deadline,
            "Quit the Dandelion that is open and try again"
        );
        thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// Leaves the old app in place if anything fails.
fn replace(bundle: &Path, destination: &Path) -> anyhow::Result<()> {
    let copy = destination.with_extension("installing");
    let old = destination.with_extension("old");
    for leftover in [&copy, &old] {
        if leftover.exists() {
            fs::remove_dir_all(leftover)
                .with_context(|| format!("deleting {}", leftover.display()))?;
        }
    }
    // --noqtn drops the quarantine mark of a disk image, and --norsrc the one of an unzipped app.
    let copied = execute(
        Command::new("/usr/bin/ditto")
            .args(["--noqtn", "--norsrc"])
            .args([bundle, &copy]),
    );
    if let Err(error) = copied {
        // The next attempt deletes what this cannot.
        let _ = fs::remove_dir_all(&copy);
        return Err(error);
    }
    let replaces = destination.exists();
    if replaces {
        fs::rename(destination, &old).context("replacing the old Dandelion")?;
    }
    if let Err(error) = fs::rename(&copy, destination) {
        if replaces {
            fs::rename(&old, destination).context("putting the old Dandelion back")?;
        }
        return Err(error).context("moving Dandelion to Applications");
    }
    if replaces {
        fs::remove_dir_all(&old).context("deleting the old Dandelion")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installs_from(executable: &str) -> bool {
        disk_image_bundle(Path::new(executable)).is_some()
    }

    #[test]
    fn installs_only_from_a_disk_image() {
        assert!(installs_from(
            "/Volumes/Dandelion/Dandelion.app/Contents/MacOS/dandelion"
        ));
        assert!(installs_from(
            "/private/var/folders/x/T/AppTranslocation/1B2C/d/Dandelion.app/Contents/MacOS/dandelion"
        ));
        assert!(!installs_from(
            "/Applications/Dandelion.app/Contents/MacOS/dandelion"
        ));
        assert!(!installs_from(
            "/Volumes/External/Apps/Dandelion.app/Contents/MacOS/dandelion"
        ));
        assert!(!installs_from("/Volumes/code/target/debug/dandelion"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn reads_the_applications_icon_of_the_system() {
        assert!(applications_icon().unwrap().starts_with(b"\x89PNG"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn quits_only_the_programs_of_the_bundle() {
        use std::os::unix::process::CommandExt;

        let bundle =
            std::env::temp_dir().join(format!("quit-{}/Dandelion.app", std::process::id()));
        let program = bundle.join("Contents/MacOS/dandelion");
        let sleep = |name: &Path| Command::new("/bin/sleep").arg0(name).arg("60").spawn();
        let mut installed = sleep(&program).unwrap();
        let mut other =
            sleep(&Path::new("/Volumes").join(program.strip_prefix("/").unwrap())).unwrap();

        quit(&bundle).unwrap();

        assert!(!installed.wait().unwrap().success());
        assert!(other.try_wait().unwrap().is_none());
        other.kill().unwrap();
        other.wait().unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn replaces_the_old_app_and_leaves_nothing_else() {
        use std::os::unix::fs::PermissionsExt;

        let folder = std::env::temp_dir().join(format!("dandelion-install-{}", std::process::id()));
        let bundle = folder.join("image/Dandelion.app");
        let applications = folder.join("Applications");
        let destination = applications.join("Dandelion.app");
        fs::create_dir_all(&bundle).unwrap();
        fs::create_dir_all(&applications).unwrap();

        let xattr = |arguments: &[&str], file: &Path| {
            execute(Command::new("/usr/bin/xattr").args(arguments).arg(file)).unwrap()
        };

        for version in ["1", "2"] {
            let file = bundle.join(version);
            fs::write(&file, version).unwrap();
            xattr(&["-w", "com.apple.quarantine", "0081;0;Safari;"], &file);
            replace(&bundle, &destination).unwrap();
            fs::remove_file(&file).unwrap();

            assert_eq!(names(&applications), ["Dandelion.app"]);
            assert_eq!(names(&destination), [version]);
            assert!(!xattr(&["-r"], &destination).contains("com.apple.quarantine"));
        }

        let unreadable = bundle.join("3");
        fs::write(&unreadable, "3").unwrap();
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();
        replace(&bundle, &destination).unwrap_err();
        assert_eq!(names(&applications), ["Dandelion.app"]);
        assert_eq!(names(&destination), ["2"]);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[cfg(target_os = "macos")]
    fn names(folder: &Path) -> Vec<String> {
        fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    }
}
