use std::process::Command;

use anyhow::Context;

use super::execute;

pub fn check_sleep() -> anyhow::Result<()> {
    Ok(())
}

/// Makes macOS ask the user for permission, and waits for the answer.
pub fn check_shut_down() -> anyhow::Result<()> {
    tell_system_events("get name of startup disk").context(
        "Dandelion may not shut down the Mac. Allow it to control System Events in \
         System Settings > Privacy & Security > Automation",
    )
}

pub fn sleep() -> anyhow::Result<()> {
    execute(Command::new("/usr/bin/pmset").arg("sleepnow"))?;
    Ok(())
}

pub fn shut_down() -> anyhow::Result<()> {
    tell_system_events("shut down")
}

fn tell_system_events(order: &str) -> anyhow::Result<()> {
    let script = format!("tell application \"System Events\" to {order}");
    execute(Command::new("/usr/bin/osascript").args(["-e", &script]))?;
    Ok(())
}
