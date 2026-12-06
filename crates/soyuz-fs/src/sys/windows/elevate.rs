//! The elevated helper's private channel on Windows (kernel32 / advapi32 only).
//!
//! The app creates a single-instance named pipe (`FILE_FLAG_FIRST_PIPE_INSTANCE`, one
//! instance, remote clients rejected, DACL: the user and SYSTEM) and at once opens its
//! client end itself, so nobody else can ever connect to the name. The helper gets that
//! client end by duplicating the handle out of the app (`DuplicateHandle`), then checks
//! the pipe's server process, the pipe name (it carries the per-launch nonce) and the
//! parent's image. See `crate::elevate` for the whole protocol.

use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::Foundation::{
    CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_IO_PENDING,
    ERROR_NO_DATA, ERROR_OPERATION_ABORTED, ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED, GENERIC_READ,
    GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LUID, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::{
    AdjustTokenPrivileges, GetTokenInformation, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
    SECURITY_ATTRIBUTES, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_NAME_INFO, FILE_TYPE_PIPE, FileNameInfo,
    GetFileInformationByHandleEx, GetFileType, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId, GetNamedPipeServerProcessId,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_DUP_HANDLE, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW, WaitForSingleObject,
};

use super::security::{Sddl, current_user_sid, sid_string};
use super::wide_str;

const BUF: u32 = 64 * 1024;

fn last() -> io::Error {
    io::Error::last_os_error()
}

/// An owned kernel handle usable from any thread.
#[derive(Debug)]
pub(crate) struct Owned(HANDLE);

// SAFETY: a kernel handle is an index into the process handle table; every call made on
// it here is thread-safe (overlapped I/O uses one OVERLAPPED + event per operation).
unsafe impl Send for Owned {}
// SAFETY: as above; `&Owned` only hands the raw value to thread-safe Win32 calls.
unsafe impl Sync for Owned {}

impl Owned {
    fn new(h: HANDLE) -> io::Result<Owned> {
        if h.is_null() || h == INVALID_HANDLE_VALUE { Err(last()) } else { Ok(Owned(h)) }
    }

    /// The handle value as the command line carries it.
    pub(crate) fn value(&self) -> u64 {
        self.0 as usize as u64
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: we own the handle and close it exactly once.
        unsafe { CloseHandle(self.0) };
    }
}

fn event() -> io::Result<Owned> {
    // SAFETY: plain call; manual-reset, unsignalled, unnamed.
    Owned::new(unsafe { CreateEventW(null(), 1, 0, null()) })
}

/// Run one overlapped operation to completion.
fn overlapped(h: HANDLE, start: impl FnOnce(*mut OVERLAPPED) -> i32) -> io::Result<u32> {
    let ev = event()?;
    // SAFETY: OVERLAPPED is plain data; all-zero is its documented initial state.
    let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
    ov.hEvent = ev.0;
    if start(&mut ov) == 0 {
        // SAFETY: trivially safe.
        let err = unsafe { GetLastError() };
        if err != ERROR_IO_PENDING {
            return Err(io::Error::from_raw_os_error(err as i32));
        }
    }
    let mut n = 0u32;
    // SAFETY: `ov` and the caller's buffer outlive the wait (bWait = TRUE).
    if unsafe { GetOverlappedResult(h, &ov, &mut n, 1) } == 0 {
        return Err(last());
    }
    Ok(n)
}

fn is_disconnect(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error().map(|c| c as u32),
        Some(ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED | ERROR_OPERATION_ABORTED)
    )
}

/// One end of the connected pipe. Clones share the handle (one thread reads while
/// another writes).
#[derive(Clone, Debug)]
pub(crate) struct Pipe {
    h: Arc<Owned>,
    server: bool,
    closed: Arc<AtomicBool>,
}

impl Pipe {
    pub(crate) fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        if self.closed.load(Ordering::SeqCst) {
            return Ok(0);
        }
        let h = self.h.0;
        let len = buf.len().min(u32::MAX as usize) as u32;
        let ptr = buf.as_mut_ptr();
        // SAFETY: `ptr` / `len` describe `buf`, borrowed until the operation completes.
        match overlapped(h, |ov| unsafe { ReadFile(h, ptr, len, null_mut(), ov) }) {
            Ok(n) => Ok(n as usize),
            Err(e) if is_disconnect(&e) => Ok(0),
            Err(e) => Err(e),
        }
    }

    pub(crate) fn write(&self, buf: &[u8]) -> io::Result<usize> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(io::Error::from(io::ErrorKind::BrokenPipe));
        }
        let h = self.h.0;
        let len = buf.len().min(u32::MAX as usize) as u32;
        let ptr = buf.as_ptr();
        // SAFETY: as in `read`.
        match overlapped(h, |ov| unsafe { WriteFile(h, ptr, len, null_mut(), ov) }) {
            Ok(n) => Ok(n as usize),
            Err(e) if is_disconnect(&e) => Err(io::Error::new(io::ErrorKind::BrokenPipe, e)),
            Err(e) => Err(e),
        }
    }

    /// Break the connection: blocked and later reads see end of file. The server end
    /// disconnects the pipe (the peer sees it too); the client end cancels its I/O.
    pub(crate) fn shutdown(&self) {
        self.closed.store(true, Ordering::SeqCst);
        // SAFETY: valid handle; both calls only affect this pipe.
        unsafe {
            if self.server {
                DisconnectNamedPipe(self.h.0);
            }
            CancelIoEx(self.h.0, null());
        }
    }

    /// Process id of the server end.
    pub(crate) fn server_pid(&self) -> io::Result<u32> {
        let mut pid = 0u32;
        // SAFETY: valid pipe handle and out pointer.
        if unsafe { GetNamedPipeServerProcessId(self.h.0, &mut pid) } == 0 {
            return Err(last());
        }
        Ok(pid)
    }

    /// Process id of the process that opened the client end.
    pub(crate) fn client_pid(&self) -> io::Result<u32> {
        let mut pid = 0u32;
        // SAFETY: valid pipe handle and out pointer.
        if unsafe { GetNamedPipeClientProcessId(self.h.0, &mut pid) } == 0 {
            return Err(last());
        }
        Ok(pid)
    }

    /// The pipe's name without the device part (`\soyuz-elevate-…`); fails for anything
    /// that is not a pipe.
    pub(crate) fn name(&self) -> io::Result<OsString> {
        // SAFETY: valid handle.
        if unsafe { GetFileType(self.h.0) } != FILE_TYPE_PIPE {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "the handle is not a pipe"));
        }
        // u32 storage keeps FILE_NAME_INFO aligned; room for a long name.
        let mut buf = vec![0u32; 1 + 1024];
        let size = (buf.len() * 4) as u32;
        // SAFETY: `buf` holds `size` writable bytes.
        if unsafe { GetFileInformationByHandleEx(self.h.0, FileNameInfo, buf.as_mut_ptr().cast(), size) } == 0 {
            return Err(last());
        }
        // SAFETY: the call filled a FILE_NAME_INFO at the start of `buf`.
        let len_bytes = unsafe { (*(buf.as_ptr() as *const FILE_NAME_INFO)).FileNameLength } as usize;
        let max = (size as usize - 4) / 2;
        let n = (len_bytes / 2).min(max);
        // SAFETY: `FileName` starts right after the length field; `n` units are inside `buf`.
        let units = unsafe {
            let base = (buf.as_ptr() as *const u8).add(std::mem::offset_of!(FILE_NAME_INFO, FileName)) as *const u16;
            std::slice::from_raw_parts(base, n)
        };
        Ok(OsString::from_wide(units))
    }
}

/// Create the pipe `name` as its only instance and connect its client end in this
/// process: `(server end, client end)`. Both are overlapped and not inheritable.
pub(crate) fn create_pair(name: &str) -> io::Result<(Pipe, Owned)> {
    let sid = current_user_sid()?;
    let sd = Sddl::new(&format!("D:P(A;;GA;;;{sid})(A;;GA;;;SY)"))?;
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.ptr(),
        bInheritHandle: 0,
    };
    let w = wide_str(name);
    // SAFETY: valid NUL-terminated name, flags and security attributes alive for the call.
    let server = Owned::new(unsafe {
        CreateNamedPipeW(
            w.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            BUF,
            BUF,
            0,
            &sa,
        )
    })?;
    // SAFETY: valid name; no security attributes (not inheritable) or template.
    let client = Owned::new(unsafe {
        CreateFileW(
            w.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            null_mut(),
        )
    })?;
    let raw = server.0;
    // SAFETY: server handle opened for overlapped I/O; the client is already connected.
    match overlapped(raw, |ov| unsafe { ConnectNamedPipe(raw, ov) }) {
        Ok(_) => {}
        Err(e) if e.raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32) => {}
        Err(e) => return Err(e),
    }
    Ok((Pipe { h: Arc::new(server), server: true, closed: Arc::new(AtomicBool::new(false)) }, client))
}

/// Full Win32 image path of a process handle.
fn image_of(h: HANDLE) -> io::Result<PathBuf> {
    let mut buf = vec![0u16; 32_768];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` holds `len` units; `h` has PROCESS_QUERY_LIMITED_INFORMATION.
    if unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) } == 0 {
        return Err(last());
    }
    buf.truncate(len as usize);
    Ok(PathBuf::from(OsString::from_wide(&buf)))
}

/// Image path of this process.
pub(crate) fn own_image() -> io::Result<PathBuf> {
    // SAFETY: pseudo-handle of the current process.
    image_of(unsafe { GetCurrentProcess() })
}

/// Image path of process `pid` (`PROCESS_QUERY_LIMITED_INFORMATION` only).
pub(crate) fn image_of_pid(pid: u32) -> io::Result<PathBuf> {
    // SAFETY: plain call.
    let h = Owned::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })?;
    image_of(h.0)
}

/// Process `pid` exists and has not exited.
pub(crate) fn pid_alive(pid: u32) -> bool {
    // SAFETY: plain call.
    let Ok(h) = Owned::new(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) }) else { return false };
    // SAFETY: valid handle with SYNCHRONIZE; zero timeout.
    unsafe { WaitForSingleObject(h.0, 0) == WAIT_TIMEOUT }
}

/// SID string of the user of a process token.
fn token_user_sid(process: HANDLE) -> io::Result<String> {
    let mut token: HANDLE = null_mut();
    // SAFETY: valid process handle and out pointer.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return Err(last());
    }
    let token = Owned::new(token)?;
    let mut len = 0u32;
    // SAFETY: size query with a null buffer.
    unsafe { GetTokenInformation(token.0, TokenUser, null_mut(), 0, &mut len) };
    if len == 0 {
        return Err(last());
    }
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: `buf` holds at least `len` bytes.
    if unsafe { GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), len, &mut len) } == 0 {
        return Err(last());
    }
    // SAFETY: the call filled a TOKEN_USER at the start of `buf`; its SID points inside it.
    let sid = unsafe { (*(buf.as_ptr() as *const TOKEN_USER)).User.Sid };
    sid_string(sid)
}

/// Turn `SeDebugPrivilege` on or off for this process (it must hold the privilege).
fn set_debug_privilege(on: bool) -> io::Result<()> {
    let mut token: HANDLE = null_mut();
    // SAFETY: pseudo-handle and out pointer.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token) } == 0 {
        return Err(last());
    }
    let token = Owned::new(token)?;
    let name = wide_str("SeDebugPrivilege");
    let mut luid = LUID { LowPart: 0, HighPart: 0 };
    // SAFETY: NUL-terminated name and out pointer.
    if unsafe { LookupPrivilegeValueW(null(), name.as_ptr(), &mut luid) } == 0 {
        return Err(last());
    }
    let tp = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: if on { SE_PRIVILEGE_ENABLED } else { 0 } }],
    };
    // SAFETY: valid token and a one-entry TOKEN_PRIVILEGES.
    if unsafe { AdjustTokenPrivileges(token.0, 0, &tp, 0, null_mut(), null_mut()) } == 0 {
        return Err(last());
    }
    // AdjustTokenPrivileges succeeds with ERROR_NOT_ALL_ASSIGNED when the privilege is missing.
    // SAFETY: trivially safe.
    let code = unsafe { GetLastError() };
    if code != 0 { Err(io::Error::from_raw_os_error(code as i32)) } else { Ok(()) }
}

/// The app process as the helper holds it: for duplicating the channel, waiting on its
/// exit and reading its image and user.
#[derive(Debug)]
pub(crate) struct Parent(Owned);

/// Open the app process `pid`. `debug`: when access is denied (an administrator of
/// another account approved the prompt), retry once with `SeDebugPrivilege` enabled for
/// that call only.
pub(crate) fn open_parent(pid: u32, debug: bool) -> io::Result<Parent> {
    let access = PROCESS_DUP_HANDLE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
    // SAFETY: plain call.
    let h = unsafe { OpenProcess(access, 0, pid) };
    if !h.is_null() {
        return Ok(Parent(Owned(h)));
    }
    let e = last();
    if !debug || e.raw_os_error() != Some(ERROR_ACCESS_DENIED as i32) {
        return Err(e);
    }
    set_debug_privilege(true)?;
    // SAFETY: plain call.
    let h = unsafe { OpenProcess(access, 0, pid) };
    let res = Owned::new(h).map(Parent);
    let _ = set_debug_privilege(false);
    res
}

impl Parent {
    /// Duplicate handle `value` of the parent into this process as the client pipe end.
    pub(crate) fn duplicate_pipe(&self, value: u64) -> io::Result<Pipe> {
        let mut out: HANDLE = null_mut();
        // SAFETY: valid source process handle with PROCESS_DUP_HANDLE; the source value is
        // only interpreted inside that process's table; out pointer is valid.
        let ok = unsafe {
            DuplicateHandle(
                self.0.0,
                value as usize as HANDLE,
                GetCurrentProcess(),
                &mut out,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            )
        };
        if ok == 0 {
            return Err(last());
        }
        Ok(Pipe { h: Arc::new(Owned::new(out)?), server: false, closed: Arc::new(AtomicBool::new(false)) })
    }

    pub(crate) fn image(&self) -> io::Result<PathBuf> {
        image_of(self.0.0)
    }

    pub(crate) fn alive(&self) -> bool {
        // SAFETY: valid handle with SYNCHRONIZE; zero timeout.
        unsafe { WaitForSingleObject(self.0.0, 0) == WAIT_TIMEOUT }
    }

    /// The parent's token user is this process's user. Unreadable → `false`.
    pub(crate) fn same_user(&self) -> bool {
        // SAFETY: pseudo-handle of the current process.
        let me = token_user_sid(unsafe { GetCurrentProcess() });
        let them = token_user_sid(self.0.0);
        matches!((me, them), (Ok(a), Ok(b)) if a == b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique(tag: &str) -> String {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        format!(r"\\.\pipe\soyuz-elevate-test-{tag}-{}-{t:x}", std::process::id())
    }

    #[test]
    fn the_name_cannot_be_connected_twice() {
        let name = unique("second");
        let (server, _client) = create_pair(&name).unwrap();
        let w = wide_str(&name);
        // SAFETY: valid name.
        let h = unsafe {
            CreateFileW(
                w.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                null_mut(),
            )
        };
        assert_eq!(h, INVALID_HANDLE_VALUE, "a second client must not connect");
        assert!(create_pair(&name).is_err(), "a second first instance is refused");
        assert_eq!(server.client_pid().unwrap(), std::process::id());
        assert_eq!(server.server_pid().unwrap(), std::process::id());
    }

    #[test]
    fn duplicated_end_reports_server_and_name() {
        let name = unique("dup");
        let (server, client) = create_pair(&name).unwrap();
        let me = open_parent(std::process::id(), false).unwrap();
        let dup = me.duplicate_pipe(client.value()).unwrap();
        drop(client);
        assert_eq!(dup.server_pid().unwrap(), std::process::id());
        let got = dup.name().unwrap().to_string_lossy().to_ascii_lowercase();
        assert!(got.ends_with(&name[r"\\.\pipe".len()..].to_ascii_lowercase()), "{got}");
        assert!(me.alive());
        assert!(me.same_user());
        dup.write(b"hi").unwrap();
        let mut b = [0u8; 2];
        assert_eq!(server.read(&mut b).unwrap(), 2);
        assert_eq!(&b, b"hi");
        drop(dup);
        assert_eq!(server.read(&mut b).unwrap(), 0, "end of file once every client handle is closed");
    }

    #[test]
    fn a_file_handle_is_not_a_pipe() {
        let d = tempfile::tempdir().unwrap();
        let f = std::fs::File::create(d.path().join("x")).unwrap();
        use std::os::windows::io::AsRawHandle;
        let me = open_parent(std::process::id(), false).unwrap();
        let p = me.duplicate_pipe(f.as_raw_handle() as usize as u64).unwrap();
        assert!(p.name().is_err());
    }

    #[test]
    fn own_image_matches() {
        let a = own_image().unwrap();
        let b = image_of_pid(std::process::id()).unwrap();
        assert_eq!(a, b);
    }
}
