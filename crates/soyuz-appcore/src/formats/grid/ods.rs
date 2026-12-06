//! OpenDocument spreadsheets (`.ods`): an own streaming reader over `content.xml`.
//!
//! Not calamine's: its ODS reader expands `number-columns-repeated` /
//! `number-rows-repeated` into dense rows, and a sheet's trailing "1 048 576 blank rows ×
//! 16 384 blank cells" is common in real files. Here blank repeats only move the row and
//! column counters; repeated *values* count against `[viewers] max_cells`. The part is
//! inflated through a byte budget (a zip bomb ends there), and each cell's shown text is
//! the `<text:p>` the application saved (so number formats come for free).

use std::io::{BufReader, Read};

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

use super::{
    Book, CHECK_EVERY, Cell, GridModel, MAX_COLS, MAX_ROWS, SheetBuilder, SheetInfo, first_visible, sheet_facts,
    sheet_warnings,
};
use crate::formats::{Caps, Format, LoadCtl, LoadError};

/// Most characters kept from one cell.
const MAX_CELL_TEXT: usize = 32 * 1024;

/// A reader that stops after `left` bytes and remembers that it had to.
struct Budget<R> {
    inner: R,
    left: u64,
    hit: bool,
}

impl<R: Read> Read for Budget<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.left == 0 {
            // One probe byte tells a part that ends exactly here from a longer one.
            let mut probe = [0u8; 1];
            if self.inner.read(&mut probe)? > 0 {
                self.hit = true;
            }
            return Ok(0);
        }
        let n = buf.len().min(self.left.min(usize::MAX as u64) as usize);
        let got = self.inner.read(&mut buf[..n])?;
        self.left -= got as u64;
        Ok(got)
    }
}

/// The inflated-bytes budget of a zip part (`[viewers] max_file_mib` × 4, at least 1 MiB).
pub(super) fn part_budget(caps: &Caps) -> u64 {
    caps.max_file_bytes.saturating_mul(4).max(1 << 20)
}

fn local(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, l)| l)
}

fn attr(e: &BytesStart<'_>, key: &str) -> Option<String> {
    e.attributes().with_checks(false).flatten().find(|a| local(a.key.as_ref()) == key).map(|a| {
        a.normalized_value(XmlVersion::Implicit1_0).map(|v| v.into_owned()).unwrap_or_else(|_| a.value.to_string())
    })
}

fn repeat(e: &BytesStart<'_>, key: &str, max: u32) -> u32 {
    attr(e, key).and_then(|v| v.trim().parse::<u64>().ok()).map_or(1, |n| n.clamp(1, u64::from(max)) as u32)
}

/// `of:=SUM([.A1:.A3])` → `=SUM(A1:A3)`.
fn formula(f: &str) -> String {
    let f = f.split_once(':').filter(|(ns, _)| ns.chars().all(|c| c.is_ascii_alphabetic())).map_or(f, |(_, r)| r);
    let f = f.replace("[.", "").replace(":.", ":").replace(['[', ']'], "");
    if f.starts_with('=') { f } else { format!("={f}") }
}

/// The open cell: its attributes and text.
struct OpenCell {
    rep: u32,
    kind: String,
    value: Option<String>,
    date: Option<String>,
    time: Option<String>,
    boolean: Option<String>,
    formula: Option<String>,
    text: String,
    paras: u32,
}

impl OpenCell {
    fn new(e: &BytesStart<'_>) -> OpenCell {
        OpenCell {
            rep: repeat(e, "number-columns-repeated", MAX_COLS),
            kind: attr(e, "value-type").unwrap_or_default(),
            value: attr(e, "value"),
            date: attr(e, "date-value"),
            time: attr(e, "time-value"),
            boolean: attr(e, "boolean-value"),
            formula: attr(e, "formula"),
            text: String::new(),
            paras: 0,
        }
    }

    fn push(&mut self, s: &str) {
        if self.text.len() < MAX_CELL_TEXT {
            let room = MAX_CELL_TEXT - self.text.len();
            let cut = s.char_indices().map(|(i, c)| i + c.len_utf8()).take_while(|e| *e <= room).last().unwrap_or(0);
            self.text.push_str(&s[..cut]);
        }
    }

    fn cell(&self) -> Cell {
        let text = self.text.clone();
        let num = || self.value.as_deref().and_then(|v| v.trim().parse::<f64>().ok());
        match self.kind.as_str() {
            "float" | "percentage" | "currency" => match num() {
                Some(n) if text.is_empty() => Cell::Number(n),
                Some(n) => Cell::Formatted(n, text),
                None if text.is_empty() => Cell::Empty,
                None => Cell::Text(text),
            },
            "date" => Cell::DateTime(if text.is_empty() {
                let d = self.date.clone().unwrap_or_default();
                d.strip_suffix("T00:00:00").map(str::to_string).unwrap_or_else(|| d.replace('T', " "))
            } else {
                text
            }),
            "time" => Cell::DateTime(if text.is_empty() { self.time.clone().unwrap_or_default() } else { text }),
            "boolean" => Cell::Bool(self.boolean.as_deref().is_some_and(|b| b.eq_ignore_ascii_case("true"))),
            _ if text.is_empty() => Cell::Empty,
            _ if text.starts_with('#') && self.formula.is_some() && text.ends_with(['!', '?', 'A']) => {
                Cell::Error(text)
            }
            _ => Cell::Text(text),
        }
    }
}

/// The sheet being read.
struct Table {
    info: SheetInfo,
    b: SheetBuilder,
    row: u32,
}

pub(super) fn load(bytes: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<GridModel, LoadError> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| LoadError::Malformed(super::tidy_message(&e.to_string())))?;
    let part = zip.by_name("content.xml").map_err(|_| LoadError::Malformed(tr!("viewer-grid-no-content").into()))?;
    let budget = Budget { inner: part, left: part_budget(caps), hit: false };
    let mut xml = quick_xml::Reader::from_reader(BufReader::new(budget));
    {
        let c = xml.config_mut();
        c.check_end_names = false;
        c.trim_text(false);
    }
    let mut sheets: Vec<(SheetInfo, super::SheetData)> = Vec::new();
    let mut used: u64 = 0;
    let mut table: Option<Table> = None;
    // The open row: its repeat count and cells (column, cell, formula).
    let mut row: Option<OpenRow> = None;
    let mut col: u32 = 0;
    let mut cell: Option<OpenCell> = None;
    let mut skip_depth = 0u32; // inside <office:annotation> / nested tables
    let mut damaged = false;
    let mut events: u64 = 0;
    let mut buf = Vec::new();
    loop {
        buf.clear();
        events += 1;
        if events.is_multiple_of(CHECK_EVERY) {
            ctl.check()?;
        }
        let ev = match xml.read_event_into(&mut buf) {
            Ok(ev) => ev,
            Err(_) => {
                damaged = true;
                break;
            }
        };
        match ev {
            Event::Eof => break,
            Event::Start(ref e) | Event::Empty(ref e) => {
                let empty = matches!(ev, Event::Empty(_));
                let name = local(e.name().as_ref()).to_string();
                if skip_depth > 0 {
                    if !empty {
                        skip_depth += 1;
                    }
                    continue;
                }
                match name.as_str() {
                    "table" if table.is_none() && !empty => {
                        let name = attr(e, "name").unwrap_or_else(|| tr!("viewer-grid-sheet-n", n = sheets.len() + 1));
                        let hidden = attr(e, "display").is_some_and(|d| d == "false");
                        let left = caps.max_cells.saturating_sub(used);
                        table = Some(Table {
                            info: SheetInfo { name, rows: 0, cols: 0, hidden, kind: super::SheetKind::Sheet },
                            b: SheetBuilder::new(left.max(1)),
                            row: 0,
                        });
                        if left == 0
                            && let Some(t) = table.as_mut()
                        {
                            // The cap was spent on earlier sheets.
                            t.b.truncated = true;
                            t.b.stored = t.b.max;
                        }
                    }
                    "table" | "annotation" if !empty => skip_depth = 1,
                    "table-row" if table.is_some() && cell.is_none() => {
                        let rep = repeat(e, "number-rows-repeated", MAX_ROWS);
                        col = 0;
                        if empty {
                            if let Some(t) = table.as_mut() {
                                t.row = t.row.saturating_add(rep).min(MAX_ROWS);
                            }
                        } else {
                            row = Some((rep, Vec::new()));
                        }
                    }
                    "table-cell" | "covered-table-cell" if row.is_some() && cell.is_none() => {
                        let c = OpenCell::new(e);
                        if empty {
                            let v = c.cell();
                            if !matches!(v, Cell::Empty) || c.formula.is_some() {
                                add_cells(&mut row, col, &c, v);
                            }
                            col = col.saturating_add(c.rep).min(MAX_COLS);
                        } else {
                            cell = Some(c);
                        }
                    }
                    "p" | "h" if cell.is_some() => {
                        if let Some(c) = cell.as_mut() {
                            if c.paras > 0 {
                                c.push("\n");
                            }
                            c.paras += 1;
                        }
                    }
                    "s" if cell.is_some() => {
                        let n = attr(e, "c").and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).min(64);
                        if let Some(c) = cell.as_mut() {
                            c.push(&" ".repeat(n));
                        }
                    }
                    "tab" if cell.is_some() => {
                        if let Some(c) = cell.as_mut() {
                            c.push("\t");
                        }
                    }
                    "line-break" if cell.is_some() => {
                        if let Some(c) = cell.as_mut() {
                            c.push("\n");
                        }
                    }
                    _ => {}
                }
            }
            Event::End(ref e) => {
                if skip_depth > 0 {
                    skip_depth -= 1;
                    continue;
                }
                match local(e.name().as_ref()) {
                    "table-cell" | "covered-table-cell" => {
                        if let Some(c) = cell.take() {
                            let v = c.cell();
                            add_cells(&mut row, col, &c, v);
                            col = col.saturating_add(c.rep).min(MAX_COLS);
                        }
                    }
                    "table-row" => {
                        if let (Some((rep, cells)), Some(t)) = (row.take(), table.as_mut()) {
                            flush_row(t, rep, &cells, ctl)?;
                        }
                    }
                    "table" => {
                        if let Some(t) = table.take() {
                            let data = t.b.finish();
                            used += data.cell_count() as u64;
                            sheets.push((t.info, data));
                        }
                    }
                    _ => {}
                }
            }
            Event::Text(t) => {
                if let Some(c) = cell.as_mut() {
                    c.push(&t.xml10_content());
                }
            }
            Event::CData(t) => {
                if let Some(c) = cell.as_mut() {
                    c.push(&t.xml10_content());
                }
            }
            Event::GeneralRef(g) => {
                if let Some(c) = cell.as_mut() {
                    if let Ok(Some(ch)) = g.resolve_char_ref() {
                        c.push(ch.encode_utf8(&mut [0u8; 4]));
                    } else {
                        let s = match &*g {
                            "amp" => "&",
                            "lt" => "<",
                            "gt" => ">",
                            "quot" => "\"",
                            "apos" => "'",
                            _ => "",
                        };
                        c.push(s);
                    }
                }
            }
            _ => {}
        }
    }
    if xml.get_ref().get_ref().hit {
        return Err(LoadError::Limit { key: "viewers.max_file_mib" });
    }
    // A table cut by damage keeps what it read.
    if let Some(mut t) = table.take() {
        t.b.damaged();
        let data = t.b.finish();
        sheets.push((t.info, data));
    }
    if sheets.is_empty() {
        return Err(LoadError::Malformed(tr!("viewer-grid-no-sheets").into()));
    }
    if damaged && let Some((_, d)) = sheets.last_mut() {
        d.damaged = true;
    }
    let first = first_visible(&sheets.iter().map(|(i, _)| i.clone()).collect::<Vec<_>>());
    let mut facts = Vec::new();
    let mut warnings = Vec::new();
    let infos: Vec<SheetInfo> = sheets.iter().map(|(i, _)| i.clone()).collect();
    sheet_facts(&mut facts, &infos, sheets.get(first).map(|(_, d)| d));
    for (_, d) in &sheets {
        sheet_warnings(&mut warnings, d);
    }
    warnings.dedup();
    Ok(GridModel { format: Format::Ods, source: Box::new(Book::loaded(sheets)), facts, warnings, first_sheet: first })
}

/// Add a finished cell (and its column repeats) to the open row.
/// The row being read: its index and its cells (column, value, formula).
type OpenRow = (u32, Vec<(u32, Cell, Option<String>)>);

fn add_cells(row: &mut Option<OpenRow>, col: u32, c: &OpenCell, v: Cell) {
    let Some((_, cells)) = row.as_mut() else { return };
    if matches!(v, Cell::Empty) && c.formula.is_none() {
        return;
    }
    let f = c.formula.as_deref().map(formula);
    for k in 0..c.rep {
        let at = col.saturating_add(k);
        if at >= MAX_COLS || cells.len() >= MAX_COLS as usize {
            break;
        }
        cells.push((at, v.clone(), f.clone()));
    }
}

/// Store the open row `rep` times.
fn flush_row(
    t: &mut Table,
    rep: u32,
    cells: &[(u32, Cell, Option<String>)],
    ctl: &LoadCtl<'_>,
) -> Result<(), LoadError> {
    if cells.is_empty() {
        t.row = t.row.saturating_add(rep).min(MAX_ROWS);
        return Ok(());
    }
    for _ in 0..rep {
        if t.row >= MAX_ROWS || t.b.is_full() {
            break;
        }
        for (c, v, f) in cells {
            if !t.b.push(t.row, *c, v.clone()) {
                break;
            }
            if let Some(f) = f {
                t.b.formula(t.row, *c, f.clone());
            }
        }
        t.row += 1;
        if u64::from(t.row) % CHECK_EVERY == 0 {
            ctl.check()?;
        }
    }
    Ok(())
}
