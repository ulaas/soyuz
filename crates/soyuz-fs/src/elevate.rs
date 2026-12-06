//! Launch and IPC primitives of the on-demand elevated helper (`soyuz-elevate`).
//!
//! The app starts its own executable elevated with `--elevated-helper` and talks to it
//! over a private channel bound to the app process. There is no name or socket file
//! anyone else could connect to:
//!
//! * **Windows**: the app creates `\\.\pipe\soyuz-elevate-<pid>-<nonce>` as the only
//!   instance (first-instance flag, one instance, remote clients rejected, DACL: the user
//!   and SYSTEM) and opens its client end itself at once, so the instance is taken. The
//!   helper gets `--parent <pid> --ipc-handle <hex> --nonce <hex>`, opens the app process
//!   and duplicates the handle out of it, then checks: the pipe's server process is the
//!   parent, the pipe name carries the nonce (a late approval cannot pick up a reused
//!   handle value), the parent's image is its own image (strict mode) and the parent is
//!   alive. Elevation goes through the external PowerShell `Start-Process -Verb RunAs`
//!   launcher ([`crate::launch::spawn_elevated_child`]); nothing in-process.
//! * **Linux**: a socket pair; the helper's end becomes the child's stdin and stdout
//!   (`pkexec` closes descriptors 3 and up and clears the environment). The child is
//!   `pkexec <exe> …` in a new session (its text agent cannot take the terminal; only a
//!   graphical polkit agent can answer). The helper checks `getppid() == --parent`, the
//!   socket's creator (`SO_PEERCRED`) is the parent, its uid is `PKEXEC_UID` and
//!   `/proc/<ppid>/exe` is `/proc/self/exe`, then asks for `SIGTERM` when the parent dies.
//!
//! After the helper's hello, [`HelperProcess::finish_handshake`] checks the other side
//! from the app: the helper pid, its image (Windows) or root uid and parent (Linux), and on
//! Windows that only this process connected the pipe; then it closes the app's copy of the
//! client end (otherwise the app would never see end of file when the helper dies).
//!
//! The command line is public to same-user processes: the nonce binds, it is no secret.
//! Same-user medium-integrity code can already inject into Soyuz; that is out of scope.
//! macOS: [`available`] is `false` and everything else is `Unsupported`.

use std::ffi::OsString;
use std::io;
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::process::Child;

use soyuz_core::{FsError, FsErrorKind, FsResult};

/// `FsError::op` of channel and launch errors.
const OP: &str = "elevate";

/// How [`spawn_helper`] starts the helper and how strictly both sides check each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Launch {
    /// The real thing: UAC (Windows) / `pkexec` (Linux), every check.
    Elevated,
    /// Tests only: a plain child process, no elevation and no image / root checks. The
    /// pid, handle / peer-credential, nonce and protocol checks stay.
    PlainForTests,
}

fn denied(msg: impl Into<String>) -> FsError {
    FsError::with_message(FsErrorKind::PermissionDenied, OP, None, msg)
}

#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
fn io_err(what: &str, e: io::Error) -> FsError {
    let mut fe = FsError::from_io(OP, None, &e);
    fe.message = format!("{what}: {e}");
    fe
}

/// A per-launch nonce is 32 lowercase hex digits (128 bits).
pub fn valid_nonce(nonce: &str) -> bool {
    nonce.len() == 32 && nonce.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The platform can start an elevated helper: Windows, or Linux with a setuid `pkexec`
/// in a system directory. `false` on macOS.
pub fn available() -> bool {
    #[cfg(windows)]
    {
        true
    }
    #[cfg(target_os = "linux")]
    {
        pkexec().is_some()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        false
    }
}

/// `pkexec` from a system directory (never `$PATH`), setuid root.
#[cfg(target_os = "linux")]
fn pkexec() -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    ["/usr/bin/pkexec", "/bin/pkexec", "/usr/local/bin/pkexec"]
        .iter()
        .map(PathBuf::from)
        .find(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.uid() == 0 && m.mode() & 0o4000 != 0))
}

// ---------------------------------------------------------------------------------------
// The stream

/// One end of the helper channel: `Read + Write + Send + Sync`. Clones share the channel,
/// so one thread can read while another writes.
#[derive(Debug)]
pub struct IpcStream {
    #[cfg(windows)]
    pipe: crate::sys::windows::elevate::Pipe,
    #[cfg(unix)]
    sock: std::os::unix::net::UnixStream,
}

impl IpcStream {
    pub fn try_clone(&self) -> io::Result<Self> {
        #[cfg(windows)]
        {
            Ok(IpcStream { pipe: self.pipe.clone() })
        }
        #[cfg(unix)]
        {
            Ok(IpcStream { sock: self.sock.try_clone()? })
        }
    }

    /// Break the channel: blocked and later reads (in every clone) see end of file, and the
    /// other side sees it too.
    pub fn shutdown(&self) {
        #[cfg(windows)]
        self.pipe.shutdown();
        #[cfg(unix)]
        {
            let _ = self.sock.shutdown(std::net::Shutdown::Both);
        }
    }

    /// A connected pair inside this process (tests of the protocol layers).
    #[doc(hidden)]
    pub fn pair_for_tests() -> io::Result<(IpcStream, IpcStream)> {
        #[cfg(windows)]
        {
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
            let name = format!(r"\\.\pipe\soyuz-elevate-pair-{}-{t:x}", std::process::id());
            let (server, client) = crate::sys::windows::elevate::create_pair(&name)?;
            let me = crate::sys::windows::elevate::open_parent(std::process::id(), false)?;
            let dup = me.duplicate_pipe(client.value())?;
            drop(client);
            Ok((IpcStream { pipe: server }, IpcStream { pipe: dup }))
        }
        #[cfg(unix)]
        {
            let (a, b) = std::os::unix::net::UnixStream::pair()?;
            Ok((IpcStream { sock: a }, IpcStream { sock: b }))
        }
    }
}

impl io::Read for IpcStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        #[cfg(windows)]
        {
            self.pipe.read(buf)
        }
        #[cfg(unix)]
        {
            self.sock.read(buf)
        }
    }
}

impl io::Write for IpcStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        #[cfg(windows)]
        {
            self.pipe.write(buf)
        }
        #[cfg(unix)]
        {
            self.sock.write(buf)
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------
// App side

/// The started helper as the app sees it (the launcher process; on Linux and in test
/// mode that is the helper itself).
#[derive(Debug)]
pub struct HelperProcess {
    child: Option<Child>,
    launch: Launch,
    #[cfg(windows)]
    client_end: Option<crate::sys::windows::elevate::Owned>,
    #[cfg(windows)]
    server: crate::sys::windows::elevate::Pipe,
}

impl HelperProcess {
    /// The launcher's exit code once it exited (`None` while it runs). On Windows the
    /// elevated launcher exits 0 after starting the helper and 1 when the prompt was
    /// declined; on Linux `pkexec` is the helper (126: dismissed, 127: not authorized).
    pub fn launcher_exit(&mut self) -> Option<i32> {
        let c = self.child.as_mut()?;
        match c.try_wait() {
            Ok(Some(st)) => Some(st.code().unwrap_or(-1)),
            Ok(None) => None,
            Err(_) => Some(-1),
        }
    }

    /// The launcher process is the helper itself (Linux, test mode): its exit, whatever
    /// the code, means the helper is gone.
    pub fn launcher_is_helper(&self) -> bool {
        !(cfg!(windows) && self.launch == Launch::Elevated)
    }

    /// Pid of the launcher process.
    pub fn launcher_pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    /// Check the helper that said hello as `helper_pid`, then drop the app's copy of the
    /// channel's far end. Any failure: do not use the channel.
    pub fn finish_handshake(&mut self, helper_pid: u32, launch: Launch) -> FsResult<()> {
        if launch != self.launch {
            return Err(denied("the helper was started in another mode"));
        }
        if helper_pid == std::process::id() || helper_pid == 0 {
            return Err(denied("the helper reported a bogus process id"));
        }
        if self.launcher_is_helper() && self.launcher_pid() != Some(helper_pid) {
            return Err(denied("the helper's process id is not the started process"));
        }
        #[cfg(windows)]
        {
            use crate::sys::windows::elevate as w;
            // The only instance was connected by this process (nobody slipped in first).
            match self.server.client_pid() {
                Ok(pid) if pid == std::process::id() => {}
                Ok(pid) => return Err(denied(format!("the helper pipe was connected by process {pid}"))),
                Err(e) => return Err(io_err("cannot check the helper pipe", e)),
            }
            if launch == Launch::Elevated {
                let own = w::own_image().map_err(|e| io_err("cannot read this program's path", e))?;
                let theirs = w::image_of_pid(helper_pid).map_err(|e| io_err("cannot read the helper's path", e))?;
                if !same_image(&own, &theirs) {
                    return Err(denied(format!("the helper runs another program ({})", theirs.display())));
                }
            }
            // Closing our copy: from now on the helper's exit is end of file here.
            self.client_end = None;
        }
        #[cfg(target_os = "linux")]
        if launch == Launch::Elevated {
            let status = std::fs::read_to_string(format!("/proc/{helper_pid}/status"))
                .map_err(|e| io_err("cannot read the helper's status", e))?;
            let (ppid, euid) = parse_status(&status);
            if ppid != Some(std::process::id()) {
                return Err(denied("the helper is not a child of this process"));
            }
            if euid != Some(0) {
                return Err(denied("the helper does not run as root"));
            }
        }
        Ok(())
    }

    /// Give up on this helper (declined, timed out, failed a check): close the app's end
    /// of everything and stop the launcher when it still runs.
    pub fn abandon(mut self) {
        #[cfg(windows)]
        {
            self.client_end = None;
            self.server.shutdown();
        }
        if let Some(c) = self.child.as_mut() {
            let _ = c.kill();
        }
    }
}

impl Drop for HelperProcess {
    fn drop(&mut self) {
        // Reap in the background: no zombie on unix, no blocking here.
        if let Some(mut c) = self.child.take() {
            let _ = std::thread::Builder::new().name("soyuz-elevate-reap".into()).spawn(move || {
                let _ = c.wait();
            });
        }
    }
}

/// `exe` started with `args` plus `--parent <pid> --nonce <nonce>` (and on Windows
/// `--ipc-handle <hex>`): elevated (`Launch::Elevated`) or as a plain child
/// (`Launch::PlainForTests`). Returns the app's end of the channel.
pub fn spawn_helper(
    exe: &Path,
    args: &[OsString],
    nonce: &str,
    launch: Launch,
) -> FsResult<(IpcStream, HelperProcess)> {
    if !valid_nonce(nonce) {
        return Err(FsError::with_message(FsErrorKind::InvalidName, OP, None, "bad nonce"));
    }
    let pid = std::process::id();
    let mut full: Vec<OsString> = args.to_vec();
    full.extend(["--parent".into(), pid.to_string().into(), "--nonce".into(), nonce.into()]);
    imp::spawn(exe, full, nonce, launch)
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::sys::windows::elevate as w;

    pub(super) fn spawn(
        exe: &Path,
        mut args: Vec<OsString>,
        nonce: &str,
        launch: Launch,
    ) -> FsResult<(IpcStream, HelperProcess)> {
        let name = format!(r"\\.\pipe\soyuz-elevate-{}-{nonce}", std::process::id());
        let (server, client) = w::create_pair(&name).map_err(|e| io_err("cannot create the helper pipe", e))?;
        args.extend(["--ipc-handle".into(), format!("{:x}", client.value()).into()]);
        let child = match launch {
            Launch::Elevated => {
                let strs: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
                crate::launch::spawn_elevated_child(exe, &strs)?
            }
            Launch::PlainForTests => {
                use std::os::windows::process::CommandExt;
                std::process::Command::new(exe)
                    .args(&args)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .creation_flags(0x0800_0000)
                    .spawn()
                    .map_err(|e| io_err("cannot start the helper", e))?
            }
        };
        let stream = IpcStream { pipe: server.clone() };
        Ok((stream, HelperProcess { child: Some(child), launch, client_end: Some(client), server }))
    }

    pub(super) fn attach(
        parent: u32,
        ipc_handle: Option<u64>,
        nonce: &str,
        launch: Launch,
    ) -> FsResult<(IpcStream, ParentLink)> {
        let value = ipc_handle.ok_or_else(|| denied("no channel handle was given"))?;
        let p = w::open_parent(parent, launch == Launch::Elevated)
            .map_err(|e| io_err("cannot open the parent process", e))?;
        let pipe = p.duplicate_pipe(value).map_err(|e| io_err("cannot take over the channel", e))?;
        let name = pipe.name().map_err(|e| io_err("the channel is not the helper pipe", e))?;
        let want = format!(r"\soyuz-elevate-{parent}-{nonce}");
        if !name.to_string_lossy().eq_ignore_ascii_case(&want) {
            return Err(denied("the channel is not this launch's pipe"));
        }
        match pipe.server_pid() {
            Ok(pid) if pid == parent => {}
            Ok(_) => return Err(denied("the channel belongs to another process")),
            Err(e) => return Err(io_err("cannot check the channel", e)),
        }
        if launch == Launch::Elevated {
            let own = w::own_image().map_err(|e| io_err("cannot read this program's path", e))?;
            let theirs = p.image().map_err(|e| io_err("cannot read the parent's path", e))?;
            if !same_image(&own, &theirs) {
                return Err(denied("the parent runs another program"));
            }
        }
        if !p.alive() {
            return Err(denied("the parent process has exited"));
        }
        let same_user = p.same_user();
        Ok((IpcStream { pipe }, ParentLink { parent_pid: parent, same_user, parent: p }))
    }

    pub(super) fn alive(l: &ParentLink) -> bool {
        l.parent.alive()
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use std::os::fd::{AsFd, OwnedFd};
    use std::process::{Command, Stdio};

    pub(super) fn spawn(
        exe: &Path,
        args: Vec<OsString>,
        _nonce: &str,
        launch: Launch,
    ) -> FsResult<(IpcStream, HelperProcess)> {
        use rustix::net::{AddressFamily, SocketFlags, SocketType, socketpair};
        let (ours, theirs) = socketpair(AddressFamily::UNIX, SocketType::STREAM, SocketFlags::CLOEXEC, None)
            .map_err(|e| io_err("cannot create the helper socket", e.into()))?;
        let mut cmd = match launch {
            Launch::Elevated => {
                let pk = pkexec().ok_or_else(|| {
                    FsError::with_message(FsErrorKind::Unsupported, OP, None, "pkexec (polkit) is not installed")
                })?;
                let mut c = Command::new(pk);
                c.arg(exe);
                c
            }
            Launch::PlainForTests => Command::new(exe),
        };
        let theirs_out: OwnedFd = theirs.try_clone().map_err(|e| io_err("cannot set up the helper socket", e))?;
        cmd.args(&args).stdin(Stdio::from(theirs)).stdout(Stdio::from(theirs_out)).stderr(Stdio::null());
        crate::sys::linux::elevate::new_session(&mut cmd);
        let child = cmd.spawn().map_err(|e| io_err("cannot start the helper", e))?;
        // `cmd` holds the parent's copies of the helper's end: close them now.
        drop(cmd);
        let sock = std::os::unix::net::UnixStream::from(ours);
        Ok((IpcStream { sock }, HelperProcess { child: Some(child), launch }))
    }

    pub(super) fn attach(
        parent: u32,
        _ipc_handle: Option<u64>,
        _nonce: &str,
        launch: Launch,
    ) -> FsResult<(IpcStream, ParentLink)> {
        use rustix::process::{getppid, getuid};
        let ppid = getppid().map(|p| p.as_raw_nonzero().get() as u32);
        if ppid != Some(parent) {
            return Err(denied("the given parent is not this process's parent"));
        }
        let stdin = std::io::stdin();
        let fd0 = stdin.as_fd();
        let st = rustix::fs::fstat(fd0).map_err(|e| io_err("cannot check the channel", e.into()))?;
        if rustix::fs::FileType::from_raw_mode(st.st_mode) != rustix::fs::FileType::Socket {
            return Err(denied("the channel is not a socket"));
        }
        let cred =
            rustix::net::sockopt::socket_peercred(fd0).map_err(|e| io_err("cannot check the channel", e.into()))?;
        if cred.pid.as_raw_nonzero().get() as u32 != parent {
            return Err(denied("the channel was not made by the parent"));
        }
        let peer_uid = cred.uid.as_raw();
        match launch {
            Launch::Elevated => {
                let want = std::env::var("PKEXEC_UID").ok().and_then(|s| s.parse::<u32>().ok());
                if want != Some(peer_uid) {
                    return Err(denied("the channel's user is not the user who asked for elevation"));
                }
                let theirs = std::fs::read_link(format!("/proc/{parent}/exe"))
                    .map_err(|e| io_err("cannot read the parent's program", e))?;
                let own =
                    std::fs::read_link("/proc/self/exe").map_err(|e| io_err("cannot read this program's path", e))?;
                if theirs != own {
                    return Err(denied("the parent runs another program"));
                }
            }
            Launch::PlainForTests => {
                if peer_uid != getuid().as_raw() {
                    return Err(denied("the channel belongs to another user"));
                }
            }
        }
        rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::TERM))
            .map_err(|e| io_err("cannot watch the parent", e.into()))?;
        // The parent may have died before the death signal was armed.
        if getppid().map(|p| p.as_raw_nonzero().get() as u32) != Some(parent) {
            return Err(denied("the parent process has exited"));
        }
        let own =
            rustix::io::fcntl_dupfd_cloexec(fd0, 3).map_err(|e| io_err("cannot take over the channel", e.into()))?;
        crate::sys::linux::elevate::null_stdio().map_err(|e| io_err("cannot detach the standard streams", e))?;
        let same_user = rustix::process::geteuid().as_raw() == peer_uid;
        Ok((
            IpcStream { sock: std::os::unix::net::UnixStream::from(own) },
            ParentLink { parent_pid: parent, same_user },
        ))
    }

    pub(super) fn alive(l: &ParentLink) -> bool {
        rustix::process::getppid().map(|p| p.as_raw_nonzero().get() as u32) == Some(l.parent_pid)
    }

    /// `(PPid, effective uid)` of a `/proc/<pid>/status` text.
    pub(super) fn parse_status(s: &str) -> (Option<u32>, Option<u32>) {
        let field = |name: &str| s.lines().find_map(|l| l.strip_prefix(name)).map(str::trim);
        let ppid = field("PPid:").and_then(|v| v.parse().ok());
        let euid = field("Uid:").and_then(|v| v.split_whitespace().nth(1)).and_then(|v| v.parse().ok());
        (ppid, euid)
    }
}

#[cfg(target_os = "linux")]
use imp::parse_status;

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    use super::*;

    fn unsupported() -> FsError {
        FsError::with_message(FsErrorKind::Unsupported, OP, None, "elevation is not supported on this platform")
    }

    pub(super) fn spawn(_: &Path, _: Vec<OsString>, _: &str, _: Launch) -> FsResult<(IpcStream, HelperProcess)> {
        Err(unsupported())
    }

    pub(super) fn attach(_: u32, _: Option<u64>, _: &str, _: Launch) -> FsResult<(IpcStream, ParentLink)> {
        Err(unsupported())
    }

    pub(super) fn alive(_: &ParentLink) -> bool {
        false
    }
}

/// Two image paths name the same program (case-insensitive on Windows, `\\?\` ignored).
#[cfg_attr(not(windows), allow(dead_code))]
fn same_image(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| crate::path::strip_verbatim(p).to_string_lossy().to_lowercase();
    norm(a) == norm(b)
}

// ---------------------------------------------------------------------------------------
// Helper side

/// The helper's hold on the app process.
#[derive(Debug)]
pub struct ParentLink {
    pub parent_pid: u32,
    /// The helper runs as the same account as the app (Windows admin-approval token;
    /// over-the-shoulder elevation by another administrator is `false`, so is Linux root).
    pub same_user: bool,
    #[cfg(windows)]
    parent: crate::sys::windows::elevate::Parent,
}

/// The helper's side: take over the channel the parent `parent` set up (`ipc_handle`:
/// Windows handle value; Linux uses stdin) and run every check of the module docs.
/// Any failure: exit without talking.
pub fn attach_to_parent(
    parent: u32,
    ipc_handle: Option<u64>,
    nonce: &str,
    launch: Launch,
) -> FsResult<(IpcStream, ParentLink)> {
    if !valid_nonce(nonce) {
        return Err(denied("bad nonce"));
    }
    if parent == 0 || parent == std::process::id() {
        return Err(denied("bogus parent process id"));
    }
    imp::attach(parent, ipc_handle, nonce, launch)
}

/// The parent still runs (Windows: its process handle is not signalled; Linux: it is
/// still our parent).
pub fn parent_alive(l: &ParentLink) -> bool {
    imp::alive(l)
}

/// Process `pid` still runs (not exited; on Linux also not a zombie). Tests.
#[doc(hidden)]
pub fn process_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        crate::sys::windows::elevate::pid_alive(pid)
    }
    #[cfg(unix)]
    {
        match std::fs::read_to_string(format!("/proc/{pid}/status")) {
            Ok(s) => !s.lines().any(|l| l.starts_with("State:") && l.contains('Z')),
            Err(_) => false,
        }
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = pid;
        false
    }
}

/// SID string of this process's user (Windows; `None` elsewhere): the helper checks that
/// a recycle bin it is asked to touch is this user's.
pub fn user_sid() -> Option<String> {
    #[cfg(windows)]
    {
        crate::sys::windows::security::current_user_sid().ok()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    const NONCE: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn nonce_format() {
        assert!(valid_nonce(NONCE));
        assert!(!valid_nonce("0123456789ABCDEF0123456789abcdef"));
        assert!(!valid_nonce("0123"));
        assert!(!valid_nonce(&format!("{NONCE}0")));
        assert!(!valid_nonce("0123456789abcdef0123456789abcdeg"));
    }

    #[test]
    fn bogus_parents_are_refused() {
        assert!(attach_to_parent(std::process::id(), Some(4), NONCE, Launch::PlainForTests).is_err());
        assert!(attach_to_parent(0, Some(4), NONCE, Launch::PlainForTests).is_err());
        assert!(attach_to_parent(1234, Some(4), "nope", Launch::PlainForTests).is_err());
        assert!(spawn_helper(Path::new("x"), &[], "nope", Launch::PlainForTests).is_err());
    }

    #[test]
    fn pair_streams_talk() {
        let (mut a, mut b) = IpcStream::pair_for_tests().unwrap();
        a.write_all(b"ping").unwrap();
        let mut buf = [0u8; 4];
        b.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"ping");
        let mut b2 = b.try_clone().unwrap();
        let t = std::thread::spawn(move || {
            let mut x = [0u8; 1];
            b2.read(&mut x).unwrap()
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        a.shutdown();
        assert_eq!(t.join().unwrap(), 0, "shutdown ends a blocked read");
    }

    #[test]
    fn image_comparison() {
        assert!(same_image(Path::new(r"C:\A\soyuz.exe"), Path::new(r"C:\A\soyuz.exe")));
        #[cfg(windows)]
        assert!(same_image(Path::new(r"\\?\C:\A\Soyuz.EXE"), Path::new(r"c:\a\soyuz.exe")));
        assert!(!same_image(Path::new(r"C:\A\soyuz.exe"), Path::new(r"C:\B\soyuz.exe")));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn proc_status_parsing() {
        let s = "Name:\tsoyuz\nPPid:\t4242\nUid:\t1000\t0\t0\t0\nGid:\t1000\t1000\t1000\t1000\n";
        assert_eq!(parse_status(s), (Some(4242), Some(0)));
        assert_eq!(parse_status("Name: x\n"), (None, None));
    }

    /// A plain child duplicates the handle / takes the socket and passes every check;
    /// the app side then sees its pid and end of file when it exits. The child is this
    /// test binary itself, re-run on the `child_side` test below.
    #[test]
    fn plain_launch_handshake() {
        let exe = std::env::current_exe().unwrap();
        // libtest refuses unknown options; after `--` the appended helper arguments are
        // mere name filters that match no test.
        let args: Vec<OsString> =
            ["--exact", "--nocapture", "--ignored", "--test-threads", "1", "elevate::tests::child_side", "--"]
                .iter()
                .map(OsString::from)
                .collect();
        let (s, mut proc) = spawn_helper(&exe, &args, NONCE, Launch::PlainForTests).unwrap();
        let pid = proc.launcher_pid().unwrap();
        // Read on a thread: until the handshake the app's own copy of the far end keeps
        // the channel open (Windows), so a child that died early would block a read here.
        let mut r = s.try_clone().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // Linux: the child's test harness prints to stdout (the socket) until the
            // child detaches it, so look for the marker first.
            let mut seen = Vec::new();
            while !seen.ends_with(b"SOYZ") {
                let mut b = [0u8; 1];
                if r.read(&mut b).unwrap_or(0) == 0 {
                    let _ = tx.send(None);
                    return;
                }
                seen.push(b[0]);
            }
            let mut buf = [0u8; 8];
            let got = r.read_exact(&mut buf).ok().map(|()| u64::from_le_bytes(buf));
            let _ = tx.send(got);
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let reported = loop {
            match rx.recv_timeout(std::time::Duration::from_millis(100)) {
                Ok(v) => break v,
                Err(_) => {
                    if let Some(code) = proc.launcher_exit() {
                        panic!("the child exited early ({code})");
                    }
                    assert!(std::time::Instant::now() < deadline, "the child never answered");
                }
            }
        };
        assert_eq!(reported, Some(u64::from(pid)), "the child reports its pid");
        assert!(proc.finish_handshake(pid + 1, Launch::PlainForTests).is_err(), "another pid");
        assert!(proc.finish_handshake(pid, Launch::Elevated).is_err(), "mode mismatch");
        proc.finish_handshake(pid, Launch::PlainForTests).unwrap();
        let mut s = s;
        s.write_all(b"x").unwrap();
        let mut rest = Vec::new();
        s.read_to_end(&mut rest).unwrap();
        assert_eq!(rest, b"ok", "and end of file once the child exits");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while proc.launcher_exit().is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(proc.launcher_exit(), Some(0));
    }

    /// The helper side of `plain_launch_handshake` (ignored unless started by it).
    #[test]
    #[ignore = "child process of plain_launch_handshake"]
    fn child_side() {
        let args: Vec<String> = std::env::args().collect();
        let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
        let Some(parent) = get("--parent").and_then(|p| p.parse::<u32>().ok()) else { return };
        let nonce = get("--nonce").unwrap();
        let handle = get("--ipc-handle").and_then(|h| u64::from_str_radix(&h, 16).ok());
        // A wrong nonce or parent is refused before the real attach. (The nonce names the
        // pipe on Windows; on Linux the channel is the inherited socket and the nonce is
        // checked by the helper's hello instead, so a wrong one passes `attach` there.)
        #[cfg(windows)]
        assert!(attach_to_parent(parent, handle, "ffffffffffffffffffffffffffffffff", Launch::PlainForTests).is_err());
        assert!(attach_to_parent(parent.wrapping_add(1), handle, &nonce, Launch::PlainForTests).is_err());
        let (mut s, link) = attach_to_parent(parent, handle, &nonce, Launch::PlainForTests).unwrap();
        assert!(parent_alive(&link));
        assert!(link.same_user);
        s.write_all(b"SOYZ").unwrap();
        s.write_all(&u64::from(std::process::id()).to_le_bytes()).unwrap();
        let mut b = [0u8; 1];
        s.read_exact(&mut b).unwrap();
        s.write_all(b"ok").unwrap();
    }
}
