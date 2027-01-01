use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::ptr::{null, null_mut};

use anyhow::ensure;
use windows_sys::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, SE_SHUTDOWN_NAME,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
};
use windows_sys::Win32::System::Power::{IsPwrSuspendAllowed, SetSuspendState};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcessToken, CREATE_NO_WINDOW,
};

use super::execute;

/// Fails on computers with Modern Standby, which only sleep when their screen turns off.
pub fn check_sleep() -> anyhow::Result<()> {
    // SAFETY: it has no arguments.
    ensure!(
        unsafe { IsPwrSuspendAllowed() },
        "Windows does not let an app put this computer to sleep"
    );
    Ok(())
}

pub fn check_shut_down() -> anyhow::Result<()> {
    Ok(())
}

/// Returns when the computer wakes up.
pub fn sleep() -> anyhow::Result<()> {
    enable_shutdown_privilege()?;
    // SAFETY: all the arguments are plain values.
    succeed(unsafe { SetSuspendState(false, false, false) })?;
    Ok(())
}

pub fn shut_down() -> anyhow::Result<()> {
    // A longer wait than 0 would close the other apps without letting them save.
    execute(
        Command::new("shutdown")
            .args(["/s", "/t", "0"])
            .creation_flags(CREATE_NO_WINDOW),
    )?;
    Ok(())
}

/// `SetSuspendState` needs it, and it is disabled when a process starts.
fn enable_shutdown_privilege() -> io::Result<()> {
    let mut token = null_mut();
    // SAFETY: `token` is valid for writes, and the handle of the current process is always open.
    succeed(unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token) != 0
    })?;
    // SAFETY: the call above opened it, and nothing else closes it.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };

    let mut privileges = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        ..Default::default()
    };
    privileges.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
    // SAFETY: the name is a constant that ends in null, and the LUID is valid for writes.
    succeed(unsafe {
        LookupPrivilegeValueW(null(), SE_SHUTDOWN_NAME, &mut privileges.Privileges[0].Luid) != 0
    })?;
    // SAFETY: the token is open, `privileges` has the one entry it says, and the previous state is
    // optional.
    succeed(unsafe {
        AdjustTokenPrivileges(
            token.as_raw_handle(),
            0,
            &privileges,
            0,
            null_mut(),
            null_mut(),
        ) != 0
    })
}

fn succeed(succeeded: bool) -> io::Result<()> {
    if succeeded {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
