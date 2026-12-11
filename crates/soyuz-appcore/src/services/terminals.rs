//! External terminal programs installed on this machine, for the dropdown in Settings →
//! Terminal. Detected once on a background thread (`soyuz_fs::launch::external_terminals`:
//! file checks); [`detected`] returns `None` until that finished.

use std::sync::OnceLock;

pub use soyuz_fs::launch::ExternalTerminal;

static DETECTED: OnceLock<Vec<ExternalTerminal>> = OnceLock::new();
static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The detected terminals, or `None` while detection runs (it starts on the first call;
/// `wake` is called when it is done).
pub fn detected(wake: impl Fn() + Send + 'static) -> Option<&'static [ExternalTerminal]> {
    if let Some(v) = DETECTED.get() {
        return Some(v);
    }
    if !STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        let spawned = std::thread::Builder::new().name("soyuz-terminals".into()).spawn(move || {
            let _ = DETECTED.set(soyuz_fs::launch::external_terminals());
            wake();
        });
        if spawned.is_err() {
            let _ = DETECTED.set(Vec::new());
        }
    }
    DETECTED.get().map(Vec::as_slice)
}

/// The entry a `[terminal] external` value selects: by program name or path, without
/// regard to letter case or a trailing `.exe`.
pub fn matching<'a>(terminals: &'a [ExternalTerminal], program: &str) -> Option<&'a ExternalTerminal> {
    let bare = |s: &str| {
        let s = s.trim().to_ascii_lowercase();
        s.strip_suffix(".exe").map(str::to_string).unwrap_or(s)
    };
    let want = bare(program);
    if want.is_empty() {
        return None;
    }
    terminals.iter().find(|t| bare(&t.program) == want || bare(&t.path.to_string_lossy()) == want)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_by_name_or_path() {
        let list = [
            ExternalTerminal { label: "Windows Terminal".into(), program: "wt".into(), path: r"C:\Apps\wt.exe".into() },
            ExternalTerminal {
                label: "WezTerm".into(),
                program: r"C:\Program Files\WezTerm\wezterm-gui.exe".into(),
                path: r"C:\Program Files\WezTerm\wezterm-gui.exe".into(),
            },
        ];
        let label = |p: &str| matching(&list, p).map(|t| t.label.as_str());
        assert_eq!(label("wt"), Some("Windows Terminal"));
        assert_eq!(label("WT.exe"), Some("Windows Terminal"));
        assert_eq!(label(r"c:\apps\wt.exe"), Some("Windows Terminal"));
        assert_eq!(label(r"C:\Program Files\WezTerm\wezterm-gui.exe"), Some("WezTerm"));
        assert_eq!(label("beacon"), None);
        assert_eq!(label("  "), None);
    }
}
