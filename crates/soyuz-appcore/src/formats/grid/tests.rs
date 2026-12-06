//! Grid family tests: workbooks built in memory (xlsx / ods from zip + XML strings, xls
//! from hand-written BIFF records in a compound file).

use std::io::{Cursor, Write};
use std::time::{Duration, Instant};

use super::*;
use crate::formats::{Caps, Format, Input, LoadCtl, LoadError};

pub(crate) fn zip(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, body) in parts {
        w.start_file(*name, opts).unwrap();
        w.write_all(body).unwrap();
    }
    w.finish().unwrap().into_inner()
}

const CONTENT_TYPES: &str = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/></Types>"#;

const ROOT_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;

const WB_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/><Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#;

const STYLES: &str = r##"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><numFmts count="2"><numFmt numFmtId="164" formatCode="#,##0.00"/><numFmt numFmtId="165" formatCode="yyyy-mm-dd"/></numFmts><cellXfs count="5"><xf numFmtId="0"/><xf numFmtId="10"/><xf numFmtId="165"/><xf numFmtId="164"/><xf numFmtId="9"/></cellXfs></styleSheet>"##;

fn workbook(date1904: bool) -> String {
    format!(
        r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><workbookPr{}/><sheets><sheet name="Budget" sheetId="1" r:id="rId1"/><sheet name="Notes" sheetId="2" state="hidden" r:id="rId2"/></sheets></workbook>"#,
        if date1904 { r#" date1904="1""# } else { "" }
    )
}

const SHARED: &str = r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="3" uniqueCount="3"><si><t>Item</t></si><si><t>Amount</t></si><si><t>Rent</t></si></sst>"#;

fn sheet(body: &str, head: &str) -> String {
    format!(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{head}<sheetData>{body}</sheetData></worksheet>"#
    )
}

fn xlsx_with(sheet1: &str, sheet2: &str, date1904: bool) -> Vec<u8> {
    let wb = workbook(date1904);
    zip(&[
        ("[Content_Types].xml", CONTENT_TYPES.as_bytes()),
        ("_rels/.rels", ROOT_RELS.as_bytes()),
        ("xl/workbook.xml", wb.as_bytes()),
        ("xl/_rels/workbook.xml.rels", WB_RELS.as_bytes()),
        ("xl/sharedStrings.xml", SHARED.as_bytes()),
        ("xl/styles.xml", STYLES.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet1.as_bytes()),
        ("xl/worksheets/sheet2.xml", sheet2.as_bytes()),
    ])
}

fn budget_xlsx(date1904: bool) -> Vec<u8> {
    let s1 = sheet(
        r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row>
<row r="2"><c r="A2" t="s"><v>2</v></c><c r="B2" s="3"><v>1234.5</v></c><c r="C2" s="1"><v>0.125</v></c><c r="D2" s="2"><v>43904</v></c></row>
<row r="3"><c r="A3" t="inlineStr"><is><t>Total</t></is></c><c r="B3" s="3"><f>SUM(B2:B2)</f><v>1234.5</v></c><c r="C3" t="e"><v>#DIV/0!</v></c><c r="D3" t="b"><v>1</v></c><c r="E3" s="4"><v>0.5</v></c></row>"#,
        r#"<sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews><sheetFormatPr defaultRowHeight="15"/><cols><col min="1" max="1" width="24.5" customWidth="1"/><col min="2" max="3" width="12" customWidth="1"/></cols>"#,
    );
    let s2 = sheet(r#"<row r="1"><c r="A1"><v>42</v></c></row>"#, "");
    xlsx_with(&s1, &s2, date1904)
}

fn load_bytes(f: Format, b: &[u8], caps: &Caps) -> Result<GridModel, LoadError> {
    load(f, Input::Bytes(b), caps, &LoadCtl::default())
}

fn shown(m: &GridModel, sheet: usize, a1: &str) -> String {
    let (r, c) = parse_ref(a1).unwrap();
    m.source.cell(sheet, r, c).map(|c| c.display().into_owned()).unwrap_or_default()
}

#[test]
fn a1_references() {
    assert_eq!(col_name(0), "A");
    assert_eq!(col_name(25), "Z");
    assert_eq!(col_name(26), "AA");
    assert_eq!(col_name(16383), "XFD");
    assert_eq!(cell_ref(11, 1), "B12");
    assert_eq!(parse_ref("b12"), Some((11, 1)));
    assert_eq!(parse_ref("$XFD$1048576"), Some((1_048_575, 16_383)));
    assert_eq!(parse_ref("120"), Some((119, 0)));
    assert_eq!(parse_ref("C"), Some((0, 2)));
    assert_eq!(parse_ref("XFE1"), None);
    assert_eq!(parse_ref("A0"), None);
    assert_eq!(parse_ref("A1048577"), None);
    assert_eq!(parse_ref("1A"), None);
    assert_eq!(parse_ref(""), None);
}

#[test]
fn xlsx_values_formats_formulas_and_lazy_sheets() {
    let m = load_bytes(Format::Xlsx, &budget_xlsx(false), &Caps::default()).unwrap();
    let sheets = m.source.sheets();
    assert_eq!(sheets.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Budget", "Notes"]);
    assert!(sheets[1].hidden);
    assert_eq!(m.first_sheet, 0);
    assert_eq!(shown(&m, 0, "A1"), "Item");
    assert_eq!(shown(&m, 0, "B2"), "1,234.50");
    assert_eq!(shown(&m, 0, "C2"), "12.50%");
    assert_eq!(shown(&m, 0, "D2"), "2020-03-14");
    assert_eq!(shown(&m, 0, "A3"), "Total");
    assert_eq!(shown(&m, 0, "C3"), "#DIV/0!");
    assert_eq!(shown(&m, 0, "D3"), "TRUE");
    assert_eq!(shown(&m, 0, "E3"), "50%");
    // A formula shows its cached value; the formula text is kept for the formula bar.
    assert_eq!(shown(&m, 0, "B3"), "1,234.50");
    let d = m.source.data(0).unwrap();
    assert_eq!(d.formula(2, 1), Some("=SUM(B2:B2)"));
    assert_eq!(d.formula(1, 1), None);
    assert!(d.get(1, 1).unwrap().is_numeric());
    assert_eq!((d.rows, d.cols), (3, 5));
    // Column widths and the frozen header row from the sheet XML.
    assert_eq!(d.col_width_chars(0), Some(24.5));
    assert_eq!(d.col_width_chars(2), Some(12.0));
    assert_eq!(d.col_width_chars(3), None);
    assert_eq!(d.freeze, Some((1, 0)));
    assert!(d.header);
    assert!(m.facts.iter().any(|(_, v)| v == "2"), "two sheets: {:?}", m.facts);
    // The second sheet is read on demand.
    assert_eq!(m.source.status(1), SheetStatus::Pending);
    assert_eq!(m.source.cell(1, 0, 0), None);
    m.source.request(1);
    let t = Instant::now();
    while m.source.status(1) != SheetStatus::Ready {
        assert!(t.elapsed() < Duration::from_secs(10), "{:?}", m.source.status(1));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(m.source.cell(1, 0, 0), Some(Cell::Number(42.0)));
}

#[test]
fn xlsx_1904_dates() {
    let m = load_bytes(Format::Xlsx, &budget_xlsx(true), &Caps::default()).unwrap();
    // Serial 43904 in the 1904 system is four years and a day later.
    assert_eq!(shown(&m, 0, "D2"), "2024-03-15");
}

#[test]
fn xlsx_huge_dimension_stays_sparse() {
    // The classic bomb: a sheet that claims (and uses) A1 and XFD1048576.
    let s1 = sheet(
        r#"<row r="1"><c r="A1"><v>1</v></c></row><row r="1048576"><c r="XFD1048576"><v>2</v></c></row>"#,
        r#"<dimension ref="A1:XFD1048576"/>"#,
    );
    let t = Instant::now();
    let m = load_bytes(Format::Xlsx, &xlsx_with(&s1, &s1, false), &Caps::default()).unwrap();
    assert!(t.elapsed() < Duration::from_secs(5));
    let d = m.source.data(0).unwrap();
    assert_eq!((d.rows, d.cols, d.cell_count()), (1_048_576, 16_384, 2));
    assert_eq!(m.source.cell(0, 1_048_575, 16_383), Some(Cell::Number(2.0)));
}

#[test]
fn xlsx_cell_cap_truncates() {
    let mut rows = String::new();
    for r in 1..=50 {
        rows.push_str(&format!(r#"<row r="{r}"><c r="A{r}"><v>{r}</v></c><c r="B{r}"><v>{r}</v></c></row>"#));
    }
    let s1 = sheet(&rows, "");
    let caps = Caps { max_cells: 25, ..Caps::default() };
    let m = load_bytes(Format::Xlsx, &xlsx_with(&s1, &s1, false), &caps).unwrap();
    let d = m.source.data(0).unwrap();
    assert!(d.truncated);
    assert_eq!(d.cell_count(), 25);
    assert!(!m.warnings.is_empty());
}

#[test]
fn xlsx_zip_bomb_part_hits_the_budget() {
    // Shared strings that inflate far past the budget (4 × max_file_mib, at least 1 MiB).
    let mut sst = String::from(r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#);
    while sst.len() < 3 << 20 {
        sst.push_str("<si><t>aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa</t></si>");
    }
    sst.push_str("</sst>");
    let wb = workbook(false);
    let s1 = sheet(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#, "");
    let bytes = zip(&[
        ("[Content_Types].xml", CONTENT_TYPES.as_bytes()),
        ("_rels/.rels", ROOT_RELS.as_bytes()),
        ("xl/workbook.xml", wb.as_bytes()),
        ("xl/_rels/workbook.xml.rels", WB_RELS.as_bytes()),
        ("xl/sharedStrings.xml", sst.as_bytes()),
        ("xl/worksheets/sheet1.xml", s1.as_bytes()),
        ("xl/worksheets/sheet2.xml", s1.as_bytes()),
    ]);
    assert!(bytes.len() < 200_000, "compresses well: {}", bytes.len());
    let caps = Caps { max_file_bytes: 200_000, ..Caps::default() };
    let r = load_bytes(Format::Xlsx, &bytes, &caps);
    assert_eq!(r.err(), Some(LoadError::Limit { key: "viewers.max_file_mib" }));
    // With room it opens.
    assert!(load_bytes(Format::Xlsx, &bytes, &Caps::default()).is_ok());
}

#[test]
fn junk_and_cancelled_loads_fail_calmly() {
    for f in [Format::Xlsx, Format::Xlsb, Format::Xls, Format::Ods] {
        assert!(matches!(load_bytes(f, b"PK\x03\x04junk", &Caps::default()), Err(LoadError::Malformed(_))), "{f:?}");
        assert!(load_bytes(f, b"", &Caps::default()).is_err(), "{f:?}");
    }
    let gone = || true;
    let r = load(Format::Xlsx, Input::Bytes(&budget_xlsx(false)), &Caps::default(), &LoadCtl::new(&gone));
    assert_eq!(r.err(), Some(LoadError::Cancelled));
}

// ---- ODS ------------------------------------------------------------------------------

const ODS_NS: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0""#;

fn ods(tables: &str) -> Vec<u8> {
    let content = format!(
        r#"<office:document-content {ODS_NS}><office:body><office:spreadsheet>{tables}</office:spreadsheet></office:body></office:document-content>"#
    );
    zip(&[("mimetype", b"application/vnd.oasis.opendocument.spreadsheet"), ("content.xml", content.as_bytes())])
}

#[test]
fn ods_values_repeats_and_formulas() {
    let bytes = ods(r#"<table:table table:name="Data"><table:table-column table:number-columns-repeated="16384"/>
<table:table-row><table:table-cell office:value-type="string"><text:p>Item</text:p></table:table-cell><table:table-cell office:value-type="string"><text:p>Share</text:p></table:table-cell></table:table-row>
<table:table-row><table:table-cell office:value-type="string"><text:p>A &amp; B</text:p><text:p>second<text:s text:c="2"/>line</text:p></table:table-cell><table:table-cell office:value-type="percentage" office:value="0.25"><text:p>25%</text:p></table:table-cell><table:table-cell table:formula="of:=[.B2]*2" office:value-type="float" office:value="0.5"><text:p>0.5</text:p></table:table-cell><table:table-cell table:number-columns-repeated="16381"/></table:table-row>
<table:table-row table:number-rows-repeated="1048574"><table:table-cell table:number-columns-repeated="16384"/></table:table-row>
</table:table>
<table:table table:name="Other"><table:table-row><table:table-cell office:value-type="float" office:value="7" table:number-columns-repeated="3"><text:p>7</text:p></table:table-cell><table:table-cell office:value-type="date" office:date-value="2024-03-15"/></table:table-row></table:table>"#);
    let t = Instant::now();
    let m = load_bytes(Format::Ods, &bytes, &Caps::default()).unwrap();
    assert!(t.elapsed() < Duration::from_secs(5));
    let names: Vec<&str> = m.source.sheets().iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Data", "Other"]);
    let d = m.source.data(0).unwrap();
    assert_eq!((d.rows, d.cols, d.cell_count()), (2, 3, 5));
    assert_eq!(shown(&m, 0, "A2"), "A & B\nsecond  line");
    assert_eq!(m.source.cell(0, 1, 1), Some(Cell::Formatted(0.25, "25%".into())));
    assert_eq!(d.formula(1, 2), Some("=B2*2"));
    assert!(d.header);
    assert_eq!(shown(&m, 1, "C1"), "7");
    assert_eq!(m.source.cell(1, 0, 3), Some(Cell::DateTime("2024-03-15".into())));
}

#[test]
fn ods_repeated_values_hit_the_cap() {
    let bytes = ods(
        r#"<table:table table:name="Bomb"><table:table-row table:number-rows-repeated="1048576"><table:table-cell office:value-type="float" office:value="1" table:number-columns-repeated="16384"><text:p>1</text:p></table:table-cell></table:table-row></table:table>"#,
    );
    let caps = Caps { max_cells: 1000, ..Caps::default() };
    let t = Instant::now();
    let m = load_bytes(Format::Ods, &bytes, &caps).unwrap();
    assert!(t.elapsed() < Duration::from_secs(5));
    let d = m.source.data(0).unwrap();
    assert!(d.truncated);
    assert!(d.cell_count() <= 1000);
}

#[test]
fn ods_zip_bomb_hits_the_budget() {
    let mut rows = String::new();
    while rows.len() < 3 << 20 {
        rows.push_str("<table:table-row><table:table-cell/></table:table-row>");
    }
    let bytes = ods(&format!(r#"<table:table table:name="T">{rows}</table:table>"#));
    let caps = Caps { max_file_bytes: 200_000, ..Caps::default() };
    assert_eq!(load_bytes(Format::Ods, &bytes, &caps).err(), Some(LoadError::Limit { key: "viewers.max_file_mib" }));
}

// ---- XLS (BIFF8) ------------------------------------------------------------------------

fn rec(typ: u16, data: &[u8]) -> Vec<u8> {
    let mut v = typ.to_le_bytes().to_vec();
    v.extend((data.len() as u16).to_le_bytes());
    v.extend(data);
    v
}

fn bof(dt: u16) -> Vec<u8> {
    let mut d = vec![0x00, 0x06];
    d.extend(dt.to_le_bytes());
    d.extend([0u8; 12]);
    rec(0x0809, &d)
}

fn number(row: u16, col: u16, v: f64) -> Vec<u8> {
    let mut d = row.to_le_bytes().to_vec();
    d.extend(col.to_le_bytes());
    d.extend(0u16.to_le_bytes());
    d.extend(v.to_le_bytes());
    rec(0x0203, &d)
}

fn dimensions(r0: u32, r1: u32, c0: u16, c1: u16) -> Vec<u8> {
    let mut d = r0.to_le_bytes().to_vec();
    d.extend(r1.to_le_bytes());
    d.extend(c0.to_le_bytes());
    d.extend(c1.to_le_bytes());
    d.extend(0u16.to_le_bytes());
    rec(0x0200, &d)
}

/// A one-sheet BIFF8 workbook in a compound file.
fn xls(dims: (u32, u32, u16, u16), cells: &[(u16, u16, f64)]) -> Vec<u8> {
    let name = b"Sheet1";
    let bound_len = 4 + 4 + 2 + 2 + name.len();
    let globals_len = bof(0x0005).len() + bound_len + 4;
    let mut bound = (globals_len as u32).to_le_bytes().to_vec();
    bound.extend([0, 0, name.len() as u8, 0]);
    bound.extend(name);
    let mut s = bof(0x0005);
    s.extend(rec(0x0085, &bound));
    s.extend(rec(0x000A, &[]));
    assert_eq!(s.len(), globals_len);
    s.extend(bof(0x0010));
    s.extend(dimensions(dims.0, dims.1, dims.2, dims.3));
    for (r, c, v) in cells {
        s.extend(number(*r, *c, *v));
    }
    s.extend(rec(0x000A, &[]));
    let mut cf = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
    {
        let mut st = cf.create_stream("Workbook").unwrap();
        st.write_all(&s).unwrap();
        st.flush().unwrap();
    }
    cf.flush().unwrap();
    cf.into_inner().into_inner()
}

#[test]
fn xls_small_workbook_loads() {
    let bytes = xls((0, 2, 0, 2), &[(0, 0, 1.5), (1, 1, 2.0)]);
    let m = load_bytes(Format::Xls, &bytes, &Caps::default()).unwrap();
    assert_eq!(m.source.sheets()[0].name, "Sheet1");
    assert_eq!(m.source.cell(0, 0, 0), Some(Cell::Number(1.5)));
    assert_eq!(m.source.cell(0, 1, 1), Some(Cell::Number(2.0)));
}

#[test]
fn xls_dense_bomb_is_refused_before_calamine() {
    // A1 and IV65536: calamine would store 16.7 million cells densely.
    let spread = [(0, 0, 1.0), (65535, 255, 2.0)];
    let honest = xls((0, 65536, 0, 256), &spread);
    let scan = xls::precheck(&honest, &Caps { max_cells: u64::MAX, ..Caps::default() }, &LoadCtl::default()).unwrap();
    assert_eq!(scan[0], xls::SheetScan { declared: 65536 * 256, dense: 65536 * 256 });
    assert_eq!(
        load_bytes(Format::Xls, &honest, &Caps::default()).err(),
        Some(LoadError::Limit { key: "viewers.max_cells" })
    );
    // A DIMENSIONS record that lies does not hide the spread cells.
    let lying = xls((0, 1, 0, 1), &spread);
    assert_eq!(
        load_bytes(Format::Xls, &lying, &Caps::default()).err(),
        Some(LoadError::Limit { key: "viewers.max_cells" })
    );
    // A big declared range over a few cells is fine (calamine stores the used box).
    let roomy = xls((0, 65536, 0, 256), &[(0, 0, 1.0), (3, 3, 4.0)]);
    let m = load_bytes(Format::Xls, &roomy, &Caps::default()).unwrap();
    assert_eq!(m.source.cell(0, 3, 3), Some(Cell::Number(4.0)));
}

#[test]
fn biff_scan_survives_truncated_records() {
    let stream = [bof(0x0005), rec(0x0085, &[0xFF, 0xFF, 0xFF, 0x7F]), vec![0x03, 0x02, 0xFF]].concat();
    let s = xls::scan(&stream, &LoadCtl::default()).unwrap();
    assert_eq!(s, vec![xls::SheetScan::default()]);
}

// ---- the sparse sheet ------------------------------------------------------------------

fn small() -> SheetData {
    let mut b = SheetBuilder::new(100);
    b.push(0, 0, Cell::Text("name".into()));
    b.push(0, 1, Cell::Text("qty".into()));
    b.push(1, 0, Cell::Text("tab\there".into()));
    b.push(1, 1, Cell::Number(3.0));
    b.push(2, 0, Cell::Text("Zed".into()));
    b.push(2, 2, Cell::Bool(true));
    // Out of order and a duplicate: the later one wins.
    b.push(0, 1, Cell::Text("Qty".into()));
    b.finish()
}

#[test]
fn sheet_lookup_find_and_tsv() {
    let d = small();
    assert_eq!((d.rows, d.cols, d.cell_count()), (3, 3, 6));
    assert_eq!(d.get(0, 1), Some(&Cell::Text("Qty".into())));
    assert_eq!(d.row_cells(2).len(), 2);
    assert_eq!(d.find("ZED", (0, 0), true), Some((2, 0)));
    assert_eq!(d.find("e", (1, 0), true), Some((2, 0)), "after the cursor");
    assert_eq!(d.find("e", (2, 0), true), Some((2, 2)));
    assert_eq!(d.find("nam", (2, 2), true), Some((0, 0)), "wraps around");
    assert_eq!(d.find("ed", (0, 0), false), Some((2, 0)), "backwards wraps");
    assert_eq!(d.find("nothing", (0, 0), true), None);
    assert_eq!(d.tsv((0, 0), (2, 2), 1000), "name\tQty\t\r\n\"tab\there\"\t3\t\r\nZed\t\tTRUE");
    assert_eq!(d.tsv((1, 1), (0, 0), 1000), "name\tQty\r\n\"tab\there\"\t3", "any corner order");
    assert_eq!(d.tsv((0, 0), (2, 1), 2), "name\tQty", "capped");
    assert!(d.header);
}

#[test]
fn csv_through_load() {
    let m = load_bytes(Format::Csv, b"a;b\n1;2\n", &Caps::default()).unwrap();
    assert_eq!(m.source.sheets().len(), 1);
    assert_eq!(m.source.cell(0, 1, 1), Some(Cell::Formatted(2.0, "2".into())));
    assert!(m.facts.iter().any(|(_, v)| v.contains(';') || !v.is_empty()));
}
