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
//! API skeleton (orchestrator stub): bodies are filled by the implementation package.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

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
    pub fn from_path(p: &std::path::Path) -> Self {
        WirePath::Utf8(p.to_string_lossy().into_owned())
    }
    pub fn to_path(&self) -> PathBuf {
        match self {
            WirePath::Utf8(s) => PathBuf::from(s),
            WirePath::Wide(w) => PathBuf::from(String::from_utf16_lossy(w)),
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

impl FromOk for () {
    fn from_ok(_: OpOk) -> FsResult<Self> {
        Ok(())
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

/// The app side: one per process, shared by every job.
#[derive(Debug)]
pub struct Client {
    cfg: std::sync::Mutex<ClientConfig>,
}

impl Client {
    pub fn new(cfg: ClientConfig) -> Arc<Client> {
        Arc::new(Client { cfg: std::sync::Mutex::new(cfg) })
    }
    pub fn set_idle(&self, idle: Duration) {
        if let Ok(mut c) = self.cfg.lock() {
            c.idle = idle;
        }
    }
    /// Stop the helper now (app exit).
    pub fn shutdown(&self) {}
}

impl Elevator for Client {
    fn available(&self) -> bool {
        false
    }
    fn run(&self, _op: &ElevatedOp, _ctl: &OpControl, _progress: &mut dyn FnMut(ByteProgress)) -> FsResult<OpOk> {
        Err(FsError::unsupported(OP_ELEVATE, None))
    }
}

/// First line of `main`: when started as `--elevated-helper`, run the helper and return
/// its exit code; otherwise `None` and the app starts normally.
pub fn helper_main() -> Option<i32> {
    None
}
