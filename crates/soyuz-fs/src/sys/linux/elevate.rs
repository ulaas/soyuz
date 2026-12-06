//! The raw calls of the elevated helper's channel on Linux that rustix does not wrap
//! safely: a new session for the `pkexec` child (so its text agent cannot take over the
//! terminal) and pointing the helper's stdin / stdout at `/dev/null` once the socket has
//! moved to a descriptor of its own. See `crate::elevate`.

use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::Command;

/// The child calls `setsid()` before `exec`: no controlling terminal, its own session.
pub(crate) fn new_session(cmd: &mut Command) {
    // SAFETY: the hook runs between fork and exec; `setsid` is async-signal-safe and the
    // closure neither allocates nor takes locks.
    unsafe {
        cmd.pre_exec(|| if libc::setsid() < 0 { Err(io::Error::last_os_error()) } else { Ok(()) });
    }
}

/// Replace descriptors 0 and 1 with `/dev/null` (stray output can never reach the
/// protocol socket that used to sit there).
pub(crate) fn null_stdio() -> io::Result<()> {
    let null = std::fs::OpenOptions::new().read(true).write(true).open("/dev/null")?;
    for target in [0, 1] {
        // SAFETY: `null` is an open descriptor; dup2 atomically replaces `target`.
        if unsafe { libc::dup2(null.as_raw_fd(), target) } < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}
