//! In-process guards for parser / engine calls on untrusted files: panics are caught,
//! runaway work is abandoned. Shared by the PDF engine (`services::pdf::guard`) and the
//! format viewers (`formats::load_guarded`).
//!
//! The parsers have no cancellation hook of their own, so a call past its budget can only
//! be left to finish on its own thread (it keeps burning CPU until then; out-of-process
//! parsing is deferred). Decoder out-of-memory still aborts the process: the callers cap
//! their inputs first.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

/// Stack of guarded threads: deeply nested content (forms in forms, blocks in blocks)
/// recurses.
pub const STACK: usize = 16 << 20;

/// How often a waiting caller checks `stale`.
const TICK: Duration = Duration::from_millis(25);

/// Why a guarded call gave no result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuardError {
    /// The call panicked (caught and logged).
    Panicked,
    /// It ran past its budget and was abandoned.
    TimedOut,
    /// The caller stopped waiting.
    Stale,
    /// The thread could not be started.
    Spawn(String),
}

/// Run `f` on its own thread named `name` ([`STACK`]) and wait for it:
/// [`GuardError::Panicked`] when it panics, [`GuardError::TimedOut`] past `budget` and
/// [`GuardError::Stale`] once `stale()` says the caller no longer wants the result. In the
/// last two cases the thread is abandoned: it finishes in the background and its result is
/// dropped.
pub fn run_guarded<T: Send + 'static>(
    name: &str,
    budget: Duration,
    stale: &dyn Fn() -> bool,
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, GuardError> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    let what = name.to_string();
    std::thread::Builder::new()
        .name(name.into())
        .stack_size(STACK)
        .spawn(move || {
            let _ = tx.send(catch(&what, f));
        })
        .map_err(|e| GuardError::Spawn(e.to_string()))?;
    let start = Instant::now();
    loop {
        match rx.recv_timeout(TICK) {
            Ok(r) => return r,
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return Err(GuardError::Panicked),
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                if stale() {
                    return Err(GuardError::Stale);
                }
                if start.elapsed() >= budget {
                    return Err(GuardError::TimedOut);
                }
            }
        }
    }
}

/// `f()` with a panic turned into [`GuardError::Panicked`] (logged with `what`).
pub fn catch<T>(what: &str, f: impl FnOnce() -> T) -> Result<T, GuardError> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|p| {
        let msg = p
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| p.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        log::warn!("{what} panicked: {msg}");
        GuardError::Panicked
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_panics_timeouts_and_stale() {
        let run = |budget, stale: &dyn Fn() -> bool| {
            run_guarded("soyuz-test-guard", budget, stale, || std::thread::sleep(Duration::from_secs(2)))
        };
        assert_eq!(run_guarded("soyuz-test-guard", Duration::from_secs(5), &|| false, || 7), Ok(7));
        assert_eq!(
            run_guarded("soyuz-test-guard", Duration::from_secs(5), &|| false, || -> u8 {
                panic!("boom (expected by a test)")
            }),
            Err(GuardError::Panicked)
        );
        let t = Instant::now();
        assert_eq!(run(Duration::from_millis(100), &|| false), Err(GuardError::TimedOut));
        assert!(t.elapsed() < Duration::from_secs(1), "abandoned, not joined");
        assert_eq!(run(Duration::from_secs(30), &|| true), Err(GuardError::Stale));
    }

    #[test]
    fn deep_recursion_fits_the_stack() {
        fn depth(n: u32) -> u32 {
            let pad = [n as u8; 512];
            if n == 0 { u32::from(pad[0]) } else { depth(n - 1) + u32::from(pad[n as usize % 512] > 0) }
        }
        assert!(run_guarded("soyuz-test-guard", Duration::from_secs(10), &|| false, || depth(8_000)).is_ok());
    }
}
