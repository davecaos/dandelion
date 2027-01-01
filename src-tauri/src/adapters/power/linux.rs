use std::process::Command;

use anyhow::{bail, Context};

use super::execute;

pub fn check_sleep() -> anyhow::Result<()> {
    ask_login_manager("CanSuspend").context("Dandelion cannot put this computer to sleep")
}

pub fn check_shut_down() -> anyhow::Result<()> {
    ask_login_manager("CanPowerOff").context("Dandelion cannot shut down this computer")
}

pub fn sleep() -> anyhow::Result<()> {
    execute(Command::new("systemctl").arg("suspend"))?;
    Ok(())
}

pub fn shut_down() -> anyhow::Result<()> {
    execute(Command::new("systemctl").arg("poweroff"))?;
    Ok(())
}

fn ask_login_manager(question: &str) -> anyhow::Result<()> {
    let answer = execute(Command::new("busctl").args([
        "call",
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
        question,
    ]))?;
    read_answer(&answer)
}

/// The answers are in https://www.freedesktop.org/software/systemd/man/latest/org.freedesktop.login1.html
fn read_answer(answer: &str) -> anyhow::Result<()> {
    match answer {
        // An inhibitor is another program that prevents it for a while, such as an update.
        r#"s "yes""# | r#"s "inhibited""# | r#"s "inhibitor-blocked""# => Ok(()),
        r#"s "na""# => bail!("the system does not support it"),
        r#"s "no""# => bail!("your user is not allowed to do it"),
        r#"s "challenge""# | r#"s "challenge-inhibitor-blocked""# => {
            bail!("the system would ask for a password")
        }
        _ => bail!("unexpected answer from the login manager: {answer}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_what_can_be_done_without_a_password() {
        for (answer, accepted) in [
            ("yes", true),
            ("inhibited", true),
            ("inhibitor-blocked", true),
            ("na", false),
            ("no", false),
            ("challenge", false),
            ("challenge-inhibitor-blocked", false),
            ("something new", false),
        ] {
            let result = read_answer(&format!("s \"{answer}\""));
            assert_eq!(result.is_ok(), accepted, "{answer}");
        }
    }
}
