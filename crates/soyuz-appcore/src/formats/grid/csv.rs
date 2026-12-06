//! Delimited text (CSV / TSV / PSV): an own RFC 4180 reader. The encoding is detected
//! (UTF-8 with or without a byte-order mark, UTF-16 by mark or by its zero bytes,
//! otherwise Windows-1252), the delimiter sniffed (comma, tab, semicolon, pipe: the one
//! that splits the first lines most consistently) and the header guessed from the cell
//! types. Quoted fields may hold delimiters, doubled quotes and line breaks.

use std::borrow::Cow;

use super::{Book, CHECK_EVERY, Cell, GridModel, SheetBuilder, SheetInfo, sheet_facts, sheet_warnings};
use crate::formats::{Caps, Format, LoadCtl, LoadError};

const CANDIDATES: [char; 4] = [',', '\t', ';', '|'];
/// Lines looked at to pick the delimiter.
const SNIFF_LINES: usize = 64;

pub(super) fn load(
    format: Format,
    bytes: &[u8],
    ext: &str,
    caps: &Caps,
    ctl: &LoadCtl<'_>,
) -> Result<GridModel, LoadError> {
    let (text, encoding) = decode(bytes);
    ctl.check()?;
    let hint = match (format, ext) {
        (_, "psv") => Some('|'),
        (Format::Tsv, _) | (_, "tsv" | "tab") => Some('\t'),
        _ => None,
    };
    let delim = sniff(&text, hint);
    let data = parse(&text, delim, caps, ctl)?;
    let mut facts = Vec::new();
    let mut warnings = Vec::new();
    sheet_facts(&mut facts, &[], Some(&data));
    facts.push((tr!("viewer-grid-fact-delimiter").to_string(), delimiter_name(delim)));
    facts.push((tr!("viewer-grid-fact-encoding").to_string(), encoding.to_string()));
    facts.push((
        tr!("viewer-grid-fact-header").to_string(),
        if data.header { tr!("viewer-grid-yes") } else { tr!("viewer-grid-no") }.to_string(),
    ));
    sheet_warnings(&mut warnings, &data);
    let info = SheetInfo {
        name: tr!("viewer-grid-csv-sheet").to_string(),
        rows: 0,
        cols: 0,
        hidden: false,
        kind: super::SheetKind::Sheet,
    };
    Ok(GridModel { format, source: Box::new(Book::loaded(vec![(info, data)])), facts, warnings, first_sheet: 0 })
}

/// The delimiter's name for the facts.
fn delimiter_name(d: char) -> String {
    match d {
        ',' => tr!("viewer-grid-delim-comma"),
        '\t' => tr!("viewer-grid-delim-tab"),
        ';' => tr!("viewer-grid-delim-semicolon"),
        '|' => tr!("viewer-grid-delim-pipe"),
        _ => "?",
    }
    .to_string()
}

/// The text of `bytes` and the encoding's name.
pub(super) fn decode(bytes: &[u8]) -> (Cow<'_, str>, &'static str) {
    if let Some(rest) = bytes.strip_prefix(b"\xEF\xBB\xBF") {
        return (String::from_utf8_lossy(rest), "UTF-8 (BOM)");
    }
    if let Some(rest) = bytes.strip_prefix(b"\xFF\xFE") {
        return (encoding_rs::UTF_16LE.decode_without_bom_handling(rest).0, "UTF-16 LE");
    }
    if let Some(rest) = bytes.strip_prefix(b"\xFE\xFF") {
        return (encoding_rs::UTF_16BE.decode_without_bom_handling(rest).0, "UTF-16 BE");
    }
    // UTF-16 without a mark: text in Latin script has a zero in every other byte.
    let sample = &bytes[..bytes.len().min(4096) & !1];
    if sample.len() >= 4 {
        let half = sample.len() / 2;
        let even = sample.iter().step_by(2).filter(|b| **b == 0).count();
        let odd = sample.iter().skip(1).step_by(2).filter(|b| **b == 0).count();
        if odd * 10 >= half * 4 && even * 10 < half {
            return (encoding_rs::UTF_16LE.decode_without_bom_handling(bytes).0, "UTF-16 LE");
        }
        if even * 10 >= half * 4 && odd * 10 < half {
            return (encoding_rs::UTF_16BE.decode_without_bom_handling(bytes).0, "UTF-16 BE");
        }
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => (Cow::Borrowed(s), "UTF-8"),
        Err(_) => (encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes).0, "Windows-1252"),
    }
}

/// Field counts per line of the first lines, for each candidate (quotes respected).
fn sniff(text: &str, hint: Option<char>) -> char {
    let mut counts: [Vec<usize>; 4] = Default::default();
    let mut cur = [0usize; 4];
    let mut quoted = false;
    let mut lines = 0;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            '\r' | '\n' if !quoted => {
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                for (k, n) in cur.iter_mut().enumerate() {
                    counts[k].push(*n);
                    *n = 0;
                }
                lines += 1;
                if lines >= SNIFF_LINES {
                    break;
                }
            }
            c if !quoted => {
                if let Some(k) = CANDIDATES.iter().position(|d| *d == c) {
                    cur[k] += 1;
                }
            }
            _ => {}
        }
    }
    if lines < SNIFF_LINES && cur.iter().any(|n| *n > 0) {
        for (k, n) in cur.iter().enumerate() {
            counts[k].push(*n);
        }
    }
    // Score: lines agreeing with the most common non-zero count.
    let score = |v: &Vec<usize>| -> (usize, usize) {
        let mut freq: Vec<(usize, usize)> = Vec::new();
        for n in v.iter().filter(|n| **n > 0) {
            match freq.iter_mut().find(|(k, _)| k == n) {
                Some((_, f)) => *f += 1,
                None => freq.push((*n, 1)),
            }
        }
        freq.into_iter().map(|(n, f)| (f, n)).max().unwrap_or((0, 0))
    };
    let mut best = (hint.unwrap_or(','), (0usize, 0usize));
    for (k, d) in CANDIDATES.iter().enumerate() {
        let s = score(&counts[k]);
        let better = s.0 > best.1.0 || (s.0 == best.1.0 && s.1 > best.1.1);
        if s.0 > 0 && better {
            best = (*d, s);
        }
    }
    if let Some(h) = hint
        && let Some(k) = CANDIDATES.iter().position(|d| *d == h)
        && score(&counts[k]).0 * 2 >= best.1.0
        && score(&counts[k]).0 > 0
    {
        return h;
    }
    best.0
}

/// A field's cell: numbers right-aligned but shown as written (`007` stays a text).
fn field_cell(s: String, quoted: bool) -> Cell {
    if s.is_empty() {
        return Cell::Empty;
    }
    if !quoted && let Some(n) = as_number(&s) {
        return Cell::Formatted(n, s);
    }
    Cell::Text(s)
}

fn as_number(s: &str) -> Option<f64> {
    let t = s.trim();
    let digits = t.trim_start_matches(['-', '+']);
    let plain = digits.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '-' | '+'));
    let leading_zero = digits.len() > 1 && digits.starts_with('0') && !digits.starts_with("0.");
    if t.is_empty() || !plain || leading_zero || !digits.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return None;
    }
    t.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// Parse delimited `text` into a sheet (every field, empty ones included, counts against
/// `[viewers] max_cells`).
pub(super) fn parse(text: &str, delim: char, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<super::SheetData, LoadError> {
    let mut b = SheetBuilder::new(caps.max_cells);
    let (mut row, mut col) = (0u32, 0u32);
    let mut field = String::new();
    let (mut quoted, mut in_quotes, mut started) = (false, false, false);
    let mut fields: u64 = 0;
    let mut chars = text.chars().peekable();
    let max = caps.max_cells;
    let emit = |b: &mut SheetBuilder, field: &mut String, quoted: bool, row: u32, col: u32, n: &mut u64| -> bool {
        *n += 1;
        b.push(row, col, field_cell(std::mem::take(field), quoted)) && *n <= max
    };
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            c if c == delim => {
                if !emit(&mut b, &mut field, quoted, row, col, &mut fields) {
                    break;
                }
                col = col.saturating_add(1);
                quoted = false;
                started = true;
            }
            '\r' | '\n' => {
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                if !emit(&mut b, &mut field, quoted, row, col, &mut fields) {
                    break;
                }
                row = row.saturating_add(1);
                col = 0;
                quoted = false;
                started = false;
                if u64::from(row) % CHECK_EVERY == 0 {
                    ctl.check()?;
                }
            }
            '"' if field.is_empty() && !quoted => {
                in_quotes = true;
                quoted = true;
                started = true;
            }
            _ => {
                field.push(c);
                started = true;
            }
        }
        if fields.is_multiple_of(CHECK_EVERY) && fields > 0 {
            ctl.check()?;
        }
    }
    if (started || !field.is_empty()) && !b.is_full() {
        emit(&mut b, &mut field, quoted, row, col, &mut fields);
    }
    Ok(b.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps() -> Caps {
        Caps::default()
    }

    fn sheet(text: &str, delim: char) -> super::super::SheetData {
        parse(text, delim, &caps(), &LoadCtl::default()).unwrap()
    }

    fn shown(d: &super::super::SheetData, r: u32, c: u32) -> String {
        d.get(r, c).map(|c| c.display().into_owned()).unwrap_or_default()
    }

    #[test]
    fn rfc4180_quoting() {
        let d = sheet("name,note\r\n\"Doe, Jane\",\"said \"\"hi\"\"\"\r\nx,\"two\nlines\"\n,last", ',');
        assert_eq!(d.rows, 4);
        assert_eq!(shown(&d, 1, 0), "Doe, Jane");
        assert_eq!(shown(&d, 1, 1), "said \"hi\"");
        assert_eq!(shown(&d, 2, 1), "two\nlines");
        assert_eq!(d.get(3, 0), None, "an empty field stores nothing");
        assert_eq!(shown(&d, 3, 1), "last");
        assert!(d.header);
    }

    #[test]
    fn numbers_keep_their_text() {
        let d = sheet("id,qty\n007,1.50\n12,-3e2\n", ',');
        assert_eq!(d.get(1, 0), Some(&Cell::Text("007".into())), "leading zeros stay text");
        assert_eq!(d.get(1, 1), Some(&Cell::Formatted(1.5, "1.50".into())));
        assert_eq!(d.get(2, 1), Some(&Cell::Formatted(-300.0, "-3e2".into())));
        assert!(d.header);
    }

    #[test]
    fn delimiter_sniffing() {
        assert_eq!(sniff("a;b;c\n1;2;3\n4;5;6\n", None), ';');
        assert_eq!(sniff("a\tb\n1\t2\n", None), '\t');
        assert_eq!(sniff("a|b|c\n1|2|3\n", None), '|');
        assert_eq!(sniff("a,b\n\"x;y;z\",2\n", None), ',', "quoted delimiters don't count");
        assert_eq!(sniff("one column\nonly\n", None), ',');
        assert_eq!(sniff("a,b\tc\n1,2\t3\n", Some('\t')), '\t', "the extension's delimiter wins a tie");
        // European CSV: commas inside numbers, semicolons between fields.
        assert_eq!(sniff("name;price\nx;1,50\ny;2,75\n", None), ';');
    }

    #[test]
    fn encodings() {
        let (t, e) = decode(b"\xEF\xBB\xBFa,b");
        assert_eq!((&*t, e), ("a,b", "UTF-8 (BOM)"));
        let le: Vec<u8> = [0xFF, 0xFE].into_iter().chain("ş,ğ".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(&*decode(&le).0, "ş,ğ");
        let be: Vec<u8> = [0xFE, 0xFF].into_iter().chain("a,b".encode_utf16().flat_map(u16::to_be_bytes)).collect();
        assert_eq!(decode(&be), (Cow::Borrowed("a,b"), "UTF-16 BE"));
        let bare: Vec<u8> = "name,value\n1,2\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode(&bare), (Cow::Borrowed("name,value\n1,2\n"), "UTF-16 LE"));
        let cp1252 = b"caf\xE9,na\xEFve";
        assert_eq!(decode(cp1252), (Cow::Borrowed("café,naïve"), "Windows-1252"));
    }

    #[test]
    fn loads_utf16_tsv_with_facts() {
        let bytes: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain("city\tpop\nİzmir\t4400000\n".encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        let m = load(Format::Tsv, &bytes, "tsv", &caps(), &LoadCtl::default()).unwrap();
        assert_eq!(m.source.cell(0, 1, 0), Some(Cell::Text("İzmir".into())));
        assert!(m.facts.iter().any(|(_, v)| v == "UTF-16 LE"));
    }

    #[test]
    fn the_cell_cap_truncates() {
        let caps = Caps { max_cells: 10, ..Caps::default() };
        let text = "a,b,c\n".repeat(100);
        let d = parse(&text, ',', &caps, &LoadCtl::default()).unwrap();
        assert!(d.truncated);
        assert!(d.cell_count() <= 10);
    }

    #[test]
    fn cancelled_parses_stop() {
        let gone = || true;
        let text = "a\n".repeat(10_000);
        assert_eq!(parse(&text, ',', &caps(), &LoadCtl::new(&gone)), Err(LoadError::Cancelled));
    }
}
