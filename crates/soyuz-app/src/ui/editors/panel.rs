//! Editor panel chrome: the dockable card (right or bottom, or maximized over the file
//! panes) with one tab per document, the external-change banner, loading / error states
//! and the "unsaved changes" prompts.

use egui::{Align, Align2, Frame, Key, Layout, Margin, Panel, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use soyuz_core::config::EditorDock;

use crate::app::SoyuzApp;
use crate::editors::io::{Answer, Want};
use crate::editors::{DocKind, External, UnsavedPrompt};
use crate::theme::tokens::radius;
use crate::theme::{icons, icons::ph, palette};
use crate::ui::dialogs::{Dialog, DialogCtx};
use crate::ui::widgets::{Btn, pill_button};

fn header_h() -> f32 {
    crate::theme::font::grow(38.0)
}

/// The docked panel (right or bottom).
pub fn docked(ui: &mut Ui, app: &mut SoyuzApp) {
    let p = palette(ui.ctx());
    let screen = ui.ctx().content_rect();
    match app.core.config.editor.dock {
        EditorDock::Right => {
            Panel::right("soyuz.editor")
                .resizable(true)
                .default_size((screen.width() * 0.46).max(420.0))
                .size_range(crate::ui::dock::right_range(
                    ui,
                    360.0,
                    (screen.width() * 0.8).max(400.0),
                    app.core.config.layout.min_file_list_width,
                ))
                .show_separator_line(false)
                .frame(Frame::new().fill(p.bg_window).inner_margin(Margin { left: 2, right: 8, top: 2, bottom: 6 }))
                .show(ui, |ui| {
                    let r = ui.available_rect_before_wrap();
                    ui.allocate_rect(r, Sense::hover());
                    card(ui, r, app);
                });
        }
        EditorDock::Bottom => {
            Panel::bottom("soyuz.editor.bottom")
                .resizable(true)
                .default_size((screen.height() * 0.42).max(260.0))
                .size_range(200.0..=(screen.height() * 0.8).max(240.0))
                .show_separator_line(false)
                .frame(Frame::new().fill(p.bg_window).inner_margin(Margin { left: 0, right: 8, top: 2, bottom: 6 }))
                .show(ui, |ui| {
                    let r = ui.available_rect_before_wrap();
                    ui.allocate_rect(r, Sense::hover());
                    card(ui, r, app);
                });
        }
    }
}

fn kind_glyph(k: &DocKind) -> &'static str {
    match k {
        DocKind::Text(_) => ph::FILE_TEXT,
        DocKind::Hex(_) => ph::BINARY,
        DocKind::Image(_) => ph::IMAGE,
        DocKind::Pdf(_) => ph::FILE_PDF,
        DocKind::View(v) => crate::ui::icons::glyph(v.format.icon()),
        DocKind::Loading => ph::FILE,
        DocKind::Failed(_) => ph::WARNING,
    }
}

enum TabCmd {
    Select(usize),
    Save(usize),
    Close(usize),
    Reopen(usize, Want),
    Reload(usize),
    Reveal(usize),
}

/// The editor card in `rect`.
pub fn card(ui: &mut Ui, rect: Rect, app: &mut SoyuzApp) {
    let ctx = ui.ctx().clone();
    let p = palette(&ctx);
    ui.painter().rect_filled(rect, crate::theme::tokens::radius::same(radius::MODAL), p.bg_surface1);
    ui.painter().rect_stroke(
        rect,
        crate::theme::tokens::radius::same(radius::MODAL),
        Stroke::new(1.0, p.border_subtle),
        egui::StrokeKind::Inside,
    );
    let mut focus: Vec<egui::Id> = Vec::new();
    // ---- header: tabs + panel buttons ----
    let header = Rect::from_min_size(rect.min, vec2(rect.width(), header_h()));
    let buttons_w = 3.0 * 28.0 + 10.0;
    let tabs_right = header.right() - buttons_w;
    let mut cmds: Vec<TabCmd> = Vec::new();
    let n = app.core.editors.docs.len();
    let avail = (tabs_right - header.left() - 12.0).max(60.0);
    // Natural widths (name + icon + close), shrunk evenly when they don't fit.
    let natural: Vec<f32> = app
        .core
        .editors
        .docs
        .iter()
        .map(|d| {
            let g = ui.painter().layout_no_wrap(d.name.clone(), crate::theme::font::ui(12.5), p.text_primary);
            (g.size().x + 54.0).clamp(84.0, 220.0)
        })
        .collect();
    let sum: f32 = natural.iter().sum::<f32>() + 4.0 * n as f32;
    let shrink = if sum > avail { avail / sum } else { 1.0 };
    let mut x = header.left() + 8.0;
    for (i, d) in app.core.editors.docs.iter().enumerate() {
        if x + 40.0 > tabs_right {
            break;
        }
        let w = (natural[i] * shrink).max(60.0).min(tabs_right - x);
        let r = Rect::from_min_size(pos2(x, header.top() + 6.0), vec2(w, 26.0));
        let resp = ui.interact(r, ui.scope_id().with(("editor.tab", d.id)), Sense::click());
        let active = i == app.core.editors.active;
        crate::ui::a11y::tab(&resp, &d.name, active);
        if active {
            ui.painter().rect_filled(r, crate::theme::tokens::radius::same(radius::ROW), p.bg_surface2);
            ui.painter().hline((r.left() + 8.0)..=(r.right() - 8.0), r.bottom() - 1.0, Stroke::new(2.0, p.accent));
        } else if resp.hovered() {
            ui.painter().rect_filled(
                r,
                crate::theme::tokens::radius::same(radius::ROW),
                p.bg_surface2.gamma_multiply(0.6),
            );
        }
        let fg = if active { p.text_primary } else { p.text_secondary };
        let glyph_color = match &d.kind {
            DocKind::Image(_) => p.glyph_image,
            DocKind::Pdf(_) | DocKind::View(_) => p.glyph_doc,
            DocKind::Hex(_) => p.glyph_exe,
            DocKind::Text(_) => p.glyph_code,
            DocKind::Failed(_) => p.danger,
            DocKind::Loading => p.text_tertiary,
        };
        ui.painter().text(
            pos2(r.left() + 14.0, r.center().y),
            Align2::CENTER_CENTER,
            kind_glyph(&d.kind),
            icons::font(14.0),
            glyph_color,
        );
        let name_w = (w - 50.0).max(10.0);
        let g = crate::ui::widgets::trunc_galley(ui.painter(), &d.name, crate::theme::font::ui(12.5), fg, name_w);
        ui.painter().galley(pos2(r.left() + 26.0, r.center().y - g.size().y / 2.0), g, fg);
        let xr = Rect::from_center_size(pos2(r.right() - 13.0, r.center().y), vec2(18.0, 18.0));
        let xresp = ui.interact(xr, ui.scope_id().with(("editor.tab.x", d.id)), Sense::click());
        crate::ui::a11y::button(&xresp, tr!("common-close"));
        let dirty = d.is_dirty();
        if xresp.hovered() || (resp.hovered() && !dirty) || (active && !dirty) {
            if xresp.hovered() {
                ui.painter().rect_filled(xr, crate::theme::tokens::radius::same(4), p.bg_surface3);
            }
            ui.painter().text(xr.center(), Align2::CENTER_CENTER, ph::X, icons::font(11.0), p.text_tertiary);
        } else if dirty {
            ui.painter().circle_filled(xr.center(), 4.0, p.accent);
        }
        if d.saving {
            crate::ui::widgets::spinner(ui, xr.center(), 5.0, p.accent);
        }
        let full = d.path.display().to_string();
        let resp = resp.on_hover_text(if dirty { tr!("editors-tab-unsaved-tip", path = full) } else { full });
        if xresp.clicked() || resp.middle_clicked() {
            cmds.push(TabCmd::Close(i));
        } else if resp.clicked() {
            cmds.push(TabCmd::Select(i));
        }
        let is_text = matches!(d.kind, DocKind::Text(_));
        let is_hex = matches!(d.kind, DocKind::Hex(_));
        // The PDF viewer never saves; a PDF shown as hex / text can go back to it.
        // Neither do the format viewers.
        let is_pdf = matches!(d.kind, DocKind::Pdf(_) | DocKind::View(_));
        let pdf_file = !is_pdf && crate::models::archive::is_pdf(&d.path);
        let view_format = match &d.kind {
            DocKind::View(v) => Some(v.format),
            _ => None,
        };
        crate::ui::native::popup::context_menu(&resp, |ui| {
            ui.set_width(220.0);
            use crate::ui::widgets::{menu_item, menu_separator};
            if !is_pdf && menu_item(ui, Some(ph::FLOPPY_DISK), tr!("common-save"), Some("Ctrl+S"), dirty).clicked() {
                cmds.push(TabCmd::Save(i));
                ui.close();
            }
            if menu_item(ui, Some(ph::ARROWS_CLOCKWISE), tr!("editors-tab-reload"), None, true).clicked() {
                cmds.push(TabCmd::Reload(i));
                ui.close();
            }
            menu_separator(ui);
            if !is_hex && menu_item(ui, Some(ph::BINARY), tr!("editors-tab-reopen-hex"), None, true).clicked() {
                cmds.push(TabCmd::Reopen(i, Want::Hex));
                ui.close();
            }
            if !is_text
                && (!is_pdf || view_format.is_some_and(|f| f.is_textual()))
                && menu_item(ui, Some(ph::FILE_TEXT), tr!("editors-tab-reopen-text"), None, true).clicked()
            {
                cmds.push(TabCmd::Reopen(i, Want::Text));
                ui.close();
            }
            // A file one of the format viewers reads, shown as text / hex: back to the viewer.
            if !is_pdf
                && let Some(f) = crate::formats::route(&d.name, b"")
                && menu_item(ui, Some(crate::ui::icons::glyph(f.icon())), tr!("formats-open-in-viewer"), None, true)
                    .clicked()
            {
                cmds.push(TabCmd::Reopen(i, Want::View));
                ui.close();
            }
            if pdf_file && menu_item(ui, Some(ph::FILE_PDF), tr!("pdf-ui-open-in-viewer"), None, true).clicked() {
                cmds.push(TabCmd::Reopen(i, Want::Auto));
                ui.close();
            }
            if menu_item(ui, Some(ph::ARROW_SQUARE_OUT), tr!("editors-tab-reveal"), None, true).clicked() {
                cmds.push(TabCmd::Reveal(i));
                ui.close();
            }
            menu_separator(ui);
            if menu_item(ui, Some(ph::X), tr!("common-close"), Some("Ctrl+W"), true).clicked() {
                cmds.push(TabCmd::Close(i));
                ui.close();
            }
        });
        x += w + 4.0;
    }
    // Panel buttons.
    let dock = app.core.config.editor.dock;
    let maximized = app.core.editors.maximized;
    let br =
        |i: f32| Rect::from_center_size(pos2(header.right() - 20.0 - i * 28.0, header.top() + 19.0), vec2(24.0, 24.0));
    let id = ui.scope_id().with("editor.panel");
    if super::widgets::icon_at(ui, br(0.0), id.with("close"), ph::X, tr!("editors-panel-hide"), true, &p) {
        app.core.editors.open = false;
        app.core.editors.maximized = false;
        app.core.ui.focus = crate::app::Focus::List;
    }
    let (mg, mt) = if maximized {
        (ph::CORNERS_IN, tr!("editors-panel-restore"))
    } else {
        (ph::CORNERS_OUT, tr!("editors-panel-maximize"))
    };
    if super::widgets::icon_at(ui, br(1.0), id.with("max"), mg, mt, true, &p) {
        app.core.editors.maximized = !maximized;
    }
    let (dg, dt) = match dock {
        EditorDock::Right => (ph::SQUARE_HALF_BOTTOM, tr!("editors-panel-dock-bottom")),
        EditorDock::Bottom => (ph::SQUARE_HALF, tr!("editors-panel-dock-right")),
    };
    if super::widgets::icon_at(ui, br(2.0), id.with("dock"), dg, dt, !maximized, &p) {
        let next = if dock == EditorDock::Right { EditorDock::Bottom } else { EditorDock::Right };
        crate::models::settings::update_config(&mut app.core, &crate::host::EguiHost::new(&ctx), |c| {
            c.editor.dock = next
        });
    }
    ui.painter().hline(rect.x_range(), header.bottom(), Stroke::new(1.0, p.border_subtle));

    // ---- body ----
    let mut body = Rect::from_min_max(
        pos2(rect.left() + 1.0, header.bottom() + 1.0),
        pos2(rect.right() - 1.0, rect.bottom() - 1.0),
    );
    let idx = app.core.editors.active;
    let mut save_now = false;
    let mut toggle_wrap = false;
    let mut toggle_ws = false;
    let mut external_answer: Option<usize> = None;
    let cfg = app.core.config.editor.clone();
    let pdf_sidebar_w = app.core.config.pdf.sidebar_width_clamped();
    let mut pdf_out = super::pdf::PdfOutput::default();
    let mut view_out = super::view::ViewOutput::default();
    if let Some(d) = app.core.editors.docs.get_mut(idx) {
        if let Some(ext) = d.external {
            let r = Rect::from_min_size(pos2(body.left() + 8.0, body.top() + 6.0), vec2(body.width() - 16.0, 30.0));
            let (text, buttons): (&str, Vec<&str>) = match ext {
                External::Changed => (
                    tr!("editors-external-changed"),
                    vec![tr!("editors-external-reload"), tr!("editors-external-keep")],
                ),
                External::Deleted => (tr!("editors-external-deleted"), vec![tr!("common-ok")]),
            };
            external_answer = super::widgets::banner(ui, r, &p, ph::WARNING, p.warning, text, &buttons);
            if ext == External::Deleted && external_answer.is_some() {
                d.external = None;
                external_answer = None;
            }
            body.min.y += 42.0;
        }
        let doc_id = egui::Id::unique(("soyuz.editor.doc", d.id));
        match &mut d.kind {
            DocKind::Loading => {
                crate::ui::widgets::spinner(ui, body.center(), 12.0, p.accent);
            }
            DocKind::Failed(e) => {
                let msg = tr!("editors-open-failed", name = &d.name, error = &*e);
                ui.painter().text(
                    body.center(),
                    Align2::CENTER_CENTER,
                    msg,
                    crate::theme::font::ui(13.0),
                    p.text_secondary,
                );
            }
            DocKind::Text(t) => {
                let mut env = super::text::TextEnv { cfg: &cfg, p: &p, focus: &mut focus, id: doc_id };
                let out = super::text::show(t, ui, body, &mut env);
                save_now = out.save;
                toggle_wrap = out.toggle_wrap;
                toggle_ws = out.toggle_whitespace;
            }
            DocKind::Hex(h) => {
                save_now = super::hex::show(h, ui, body, &p, cfg.font_size, &mut focus, doc_id).save;
            }
            DocKind::Image(im) => {
                save_now = super::image::show(im, ui, body, &p, cfg.jpeg_quality, &mut focus, doc_id).save;
            }
            DocKind::Pdf(pdf) => {
                let mut env = super::pdf::PdfEnv {
                    p: &p,
                    focus: &mut focus,
                    id: doc_id,
                    sidebar_width: pdf_sidebar_w,
                    name: &d.name,
                    keymap: &app.core.keymap,
                };
                pdf_out = super::pdf::show(pdf, ui, body, &mut env);
            }
            DocKind::View(v) => {
                let mut env = super::view::ViewEnv {
                    p: &p,
                    focus: &mut focus,
                    id: doc_id,
                    name: &d.name,
                    keymap: &app.core.keymap,
                };
                view_out = super::view::show(v, ui, body, &mut env);
            }
        }
    } else {
        let c = body.center();
        ui.painter().text(
            c - vec2(0.0, 26.0),
            Align2::CENTER_CENTER,
            ph::NOTE_PENCIL,
            icons::font(30.0),
            p.text_tertiary,
        );
        ui.painter().text(
            c + vec2(0.0, 6.0),
            Align2::CENTER_CENTER,
            tr!("editors-empty"),
            crate::theme::font::ui(14.0),
            p.text_secondary,
        );
        let key = crate::keys::chord_label(&app.core.keymap, &soyuz_core::config::Action::OpenInEditor)
            .unwrap_or_else(|| "F4".into());
        ui.painter().text(
            c + vec2(0.0, 28.0),
            Align2::CENTER_CENTER,
            tr!("editors-empty-hint", key = key),
            crate::theme::font::ui(12.0),
            p.text_tertiary,
        );
    }
    super::set_focus_ids(&ctx, focus);
    if pdf_out.ask_password {
        crate::editors::ask_pdf_password(&mut app.core, idx);
    }
    if let Some(url) = pdf_out.open_link {
        crate::editors::open_pdf_link(&mut app.core, &url);
    }
    if pdf_out.open_hex || view_out.open_hex {
        cmds.push(TabCmd::Reopen(idx, Want::Hex));
    }
    if view_out.open_text {
        cmds.push(TabCmd::Reopen(idx, Want::Text));
    }
    if let Some(url) = view_out.open_link {
        crate::editors::open_viewer_link(&mut app.core, &url);
    }
    if pdf_out.reveal {
        cmds.push(TabCmd::Reveal(idx));
    }
    if save_now {
        crate::editors::save(&mut app.core, idx);
    }
    if toggle_wrap {
        crate::models::settings::update_config(&mut app.core, &crate::host::EguiHost::new(&ctx), |c| {
            c.editor.wrap = !c.editor.wrap
        });
    }
    if toggle_ws {
        crate::models::settings::update_config(&mut app.core, &crate::host::EguiHost::new(&ctx), |c| {
            c.editor.show_whitespace = !c.editor.show_whitespace
        });
    }
    match external_answer {
        Some(0) => crate::editors::reload(&mut app.core, idx),
        Some(_) => {
            if let Some(d) = app.core.editors.docs.get_mut(idx) {
                d.external = None;
            }
        }
        None => {}
    }
    for c in cmds {
        match c {
            TabCmd::Select(i) => {
                app.core.editors.active = i;
                if let Some(d) = app.core.editors.docs.get_mut(i) {
                    d.request_focus();
                }
            }
            TabCmd::Save(i) => crate::editors::save(&mut app.core, i),
            TabCmd::Close(i) => crate::editors::close(&mut app.core, i, false),
            TabCmd::Reopen(i, want) => {
                if app.core.editors.docs.get(i).is_some_and(|d| d.is_dirty()) {
                    app.core.ui.toasts.push(crate::models::toasts::Toast::info(tr!("editors-reopen-dirty")));
                } else {
                    crate::editors::reopen_as(&mut app.core, i, want);
                }
            }
            TabCmd::Reload(i) => crate::editors::reload(&mut app.core, i),
            TabCmd::Reveal(i) => {
                if let Some(d) = app.core.editors.docs.get(i) {
                    app.core.cmds.push(crate::cmd::Cmd::RevealPath(d.path.clone()));
                }
            }
        }
    }
}

/// "Save changes?" for one document or for the whole window
/// ([`crate::editors::UnsavedPrompt`]); closing it without an answer cancels.
pub struct UnsavedDialog {
    prompt: UnsavedPrompt,
    answered: bool,
}

impl UnsavedDialog {
    pub fn new(prompt: UnsavedPrompt) -> Self {
        UnsavedDialog { prompt, answered: false }
    }

    fn answer(&mut self, a: Answer) {
        self.answered = true;
        self.prompt.answer(a);
    }
}

impl Drop for UnsavedDialog {
    fn drop(&mut self) {
        if !self.answered {
            self.answer(Answer::Cancel);
        }
    }
}

impl Dialog for UnsavedDialog {
    fn title(&self) -> &str {
        &self.prompt.title
    }

    fn icon(&self) -> Option<&'static str> {
        Some(ph::FLOPPY_DISK)
    }

    fn width(&self) -> f32 {
        460.0
    }

    fn show(&mut self, ui: &mut Ui, _ctx: &mut DialogCtx<'_>) -> bool {
        let p = palette(ui.ctx());
        ui.label(RichText::new(&self.prompt.body).color(p.text_secondary));
        ui.add_space(18.0);
        let (mut save, mut discard, mut cancel) = (false, false, false);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            save = pill_button(
                ui,
                None,
                if self.prompt.target.is_some() { tr!("common-save") } else { tr!("editors-unsaved-save-all") },
                Btn::Primary,
            )
            .clicked();
            discard = pill_button(ui, None, tr!("editors-unsaved-dont-save"), Btn::Danger).clicked();
            cancel = pill_button(ui, None, tr!("common-cancel"), Btn::Secondary).clicked();
        });
        if ui.input(|i| i.key_pressed(Key::Enter)) {
            save = true;
        }
        if save {
            self.answer(Answer::Save);
            return false;
        }
        if discard {
            self.answer(Answer::Discard);
            return false;
        }
        !cancel
    }
}
