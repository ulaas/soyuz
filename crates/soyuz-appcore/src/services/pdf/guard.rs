//! The PDF engine's guards: [`crate::services::guard`] (own thread, panics caught, runaway
//! renders abandoned) with its errors as [`PdfError`]s.
//!
//! hayro has no cancellation hook, so a render past its budget can only be left to
//! finish on its own thread (it keeps burning CPU until then; out-of-process rendering
//! is deferred). Decoder out-of-memory still aborts the process.

use std::time::Duration;

use super::PdfError;
use crate::services::guard::{self, GuardError};

pub use crate::services::guard::STACK;

impl From<GuardError> for PdfError {
    fn from(e: GuardError) -> Self {
        match e {
            GuardError::Panicked => PdfError::Panicked,
            GuardError::TimedOut => PdfError::TimedOut,
            GuardError::Stale => PdfError::Stale,
            GuardError::Spawn(s) => PdfError::Other(s),
        }
    }
}

/// Run `f` on its own thread ([`STACK`]) and wait for it: [`PdfError::Panicked`] when it
/// panics, [`PdfError::TimedOut`] past `budget` and [`PdfError::Stale`] once `stale()`
/// says the caller no longer wants the result ([`guard::run_guarded`]).
pub fn run_guarded<T: Send + 'static>(
    budget: Duration,
    stale: &dyn Fn() -> bool,
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, PdfError> {
    guard::run_guarded("soyuz-pdf-job", budget, stale, f).map_err(PdfError::from)
}

/// `f()` with a panic turned into [`PdfError::Panicked`] (logged).
pub fn catch<T>(f: impl FnOnce() -> T) -> Result<T, PdfError> {
    guard::catch("PDF engine", f).map_err(PdfError::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_map_to_pdf_errors() {
        assert_eq!(run_guarded(Duration::from_secs(5), &|| false, || 7), Ok(7));
        assert_eq!(
            run_guarded(Duration::from_secs(5), &|| false, || -> u8 { panic!("boom (expected by a test)") }),
            Err(PdfError::Panicked)
        );
        let r = run_guarded(Duration::from_secs(30), &|| true, || std::thread::sleep(Duration::from_secs(2)));
        assert_eq!(r, Err(PdfError::Stale));
    }
}
