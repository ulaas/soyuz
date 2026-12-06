//! The Scene2D family in the terminal: text lines for the viewer tab and the preview.
//! Owned by the Scene2D family agent (docs/VIEWERS-CONTRACT.md).

use soyuz_appcore::formats::Format;
use soyuz_appcore::formats::scene2d::Scene2D;
use soyuz_appcore::tr;

/// The lines of a parsed model (the stub: its facts).
pub fn lines(m: &Scene2D) -> Vec<String> {
    let mut out = coming(m.format);
    out.extend(m.facts.iter().map(|(k, v)| format!("{}: {}", crate::dialog::safe(k), crate::dialog::safe(v))));
    out
}

/// The "<format> viewer coming" placeholder.
pub fn coming(f: Format) -> Vec<String> {
    vec![tr!("viewer-cad-coming", format = f.label()).to_string()]
}
