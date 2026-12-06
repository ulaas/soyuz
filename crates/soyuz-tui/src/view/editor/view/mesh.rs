//! The Mesh family in the terminal: text lines for the viewer tab and the preview.
//! Owned by the Mesh family agent (docs/VIEWERS-CONTRACT.md).

use soyuz_appcore::formats::Format;
use soyuz_appcore::formats::mesh::MeshModel;
use soyuz_appcore::tr;

/// The lines of a parsed model (the stub: its facts).
pub fn lines(m: &MeshModel) -> Vec<String> {
    let mut out = coming(m.format);
    out.extend(m.facts.iter().map(|(k, v)| format!("{}: {}", crate::dialog::safe(k), crate::dialog::safe(v))));
    out
}

/// The "<format> viewer coming" placeholder.
pub fn coming(f: Format) -> Vec<String> {
    vec![tr!("viewer-mesh-coming", format = f.label()).to_string()]
}
