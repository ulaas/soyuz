//! The Grid family's egui painters (owned by the grid family agent,
//! `docs/VIEWERS-CONTRACT.md`): [`show`] draws the viewer tab, [`preview`] the preview
//! pane / Quick Look, [`coming`] the "viewer on its way" card (kept for the frame's
//! `LoadError::Unsupported` path).
//!
//! The tab: the find / go-to bar when open, the formula bar (the cursor's reference and
//! its formula or value), the sheet itself and the sheet tabs with the selection's count
//! and sum. Only the rows and columns in view are painted; the header row and label
//! column (or the file's frozen panes) stay put while scrolling (`[viewers.grid]
//! frozen_header`). Columns take the file's widths, else fit their first rows' contents
//! up to `[viewers.grid] max_col_width`. The arrows move the cell cursor while the sheet
//! has the keyboard (Shift extends the selection); a click picks a cell, a drag a range,
//! a click on a column / row header the whole column / row.

use std::sync::Arc;

use egui::{Align2, CornerRadius, Event, EventFilter, Id, Key, Rect, Sense, Stroke, Ui, pos2, vec2};

use super::{ViewEnv, ViewOutput};
use crate::editors::view::ViewCfg;
use crate::editors::view::grid::{GridBar, GridView};
use crate::formats::Format;
use crate::formats::grid::{self, Cell, GridModel, SheetData, SheetKind, SheetStatus};
use crate::theme::Palette;
use crate::theme::icons::ph;
use crate::theme::tokens::radius;
use crate::ui::editors::widgets::{self, SCROLLBAR};

/// Unzoomed row height, header height and cell text size.
const ROW_H: f32 = 22.0;
const TEXT: f32 = 12.5;
/// The formula bar, find bar and sheet-tab strip.
const FORMULA_H: f32 = 30.0;
const BAR_H: f32 = 34.0;
const TABS_H: f32 = 28.0;
const SIDEBAR_W: f32 = 180.0;
/// Rows sampled for a column's automatic width.
const SAMPLE_ROWS: u32 = 300;
/// Selections up to this many rows get a count and sum.
const SUM_MAX_ROWS: u32 = 50_000;

/// Column widths of one sheet (unzoomed px), cached per sheet read.
#[derive(Clone)]
struct Widths {
    key: (usize, usize, u32),
    w: Arc<Vec<f32>>,
}

fn widths(ui: &Ui, id: Id, sheet: usize, d: &Arc<SheetData>, max_w: f32) -> Arc<Vec<f32>> {
    // A paged table (SQLite) keeps the widths of its first page read while scrolling on:
    // columns don't jump as later pages land.
    let read = if d.window.is_some() { d.cols as usize } else { Arc::as_ptr(d) as usize };
    let key = (sheet, read, max_w.to_bits());
    let cid = id.with("grid.widths");
    if let Some(w) = ui.data(|m| m.get_temp::<Widths>(cid)).filter(|w| w.key == key) {
        return w.w;
    }
    let n = d.cols.max(1) as usize;
    let mut chars = vec![0usize; n];
    // Named columns (databases) fit their name and type too.
    for (c, h) in d.columns.iter().enumerate().take(n) {
        chars[c] = h.name.chars().count().max(h.decl.chars().count()).min(60) + 2;
    }
    let first = d.window.map_or(0, |w| w.0);
    for e in d.entries() {
        if e.row >= first + SAMPLE_ROWS {
            break;
        }
        if let Some(c) = chars.get_mut(e.col as usize) {
            *c = (*c).max(e.cell.display().chars().count().min(200));
        }
    }
    let max_w = max_w.max(40.0);
    let w: Vec<f32> = (0..n)
        .map(|c| match d.col_width_chars(c as u32) {
            Some(x) if x <= 0.0 => 6.0,
            Some(x) => (x * 7.0 + 5.0).clamp(24.0, max_w.max(24.0)),
            None if chars[c] == 0 => 64.0_f32.min(max_w),
            None => (chars[c] as f32 * 7.8 + 18.0).clamp(40.0, max_w),
        })
        .collect();
    let w = Arc::new(w);
    ui.data_mut(|m| m.insert_temp(cid, Widths { key, w: w.clone() }));
    w
}

/// A cell's text for painting: one line, no control characters, bounded.
fn clean(s: &str) -> String {
    s.chars().take(2000).map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// A sum for the status line: integers plainly, else up to 6 decimals.
fn number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{n:.0}")
    } else {
        let s = format!("{n:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// What the painter may do.
struct Opts {
    zoom: f32,
    interactive: bool,
    /// The sheet has the keyboard (cursor drawn strong).
    focused: bool,
    /// Ask the canvas for the keyboard on a click.
    focus_id: Option<Id>,
}

/// The viewer tab with a loaded model.
pub fn show(
    view: &mut GridView,
    model: &GridModel,
    ui: &mut Ui,
    rect: Rect,
    env: &mut ViewEnv<'_>,
    out: &mut ViewOutput,
) {
    let _ = out;
    let p = env.p;
    view.prepare(model);
    if model.source.busy(view.sheet) {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
    }
    let cid = env.id.with("viewer.canvas");
    let find_id = env.id.with("grid.find");
    let goto_id = env.id.with("grid.goto");
    // The bar closed (Esc, a go-to that landed) while its field had the keyboard: the
    // sheet takes it back.
    let focused_now = ui.memory(|m| m.focused());
    if view.bar.is_none() && (focused_now == Some(find_id) || focused_now == Some(goto_id)) {
        ui.memory_mut(|m| m.request_focus(cid));
    }
    let mut r = rect;
    view.field_focus = false;
    if let Some(bar) = view.bar {
        let br = Rect::from_min_size(r.min, vec2(r.width(), BAR_H));
        r.min.y += BAR_H;
        find_bar(view, model, ui, br, bar, env, if bar == GridBar::Find { find_id } else { goto_id }, cid);
    }
    let fr = Rect::from_min_size(r.min, vec2(r.width(), FORMULA_H));
    r.min.y += FORMULA_H;
    let tabs = Rect::from_min_max(pos2(r.left(), r.bottom() - TABS_H), r.max);
    r.max.y -= TABS_H;
    if view.sidebar && r.width() > SIDEBAR_W * 2.0 {
        let sr = Rect::from_min_max(r.min, pos2(r.left() + SIDEBAR_W, r.bottom()));
        r.min.x += SIDEBAR_W;
        sidebar(view, model, ui, sr, env.id, p);
    }
    let focused = ui.memory(|m| m.has_focus(cid));
    let data = view.data(model);
    formula_bar(view, data.as_deref(), ui, fr, p);
    match &data {
        Some(d) => {
            if focused {
                ui.memory_mut(|m| {
                    m.set_focus_lock_filter(
                        cid,
                        EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: false },
                    )
                });
                keys(view, model, ui);
            }
            let opts = Opts { zoom: view.zoom, interactive: true, focused, focus_id: Some(cid) };
            sheet(view, d, ui, r, env.id, p, &opts);
        }
        None => sheet_state(view, model, ui, r, p),
    }
    tab_strip(view, model, data.as_deref(), ui, tabs, env.id, p, true);
}

/// The preview pane (`interactive`: Quick Look): the first sheet, scrollable in Quick Look.
pub fn preview(ui: &mut Ui, rect: Rect, model: &GridModel, id: Id, p: &Palette, interactive: bool) {
    let vid = id.with("grid.preview.view");
    let mut view = ui.data(|m| m.get_temp::<GridView>(vid)).unwrap_or_else(|| GridView::new(&ViewCfg::default()));
    view.prepare(model);
    if model.source.busy(view.sheet) {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
    }
    ui.painter().rect_filled(rect, CornerRadius::ZERO, p.bg_sunken);
    let many = model.source.sheets().len() > 1;
    let mut r = rect;
    let tabs = Rect::from_min_max(pos2(r.left(), r.bottom() - TABS_H), r.max);
    if many || interactive {
        r.max.y -= TABS_H;
    }
    let data = view.data(model);
    match &data {
        Some(d) => {
            let opts = Opts { zoom: 0.92, interactive, focused: false, focus_id: None };
            sheet(&mut view, d, ui, r, id, p, &opts);
        }
        None => sheet_state(&view, model, ui, r, p),
    }
    if many || interactive {
        tab_strip(&mut view, model, data.as_deref(), ui, tabs, id, p, interactive);
    }
    ui.data_mut(|m| m.insert_temp(vid, view));
}

/// "The … viewer is on its way" for `format`.
pub fn coming(ui: &Ui, rect: Rect, format: Format, p: &Palette) {
    super::message(ui, rect, ph::TABLE, format.label(), &tr!("viewer-grid-coming", format = format.label()), p);
}

/// The shown sheet is still being read, or failed.
fn sheet_state(view: &GridView, model: &GridModel, ui: &Ui, r: Rect, p: &Palette) {
    let name = model.source.sheets().get(view.sheet).map(|s| clean(&s.name)).unwrap_or_default();
    match model.source.status(view.sheet) {
        SheetStatus::Failed(e) => {
            let body = tr!("viewer-grid-sheet-failed", sheet = name.as_str(), error = clean(&e));
            super::message(ui, r, ph::WARNING, &name, &body, p);
        }
        _ => {
            crate::ui::widgets::spinner(ui, r.center(), 12.0, p.accent);
            ui.painter().text(
                r.center() + vec2(0.0, 28.0),
                Align2::CENTER_TOP,
                tr!("viewer-grid-sheet-loading", sheet = name.as_str()),
                crate::theme::font::ui(12.5),
                p.text_secondary,
            );
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
}

/// The sheet's keys while it has the keyboard: cursor movement and selection.
fn keys(view: &mut GridView, model: &GridModel, ui: &Ui) {
    let events: Vec<(Key, egui::Modifiers)> = ui.input(|i| {
        i.events
            .iter()
            .filter_map(|e| match e {
                Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                _ => None,
            })
            .collect()
    });
    for (key, mods) in events {
        let nav = matches!(
            key,
            Key::ArrowUp
                | Key::ArrowDown
                | Key::ArrowLeft
                | Key::ArrowRight
                | Key::PageUp
                | Key::PageDown
                | Key::Home
                | Key::End
                | Key::Enter
                | Key::Tab
        );
        if let (true, Some(k)) = (nav, crate::ui::keys::key_name(key)) {
            view.key(k, crate::ui::keys::mods(mods), Some(model), 0);
        }
    }
}

/// The find / go-to bar.
#[allow(clippy::too_many_arguments)]
fn find_bar(
    view: &mut GridView,
    model: &GridModel,
    ui: &mut Ui,
    r: Rect,
    bar: GridBar,
    env: &mut ViewEnv<'_>,
    fid: Id,
    cid: Id,
) {
    let p = env.p;
    ui.painter().rect_filled(r, CornerRadius::ZERO, p.bg_surface2.gamma_multiply(0.5));
    let field_w = (r.width() - 240.0).clamp(110.0, 360.0);
    let fr = Rect::from_min_size(pos2(r.left() + 8.0, r.center().y - 12.0), vec2(field_w, 24.0));
    let (text, hint) = match bar {
        GridBar::Find => (&mut view.query, tr!("viewer-grid-find-hint")),
        GridBar::GoTo => (&mut view.goto_text, tr!("viewer-grid-goto-hint")),
    };
    let before = text.clone();
    let resp = widgets::field(ui, fr, fid, text, hint, bar == GridBar::GoTo);
    let changed = *text != before;
    env.focus.push(fid);
    if std::mem::take(&mut view.bar_focus) {
        resp.request_focus();
        if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), fid) {
            let n = text.chars().count();
            st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(n),
            )));
            st.store(ui.ctx(), fid);
        }
    }
    view.goto_fresh = false;
    view.field_focus = resp.has_focus();
    if changed && bar == GridBar::Find {
        view.find_incremental(model);
    }
    if (resp.has_focus() || resp.lost_focus()) && ui.input(|i| i.key_pressed(Key::Enter)) {
        let back = ui.input(|i| i.modifiers.shift);
        view.submit(model, back);
        if view.bar.is_some() {
            resp.request_focus();
        } else {
            ui.memory_mut(|m| m.request_focus(cid));
        }
    }
    let right = r.right() - 8.0;
    let ir = |i: f32| Rect::from_min_size(pos2(right - 26.0 * (i + 1.0), r.center().y - 12.0), vec2(24.0, 24.0));
    let id = env.id.with("grid.bar");
    let mut x_end = ir(0.0).left();
    if widgets::icon_at(ui, ir(0.0), id.with("close"), ph::X, tr!("editors-find-close"), true, p) {
        view.close_bars();
        ui.memory_mut(|m| m.request_focus(cid));
    }
    if bar == GridBar::Find {
        let any = !view.query.is_empty();
        if widgets::icon_at(ui, ir(1.0), id.with("next"), ph::ARROW_DOWN, tr!("editors-find-next"), any, p) {
            view.find_step(model, true);
        }
        if widgets::icon_at(ui, ir(2.0), id.with("prev"), ph::ARROW_UP, tr!("editors-find-prev"), any, p) {
            view.find_step(model, false);
        }
        x_end = ir(2.0).left();
    }
    if let Some(n) = &view.note {
        let room = (x_end - fr.right() - 20.0).max(0.0);
        if room > 20.0 {
            let g = crate::ui::widgets::trunc_galley(ui.painter(), n, crate::theme::font::ui(11.5), p.warning, room);
            ui.painter().galley(pos2(fr.right() + 10.0, r.center().y - g.size().y / 2.0), g, p.warning);
        }
    }
    ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, p.border_subtle));
}

/// The formula bar: the cursor's reference, then its formula (or value).
fn formula_bar(view: &GridView, d: Option<&SheetData>, ui: &Ui, r: Rect, p: &Palette) {
    let painter = ui.painter_at(r);
    painter.rect_filled(r, CornerRadius::ZERO, p.bg_surface1);
    let ((r0, c0), (r1, c1)) = view.selection();
    let named = d.and_then(|d| d.columns.get(view.cursor.1 as usize));
    let rf = if let (true, Some(h)) = ((r0, c0) == (r1, c1), named) {
        // A database column: its name and the row number.
        format!("{} · {}", clean(&h.name), u64::from(view.cursor.0) + 1)
    } else if (r0, c0) == (r1, c1) {
        grid::cell_ref(view.cursor.0, view.cursor.1)
    } else {
        format!("{}:{}", grid::cell_ref(r0, c0), grid::cell_ref(r1, c1))
    };
    let box_w = if named.is_some() { 150.0 } else { 96.0 };
    let box_r = Rect::from_min_size(pos2(r.left() + 8.0, r.center().y - 11.0), vec2(box_w, 22.0));
    painter.rect_filled(box_r, radius::same(radius::CONTROL), p.bg_surface2);
    let g = crate::ui::widgets::trunc_galley(
        &painter,
        &rf,
        crate::theme::font::numbers(12.0),
        p.text_primary,
        box_r.width() - 12.0,
    );
    painter.galley(pos2(box_r.left() + 6.0, box_r.center().y - g.size().y / 2.0), g, p.text_primary);
    let (cr, cc) = view.cursor;
    let formula = d.and_then(|d| d.formula(cr, cc));
    let x = box_r.right() + 10.0;
    painter.text(
        pos2(x, r.center().y),
        Align2::LEFT_CENTER,
        "fx",
        crate::theme::font::semibold(12.0),
        if formula.is_some() { p.accent } else { p.text_tertiary },
    );
    let x = x + 24.0;
    painter.vline(x - 6.0, r.y_range().shrink(7.0), Stroke::new(1.0, p.border_subtle));
    let content = match (formula, d.and_then(|d| d.get(cr, cc))) {
        (Some(f), _) => clean(f),
        (None, Some(c)) => clean(&c.display()),
        (None, None) => String::new(),
    };
    let font = if formula.is_some() { crate::theme::font::mono(12.0) } else { crate::theme::font::ui(12.5) };
    let g =
        crate::ui::widgets::trunc_galley(&painter, &content, font, p.text_primary, (r.right() - x - 10.0).max(10.0));
    painter.galley(pos2(x, r.center().y - g.size().y / 2.0), g, p.text_primary);
    painter.hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, p.border_subtle));
}

/// The sheet list (`ViewerToggleSidebar`).
fn sidebar(view: &mut GridView, model: &GridModel, ui: &mut Ui, r: Rect, id: Id, p: &Palette) {
    ui.painter().rect_filled(r, CornerRadius::ZERO, p.bg_surface1);
    let title =
        if model.format == Format::Sqlite { tr!("viewer-grid-sqlite-objects") } else { tr!("viewer-grid-sheets") };
    ui.painter().text(
        pos2(r.left() + 12.0, r.top() + 14.0),
        Align2::LEFT_CENTER,
        title,
        crate::theme::font::semibold(11.5),
        p.text_secondary,
    );
    let mut y = r.top() + 28.0;
    let mut pick = None;
    for (i, s) in model.source.sheets().iter().enumerate() {
        if y + 26.0 > r.bottom() {
            break;
        }
        let row = Rect::from_min_size(pos2(r.left() + 6.0, y), vec2(r.width() - 12.0, 26.0));
        let resp = ui.interact(row, id.with(("grid.sheet.side", i)), Sense::click());
        let name = clean(&s.name);
        crate::ui::a11y::button(&resp, &tr!("viewer-grid-sheet-tab", name = name.as_str()));
        let on = i == view.sheet;
        if on || resp.hovered() {
            let fill = if on { p.accent_subtle } else { p.bg_surface2 };
            ui.painter().rect_filled(row, radius::same(radius::CONTROL), fill);
        }
        let color = if on {
            p.accent
        } else if s.hidden {
            p.text_tertiary
        } else {
            p.text_primary
        };
        let label = if s.hidden { format!("{name} ({})", tr!("viewer-grid-hidden")) } else { name };
        // Database objects carry an icon: table, view or the schema.
        let icon = match s.kind {
            SheetKind::Sheet => None,
            SheetKind::Table => Some(ph::TABLE),
            SheetKind::View => Some(ph::EYE),
            SheetKind::Schema => Some(ph::CODE),
        };
        let mut tx = row.left() + 8.0;
        if let Some(icon) = icon {
            let ic = if on { p.accent } else { p.text_tertiary };
            ui.painter().text(pos2(tx, row.center().y), Align2::LEFT_CENTER, icon, crate::theme::icons::font(14.0), ic);
            tx += 20.0;
        }
        let g = crate::ui::widgets::trunc_galley(
            ui.painter(),
            &label,
            crate::theme::font::ui(12.5),
            color,
            row.right() - tx - 8.0,
        );
        ui.painter().galley(pos2(tx, row.center().y - g.size().y / 2.0), g, color);
        if resp.clicked() {
            pick = Some(i);
        }
        y += 28.0;
    }
    if let Some(i) = pick {
        view.select_sheet(model, i);
    }
    ui.painter().vline(r.right() - 0.5, r.y_range(), Stroke::new(1.0, p.border_subtle));
}

/// The sheet tabs and, on the right, the selection's size / count / sum or the sheet's size.
#[allow(clippy::too_many_arguments)]
fn tab_strip(
    view: &mut GridView,
    model: &GridModel,
    d: Option<&SheetData>,
    ui: &mut Ui,
    r: Rect,
    id: Id,
    p: &Palette,
    interactive: bool,
) {
    ui.painter().rect_filled(r, CornerRadius::ZERO, p.bg_surface1);
    ui.painter().hline(r.x_range(), r.top() + 0.5, Stroke::new(1.0, p.border_subtle));
    // The right side first: it decides how much room the tabs get.
    let mut status = d.map(|d| status_text(view, d)).unwrap_or_default();
    if d.is_some() && model.source.busy(view.sheet) {
        status = format!("{}  ·  {status}", tr!("viewer-grid-sqlite-reading"));
    }
    let sg = crate::ui::widgets::trunc_galley(
        ui.painter(),
        &status,
        crate::theme::font::numbers(11.5),
        p.text_secondary,
        (r.width() * 0.5).max(40.0),
    );
    let sx = r.right() - 10.0 - sg.size().x;
    ui.painter().galley(pos2(sx, r.center().y - sg.size().y / 2.0), sg, p.text_secondary);
    let warn = d.and_then(|d| {
        if d.truncated && model.format == Format::Sqlite {
            Some(tr!("viewer-grid-sqlite-too-many-rows"))
        } else if d.truncated {
            Some(tr!("viewer-grid-truncated"))
        } else if d.damaged {
            Some(tr!("viewer-grid-damaged"))
        } else {
            None
        }
    });
    let mut right_edge = sx - 12.0;
    if let Some(w) = warn {
        let room = (right_edge - r.left() - 160.0).clamp(0.0, 360.0);
        if room > 40.0 {
            let g = crate::ui::widgets::trunc_galley(ui.painter(), w, crate::theme::font::ui(11.5), p.warning, room);
            right_edge -= g.size().x + 8.0;
            ui.painter().galley(pos2(right_edge + 4.0, r.center().y - g.size().y / 2.0), g, p.warning);
        }
    }
    let clip = Rect::from_min_max(r.min, pos2(right_edge.max(r.left()), r.bottom()));
    let painter = ui.painter_at(clip);
    let mut x = r.left() + 6.0;
    let mut pick = None;
    for (i, s) in model.source.sheets().iter().enumerate() {
        if x > clip.right() {
            break;
        }
        let on = i == view.sheet;
        let name = clean(&s.name);
        let font = if on { crate::theme::font::semibold(12.0) } else { crate::theme::font::ui(12.0) };
        let color = if on {
            p.text_primary
        } else if s.hidden {
            p.text_tertiary
        } else {
            p.text_secondary
        };
        let g = crate::ui::widgets::trunc_galley(&painter, &name, font, color, 220.0);
        let tr_ = Rect::from_min_size(pos2(x, r.top() + 3.0), vec2(g.size().x + 20.0, r.height() - 6.0));
        if interactive {
            let resp = ui.interact(tr_.intersect(clip), id.with(("grid.tab", i)), Sense::click());
            crate::ui::a11y::toggle(&resp, &tr!("viewer-grid-sheet-tab", name = name.as_str()), on);
            if resp.hovered() && !on {
                painter.rect_filled(tr_, radius::same(radius::CONTROL), p.bg_surface2);
            }
            if resp.clicked() {
                pick = Some(i);
            }
        }
        if on {
            painter.rect_filled(tr_, radius::same(radius::CONTROL), p.bg_surface3);
            painter.hline(tr_.x_range().shrink(6.0), tr_.bottom() - 1.0, Stroke::new(2.0, p.accent));
        }
        painter.galley(pos2(x + 10.0, tr_.center().y - g.size().y / 2.0), g, color);
        x = tr_.right() + 2.0;
    }
    if let Some(i) = pick {
        view.select_sheet(model, i);
    }
}

fn status_text(view: &GridView, d: &SheetData) -> String {
    let ((r0, c0), (r1, c1)) = view.selection();
    if (r0, c0) == (r1, c1) {
        return tr!("viewer-grid-size", rows = d.rows.to_string(), cols = d.cols.to_string()).to_string();
    }
    let mut parts =
        vec![tr!("viewer-grid-selection", rows = (r1 - r0 + 1).to_string(), cols = (c1 - c0 + 1).to_string())];
    if r1 - r0 < SUM_MAX_ROWS {
        let (mut count, mut nums, mut sum) = (0u64, 0u64, 0.0f64);
        for row in r0..=r1.min(d.rows.saturating_sub(1)) {
            for e in d.row_cells(row) {
                if (c0..=c1).contains(&e.col) && !matches!(e.cell, Cell::Empty) {
                    count += 1;
                    if let Cell::Number(n) | Cell::Formatted(n, _) = e.cell {
                        nums += 1;
                        sum += n;
                    }
                }
            }
        }
        parts.push(tr!("viewer-grid-count", count = count.to_string()));
        if nums > 0 {
            parts.push(tr!("viewer-grid-sum", sum = number(sum)));
        }
    }
    parts.join("  ·  ")
}

/// Paint the sheet into `r`: headers, frozen rows / columns, cells, cursor and selection,
/// scrollbars; mouse and wheel when `opts.interactive`.
#[allow(clippy::too_many_arguments)]
fn sheet(view: &mut GridView, d: &Arc<SheetData>, ui: &mut Ui, r: Rect, id: Id, p: &Palette, opts: &Opts) {
    if r.width() < 40.0 || r.height() < 30.0 {
        return;
    }
    let z = opts.zoom.clamp(0.5, 3.0);
    let row_h = (ROW_H * z).round();
    // Database columns show their name, and their declared type under it.
    let named = !d.columns.is_empty();
    let typed = d.columns.iter().any(|c| !c.decl.is_empty());
    let head_h = (ROW_H * z * if typed { 1.75 } else { 1.0 }).round();
    let widths = widths(ui, id, view.sheet, d, view.max_col_width);
    let cw = |c: u32| widths.get(c as usize).copied().unwrap_or(64.0) * z;
    let (rows, cols) = (d.rows.max(1), d.cols.max(1));
    let (fr, fc) = view.frozen(d);
    // Areas: row-number gutter, column header, cells, scrollbars.
    let digits = (view.scroll.0 + 200).min(rows).max(1).to_string().len() as f32;
    let gutter = (digits * 7.5 * z + 16.0).max(36.0);
    let body = Rect::from_min_max(
        pos2(r.left() + gutter, r.top() + head_h),
        pos2(r.right() - SCROLLBAR, r.bottom() - SCROLLBAR),
    );
    if body.width() < 10.0 || body.height() < 10.0 {
        return;
    }
    let frozen_h = fr as f32 * row_h;
    let frozen_w: f32 = (0..fc).map(cw).sum();
    let scroll_rows = (((body.height() - frozen_h) / row_h).floor() as u32).max(1);
    view.page = scroll_rows;
    // Keep the scroll position valid and the cursor in view.
    view.scroll.0 = view.scroll.0.clamp(fr, rows.saturating_sub(1).max(fr));
    view.scroll.1 = view.scroll.1.clamp(fc, cols.saturating_sub(1).max(fc));
    if std::mem::take(&mut view.reveal) {
        let (cr, cc) = view.cursor;
        if cr >= fr {
            if cr < view.scroll.0 {
                view.scroll.0 = cr;
            } else if cr >= view.scroll.0 + scroll_rows {
                view.scroll.0 = cr + 1 - scroll_rows;
            }
        }
        if cc >= fc {
            let avail = body.width() - frozen_w;
            if cc < view.scroll.1 {
                view.scroll.1 = cc;
            } else {
                while view.scroll.1 < cc && (view.scroll.1..=cc).map(cw).sum::<f32>() > avail {
                    view.scroll.1 += 1;
                }
            }
        }
    }
    // Visible rows (y) and columns (x, width).
    let mut vis_rows: Vec<(u32, f32)> = (0..fr.min(rows)).map(|i| (i, body.top() + i as f32 * row_h)).collect();
    let mut y = body.top() + frozen_h;
    let mut row = view.scroll.0;
    while y < body.bottom() && row < rows {
        vis_rows.push((row, y));
        y += row_h;
        row += 1;
    }
    let mut vis_cols: Vec<(u32, f32, f32)> = Vec::new();
    let mut x = body.left();
    for c in 0..fc.min(cols) {
        vis_cols.push((c, x, cw(c)));
        x += cw(c);
    }
    let mut col = view.scroll.1;
    while x < body.right() && col < cols {
        vis_cols.push((col, x, cw(col)));
        x += cw(col);
        col += 1;
    }
    let shown_cols = vis_cols.iter().filter(|c| c.0 >= fc).count() as u32;
    // ---- input ----
    if opts.interactive {
        let resp = ui.interact(Rect::from_min_max(r.min, body.max), id.with("grid.sheet"), Sense::click_and_drag());
        if let Some(pos) = resp.interact_pointer_pos()
            && (resp.drag_started() || resp.clicked() || resp.dragged())
        {
            if let Some(fid) = opts.focus_id
                && (resp.drag_started() || resp.clicked())
            {
                ui.memory_mut(|m| m.request_focus(fid));
            }
            let hit_row = vis_rows.iter().rev().find(|(_, y)| pos.y >= *y).map(|(r, _)| *r);
            let hit_col = vis_cols.iter().find(|(_, x, w)| pos.x >= *x && pos.x < x + w).map(|(c, _, _)| *c);
            let shift = ui.input(|i| i.modifiers.shift);
            let start = resp.drag_started() || resp.clicked();
            let extend = !start || shift;
            match (pos.y < body.top(), pos.x < body.left(), hit_row, hit_col) {
                // The corner: everything.
                (true, true, _, _) if start => {
                    view.set_cursor(0, 0, false);
                    view.set_cursor(rows - 1, cols - 1, true);
                }
                // A column header: the column.
                (true, false, _, Some(c)) => {
                    if start && !shift {
                        view.set_cursor(0, c, false);
                    }
                    view.set_cursor(rows - 1, c, true);
                }
                // A row number: the row.
                (false, true, Some(rw), _) => {
                    if start && !shift {
                        view.set_cursor(rw, 0, false);
                    }
                    view.set_cursor(rw, cols - 1, true);
                }
                (false, false, Some(rw), Some(c)) => view.set_cursor(rw, c, extend),
                _ => {}
            }
            view.reveal = resp.dragged() && !body.contains(pos);
        }
        if resp.hovered() {
            let (dx, dy) = ui.input(|i| (i.smooth_scroll_delta.x, i.smooth_scroll_delta.y));
            let acc_id = id.with("grid.wheel");
            let mut acc: egui::Vec2 = ui.data(|m| m.get_temp(acc_id)).unwrap_or_default();
            acc += vec2(dx, dy);
            let step_y = (acc.y / row_h).trunc();
            if step_y != 0.0 {
                acc.y -= step_y * row_h;
                let n = step_y.abs() as u32;
                view.scroll.0 = if step_y > 0.0 {
                    view.scroll.0.saturating_sub(n).max(fr)
                } else {
                    (view.scroll.0 + n).min(rows.saturating_sub(1).max(fr))
                };
            }
            let step_x = (acc.x / 64.0).trunc();
            if step_x != 0.0 {
                acc.x -= step_x * 64.0;
                let n = step_x.abs() as u32;
                view.scroll.1 = if step_x > 0.0 {
                    view.scroll.1.saturating_sub(n).max(fc)
                } else {
                    (view.scroll.1 + n).min(cols.saturating_sub(1).max(fc))
                };
            }
            ui.data_mut(|m| m.insert_temp(acc_id, acc));
        }
    }
    // ---- paint ----
    let painter = ui.painter_at(r);
    painter.rect_filled(r, CornerRadius::ZERO, p.bg_window);
    let ((s_r0, s_c0), (s_r1, s_c1)) = view.selection();
    let (cr, cc) = view.cursor;
    let text_font = crate::theme::font::ui(TEXT * z);
    let num_font = crate::theme::font::numbers(TEXT * z);
    let head_font = crate::theme::font::ui(11.5 * z);
    let grid_line = Stroke::new(1.0, p.border_subtle.gamma_multiply(0.7));
    // Header row and gutter backgrounds.
    painter.rect_filled(Rect::from_min_max(r.min, pos2(body.right(), body.top())), CornerRadius::ZERO, p.bg_surface2);
    painter.rect_filled(
        Rect::from_min_max(pos2(r.left(), body.top()), pos2(body.left(), body.bottom())),
        CornerRadius::ZERO,
        p.bg_surface2,
    );
    // Frozen rows / columns get a quiet tint.
    if fr > 0 {
        let fr_rect = Rect::from_min_max(body.min, pos2(body.right(), body.top() + frozen_h));
        painter.rect_filled(fr_rect, CornerRadius::ZERO, p.bg_surface1);
    }
    if fc > 0 {
        let fc_rect = Rect::from_min_max(body.min, pos2(body.left() + frozen_w, body.bottom()));
        painter.rect_filled(fc_rect, CornerRadius::ZERO, p.bg_surface1);
    }
    // Selection fill.
    let sel_many = (s_r0, s_c0) != (s_r1, s_c1);
    if sel_many {
        for &(rw, y) in &vis_rows {
            if !(s_r0..=s_r1).contains(&rw) {
                continue;
            }
            for &(c, x, w) in &vis_cols {
                if (s_c0..=s_c1).contains(&c) {
                    let cell = Rect::from_min_size(pos2(x, y), vec2(w, row_h)).intersect(body);
                    painter.rect_filled(cell, CornerRadius::ZERO, p.accent_subtle);
                }
            }
        }
    }
    // Grid lines.
    for &(_, x, w) in &vis_cols {
        painter.vline(x + w - 0.5, pos2(0.0, r.top()).y..=body.bottom(), grid_line);
    }
    for &(_, y) in &vis_rows {
        painter.hline(r.left()..=body.right(), y + row_h - 0.5, grid_line);
    }
    // Column letters and row numbers.
    for &(c, x, w) in &vis_cols {
        let on = (s_c0..=s_c1).contains(&c);
        let hr = Rect::from_min_size(pos2(x, r.top()), vec2(w, head_h));
        if on {
            painter.rect_filled(hr, CornerRadius::ZERO, p.accent_subtle);
        }
        if w > 12.0 && named {
            let hp = painter.with_clip_rect(hr.intersect(r).shrink2(vec2(1.0, 0.0)));
            let pad = 6.0 * z;
            let head = d.columns.get(c as usize);
            let name = head.map(|h| clean(&h.name)).unwrap_or_else(|| grid::col_name(c));
            let color = if on { p.accent } else { p.text_secondary };
            let g = crate::ui::widgets::trunc_galley(
                &hp,
                &name,
                crate::theme::font::semibold(11.5 * z),
                color,
                (w - 2.0 * pad).max(4.0),
            );
            let decl = head.map(|h| clean(&h.decl)).filter(|t| !t.is_empty());
            let ny = if typed { hr.top() + head_h * 0.36 } else { hr.center().y };
            hp.galley(pos2(hr.left() + pad, ny - g.size().y / 2.0), g, color);
            if let Some(t) = decl {
                let tg = crate::ui::widgets::trunc_galley(
                    &hp,
                    &t.to_uppercase(),
                    crate::theme::font::ui(10.0 * z),
                    p.text_tertiary,
                    (w - 2.0 * pad).max(4.0),
                );
                hp.galley(pos2(hr.left() + pad, hr.top() + head_h * 0.72 - tg.size().y / 2.0), tg, p.text_tertiary);
            }
        } else if w > 12.0 {
            let color = if on { p.accent } else { p.text_tertiary };
            painter.with_clip_rect(hr.intersect(r)).text(
                hr.center(),
                Align2::CENTER_CENTER,
                grid::col_name(c),
                head_font.clone(),
                color,
            );
        }
    }
    for &(rw, y) in &vis_rows {
        let on = (s_r0..=s_r1).contains(&rw);
        let hr = Rect::from_min_size(pos2(r.left(), y), vec2(gutter, row_h));
        if on {
            painter.rect_filled(hr, CornerRadius::ZERO, p.accent_subtle);
        }
        let color = if on { p.accent } else { p.text_tertiary };
        painter.text(
            pos2(hr.right() - 8.0, hr.center().y),
            Align2::RIGHT_CENTER,
            (rw + 1).to_string(),
            head_font.clone(),
            color,
        );
    }
    // Cells.
    for &(rw, y) in &vis_rows {
        let header_row = rw < fr;
        let (first, last) = (vis_cols.first().map_or(0, |c| c.0), vis_cols.last().map_or(0, |c| c.0));
        for e in d.row_cells(rw) {
            if e.col < first.min(fc) || e.col > last {
                continue;
            }
            let Some(&(_, x, w)) = vis_cols.iter().find(|c| c.0 == e.col) else { continue };
            if w < 8.0 {
                continue;
            }
            let cell = Rect::from_min_size(pos2(x, y), vec2(w, row_h));
            let text = clean(&e.cell.display());
            if text.is_empty() {
                continue;
            }
            let (font, color, align) = match &e.cell {
                Cell::Error(_) => (text_font.clone(), p.danger, Align2::CENTER_CENTER),
                Cell::Null => (text_font.clone(), p.text_tertiary, Align2::LEFT_CENTER),
                Cell::Blob(_) => (crate::theme::font::mono(TEXT * z * 0.92), p.text_secondary, Align2::LEFT_CENTER),
                Cell::Bool(_) => (num_font.clone(), p.text_primary, Align2::CENTER_CENTER),
                c if c.is_numeric() => (num_font.clone(), p.text_primary, Align2::RIGHT_CENTER),
                _ if header_row || e.col < fc => {
                    (crate::theme::font::semibold(TEXT * z), p.text_primary, Align2::LEFT_CENTER)
                }
                _ => (text_font.clone(), p.text_primary, Align2::LEFT_CENTER),
            };
            let pad = 5.0 * z;
            let g = crate::ui::widgets::trunc_galley(&painter, &text, font, color, w - 2.0 * pad);
            let gx = match align {
                Align2::RIGHT_CENTER => cell.right() - pad - g.size().x,
                Align2::CENTER_CENTER => cell.center().x - g.size().x / 2.0,
                _ => cell.left() + pad,
            };
            painter.with_clip_rect(cell.intersect(body)).galley(pos2(gx, cell.center().y - g.size().y / 2.0), g, color);
        }
    }
    // Frozen edges.
    if fr > 0 {
        painter.hline(r.left()..=body.right(), body.top() + frozen_h - 0.5, Stroke::new(1.5, p.border_strong));
    }
    if fc > 0 {
        painter.vline(body.left() + frozen_w - 0.5, r.top()..=body.bottom(), Stroke::new(1.5, p.border_strong));
    }
    painter.hline(r.left()..=body.right(), body.top() - 0.5, Stroke::new(1.0, p.border_strong));
    painter.vline(body.left() - 0.5, r.top()..=body.bottom(), Stroke::new(1.0, p.border_strong));
    // Selection outline and the cursor.
    let col_x = |c: u32| vis_cols.iter().find(|v| v.0 == c).map(|v| (v.1, v.2));
    let row_y = |rw: u32| vis_rows.iter().find(|v| v.0 == rw).map(|v| v.1);
    if sel_many {
        let top = vis_rows.iter().filter(|v| (s_r0..=s_r1).contains(&v.0)).map(|v| v.1).fold(f32::MAX, f32::min);
        let bottom =
            vis_rows.iter().filter(|v| (s_r0..=s_r1).contains(&v.0)).map(|v| v.1 + row_h).fold(f32::MIN, f32::max);
        let left = vis_cols.iter().filter(|v| (s_c0..=s_c1).contains(&v.0)).map(|v| v.1).fold(f32::MAX, f32::min);
        let right =
            vis_cols.iter().filter(|v| (s_c0..=s_c1).contains(&v.0)).map(|v| v.1 + v.2).fold(f32::MIN, f32::max);
        if top < bottom && left < right {
            let sr = Rect::from_min_max(pos2(left, top), pos2(right, bottom)).intersect(body);
            painter.rect_stroke(sr, CornerRadius::ZERO, Stroke::new(1.0, p.accent), egui::StrokeKind::Inside);
        }
    }
    if let (true, Some(y), Some((x, w))) = (opts.interactive, row_y(cr), col_x(cc)) {
        let cell = Rect::from_min_size(pos2(x, y), vec2(w, row_h)).intersect(body);
        let color = if opts.focused { p.accent } else { p.accent.gamma_multiply(0.55) };
        painter.rect_stroke(cell, CornerRadius::ZERO, Stroke::new(2.0, color), egui::StrokeKind::Inside);
    }
    if d.cell_count() == 0 {
        painter.text(
            body.center(),
            Align2::CENTER_CENTER,
            tr!("viewer-grid-empty-sheet"),
            crate::theme::font::ui(12.5),
            p.text_tertiary,
        );
    }
    // ---- scrollbars ----
    let vr = Rect::from_min_max(pos2(r.right() - SCROLLBAR, body.top()), pos2(r.right(), body.bottom()));
    let hr = Rect::from_min_max(pos2(body.left(), r.bottom() - SCROLLBAR), pos2(body.right(), r.bottom()));
    painter.rect_filled(
        Rect::from_min_max(pos2(body.right(), body.bottom()), r.max),
        CornerRadius::ZERO,
        p.bg_surface2,
    );
    if opts.interactive {
        let total_r = f64::from(rows.saturating_sub(fr).max(1));
        let before = f64::from(view.scroll.0 - fr);
        let mut pos = before;
        widgets::vscroll(ui, vr, id.with("grid.vs"), total_r, f64::from(scroll_rows), &mut pos, p);
        if pos != before {
            view.scroll.0 = (pos.round().max(0.0) as u32 + fr).min(rows.saturating_sub(1).max(fr));
        }
        let total_c = f64::from(cols.saturating_sub(fc).max(1));
        let before = f64::from(view.scroll.1 - fc);
        let mut pos = before;
        widgets::hscroll(ui, hr, id.with("grid.hs"), total_c, f64::from(shown_cols.max(1)), &mut pos, p);
        if pos != before {
            view.scroll.1 = (pos.round().max(0.0) as u32 + fc).min(cols.saturating_sub(1).max(fc));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_cleaning() {
        assert_eq!(number(6.0), "6");
        assert_eq!(number(0.1 + 0.2), "0.3");
        assert_eq!(number(-2.5), "-2.5");
        assert_eq!(clean("a\nb\u{1b}c"), "a b c");
    }
}
