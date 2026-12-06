//! The format viewers in egui (`crate::editors::view` holds the documents,
//! `crate::formats` the models): the viewer tab's frame (loading, error and "coming"
//! states, keyboard focus) and the dispatch to one painter module per family ([`cad`],
//! [`mesh`] with its GPU path in [`mesh_gpu`], [`doc`], [`grid`], [`info`]). The preview
//! pane and Quick Look draw the same models through [`preview`].
//!
//! Ownership (`docs/VIEWERS-CONTRACT.md`): each family agent owns its module here and
//! fills `show` (viewer tab) and `preview` (preview pane); this file is shared and stays
//! small.

pub mod cad;
pub mod cad_gpu;
pub mod doc;
pub mod grid;
pub mod info;
pub mod mesh;
pub mod mesh_gpu;

use egui::{Align2, Id, Rect, Sense, Ui, UiBuilder, pos2, vec2};
use soyuz_core::config::Keymap;

use crate::editors::view::{FamilyView, ViewDoc, ViewState};
use crate::formats::{Format, LoadError, ViewModel};
use crate::theme::Palette;
use crate::theme::icons::{self, ph};
use crate::ui::widgets::{Btn, pill_button};

/// What the viewer tab needs from the panel.
pub struct ViewEnv<'a> {
    pub p: &'a Palette,
    /// Focusable widget ids of the editor (keys go to the editor while one has focus).
    pub focus: &'a mut Vec<Id>,
    pub id: Id,
    /// The document's file name (accessibility, messages).
    pub name: &'a str,
    pub keymap: &'a Keymap,
}

/// What the panel does after the tab was drawn.
#[derive(Debug, Default)]
pub struct ViewOutput {
    /// Reopen the file in the text editor / as hex.
    pub open_text: bool,
    pub open_hex: bool,
    /// A web link the user clicked (the panel applies `[viewers] external_links`).
    pub open_link: Option<String>,
}

/// Draw viewer document `doc` into `rect`.
pub fn show(doc: &mut ViewDoc, ui: &mut Ui, rect: Rect, env: &mut ViewEnv<'_>) -> ViewOutput {
    let mut out = ViewOutput::default();
    let p = env.p;
    // One focusable area for the whole tab: the family painters may add their own.
    let cid = env.id.with("viewer.canvas");
    env.focus.push(cid);
    let resp = ui.interact(rect, cid, Sense::click());
    crate::ui::a11y::container(ui.ctx(), resp.id, egui::accesskit::Role::Document, env.name);
    if std::mem::take(&mut doc.focus_request) && !resp.has_focus() {
        resp.request_focus();
    }
    if resp.clicked() {
        resp.request_focus();
    }
    ui.painter().rect_filled(rect, egui::CornerRadius::ZERO, p.bg_sunken);
    let model = match &doc.state {
        ViewState::Loading => {
            crate::ui::widgets::spinner(ui, rect.center(), 12.0, p.accent);
            ui.painter().text(
                rect.center() + vec2(0.0, 28.0),
                Align2::CENTER_TOP,
                tr!("formats-viewer-loading", name = env.name),
                crate::theme::font::ui(12.5),
                p.text_secondary,
            );
            return out;
        }
        ViewState::Failed(LoadError::Unsupported(f)) => {
            let f = *f;
            match f.family() {
                crate::formats::Family::Scene2D => cad::coming(ui, rect, f, p),
                crate::formats::Family::Mesh => mesh::coming(ui, rect, f, p),
                crate::formats::Family::RichDoc => doc::coming(ui, rect, f, p),
                crate::formats::Family::Grid => grid::coming(ui, rect, f, p),
                crate::formats::Family::Info => info::coming(ui, rect, f, p),
            }
            reopen_buttons(ui, rect, f, p, &mut out);
            return out;
        }
        ViewState::Failed(e) => {
            let msg = e.to_string();
            message(ui, rect, ph::WARNING, &tr!("formats-viewer-failed", name = env.name), &msg, p);
            reopen_buttons(ui, rect, doc.format, p, &mut out);
            return out;
        }
        ViewState::Ready(m) => m.clone(),
    };
    match (&mut doc.view, &*model) {
        (FamilyView::Cad(v), ViewModel::Scene2D(m)) => cad::show(v, m, ui, rect, env, &mut out),
        (FamilyView::Mesh(v), ViewModel::Mesh(m)) => mesh::show(v, m, ui, rect, env, &mut out),
        (FamilyView::Doc(v), ViewModel::RichDoc(m)) => doc::show(v, m, ui, rect, env, &mut out),
        (FamilyView::Grid(v), ViewModel::Grid(m)) => grid::show(v, m, ui, rect, env, &mut out),
        (FamilyView::Info(v), ViewModel::Info(m)) => info::show(v, m, ui, rect, env, &mut out),
        _ => {}
    }
    out
}

/// The preview pane / Quick Look (`interactive`) drawing of a viewer model.
pub fn preview(ui: &mut Ui, rect: Rect, model: &ViewModel, id: Id, interactive: bool) {
    let p = crate::theme::palette(ui.ctx());
    match model {
        ViewModel::Scene2D(m) => cad::preview(ui, rect, m, id, &p, interactive),
        ViewModel::Mesh(m) => mesh::preview(ui, rect, m, id, &p, interactive),
        ViewModel::RichDoc(m) => doc::preview(ui, rect, m, id, &p, interactive),
        ViewModel::Grid(m) => grid::preview(ui, rect, m, id, &p, interactive),
        ViewModel::Info(m) => info::preview(ui, rect, m, id, &p, interactive),
    }
}

/// A centred glyph, title and body (the placeholders and error cards).
pub fn message(ui: &Ui, rect: Rect, glyph: &str, title: &str, body: &str, p: &Palette) {
    let c = rect.center();
    ui.painter().text(c - vec2(0.0, 40.0), Align2::CENTER_CENTER, glyph, icons::font(30.0), p.text_tertiary);
    ui.painter().text(
        c - vec2(0.0, 8.0),
        Align2::CENTER_CENTER,
        title,
        crate::theme::font::semibold(14.0),
        p.text_primary,
    );
    let wrap = (rect.width() - 48.0).clamp(120.0, 520.0);
    let galley = ui.painter().layout(body.to_string(), crate::theme::font::ui(12.5), p.text_secondary, wrap);
    let at = pos2(c.x - galley.size().x / 2.0, c.y + 8.0);
    ui.painter().galley(at, galley, p.text_secondary);
}

/// "Open as text" (textual formats) and "Open as hex" under a message.
fn reopen_buttons(ui: &mut Ui, rect: Rect, f: Format, p: &Palette, out: &mut ViewOutput) {
    let _ = p;
    let w = if f.is_textual() { 300.0 } else { 150.0 };
    let r = Rect::from_center_size(rect.center() + vec2(0.0, 70.0), vec2(w, 28.0));
    let mut c = ui.new_child(UiBuilder::new().max_rect(r).layout(egui::Layout::left_to_right(egui::Align::Center)));
    if f.is_textual()
        && pill_button(&mut c, Some(ph::FILE_TEXT), tr!("editors-tab-reopen-text"), Btn::Secondary).clicked()
    {
        out.open_text = true;
    }
    if pill_button(&mut c, Some(ph::BINARY), tr!("editors-tab-reopen-hex"), Btn::Secondary).clicked() {
        out.open_hex = true;
    }
}
