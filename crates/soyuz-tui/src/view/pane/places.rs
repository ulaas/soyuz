//! The Trash and Computer pages (Phase T7 "places"): what a pane shows at `trash:` and
//! `computer:` instead of a listing, like the GUI's `ui/views/trash.rs` and
//! `ui/views/computer.rs`.
//!
//! - **Trash**: a header line (title, the core's summary of count / size / selection,
//!   `[Restore]` `[Delete permanently]` with a selection, `[Empty trash]` with items,
//!   `[Refresh]`), the column labels and one row per trashed item (name, original
//!   location, date deleted, size). The items, the selection and the worker that lists
//!   the bins are the core's `models::trash::TrashState`, shared with the GUI.
//! - **Computer**: a header line (title, `[Refresh]`) and one row per drive (the
//!   sidebar's drives, `services::places::drive_volumes`): name, a usage bar (`#` / `.`
//!   with ASCII icons, `█` / `░` otherwise, warning / danger colours like the GUI's),
//!   "free of total" and the filesystem. The volumes come from the core's places thread.
//!
//! - **Drive details** (`[sidebar] drive_details`): under the Computer list, the cursor
//!   drive's panel from the core's `models::drive_details::view` (the GUI's panel as
//!   lines: Volume / Drive / Health sections, the S.M.A.R.T. table or the NVMe log). The
//!   list takes a third of a tall pane at most; the panel scrolls on its own
//!   ([`Nav::detail_top`]). Panes under [`DETAILS_MIN_ROWS`] rows show the list only.
//!
//! Narrow panes drop columns (the rightmost detail first) and header buttons (Refresh
//! first); one or two rows still show the list. The cursor and scroll offset of each pane
//! live here ([`Nav`], per pane, kept while the pane exists), since neither page has
//! entries in the pane itself; `crate::input::list::places` moves them.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;

use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use soyuz_appcore::core::AppCore;
use soyuz_appcore::file_class::classify;
use soyuz_appcore::icon::IconId;
use soyuz_appcore::models::drive_details::{DetailsView, Tone};
use soyuz_appcore::models::trash::{self, TrashState};
use soyuz_appcore::services::places::{UsageLevel, drive_volumes, usage_level, used_share, volume_label};
use soyuz_appcore::state::pane::{Pane, PaneId};
use soyuz_appcore::tr;
use soyuz_core::config::Config;
use soyuz_core::{EntryInfo, Location, SizeStyle, format_size, format_time};
use soyuz_fs::{VolumeInfo, VolumeKind};

use super::{RowKind, fitted, put};
use crate::dialog::safe;
use crate::icons::{self, IconSet};
use crate::layout::{HitTarget, Hits, Regions};
use crate::theme::{Role, TuiTheme};
use crate::view::text;

/// Header button ids ([`HitTarget::PlacesButton`]).
pub mod button {
    /// Restore the selection (Trash).
    pub const RESTORE: u8 = 0;
    /// Delete the selection permanently, after the core's confirmation (Trash).
    pub const PURGE: u8 = 1;
    /// Empty the trash, after the core's confirmation.
    pub const EMPTY: u8 = 2;
    /// List the bins / volumes again.
    pub const REFRESH: u8 = 3;
    /// Eject the cursor's drive (Computer).
    pub const EJECT: u8 = 4;
}

/// The fewest list rows (below the header and labels) that still show the details panel.
pub const DETAILS_MIN_ROWS: u16 = 10;

/// Which page a pane shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Trash,
    Computer,
}

/// The page of `pane`, if it shows one.
pub fn page(pane: &Pane) -> Option<Page> {
    match pane.location {
        Location::Trash => Some(Page::Trash),
        Location::Computer => Some(Page::Computer),
        _ => None,
    }
}

/// The drives the Computer page lists (the sidebar's Drives).
pub fn drives(core: &AppCore) -> Cow<'_, [VolumeInfo]> {
    drive_volumes(&core.ui.volumes, &core.ui.cloud)
}

/// Rows of `page`.
pub fn len(core: &AppCore, page: Page) -> usize {
    match page {
        Page::Trash => core.fileops.trash.items.len(),
        Page::Computer => drives(core).len(),
    }
}

// ---------------------------------------------------------------------------------------
// Cursor and scroll per pane.

/// A pane's cursor row and scroll offset on its page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Nav {
    /// The page these belong to (another page starts over).
    pub page: Page,
    pub cursor: usize,
    /// First row shown.
    pub top: usize,
    /// Rows the list showed last frame (page up / down).
    pub rows: usize,
    /// Bring the cursor into view at the next [`prepare`].
    pub follow: bool,
    /// First line of the drive details in view (Computer).
    pub detail_top: usize,
    /// Where the details panel was last laid out: (first row, rows); rows 0: none.
    pub detail_area: (u16, u16),
}

thread_local! {
    static NAV: RefCell<HashMap<PaneId, Nav>> = RefCell::new(HashMap::new());
}

/// Pane `pane`'s state on `page` (a fresh one when it showed another page).
pub fn nav(pane: PaneId, page: Page) -> Nav {
    NAV.with_borrow(|m| m.get(&pane).copied().filter(|n| n.page == page).unwrap_or(Nav { page, ..Nav::default() }))
}

/// Change pane `pane`'s state on `page`.
pub fn update(pane: PaneId, page: Page, f: impl FnOnce(&mut Nav)) {
    let mut n = nav(pane, page);
    f(&mut n);
    NAV.with_borrow_mut(|m| m.insert(pane, n));
}

/// Clamp `n` to `len` rows with `rows` in view; the cursor comes into view when asked.
pub fn clamp(n: &mut Nav, len: usize, rows: usize) {
    n.rows = rows;
    n.cursor = n.cursor.min(len.saturating_sub(1));
    if std::mem::take(&mut n.follow) && rows > 0 {
        if n.cursor < n.top {
            n.top = n.cursor;
        } else if n.cursor >= n.top + rows {
            n.top = n.cursor + 1 - rows;
        }
    }
    n.top = n.top.min(len.saturating_sub(rows.max(1)));
}

/// Where a page's parts go in the pane rect `area`: the header line (two rows and up),
/// the column labels (four rows and up) and the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geom {
    pub header: Rect,
    pub labels: Rect,
    pub list: Rect,
}

/// [`geometry`] with the Computer page's details panel: the list keeps at most a third of
/// the rows (`len` drives, at least 3), the panel takes the rest below it. The panel's
/// rect is empty when off or when the pane is too short.
pub fn split(area: Rect, details: bool, len: usize) -> (Geom, Rect) {
    let mut g = geometry(area);
    let none = Rect::new(area.x, area.bottom(), area.width, 0);
    if !details || g.list.height < DETAILS_MIN_ROWS {
        return (g, none);
    }
    let cap = (g.list.height / 3).max(3);
    let list_h = u16::try_from(len.max(1)).unwrap_or(u16::MAX).min(cap);
    let d = Rect { y: g.list.y + list_h, height: g.list.height - list_h, ..g.list };
    g.list.height = list_h;
    (g, d)
}

/// Whether the Computer page shows the details panel (`[sidebar] drive_details`, drives
/// listed).
pub fn details_on(core: &AppCore) -> bool {
    core.config.sidebar.drive_details && !drives(core).is_empty()
}

pub fn geometry(area: Rect) -> Geom {
    let none = Rect::new(area.x, area.y, 0, 0);
    let header = if area.height >= 2 { Rect { height: 1, ..area } } else { none };
    let labels = if area.height >= 4 { Rect { y: area.y + 1, height: 1, ..area } } else { none };
    let used = header.height + labels.height;
    let list = Rect { y: area.y + used, height: area.height - used, ..area };
    Geom { header, labels, list }
}

/// Every frame before the model: clamp each drawn page's cursor and scroll to its rows,
/// drop the state of closed panes, and show the trash reader's notices (as the GUI's view
/// does).
pub fn prepare(core: &mut AppCore, regions: &Regions) {
    if let Some(t) = core.fileops.trash.take_notice() {
        core.ui.toasts.push(t);
    }
    let tab = core.ws.tab();
    for p in &regions.panes {
        let Some(pane) = tab.panes.get(p.index) else { continue };
        let Some(page) = page(pane) else { continue };
        let n = len(core, page);
        let (g, d) = split(p.rect, page == Page::Computer && details_on(core), n);
        let rows = usize::from(g.list.height);
        update(pane.id, page, |nav| {
            clamp(nav, n, rows);
            nav.detail_area = (d.y, d.height);
        });
        // The core reads the details of the drive under the cursor.
        if page == Page::Computer {
            let cursor = nav(pane.id, page).cursor;
            let mount = drives(core).get(cursor).map(|v| v.mount.clone());
            if mount != soyuz_appcore::models::drive_details::selected(pane.id) {
                soyuz_appcore::models::drive_details::select(pane.id, mount);
            }
        }
    }
    NAV.with_borrow_mut(|m| m.retain(|id, _| core.ws.find_pane(*id).is_some()));
}

// ---------------------------------------------------------------------------------------
// The model.

/// A header button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ButtonVm {
    pub id: u8,
    pub label: String,
    /// Drawn in the danger colour (delete, empty).
    pub danger: bool,
}

/// A column of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColVm {
    pub label: String,
    /// Share of the row's width (percent; the name column takes what is left).
    pub share: u16,
    /// Right-aligned (sizes).
    pub right: bool,
    /// Left out when the pane is narrower than this.
    pub min_width: u16,
}

/// A row: a trashed item or a drive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaceRow {
    /// Index in the trash items / drives.
    pub index: usize,
    pub icon: IconId,
    pub name: String,
    pub kind: RowKind,
    /// The text of each of [`PlacesVm::columns`] after the name (empty for the bar).
    pub cells: Vec<String>,
    /// The drive's usage bar (per mille used, level), shown in the first column after the
    /// name.
    pub usage: Option<(u16, UsageLevel)>,
    pub cursor: bool,
    pub selected: bool,
}

/// A page as drawn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlacesVm {
    pub page: Page,
    pub title: String,
    pub summary: String,
    /// Left to right; when the line is short the leftmost ones are left out first.
    pub buttons: Vec<ButtonVm>,
    /// The columns after the name, and the name's label first.
    pub name_label: String,
    pub columns: Vec<ColVm>,
    /// The rows in view (from `top`).
    pub rows: Vec<PlaceRow>,
    pub top: usize,
    pub total: usize,
    /// Shown instead of rows: (title, body, a failure).
    pub empty: Option<(String, String, bool)>,
    /// The pane has the keyboard.
    pub focused: bool,
    pub icons: IconSet,
    /// The Computer page's details panel of the cursor's drive.
    pub details: Option<DetailsVm>,
}

/// One line of the details panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DetailLine {
    /// A section's caption.
    Caption(String),
    /// `label   value`.
    Row {
        label: String,
        value: String,
        tone: Tone,
    },
    /// The S.M.A.R.T. table's column labels (and which are figures).
    Head(Vec<(String, bool)>),
    /// A table row; the tone colours the status (last) cell.
    Cells(Vec<String>, Tone),
    /// "Reading drive details…".
    Note(String),
    Blank,
}

/// The details panel as drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailsVm {
    pub title: String,
    pub lines: Vec<DetailLine>,
    pub top: usize,
}

/// The panel lines of the core's `view`.
pub fn details_vm(v: &DetailsView, top: usize) -> DetailsVm {
    let mut lines = Vec::new();
    for s in &v.sections {
        if !lines.is_empty() {
            lines.push(DetailLine::Blank);
        }
        lines.push(DetailLine::Caption(safe(&s.title)));
        for r in &s.rows {
            lines.push(DetailLine::Row { label: safe(&r.label), value: safe(&r.value), tone: r.tone });
        }
        if let Some(t) = &s.table {
            lines.push(DetailLine::Head(t.columns.iter().map(|c| (safe(&c.label), c.right)).collect()));
            for r in &t.rows {
                lines.push(DetailLine::Cells(r.cells.iter().map(|c| safe(c)).collect(), r.tone));
            }
        }
    }
    if let Some(st) = &v.status {
        lines.push(DetailLine::Blank);
        lines.push(DetailLine::Note(safe(st)));
    }
    DetailsVm { title: safe(&v.title), lines, top }
}

/// The model of `pane`'s page (`None`: it shows a listing).
pub fn vm(core: &AppCore, pane: &Pane, focused: bool) -> Option<PlacesVm> {
    let page = page(pane)?;
    let icons = IconSet::from_config(&core.config.tui);
    let n = nav(pane.id, page);
    Some(match page {
        Page::Trash => trash_vm(&core.fileops.trash, &core.config, n, focused, icons),
        Page::Computer => {
            let ds = drives(core);
            let mut m = computer_vm(&ds, n, focused, icons);
            if let Some(v) = ds.get(n.cursor) {
                let dv = soyuz_appcore::models::drive_details::view(v);
                if dv.ejectable {
                    let label = if dv.ejecting { tr!("drives-ejecting") } else { tr!("app-device-eject") };
                    m.buttons.insert(0, ButtonVm { id: button::EJECT, label: label.into(), danger: false });
                }
                if core.config.sidebar.drive_details {
                    m.details = Some(details_vm(&dv, n.detail_top));
                }
            }
            m
        }
    })
}

/// The Trash page of `ts`.
pub fn trash_vm(ts: &TrashState, config: &Config, n: Nav, focused: bool, icons: IconSet) -> PlacesVm {
    let general = &config.general;
    let mut buttons = Vec::new();
    if !ts.loading {
        buttons.push(ButtonVm { id: button::REFRESH, label: tr!("views-trash-refresh").into(), danger: false });
    }
    if !ts.selected.is_empty() {
        buttons.push(ButtonVm { id: button::RESTORE, label: tr!("views-trash-restore").into(), danger: false });
        buttons.push(ButtonVm { id: button::PURGE, label: tr!("views-trash-delete-permanently").into(), danger: true });
    }
    if !ts.items.is_empty() {
        buttons.push(ButtonVm { id: button::EMPTY, label: tr!("views-trash-empty-trash").into(), danger: true });
    }
    let empty = if let Some(e) = &ts.error {
        Some((tr!("views-trash-unreadable").to_string(), safe(e), true))
    } else if ts.items.is_empty() && ts.loaded {
        Some((tr!("views-trash-empty-title").to_string(), tr!("views-trash-empty-subtitle").to_string(), false))
    } else if ts.items.is_empty() {
        Some((tr!("views-trash-reading").to_string(), String::new(), false))
    } else {
        None
    };
    let rows = if empty.is_some() { &[][..] } else { visible(&ts.items, n) };
    let rows = rows
        .iter()
        .enumerate()
        .map(|(i, it)| {
            let index = n.top + i;
            let e = EntryInfo::minimal(trash::name_path(it), it.kind);
            let class = classify(&e);
            PlaceRow {
                index,
                icon: icons::class_icon(class),
                name: safe(&e.name),
                kind: RowKind::of(&e),
                cells: vec![
                    safe(&trash::origin(it)),
                    format_time(it.deleted_at, &general.date_format),
                    format_size(it.size, general.size_style),
                ],
                usage: None,
                cursor: index == n.cursor,
                selected: ts.is_selected(index),
            }
        })
        .collect();
    PlacesVm {
        page: Page::Trash,
        title: tr!("views-trash-title").into(),
        summary: ts.summary(general.size_style),
        buttons,
        name_label: soyuz_appcore::i18n::labels::column(soyuz_core::Column::Name).into(),
        columns: vec![
            ColVm { label: tr!("views-trash-col-original").into(), share: 38, right: false, min_width: 64 },
            ColVm { label: tr!("views-trash-col-deleted").into(), share: 18, right: false, min_width: 44 },
            ColVm {
                label: soyuz_appcore::i18n::labels::column(soyuz_core::Column::Size).into(),
                share: 14,
                right: true,
                min_width: 24,
            },
        ],
        rows,
        top: n.top,
        total: ts.items.len(),
        empty,
        focused,
        icons,
        details: None,
    }
}

/// The Computer page of `drives`; a Health column once a drive's health is known
/// (`models::disk_health`).
pub fn computer_vm(drives: &[VolumeInfo], n: Nav, focused: bool, icons: IconSet) -> PlacesVm {
    use soyuz_appcore::models::disk_health;
    let health_on = drives.iter().any(|v| disk_health::get(&v.mount).is_some() || disk_health::stuck(&v.mount));
    let rows = visible(drives, n)
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let index = n.top + i;
            let free = if v.total > 0 {
                tr!(
                    "views-computer-free-of",
                    free = format_size(v.free, SizeStyle::Decimal),
                    total = format_size(v.total, SizeStyle::Decimal)
                )
            } else {
                String::new()
            };
            let fs = if v.fs.is_empty() { tr!("views-computer-drive").to_string() } else { safe(&v.fs) };
            let mut cells = vec![String::new(), free, fs];
            if health_on {
                cells.push(match disk_health::get(&v.mount) {
                    Some(d) => safe(&disk_health::summary(&d)),
                    None if disk_health::stuck(&v.mount) => tr!("views-health-not-responding").to_string(),
                    None => String::new(),
                });
            }
            PlaceRow {
                index,
                icon: volume_icon(v),
                name: safe(&volume_label(v)),
                kind: RowKind::Dir,
                cells,
                usage: used_share(v).map(|u| ((u.clamp(0.0, 1.0) * 1000.0).round() as u16, usage_level(u))),
                cursor: index == n.cursor,
                selected: false,
            }
        })
        .collect();
    PlacesVm {
        page: Page::Computer,
        title: tr!("views-computer-title").into(),
        summary: String::new(),
        buttons: vec![ButtonVm { id: button::REFRESH, label: tr!("views-trash-refresh").into(), danger: false }],
        name_label: soyuz_appcore::i18n::labels::column(soyuz_core::Column::Name).into(),
        columns: computer_columns(health_on),
        rows,
        top: n.top,
        total: drives.len(),
        empty: drives.is_empty().then(|| (tr!("views-computer-looking").to_string(), String::new(), false)),
        focused,
        icons,
        details: None,
    }
}

/// The Computer page's columns after the name. With the Health column the others give way,
/// so the drive's name keeps its room.
fn computer_columns(health_on: bool) -> Vec<ColVm> {
    let (usage, free, fs) = if health_on { (16, 22, 11) } else { (22, 28, 12) };
    let mut c = vec![
        ColVm { label: tr!("tui-places-usage").into(), share: usage, right: false, min_width: 48 },
        ColVm { label: tr!("tui-places-free").into(), share: free, right: false, min_width: 30 },
        ColVm { label: tr!("tui-places-filesystem").into(), share: fs, right: false, min_width: 64 },
    ];
    if health_on {
        c.push(ColVm { label: tr!("views-health-column").into(), share: 25, right: false, min_width: 90 });
    }
    c
}

/// The icon of a drive (the GUI's glyphs, as far as the terminal sets have them).
fn volume_icon(v: &VolumeInfo) -> IconId {
    match v.kind {
        VolumeKind::Network => IconId::Globe,
        _ => IconId::HardDrive,
    }
}

/// The items of `all` in view.
fn visible<T>(all: &[T], n: Nav) -> &[T] {
    let start = n.top.min(all.len());
    let end = if n.rows == 0 { all.len() } else { (start + n.rows).min(all.len()) };
    &all[start..end]
}

// ---------------------------------------------------------------------------------------
// Drawing.

/// Draw page `m` of pane `pane` into `rect`.
pub fn draw(buf: &mut Buffer, rect: Rect, pane: PaneId, m: &PlacesVm, theme: &TuiTheme, hits: &mut Hits) {
    // Screen-reader mode (T8): no icons.
    let plain;
    let m = if theme.screen_reader() && m.icons != IconSet::Ascii {
        plain = PlacesVm { icons: IconSet::Ascii, ..m.clone() };
        &plain
    } else {
        m
    };
    hits.push(rect, HitTarget::PlacesArea { pane });
    if m.focused {
        hits.set_caret(Position { x: rect.x, y: rect.y });
    }
    buf.set_style(rect, theme.style(Role::Text));
    let (g, drect) = split(rect, m.details.is_some() && m.empty.is_none(), m.total);
    if let Some(d) = &m.details
        && !drect.is_empty()
    {
        draw_details(buf, drect, d, m.icons == IconSet::Ascii || theme.ascii_only(), theme);
    }
    draw_header(buf, g.header, pane, m, theme, hits);
    if let Some((title, body, failed)) = &m.empty {
        let area = Rect { y: g.labels.y, height: g.labels.height + g.list.height, ..g.list };
        draw_empty(buf, area, title, body, *failed, theme);
        return;
    }
    let cols = place_columns(&m.columns, rect, prefix_w(m.icons));
    if !g.labels.is_empty() {
        let style = theme.style(Role::Muted);
        put(buf, g.labels.x + prefix_w(m.icons), g.labels.y, &m.name_label, cols.name_w, style);
        for (c, (x, w)) in m.columns.iter().zip(&cols.cells) {
            if *w > 0 {
                cell(buf, *x, g.labels.y, *w, &c.label, c.right, style);
            }
        }
    }
    let ascii = m.icons == IconSet::Ascii || theme.ascii_only();
    for (line, row) in m.rows.iter().enumerate() {
        let Ok(dy) = u16::try_from(line) else { break };
        if dy >= g.list.height {
            break;
        }
        let r = Rect { y: g.list.y + dy, height: 1, ..g.list };
        let mark = if row.selected { "* " } else { "  " };
        let mark_style = if row.selected { theme.style(Role::Selected) } else { theme.style(Role::Muted) };
        put(buf, r.x, r.y, mark, r.width, mark_style);
        let mut x = r.x + 2.min(r.width);
        let end = r.x + (prefix_w(m.icons) + cols.name_w).min(r.width);
        let name_style = theme.style(Role::Text).patch(theme.style(if row.kind == RowKind::Dir {
            Role::Folder
        } else {
            Role::File
        }));
        if m.icons != IconSet::Ascii {
            put(buf, x, r.y, icons::glyph(row.icon, m.icons), end.saturating_sub(x), name_style);
            x = (x + 3).min(end);
        }
        let room = usize::from(end.saturating_sub(x));
        let label = match m.page {
            Page::Trash => fitted(&row.name, row.kind, room),
            Page::Computer => text::truncate_end(&row.name, room),
        };
        put(buf, x, r.y, &label, end.saturating_sub(x), name_style);
        for (i, (cx, w)) in cols.cells.iter().enumerate() {
            if *w == 0 {
                continue;
            }
            let (Some(c), Some(t)) = (m.columns.get(i), row.cells.get(i)) else { continue };
            // The bar goes in the first column only: another empty cell (a drive without
            // health data) stays blank.
            match row.usage.filter(|_| i == 0) {
                Some((used, level)) => usage_bar(buf, *cx, r.y, *w, used, level, ascii, theme),
                None => cell(buf, *cx, r.y, *w, t, c.right, theme.style(Role::Muted)),
            }
        }
        let mut style = Style::new();
        if row.selected {
            style = style.patch(theme.style(Role::Selected));
        }
        if row.cursor {
            style = style.patch(theme.style(if m.focused { Role::Cursor } else { Role::CursorInactive }));
        }
        buf.set_style(r, style);
        hits.push(r, HitTarget::PlacesRow { pane, index: row.index });
        if row.cursor && m.focused {
            hits.set_caret(Position { x: r.x, y: r.y });
        }
    }
}

/// ASCII stand-ins for the panel's few symbols (`°`, `—`) in the ASCII icon set.
fn fold(s: &str, ascii: bool) -> String {
    if ascii { s.replace('\u{b0}', "").replace('\u{2014}', "-") } else { s.to_string() }
}

fn tone_role(t: Tone) -> Role {
    match t {
        Tone::Plain => Role::Text,
        Tone::Good => Role::Success,
        Tone::Warning => Role::Warning,
        Tone::Bad => Role::Danger,
        Tone::Muted => Role::Muted,
    }
}

/// Widths of the S.M.A.R.T. table's columns in `w` cells (ID, attribute, current, worst,
/// threshold, raw, status); narrow panes drop worst and threshold (width 0).
fn table_widths(w: u16) -> [u16; 7] {
    let narrow = w < 64;
    let fixed: [u16; 7] = if narrow { [3, 0, 4, 0, 0, 14, 12] } else { [3, 0, 4, 4, 4, 22, 14] };
    let gaps = fixed.iter().filter(|x| **x > 0).count() as u16 + 1;
    let flex = w.saturating_sub(fixed.iter().sum::<u16>() + gaps).max(4);
    let mut out = fixed;
    out[1] = flex;
    out
}

/// The details panel in `r`: a rule with the drive's name, then the lines from `top`.
fn draw_details(buf: &mut Buffer, r: Rect, d: &DetailsVm, ascii: bool, theme: &TuiTheme) {
    if r.is_empty() {
        return;
    }
    let rule = if ascii { "-" } else { "\u{2500}" };
    let head = format!("{rule}{rule} {} ", fold(&d.title, ascii));
    let head = text::truncate_end(&head, usize::from(r.width));
    let hw = text::width(&head) as u16;
    put(buf, r.x, r.y, &head, r.width, theme.style(Role::Title).add_modifier(Modifier::BOLD));
    let rest = r.width.saturating_sub(hw);
    put(buf, r.x + hw, r.y, &rule.repeat(usize::from(rest)), rest, theme.style(Role::Border));
    let label_w = (r.width / 3).clamp(8, 32);
    let widths = table_widths(r.width.saturating_sub(1));
    for (i, line) in d.lines.iter().skip(d.top).enumerate() {
        let Ok(dy) = u16::try_from(i + 1) else { break };
        if dy >= r.height {
            break;
        }
        let y = r.y + dy;
        match line {
            DetailLine::Blank => {}
            DetailLine::Caption(c) => {
                put(
                    buf,
                    r.x + 1,
                    y,
                    &text::truncate_end(&fold(c, ascii), usize::from(r.width.saturating_sub(1))),
                    r.width.saturating_sub(1),
                    theme.style(Role::Accent).add_modifier(Modifier::BOLD),
                );
            }
            DetailLine::Row { label, value, tone } => {
                let lw = label_w.min(r.width.saturating_sub(3));
                cell(buf, r.x + 3, y, lw.saturating_sub(1), &fold(label, ascii), false, theme.style(Role::Muted));
                let vx = r.x + 3 + lw;
                let vw = r.right().saturating_sub(vx);
                cell(buf, vx, y, vw, &fold(value, ascii), false, theme.style(tone_role(*tone)));
            }
            DetailLine::Head(cols) => {
                let mut x = r.x + 1;
                for ((label, right), w) in cols.iter().zip(widths) {
                    if w == 0 {
                        continue;
                    }
                    let w = w.min(r.right().saturating_sub(x));
                    cell(
                        buf,
                        x,
                        y,
                        w,
                        &fold(label, ascii),
                        *right,
                        theme.style(Role::Muted).add_modifier(Modifier::BOLD),
                    );
                    x = x.saturating_add(w + 1);
                }
            }
            DetailLine::Cells(cells, tone) => {
                let mut x = r.x + 1;
                let last = cells.len().saturating_sub(1);
                for (i, (c, w)) in cells.iter().zip(widths).enumerate() {
                    if w == 0 {
                        continue;
                    }
                    let w = w.min(r.right().saturating_sub(x));
                    let right = i != 1 && i != last;
                    let role = if i == last {
                        tone_role(*tone)
                    } else if i == 0 {
                        Role::Muted
                    } else {
                        Role::Text
                    };
                    cell(buf, x, y, w, &fold(c, ascii), right, theme.style(role));
                    x = x.saturating_add(w + 1);
                }
            }
            DetailLine::Note(n) => {
                cell(buf, r.x + 1, y, r.width.saturating_sub(1), &fold(n, ascii), false, theme.style(Role::Muted));
            }
        }
    }
}

/// Lines of the details panel `d` that fit in `rows` rows (its rule takes one).
pub fn details_max_top(lines: usize, rows: u16) -> usize {
    lines.saturating_sub(usize::from(rows.saturating_sub(1)).max(1))
}

/// Cells taken by the mark and the icon in front of a name.
fn prefix_w(icons: IconSet) -> u16 {
    if icons == IconSet::Ascii { 2 } else { 5 }
}

/// Where the columns after the name go in a row `width` wide.
#[derive(Debug, PartialEq, Eq)]
struct Placed {
    name_w: u16,
    /// (screen column, width) per column; width 0: left out.
    cells: Vec<(u16, u16)>,
}

/// Place `columns` in rows as wide as `row`, from its left edge.
fn place_columns(columns: &[ColVm], row: Rect, prefix: u16) -> Placed {
    let width = row.width;
    let widths: Vec<u16> = columns
        .iter()
        .map(|c| if width >= c.min_width { (u32::from(width) * u32::from(c.share) / 100) as u16 } else { 0 })
        .collect();
    let used: u16 = widths.iter().map(|w| if *w > 0 { w + 1 } else { 0 }).sum();
    let name_w = width.saturating_sub(prefix + used);
    let mut x = row.x + prefix + name_w;
    let mut cells = Vec::new();
    for w in widths {
        if w == 0 {
            cells.push((0, 0));
        } else {
            cells.push((x + 1, w));
            x += w + 1;
        }
    }
    Placed { name_w, cells }
}

/// `s` in `w` cells at `(x, y)`, cut with "…", right-aligned when `right`.
fn cell(buf: &mut Buffer, x: u16, y: u16, w: u16, s: &str, right: bool, style: Style) {
    let t = text::truncate_end(s, usize::from(w));
    let tw = text::width(&t) as u16;
    let x = if right { x + w.saturating_sub(tw) } else { x };
    put(buf, x, y, &t, w, style);
}

/// A usage bar `w` cells wide (one blank after it), `used` per mille filled.
#[allow(clippy::too_many_arguments)]
fn usage_bar(buf: &mut Buffer, x: u16, y: u16, w: u16, used: u16, level: UsageLevel, ascii: bool, theme: &TuiTheme) {
    let w = w.saturating_sub(1);
    if w == 0 {
        return;
    }
    let fill = ((u32::from(w) * u32::from(used.min(1000)) + 500) / 1000) as u16;
    // Something used shows at least one cell (the GUI's minimum width).
    let fill = if used > 0 { fill.max(1) } else { fill };
    let (full, rest) = if ascii { ("#", ".") } else { ("█", "░") };
    let role = match level {
        UsageLevel::Normal => Role::Progress,
        UsageLevel::Warning => Role::Warning,
        UsageLevel::Danger => Role::Danger,
    };
    put(buf, x, y, &full.repeat(usize::from(fill)), fill, theme.style(role));
    put(buf, x + fill, y, &rest.repeat(usize::from(w - fill)), w - fill, theme.style(Role::ProgressTrack));
}

/// The header line: the bold title, the summary, the buttons at the right edge.
fn draw_header(buf: &mut Buffer, r: Rect, pane: PaneId, m: &PlacesVm, theme: &TuiTheme, hits: &mut Hits) {
    if r.is_empty() {
        return;
    }
    let title_w = text::width(&m.title) as u16;
    // Buttons from the right; the ones that would squeeze the title out are left out.
    let mut shown: Vec<(&ButtonVm, u16)> = Vec::new();
    let mut used = 0u16;
    for b in m.buttons.iter().rev() {
        let w = text::width(&b.label) as u16 + 3;
        if used + w + title_w.min(8) + 1 > r.width {
            break;
        }
        shown.push((b, w));
        used += w;
    }
    // The last button ends at the right edge (its trailing blank is cut).
    let used = used.saturating_sub(u16::from(!shown.is_empty())).min(r.width);
    let mut x = r.right() - used;
    for (b, w) in shown.iter().rev() {
        let style = if b.danger { theme.style(Role::Danger) } else { theme.style(Role::Button) };
        put(buf, x, r.y, &format!("[{}]", b.label), *w - 1, style);
        hits.push(Rect::new(x, r.y, *w - 1, 1), HitTarget::PlacesButton { pane, button: b.id });
        x += w;
    }
    let end = r.right() - used;
    let room = usize::from(end.saturating_sub(r.x + 1));
    let title = text::truncate_end(&m.title, room);
    put(buf, r.x, r.y, &title, end - r.x, theme.style(Role::Title).add_modifier(Modifier::BOLD));
    let sx = r.x + text::width(&title) as u16 + 2;
    if sx < end && !m.summary.is_empty() {
        let s = text::truncate_end(&m.summary, usize::from(end - sx - 1));
        put(buf, sx, r.y, &s, end - sx, theme.style(Role::Muted));
    }
}

/// The empty state: the title in the middle of `r`, the body wrapped below it.
fn draw_empty(buf: &mut Buffer, r: Rect, title: &str, body: &str, failed: bool, theme: &TuiTheme) {
    if r.is_empty() {
        return;
    }
    let w = usize::from(r.width);
    let mut lines = vec![(text::truncate_end(title, w), if failed { Role::Danger } else { Role::Text })];
    if !body.is_empty() {
        lines.extend(text::wrap(body, w.saturating_sub(2).max(1)).into_iter().map(|l| (l, Role::Muted)));
    }
    lines.truncate(usize::from(r.height));
    let top = r.y + (r.height - lines.len() as u16) / 3;
    for (i, (l, role)) in lines.iter().enumerate() {
        let lw = text::width(l).min(w) as u16;
        put(buf, r.x + (r.width - lw) / 2, top + i as u16, l, r.width, theme.style(*role));
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::SystemTime;

    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use soyuz_core::EntryKind;
    use soyuz_fs::TrashItem;

    use super::*;
    use crate::theme::ColorMode;

    fn item(name: &str, size: u64) -> TrashItem {
        TrashItem {
            id: format!("id-{name}"),
            original: PathBuf::from(format!("/home/me/{name}")),
            deleted_at: SystemTime::UNIX_EPOCH,
            size,
            kind: if name.ends_with('d') { EntryKind::Dir } else { EntryKind::File },
            trash_root: "/bin".into(),
        }
    }

    fn trash(n: usize) -> TrashState {
        let mut ts = TrashState::new(soyuz_appcore::host::no_wake());
        ts.items = (0..n).map(|i| item(&format!("f{i:02}.txt"), 1000 * i as u64)).collect();
        ts.loaded = true;
        ts
    }

    fn vol(mount: &str, free: u64, total: u64) -> VolumeInfo {
        VolumeInfo {
            mount: mount.into(),
            label: format!("Disk {mount}"),
            fs: "ext4".into(),
            kind: VolumeKind::Fixed,
            total,
            free,
            read_only: false,
            device: soyuz_core::entry::DeviceId(0),
            supports: Default::default(),
        }
    }

    fn nav_rows(rows: usize) -> Nav {
        Nav { rows, ..Nav::default() }
    }

    fn draw_vm(m: &PlacesVm, w: u16, h: u16, theme: &TuiTheme) -> (Vec<String>, Hits) {
        crate::view::shift::check((w, h), |f, area, hits| draw(f.buffer_mut(), area, PaneId(1), m, theme, hits));
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        let mut hits = Hits::default();
        t.draw(|f| {
            let area = f.area();
            draw(f.buffer_mut(), area, PaneId(1), m, theme, &mut hits);
        })
        .unwrap();
        let buf = t.backend().buffer().clone();
        let lines = (0..h)
            .map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>().trim_end().to_string())
            .collect();
        (lines, hits)
    }

    #[test]
    fn trash_rows_columns_and_buttons() {
        let mut ts = trash(3);
        ts.click(1, false, false);
        let m = trash_vm(&ts, &Config::default(), Nav { cursor: 1, rows: 10, ..Nav::default() }, true, IconSet::Ascii);
        assert_eq!(m.rows.len(), 3);
        assert!(m.rows[1].cursor && m.rows[1].selected && !m.rows[0].selected);
        let ids: Vec<u8> = m.buttons.iter().map(|b| b.id).collect();
        assert_eq!(ids, vec![button::REFRESH, button::RESTORE, button::PURGE, button::EMPTY]);
        let (lines, hits) = draw_vm(&m, 100, 8, &TuiTheme::plain());
        assert!(
            lines[0].starts_with("Trash") && lines[0].ends_with("[Restore] [Delete permanently] [Empty trash]"),
            "{lines:?}"
        );
        assert!(lines[0].contains("[Refresh]") && lines[0].contains("1 selected"), "{lines:?}");
        assert!(lines[1].contains("Original location") && lines[1].contains("Date deleted"), "{lines:?}");
        assert!(lines[3].starts_with("* f01.txt") && lines[3].contains("/home/me"), "{lines:?}");
        assert!(lines[3].ends_with(" B") && lines[3].contains("1970"), "{lines:?}");
        assert_eq!(hits.at(5, 3), Some(HitTarget::PlacesRow { pane: PaneId(1), index: 1 }));
        assert_eq!(hits.at(5, 7), Some(HitTarget::PlacesArea { pane: PaneId(1) }));
        assert_eq!(hits.at(99, 0), Some(HitTarget::PlacesButton { pane: PaneId(1), button: button::EMPTY }));
        assert_eq!(hits.at(54, 0), Some(HitTarget::PlacesButton { pane: PaneId(1), button: button::REFRESH }));
    }

    #[test]
    fn narrow_panes_drop_columns_and_buttons() {
        let ts = trash(2);
        let m = trash_vm(&ts, &Config::default(), nav_rows(5), true, IconSet::Ascii);
        let (lines, _) = draw_vm(&m, 30, 6, &TuiTheme::plain());
        assert!(!lines[1].contains("Original"), "{lines:?}");
        assert!(lines[2].contains("f00.txt"), "{lines:?}");
        assert_eq!(lines[0], "Trash  [Refresh] [Empty trash]", "{lines:?}");
        let (lines, _) = draw_vm(&m, 24, 6, &TuiTheme::plain());
        let l = &lines[0];
        assert!(l.starts_with("Trash") && l.ends_with(" [Empty trash]") && !l.contains("Refresh"), "{lines:?}");
    }

    #[test]
    fn empty_states() {
        let mut ts = trash(0);
        let m = trash_vm(&ts, &Config::default(), nav_rows(5), true, IconSet::Ascii);
        let (lines, _) = draw_vm(&m, 60, 8, &TuiTheme::plain());
        assert!(lines.iter().any(|l| l.contains("Trash is empty")), "{lines:?}");
        ts.loaded = false;
        ts.loading = true;
        let m = trash_vm(&ts, &Config::default(), nav_rows(5), true, IconSet::Ascii);
        assert_eq!(m.summary, tr!("views-trash-reading"));
        assert!(m.buttons.is_empty(), "no refresh while reading");
        ts.error = Some("denied\u{7}".into());
        let m = trash_vm(&ts, &Config::default(), nav_rows(5), true, IconSet::Ascii);
        assert!(m.empty.as_ref().is_some_and(|(_, b, failed)| *failed && !b.contains('\u{7}')));
        let m = computer_vm(&[], nav_rows(5), true, IconSet::Ascii);
        let (lines, _) = draw_vm(&m, 60, 6, &TuiTheme::plain());
        assert!(lines.iter().any(|l| l.contains("Looking for drives")), "{lines:?}");
    }

    #[test]
    fn computer_rows_have_usage_bars() {
        let vols = [vol("/", 500, 1000), vol("/mnt/full", 10, 1000), vol("/mnt/unknown", 0, 0)];
        let m = computer_vm(&vols, Nav { cursor: 2, rows: 10, ..Nav::default() }, true, IconSet::Ascii);
        assert_eq!(m.rows[0].usage, Some((500, UsageLevel::Normal)));
        assert_eq!(m.rows[1].usage, Some((990, UsageLevel::Danger)));
        assert_eq!(m.rows[2].usage, None);
        assert!(m.rows[2].cursor);
        let (lines, _) = draw_vm(&m, 100, 6, &TuiTheme::plain());
        assert!(lines[2].contains("Disk /") && lines[2].contains("#####") && lines[2].contains("....."), "{lines:?}");
        assert!(lines[2].contains("free of") && lines[2].contains("ext4"), "{lines:?}");
        assert!(lines.iter().all(|l| l.is_ascii()), "{lines:?}");
        assert!(lines[2].starts_with("  Disk /  "), "no folder marker: {lines:?}");
        let m = computer_vm(&vols, nav_rows(10), true, IconSet::Unicode);
        let (lines, _) = draw_vm(&m, 100, 6, &TuiTheme::plain().with_icons(IconSet::Unicode));
        assert!(lines[2].contains('█') && lines[2].contains('░'), "{lines:?}");
    }

    /// With the Health column: the names stay readable, and a drive without health data
    /// has an empty cell there, not a second usage bar.
    #[test]
    fn health_column_leaves_room_for_the_name() {
        let vols = [vol("/", 500, 1000), vol("/mnt/b", 500, 1000)];
        let mut m = computer_vm(&vols, nav_rows(10), true, IconSet::Unicode);
        m.columns = computer_columns(true);
        m.rows[0].cells.push("Healthy".into());
        m.rows[1].cells.push(String::new());
        for w in [90u16, 108, 160] {
            let (lines, _) = draw_vm(&m, w, 6, &TuiTheme::plain().with_icons(IconSet::Unicode));
            assert!(lines[2].contains("Disk /") && lines[2].ends_with("Healthy"), "{w}: {lines:?}");
            assert!(lines[3].contains("Disk /mnt/b") && lines[3].ends_with("ext4"), "{w}: {lines:?}");
        }
    }

    #[test]
    fn cursor_follows_and_clamps() {
        let mut n = Nav { cursor: 30, follow: true, ..Nav::default() };
        clamp(&mut n, 50, 10);
        assert_eq!((n.cursor, n.top, n.follow), (30, 21, false));
        n.cursor = 2;
        n.follow = true;
        clamp(&mut n, 50, 10);
        assert_eq!(n.top, 2);
        clamp(&mut n, 5, 10);
        assert_eq!((n.cursor, n.top), (2, 0));
        clamp(&mut n, 0, 0);
        assert_eq!((n.cursor, n.top), (0, 0));
        update(PaneId(99), Page::Trash, |n| n.cursor = 4);
        assert_eq!(nav(PaneId(99), Page::Trash).cursor, 4);
        assert_eq!(nav(PaneId(99), Page::Computer).cursor, 0, "another page starts over");
    }

    fn with_details(vols: &[VolumeInfo], d: soyuz_fs::health::DriveDetails, icons: IconSet) -> PlacesVm {
        use soyuz_appcore::models::drive_details as dd;
        let mut m = computer_vm(vols, nav_rows(10), true, icons);
        m.details = Some(details_vm(&dd::build(&vols[0], Some(std::slice::from_ref(&d)), false), 0));
        m
    }

    #[test]
    fn details_panel_under_the_list() {
        use soyuz_appcore::models::drive_details as dd;
        let vols = [vol("/", 500, 1000), vol("/mnt/b", 10, 1000)];
        let m = with_details(&vols, dd::demo_ata(), IconSet::Ascii);
        let (lines, hits) = draw_vm(&m, 100, 40, &TuiTheme::plain());
        // Header, labels, the two drives, then the panel's rule with the drive's name.
        assert!(lines[2].contains("Disk /") && lines[3].contains("Disk /mnt/b"), "{lines:?}");
        assert!(lines[4].starts_with("-- Disk / ") && lines[4].ends_with("---"), "{lines:?}");
        assert_eq!(hits.at(5, 3), Some(HitTarget::PlacesRow { pane: PaneId(1), index: 1 }));
        assert!(lines.iter().any(|l| l.contains("Volume")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("Model") && l.contains("WDC WD40EFRX")), "{lines:?}");
        let attr = lines.iter().find(|l| l.contains("Reallocated sectors")).expect("the table");
        assert!(attr.contains("199") && attr.contains("140") && attr.contains("Watch"), "{attr}");
        assert!(lines.iter().all(|l| l.is_ascii() || l.contains('\u{2026}')), "{lines:?}");
        // Scrolled: the first lines leave.
        let mut s = m.clone();
        s.details.as_mut().unwrap().top = 5;
        let (scrolled, _) = draw_vm(&s, 100, 40, &TuiTheme::plain());
        assert_ne!(scrolled[5], lines[5]);
        // Short panes show the list only.
        let (short, _) = draw_vm(&m, 100, 11, &TuiTheme::plain());
        assert!(!short.iter().any(|l| l.starts_with("-- ")), "{short:?}");
        // The NVMe log as rows; narrow panes drop the worst / threshold columns.
        let n = with_details(&vols, dd::demo_nvme(), IconSet::Unicode);
        let (lines, _) = draw_vm(&n, 70, 60, &TuiTheme::plain().with_icons(IconSet::Unicode));
        assert!(lines[4].starts_with("\u{2500}\u{2500} Disk /"), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("Critical warning") && l.contains("None")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("Data written") && l.contains("TB")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("41 \u{b0}C")), "{lines:?}");
        assert_eq!(table_widths(50)[3], 0);
        assert!(table_widths(100)[3] > 0);
        assert_eq!(split(Rect::new(0, 0, 80, 30), false, 2).1.height, 0);
        assert_eq!(details_max_top(30, 11), 20);
    }

    /// Every size from nothing up, ASCII and mono, both pages, with and without rows.
    #[test]
    fn tiny_sizes_ascii_and_mono() {
        let mut ts = trash(4);
        ts.click(0, false, false);
        let vols = [vol("/", 500, 1000)];
        let themes = [
            TuiTheme::plain(),
            TuiTheme::plain().with_icons(IconSet::Nerd),
            TuiTheme::from_tokens(&soyuz_appcore::theme::tokens::ORBIT_DARK, ColorMode::Truecolor, IconSet::Unicode),
        ];
        for theme in &themes {
            let icons = theme.icons();
            let vms = [
                trash_vm(&ts, &Config::default(), nav_rows(3), true, icons),
                trash_vm(&trash(0), &Config::default(), nav_rows(3), false, icons),
                computer_vm(&vols, nav_rows(3), true, icons),
                computer_vm(&[], nav_rows(3), true, icons),
                with_details(&vols, soyuz_appcore::models::drive_details::demo_ata(), icons),
                with_details(&vols, soyuz_appcore::models::drive_details::demo_nvme(), icons),
            ];
            for m in &vms {
                for w in 0..=60u16 {
                    for h in [0u16, 1, 2, 3, 4, 5, 6, 8, 12, 13, 20] {
                        let (lines, _) = draw_vm(m, w, h, theme);
                        if icons == IconSet::Ascii {
                            assert!(lines.iter().all(|l| l.is_ascii() || l.contains('…')), "{w}x{h}: {lines:?}");
                        }
                    }
                }
            }
        }
    }
}
