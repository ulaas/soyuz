//! The spreadsheet / CSV viewer's per-tab state (family Grid; owned by the grid agent,
//! `docs/VIEWERS-CONTRACT.md`): the sheet shown, the cell cursor and selection, scroll,
//! the find and go-to bars, and the `[viewers.grid]` options the painters follow.
//!
//! Both frontends drive it the same way: [`GridView::prepare`] once per frame (picks the
//! first sheet, asks the source to read the shown sheet), [`GridView::key`] /
//! [`GridView::type_text`] for keys the core did not bind (arrows, Page Up / Down, Home /
//! End, typing into a bar), [`GridView::command`] for the viewer and editor commands
//! (sheets, zoom, copy, find, go to). [`GridView::reveal`] asks the painter to scroll the
//! cursor into view.

use soyuz_core::config::{Action, KeyName, Mods};

use super::{Outcome, ViewCfg};
use crate::formats::grid::{self, Cell, GridModel, SheetData, SheetStatus};

const ZOOM_STEP: f32 = 1.1;
/// Most cells one copy puts on the clipboard.
pub const COPY_MAX_CELLS: u64 = 1_000_000;

/// The bar open above the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridBar {
    Find,
    GoTo,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GridView {
    pub sheet: usize,
    /// The cell cursor (row, column).
    pub cursor: (u32, u32),
    /// The selection's other corner (`None`: just the cursor).
    pub anchor: Option<(u32, u32)>,
    /// First scrollable row / column in view (after the frozen ones).
    pub scroll: (u32, u32),
    pub zoom: f32,
    /// The sheet list is shown.
    pub sidebar: bool,
    pub field_focus: bool,
    /// `[viewers.grid]`.
    pub frozen_header: bool,
    pub max_col_width: f32,
    pub bar: Option<GridBar>,
    pub query: String,
    pub goto_text: String,
    /// The frontend should put the keyboard in the open bar's field.
    pub bar_focus: bool,
    /// A short status for the bar ("no match", "not a cell").
    pub note: Option<String>,
    /// Scroll the cursor into view on the next frame.
    pub reveal: bool,
    /// Rows in view (set by the painters; Page Up / Down move this far).
    pub page: u32,
    /// The go-to field still holds the cursor's reference: the first key typed replaces it.
    pub goto_fresh: bool,
    /// The first sheet was taken from the model.
    started: bool,
    /// A devscript step that needs the model (run by [`GridView::prepare`]).
    pending_script: Option<Script>,
}

#[derive(Clone, Debug, PartialEq)]
enum Script {
    Find,
    Cell(String),
}

impl GridView {
    pub fn new(cfg: &ViewCfg) -> Self {
        let mut v = GridView {
            sheet: 0,
            cursor: (0, 0),
            anchor: None,
            scroll: (0, 0),
            zoom: 1.0,
            sidebar: false,
            field_focus: false,
            frozen_header: true,
            max_col_width: 0.0,
            bar: None,
            query: String::new(),
            goto_text: String::new(),
            bar_focus: false,
            note: None,
            reveal: false,
            page: 20,
            goto_fresh: false,
            started: false,
            pending_script: None,
        };
        v.set_config(cfg);
        v
    }

    pub fn set_config(&mut self, cfg: &ViewCfg) {
        self.frozen_header = cfg.grid.frozen_header;
        self.max_col_width = cfg.grid.max_col_width_clamped();
    }

    /// Once per frame before painting: start on the model's first sheet, keep the sheet
    /// index valid and ask the source to read the shown sheet.
    pub fn prepare(&mut self, model: &GridModel) {
        let n = model.source.sheets().len();
        if !self.started {
            self.started = true;
            self.sheet = model.first_sheet;
            // A database lists its tables and views at the side from the start.
            if model.format == crate::formats::Format::Sqlite {
                self.sidebar = true;
            }
        }
        if n > 0 && self.sheet >= n {
            self.sheet = n - 1;
        }
        if model.source.status(self.sheet) == SheetStatus::Pending {
            model.source.request(self.sheet);
        }
        // A paged source (SQLite) reads the page around the rows in view and the cursor.
        let first = self.scroll.0.min(self.cursor.0);
        let last = self.scroll.0.saturating_add(self.page.max(1)).max(self.cursor.0);
        let (first, last) = if last - first > self.page.max(1) * 2 {
            (self.cursor.0.saturating_sub(self.page), self.cursor.0.saturating_add(self.page))
        } else {
            (first, last)
        };
        model.source.want_rows(self.sheet, first, last);
        match self.pending_script.take() {
            Some(Script::Find) if self.data(model).is_some() => self.find_step(model, true),
            Some(Script::Cell(t)) => {
                self.go_to(model, &t);
            }
            other => self.pending_script = other,
        }
    }

    /// The shown sheet, when it is read.
    pub fn data(&self, model: &GridModel) -> Option<std::sync::Arc<SheetData>> {
        model.source.data(self.sheet)
    }

    /// Rows and columns kept in view while scrolling: the file's frozen panes, else the
    /// header row and label column when they look like ones (`[viewers.grid]
    /// frozen_header`).
    pub fn frozen(&self, d: &SheetData) -> (u32, u32) {
        if !self.frozen_header {
            return (0, 0);
        }
        let (r, c) = d.freeze.unwrap_or((u32::from(d.header), u32::from(d.label_col)));
        (r.min(d.rows.saturating_sub(1)).min(64), c.min(d.cols.saturating_sub(1)).min(16))
    }

    /// The selected rectangle (top-left, bottom-right).
    pub fn selection(&self) -> ((u32, u32), (u32, u32)) {
        let a = self.anchor.unwrap_or(self.cursor);
        let b = self.cursor;
        ((a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1)))
    }

    pub fn is_selected(&self, row: u32, col: u32) -> bool {
        let ((r0, c0), (r1, c1)) = self.selection();
        (r0..=r1).contains(&row) && (c0..=c1).contains(&col)
    }

    fn switch_sheet(&mut self, sheet: usize) {
        if sheet != self.sheet {
            self.sheet = sheet;
            self.cursor = (0, 0);
            self.anchor = None;
            self.scroll = (0, 0);
            self.note = None;
        }
    }

    /// Show sheet `sheet` (a click on its tab).
    pub fn select_sheet(&mut self, model: &GridModel, sheet: usize) {
        if sheet < model.source.sheets().len() {
            self.switch_sheet(sheet);
            self.prepare(model);
        }
    }

    /// Put the cursor on `(row, col)`; `extend` keeps the selection's anchor.
    pub fn set_cursor(&mut self, row: u32, col: u32, extend: bool) {
        let at = (row.min(grid::MAX_ROWS - 1), col.min(grid::MAX_COLS - 1));
        if extend {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = at;
        self.reveal = true;
    }

    pub fn command(&mut self, a: &Action, model: Option<&GridModel>) -> Outcome {
        let sheets = model.map_or(0, |m| m.source.sheets().len());
        match a {
            Action::ViewerZoomIn => self.zoom = (self.zoom * ZOOM_STEP).min(3.0),
            Action::ViewerZoomOut => self.zoom = (self.zoom / ZOOM_STEP).max(0.5),
            Action::ViewerFit | Action::ViewerResetView => self.zoom = 1.0,
            Action::ViewerToggleSidebar => self.sidebar = !self.sidebar,
            Action::ViewerNextSheet | Action::ViewerPrevSheet if sheets > 1 => {
                let step = if *a == Action::ViewerNextSheet { 1 } else { sheets - 1 };
                self.switch_sheet((self.sheet + step) % sheets);
                if let Some(m) = model {
                    self.prepare(m);
                }
            }
            Action::ViewerCopy => {
                let Some(d) = model.and_then(|m| self.data(m)) else { return Outcome::Ignored };
                let (a, b) = self.selection();
                return Outcome::Copy(d.tsv(a, b, COPY_MAX_CELLS));
            }
            Action::EditorFind => self.open_bar(GridBar::Find),
            Action::EditorGoTo => self.open_bar(GridBar::GoTo),
            Action::EditorFindNext | Action::EditorFindPrev => {
                let Some(m) = model else { return Outcome::Ignored };
                if self.query.is_empty() {
                    self.open_bar(GridBar::Find);
                } else {
                    self.find_step(m, *a == Action::EditorFindNext);
                }
            }
            _ => return Outcome::Ignored,
        }
        Outcome::Done
    }

    fn open_bar(&mut self, bar: GridBar) {
        self.bar = Some(bar);
        self.bar_focus = true;
        self.field_focus = true;
        self.note = None;
        if bar == GridBar::GoTo {
            self.goto_text = grid::cell_ref(self.cursor.0, self.cursor.1);
            self.goto_fresh = true;
        }
    }

    /// Esc: close the open bar.
    pub fn close_bars(&mut self) -> bool {
        let open = self.bar.take().is_some();
        self.field_focus = false;
        self.note = None;
        open
    }

    /// Jump to the next (previous) cell matching the find query.
    pub fn find_step(&mut self, model: &GridModel, forward: bool) {
        let Some(d) = self.data(model) else { return };
        match d.find(&self.query, self.cursor, forward) {
            Some((r, c)) => {
                self.set_cursor(r, c, false);
                self.note = None;
            }
            None => self.note = Some(tr!("viewer-grid-no-match").to_string()),
        }
    }

    /// Go to `text`: `B12`, `Sheet2!B12`, `'My sheet'!A1` or a row number. `false` (and a
    /// note) when it isn't a cell.
    pub fn go_to(&mut self, model: &GridModel, text: &str) -> bool {
        let (sheet, cell) = match text.rsplit_once('!') {
            Some((s, c)) => {
                let s = s.trim().trim_matches('\'');
                match model.source.sheets().iter().position(|x| x.name.eq_ignore_ascii_case(s)) {
                    Some(i) => (Some(i), c),
                    None => {
                        self.note = Some(tr!("viewer-grid-no-sheet").to_string());
                        return false;
                    }
                }
            }
            None => (None, text),
        };
        let Some((r, c)) = grid::parse_ref(cell) else {
            self.note = Some(tr!("viewer-grid-bad-ref").to_string());
            return false;
        };
        if let Some(s) = sheet {
            self.select_sheet(model, s);
        }
        self.set_cursor(r, c, false);
        self.note = None;
        true
    }

    /// The bar's Enter: find the next match / go to the typed cell (closing the bar).
    pub fn submit(&mut self, model: &GridModel, back: bool) {
        match self.bar {
            Some(GridBar::Find) => self.find_step(model, !back),
            Some(GridBar::GoTo) => {
                let t = self.goto_text.clone();
                if self.go_to(model, &t) {
                    self.bar = None;
                    self.field_focus = false;
                }
            }
            None => {}
        }
    }

    /// Text typed while a bar has the keyboard (the terminal UI; the GUI's fields edit the
    /// strings directly). Find searches as you type.
    pub fn type_text(&mut self, model: Option<&GridModel>, s: &str) -> bool {
        let clean: String = s.chars().filter(|c| !c.is_control()).collect();
        match self.bar {
            Some(GridBar::Find) => {
                self.query.push_str(&clean);
                if let Some(m) = model {
                    self.find_incremental(m);
                }
                true
            }
            Some(GridBar::GoTo) => {
                if std::mem::take(&mut self.goto_fresh) {
                    self.goto_text.clear();
                }
                self.goto_text.push_str(&clean);
                true
            }
            None => false,
        }
    }

    /// Find from the cursor itself (as the query grows).
    pub fn find_incremental(&mut self, model: &GridModel) {
        let Some(d) = self.data(model) else { return };
        let here = d
            .get(self.cursor.0, self.cursor.1)
            .is_some_and(|c| !self.query.is_empty() && c.display().to_lowercase().contains(&self.query.to_lowercase()));
        if !here {
            self.find_step(model, true);
        } else {
            self.note = None;
        }
    }

    /// A key the core did not bind: cursor movement (Shift extends the selection), Enter /
    /// Tab, and the open bar's editing keys. `page`: rows in view (0: [`GridView::page`]).
    /// `false` when unused.
    pub fn key(&mut self, key: KeyName, mods: Mods, model: Option<&GridModel>, page: u32) -> bool {
        if let Some(bar) = self.bar
            && self.field_focus
        {
            let text = match bar {
                GridBar::Find => &mut self.query,
                GridBar::GoTo => &mut self.goto_text,
            };
            match key {
                KeyName::Backspace => {
                    if bar == GridBar::GoTo && std::mem::take(&mut self.goto_fresh) {
                        text.clear();
                    }
                    text.pop();
                    if bar == GridBar::Find
                        && let Some(m) = model
                    {
                        self.find_incremental(m);
                    }
                }
                KeyName::Enter => {
                    if let Some(m) = model {
                        self.submit(m, mods.contains(Mods::SHIFT));
                    }
                }
                _ => return false,
            }
            return true;
        }
        let (rows, cols) = model.and_then(|m| self.data(m)).map_or((1, 1), |d| (d.rows.max(1), d.cols.max(1)));
        let ctrl = mods.intersects(Mods::CTRL | Mods::CMD);
        let shift = mods.contains(Mods::SHIFT);
        if mods.contains(Mods::ALT) {
            return false;
        }
        let (r, c) = self.cursor;
        let page = if page == 0 { self.page } else { page }.max(1);
        let to = match key {
            KeyName::ArrowUp if ctrl => (0, c),
            KeyName::ArrowDown if ctrl => (rows - 1, c),
            KeyName::ArrowLeft if ctrl => (r, 0),
            KeyName::ArrowRight if ctrl => (r, cols - 1),
            KeyName::ArrowUp => (r.saturating_sub(1), c),
            KeyName::ArrowDown => ((r + 1).min(rows - 1), c),
            KeyName::ArrowLeft => (r, c.saturating_sub(1)),
            KeyName::ArrowRight => (r, (c + 1).min(cols - 1)),
            KeyName::PageUp => (r.saturating_sub(page), c),
            KeyName::PageDown => (r.saturating_add(page).min(rows - 1), c),
            KeyName::Home if ctrl => (0, 0),
            KeyName::End if ctrl => (rows - 1, cols - 1),
            KeyName::Home => (r, 0),
            KeyName::End => (r, cols - 1),
            KeyName::Enter if !ctrl => {
                let r = if shift { r.saturating_sub(1) } else { (r + 1).min(rows - 1) };
                self.set_cursor(r, c, false);
                return true;
            }
            KeyName::Tab if !ctrl => {
                let c = if shift { c.saturating_sub(1) } else { (c + 1).min(cols - 1) };
                self.set_cursor(r, c, false);
                return true;
            }
            _ => return false,
        };
        self.set_cursor(to.0, to.1, shift);
        true
    }

    /// `editor:view=grid=<cmd>=<value>`: `cell=B12` (or `Sheet2!B12`), `select=A1:C3`,
    /// `find=<text>`, `goto` (open the bar), `sheet=<index>`.
    pub fn devscript(&mut self, cmd: &str, val: &str) -> bool {
        match cmd {
            "goto" => {
                self.open_bar(GridBar::GoTo);
                true
            }
            "find" => {
                self.open_bar(GridBar::Find);
                self.query = val.to_string();
                self.pending_script = Some(Script::Find);
                true
            }
            "cell" => {
                self.pending_script = Some(Script::Cell(val.to_string()));
                true
            }
            "select" => {
                let (a, b) = val.split_once(':').unwrap_or((val, val));
                match (grid::parse_ref(a), grid::parse_ref(b)) {
                    (Some(a), Some(b)) => {
                        self.set_cursor(a.0, a.1, false);
                        self.set_cursor(b.0, b.1, true);
                        true
                    }
                    _ => false,
                }
            }
            "sheet" => match val.parse::<usize>() {
                Ok(i) => {
                    self.switch_sheet(i);
                    true
                }
                Err(_) => false,
            },
            _ => false,
        }
    }
}

/// A cell as text (what `ViewerCopy` copies and the terminal UI prints).
pub fn cell_text(c: &Cell) -> String {
    c.display().into_owned()
}
