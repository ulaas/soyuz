//! Mail readers on messages built in code (.eml text, .msg compound files).

use std::io::{Cursor, Write};

use super::super::{Block, load, spans_text};
use super::*;
use crate::formats::{Caps, Format, Input, LoadCtl};

fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(4, 3, image::Rgba([1, 2, 3, 255]));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn b64(b: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(b)
}

fn texts(blocks: &[Block]) -> Vec<String> {
    blocks
        .iter()
        .map(|b| match b {
            Block::Paragraph { spans } | Block::Heading { spans, .. } | Block::ListItem { spans, .. } => {
                spans_text(spans)
            }
            Block::Quote { blocks } => format!("quote[{}]", texts(blocks).join("|")),
            Block::Table { rows } => format!("table:{}", rows.len()),
            Block::Image { index, .. } => format!("img:{index}"),
            Block::Rule => "---".into(),
            Block::Code { text } => format!("code:{text}"),
            other => format!("{other:?}"),
        })
        .collect()
}

fn fact<'d>(d: &'d RichDoc, k: &str) -> Option<&'d str> {
    d.facts.iter().find(|(f, _)| f == k).map(|(_, v)| v.as_str())
}

pub(crate) fn eml_fixture() -> String {
    format!(
        "Return-Path: <ann@example.com>\r\n\
         From: =?UTF-8?Q?Ay=C5=9Fe_Y=C4=B1lmaz?= <ayse@example.com>\r\n\
         To: Bob <bob@example.com>, carol@example.com\r\n\
         Cc: Team: dan@example.com, eve@example.com;\r\n\
         Subject: =?UTF-8?B?UXVhcnRlcmx5IHJlcG9ydCDinJM=?=\r\n\
         Date: Sat, 20 Nov 2021 14:22:01 -0800\r\n\
         X-Mailer: Test\u{202E}Mailer\r\n\
         MIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=\"outer\"\r\n\
         \r\n\
         --outer\r\n\
         Content-Type: multipart/alternative; boundary=\"alt\"\r\n\
         \r\n\
         --alt\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\
         \r\n\
         Hello Bob,\r\n\
         see https://example.com/report.\r\n\
         \r\n\
         > earlier words\r\n\
         >> older words\r\n\
         \r\n\
         --alt\r\n\
         Content-Type: text/html; charset=utf-8\r\n\
         \r\n\
         <p>Hello <b>Bob</b></p>\r\n\
         --alt--\r\n\
         --outer\r\n\
         Content-Type: application/pdf; name=\"report.pdf\"\r\n\
         Content-Disposition: attachment; filename=\"report.pdf\"\r\n\
         Content-Transfer-Encoding: base64\r\n\
         \r\n\
         {}\r\n\
         --outer--\r\n",
        b64(b"%PDF-1.4 fake")
    )
}

#[test]
fn eml_headers_plain_body_quotes_links_and_attachments() {
    let eml = eml_fixture();
    let d = load(Format::Eml, Input::Bytes(eml.as_bytes()), &Caps::default(), &LoadCtl::default()).unwrap();
    assert_eq!(d.format, Format::Eml);
    assert_eq!(d.title.as_deref(), Some("Quarterly report ✓"));
    let t = texts(&d.blocks);
    assert_eq!(t[0], "Quarterly report ✓");
    assert_eq!(t[1], "From: Ayşe Yılmaz <ayse@example.com>");
    assert_eq!(t[2], "To: Bob <bob@example.com>, carol@example.com");
    assert_eq!(t[3], "Cc: Team: dan@example.com, eve@example.com;");
    assert!(t[4].starts_with("Date: "), "{t:?}");
    assert_eq!(t[5], "---");
    assert_eq!(t[6], "Hello Bob,\nsee https://example.com/report.");
    assert_eq!(t[7], "quote[earlier words|quote[older words]]");
    assert_eq!(t[8], "Attachments (1)");
    let Some(Block::Table { rows }) = d.blocks.get(9) else { panic!("{t:?}") };
    assert_eq!(
        spans_text(match &rows[1][0][0] {
            Block::Paragraph { spans } => spans,
            _ => panic!(),
        }),
        "report.pdf"
    );
    // The bare link is a link; the trailing full stop is not part of it.
    let Block::Paragraph { spans } = &d.blocks[6] else { panic!() };
    assert_eq!(spans.iter().find_map(|s| s.link.as_deref()), Some("https://example.com/report"));
    // Facts: summary and every header, cleaned of bidi overrides.
    assert_eq!(fact(&d, "Subject"), Some("Quarterly report ✓"));
    assert_eq!(fact(&d, "Attachments"), Some("1"));
    assert_eq!(fact(&d, "X-Mailer"), Some("TestMailer"));
    assert_eq!(fact(&d, "Return-Path"), Some("ann@example.com"));
    assert!(d.source.as_deref().is_some_and(|s| s.starts_with("Return-Path")));
}

#[test]
fn eml_html_body_with_cid_picture_and_no_remote_content() {
    let eml = format!(
        "From: a@example.com\r\nSubject: pics\r\nContent-Type: multipart/related; boundary=\"r\"\r\n\r\n\
         --r\r\nContent-Type: text/html; charset=utf-8\r\n\r\n\
         <html><head><style>x{{}}</style></head><body><h1>News</h1>\
         <img src=\"cid:logo@x\" alt=\"Logo\"><img src=\"https://tracker.test/pixel.gif\" alt=\"remote\">\
         <a href=\"https://example.com\">site</a></body></html>\r\n\
         --r\r\nContent-Type: image/png\r\nContent-ID: <logo@x>\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n--r--\r\n",
        b64(&png())
    );
    let d = load(Format::Eml, Input::Bytes(eml.as_bytes()), &Caps::default(), &LoadCtl::default()).unwrap();
    let t = texts(&d.blocks);
    let body = &t[t.iter().position(|x| x == "---").unwrap() + 1..];
    assert_eq!(body[0], "News");
    assert_eq!(body[1], "img:0");
    assert_eq!(body[2], "[remote]site");
    assert_eq!(d.images.len(), 1);
    assert!(!t.iter().any(|x| x.starts_with("Attachments")), "the inline picture is not an attachment: {t:?}");
    assert_eq!(d.images[0].pixels.as_ref().map(|p| (p.width, p.height)), Some((4, 3)));
}

#[test]
fn eml_rejects_non_mail_and_survives_junk() {
    let ld = |b: &[u8]| load(Format::Eml, Input::Bytes(b), &Caps::default(), &LoadCtl::default());
    assert!(ld(b"").is_err());
    for junk in
        [&b"From: x\r\n\r\n"[..], b"Content-Type: multipart/mixed; boundary=\"\"\r\n\r\n--\r\n", b"\xff\xfe:\r\n"]
    {
        let _ = ld(junk);
    }
    let d = ld(b"Subject: \r\n\r\n").unwrap();
    assert_eq!(texts(&d.blocks)[0], "(no subject)");
    assert!(texts(&d.blocks).contains(&"This message has no text.".to_string()));
}

#[test]
fn plain_text_flowed_and_links() {
    let b = text_blocks("one two \r\nthree\r\n\r\nmailto:x@y.z, http://a.test/b?c=1)", true);
    assert_eq!(texts(&b), ["one two three", "mailto:x@y.z, http://a.test/b?c=1)"]);
    let Block::Paragraph { spans } = &b[1] else { panic!() };
    let links: Vec<_> = spans.iter().filter_map(|s| s.link.as_deref()).collect();
    assert_eq!(links, ["mailto:x@y.z", "http://a.test/b?c=1"]);
}

// ---- .msg ---------------------------------------------------------------------------

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// Fixed-size property entry.
fn prop(id: u16, ty: u16, v: u64) -> Vec<u8> {
    let mut e = Vec::new();
    e.extend_from_slice(&((u32::from(id) << 16) | u32::from(ty)).to_le_bytes());
    e.extend_from_slice(&6u32.to_le_bytes());
    e.extend_from_slice(&v.to_le_bytes());
    e
}

/// LZFu with literal runs only (control byte 0) and the end marker.
fn lzfu(raw: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    let mut w = msg_prebuf_len();
    let mut chunks = raw.chunks(8).peekable();
    while let Some(c) = chunks.next() {
        if c.len() == 8 {
            body.push(0);
            body.extend_from_slice(c);
            w = (w + 8) % 4096;
        } else {
            // A partial run: literals then the end reference.
            body.push(1 << c.len());
            body.extend_from_slice(c);
            w = (w + c.len()) % 4096;
            body.extend_from_slice(&((w as u16) << 4).to_be_bytes());
            return header(raw.len(), body);
        }
        if chunks.peek().is_none() {
            body.push(1);
            body.extend_from_slice(&((w as u16) << 4).to_be_bytes());
        }
    }
    header(raw.len(), body)
}

fn header(raw: usize, body: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&((body.len() + 12) as u32).to_le_bytes());
    out.extend_from_slice(&(raw as u32).to_le_bytes());
    out.extend_from_slice(&0x7546_5A4Cu32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend(body);
    out
}

fn msg_prebuf_len() -> usize {
    207
}

fn msg_fixture(with_plain: bool, rtf: Option<&[u8]>) -> Vec<u8> {
    let mut cf = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
    let put = |cf: &mut cfb::CompoundFile<Cursor<Vec<u8>>>, path: &str, data: &[u8]| {
        cf.create_stream(path).unwrap().write_all(data).unwrap();
    };
    let mut props = vec![0u8; 32];
    // 2021-11-20 22:22:01 UTC as FILETIME.
    let ft = (1_637_446_921u64 + 11_644_473_600) * 10_000_000;
    props.extend(prop(0x0039, 0x0040, ft));
    props.extend(prop(0x3FFD, 0x0003, 1254));
    put(&mut cf, "/__properties_version1.0", &props);
    put(&mut cf, "/__substg1.0_0037001F", &utf16("Bütçe planı"));
    put(&mut cf, "/__substg1.0_0C1A001F", &utf16("Ayşe"));
    put(&mut cf, "/__substg1.0_5D01001F", &utf16("ayse@example.com"));
    put(&mut cf, "/__substg1.0_0E04001F", &utf16("Bob"));
    // An 8-bit string in the message code page (1254): "Gizli değil".
    put(&mut cf, "/__substg1.0_0E03001E", b"Gizli de\xf0il\0");
    if with_plain {
        put(&mut cf, "/__substg1.0_1000001F", &utf16("Merhaba Bob,\r\nekte.\r\n"));
    }
    if let Some(r) = rtf {
        put(&mut cf, "/__substg1.0_10090102", &lzfu(r));
    }
    put(&mut cf, "/__substg1.0_007D001F", &utf16("Received: from mx\r\nX-Spam-Score: 0.1\r\nMessage-ID: <abc@x>\r\n"));
    // A recipient with its SMTP address (To).
    cf.create_storage("/__recip_version1.0_#00000000").unwrap();
    let mut rp = vec![0u8; 8];
    rp.extend(prop(0x0C15, 0x0003, 1));
    put(&mut cf, "/__recip_version1.0_#00000000/__properties_version1.0", &rp);
    put(&mut cf, "/__recip_version1.0_#00000000/__substg1.0_3001001F", &utf16("Bob Builder"));
    put(&mut cf, "/__recip_version1.0_#00000000/__substg1.0_39FE001F", &utf16("bob@example.com"));
    // Two attachments: a file and a hidden inline picture.
    cf.create_storage("/__attach_version1.0_#00000000").unwrap();
    put(&mut cf, "/__attach_version1.0_#00000000/__properties_version1.0", &[0u8; 8]);
    put(&mut cf, "/__attach_version1.0_#00000000/__substg1.0_3707001F", &utf16("plan.xlsx"));
    put(&mut cf, "/__attach_version1.0_#00000000/__substg1.0_370E001F", &utf16("application/vnd.ms-excel"));
    put(&mut cf, "/__attach_version1.0_#00000000/__substg1.0_37010102", &[7u8; 1500]);
    cf.create_storage("/__attach_version1.0_#00000001").unwrap();
    let mut hp = vec![0u8; 8];
    hp.extend(prop(0x7FFE, 0x0003, 1));
    put(&mut cf, "/__attach_version1.0_#00000001/__properties_version1.0", &hp);
    put(&mut cf, "/__attach_version1.0_#00000001/__substg1.0_3707001F", &utf16("image001.png"));
    put(&mut cf, "/__attach_version1.0_#00000001/__substg1.0_3712001F", &utf16("image001.png@01D"));
    put(&mut cf, "/__attach_version1.0_#00000001/__substg1.0_37010102", &png());
    cf.flush().unwrap();
    cf.into_inner().into_inner()
}

#[test]
fn msg_properties_recipients_attachments_and_plain_body() {
    let data = msg_fixture(true, None);
    let d = load(Format::Msg, Input::Bytes(&data), &Caps::default(), &LoadCtl::default()).unwrap();
    let t = texts(&d.blocks);
    assert_eq!(t[0], "Bütçe planı");
    assert_eq!(t[1], "From: Ayşe <ayse@example.com>");
    assert_eq!(t[2], "To: Bob Builder <bob@example.com>");
    assert_eq!(t[3], "Cc: Gizli değil");
    assert!(t[4].starts_with("Date: ") && t[4].contains("2021"), "{t:?}");
    assert_eq!(t[6], "Merhaba Bob,\nekte.");
    assert_eq!(t[7], "Attachments (1)");
    let Some(Block::Table { rows }) = d.blocks.get(8) else { panic!("{t:?}") };
    assert_eq!(rows.len(), 2, "the hidden inline picture is not listed");
    assert_eq!(fact(&d, "X-Spam-Score"), Some("0.1"));
}

#[test]
fn msg_rtf_wrapped_html_with_inline_picture() {
    let rtf = br#"{\rtf1\ansi\ansicpg1254\fromhtml1 {\fonttbl{\f0 Arial;}}{\*\htmltag19 <html>}{\*\htmltag50 <body>}\htmlrtf {\f0 x}\htmlrtf0 {\*\htmltag64 <p>}Merhaba d\'fcnya \"#.as_slice();
    // The euro sign as `\u` 8364 (split so the escape stays literal here).
    let rtf = [
        rtf,
        b"u8364?",
        br#"{\*\htmltag72 </p>}{\*\htmltag84 <img src="cid:image001.png@01D">}{\*\htmltag58 </body>}}"#.as_slice(),
    ]
    .concat();
    let data = msg_fixture(false, Some(&rtf));
    let d = load(Format::Msg, Input::Bytes(&data), &Caps::default(), &LoadCtl::default()).unwrap();
    let t = texts(&d.blocks);
    let body = &t[t.iter().position(|x| x == "---").unwrap() + 1..];
    assert_eq!(body[0], "Merhaba dünya €");
    assert_eq!(body[1], "img:0");
    assert_eq!(d.images[0].pixels.as_ref().map(|p| p.width), Some(4));
}

#[test]
fn msg_plain_rtf_and_junk() {
    let rtf = br"{\rtf1\ansi Plain {\b rich} text\par}";
    let data = msg_fixture(false, Some(rtf));
    let d = load(Format::Msg, Input::Bytes(&data), &Caps::default(), &LoadCtl::default()).unwrap();
    assert!(texts(&d.blocks).iter().any(|x| x == "Plain rich text"), "{:?}", texts(&d.blocks));
    // Not a compound file / a compound file without message properties.
    assert!(load(Format::Msg, Input::Bytes(b"nope"), &Caps::default(), &LoadCtl::default()).is_err());
    let mut cf = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
    cf.create_stream("/Workbook").unwrap().write_all(b"x").unwrap();
    cf.flush().unwrap();
    let other = cf.into_inner().into_inner();
    assert!(load(Format::Msg, Input::Bytes(&other), &Caps::default(), &LoadCtl::default()).is_err());
    // The decompressor stops at its caps and at junk.
    assert_eq!(msg::decompress_rtf(&lzfu(b"abcdefghij"), 1 << 20).as_deref(), Some(&b"abcdefghij"[..]));
    assert_eq!(msg::decompress_rtf(&lzfu(b"abcdefghij"), 4).as_deref(), Some(&b"abcd"[..]));
    assert!(msg::decompress_rtf(b"short", 100).is_none());
    let _ = msg::decompress_rtf(&[0xFF; 64], 1 << 20);
}
