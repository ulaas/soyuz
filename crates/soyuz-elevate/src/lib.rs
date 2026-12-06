//! The on-demand elevated helper behind a job error prompt's "Retry as administrator".
//!
//! When an item fails with access denied, the jobs engine sends that one item to a helper
//! process: Soyuz's own executable started elevated (one UAC prompt on Windows, polkit's
//! `pkexec` on Linux) with `--elevated-helper`. The helper talks to the app over a
//! private channel tied to the parent process (a pre-connected pipe handle on Windows,
//! a socket pair on Linux), checks who is on the other side, validates every request and
//! runs only the typed operations of [`ElevatedOp`]: no commands, no links. It quits when
//! the app quits or after it sits idle.
//!
//! Modules: [`proto`] (messages), [`wire`] (framing), [`validate`] (request checks),
//! [`exec`] (the in-process executor), [`server`] (the helper process) and the app-side
//! [`Client`]. The channel and launch primitives live in `soyuz_fs::elevate`.

use std::path::PathBuf;
use std::time::Duration;

mod client;
pub mod exec;
pub mod proto;
pub mod server;
pub mod validate;
pub mod wire;

pub use client::{Client, not_granted, transport};
pub use server::{helper_main, helper_main_test};

use serde::{Deserialize, Serialize};
use soyuz_core::{Attributes, ByteProgress, FsError, FsResult, OpControl};
use soyuz_fs::copy::{CopyOptions, CopyOutcome};
use soyuz_fs::{DeleteOptions, MoveOptions, TimesSet, TrashItem};

#[doc(hidden)]
pub use soyuz_fs::copy::CopyMethod;

/// `FsError::op` of errors that come from the elevation itself (not granted, the helper
/// went away, a refused request).
pub const OP_ELEVATE: &str = "elevate";

/// A path on the wire, exact for names that are not valid Unicode.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WirePath {
    Utf8(String),
    /// Windows: UTF-16 that is not valid Unicode (lone surrogates).
    Wide(Vec<u16>),
    /// Unix: bytes that are not UTF-8.
    Bytes(Vec<u8>),
}

impl WirePath {
    /// Exact: valid Unicode as `Utf8`, other names as `Wide` (Windows) / `Bytes` (unix).
    pub fn from_path(p: &std::path::Path) -> Self {
        if let Some(s) = p.to_str() {
            return WirePath::Utf8(s.to_string());
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            WirePath::Wide(p.as_os_str().encode_wide().collect())
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            WirePath::Bytes(p.as_os_str().as_bytes().to_vec())
        }
        #[cfg(not(any(windows, unix)))]
        {
            WirePath::Utf8(p.to_string_lossy().into_owned())
        }
    }

    /// The native path: exact for this platform's own form, lossy for the other's (the
    /// helper refuses the other platform's form instead: [`validate::native`]).
    pub fn to_path(&self) -> PathBuf {
        match self {
            WirePath::Utf8(s) => PathBuf::from(s),
            #[cfg(windows)]
            WirePath::Wide(w) => {
                use std::os::windows::ffi::OsStringExt;
                PathBuf::from(std::ffi::OsString::from_wide(w))
            }
            #[cfg(unix)]
            WirePath::Bytes(b) => {
                use std::os::unix::ffi::OsStrExt;
                PathBuf::from(std::ffi::OsStr::from_bytes(b))
            }
            #[allow(unreachable_patterns)]
            WirePath::Wide(w) => PathBuf::from(String::from_utf16_lossy(w)),
            #[allow(unreachable_patterns)]
            WirePath::Bytes(b) => PathBuf::from(String::from_utf8_lossy(b).into_owned()),
        }
    }
}

/// The only things the helper does.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ElevatedOp {
    CopyFile {
        src: WirePath,
        dst: WirePath,
        opts: CopyOptions,
    },
    CreateDir {
        path: WirePath,
        all: bool,
    },
    CreateFile {
        path: WirePath,
        exclusive: bool,
    },
    Move {
        from: WirePath,
        to: WirePath,
        opts: MoveOptions,
    },
    Rename {
        from: WirePath,
        to: WirePath,
        replace: bool,
    },
    RenameCaseOnly {
        path: WirePath,
        new_name: String,
    },
    DeleteFile {
        path: WirePath,
        opts: DeleteOptions,
    },
    DeleteEmptyDir {
        path: WirePath,
    },
    DeleteLink {
        path: WirePath,
    },
    RemoveTree {
        path: WirePath,
        opts: DeleteOptions,
    },
    Trash {
        path: WirePath,
    },
    TrashRestore {
        item: TrashItem,
        to: Option<WirePath>,
    },
    TrashPurge {
        item: TrashItem,
    },
    SetMeta {
        path: WirePath,
        clear: Attributes,
        set: Attributes,
        times: Option<TimesSet>,
        mode: Option<u32>,
    },
    /// The identity stamp undo compares (`UndoStamp`), read where the user can't.
    Identity {
        path: WirePath,
    },
}

/// What an [`ElevatedOp`] returned.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum OpOk {
    Unit,
    Copied(CopyOutcome),
    Moved(MoveFastWire),
    Trashed(TrashItem),
    Restored(PathBuf),
    Identity { dev: u64, id: String, size: Option<u64>, modified_ns: Option<u64>, created_ns: Option<u64> },
}

/// `soyuz_fs::mv::MoveFast` on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MoveFastWire {
    Renamed,
    NeedsCopy,
}

/// Turn a helper's answer into the value the unelevated call site would have returned.
pub trait FromOk: Sized {
    fn from_ok(ok: OpOk) -> FsResult<Self>;
}

/// The helper answered with the wrong kind of value.
fn unexpected(ok: &OpOk) -> FsError {
    FsError::with_message(
        soyuz_core::FsErrorKind::Io,
        OP_ELEVATE,
        None,
        format!("unexpected answer from the elevated helper ({ok:?})"),
    )
}

impl FromOk for () {
    fn from_ok(_: OpOk) -> FsResult<Self> {
        Ok(())
    }
}

impl FromOk for OpOk {
    fn from_ok(ok: OpOk) -> FsResult<Self> {
        Ok(ok)
    }
}

impl FromOk for CopyOutcome {
    fn from_ok(ok: OpOk) -> FsResult<Self> {
        match ok {
            OpOk::Copied(c) => Ok(c),
            other => Err(unexpected(&other)),
        }
    }
}

impl FromOk for soyuz_fs::MoveFast {
    fn from_ok(ok: OpOk) -> FsResult<Self> {
        match ok {
            OpOk::Moved(MoveFastWire::Renamed) => Ok(soyuz_fs::MoveFast::Renamed),
            OpOk::Moved(MoveFastWire::NeedsCopy) => Ok(soyuz_fs::MoveFast::NeedsCopy),
            other => Err(unexpected(&other)),
        }
    }
}

impl FromOk for TrashItem {
    fn from_ok(ok: OpOk) -> FsResult<Self> {
        match ok {
            OpOk::Trashed(t) => Ok(t),
            other => Err(unexpected(&other)),
        }
    }
}

impl FromOk for PathBuf {
    fn from_ok(ok: OpOk) -> FsResult<Self> {
        match ok {
            OpOk::Restored(p) => Ok(p),
            other => Err(unexpected(&other)),
        }
    }
}

/// Runs operations elevated. The jobs engine holds one (`EngineConfig::elevator`).
pub trait Elevator: Send + Sync + std::fmt::Debug {
    /// The platform can elevate (Windows, Linux with pkexec) and this process is not
    /// elevated already.
    fn available(&self) -> bool;
    /// Run `op` in the helper (starting it first, which may wait on the OS prompt).
    /// Blocking; honours `ctl` (cancel / pause) and reports bytes through `progress`.
    fn run(&self, op: &ElevatedOp, ctl: &OpControl, progress: &mut dyn FnMut(ByteProgress)) -> FsResult<OpOk>;
}

/// How the client starts its helper.
#[derive(Clone, Debug)]
pub struct ClientConfig {
    /// The executable to start (`std::env::current_exe()`).
    pub exe: PathBuf,
    /// Quit the helper after this long with nothing to do.
    pub idle: Duration,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_paths_are_exact() {
        let p = std::path::Path::new("plain/name.txt");
        assert_eq!(WirePath::from_path(p), WirePath::Utf8("plain/name.txt".into()));
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStringExt;
            let lone: Vec<u16> = vec![u16::from(b'a'), 0xd800, u16::from(b'b')];
            let p = PathBuf::from(std::ffi::OsString::from_wide(&lone));
            let w = WirePath::from_path(&p);
            assert_eq!(w, WirePath::Wide(lone));
            assert_eq!(w.to_path(), p);
            let json = serde_json::to_string(&w).unwrap();
            assert_eq!(serde_json::from_str::<WirePath>(&json).unwrap().to_path(), p);
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let p = PathBuf::from(std::ffi::OsStr::from_bytes(b"a\xffb"));
            let w = WirePath::from_path(&p);
            assert_eq!(w, WirePath::Bytes(b"a\xffb".to_vec()));
            assert_eq!(w.to_path(), p);
        }
    }

    #[test]
    fn answers_convert_to_call_site_values() {
        assert!(<() as FromOk>::from_ok(OpOk::Unit).is_ok());
        assert_eq!(
            soyuz_fs::MoveFast::from_ok(OpOk::Moved(MoveFastWire::NeedsCopy)).unwrap(),
            soyuz_fs::MoveFast::NeedsCopy
        );
        assert_eq!(PathBuf::from_ok(OpOk::Restored(PathBuf::from("x"))).unwrap(), PathBuf::from("x"));
        let e = CopyOutcome::from_ok(OpOk::Unit).unwrap_err();
        assert_eq!(e.op, OP_ELEVATE);
        assert!(TrashItem::from_ok(OpOk::Unit).is_err());
    }
}
