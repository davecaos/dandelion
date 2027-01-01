use std::env;
use std::ffi::OsString;
use std::path::PathBuf;

use anyhow::{ensure, Context};
use auto_launch::{AutoLaunch, AutoLaunchBuilder, Error, MacOSLaunchMode, WindowsEnableMode};

const REFUSED: &str = "the system did not change whether Dandelion opens at login. Change it in \
    the settings of the system, with the other apps that open at login";

/// What makes the system open Dandelion when the user logs in. Only the system keeps it, because
/// the user can also turn it off there.
pub trait LoginItem: Send + Sync {
    /// `None` if this version of the system does not support it.
    fn is_enabled(&self) -> anyhow::Result<Option<bool>>;
    fn enable(&self) -> anyhow::Result<()>;
    fn disable(&self) -> anyhow::Result<()>;
}

/// The real one.
pub struct System;

impl LoginItem for System {
    fn is_enabled(&self) -> anyhow::Result<Option<bool>> {
        match auto_launch() {
            Ok(item) => Ok(Some(item.is_enabled()?)),
            Err(error) if matches!(error.downcast_ref(), Some(Error::UnsupportedOS)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn enable(&self) -> anyhow::Result<()> {
        Ok(auto_launch()?.enable()?)
    }

    fn disable(&self) -> anyhow::Result<()> {
        Ok(auto_launch()?.disable()?)
    }
}

fn auto_launch() -> anyhow::Result<AutoLaunch> {
    let path = path_to_open(
        env::current_exe()?,
        env::var_os("APPIMAGE"),
        env::var_os("APPDIR"),
    );
    let path = path.to_str().context("the path of the app is not text")?;
    Ok(AutoLaunchBuilder::new()
        .set_app_name("Dandelion")
        .set_app_path(path)
        .set_macos_launch_mode(MacOSLaunchMode::SMAppService)
        .set_windows_enable_mode(WindowsEnableMode::CurrentUser)
        .build()?)
}

/// An AppImage runs from a folder that is gone when it ends, so the image itself has to be opened.
/// The variables can also be those of another AppImage, if Dandelion was started from it.
fn path_to_open(
    executable: PathBuf,
    image: Option<OsString>,
    image_folder: Option<OsString>,
) -> PathBuf {
    match (image, image_folder) {
        (Some(image), Some(folder)) if executable.starts_with(&folder) => image.into(),
        _ => executable,
    }
}

pub fn set(item: &dyn LoginItem, enabled: bool) -> anyhow::Result<()> {
    // macOS fails if there is nothing to change.
    if item.is_enabled()? == Some(enabled) {
        return Ok(());
    }
    let changed = if enabled {
        item.enable()
    } else {
        item.disable()
    };
    changed.context(REFUSED)?;
    ensure!(item.is_enabled()? == Some(enabled), REFUSED);
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Mutex;

    use anyhow::bail;

    use super::*;

    /// What the system does when it is asked for a change.
    #[derive(Clone, Copy)]
    pub enum Answer {
        Allow,
        Fail,
        Ignore,
    }

    /// Stands in for the real one, because the tests must not change what the user has. Like
    /// macOS, it fails if there is nothing to change.
    pub struct FakeItem {
        enabled: Mutex<Option<bool>>,
        answer: Answer,
    }

    impl FakeItem {
        pub fn new(enabled: Option<bool>, answer: Answer) -> Self {
            Self {
                enabled: Mutex::new(enabled),
                answer,
            }
        }

        fn change(&self, to: bool) -> anyhow::Result<()> {
            let mut enabled = self.enabled.lock().unwrap();
            ensure!(*enabled == Some(!to), "nothing to change");
            match self.answer {
                Answer::Allow => *enabled = Some(to),
                Answer::Fail => bail!("status: 11"),
                Answer::Ignore => {}
            }
            Ok(())
        }
    }

    impl LoginItem for FakeItem {
        fn is_enabled(&self) -> anyhow::Result<Option<bool>> {
            Ok(*self.enabled.lock().unwrap())
        }

        fn enable(&self) -> anyhow::Result<()> {
            self.change(true)
        }

        fn disable(&self) -> anyhow::Result<()> {
            self.change(false)
        }
    }

    #[test]
    fn turns_it_on_and_off() {
        let item = FakeItem::new(Some(false), Answer::Allow);

        set(&item, true).unwrap();
        assert_eq!(item.is_enabled().unwrap(), Some(true));

        set(&item, false).unwrap();
        assert_eq!(item.is_enabled().unwrap(), Some(false));
    }

    #[test]
    fn leaves_it_alone_when_there_is_nothing_to_change() {
        for enabled in [true, false] {
            let item = FakeItem::new(Some(enabled), Answer::Allow);

            set(&item, enabled).unwrap();

            assert_eq!(item.is_enabled().unwrap(), Some(enabled));
        }
    }

    #[test]
    fn says_where_to_change_it_when_the_system_refuses() {
        for answer in [Answer::Fail, Answer::Ignore] {
            for enabled in [true, false] {
                let item = FakeItem::new(Some(!enabled), answer);

                let error = set(&item, enabled).unwrap_err();

                assert!(error.to_string().contains("settings of the system"));
            }
        }
    }

    #[test]
    fn opens_the_appimage_only_when_it_runs_from_one() {
        let path = |executable: &str| {
            let image = Some("/home/ada/Dandelion.AppImage".into());
            path_to_open(executable.into(), image, Some("/tmp/.mount_Dan".into()))
        };

        assert_eq!(
            path("/tmp/.mount_Dan/usr/bin/dandelion"),
            PathBuf::from("/home/ada/Dandelion.AppImage")
        );
        assert_eq!(
            path("/usr/bin/dandelion"),
            PathBuf::from("/usr/bin/dandelion")
        );
        assert_eq!(
            path_to_open("/usr/bin/dandelion".into(), None, None),
            PathBuf::from("/usr/bin/dandelion")
        );
    }

    #[test]
    fn reads_the_real_one() {
        System.is_enabled().unwrap();
    }
}
