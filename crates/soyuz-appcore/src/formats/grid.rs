//! Family **Grid**: tables (wave 1: XLSX / XLSM / XLSB / XLS / ODS through calamine and
//! an own capped ODS reader, CSV / TSV through an own RFC 4180 reader).
//!
//! Owned by the grid agent (`docs/VIEWERS-CONTRACT.md`). Sheets are read through
//! [`GridSource`] so a big sheet can be loaded lazily (one sheet at a time, rows on
//! demand) without the painters knowing the format. Untrusted input: never call calamine's
//! `worksheet_range` on an untrusted xlsx (dense allocation from the declared dimension):
//! use the cells reader, check BIFF `DIMENSIONS` with `cfb` first, and stop at
//! `[viewers] max_cells`.

use super::{Caps, Format, Input, LoadCtl, LoadError};

/// The family's readers and painters are finished ([`super::Family::ready`]). Flip when
/// done.
pub const READY: bool = false;

/// One cell's value.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Empty,
    Text(String),
    Number(f64),
    Bool(bool),
    /// A date / time already formatted for display.
    DateTime(String),
    /// An error value (`#DIV/0!`).
    Error(String),
}

/// A sheet as listed (before its cells are read).
#[derive(Clone, Debug, PartialEq)]
pub struct SheetInfo {
    pub name: String,
    /// Rows and columns, once known.
    pub rows: u32,
    pub cols: u32,
    pub hidden: bool,
}

/// A table the grid painters read. Implementations keep their own caches; every call is
/// cheap or answers from what is already loaded.
pub trait GridSource: Send + Sync {
    /// The sheets (one for CSV / TSV).
    fn sheets(&self) -> &[SheetInfo];
    /// The value at `row`, `col` of sheet `sheet` (0-based); `None` past the sheet or while
    /// the sheet is not loaded.
    fn cell(&self, sheet: usize, row: u32, col: u32) -> Option<Cell>;
    /// Read sheet `sheet` if it is not loaded yet (called on a worker before the painters
    /// show it). The default: everything was loaded up front.
    fn load_sheet(&self, sheet: usize, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<(), LoadError> {
        let _ = (sheet, caps, ctl);
        Ok(())
    }
}

/// A loaded table file.
pub struct GridModel {
    pub format: Format,
    pub source: Box<dyn GridSource>,
    /// Facts for the info card / preview (sheets, delimiter, encoding).
    pub facts: Vec<(String, String)>,
    pub warnings: Vec<String>,
}

impl std::fmt::Debug for GridModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GridModel").field("format", &self.format).field("sheets", &self.source.sheets()).finish()
    }
}

/// Open `input` as `format` (a spreadsheet or delimited text).
pub fn load(format: Format, input: Input<'_>, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<GridModel, LoadError> {
    let _ = (input, caps);
    ctl.check()?;
    Err(LoadError::Unsupported(format))
}
