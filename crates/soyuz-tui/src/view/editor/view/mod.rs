//! The format viewers' tab in the terminal (`DocKind::View`, `soyuz_appcore::editors::view`).
//!
//! The terminal shows what a family can say in text: each family module ([`cad`],
//! [`mesh`], [`doc`], [`grid`], [`info`]) turns its model into lines for the tab
//! ([`lines`]) and for the preview panel ([`preview`]). Until a family is finished
//! (`formats::<family>::READY`), its tab shows the "<format> viewer coming" line.
//! Viewer keys come from the core (`KeyContext::Viewer`, `editors::handle_keys`).

pub mod cad;
pub mod doc;
pub mod grid;
pub mod info;
pub mod mesh;

use soyuz_appcore::editors::view::{ViewDoc, ViewState};
use soyuz_appcore::formats::{Family, Format, LoadError, ViewModel};
use soyuz_appcore::tr;

/// The lines of a viewer tab's body (`None` while the file is being read).
pub fn lines(d: &ViewDoc, name: &str) -> Option<Vec<String>> {
    match &d.state {
        ViewState::Loading => None,
        ViewState::Failed(LoadError::Unsupported(f)) => Some(coming(*f)),
        ViewState::Failed(e) => Some(
            tr!("editors-open-failed", name = crate::dialog::safe(name), error = crate::dialog::safe(&e.to_string()))
                .lines()
                .map(str::to_string)
                .collect(),
        ),
        ViewState::Ready(m) => Some(match (&**m, &d.view) {
            // The mesh tab follows its camera (keys turn / zoom it).
            (ViewModel::Mesh(x), soyuz_appcore::editors::view::FamilyView::Mesh(v)) => mesh::lines_view(x, v),
            _ => model_lines(m),
        }),
    }
}

/// The preview panel's message for a parsed model: (title, body).
pub fn preview(m: &ViewModel) -> (String, String) {
    (m.format().label().to_string(), model_lines(m).join("\n"))
}

fn model_lines(m: &ViewModel) -> Vec<String> {
    match m {
        ViewModel::Scene2D(s) => cad::lines(s),
        ViewModel::Mesh(x) => mesh::lines(x),
        ViewModel::RichDoc(x) => doc::lines(x),
        ViewModel::Grid(x) => grid::lines(x),
        ViewModel::Info(x) => info::lines(x),
    }
}

/// The family's "<format> viewer coming" placeholder.
pub fn coming(f: Format) -> Vec<String> {
    match f.family() {
        Family::Scene2D => cad::coming(f),
        Family::Mesh => mesh::coming(f),
        Family::RichDoc => doc::coming(f),
        Family::Grid => grid::coming(f),
        Family::Info => info::coming(f),
    }
}
