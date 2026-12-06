//! The Info family's egui painters (owned by the info family agent,
//! `docs/VIEWERS-CONTRACT.md`): [`show`] draws the viewer tab, [`preview`] the preview
//! pane / Quick Look, [`coming`] the placeholder shown while the family's parser is not
//! finished (`LoadError::Unsupported`; remove it with the stub).

use egui::{Id, Rect, Ui};

use super::{ViewEnv, ViewOutput};
use crate::editors::view::info::InfoView;
use crate::formats::Format;
use crate::formats::info::InfoDoc;
use crate::theme::Palette;
use crate::theme::icons::ph;

/// The viewer tab with a loaded model.
pub fn show(
    view: &mut InfoView,
    model: &InfoDoc,
    ui: &mut Ui,
    rect: Rect,
    env: &mut ViewEnv<'_>,
    out: &mut ViewOutput,
) {
    let _ = (view, out);
    coming(ui, rect, model.format, env.p);
}

/// The preview pane (`interactive`: Quick Look).
pub fn preview(ui: &mut Ui, rect: Rect, model: &InfoDoc, id: Id, p: &Palette, interactive: bool) {
    let _ = (id, interactive);
    coming(ui, rect, model.format, p);
}

/// "The … viewer is on its way" for `format`.
pub fn coming(ui: &Ui, rect: Rect, format: Format, p: &Palette) {
    super::message(ui, rect, ph::SEAL_CHECK, format.label(), &tr!("viewer-info-coming", format = format.label()), p);
}
