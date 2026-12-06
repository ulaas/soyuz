//! The Info family's egui painters (owned by the info family agent,
//! `docs/VIEWERS-CONTRACT.md`): [`show`] draws the viewer tab, [`preview`] the preview
//! pane / Quick Look, [`coming`] the placeholder shown while the family's parser is not
//! finished (`LoadError::Unsupported`).
//!
//! The tab is a filter bar over a scrolling column of cards: one per section (certificate,
//! key, torrent, event, contact) with an icon, a title, a status badge, an optional
//! warning strip and photo, then key / value rows (click a value to copy it; links get an
//! open button that goes through `[viewers] external_links`) and an optional tree (a
//! torrent's files: folders fold, sizes on the right). The source view shows the file's
//! own text (private key bodies already removed by the model). Every card is laid out
//! first, so off-screen cards cost a size computation and nothing else.

use egui::{
    Align2, Color32, CornerRadius, Id, Key, Rect, ScrollArea, Sense, Stroke, StrokeKind, TextureHandle, Ui, UiBuilder,
    pos2, vec2,
};

use super::{ViewEnv, ViewOutput};
use crate::editors::view::info::{InfoView, Keep, keep, node_matches, query};
use crate::formats::Format;
use crate::formats::info::{InfoDoc, InfoNode, InfoRow, InfoSection, Photo, SectionKind, Tone};
use crate::theme::Palette;
use crate::theme::icons::{self, ph};
use crate::theme::tokens::radius;
use crate::ui::editors::widgets;

/// Toolbar height.
const BAR: f32 = 40.0;
/// Widest card column.
const COLUMN: f32 = 920.0;
/// How long "Copied" stays on a row.
const FLASH_SECS: f64 = 1.2;

/// Drawing options shared by the tab and the preview.
struct Look<'a> {
    p: &'a Palette,
    id: Id,
    zoom: f32,
    compact: bool,
    interactive: bool,
}

impl Look<'_> {
    fn sz(&self, s: f32) -> f32 {
        s * self.zoom * if self.compact { 0.92 } else { 1.0 }
    }

    fn tone(&self, t: Tone) -> Color32 {
        match t {
            Tone::Normal => self.p.text_primary,
            Tone::Muted => self.p.text_secondary,
            Tone::Good => self.p.success,
            Tone::Warning => self.p.warning,
            Tone::Danger => self.p.danger,
        }
    }
}

fn kind_glyph(k: SectionKind) -> &'static str {
    match k {
        SectionKind::Summary => ph::INFO,
        SectionKind::Certificate => ph::CERTIFICATE,
        SectionKind::Request => ph::SEAL_CHECK,
        SectionKind::Revocations => ph::LIST_CHECKS,
        SectionKind::PublicKey => ph::KEY,
        SectionKind::PrivateKey => ph::LOCK_KEY,
        SectionKind::SshKey => ph::FINGERPRINT,
        SectionKind::Torrent => ph::MAGNET,
        SectionKind::Files => ph::FILES,
        SectionKind::Trackers => ph::BROADCAST,
        SectionKind::Calendar => ph::CALENDAR,
        SectionKind::Event => ph::CALENDAR_BLANK,
        SectionKind::Todo => ph::CHECK_SQUARE,
        SectionKind::Contact => ph::USER_CIRCLE,
        SectionKind::Executable => ph::CPU,
        SectionKind::Security => ph::SHIELD_CHECK,
        SectionKind::Version => ph::TAG,
        SectionKind::Sections => ph::STACK,
        SectionKind::Imports => ph::SIGN_IN,
        SectionKind::Exports => ph::SIGN_OUT,
        SectionKind::Libraries => ph::BOOKS,
        SectionKind::LoadCommands => ph::LIST_BULLETS,
    }
}

/// The viewer tab with a loaded model.
pub fn show(
    view: &mut InfoView,
    model: &InfoDoc,
    ui: &mut Ui,
    rect: Rect,
    env: &mut ViewEnv<'_>,
    out: &mut ViewOutput,
) {
    let p = env.p;
    view.field_focus = false;
    let bar = Rect::from_min_size(rect.min, vec2(rect.width(), BAR));
    toolbar(view, model, ui, bar, env);
    let body = Rect::from_min_max(pos2(rect.left(), bar.bottom()), rect.max);
    let look = Look { p, id: env.id.with("info"), zoom: view.zoom, compact: false, interactive: true };
    if view.source
        && let Some(src) = &model.source
    {
        source_view(ui, body, src, &look);
        return;
    }
    // Keyboard scrolling while the tab (not the filter) has the keyboard.
    let canvas = env.id.with("viewer.canvas");
    let sid = look.id.with("scroll");
    let mut offset: Option<f32> = None;
    if ui.memory(|m| m.has_focus(canvas)) {
        let step = 48.0 * view.zoom;
        let page = (body.height() - 60.0).max(step);
        let cur: f32 = ui.data(|d| d.get_temp(sid)).unwrap_or(0.0);
        let d = ui.input(|i| {
            let mut d = 0.0;
            if i.key_pressed(Key::ArrowDown) {
                d += step;
            }
            if i.key_pressed(Key::ArrowUp) {
                d -= step;
            }
            if i.key_pressed(Key::PageDown) || (i.key_pressed(Key::Space) && !i.modifiers.shift) {
                d += page;
            }
            if i.key_pressed(Key::PageUp) || (i.key_pressed(Key::Space) && i.modifiers.shift) {
                d -= page;
            }
            if i.key_pressed(Key::Home) {
                d = f32::NEG_INFINITY;
            }
            if i.key_pressed(Key::End) {
                d = f32::INFINITY;
            }
            d
        });
        if d != 0.0 {
            offset = Some((cur + d).max(0.0));
        }
    }
    let now = cards(Some(view), model, ui, body, &look, out, offset, usize::MAX);
    ui.data_mut(|d| d.insert_temp(sid, now));
}

fn toolbar(view: &mut InfoView, model: &InfoDoc, ui: &mut Ui, r: Rect, env: &mut ViewEnv<'_>) {
    let p = env.p;
    ui.painter().rect_filled(r, CornerRadius::ZERO, p.bg_surface1);
    ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, p.border_subtle));
    let fid = env.id.with("info.filter");
    let fw = (r.width() * 0.4).clamp(140.0, 320.0);
    let glyph_r = Rect::from_min_size(pos2(r.left() + 10.0, r.center().y - 12.0), vec2(20.0, 24.0));
    ui.painter().text(glyph_r.center(), Align2::CENTER_CENTER, ph::FUNNEL, icons::font(14.0), p.text_tertiary);
    let fr = Rect::from_min_size(pos2(glyph_r.right() + 2.0, r.center().y - 12.0), vec2(fw, 24.0));
    if !view.source {
        let resp = widgets::field(ui, fr, fid, &mut view.filter, tr!("viewer-info-filter-hint"), false);
        env.focus.push(fid);
        if std::mem::take(&mut view.focus_filter) {
            resp.request_focus();
        }
        view.field_focus |= resp.has_focus();
        if resp.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            view.filter.clear();
        }
    } else {
        ui.painter().text(
            pos2(fr.left(), r.center().y),
            Align2::LEFT_CENTER,
            tr!("viewer-info-source-title"),
            crate::theme::font::semibold(12.5),
            p.text_primary,
        );
    }
    // Right: copy all, source toggle; then the card count.
    let mut x = r.right() - 8.0;
    let mut icon = |ui: &mut Ui, glyph: &str, tip: &str, on: bool| {
        let ir = Rect::from_min_size(pos2(x - 28.0, r.center().y - 13.0), vec2(28.0, 26.0));
        x -= 32.0;
        if on {
            ui.painter().rect_filled(ir, radius::same(radius::CONTROL), p.accent_subtle);
        }
        widgets::icon_at(ui, ir, env.id.with(("info.btn", glyph)), glyph, tip, true, p)
    };
    if icon(ui, ph::COPY, tr!("viewer-info-click-copy"), false) {
        let text = if view.source {
            model.source.clone().unwrap_or_default()
        } else {
            crate::editors::view::info::plain_text(model)
        };
        ui.ctx().copy_text(text);
    }
    if model.source.is_some() && icon(ui, ph::CODE, tr!("viewer-info-source-title"), view.source) {
        view.source = !view.source;
    }
    let count = tr!("viewer-info-sections", count = model.sections.len() as u64);
    let left = fr.right() + 12.0;
    if x - left > 60.0 {
        let g = crate::ui::widgets::trunc_galley(
            ui.painter(),
            &count,
            crate::theme::font::ui(12.0),
            p.text_tertiary,
            x - left - 8.0,
        );
        ui.painter().galley(pos2(x - 6.0 - g.size().x, r.center().y - g.size().y / 2.0), g, p.text_tertiary);
    }
}

fn source_view(ui: &mut Ui, body: Rect, src: &str, look: &Look<'_>) {
    let mut child = ui.new_child(UiBuilder::new().max_rect(body.shrink2(vec2(12.0, 8.0))));
    ScrollArea::both().id_salt(look.id.with("source")).auto_shrink([false, false]).show(&mut child, |ui| {
        let font = crate::theme::font::mono(look.sz(12.5));
        let g = ui.painter().layout_no_wrap(src.to_string(), font, look.p.text_primary);
        let (r, _) = ui.allocate_exact_size(g.size() + vec2(8.0, 8.0), Sense::hover());
        ui.painter().galley(r.min + vec2(4.0, 4.0), g, look.p.text_primary);
    });
}

/// The preview pane (`interactive`: Quick Look): the first cards, compact.
pub fn preview(ui: &mut Ui, rect: Rect, model: &InfoDoc, id: Id, p: &Palette, interactive: bool) {
    ui.painter().rect_filled(rect, CornerRadius::ZERO, p.bg_sunken);
    let look = Look { p, id: id.with("info.preview"), zoom: 1.0, compact: !interactive, interactive };
    let mut out = ViewOutput::default();
    let limit = if interactive { usize::MAX } else { 3 };
    cards(None, model, ui, rect, &look, &mut out, None, limit);
    if let Some(link) = out.open_link {
        // The preview has no link policy of its own: copy the link instead of opening it.
        ui.ctx().copy_text(link);
    }
}

/// "The … viewer is on its way" for `format`.
pub fn coming(ui: &Ui, rect: Rect, format: Format, p: &Palette) {
    super::message(ui, rect, ph::SEAL_CHECK, format.label(), &tr!("viewer-info-coming", format = format.label()), p);
}

/// The scrolling card column. `view: None` (the preview): nothing folds; `limit`: most
/// top-level cards drawn.
#[allow(clippy::too_many_arguments)]
fn cards(
    mut view: Option<&mut InfoView>,
    model: &InfoDoc,
    ui: &mut Ui,
    body: Rect,
    look: &Look<'_>,
    out: &mut ViewOutput,
    offset: Option<f32>,
    limit: usize,
) -> f32 {
    let q = view.as_ref().and_then(|v| query(&v.filter));
    let mut child = ui.new_child(UiBuilder::new().max_rect(body));
    let mut sa = ScrollArea::vertical().id_salt(look.id.with("scroll")).auto_shrink([false, false]);
    if let Some(o) = offset {
        sa = sa.vertical_scroll_offset(o);
    }
    let shown_out = sa.show_viewport(&mut child, |ui, viewport| {
        let pad = if look.compact { 8.0 } else { 16.0 };
        let w = (ui.available_width() - 2.0 * pad).clamp(120.0, COLUMN);
        let left = ui.max_rect().left() + ((ui.available_width() - w) / 2.0).max(pad);
        ui.add_space(pad * 0.75);
        let mut shown = 0usize;
        for (i, s) in model.sections.iter().enumerate() {
            let k = keep(s, q.as_deref());
            if k == Keep::None {
                continue;
            }
            if shown >= limit {
                let more = model.sections.len() - i;
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
                ui.painter().text(
                    pos2(left + 4.0, r.center().y),
                    Align2::LEFT_CENTER,
                    tr!("viewer-info-more-in-viewer", count = more as u64),
                    crate::theme::font::ui(look.sz(11.5)),
                    look.p.text_tertiary,
                );
                break;
            }
            shown += 1;
            card(view.as_deref_mut(), s, &[i], &k, ui, left, w, look, q.as_deref(), out);
            ui.add_space(if look.compact { 8.0 } else { 12.0 });
        }
        if shown == 0
            && let Some(q) = view.as_ref().map(|v| v.filter.clone())
        {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                tr!("viewer-info-no-matches", query = crate::formats::info::clean_max(&q, 64)),
                crate::theme::font::ui(13.0),
                look.p.text_secondary,
            );
        }
        for wmsg in &model.warnings {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
            let g = crate::ui::widgets::trunc_galley(
                ui.painter(),
                wmsg,
                crate::theme::font::ui(look.sz(12.0)),
                look.p.warning,
                w - 24.0,
            );
            ui.painter().text(
                pos2(left + 8.0, r.center().y),
                Align2::CENTER_CENTER,
                ph::WARNING,
                icons::font(12.0),
                look.p.warning,
            );
            ui.painter().galley(pos2(left + 20.0, r.center().y - g.size().y / 2.0), g, look.p.warning);
        }
        ui.add_space(pad);
        viewport.min.y
    });
    shown_out.inner
}

/// One row laid out: key galley, value galley, height.
struct RowLayout {
    key: std::sync::Arc<egui::Galley>,
    value: std::sync::Arc<egui::Galley>,
    h: f32,
}

#[allow(clippy::too_many_arguments)]
fn card(
    mut view: Option<&mut InfoView>,
    s: &InfoSection,
    path: &[usize],
    k: &Keep,
    ui: &mut Ui,
    left: f32,
    w: f32,
    look: &Look<'_>,
    q: Option<&str>,
    out: &mut ViewOutput,
) {
    let p = look.p;
    let collapsed = q.is_none() && view.as_ref().is_some_and(|v| v.is_collapsed(path));
    let head_h = look.sz(if look.compact { 30.0 } else { 38.0 });
    let key_w = (w * 0.3).clamp(90.0, look.sz(190.0));
    let inner = w - 28.0;
    let row_font = crate::theme::font::ui(look.sz(12.5));
    let mono_font = crate::theme::font::mono(look.sz(12.0));
    let photo_px = if s.photo.is_some() && !collapsed { look.sz(if look.compact { 48.0 } else { 72.0 }) } else { 0.0 };
    let photo_room = if photo_px > 0.0 { photo_px + 12.0 } else { 0.0 };
    let val_w = (inner - key_w - 12.0 - photo_room).max(60.0);

    // Which rows, laid out.
    let rows: Vec<(usize, &InfoRow)> = match k {
        Keep::Some { rows, .. } => rows.iter().map(|i| (*i, &s.rows[*i])).collect(),
        _ => s.rows.iter().enumerate().collect(),
    };
    let rows: Vec<(usize, &InfoRow)> = if look.compact { rows.into_iter().take(6).collect() } else { rows };
    let mut layouts = Vec::new();
    if !collapsed {
        for (_, r) in &rows {
            let kg = ui.painter().layout(r.key.clone(), crate::theme::font::ui(look.sz(12.0)), p.text_secondary, key_w);
            let font = if r.mono { mono_font.clone() } else { row_font.clone() };
            let link_room = if r.link && look.interactive { 26.0 } else { 0.0 };
            let vg = ui.painter().layout(r.value.clone(), font, look.tone(r.tone), val_w - link_room);
            let h = kg.size().y.max(vg.size().y) + look.sz(9.0);
            layouts.push(RowLayout { key: kg, value: vg, h });
        }
    }
    let rows_h: f32 = layouts.iter().map(|l| l.h).sum();
    let warn_h = if s.warning.is_some() && !collapsed { look.sz(28.0) } else { 0.0 };
    // Tree rows (visible ones).
    let mut tree_rows: Vec<(Vec<usize>, &InfoNode, usize)> = Vec::new();
    if !collapsed && !s.tree.is_empty() && (q.is_none() || matches!(k, Keep::All | Keep::Some { tree: true, .. })) {
        let cap = if look.compact { 8 } else { usize::MAX };
        for (i, n) in s.tree.iter().enumerate() {
            walk_tree(n, vec![i], 0, view.as_deref(), path, q, &mut tree_rows, cap, s.items);
        }
    }
    let tree_row_h = look.sz(24.0);
    let tree_h = if tree_rows.is_empty() { 0.0 } else { tree_rows.len() as f32 * tree_row_h + 6.0 };
    let body_h = if collapsed { 0.0 } else { (rows_h + tree_h + 6.0).max(photo_px + 8.0) + warn_h };
    let total = head_h + body_h;

    let (full, _) = ui.allocate_exact_size(vec2(ui.available_width(), total), Sense::hover());
    let r = Rect::from_min_size(pos2(left, full.top()), vec2(w, total));
    if !ui.is_rect_visible(r) {
        return;
    }
    let cid = look.id.with(("card", path));
    ui.painter().rect_filled(r, radius::same(p.radius(radius::CARD)), p.bg_surface1);
    ui.painter().rect_stroke(
        r,
        radius::same(p.radius(radius::CARD)),
        Stroke::new(1.0, p.border_subtle),
        StrokeKind::Inside,
    );

    // Header.
    let hr = Rect::from_min_size(r.min, vec2(w, head_h));
    let can_fold = view.is_some() && q.is_none();
    let hresp = ui.interact(hr, cid.with("head"), if can_fold { Sense::click() } else { Sense::hover() });
    crate::ui::a11y::button(&hresp, &s.title);
    if can_fold && hresp.hovered() {
        ui.painter().rect_filled(hr.shrink(1.0), radius::same(p.radius(radius::CARD)), p.bg_surface2);
    }
    let mut x = hr.left() + 12.0;
    if can_fold {
        let chev = if collapsed { ph::CARET_RIGHT } else { ph::CARET_DOWN };
        ui.painter().text(
            pos2(x + 6.0, hr.center().y),
            Align2::CENTER_CENTER,
            chev,
            icons::font(look.sz(11.0)),
            p.text_tertiary,
        );
        x += 16.0;
    }
    let glyph_color = match s.badge.as_ref().map(|b| b.tone) {
        Some(Tone::Danger) => p.danger,
        Some(Tone::Warning) => p.warning,
        _ if s.kind == SectionKind::PrivateKey => p.warning,
        _ => p.accent,
    };
    ui.painter().text(
        pos2(x + 9.0, hr.center().y),
        Align2::CENTER_CENTER,
        kind_glyph(s.kind),
        icons::font(look.sz(16.0)),
        glyph_color,
    );
    x += 26.0;
    // Badge on the right.
    let mut right = hr.right() - 12.0;
    if let Some(b) = &s.badge {
        let c = look.tone(b.tone);
        let g = ui.painter().layout_no_wrap(b.text.clone(), crate::theme::font::semibold(look.sz(11.0)), c);
        let br = Rect::from_min_size(
            pos2(right - g.size().x - 16.0, hr.center().y - g.size().y / 2.0 - 3.0),
            vec2(g.size().x + 16.0, g.size().y + 6.0),
        );
        let fill = if b.tone == Tone::Normal { p.bg_surface3 } else { c.gamma_multiply(0.16) };
        ui.painter().rect_filled(br, radius::same(radius::PILL), fill);
        ui.painter().galley(pos2(br.left() + 8.0, br.top() + 3.0), g, c);
        right = br.left() - 8.0;
    }
    let tg = crate::ui::widgets::trunc_galley(
        ui.painter(),
        &s.title,
        crate::theme::font::semibold(look.sz(if look.compact { 13.0 } else { 14.0 })),
        p.text_primary,
        (right - x).max(20.0),
    );
    ui.painter().galley(pos2(x, hr.center().y - tg.size().y / 2.0), tg, p.text_primary);
    if hresp.clicked()
        && let Some(v) = view.as_deref_mut()
    {
        v.toggle_section(path);
    }
    if collapsed {
        return;
    }
    ui.painter().hline((r.left() + 1.0)..=(r.right() - 1.0), hr.bottom(), Stroke::new(1.0, p.border_subtle));

    let mut y = hr.bottom() + 3.0;
    if let Some(wmsg) = &s.warning {
        let wr = Rect::from_min_size(pos2(r.left() + 8.0, y + 3.0), vec2(w - 16.0, warn_h - 6.0));
        ui.painter().rect_filled(wr, radius::same(radius::ROW), p.warning.gamma_multiply(0.12));
        ui.painter().text(
            pos2(wr.left() + 12.0, wr.center().y),
            Align2::CENTER_CENTER,
            ph::WARNING,
            icons::font(look.sz(12.0)),
            p.warning,
        );
        let g = crate::ui::widgets::trunc_galley(
            ui.painter(),
            wmsg,
            crate::theme::font::ui(look.sz(12.0)),
            p.text_primary,
            wr.width() - 32.0,
        );
        ui.painter().galley(pos2(wr.left() + 24.0, wr.center().y - g.size().y / 2.0), g, p.text_primary);
        y += warn_h;
    }
    // Photo, top right of the body.
    if let Some(ph_) = &s.photo {
        let pr = Rect::from_min_size(pos2(r.right() - 12.0 - photo_px, y + 4.0), vec2(photo_px, photo_px));
        paint_photo(ui, pr, ph_, cid, p);
    }
    let now = ui.input(|i| i.time);
    for ((idx, row), lay) in rows.iter().zip(layouts) {
        let rr = Rect::from_min_size(pos2(r.left() + 4.0, y), vec2(w - 8.0 - photo_room, lay.h));
        let rid = cid.with(("row", *idx));
        let resp = ui.interact(rr, rid, if look.interactive { Sense::click() } else { Sense::hover() });
        if look.interactive && resp.hovered() {
            ui.painter().rect_filled(rr, radius::same(radius::ROW), p.bg_surface2);
        }
        let ty = rr.top() + look.sz(4.5);
        ui.painter().galley(pos2(rr.left() + 10.0, ty), lay.key, p.text_secondary);
        let vx = rr.left() + 10.0 + key_w + 12.0;
        let vw = lay.value.size().x;
        ui.painter().galley(pos2(vx, ty), lay.value, look.tone(row.tone));
        if look.interactive {
            crate::ui::a11y::button(&resp, &format!("{}: {}", row.key, row.value));
            let mut opened = false;
            if row.link {
                let lr = Rect::from_min_size(pos2((vx + vw + 4.0).min(rr.right() - 26.0), ty - 3.0), vec2(22.0, 20.0));
                if widgets::icon_at(
                    ui,
                    lr,
                    rid.with("open"),
                    ph::ARROW_SQUARE_OUT,
                    tr!("viewer-info-open-link"),
                    true,
                    p,
                ) {
                    out.open_link = Some(row.value.trim().to_string());
                    opened = true;
                }
            }
            if resp.clicked() && !opened {
                ui.ctx().copy_text(row.value.clone());
                ui.data_mut(|d| d.insert_temp(rid.with("flash"), now));
            }
            let flash: Option<f64> = ui.data(|d| d.get_temp(rid.with("flash")));
            if let Some(t) = flash
                && now - t < FLASH_SECS
            {
                let g = ui.painter().layout_no_wrap(
                    tr!("viewer-info-copied").to_string(),
                    crate::theme::font::semibold(11.0),
                    p.on_accent(),
                );
                let br = Rect::from_min_size(
                    pos2(rr.right() - g.size().x - 22.0, rr.top() + 3.0),
                    vec2(g.size().x + 14.0, g.size().y + 4.0),
                );
                ui.painter().rect_filled(br, radius::same(radius::PILL), p.accent);
                ui.painter().galley(br.min + vec2(7.0, 2.0), g, p.on_accent());
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            } else if resp.hovered() {
                resp.on_hover_text(tr!("viewer-info-click-copy"));
            }
        }
        y += rr.height();
    }
    if !tree_rows.is_empty() {
        y += 4.0;
        for (node_path, n, depth) in tree_rows {
            let tr_ = Rect::from_min_size(pos2(r.left() + 4.0, y), vec2(w - 8.0, tree_row_h));
            y += tree_row_h;
            if !ui.is_rect_visible(tr_) {
                continue;
            }
            let tid = cid.with(("node", &node_path));
            // Name lists (`items`): only branches with children are folders.
            let dir = if s.items { !n.children.is_empty() } else { n.is_dir() };
            let resp = ui.interact(tr_, tid, if look.interactive { Sense::click() } else { Sense::hover() });
            if look.interactive && resp.hovered() {
                ui.painter().rect_filled(tr_, radius::same(radius::ROW), p.bg_surface2);
            }
            let x0 = tr_.left() + 10.0 + depth as f32 * look.sz(16.0);
            let open = view.as_ref().map_or(!s.items, |v| v.node_open_in(path, &node_path, s.items)) || q.is_some();
            if dir && !n.children.is_empty() {
                let chev = if open { ph::CARET_DOWN } else { ph::CARET_RIGHT };
                ui.painter().text(
                    pos2(x0 + 5.0, tr_.center().y),
                    Align2::CENTER_CENTER,
                    chev,
                    icons::font(look.sz(10.0)),
                    p.text_tertiary,
                );
            }
            let glyph = match (s.items, dir) {
                (true, true) => ph::BOOKS,
                (true, false) => ph::FUNCTION,
                (false, true) => ph::FOLDER_SIMPLE,
                (false, false) => ph::FILE,
            };
            let gc = if dir && !s.items { p.glyph_folder } else { p.text_secondary };
            ui.painter().text(
                pos2(x0 + 20.0, tr_.center().y),
                Align2::CENTER_CENTER,
                glyph,
                icons::font(look.sz(13.0)),
                gc,
            );
            let size = match (s.items, dir) {
                (true, true) => n.children.len().to_string(),
                (true, false) => String::new(),
                _ => soyuz_core::size::format_size(n.total(), soyuz_core::size::SizeStyle::Binary),
            };
            let sg = ui.painter().layout_no_wrap(size, crate::theme::font::numbers(look.sz(12.0)), p.text_secondary);
            let sx = tr_.right() - 10.0 - sg.size().x;
            let ng = crate::ui::widgets::trunc_galley(
                ui.painter(),
                &n.name,
                crate::theme::font::ui(look.sz(12.5)),
                p.text_primary,
                (sx - x0 - 40.0).max(20.0),
            );
            ui.painter().galley(pos2(x0 + 32.0, tr_.center().y - ng.size().y / 2.0), ng, p.text_primary);
            ui.painter().galley(pos2(sx, tr_.center().y - sg.size().y / 2.0), sg, p.text_secondary);
            if resp.clicked() {
                if dir && let Some(v) = view.as_deref_mut() {
                    v.toggle_node(path, &node_path);
                } else if !dir {
                    ui.ctx().copy_text(n.name.clone());
                }
            }
        }
    }
}

/// Visible tree rows: open folders' children, filter matches.
#[allow(clippy::too_many_arguments)]
fn walk_tree<'a>(
    n: &'a InfoNode,
    node_path: Vec<usize>,
    depth: usize,
    view: Option<&InfoView>,
    section: &[usize],
    q: Option<&str>,
    out: &mut Vec<(Vec<usize>, &'a InfoNode, usize)>,
    cap: usize,
    folded: bool,
) {
    if out.len() >= cap || q.is_some_and(|q| !node_matches(n, q)) {
        return;
    }
    let open = q.is_some() || view.map_or(!folded, |v| v.node_open_in(section, &node_path, folded));
    out.push((node_path.clone(), n, depth));
    if open {
        for (i, c) in n.children.iter().enumerate() {
            let mut cp = node_path.clone();
            cp.push(i);
            walk_tree(c, cp, depth + 1, view, section, q, out, cap, folded);
        }
    }
}

fn paint_photo(ui: &Ui, r: Rect, photo: &Photo, id: Id, p: &Palette) {
    let key = id.with("photo");
    let tex: Option<TextureHandle> = ui.data(|d| d.get_temp(key));
    let tex = match tex {
        Some(t) => t,
        None => {
            let img =
                egui::ColorImage::from_rgba_unmultiplied([photo.width as usize, photo.height as usize], &photo.rgba);
            let t = ui.ctx().load_texture(format!("info-photo-{key:?}"), img, egui::TextureOptions::LINEAR);
            ui.data_mut(|d| d.insert_temp(key, t.clone()));
            t
        }
    };
    let (w, h) = (photo.width.max(1) as f32, photo.height.max(1) as f32);
    let s = (r.width() / w).min(r.height() / h);
    let ir = Rect::from_center_size(r.center(), vec2(w * s, h * s));
    ui.painter().rect_filled(r, radius::same(radius::CARD), p.bg_surface2);
    egui::Image::new((tex.id(), ir.size())).corner_radius(radius::same(radius::CARD)).paint_at(ui, ir);
}
