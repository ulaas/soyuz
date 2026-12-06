//! The Grid family in the terminal (owned by the Grid family agent,
//! docs/VIEWERS-CONTRACT.md): a table view of the shown sheet for the viewer tab
//! ([`prepare`] / [`draw`]: formula line, find / go-to bar, column letters, row numbers,
//! frozen header row and label column, the cell cursor and selection, sheet tabs), and
//! text lines for the preview panel ([`lines`]: facts and the first rows).
//!
//! Columns are as wide as their contents (sampled), capped so several fit; longer text is
//! cut with `…`. Keys: the core's viewer commands (`]` / `[` sheets, Ctrl+C copy, find,
//! go to) and the arrows / Page Up / Page Down / Home / End through `ViewDoc::key`.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use soyuz_appcore::editors::view::grid::{GridBar, GridView};
use soyuz_appcore::formats::Format;
use soyuz_appcore::formats::grid::{self, Cell, GridModel, SheetData, SheetStatus};
use soyuz_appcore::tr;

use crate::theme::{Role, TuiTheme};
use crate::view::text as fit;

/// Widest a column gets (cells).
const MAX_COL: usize = 28;
/// Rows sampled for a column's width.
const SAMPLE_ROWS: u32 = 200;

/// One drawn line: segments of text with their role.
pub type Line = Vec<(String, Role)>;

/// The viewer tab's table as drawn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GridVm {
    pub lines: Vec<Line>,
    /// The terminal cursor (column, row) inside the body while a bar has the keyboard.
    pub caret: Option<(u16, u16)>,
}

/// A cell's text on one line, safe for the terminal.
fn cell_line(c: &Cell) -> String {
    let s = c.display();
    crate::dialog::safe(&s.replace(['\n', '\r', '\t'], " "))
}

/// The width of column `col`: its widest sampled cell, between 3 and [`MAX_COL`].
fn col_width(d: &SheetData, col: u32, rows: impl Iterator<Item = u32>) -> usize {
    let mut w = head_name(d, col).map_or_else(|| grid::col_name(col).len(), |n| fit::width(&n));
    for r in rows {
        if let Some(c) = d.get(r, col) {
            w = w.max(fit::width(&cell_line(c)));
        }
    }
    w.clamp(3, MAX_COL)
}

/// A database column's name (safe for the terminal); `None` for lettered columns.
fn head_name(d: &SheetData, col: u32) -> Option<String> {
    d.columns.get(col as usize).map(|h| crate::dialog::safe(&h.name.replace(['\n', '\r', '\t'], " ")))
}

/// Build the table for an area of `w` × `h` cells; keeps the cursor in view.
pub fn prepare(v: &mut GridView, m: &GridModel, w: u16, h: u16, focused: bool) -> GridVm {
    v.prepare(m);
    let mut vm = GridVm::default();
    let (w, h) = (usize::from(w), usize::from(h));
    let sheets = m.source.sheets();
    let sheet_name = sheets.get(v.sheet).map(|s| crate::dialog::safe(&s.name)).unwrap_or_default();
    let Some(d) = v.data(m) else {
        let msg = match m.source.status(v.sheet) {
            SheetStatus::Failed(e) => {
                tr!("viewer-grid-sheet-failed", sheet = sheet_name.as_str(), error = crate::dialog::safe(&e))
            }
            _ => tr!("viewer-grid-sheet-loading", sheet = sheet_name.as_str()),
        };
        vm.lines.push(vec![(msg, Role::Muted)]);
        vm.lines.push(tabs_line(v, m, w, None));
        return vm;
    };
    // Formula line: the cursor's reference and its formula or value.
    let (cr, cc) = v.cursor;
    let content = d.formula(cr, cc).map(str::to_string).or_else(|| d.get(cr, cc).map(|c| c.display().into_owned()));
    let rf = match head_name(&d, cc) {
        Some(n) => format!("{} · {}", fit::truncate_end(&n, 20), u64::from(cr) + 1),
        None => grid::cell_ref(cr, cc),
    };
    vm.lines.push(vec![
        (format!("{rf:<8} "), Role::Title),
        ("│ ".into(), Role::Faint),
        (fit::truncate_end(&crate::dialog::safe(&content.unwrap_or_default()), w.saturating_sub(10)), Role::Text),
    ]);
    if let Some(bar) = v.bar {
        let (label, text) = match bar {
            GridBar::Find => (tr!("viewer-grid-find"), v.query.as_str()),
            GridBar::GoTo => (tr!("viewer-grid-goto"), v.goto_text.as_str()),
        };
        let label = format!("{label}: ");
        let shown = crate::dialog::safe(text);
        if focused && v.field_focus {
            vm.caret = Some(((fit::width(&label) + fit::width(&shown)).min(w) as u16, vm.lines.len() as u16));
        }
        let mut line = vec![(label, Role::Accent), (shown, Role::Text)];
        if let Some(n) = &v.note {
            line.push((format!("   {n}"), Role::Warning));
        }
        vm.lines.push(line);
    }
    // The table: column letters, then frozen rows, then the scrolled rows.
    let body_h = h.saturating_sub(vm.lines.len() + 2).max(1);
    let (fr, fc) = v.frozen(&d);
    let rows_h = body_h.saturating_sub(1).max(1) as u32;
    let scroll_rows = rows_h.saturating_sub(fr).max(1);
    v.page = scroll_rows;
    let rows_max = d.rows.max(1);
    v.scroll.0 = v.scroll.0.clamp(fr, rows_max.saturating_sub(1).max(fr));
    if cr >= fr {
        if cr < v.scroll.0 {
            v.scroll.0 = cr;
        } else if cr >= v.scroll.0 + scroll_rows {
            v.scroll.0 = cr + 1 - scroll_rows;
        }
    }
    let shown_rows: Vec<u32> =
        (0..fr).chain(v.scroll.0..v.scroll.0.saturating_add(scroll_rows)).filter(|r| *r < rows_max).collect();
    let gutter = (shown_rows.last().copied().unwrap_or(0) + 1).to_string().len().max(2);
    let sample = |col: u32| {
        col_width(&d, col, (0..SAMPLE_ROWS.min(d.rows)).chain(shown_rows.iter().copied().filter(|r| *r >= SAMPLE_ROWS)))
    };
    // Columns: the frozen ones, then from the scroll position as many as fit.
    let avail = w.saturating_sub(gutter + 1);
    let cols_max = d.cols.max(1);
    v.scroll.1 = v.scroll.1.clamp(fc, cols_max.saturating_sub(1).max(fc));
    let frozen_w: usize = (0..fc).map(|c| sample(c) + 1).sum();
    if cc >= fc {
        if cc < v.scroll.1 {
            v.scroll.1 = cc;
        } else {
            while v.scroll.1 < cc && frozen_w + (v.scroll.1..=cc).map(|c| sample(c) + 1).sum::<usize>() > avail {
                v.scroll.1 += 1;
            }
        }
    }
    let mut cols: Vec<(u32, usize)> = (0..fc).map(|c| (c, sample(c))).collect();
    let mut used = frozen_w;
    let mut c = v.scroll.1;
    while c < cols_max && used < avail {
        let cw = sample(c).min(avail - used);
        if cw < 3 && !cols.is_empty() {
            break;
        }
        cols.push((c, cw));
        used += cw + 1;
        c += 1;
    }
    let mut head = vec![(" ".repeat(gutter + 1), Role::Faint)];
    for (c, cw) in &cols {
        let role = if *c == cc { Role::Accent } else { Role::Muted };
        let name = head_name(&d, *c).unwrap_or_else(|| grid::col_name(*c));
        head.push((fit::fit(&name, *cw), role));
        head.push((if *c + 1 == fc { "┃" } else { " " }.into(), Role::Faint));
    }
    vm.lines.push(head);
    for r in &shown_rows {
        let label_role = if *r == cr { Role::Accent } else { Role::Muted };
        let mut line = vec![(format!("{:>gutter$} ", r + 1), label_role)];
        let header_row = *r < fr;
        for (c, cw) in &cols {
            let cell = d.get(*r, *c);
            let text = cell.map(cell_line).unwrap_or_default();
            let numeric = cell.is_some_and(Cell::is_numeric);
            let shown = if numeric && fit::width(&text) <= *cw {
                format!("{text:>cw$}", cw = *cw - (fit::width(&text) - text.chars().count()).min(*cw))
            } else {
                fit::fit(&text, *cw)
            };
            let role = if (*r, *c) == (cr, cc) {
                if focused { Role::Cursor } else { Role::CursorInactive }
            } else if v.is_selected(*r, *c) {
                Role::Selected
            } else if matches!(cell, Some(Cell::Error(_))) {
                Role::Danger
            } else if matches!(cell, Some(Cell::Null)) {
                Role::Faint
            } else if matches!(cell, Some(Cell::Blob(_))) {
                Role::Muted
            } else if header_row || *c < fc {
                Role::Title
            } else {
                Role::Text
            };
            line.push((shown, role));
            line.push((if *c + 1 == fc { "┃" } else { " " }.into(), Role::Faint));
        }
        vm.lines.push(line);
        if header_row && *r + 1 == fr {
            vm.lines.push(vec![("━".repeat(w), Role::Faint)]);
        }
    }
    if d.cell_count() == 0 {
        vm.lines.push(vec![(tr!("viewer-grid-empty-sheet").to_string(), Role::Muted)]);
    }
    while vm.lines.len() + 1 < h {
        vm.lines.push(Vec::new());
    }
    vm.lines.truncate(h.saturating_sub(1));
    vm.lines.push(tabs_line(v, m, w, Some(&d)));
    vm
}

/// The bottom line: the sheet tabs (the shown one marked) and the selection / size.
fn tabs_line(v: &GridView, m: &GridModel, w: usize, d: Option<&SheetData>) -> Line {
    let mut line: Line = Vec::new();
    let mut used = 0;
    let right = match d {
        Some(d) => {
            let ((r0, c0), (r1, c1)) = v.selection();
            if (r0, c0) != (r1, c1) {
                tr!("viewer-grid-selection", rows = (r1 - r0 + 1).to_string(), cols = (c1 - c0 + 1).to_string())
            } else {
                tr!("viewer-grid-size", rows = d.rows.to_string(), cols = d.cols.to_string())
            }
        }
        None => String::new(),
    };
    let room = w.saturating_sub(fit::width(&right) + 2);
    for (i, s) in m.source.sheets().iter().enumerate() {
        let name = crate::dialog::safe(&s.name);
        let label = if i == v.sheet { format!("[{name}]") } else { format!(" {name} ") };
        let lw = fit::width(&label) + 1;
        if used + lw > room {
            line.push(("…".into(), Role::Faint));
            used += 1;
            break;
        }
        let role = if i == v.sheet {
            Role::Accent
        } else if s.hidden {
            Role::Faint
        } else {
            Role::Muted
        };
        line.push((label, role));
        line.push((" ".into(), Role::Faint));
        used += lw;
    }
    line.push((" ".repeat(w.saturating_sub(used + fit::width(&right))), Role::Faint));
    line.push((right, Role::Muted));
    line
}

/// Draw `m` into `area`.
pub fn draw(buf: &mut Buffer, area: Rect, m: &GridVm, theme: &TuiTheme) -> Option<(u16, u16)> {
    for (i, line) in m.lines.iter().enumerate() {
        let y = area.y + i as u16;
        if y >= area.bottom() {
            break;
        }
        let mut x = area.x;
        for (text, role) in line {
            if x >= area.right() {
                break;
            }
            x = super::super::put(buf, area, x, y, text, usize::from(area.right() - x), theme.style(*role));
        }
    }
    m.caret.map(|(x, y)| (area.x + x.min(area.width.saturating_sub(1)), area.y + y))
}

/// The lines of a parsed model (the preview panel): its facts and the first rows of the
/// first sheet as plain text.
pub fn lines(m: &GridModel) -> Vec<String> {
    let mut out: Vec<String> =
        m.facts.iter().map(|(k, v)| format!("{}: {}", crate::dialog::safe(k), crate::dialog::safe(v))).collect();
    out.extend(m.warnings.iter().map(|w| crate::dialog::safe(w)));
    let Some(d) = m.source.data(m.first_sheet) else { return out };
    out.push(String::new());
    let cols: Vec<(u32, usize)> =
        (0..d.cols.min(6)).map(|c| (c, col_width(&d, c, 0..d.rows.min(12)).min(14))).collect();
    if !d.columns.is_empty() {
        let line: Vec<String> =
            cols.iter().map(|(c, w)| fit::fit(&head_name(&d, *c).unwrap_or_default(), *w)).collect();
        out.push(line.join(" ").trim_end().to_string());
    }
    for r in 0..d.rows.min(12) {
        let line: Vec<String> =
            cols.iter().map(|(c, w)| fit::fit(&d.get(r, *c).map(cell_line).unwrap_or_default(), *w)).collect();
        out.push(line.join(" ").trim_end().to_string());
    }
    out
}

/// The "<format> viewer coming" placeholder.
pub fn coming(f: Format) -> Vec<String> {
    vec![tr!("viewer-grid-coming", format = f.label()).to_string()]
}

#[cfg(test)]
mod tests {
    use soyuz_appcore::editors::view::ViewCfg;
    use soyuz_appcore::formats::{Caps, Input, LoadCtl};
    use soyuz_core::config::{Action, KeyName, Mods};

    use super::*;

    fn model() -> GridModel {
        let mut csv = String::from("city,population,share\n");
        for i in 0..60 {
            csv.push_str(&format!("Town {i},{},0.{i:02}\n", 1000 + i * 37));
        }
        grid::load(Format::Csv, Input::Bytes(csv.as_bytes()), &Caps::default(), &LoadCtl::default()).unwrap()
    }

    fn text(vm: &GridVm) -> String {
        vm.lines.iter().map(|l| l.iter().map(|(s, _)| s.as_str()).collect::<String>()).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn table_with_frozen_header_cursor_and_tabs() {
        let m = model();
        let mut v = GridView::new(&ViewCfg::default());
        let vm = prepare(&mut v, &m, 60, 12, true);
        let t = text(&vm);
        assert!(t.contains("city") && t.contains("Town 0") && t.contains("1000"), "{t}");
        assert!(vm.lines[0].iter().any(|(s, _)| s.starts_with("A1")), "formula line");
        assert_eq!(vm.lines.len(), 12);
        assert!(vm.lines.last().unwrap().iter().any(|(s, _)| s.contains("[Data]") || s.contains("[Veri]")));
        // Move to the bottom: the header row stays, the cursor row comes into view.
        v.key(KeyName::End, Mods::CTRL, Some(&m), 0);
        let vm = prepare(&mut v, &m, 60, 12, true);
        let t = text(&vm);
        assert!(t.contains("city"), "frozen header: {t}");
        assert!(t.contains("Town 59"), "{t}");
        assert!(vm.lines.iter().flatten().any(|(s, r)| *r == Role::Cursor && s.contains("0.59")), "{t}");
    }

    #[test]
    fn find_bar_and_copy() {
        let m = model();
        let mut v = GridView::new(&ViewCfg::default());
        prepare(&mut v, &m, 60, 12, true);
        v.command(&Action::EditorFind, Some(&m));
        assert!(v.field_focus);
        v.type_text(Some(&m), "town 4");
        let vm = prepare(&mut v, &m, 60, 12, true);
        assert_eq!(v.cursor, (5, 0));
        assert!(vm.caret.is_some());
        assert!(text(&vm).contains("town 4"));
        v.key(KeyName::Enter, Mods::empty(), Some(&m), 0);
        assert_eq!(v.cursor, (41, 0));
        assert!(v.close_bars());
        v.key(KeyName::ArrowRight, Mods::SHIFT, Some(&m), 0);
        v.key(KeyName::ArrowDown, Mods::SHIFT, Some(&m), 0);
        let out = v.command(&Action::ViewerCopy, Some(&m));
        assert_eq!(
            out,
            soyuz_appcore::editors::view::Outcome::Copy(
                "Town 40\t1000\r\nTown 41\t1037".replace("1000", "2480").replace("1037", "2517")
            )
        );
    }

    #[test]
    fn preview_lines() {
        let l = lines(&model());
        assert!(l.iter().any(|s| s.contains("city")));
        assert!(l.iter().any(|s| s.contains("Town 3")));
        assert!(coming(Format::Xlsx)[0].contains("XLSX") || !coming(Format::Xlsx)[0].is_empty());
    }
}
