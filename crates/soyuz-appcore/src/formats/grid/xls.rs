//! Legacy Excel workbooks (`.xls`, BIFF5 / BIFF8 in an OLE compound file) through
//! calamine, after an own size check.
//!
//! calamine reads every sheet of an xls when it opens it, and stores each one densely
//! from the first to the last used cell (`Range::from_sparse`). [`precheck`] walks the
//! BIFF records first (with `cfb`, the same version calamine uses): the `DIMENSIONS` record
//! of each sheet and the positions of its cell records. The real bounding box decides,
//! because that is what calamine allocates; a `DIMENSIONS` that lies cannot hide a sheet
//! spread from A1 to IV65536, and an honest one over formatted blank cells does not
//! refuse a small sheet. Past `[viewers] max_cells` the file is refused
//! (`LoadError::Limit`).

use std::io::{Cursor, Read};

use calamine::{Data, Reader, SheetType, SheetVisible, Xls};

use super::{
    Book, CHECK_EVERY, Cell, GridModel, SheetBuilder, SheetInfo, first_visible, numfmt, sheet_facts, sheet_warnings,
    tidy_message,
};
use crate::formats::{Caps, Format, LoadCtl, LoadError};

/// What the BIFF walk found in one sheet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct SheetScan {
    /// Rows × columns declared by `DIMENSIONS`.
    pub declared: u64,
    /// Rows × columns of the box around the cell records (calamine's allocation).
    pub dense: u64,
}

fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    d.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    d.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// BIFF records of `stream` from `at`: (type, data).
fn records(stream: &[u8], mut at: usize) -> impl Iterator<Item = (u16, &[u8])> {
    std::iter::from_fn(move || {
        let typ = u16_at(stream, at)?;
        let len = usize::from(u16_at(stream, at + 2)?);
        let data = stream.get(at + 4..at + 4 + len)?;
        at += 4 + len;
        Some((typ, data))
    })
}

/// The workbook stream of an xls (`Workbook`, or `Book` in BIFF5 files).
pub(super) fn workbook_stream(bytes: &[u8], cap: u64) -> Result<Vec<u8>, LoadError> {
    let mut cfb = cfb::CompoundFile::open(Cursor::new(bytes))
        .map_err(|_| LoadError::Malformed(tr!("viewer-grid-not-xls").into()))?;
    let mut s = cfb
        .open_stream("Workbook")
        .or_else(|_| cfb.open_stream("Book"))
        .map_err(|_| LoadError::Malformed(tr!("viewer-grid-not-xls").into()))?;
    let mut out = Vec::new();
    s.by_ref().take(cap + 1).read_to_end(&mut out).map_err(|e| LoadError::Io(e.to_string()))?;
    if out.len() as u64 > cap {
        return Err(LoadError::TooLarge { len: out.len() as u64, cap });
    }
    Ok(out)
}

/// Walk the sheets of BIFF `stream`.
pub(super) fn scan(stream: &[u8], ctl: &LoadCtl<'_>) -> Result<Vec<SheetScan>, LoadError> {
    let mut positions = Vec::new();
    for (n, (typ, d)) in records(stream, 0).enumerate() {
        if (n as u64).is_multiple_of(CHECK_EVERY) {
            ctl.check()?;
        }
        match typ {
            // BoundSheet8: lbPlyPos.
            0x0085 => positions.extend(u32_at(d, 0)),
            // EOF of the globals.
            0x000A => break,
            _ => {}
        }
    }
    let mut out = Vec::new();
    for pos in positions {
        let mut s = SheetScan::default();
        let (mut r0, mut r1, mut c0, mut c1) = (u32::MAX, 0u32, u32::MAX, 0u32);
        let mut cell = |r: u32, ca: u32, cb: u32| {
            r0 = r0.min(r);
            r1 = r1.max(r);
            c0 = c0.min(ca);
            c1 = c1.max(cb);
        };
        let (mut seen_bof, mut depth) = (false, 0usize);
        for (n, (typ, d)) in records(stream, pos as usize).enumerate() {
            if (n as u64).is_multiple_of(CHECK_EVERY) {
                ctl.check()?;
            }
            if depth > 0 {
                match typ {
                    0x0809 => depth += 1,
                    0x000A => depth -= 1,
                    _ => {}
                }
                continue;
            }
            match typ {
                0x0809 if seen_bof => depth += 1,
                0x0809 => seen_bof = true,
                0x000A => break,
                // DIMENSIONS: BIFF8 has 32-bit rows, BIFF5 16-bit.
                0x0200 => {
                    let (rf, rl, cf, cl) = if d.len() >= 14 {
                        (u32_at(d, 0), u32_at(d, 4), u16_at(d, 8), u16_at(d, 10))
                    } else {
                        (u16_at(d, 0).map(u32::from), u16_at(d, 2).map(u32::from), u16_at(d, 4), u16_at(d, 6))
                    };
                    if let (Some(rf), Some(rl), Some(cf), Some(cl)) = (rf, rl, cf, cl) {
                        s.declared = u64::from(rl.saturating_sub(rf)) * u64::from(cl.saturating_sub(cf));
                    }
                }
                // Number, Label, RString, BoolErr, Rk, LabelSst, Formula: row, column.
                0x0203 | 0x0204 | 0x00D6 | 0x0205 | 0x027E | 0x00FD | 0x0006 => {
                    if let (Some(r), Some(c)) = (u16_at(d, 0), u16_at(d, 2)) {
                        cell(u32::from(r), u32::from(c), u32::from(c));
                    }
                }
                // MulRk: row, first column, ..., last column.
                0x00BD => {
                    if let (Some(r), Some(c), Some(last)) =
                        (u16_at(d, 0), u16_at(d, 2), d.len().checked_sub(2).and_then(|at| u16_at(d, at)))
                    {
                        cell(u32::from(r), u32::from(c), u32::from(last.max(c)));
                    }
                }
                _ => {}
            }
        }
        if r0 != u32::MAX {
            s.dense = (u64::from(r1 - r0) + 1) * (u64::from(c1.saturating_sub(c0)) + 1);
        }
        out.push(s);
    }
    Ok(out)
}

/// Refuse a workbook calamine would store past `[viewers] max_cells` (values and formulas
/// are both stored densely, for every sheet at once).
pub(super) fn precheck(bytes: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<Vec<SheetScan>, LoadError> {
    let stream = workbook_stream(bytes, caps.max_file_bytes)?;
    let sheets = scan(&stream, ctl)?;
    let total: u64 = sheets.iter().map(|s| s.dense).fold(0, u64::saturating_add);
    if total > caps.max_cells {
        return Err(LoadError::Limit { key: "viewers.max_cells" });
    }
    Ok(sheets)
}

fn cell_of(v: &Data, is_1904: bool) -> Cell {
    match v {
        Data::Empty => Cell::Empty,
        Data::Int(i) => Cell::Number(*i as f64),
        Data::Float(f) => Cell::Number(*f),
        Data::String(s) => Cell::Text(s.clone()),
        Data::Bool(b) => Cell::Bool(*b),
        Data::DateTime(dt) => {
            let v = dt.as_f64();
            let shown = if dt.is_duration() {
                numfmt::format(v, "[h]:mm:ss", is_1904)
            } else {
                numfmt::default_datetime(v, is_1904)
            };
            match shown {
                Some(s) => Cell::DateTime(s),
                None => Cell::Number(v),
            }
        }
        Data::DateTimeIso(s) | Data::DurationIso(s) => Cell::DateTime(s.clone()),
        Data::Error(e) => Cell::Error(e.to_string()),
    }
}

pub(super) fn load(bytes: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<GridModel, LoadError> {
    precheck(bytes, caps, ctl)?;
    ctl.check()?;
    let mut wb = Xls::new(Cursor::new(bytes)).map_err(|e| match e {
        calamine::XlsError::Password => LoadError::Malformed(tr!("viewer-grid-encrypted").into()),
        e => LoadError::Malformed(tidy_message(&e.to_string())),
    })?;
    let is_1904 = wb.has_1904_epoch();
    let meta: Vec<(String, bool)> = wb
        .sheets_metadata()
        .iter()
        .filter(|s| matches!(s.typ, SheetType::WorkSheet | SheetType::MacroSheet | SheetType::DialogSheet))
        .map(|s| (s.name.clone(), s.visible != SheetVisible::Visible))
        .collect();
    let mut sheets = Vec::new();
    for (name, hidden) in meta {
        ctl.check()?;
        let mut b = SheetBuilder::new(caps.max_cells);
        if let Ok(range) = wb.worksheet_range(&name) {
            let (sr, sc) = range.start().unwrap_or((0, 0));
            for (n, (r, c, v)) in range.used_cells().enumerate() {
                if (n as u64).is_multiple_of(CHECK_EVERY) {
                    ctl.check()?;
                }
                if !b.push(sr + r as u32, sc + c as u32, cell_of(v, is_1904)) {
                    break;
                }
            }
        }
        if let Ok(f) = wb.worksheet_formula(&name) {
            let (sr, sc) = f.start().unwrap_or((0, 0));
            for (r, c, v) in f.used_cells() {
                if !v.is_empty() && !b.formula(sr + r as u32, sc + c as u32, format!("={v}")) {
                    break;
                }
            }
        }
        sheets.push((SheetInfo { name, rows: 0, cols: 0, hidden, kind: super::SheetKind::Sheet }, b.finish()));
    }
    if sheets.is_empty() {
        return Err(LoadError::Malformed(tr!("viewer-grid-no-sheets").into()));
    }
    let infos: Vec<SheetInfo> = sheets.iter().map(|(i, _)| i.clone()).collect();
    let first = first_visible(&infos);
    let mut facts = Vec::new();
    let mut warnings = Vec::new();
    sheet_facts(&mut facts, &infos, sheets.get(first).map(|(_, d)| d));
    if is_1904 {
        facts.push((tr!("viewer-grid-fact-dates").to_string(), tr!("viewer-grid-1904").to_string()));
    }
    for (_, d) in &sheets {
        sheet_warnings(&mut warnings, d);
    }
    warnings.dedup();
    Ok(GridModel { format: Format::Xls, source: Box::new(Book::loaded(sheets)), facts, warnings, first_sheet: first })
}
