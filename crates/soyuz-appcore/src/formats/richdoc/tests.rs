//! RichDoc parsers on fixtures built in code (zip + XML strings, RTF strings).

use std::io::{Cursor, Write};

use super::*;
use crate::formats::{Caps, Format, Input, LoadCtl};

fn zip(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, body) in parts {
        w.start_file(*name, opts).unwrap();
        w.write_all(body).unwrap();
    }
    w.finish().unwrap().into_inner()
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(w, h, image::Rgba([200, 30, 30, 255]));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn load_as(f: Format, data: &[u8]) -> RichDoc {
    load(f, Input::Bytes(data), &Caps::default(), &LoadCtl::default()).unwrap()
}

fn text(spans: &[Span]) -> String {
    spans_text(spans)
}

const W: &str = r#"xmlns:w="w" xmlns:r="r" xmlns:a="a" xmlns:wp="wp""#;

pub(crate) fn docx_fixture() -> Vec<u8> {
    let styles = format!(
        r#"<w:styles {W}>
        <w:style w:type="paragraph" w:styleId="Baslik1"><w:name w:val="heading 1"/></w:style>
        <w:style w:type="paragraph" w:styleId="Fancy"><w:name w:val="Fancy"/><w:basedOn w:val="Base"/></w:style>
        <w:style w:type="paragraph" w:styleId="Base"><w:name w:val="Base"/><w:pPr><w:outlineLvl w:val="1"/></w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="Alinti"><w:name w:val="Quote"/></w:style>
        <w:style w:type="character" w:styleId="Strong"><w:name w:val="Strong"/><w:rPr><w:b/></w:rPr></w:style>
        </w:styles>"#
    );
    let numbering = format!(
        r#"<w:numbering {W}>
        <w:abstractNum w:abstractNumId="0">
          <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl>
          <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%2)"/></w:lvl>
          <w:lvl w:ilvl="2"><w:start w:val="1"/><w:numFmt w:val="lowerRoman"/><w:lvlText w:val="%1.%3"/></w:lvl>
        </w:abstractNum>
        <w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="&#xF0B7;"/></w:lvl></w:abstractNum>
        <w:num w:numId="5"><w:abstractNumId w:val="0"/></w:num>
        <w:num w:numId="6"><w:abstractNumId w:val="1"/></w:num>
        <w:num w:numId="7"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="4"/></w:lvlOverride></w:num>
        </w:numbering>"#
    );
    let li = |num: u8, lvl: u8, t: &str| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{lvl}"/><w:numId w:val="{num}"/></w:numPr></w:pPr><w:r><w:t>{t}</w:t></w:r></w:p>"#
        )
    };
    let cell = |inner: &str| format!("<w:tc>{inner}</w:tc>");
    let para = |t: &str| format!("<w:p><w:r><w:t>{t}</w:t></w:r></w:p>");
    let nested = format!(
        "<w:tbl><w:tr>{}{}</w:tr></w:tbl>",
        cell(&format!("<w:tbl><w:tr>{}</w:tr></w:tbl>{}", cell(&para("deep")), para("after"))),
        cell(&para("B1"))
    );
    let body = format!(
        r#"<w:document {W}><w:body>
        <w:p><w:pPr><w:pStyle w:val="Baslik1"/></w:pPr><w:r><w:t>Quarterly report</w:t></w:r></w:p>
        <w:p><w:r><w:t xml:space="preserve">Revenue was </w:t></w:r><w:r><w:rPr><w:rStyle w:val="Strong"/></w:rPr><w:t>up 12%</w:t></w:r><w:r><w:rPr><w:i/><w:color w:val="FF0000"/><w:vertAlign w:val="superscript"/></w:rPr><w:t>sup</w:t></w:r><w:r><w:rPr><w:rFonts w:ascii="Consolas"/><w:strike/><w:u w:val="single"/></w:rPr><w:t>code</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Fancy"/></w:pPr><w:r><w:t>Details</w:t></w:r></w:p>
        {}{}{}{}{}{}{}
        <w:p><w:hyperlink r:id="rLink"><w:r><w:t>site</w:t></w:r></w:hyperlink><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> HYPERLINK "mailto:a@b.c" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>mail</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t> plain</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Alinti"/></w:pPr><w:r><w:t>Quoted</w:t></w:r></w:p>
        <w:p><w:r><w:drawing><wp:inline><wp:docPr id="1" name="Pic 1" descr="A red square"/><a:graphic><a:graphicData><a:blip r:embed="rImg"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>
        <w:p><w:r><w:t>before</w:t><w:br w:type="page"/><w:t>after break</w:t></w:r></w:p>
        {nested}
        <mc:AlternateContent xmlns:mc="mc"><mc:Choice/><mc:Fallback><w:p><w:r><w:t>DUPLICATE</w:t></w:r></w:p></mc:Fallback></mc:AlternateContent>
        </w:body></w:document>"#,
        li(5, 0, "one"),
        li(5, 0, "two"),
        li(5, 1, "two-a"),
        li(5, 2, "deep roman"),
        li(5, 0, "three"),
        li(6, 0, "bullet"),
        li(7, 0, "restart at four"),
    );
    let rels = r#"<Relationships>
        <Relationship Id="rLink" Type="hyperlink" Target="https://example.com/x" TargetMode="External"/>
        <Relationship Id="rImg" Type="image" Target="media/image1.png"/>
        </Relationships>"#;
    let notes = format!(
        r#"<w:footnotes {W}><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:t>SEP</w:t></w:r></w:p></w:footnote>
        <w:footnote w:id="2"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t>The note body</w:t></w:r></w:p></w:footnote></w:footnotes>"#
    );
    zip(&[
        ("word/styles.xml", styles.as_bytes()),
        ("word/numbering.xml", numbering.as_bytes()),
        ("word/document.xml", body.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/footnotes.xml", notes.as_bytes()),
        ("word/media/image1.png", &png(4, 3)),
        (
            "docProps/core.xml",
            br#"<cp:coreProperties xmlns:cp="c" xmlns:dc="d"><dc:title>Q3</dc:title><dc:creator>Ada</dc:creator></cp:coreProperties>"#,
        ),
    ])
}

#[test]
fn docx_headings_runs_lists_tables_links_images_notes() {
    let d = load_as(Format::Docx, &docx_fixture());
    assert_eq!(d.title.as_deref(), Some("Q3"));
    let b = &d.blocks;
    assert!(matches!(&b[0], Block::Heading { level: 1, spans } if text(spans) == "Quarterly report"));
    let Block::Paragraph { spans } = &b[1] else { panic!("{:?}", b[1]) };
    assert!(spans[1].style.bold, "character style");
    assert!(spans[2].style.italic && spans[2].style.superscript && spans[2].style.color == Some([255, 0, 0]));
    assert!(spans[3].style.code && spans[3].style.strike && spans[3].style.underline);
    assert!(spans[4].style.superscript && spans[4].text == "1", "footnote reference");
    assert!(matches!(&b[2], Block::Heading { level: 2, .. }), "outline level through basedOn");
    let markers: Vec<(u8, String)> = b
        .iter()
        .filter_map(|x| match x {
            Block::ListItem { depth, marker, .. } => Some((*depth, marker.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        markers,
        vec![
            (0, "1.".into()),
            (0, "2.".into()),
            (1, "a)".into()),
            (2, "2.i".into()),
            (0, "3.".into()),
            (0, "•".into()),
            (0, "4.".into())
        ]
    );
    let links: Vec<(String, Option<String>)> = b
        .iter()
        .flat_map(|x| match x {
            Block::Paragraph { spans } => spans.clone(),
            _ => Vec::new(),
        })
        .map(|s| (s.text, s.link))
        .collect();
    assert!(links.contains(&("site".into(), Some("https://example.com/x".into()))));
    assert!(links.contains(&("mail".into(), Some("mailto:a@b.c".into()))));
    assert!(links.contains(&(" plain".into(), None)));
    assert!(b.iter().any(|x| matches!(x, Block::Quote { blocks } if blocks.len() == 1)));
    let img = b.iter().find_map(|x| match x {
        Block::Image { index, alt } => Some((*index, alt.clone())),
        _ => None,
    });
    assert_eq!(img, Some((0, "A red square".into())));
    let px = d.images[0].pixels.as_ref().unwrap();
    assert_eq!((px.width, px.height, px.rgba.len()), (4, 3, 48));
    let pb = b.iter().position(|x| matches!(x, Block::PageBreak)).unwrap();
    assert!(matches!(&b[pb - 1], Block::Paragraph { spans } if text(spans) == "before"));
    assert!(matches!(&b[pb + 1], Block::Paragraph { spans } if text(spans) == "after break"));
    let Some(Block::Table { rows }) = b.iter().find(|x| matches!(x, Block::Table { .. })) else { panic!() };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].len(), 2);
    assert!(matches!(&rows[0][0][0], Block::Table { rows } if rows[0][0].len() == 1), "nested table");
    assert!(matches!(&rows[0][0][1], Block::Paragraph { spans } if text(spans) == "after"));
    assert!(!format!("{b:?}").contains("DUPLICATE"), "mc:Fallback skipped");
    let Some(Block::Footnotes { notes }) = b.last() else { panic!("notes last") };
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].label, "1");
    assert!(matches!(&notes[0].blocks[0], Block::Paragraph { spans } if text(spans) == "The note body"));
    assert!(!format!("{notes:?}").contains("SEP"));
    assert_eq!(outline(&d).len(), 2);
    assert!(d.facts.iter().any(|(_, v)| v == "Ada"));
}

#[test]
fn docx_tables_deeper_than_the_cap_flow_into_their_cell() {
    let mut inner = "<w:p><w:r><w:t>core</w:t></w:r></w:p>".to_string();
    for _ in 0..10 {
        inner = format!("<w:tbl><w:tr><w:tc>{inner}</w:tc></w:tr></w:tbl>");
    }
    let body = format!("<w:document {W}><w:body>{inner}</w:body></w:document>");
    let d = load_as(Format::Docx, &zip(&[("word/document.xml", body.as_bytes())]));
    fn depth(b: &[Block]) -> usize {
        b.iter()
            .map(|x| match x {
                Block::Table { rows } => 1 + rows.iter().flatten().map(|c| depth(c)).max().unwrap_or(0),
                _ => 0,
            })
            .max()
            .unwrap_or(0)
    }
    assert_eq!(depth(&d.blocks), MAX_TABLE_DEPTH);
    assert!(format!("{:?}", d.blocks).contains("core"));
}

#[test]
fn docx_rejects_junk_calmly() {
    let r = load(Format::Docx, Input::Bytes(b"PK\x03\x04junk"), &Caps::default(), &LoadCtl::default());
    assert!(matches!(r, Err(LoadError::Malformed(_))));
    let r = load(Format::Docx, Input::Bytes(&zip(&[("x.txt", b"x")])), &Caps::default(), &LoadCtl::default());
    assert!(matches!(r, Err(LoadError::Malformed(_))));
    // Many events past the cap: truncated, with a warning.
    let many: String = (0..3000).map(|i| format!("<w:p><w:r><w:t>p{i}</w:t></w:r></w:p>")).collect();
    let body = format!("<w:document {W}><w:body>{many}</w:body></w:document>");
    let caps = Caps { max_entities: 1000, ..Caps::default() };
    let d =
        load(Format::Docx, Input::Bytes(&zip(&[("word/document.xml", body.as_bytes())])), &caps, &LoadCtl::default())
            .unwrap();
    assert!(!d.warnings.is_empty());
    assert!(d.blocks.len() <= 1000);
}

pub(crate) fn odt_fixture() -> Vec<u8> {
    let content = r##"<office:document-content xmlns:office="o" xmlns:text="t" xmlns:style="s" xmlns:fo="f" xmlns:table="tb" xmlns:draw="d" xmlns:xlink="x" xmlns:svg="sv">
      <office:automatic-styles>
        <style:style style:name="T1" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style>
        <style:style style:name="T2" style:family="text"><style:text-properties fo:font-style="italic" style:text-position="super 58%" fo:color="#00ff00"/></style:style>
        <style:style style:name="P1" style:family="paragraph" style:parent-style-name="Heading_20_2"/>
        <text:list-style style:name="L1">
          <text:list-level-style-number text:level="1" style:num-format="1" style:num-suffix="."/>
          <text:list-level-style-number text:level="2" style:num-format="a" style:num-suffix=")"/>
        </text:list-style>
        <text:list-style style:name="L2"><text:list-level-style-bullet text:level="1" text:bullet-char="–"/></text:list-style>
      </office:automatic-styles>
      <office:body><office:text>
        <text:sequence-decls><text:sequence-decl text:name="HIDDEN"/></text:sequence-decls>
        <text:h text:outline-level="1">Title here</text:h>
        <text:p text:style-name="P1">Sub heading</text:p>
        <text:p>Plain <text:span text:style-name="T1">bold</text:span> and <text:span text:style-name="T2">sup</text:span>, a <text:a xlink:href="https://example.org">link</text:a>.<text:note text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p>Note text</text:p></text:note-body></text:note></text:p>
        <text:list text:style-name="L1">
          <text:list-item><text:p>first</text:p></text:list-item>
          <text:list-item><text:p>second</text:p>
            <text:list><text:list-item><text:p>nested</text:p></text:list-item></text:list>
          </text:list-item>
        </text:list>
        <text:list text:style-name="L2"><text:list-item><text:p>dash</text:p></text:list-item></text:list>
        <table:table><table:table-row><table:table-cell><text:p>A1</text:p></table:table-cell><table:table-cell><text:p>B1</text:p></table:table-cell></table:table-row></table:table>
        <text:p><draw:frame draw:name="Frame 1"><draw:image xlink:href="Pictures/p.png"/><svg:desc>Green pixel</svg:desc></draw:frame></text:p>
        <office:annotation><text:p>COMMENT</text:p></office:annotation>
      </office:text></office:body></office:document-content>"##;
    let styles = r#"<office:document-styles xmlns:office="o" xmlns:style="s"><office:styles>
        <style:style style:name="Heading_20_2" style:display-name="Heading 2" style:family="paragraph"/>
      </office:styles></office:document-styles>"#;
    let meta = r#"<office:document-meta xmlns:office="o" xmlns:dc="d" xmlns:meta="m"><office:meta><dc:title>ODT title</dc:title><meta:initial-creator>Bo</meta:initial-creator><meta:document-statistic meta:page-count="3"/></office:meta></office:document-meta>"#;
    zip(&[
        ("mimetype", b"application/vnd.oasis.opendocument.text"),
        ("content.xml", content.as_bytes()),
        ("styles.xml", styles.as_bytes()),
        ("meta.xml", meta.as_bytes()),
        ("Pictures/p.png", &png(2, 2)),
    ])
}

#[test]
fn odt_headings_spans_lists_tables_frames_notes() {
    let d = load_as(Format::Odt, &odt_fixture());
    assert_eq!(d.title.as_deref(), Some("ODT title"));
    let b = &d.blocks;
    assert!(matches!(&b[0], Block::Heading { level: 1, spans } if text(spans) == "Title here"));
    assert!(matches!(&b[1], Block::Heading { level: 2, .. }), "heading by parent style");
    let Block::Paragraph { spans } = &b[2] else { panic!("{:?}", b[2]) };
    assert!(spans.iter().any(|s| s.text == "bold" && s.style.bold));
    assert!(
        spans
            .iter()
            .any(|s| s.text == "sup" && s.style.superscript && s.style.italic && s.style.color == Some([0, 255, 0]))
    );
    assert!(spans.iter().any(|s| s.text == "link" && s.link.as_deref() == Some("https://example.org")));
    assert!(spans.iter().any(|s| s.text == "1" && s.style.superscript), "note citation");
    let markers: Vec<(u8, String, String)> = b
        .iter()
        .filter_map(|x| match x {
            Block::ListItem { depth, marker, spans } => Some((*depth, marker.clone(), text(spans))),
            _ => None,
        })
        .collect();
    assert_eq!(
        markers,
        vec![
            (0, "1.".into(), "first".into()),
            (0, "2.".into(), "second".into()),
            (1, "a)".into(), "nested".into()),
            (0, "–".into(), "dash".into())
        ]
    );
    assert!(b.iter().any(|x| matches!(x, Block::Table { rows } if rows[0].len() == 2)));
    assert!(b.iter().any(|x| matches!(x, Block::Image { alt, .. } if alt == "Green pixel")));
    assert!(d.images[0].pixels.is_some());
    let s = format!("{b:?}");
    assert!(!s.contains("COMMENT") && !s.contains("HIDDEN"));
    let Some(Block::Footnotes { notes }) = b.last() else { panic!() };
    assert_eq!(notes[0].label, "1");
    assert!(matches!(&notes[0].blocks[0], Block::Paragraph { spans } if text(spans) == "Note text"));
}

#[test]
fn markdown_maps_blocks_links_and_keeps_the_source() {
    let md = "# Title\n\nSome **bold** and a [link](https://x.org/a \"t\").\n\n- one\n  - two\n1. first\n- [x] done\n\n> q1\n> q2\n\n```\ncode\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n---\n";
    let d = load_as(Format::Markdown, md.as_bytes());
    let b = &d.blocks;
    assert_eq!(d.title.as_deref(), Some("Title"));
    let Block::Paragraph { spans } = &b[1] else { panic!() };
    assert!(spans.iter().any(|s| s.text == "bold" && s.style.bold));
    assert!(spans.iter().any(|s| s.text == "link" && s.link.as_deref() == Some("https://x.org/a")));
    assert!(matches!(&b[2], Block::ListItem { depth: 0, marker, .. } if marker == "•"));
    assert!(matches!(&b[3], Block::ListItem { depth: 1, marker, .. } if marker == "◦"));
    assert!(matches!(&b[4], Block::ListItem { marker, .. } if marker == "1."));
    assert!(matches!(&b[5], Block::ListItem { marker, .. } if marker == "[x]"));
    assert!(matches!(&b[6], Block::Quote { blocks } if blocks.len() == 2));
    assert!(matches!(&b[7], Block::Code { text } if text == "code"));
    assert!(matches!(&b[8], Block::Table { rows } if rows.len() == 2 && rows[1].len() == 2));
    assert!(matches!(&b[9], Block::Rule));
    assert_eq!(d.source.as_deref(), Some(md));
}

#[test]
fn rtf_formatting_codepages_unicode_links_tables_notes() {
    let rtf = concat!(
        r"{\rtf1\ansi\ansicpg1254\deff0",
        r"{\fonttbl{\f0\fswiss Arial;}{\f1\fmodern Courier New;}{\f2\fcharset204 Times;}}",
        r"{\colortbl;\red255\green0\blue0;}",
        r"{\stylesheet{\s0 Normal;}{\s1 heading 1;}}",
        r"{\info{\title My RTF}{\author Ece}}",
        r"{\*\generator Hidden gen;}{\*\unknowndest SECRET}",
        r"\pard\s1 Heading one\par",
        r"\pard Plain {\b bold} {\i ital}{\cf1 red} {\f1 mono} \'fe\'f0 {\f2 \'cf\'f0\'e8} \u8364? \u-10179?\u-8704? and\~nbsp\par",
        r#"{\field{\*\fldinst HYPERLINK "https://example.com"}{\fldrslt link text}}\par"#,
        r"\pard\intbl A1\cell B1\cell\row",
        r"\pard\intbl A2\cell B2\cell\row",
        r"\pard After table{\super\chftn}{\footnote\pard\plain{\super\chftn} Foot text}\par",
        r"\pard\ls1\ilvl0{\listtext\pard\plain 1.\tab}Item one\par",
        r"\page Last\par}",
    );
    let d = load_as(Format::Rtf, rtf.as_bytes());
    let b = &d.blocks;
    assert_eq!(d.title.as_deref(), Some("My RTF"));
    assert!(matches!(&b[0], Block::Heading { level: 1, spans } if text(spans) == "Heading one"));
    let Block::Paragraph { spans } = &b[1] else { panic!("{:?}", b[1]) };
    let t = text(spans);
    assert!(t.contains("şğ"), "code page 1254: {t}");
    assert!(t.contains("При"), "font charset 204: {t}");
    assert!(t.contains("€ 😀 "), "unicode, fallback skipped, surrogates: {t}");
    assert!(t.contains("and\u{a0}nbsp"));
    assert!(spans.iter().any(|s| s.text == "bold" && s.style.bold));
    assert!(spans.iter().any(|s| s.text == "ital" && s.style.italic));
    assert!(spans.iter().any(|s| s.text == "red" && s.style.color == Some([255, 0, 0])));
    assert!(spans.iter().any(|s| s.text == "mono" && s.style.code));
    assert!(
        matches!(&b[2], Block::Paragraph { spans } if spans[0].link.as_deref() == Some("https://example.com") && spans[0].text == "link text")
    );
    let Block::Table { rows } = &b[3] else { panic!("{:?}", b[3]) };
    assert_eq!(rows.len(), 2);
    assert!(matches!(&rows[1][1][0], Block::Paragraph { spans } if text(spans) == "B2"));
    assert!(matches!(&b[4], Block::Paragraph { spans } if text(spans) == "After table1"));
    assert!(matches!(&b[5], Block::ListItem { marker, spans, .. } if marker == "1." && text(spans) == "Item one"));
    assert!(matches!(&b[6], Block::PageBreak));
    let Some(Block::Footnotes { notes }) = b.last() else { panic!("{b:?}") };
    assert!(matches!(&notes[0].blocks[0], Block::Paragraph { spans } if text(spans) == "Foot text"));
    let all = format!("{b:?}");
    assert!(!all.contains("SECRET") && !all.contains("Hidden gen") && !all.contains("Arial"));
    assert!(d.source.is_some());
}

#[test]
fn rtf_survives_deep_nesting_and_junk() {
    let mut s = String::from(r"{\rtf1 ");
    s.push_str(&"{".repeat(100_000));
    s.push_str("deep text");
    s.push_str(&"}".repeat(100_000));
    s.push_str(r"\par after}");
    let t = std::time::Instant::now();
    let d = load_as(Format::Rtf, s.as_bytes());
    assert!(t.elapsed() < std::time::Duration::from_secs(5));
    assert!(format!("{:?}", d.blocks).contains("deep text"));
    assert!(format!("{:?}", d.blocks).contains("after"));
    assert!(!d.warnings.is_empty());
    // Unbalanced, truncated, odd escapes: no panic.
    for junk in [
        &b"{\\rtf1 {\\b"[..],
        b"{\\rtf1 \\'",
        b"{\\rtf1 \\u-",
        b"{\\rtf1 \\bin999999 x",
        b"{\\rtf1 }}}}",
        b"{\\rtf1\\uc9\\u65 abc",
    ] {
        let _ = load(Format::Rtf, Input::Bytes(junk), &Caps::default(), &LoadCtl::default()).unwrap();
    }
    assert!(load(Format::Rtf, Input::Bytes(b"plain"), &Caps::default(), &LoadCtl::default()).is_err());
}

#[test]
fn rtf_pictures_and_nested_tables() {
    let hex: String = png(3, 2).iter().map(|b| format!("{b:02x}")).collect();
    let rtf = format!(
        r"{{\rtf1 {{\pict\pngblip\picw3\pich2 {hex}}}\par \pard\intbl\itap1 Outer\cell \pard\intbl\itap2 In1\nestcell In2\nestcell{{\*\nesttableprops\nestrow}}\pard\intbl\itap1 Tail\cell\row\pard End\par}}"
    );
    let d = load_as(Format::Rtf, rtf.as_bytes());
    assert_eq!(d.images.len(), 1);
    assert!(d.images[0].pixels.as_ref().is_some_and(|p| p.width == 3 && p.height == 2));
    let Some(Block::Table { rows }) = d.blocks.iter().find(|b| matches!(b, Block::Table { .. })) else {
        panic!("{:?}", d.blocks)
    };
    assert_eq!(rows.len(), 1);
    assert!(rows[0].iter().flatten().any(|b| matches!(b, Block::Table { .. })), "{rows:?}");
}

#[test]
fn hostile_text_is_cleaned_and_numbers_format() {
    assert_eq!(clean_text("a\u{202E}b\u{0}c\rd"), "abc\nd");
    assert_eq!(roman(1994), "mcmxciv");
    assert_eq!(letters(28), "bb");
    assert_eq!(bullet_glyph("\u{F0B7}", 0), "•");
    assert_eq!(hex_color("auto"), None);
}

#[test]
fn cancelled_loads_stop() {
    let gone = || true;
    let ctl = LoadCtl::new(&gone);
    assert_eq!(load(Format::Docx, Input::Bytes(&docx_fixture()), &Caps::default(), &ctl), Err(LoadError::Cancelled));
}
