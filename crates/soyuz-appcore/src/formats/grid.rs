//! Family **Grid**: tables. XLSX / XLSM / XLSB through calamine's streaming cell readers,
//! legacy XLS through calamine after an own BIFF size check, ODS through an own capped
//! reader, CSV / TSV / PSV through an own RFC 4180 reader.
//!
//! Owned by the grid agent (`docs/VIEWERS-CONTRACT.md`). Sheets are read through
//! [`GridSource`] so a big workbook is loaded lazily (one sheet at a time, on a guarded
//! worker) without the painters knowing the format. Every sheet ends up in a sparse,
//! capped [`SheetData`]: only the cells that hold something are stored, so a sheet that
//! claims `A1:XFD1048576` costs two cells, not seventeen billion.
//!
//! Untrusted input:
//! * calamine's `worksheet_range` is never called on an xlsx (it allocates the declared
//!   dimension densely): [`xlsx`] streams cells with `worksheet_cells_reader`;
//! * zip parts calamine reads whole (shared strings, styles, the workbook) are inflated
//!   once with a byte budget first ([`xlsx::prescan`]), so a zip bomb stops at the budget;
//! * calamine reads every XLS sheet densely at open: [`xls::precheck`] walks the BIFF
//!   records (`DIMENSIONS` and the real cell positions) with `cfb` first and refuses a
//!   workbook whose dense size passes `[viewers] max_cells`;
//! * ODS `number-columns-repeated` / `number-rows-repeated` only advance counters for
//!   blank cells; repeated values count against the cap ([`ods`]);
//! * everything stops at `[viewers] max_cells` (the sheet is truncated with a warning).
//!
//! SQLite databases ([`sqlite`]) are tables too: every table and view is a sheet whose rows
//! are read a page at a time around the rows in view ([`GridSource::want_rows`]).

mod csv;
pub mod numfmt;
mod ods;
pub mod sqlite;
mod xls;
mod xlsx;

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use super::{Caps, Format, Input, LoadCtl, LoadError};
use crate::services::guard;

/// The family's readers and painters are finished ([`super::Family::ready`]).
pub const READY: bool = true;

/// Highest row / column a sheet can address (Excel's limits: 1 048 576 × 16 384).
pub const MAX_ROWS: u32 = 1 << 20;
pub const MAX_COLS: u32 = 1 << 14;

/// How often the long loops call [`LoadCtl::check`] (items).
const CHECK_EVERY: u64 = 4096;

/// One cell's value.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Empty,
    Text(String),
    /// A number shown in the General format.
    Number(f64),
    /// A number with its number format applied (`12.50 %`, `1,234.00`, `€ 3`).
    Formatted(f64, String),
    Bool(bool),
    /// A date / time already formatted for display.
    DateTime(String),
    /// An error value (`#DIV/0!`).
    Error(String),
    /// A database NULL (shown quietly as `NULL`).
    Null,
    /// A database BLOB, already described for display (`<blob 12 bytes> 89 50 4E 47 …`).
    Blob(String),
}

impl Cell {
    /// The text the grid shows.
    pub fn display(&self) -> Cow<'_, str> {
        match self {
            Cell::Empty => Cow::Borrowed(""),
            Cell::Text(s) | Cell::DateTime(s) | Cell::Error(s) | Cell::Formatted(_, s) | Cell::Blob(s) => {
                Cow::Borrowed(s)
            }
            Cell::Null => Cow::Borrowed("NULL"),
            Cell::Number(n) => Cow::Owned(numfmt::general(*n)),
            Cell::Bool(b) => Cow::Borrowed(if *b { "TRUE" } else { "FALSE" }),
        }
    }

    /// Right-aligned in the grid (numbers, dates).
    pub fn is_numeric(&self) -> bool {
        matches!(self, Cell::Number(_) | Cell::Formatted(..) | Cell::DateTime(_))
    }

    pub fn is_text(&self) -> bool {
        matches!(self, Cell::Text(_))
    }

    /// A NULL or BLOB placeholder: drawn quietly, not real text.
    pub fn is_placeholder(&self) -> bool {
        matches!(self, Cell::Null | Cell::Blob(_))
    }
}

/// What a sheet is: a spreadsheet's sheet, or a database's table / view / schema listing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SheetKind {
    #[default]
    Sheet,
    Table,
    View,
    /// The database's `CREATE` statements.
    Schema,
}

/// A named column (database tables): its name and declared type (may be empty).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ColumnHead {
    pub name: String,
    pub decl: String,
}

/// A sheet as listed (before its cells are read).
#[derive(Clone, Debug, PartialEq)]
pub struct SheetInfo {
    pub name: String,
    /// Rows and columns, once known (0 while a lazy sheet is not loaded).
    pub rows: u32,
    pub cols: u32,
    pub hidden: bool,
    pub kind: SheetKind,
}

/// Where a lazily read sheet stands.
#[derive(Clone, Debug, PartialEq)]
pub enum SheetStatus {
    /// Not asked for yet ([`GridSource::request`] starts it).
    Pending,
    Loading,
    Ready,
    /// It could not be read (the message is for display).
    Failed(String),
}

/// A table the grid painters read. Implementations keep their own caches; every call is
/// cheap or answers from what is already loaded.
pub trait GridSource: Send + Sync {
    /// The sheets (one for CSV / TSV).
    fn sheets(&self) -> &[SheetInfo];
    /// The value at `row`, `col` of sheet `sheet` (0-based); `None` past the sheet or while
    /// the sheet is not loaded.
    fn cell(&self, sheet: usize, row: u32, col: u32) -> Option<Cell>;
    /// Read sheet `sheet` if it is not loaded yet, on the calling thread (a worker). The
    /// default: everything was loaded up front.
    fn load_sheet(&self, sheet: usize, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<(), LoadError> {
        let _ = (sheet, caps, ctl);
        Ok(())
    }
    /// Where sheet `sheet` stands.
    fn status(&self, sheet: usize) -> SheetStatus {
        let _ = sheet;
        SheetStatus::Ready
    }
    /// The loaded sheet (`None` while it is not ready).
    fn data(&self, sheet: usize) -> Option<Arc<SheetData>> {
        let _ = sheet;
        None
    }
    /// Start reading sheet `sheet` on a guarded background worker (no-op once asked).
    fn request(&self, sheet: usize) {
        let _ = sheet;
    }
    /// Rows `first..=last` of sheet `sheet` are in view (called every frame): a paged
    /// source reads the page around them when they are not loaded. Default: no-op.
    fn want_rows(&self, sheet: usize, first: u32, last: u32) {
        let _ = (sheet, first, last);
    }
    /// A page of sheet `sheet` is being read in the background (the painter keeps
    /// repainting until it lands).
    fn busy(&self, sheet: usize) -> bool {
        let _ = sheet;
        false
    }
}

/// A loaded table file.
pub struct GridModel {
    pub format: Format,
    pub source: Box<dyn GridSource>,
    /// Facts for the info card / preview (sheets, delimiter, encoding).
    pub facts: Vec<(String, String)>,
    pub warnings: Vec<String>,
    /// The sheet shown first (the first visible one).
    pub first_sheet: usize,
}

impl std::fmt::Debug for GridModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GridModel").field("format", &self.format).field("sheets", &self.source.sheets()).finish()
    }
}

/// Open `input` as `format` (a spreadsheet or delimited text). The first visible sheet is
/// read here; the others when the viewer asks ([`GridSource::request`]).
pub fn load(format: Format, input: Input<'_>, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<GridModel, LoadError> {
    ctl.check()?;
    if format == Format::Sqlite {
        return load_sqlite(input, caps, ctl);
    }
    let bytes = input.read_capped(caps.max_file_bytes)?;
    let ext =
        input.path().and_then(|p| p.extension()).map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    match format {
        Format::Csv | Format::Tsv => csv::load(format, &bytes, &ext, caps, ctl),
        Format::Xlsx | Format::Xlsm | Format::Xlsb => xlsx::load(format, Arc::from(&*bytes), caps, ctl),
        Format::Xls => xls::load(&bytes, caps, ctl),
        Format::Ods => ods::load(&bytes, caps, ctl),
        other => Err(LoadError::Unsupported(other)),
    }
}

/// [`load`]'s SQLite arm: a database is read in place (lazily, page by page), so it is
/// not read whole first.
fn load_sqlite(input: Input<'_>, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<GridModel, LoadError> {
    sqlite::load(input, caps, ctl)
}

// ---- A1 references ---------------------------------------------------------------------

/// Column letters of 0-based column `col` (`0` → `A`, `27` → `AB`).
pub fn col_name(col: u32) -> String {
    let mut n = u64::from(col) + 1;
    let mut out = Vec::new();
    while n > 0 {
        let r = ((n - 1) % 26) as u8;
        out.push(b'A' + r);
        n = (n - 1) / 26;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// `B12` for 0-based (11, 1).
pub fn cell_ref(row: u32, col: u32) -> String {
    format!("{}{}", col_name(col), u64::from(row) + 1)
}

/// A cell reference typed by the user: `B12`, `b12`, `$B$12`, a row number (`120`, column
/// A) or a column (`C`, row 1). 0-based (row, column); `None` when it doesn't parse or is
/// past Excel's limits.
pub fn parse_ref(s: &str) -> Option<(u32, u32)> {
    let s: String = s.trim().chars().filter(|c| *c != '$').collect();
    if s.is_empty() {
        return None;
    }
    let letters = s.chars().take_while(|c| c.is_ascii_alphabetic()).count();
    let (l, d) = s.split_at(letters);
    if !d.chars().all(|c| c.is_ascii_digit()) || l.len() > 3 {
        return None;
    }
    let col = if l.is_empty() {
        0
    } else {
        let mut n: u64 = 0;
        for c in l.chars() {
            n = n * 26 + u64::from(c.to_ascii_uppercase() as u8 - b'A' + 1);
        }
        n - 1
    };
    let row = if d.is_empty() { 0 } else { d.parse::<u64>().ok()?.checked_sub(1)? };
    (row < u64::from(MAX_ROWS) && col < u64::from(MAX_COLS)).then_some((row as u32, col as u32))
}

// ---- the sparse sheet ------------------------------------------------------------------

/// One stored cell.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub row: u32,
    pub col: u32,
    pub cell: Cell,
}

/// A loaded sheet: only the cells that hold something, sorted by row then column.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SheetData {
    /// Extent: one past the last used row / column.
    pub rows: u32,
    pub cols: u32,
    cells: Vec<Entry>,
    formulas: Vec<(u32, u32, String)>,
    /// Column widths from the file: inclusive column range, width in characters.
    col_widths: Vec<(u32, u32, f32)>,
    /// Frozen panes saved in the file (rows, columns).
    pub freeze: Option<(u32, u32)>,
    /// The first row looks like a header.
    pub header: bool,
    /// The first column looks like row labels.
    pub label_col: bool,
    /// More cells exist than `[viewers] max_cells` allowed.
    pub truncated: bool,
    /// The sheet was cut short by damaged data (what came before it is shown).
    pub damaged: bool,
    /// Named columns (database tables): the header shows these instead of letters.
    pub columns: Vec<ColumnHead>,
    /// The rows actually held (`start..end`) when the sheet is a page of a bigger table;
    /// `None`: all of it.
    pub window: Option<(u32, u32)>,
}

impl SheetData {
    fn find_index(&self, row: u32, col: u32) -> Result<usize, usize> {
        self.cells.binary_search_by(|e| (e.row, e.col).cmp(&(row, col)))
    }

    pub fn get(&self, row: u32, col: u32) -> Option<&Cell> {
        self.find_index(row, col).ok().map(|i| &self.cells[i].cell)
    }

    /// The formula of a cell (`=SUM(A1:A3)`).
    pub fn formula(&self, row: u32, col: u32) -> Option<&str> {
        self.formulas.binary_search_by(|(r, c, _)| (*r, *c).cmp(&(row, col))).ok().map(|i| self.formulas[i].2.as_str())
    }

    /// The file's width of column `col` in characters.
    pub fn col_width_chars(&self, col: u32) -> Option<f32> {
        self.col_widths.iter().find(|(a, b, _)| (*a..=*b).contains(&col)).map(|(_, _, w)| *w)
    }

    pub fn cell_count(&self) -> usize {
        self.cells.len()
    }

    pub fn formula_count(&self) -> usize {
        self.formulas.len()
    }

    /// The stored cells of row `row` (sorted by column).
    pub fn row_cells(&self, row: u32) -> &[Entry] {
        let a = self.cells.partition_point(|e| e.row < row);
        let b = self.cells.partition_point(|e| e.row <= row);
        &self.cells[a..b]
    }

    /// Every stored cell, row by row.
    pub fn entries(&self) -> &[Entry] {
        &self.cells
    }

    /// The next cell after `from` (or before it, `!forward`) whose shown text contains
    /// `query` (case-insensitive), wrapping around the sheet.
    pub fn find(&self, query: &str, from: (u32, u32), forward: bool) -> Option<(u32, u32)> {
        let q = query.to_lowercase();
        if q.is_empty() || self.cells.is_empty() {
            return None;
        }
        let hit = |e: &Entry| e.cell.display().to_lowercase().contains(&q);
        let n = self.cells.len();
        let begin = match self.find_index(from.0, from.1) {
            Ok(i) if forward => (i + 1) % n,
            Err(i) if forward => i % n,
            Ok(i) | Err(i) => (i + n - 1) % n,
        };
        (0..n)
            .map(|k| if forward { (begin + k) % n } else { (begin + n - k) % n })
            .map(|i| &self.cells[i])
            .find(|e| hit(e))
            .map(|e| (e.row, e.col))
    }

    /// The rectangle `(r0, c0)`–`(r1, c1)` (inclusive) as tab-separated text, one line
    /// per row; cells holding a tab, newline or quote are quoted like spreadsheets do. At
    /// most `max_cells` cells (the rest is cut).
    pub fn tsv(&self, from: (u32, u32), to: (u32, u32), max_cells: u64) -> String {
        let (r0, r1) = (from.0.min(to.0), from.0.max(to.0));
        let (c0, c1) = (from.1.min(to.1), from.1.max(to.1));
        let width = u64::from(c1 - c0) + 1;
        let rows_allowed = (max_cells / width).max(1);
        let r1 = r1.min(r0.saturating_add(u32::try_from(rows_allowed - 1).unwrap_or(u32::MAX)));
        let mut out = String::new();
        for r in r0..=r1 {
            if r > r0 {
                out.push_str("\r\n");
            }
            let cells = self.row_cells(r);
            let mut at = c0;
            for e in cells.iter().filter(|e| (c0..=c1).contains(&e.col)) {
                while at < e.col {
                    out.push('\t');
                    at += 1;
                }
                let s = e.cell.display();
                if s.contains(['\t', '\n', '\r', '"']) {
                    out.push('"');
                    out.push_str(&s.replace('"', "\"\""));
                    out.push('"');
                } else {
                    out.push_str(&s);
                }
            }
            while at < c1 {
                out.push('\t');
                at += 1;
            }
        }
        out
    }
}

/// Builds a [`SheetData`] under the cell cap.
pub(crate) struct SheetBuilder {
    cells: Vec<Entry>,
    formulas: Vec<(u32, u32, String)>,
    col_widths: Vec<(u32, u32, f32)>,
    freeze: Option<(u32, u32)>,
    max: u64,
    stored: u64,
    truncated: bool,
    damaged: bool,
    sorted: bool,
}

impl SheetBuilder {
    pub(crate) fn new(max_cells: u64) -> Self {
        SheetBuilder {
            cells: Vec::new(),
            formulas: Vec::new(),
            col_widths: Vec::new(),
            freeze: None,
            max: max_cells.max(1),
            stored: 0,
            truncated: false,
            damaged: false,
            sorted: true,
        }
    }

    /// Store a cell; `false` once the cap is reached (the sheet is marked truncated).
    pub(crate) fn push(&mut self, row: u32, col: u32, cell: Cell) -> bool {
        if row >= MAX_ROWS || col >= MAX_COLS {
            return true;
        }
        if matches!(cell, Cell::Empty) {
            return true;
        }
        if self.stored >= self.max {
            self.truncated = true;
            return false;
        }
        if let Some(last) = self.cells.last()
            && (last.row, last.col) >= (row, col)
        {
            self.sorted = false;
        }
        self.stored += 1;
        self.cells.push(Entry { row, col, cell });
        true
    }

    /// Store a formula; `false` once the cap is reached.
    pub(crate) fn formula(&mut self, row: u32, col: u32, f: String) -> bool {
        if row >= MAX_ROWS || col >= MAX_COLS || f.is_empty() {
            return true;
        }
        if self.formulas.len() as u64 >= self.max {
            self.truncated = true;
            return false;
        }
        self.formulas.push((row, col, f));
        true
    }

    pub(crate) fn col_width(&mut self, min: u32, max: u32, chars: f32) {
        if chars.is_finite() && chars >= 0.0 && min <= max && self.col_widths.len() < 4096 {
            self.col_widths.push((min.min(MAX_COLS), max.min(MAX_COLS), chars.min(255.0)));
        }
    }

    pub(crate) fn freeze(&mut self, rows: u32, cols: u32) {
        if rows > 0 || cols > 0 {
            self.freeze = Some((rows.min(MAX_ROWS), cols.min(MAX_COLS)));
        }
    }

    pub(crate) fn damaged(&mut self) {
        self.damaged = true;
    }

    pub(crate) fn is_full(&self) -> bool {
        self.truncated
    }

    pub(crate) fn finish(mut self) -> SheetData {
        if !self.sorted {
            // Stable: of two cells at one position the later one wins (dedup keeps the
            // first of a run, so reverse each run's order first).
            self.cells.sort_by_key(|a| (a.row, a.col));
            let mut out: Vec<Entry> = Vec::with_capacity(self.cells.len());
            for e in self.cells {
                match out.last_mut() {
                    Some(l) if (l.row, l.col) == (e.row, e.col) => *l = e,
                    _ => out.push(e),
                }
            }
            self.cells = out;
        }
        self.formulas.sort_by_key(|a| (a.0, a.1));
        self.formulas.dedup_by(|a, b| (a.0, a.1) == (b.0, b.1));
        let rows = self.cells.last().map_or(0, |e| e.row + 1);
        let cols = self.cells.iter().map(|e| e.col + 1).max().unwrap_or(0);
        let mut d = SheetData {
            rows,
            cols,
            cells: self.cells,
            formulas: self.formulas,
            col_widths: self.col_widths,
            freeze: self.freeze,
            header: false,
            label_col: false,
            truncated: self.truncated,
            damaged: self.damaged,
            columns: Vec::new(),
            window: None,
        };
        d.header = looks_like_header(&d);
        d.label_col = d.header && looks_like_labels(&d);
        d
    }
}

/// The first row reads as column titles: all its cells are text, and either a column
/// below it holds numbers / dates or the titles are short and distinct.
fn looks_like_header(d: &SheetData) -> bool {
    if d.rows < 2 {
        return false;
    }
    let first = d.row_cells(0);
    if first.is_empty() || !first.iter().all(|e| e.cell.is_text()) {
        return false;
    }
    let titled: Vec<u32> = first.iter().map(|e| e.col).collect();
    let typed_below =
        (1..d.rows.min(21)).flat_map(|r| d.row_cells(r).iter()).any(|e| titled.contains(&e.col) && !e.cell.is_text());
    if typed_below {
        return true;
    }
    let texts: Vec<String> = first.iter().map(|e| e.cell.display().to_lowercase()).collect();
    let mut uniq = texts.clone();
    uniq.sort();
    uniq.dedup();
    d.rows > 2 && uniq.len() == texts.len() && texts.iter().all(|t| t.chars().count() <= 40)
}

/// The first column (below the header) is mostly text while another column holds numbers.
fn looks_like_labels(d: &SheetData) -> bool {
    if d.cols < 3 {
        return false;
    }
    let (mut text, mut total, mut numbers_elsewhere) = (0, 0, false);
    for r in 1..d.rows.min(41) {
        for e in d.row_cells(r) {
            if e.col == 0 {
                total += 1;
                text += usize::from(e.cell.is_text());
            } else if e.cell.is_numeric() {
                numbers_elsewhere = true;
            }
        }
    }
    total > 0 && text * 10 >= total * 8 && numbers_elsewhere
}

// ---- lazily loaded workbooks -----------------------------------------------------------

/// Reads one sheet of a workbook (on a worker).
pub(crate) trait SheetLoader: Send + Sync {
    fn load(&self, sheet: usize, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<SheetData, LoadError>;
}

enum Slot {
    Pending,
    Loading,
    Ready(Arc<SheetData>),
    Failed(String),
}

/// The [`GridSource`] of every grid format: sheets already read, or read on demand by a
/// [`SheetLoader`] on a guarded worker (`[viewers] parse_timeout_secs`, stopped when the
/// model is dropped).
pub(crate) struct Book {
    sheets: Vec<SheetInfo>,
    slots: Arc<Vec<Mutex<Slot>>>,
    loader: Option<Arc<dyn SheetLoader>>,
    caps: Caps,
    alive: Arc<AtomicBool>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn failure_text(e: &LoadError) -> String {
    e.to_string()
}

impl Book {
    /// A book whose sheets are all read (CSV, XLS, ODS).
    pub(crate) fn loaded(sheets: Vec<(SheetInfo, SheetData)>) -> Book {
        let (mut infos, mut slots) = (Vec::new(), Vec::new());
        for (mut info, data) in sheets {
            info.rows = data.rows;
            info.cols = data.cols;
            infos.push(info);
            slots.push(Mutex::new(Slot::Ready(Arc::new(data))));
        }
        Book {
            sheets: infos,
            slots: Arc::new(slots),
            loader: None,
            caps: Caps::default(),
            alive: Arc::new(AtomicBool::new(true)),
        }
    }

    /// A book whose sheets `loader` reads on demand.
    pub(crate) fn lazy(sheets: Vec<SheetInfo>, loader: Arc<dyn SheetLoader>, caps: &Caps) -> Book {
        let slots = sheets.iter().map(|_| Mutex::new(Slot::Pending)).collect();
        Book {
            sheets,
            slots: Arc::new(slots),
            loader: Some(loader),
            caps: caps.clone(),
            alive: Arc::new(AtomicBool::new(true)),
        }
    }

    fn store(slots: &[Mutex<Slot>], sheet: usize, r: Result<SheetData, LoadError>) {
        if let Some(s) = slots.get(sheet) {
            *lock(s) = match r {
                Ok(d) => Slot::Ready(Arc::new(d)),
                Err(e) => Slot::Failed(failure_text(&e)),
            };
        }
    }
}

impl Drop for Book {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Relaxed);
    }
}

impl GridSource for Book {
    fn sheets(&self) -> &[SheetInfo] {
        &self.sheets
    }

    fn cell(&self, sheet: usize, row: u32, col: u32) -> Option<Cell> {
        self.data(sheet)?.get(row, col).cloned()
    }

    fn load_sheet(&self, sheet: usize, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<(), LoadError> {
        let Some(slot) = self.slots.get(sheet) else { return Ok(()) };
        {
            let mut s = lock(slot);
            match &*s {
                Slot::Pending => *s = Slot::Loading,
                Slot::Failed(m) => return Err(LoadError::Malformed(m.clone())),
                _ => return Ok(()),
            }
        }
        let Some(loader) = &self.loader else { return Ok(()) };
        let r = loader.load(sheet, caps, ctl);
        let out = r.as_ref().map(|_| ()).map_err(Clone::clone);
        Book::store(&self.slots, sheet, r);
        out
    }

    fn status(&self, sheet: usize) -> SheetStatus {
        match self.slots.get(sheet).map(|s| match &*lock(s) {
            Slot::Pending => SheetStatus::Pending,
            Slot::Loading => SheetStatus::Loading,
            Slot::Ready(_) => SheetStatus::Ready,
            Slot::Failed(m) => SheetStatus::Failed(m.clone()),
        }) {
            Some(s) => s,
            None => SheetStatus::Failed(String::new()),
        }
    }

    fn data(&self, sheet: usize) -> Option<Arc<SheetData>> {
        match &*lock(self.slots.get(sheet)?) {
            Slot::Ready(d) => Some(d.clone()),
            _ => None,
        }
    }

    fn request(&self, sheet: usize) {
        let Some(loader) = self.loader.clone() else { return };
        let Some(slot) = self.slots.get(sheet) else { return };
        {
            let mut s = lock(slot);
            if !matches!(*s, Slot::Pending) {
                return;
            }
            *s = Slot::Loading;
        }
        let (slots, caps, alive) = (self.slots.clone(), self.caps.clone(), self.alive.clone());
        let spawned = std::thread::Builder::new().name("soyuz-grid-sheet".into()).spawn(move || {
            let stale = || !alive.load(Ordering::Relaxed);
            let abandon = Arc::new(AtomicBool::new(false));
            let flag = abandon.clone();
            let c = caps.clone();
            let r = guard::run_guarded("soyuz-grid-sheet-parse", caps.parse_timeout, &stale, move || {
                let gone = || flag.load(Ordering::Relaxed);
                let ctl = LoadCtl::new(&gone);
                loader.load(sheet, &c, &ctl)
            });
            if r.is_err() {
                abandon.store(true, Ordering::Relaxed);
            }
            let r = r.map_err(LoadError::from).and_then(|x| x);
            Book::store(&slots, sheet, r);
        });
        if let Err(e) = spawned {
            Book::store(&self.slots, sheet, Err(LoadError::Io(e.to_string())));
        }
    }
}

/// Untrusted text (an error message from a parser that may quote the file) made safe to
/// show: no control characters, at most 160 characters.
pub(crate) fn tidy_message(s: &str) -> String {
    let mut out: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(160).collect();
    if s.chars().count() > 160 {
        out.push('…');
    }
    out
}

/// The first sheet that is not hidden (0 when all are).
pub(crate) fn first_visible(sheets: &[SheetInfo]) -> usize {
    sheets.iter().position(|s| !s.hidden).unwrap_or(0)
}

/// The facts every grid model shows: sheet count and the first sheet's size.
pub(crate) fn sheet_facts(facts: &mut Vec<(String, String)>, sheets: &[SheetInfo], first: Option<&SheetData>) {
    if sheets.len() > 1 {
        facts.push((tr!("viewer-grid-fact-sheets").to_string(), sheets.len().to_string()));
    }
    if let Some(d) = first {
        facts.push((
            tr!("viewer-grid-fact-size").to_string(),
            tr!("viewer-grid-size", rows = d.rows.to_string(), cols = d.cols.to_string()).to_string(),
        ));
        if d.formula_count() > 0 {
            facts.push((tr!("viewer-grid-fact-formulas").to_string(), d.formula_count().to_string()));
        }
    }
}

/// The warnings of a loaded sheet.
pub(crate) fn sheet_warnings(warnings: &mut Vec<String>, d: &SheetData) {
    if d.truncated {
        warnings.push(tr!("viewer-grid-truncated").to_string());
    }
    if d.damaged {
        warnings.push(tr!("viewer-grid-damaged").to_string());
    }
}

#[cfg(test)]
mod tests;
