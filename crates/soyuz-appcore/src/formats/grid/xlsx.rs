//! Office Open XML workbooks (`.xlsx`, `.xlsm`) and Excel binary workbooks (`.xlsb`)
//! through calamine's streaming cell readers, one sheet at a time.
//!
//! * [`prescan`] inflates every zip part calamine reads whole (shared strings, styles,
//!   the workbook, relationships) through one byte budget first, so a zip bomb in those
//!   parts is refused before calamine allocates anything. Worksheets are streamed.
//! * Cells come from `worksheet_cells_reader` (never `worksheet_range`, which allocates the
//!   declared dimension densely: `A1` + `XFD1048576` would be 17 billion cells), into a
//!   sparse [`SheetBuilder`] that stops at `[viewers] max_cells`.
//! * Number formats come from the cell's style; formulas from a second streaming pass.
//! * Column widths and frozen panes are read from the sheet XML's head (xlsx only).

use std::io::{BufReader, Cursor, Read};
use std::sync::{Arc, Mutex};

use calamine::{DataRef, Reader, SheetType, SheetVisible, Xlsb, Xlsx};
use quick_xml::events::Event;

use super::ods::part_budget;
use super::{
    Book, CHECK_EVERY, Cell, GridModel, MAX_COLS, SheetBuilder, SheetData, SheetInfo, SheetLoader, first_visible, lock,
    numfmt, sheet_facts, sheet_warnings, tidy_message,
};
use crate::formats::{Caps, Format, LoadCtl, LoadError};
use crate::services::preview_xml::{self, X};

type Src = Cursor<Arc<[u8]>>;

enum Wb {
    Xlsx(Box<Xlsx<Src>>),
    Xlsb(Box<Xlsb<Src>>),
}

/// Reads the sheets of one workbook on demand.
struct Loader {
    wb: Mutex<Wb>,
    names: Vec<String>,
    /// The sheet XML part of each sheet (xlsx), for column widths and frozen panes.
    parts: Vec<Option<String>>,
    bytes: Arc<[u8]>,
    is_1904: bool,
}

fn bad(e: impl std::fmt::Display) -> LoadError {
    LoadError::Malformed(tidy_message(&e.to_string()))
}

/// Inflate the zip parts calamine reads whole, within [`part_budget`] bytes in all.
pub(super) fn prescan(bytes: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<(), LoadError> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(bad)?;
    let budget = part_budget(caps);
    let mut total: u64 = 0;
    for i in 0..zip.len() {
        ctl.check()?;
        let Ok(mut f) = zip.by_index(i) else { continue };
        let name = f.name().map(|n| n.to_ascii_lowercase()).unwrap_or_default();
        let read_whole = (name.ends_with(".xml") || name.ends_with(".rels") || name.ends_with(".bin"))
            && !name.starts_with("xl/worksheets/")
            && !name.starts_with("xl/media/")
            && !name.starts_with("xl/embeddings/")
            && !name.starts_with("xl/printersettings/")
            && !name.starts_with("docprops/");
        if !read_whole {
            continue;
        }
        let left = budget - total;
        let mut chunk = [0u8; 64 * 1024];
        let mut part = f.by_ref().take(left + 1);
        loop {
            let n = match part.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) => return Err(bad(e)),
            };
            total += n as u64;
            if total > budget {
                return Err(LoadError::Limit { key: "viewers.max_file_mib" });
            }
            ctl.check()?;
        }
    }
    Ok(())
}

/// The sheet XML parts by sheet name (`xl/workbook.xml` and its relationships).
fn sheet_parts(bytes: &[u8], caps: &Caps) -> Vec<(String, String)> {
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(bytes)) else { return Vec::new() };
    let mut read = |name: &str| -> Option<String> {
        let f = zip.by_name(name).ok()?;
        let mut buf = Vec::new();
        f.take(part_budget(caps)).read_to_end(&mut buf).ok()?;
        Some(preview_xml::decode(&buf))
    };
    let (Some(wb), Some(rels)) = (read("xl/workbook.xml"), read("xl/_rels/workbook.xml.rels")) else {
        return Vec::new();
    };
    let targets: Vec<(String, String)> = preview_xml::events(&rels, 200_000)
        .iter()
        .filter(|e| e.is_start("Relationship"))
        .filter_map(|e| Some((e.attr("Id")?.to_string(), e.attr("Target")?.to_string())))
        .collect();
    preview_xml::events(&wb, 200_000)
        .iter()
        .filter(|e: &&X| e.is_start("sheet"))
        .filter_map(|e| {
            let name = e.attr("name")?;
            let id = e.attr("id")?;
            let t = targets.iter().find(|(i, _)| i == id)?;
            Some((name.to_string(), crate::services::preview_office::resolve("xl", &t.1)))
        })
        .collect()
}

pub(super) fn load(format: Format, bytes: Arc<[u8]>, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<GridModel, LoadError> {
    prescan(&bytes, caps, ctl)?;
    ctl.check()?;
    let (wb, is_1904, meta) = if format == Format::Xlsb {
        let wb: Xlsb<Src> = Xlsb::new(Cursor::new(bytes.clone())).map_err(bad)?;
        let meta = wb.sheets_metadata().to_vec();
        (Wb::Xlsb(Box::new(wb)), false, meta)
    } else {
        let wb: Xlsx<Src> = Xlsx::new(Cursor::new(bytes.clone())).map_err(bad)?;
        let meta = wb.sheets_metadata().to_vec();
        let is_1904 = wb.has_1904_epoch();
        (Wb::Xlsx(Box::new(wb)), is_1904, meta)
    };
    let is_1904 = match &wb {
        Wb::Xlsb(b) => b.has_1904_epoch(),
        Wb::Xlsx(_) => is_1904,
    };
    let meta: Vec<_> = meta
        .into_iter()
        .filter(|s| matches!(s.typ, SheetType::WorkSheet | SheetType::MacroSheet | SheetType::DialogSheet))
        .collect();
    if meta.is_empty() {
        return Err(LoadError::Malformed(tr!("viewer-grid-no-sheets").into()));
    }
    let paths = if format == Format::Xlsb { Vec::new() } else { sheet_parts(&bytes, caps) };
    let infos: Vec<SheetInfo> = meta
        .iter()
        .map(|s| SheetInfo {
            name: s.name.clone(),
            rows: 0,
            cols: 0,
            hidden: s.visible != SheetVisible::Visible,
            kind: super::SheetKind::Sheet,
        })
        .collect();
    let loader = Arc::new(Loader {
        wb: Mutex::new(wb),
        names: meta.iter().map(|s| s.name.clone()).collect(),
        parts: meta.iter().map(|s| paths.iter().find(|(n, _)| *n == s.name).map(|(_, p)| p.clone())).collect(),
        bytes,
        is_1904,
    });
    let first = first_visible(&infos);
    let book = Book::lazy(infos.clone(), loader, caps);
    use super::GridSource;
    book.load_sheet(first, caps, ctl)?;
    let data = book.data(first);
    let mut facts = Vec::new();
    let mut warnings = Vec::new();
    sheet_facts(&mut facts, &infos, data.as_deref());
    if is_1904 {
        facts.push((tr!("viewer-grid-fact-dates").to_string(), tr!("viewer-grid-1904").to_string()));
    }
    if let Some(d) = &data {
        sheet_warnings(&mut warnings, d);
    }
    Ok(GridModel { format, source: Box::new(book), facts, warnings, first_sheet: first })
}

/// A cell of calamine's with its number format applied.
fn cell_of(v: &DataRef<'_>, code: Option<&str>, is_1904: bool) -> Cell {
    let num = |n: f64| match code.and_then(|c| numfmt::format(n, c, is_1904).map(|s| (c, s))) {
        Some((c, s)) if numfmt::is_date_code(c) => Cell::DateTime(s),
        Some((_, s)) => Cell::Formatted(n, s),
        None => Cell::Number(n),
    };
    match v {
        DataRef::Empty => Cell::Empty,
        DataRef::Int(i) => num(*i as f64),
        DataRef::Float(f) => num(*f),
        DataRef::String(s) => Cell::Text(s.clone()),
        DataRef::SharedString(s) => Cell::Text((*s).to_string()),
        DataRef::Bool(b) => Cell::Bool(*b),
        DataRef::DateTime(dt) => {
            let v = dt.as_f64();
            let shown = if dt.is_duration() {
                code.and_then(|c| numfmt::format(v, c, is_1904)).or_else(|| numfmt::format(v, "[h]:mm:ss", is_1904))
            } else {
                code.filter(|c| numfmt::is_date_code(c))
                    .and_then(|c| numfmt::format(v, c, is_1904))
                    .or_else(|| numfmt::default_datetime(v, is_1904))
            };
            shown.map_or(Cell::Number(v), Cell::DateTime)
        }
        DataRef::DateTimeIso(s) | DataRef::DurationIso(s) => Cell::DateTime(s.clone()),
        DataRef::Error(e) => Cell::Error(e.to_string()),
    }
}

/// The number format code of each style id.
fn style_codes(styles: &[calamine::Style]) -> Vec<Option<String>> {
    styles
        .iter()
        .map(|s| {
            let f = s.number_format.as_ref()?;
            if f.format_code.is_empty() || f.format_code.eq_ignore_ascii_case("general") {
                f.format_id.and_then(numfmt::builtin).filter(|c| *c != "General").map(str::to_string)
            } else {
                Some(f.format_code.clone())
            }
        })
        .collect()
}

impl Loader {
    /// Column widths and frozen panes from the head of sheet part `path` (before
    /// `<sheetData>`; damage here only loses the widths).
    fn sheet_head(&self, path: &str, b: &mut SheetBuilder) {
        let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(&self.bytes[..])) else { return };
        let Ok(f) = zip.by_name(path) else { return };
        let mut xml = quick_xml::Reader::from_reader(BufReader::new(f.take(16 << 20)));
        xml.config_mut().check_end_names = false;
        let mut buf = Vec::new();
        let mut default: Option<f32> = None;
        let attr = |e: &quick_xml::events::BytesStart<'_>, k: &str| -> Option<String> {
            e.attributes()
                .with_checks(false)
                .flatten()
                .find(|a| a.key.local_name().as_ref() == k)
                .map(|a| a.value.to_string())
        };
        for _ in 0..100_000 {
            buf.clear();
            match xml.read_event_into(&mut buf) {
                Ok(Event::Start(e) | Event::Empty(e)) => match e.local_name().as_ref() {
                    "sheetData" => break,
                    "col" => {
                        let n = |k: &str| attr(&e, k).and_then(|v| v.trim().parse::<f64>().ok());
                        if let (Some(min), Some(max), Some(w)) = (n("min"), n("max"), n("width"))
                            && min >= 1.0
                            && max >= min
                        {
                            b.col_width(min as u32 - 1, (max as u32).min(MAX_COLS) - 1, w as f32);
                        }
                    }
                    "sheetFormatPr" => {
                        default = attr(&e, "defaultColWidth").and_then(|v| v.trim().parse::<f32>().ok());
                    }
                    "pane" => {
                        let frozen = attr(&e, "state").is_some_and(|s| s.starts_with("frozen"));
                        let n = |k: &str| attr(&e, k).and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(0.0);
                        if frozen {
                            b.freeze(n("ySplit").max(0.0) as u32, n("xSplit").max(0.0) as u32);
                        }
                    }
                    _ => {}
                },
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
        if let Some(w) = default {
            b.col_width(0, MAX_COLS - 1, w);
        }
    }
}

impl SheetLoader for Loader {
    fn load(&self, sheet: usize, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<SheetData, LoadError> {
        let name = self.names.get(sheet).ok_or_else(|| LoadError::Malformed(String::new()))?;
        let mut b = SheetBuilder::new(caps.max_cells);
        if let Some(Some(path)) = self.parts.get(sheet) {
            self.sheet_head(path, &mut b);
        }
        let mut wb = lock(&self.wb);
        let mut n: u64 = 0;
        let tick = |n: &mut u64| -> Result<(), LoadError> {
            *n += 1;
            if (*n).is_multiple_of(CHECK_EVERY) { ctl.check() } else { Ok(()) }
        };
        match &mut *wb {
            Wb::Xlsx(x) => {
                {
                    let mut r = x.worksheet_cells_reader(name).map_err(bad)?;
                    let codes = style_codes(r.styles());
                    loop {
                        tick(&mut n)?;
                        match r.next_cell_with_style_id() {
                            Ok(Some((c, sid))) => {
                                let (row, col) = c.get_position();
                                let code = codes.get(sid).and_then(|c| c.as_deref());
                                if !b.push(row, col, cell_of(c.get_value(), code, self.is_1904)) {
                                    break;
                                }
                            }
                            Ok(None) => break,
                            Err(_) => {
                                b.damaged();
                                break;
                            }
                        }
                    }
                }
                if !b.is_full() {
                    let mut r = x.worksheet_cells_reader(name).map_err(bad)?;
                    loop {
                        tick(&mut n)?;
                        match r.next_formula() {
                            Ok(Some(c)) => {
                                let (row, col) = c.get_position();
                                let f = c.get_value();
                                if !f.is_empty() && !b.formula(row, col, format!("={f}")) {
                                    break;
                                }
                            }
                            Ok(None) | Err(_) => break,
                        }
                    }
                }
            }
            Wb::Xlsb(x) => {
                {
                    let mut r = x.worksheet_cells_reader(name).map_err(bad)?;
                    loop {
                        tick(&mut n)?;
                        match r.next_cell() {
                            Ok(Some(c)) => {
                                let (row, col) = c.get_position();
                                if !b.push(row, col, cell_of(c.get_value(), None, self.is_1904)) {
                                    break;
                                }
                            }
                            Ok(None) => break,
                            Err(_) => {
                                b.damaged();
                                break;
                            }
                        }
                    }
                }
                if !b.is_full() {
                    let mut r = x.worksheet_cells_reader(name).map_err(bad)?;
                    loop {
                        tick(&mut n)?;
                        match r.next_formula() {
                            Ok(Some(c)) => {
                                let (row, col) = c.get_position();
                                let f = c.get_value();
                                if !f.is_empty() && !b.formula(row, col, format!("={f}")) {
                                    break;
                                }
                            }
                            Ok(None) | Err(_) => break,
                        }
                    }
                }
            }
        }
        Ok(b.finish())
    }
}
