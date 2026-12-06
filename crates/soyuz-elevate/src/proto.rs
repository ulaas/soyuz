//! The messages between the app and the helper (JSON frames, see [`crate::wire`]).

use serde::{Deserialize, Serialize};
use soyuz_core::FsError;

use crate::{ElevatedOp, OpOk};

/// Protocol version; both sides must agree exactly.
pub const PROTO: u32 = 1;

/// Requests the helper runs at the same time (each on its own thread).
pub const MAX_IN_FLIGHT: usize = 4;

/// App → helper.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ToHelper {
    /// The app accepted the helper's hello; requests may follow.
    Welcome,
    Run {
        id: u64,
        op: ElevatedOp,
    },
    Cancel {
        id: u64,
    },
    Pause {
        id: u64,
    },
    Resume {
        id: u64,
    },
    /// Quit (idle, or the app is closing): running requests are cancelled.
    Bye,
}

/// Helper → app.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum FromHelper {
    Hello {
        proto: u32,
        version: String,
        pid: u32,
        elevated: bool,
        same_user: bool,
        nonce: String,
    },
    Progress {
        id: u64,
        delta: u64,
        done: u64,
        total: u64,
    },
    Done {
        id: u64,
        result: Result<OpOk, FsError>,
    },
    /// A log line of the helper (it writes no files): 1 error, 2 warn, 3 info, 4 debug.
    Log {
        level: u8,
        msg: String,
    },
}
