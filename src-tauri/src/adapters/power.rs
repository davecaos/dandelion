#[cfg_attr(target_os = "macos", path = "power/macos.rs")]
#[cfg_attr(windows, path = "power/windows.rs")]
#[cfg_attr(not(any(target_os = "macos", windows)), path = "power/linux.rs")]
mod system;

use std::process::Command;

use anyhow::{ensure, Context};
use keepawake::KeepAwake;
use tauri::AppHandle;

use crate::domain::automation::AfterDownloads;

/// Fails if the action could not be done later. This can ask the user for permission.
pub fn check(action: AfterDownloads) -> anyhow::Result<()> {
    match action {
        AfterDownloads::Nothing | AfterDownloads::Quit => Ok(()),
        AfterDownloads::Sleep => system::check_sleep(),
        AfterDownloads::ShutDown => system::check_shut_down(),
    }
}

pub fn run(action: AfterDownloads, app: &AppHandle) -> anyhow::Result<()> {
    match action {
        AfterDownloads::Nothing => Ok(()),
        AfterDownloads::Quit => {
            app.exit(0);
            Ok(())
        }
        AfterDownloads::Sleep => system::sleep().context("putting the computer to sleep"),
        AfterDownloads::ShutDown => system::shut_down().context("shutting down the computer"),
    }
}

/// Keeps the computer from going to sleep because nobody is using it. It has to stay in one
/// thread, because Windows forgets the request when the thread that made it ends.
#[derive(Default)]
pub struct Awake {
    wanted: bool,
    request: Option<KeepAwake>,
}

impl Awake {
    pub fn set(&mut self, wanted: bool) -> anyhow::Result<()> {
        if wanted == self.wanted {
            return Ok(());
        }
        // Before asking, so that a failure is not reported again every second.
        self.wanted = wanted;
        self.request = None;
        if wanted {
            let request = keepawake::Builder::default()
                .idle(true)
                .reason("Downloading torrents")
                .app_name("Dandelion")
                .app_reverse_domain("com.dandelion.desktop")
                .create()
                .context("keeping the computer awake")?;
            self.request = Some(request);
        }
        Ok(())
    }
}

/// Returns what the command wrote.
pub fn execute(command: &mut Command) -> anyhow::Result<String> {
    let output = command
        .output()
        .with_context(|| format!("running {command:?}"))?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    // The other actions depend on the computer, and on macOS a shutdown asks for permission.
    #[test]
    fn quitting_is_always_possible() {
        assert!(check(AfterDownloads::Nothing).is_ok());
        assert!(check(AfterDownloads::Quit).is_ok());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn keeps_the_computer_awake_only_while_it_is_wanted() {
        let owner = format!("pid {}(", std::process::id());
        let is_kept_awake = || {
            let assertions = execute(Command::new("pmset").args(["-g", "assertions"])).unwrap();
            assertions
                .lines()
                .any(|line| line.contains(&owner) && line.contains("PreventUserIdleSystemSleep"))
        };
        let mut awake = Awake::default();

        awake.set(true).unwrap();
        assert!(is_kept_awake());

        awake.set(false).unwrap();
        assert!(!is_kept_awake());
    }

    #[test]
    fn returns_what_a_command_wrote_or_why_it_failed() {
        let run = |script| {
            let (shell, option) = if cfg!(windows) {
                ("cmd", "/C")
            } else {
                ("/bin/sh", "-c")
            };
            execute(Command::new(shell).args([option, script]))
        };

        assert_eq!(run("echo done").unwrap(), "done");
        let error = run("echo not allowed >&2 && exit 1").unwrap_err();
        assert_eq!(error.to_string(), "not allowed");
    }
}
