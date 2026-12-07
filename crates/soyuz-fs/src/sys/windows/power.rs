//! Session and power commands without the shell: lock the workstation and sign out
//! (user32), sleep (powrprof). Restart and shut down go through `shutdown.exe`
//! (`launch::system_tools::power`).

use std::io;

use windows_sys::Win32::System::Power::SetSuspendState;
use windows_sys::Win32::System::Shutdown::{EWX_LOGOFF, ExitWindowsEx, LockWorkStation, SHTDN_REASON_FLAG_PLANNED};

/// Lock the workstation (the sign-in screen; the session keeps running).
pub(crate) fn lock() -> io::Result<()> {
    // SAFETY: no arguments; fails only outside an interactive desktop.
    if unsafe { LockWorkStation() } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Sign out of this session (applications are asked to close, as from Start).
pub(crate) fn sign_out() -> io::Result<()> {
    // SAFETY: plain flags; EWX_LOGOFF needs no privilege.
    if unsafe { ExitWindowsEx(EWX_LOGOFF, SHTDN_REASON_FLAG_PLANNED) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Sleep (suspend to RAM; hibernates instead when the system is set up for hybrid sleep).
pub(crate) fn sleep() -> io::Result<()> {
    // SAFETY: plain booleans: no hibernate, no force, wake events stay enabled.
    if !unsafe { SetSuspendState(false, false, false) } {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
