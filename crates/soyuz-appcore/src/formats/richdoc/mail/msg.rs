//! Outlook `.msg` ([MS-OXMSG]): a compound file of MAPI property streams.
//!
//! * Strings: `__substg1.0_<id><type>` with type `001F` (UTF-16LE) or `001E` (8-bit in the
//!   message code page); binary `0102`.
//! * Fixed-size properties (times, sizes, recipient types): `__properties_version1.0`
//!   (32-byte header at the top, 8 bytes in recipient / attachment storages, then 16-byte
//!   entries).
//! * Recipients: `__recip_version1.0_#XXXXXXXX`; attachments: `__attach_version1.0_#…`.
//! * The body: plain text (`1000`), else HTML (`1013`), else the compressed RTF (`1009`,
//!   [MS-OXRTFCP] LZFu): HTML wrapped in RTF (`\fromhtml1`, [MS-OXRTFEX]) is unwrapped
//!   and read as HTML, other RTF goes through the RTF reader.
//! * The transport headers (`007D`), when the message came over SMTP, give the facts.
//!
//! Every stream read is capped; counts of recipients, attachments and properties are
//! capped; the cfb crate validates the sector chains.

use std::io::{Cursor, Read};

use super::super::{Block, RichDoc, rtf};
use super::{Attachment, MAX_ATTACHMENTS, MAX_BODY, MAX_INLINE_IMAGES, Mail, assemble, html, one_line, text_blocks};
use crate::formats::{Caps, Format, LoadCtl, LoadError};

/// Recipients read.
const MAX_RECIPIENTS: usize = 2000;
/// Fixed-size property entries read per storage.
const MAX_PROPS: usize = 4096;
/// Bytes of one string property.
const MAX_STRING: u64 = 1 << 20;

const PT_STRING8: u16 = 0x001E;
const PT_UNICODE: u16 = 0x001F;

type Cfb<'a> = cfb::CompoundFile<Cursor<&'a [u8]>>;

fn not_msg() -> LoadError {
    LoadError::Malformed(tr!("viewer-doc-mail-not-msg").to_string())
}

/// Parse an Outlook `.msg` file.
pub fn load(data: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<RichDoc, LoadError> {
    ctl.check()?;
    let mut cf = cfb::CompoundFile::open(Cursor::new(data)).map_err(|_| not_msg())?;
    let has_props = cf.is_stream("/__properties_version1.0")
        || cf.read_root_storage().any(|e| e.name().starts_with("__substg1.0_"));
    if !has_props {
        return Err(not_msg());
    }
    let props = fixed_props(&read(&mut cf, "/__properties_version1.0", 1 << 20).unwrap_or_default(), 32);
    let cp = prop_u32(&props, 0x3FFD).or_else(|| prop_u32(&props, 0x3FDE)).unwrap_or(1252);
    let mut m = Mail::default();
    let s = |cf: &mut Cfb<'_>, id: u16| string(cf, "", id, cp);
    m.subject = s(&mut cf, 0x0037).map(|v| one_line(&v)).filter(|v| !v.is_empty());

    // From: the represented sender first (sent on behalf of), with an SMTP address.
    let name = s(&mut cf, 0x0042).or_else(|| s(&mut cf, 0x0C1A));
    let addr = [0x5D02, 0x5D01, 0x0065, 0x0C1F]
        .into_iter()
        .filter_map(|id| s(&mut cf, id))
        .find(|a| a.contains('@') && !a.starts_with('/'));
    if let Some(from) = mailbox(name.as_deref(), addr.as_deref()) {
        m.lines.push((tr!("viewer-doc-mail-from").to_string(), from));
    }

    // Recipients (type 1 To, 2 Cc, 3 Bcc), else the display lists.
    let mut lists: [Vec<String>; 3] = Default::default();
    let recips: Vec<String> = cf
        .read_root_storage()
        .filter(|e| e.is_storage() && e.name().starts_with("__recip_version1.0_#"))
        .map(|e| e.name().to_string())
        .take(MAX_RECIPIENTS)
        .collect();
    for r in &recips {
        ctl.check()?;
        let dir = format!("/{r}");
        let rp = fixed_props(&read(&mut cf, &format!("{dir}/__properties_version1.0"), 1 << 20).unwrap_or_default(), 8);
        let kind = prop_u32(&rp, 0x0C15).unwrap_or(1);
        let name = string(&mut cf, &dir, 0x3001, cp);
        let addr = [0x39FE, 0x3003]
            .into_iter()
            .filter_map(|id| string(&mut cf, &dir, id, cp))
            .find(|a| a.contains('@') && !a.starts_with('/'));
        if let (Some(b), Some(line)) =
            (lists.get_mut(kind.wrapping_sub(1) as usize), mailbox(name.as_deref(), addr.as_deref()))
        {
            b.push(line);
        }
    }
    let labels = [
        (0x0E04u16, tr!("viewer-doc-mail-to").to_string()),
        (0x0E03, tr!("viewer-doc-mail-cc").to_string()),
        (0x0E02, tr!("viewer-doc-mail-bcc").to_string()),
    ];
    for (i, (id, label)) in labels.into_iter().enumerate() {
        let v = if lists[i].is_empty() {
            s(&mut cf, id).map(|v| one_line(&v))
        } else {
            Some(one_line(&lists[i].join(", ")))
        };
        if let Some(v) = v.filter(|v| !v.is_empty()) {
            m.lines.push((label, v));
        }
    }

    // Transport headers: the facts, and the date when the properties have none.
    let mut date = prop_time(&props, 0x0039).or_else(|| prop_time(&props, 0x0E06));
    if let Some(h) = s(&mut cf, 0x007D) {
        let parser = mail_parser::MessageParser::new().unknown_headers(mail_parser::HeaderForm::Text);
        if let Some(msg) = parser.parse_headers(h.as_bytes()) {
            for hd in msg.root().headers().iter().take(super::MAX_HEADER_FACTS) {
                let name = one_line(hd.raw_name());
                if !name.is_empty() {
                    m.headers.push((name, super::header_value(&hd)));
                }
            }
            if date.is_none() {
                date = msg.root().date().map(|d| d.to_timestamp());
            }
        }
    }
    if let Some(d) = date.and_then(crate::formats::info::fmt_unix) {
        m.lines.push((tr!("viewer-doc-mail-date").to_string(), d));
    }

    // Attachments (and the content ids inline pictures point at).
    let atts: Vec<String> = cf
        .read_root_storage()
        .filter(|e| e.is_storage() && e.name().starts_with("__attach_version1.0_#"))
        .map(|e| e.name().to_string())
        .take(MAX_ATTACHMENTS + 1)
        .collect();
    m.more_attachments = atts.len() > MAX_ATTACHMENTS;
    let mut cids: Vec<(String, String)> = Vec::new();
    for a in atts.iter().take(MAX_ATTACHMENTS) {
        ctl.check()?;
        let dir = format!("/{a}");
        let ap = fixed_props(&read(&mut cf, &format!("{dir}/__properties_version1.0"), 1 << 20).unwrap_or_default(), 8);
        let data_path = format!("{dir}/__substg1.0_37010102");
        let embedded = format!("{dir}/__substg1.0_3701000D");
        let mut name = [0x3707, 0x3704, 0x3001]
            .into_iter()
            .filter_map(|id| string(&mut cf, &dir, id, cp))
            .map(|n| one_line(&n))
            .find(|n| !n.is_empty());
        if name.is_none() && cf.is_storage(&embedded) {
            name = string(&mut cf, &embedded, 0x0037, cp).map(|n| one_line(&n)).filter(|n| !n.is_empty());
        }
        let mut mime = string(&mut cf, &dir, 0x370E, cp).map(|v| one_line(&v)).unwrap_or_default();
        if mime.is_empty() && cf.is_storage(&embedded) {
            mime = "message/rfc822".into();
        }
        let size =
            cf.entry(&data_path).ok().map(|e| e.len()).or_else(|| prop_u32(&ap, 0x0E20).map(u64::from)).unwrap_or(0);
        if let Some(cid) = string(&mut cf, &dir, 0x3712, cp) {
            cids.push((cid.trim().trim_matches(['<', '>']).to_ascii_lowercase(), data_path));
        }
        // Attachments hidden from the list (inline pictures) stay out of it.
        let hidden = prop_u32(&ap, 0x7FFE).is_some_and(|v| v != 0);
        if !hidden {
            m.attachments.push(Attachment {
                name: name.unwrap_or_else(|| tr!("viewer-doc-mail-unnamed").to_string()),
                mime,
                size,
            });
        }
    }

    // The body.
    ctl.check()?;
    let max_blocks = caps.max_entities.clamp(1, usize::MAX as u64) as usize;
    let html_body = |cf: &mut Cfb<'_>| -> Option<String> {
        if let Some(b) = read(cf, "/__substg1.0_10130102", MAX_BODY as u64) {
            let cpid = prop_u32(&props, 0x3FDE).unwrap_or(cp);
            return Some(match std::str::from_utf8(&b) {
                Ok(s) => s.to_string(),
                Err(_) => encoding(cpid).decode(&b).0.into_owned(),
            });
        }
        string(cf, "", 0x1013, cp)
    };
    let plain = s(&mut cf, 0x1000).filter(|t| !t.trim().is_empty());
    let mut html_text = None;
    let mut rtf_text = None;
    if plain.is_none() {
        html_text = html_body(&mut cf);
        if html_text.is_none()
            && let Some(c) = read(&mut cf, "/__substg1.0_10090102", MAX_BODY as u64)
            && let Some(raw) = decompress_rtf(&c, MAX_BODY)
        {
            match unwrap_html(&raw) {
                Some(h) => html_text = Some(h),
                None => rtf_text = Some(raw),
            }
        }
    }
    if let Some(t) = plain {
        m.body = text_blocks(&t, false);
    } else if let Some(h) = html_text {
        let mut used = 0usize;
        let pics = &mut m.pictures;
        let (blocks, cut) = html::convert(&h, max_blocks, ctl, &mut |src: &str, alt: &str| {
            if used >= MAX_INLINE_IMAGES {
                return None;
            }
            let bytes = if src.len() > 4 && src[..4].eq_ignore_ascii_case("cid:") {
                let cid = html::decode_entities(&src[4..]).trim().trim_matches(['<', '>']).to_ascii_lowercase();
                let path = &cids.iter().find(|(c, _)| *c == cid)?.1;
                read(&mut cf, path, 64 << 20)?
            } else {
                super::data_uri(src)?
            };
            used += 1;
            pics.add(if alt.is_empty() { src } else { alt }, &bytes)
        })?;
        if cut {
            m.warnings.push(tr!("viewer-doc-warn-truncated").to_string());
        }
        m.body = blocks;
    } else if let Some(r) = rtf_text
        && let Ok(doc) = rtf::load(&r, caps, ctl)
    {
        let base = m.pictures.images.len();
        m.pictures.images.extend(doc.images);
        m.body = doc.blocks.into_iter().map(|b| shift_images(b, base)).collect();
    }
    Ok(assemble(m, Format::Msg, caps))
}

/// Picture indexes of RTF blocks moved behind the message's own pictures.
fn shift_images(b: Block, by: usize) -> Block {
    if by == 0 {
        return b;
    }
    match b {
        Block::Image { index, alt } => Block::Image { index: index + by, alt },
        Block::Quote { blocks } => Block::Quote { blocks: blocks.into_iter().map(|b| shift_images(b, by)).collect() },
        Block::Table { rows } => Block::Table {
            rows: rows
                .into_iter()
                .map(|r| r.into_iter().map(|c| c.into_iter().map(|b| shift_images(b, by)).collect()).collect())
                .collect(),
        },
        other => other,
    }
}

/// "Name <addr>" / "addr" / "Name".
fn mailbox(name: Option<&str>, addr: Option<&str>) -> Option<String> {
    let n = name.map(one_line).filter(|n| !n.is_empty());
    let a = addr.map(one_line).filter(|a| !a.is_empty());
    match (n, a) {
        (Some(n), Some(a)) if n != a => Some(format!("{n} <{a}>")),
        (Some(n), _) => Some(n),
        (None, a) => a,
    }
}

/// Up to `cap` bytes of the stream at `path`.
fn read(cf: &mut Cfb<'_>, path: &str, cap: u64) -> Option<Vec<u8>> {
    let s = cf.open_stream(path).ok()?;
    let mut out = Vec::new();
    s.take(cap).read_to_end(&mut out).ok()?;
    Some(out)
}

/// The string property `id` of the storage `dir` ("" = the message).
fn string(cf: &mut Cfb<'_>, dir: &str, id: u16, cp: u32) -> Option<String> {
    if let Some(b) = read(cf, &format!("{dir}/__substg1.0_{id:04X}{PT_UNICODE:04X}"), MAX_STRING) {
        let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        let s = String::from_utf16_lossy(&units);
        return Some(s.trim_end_matches('\0').to_string());
    }
    let b = read(cf, &format!("{dir}/__substg1.0_{id:04X}{PT_STRING8:04X}"), MAX_STRING)?;
    let b = b.strip_suffix(&[0]).unwrap_or(&b);
    Some(encoding(cp).decode(b).0.trim_end_matches('\0').to_string())
}

/// Fixed-size properties: (id, type, 8 value bytes).
fn fixed_props(b: &[u8], header: usize) -> Vec<(u16, u16, [u8; 8])> {
    b.get(header..)
        .unwrap_or_default()
        .as_chunks::<16>()
        .0
        .iter()
        .take(MAX_PROPS)
        .map(|e| {
            let tag = u32::from_le_bytes([e[0], e[1], e[2], e[3]]);
            let mut v = [0u8; 8];
            v.copy_from_slice(&e[8..16]);
            ((tag >> 16) as u16, tag as u16, v)
        })
        .collect()
}

/// A PT_LONG property.
fn prop_u32(p: &[(u16, u16, [u8; 8])], id: u16) -> Option<u32> {
    p.iter().find(|(i, t, _)| *i == id && *t == 0x0003).map(|(_, _, v)| u32::from_le_bytes([v[0], v[1], v[2], v[3]]))
}

/// A PT_SYSTIME property as unix seconds.
fn prop_time(p: &[(u16, u16, [u8; 8])], id: u16) -> Option<i64> {
    let ft = p.iter().find(|(i, t, _)| *i == id && *t == 0x0040).map(|(_, _, v)| u64::from_le_bytes(*v))?;
    (ft != 0).then(|| (ft / 10_000_000) as i64 - 11_644_473_600)
}

/// The text encoding of a Windows code page.
fn encoding(cp: u32) -> &'static encoding_rs::Encoding {
    use encoding_rs as e;
    match cp {
        65001 => e::UTF_8,
        874 => e::WINDOWS_874,
        932 => e::SHIFT_JIS,
        936 => e::GBK,
        949 => e::EUC_KR,
        950 => e::BIG5,
        1250 => e::WINDOWS_1250,
        1251 => e::WINDOWS_1251,
        1253 => e::WINDOWS_1253,
        1254 => e::WINDOWS_1254,
        1255 => e::WINDOWS_1255,
        1256 => e::WINDOWS_1256,
        1257 => e::WINDOWS_1257,
        1258 => e::WINDOWS_1258,
        866 => e::IBM866,
        20866 => e::KOI8_R,
        28592 => e::ISO_8859_2,
        28595 => e::ISO_8859_5,
        28597 => e::ISO_8859_7,
        28599 => e::WINDOWS_1254,
        50220..=50222 => e::ISO_2022_JP,
        51932 => e::EUC_JP,
        _ => e::WINDOWS_1252,
    }
}

/// The dictionary [MS-OXRTFCP] starts from.
const RTF_PREBUF: &[u8] = b"{\\rtf1\\ansi\\mac\\deff0\\deftab720{\\fonttbl;}{\\f0\\fnil \\froman \\fswiss \\fmodern \\fscript \\fdecor MS Sans SerifSymbolArialTimes New RomanCourier{\\colortbl\\red0\\green0\\blue0\r\n\\par \\pard\\plain\\f0\\fs20\\b\\i\\u\\tab\\tx";

/// Decompress `PR_RTF_COMPRESSED` (LZFu, or MELA = stored); at most `cap` bytes.
pub fn decompress_rtf(c: &[u8], cap: usize) -> Option<Vec<u8>> {
    let u32_at = |i: usize| c.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let raw_size = u32_at(4)? as usize;
    let kind = u32_at(8)?;
    let body = c.get(16..)?;
    let limit = raw_size.min(cap);
    match kind {
        0x414C_454D => Some(body[..body.len().min(limit)].to_vec()),
        0x7546_5A4C => {
            let mut dict = [0u8; 4096];
            dict[..RTF_PREBUF.len()].copy_from_slice(RTF_PREBUF);
            let mut w = RTF_PREBUF.len();
            let mut out = Vec::with_capacity(limit.min(1 << 20));
            let mut i = 0usize;
            'outer: while i < body.len() {
                let ctrl = body[i];
                i += 1;
                for bit in 0..8 {
                    if out.len() >= limit {
                        break 'outer;
                    }
                    if ctrl & (1 << bit) == 0 {
                        let Some(&b) = body.get(i) else { break 'outer };
                        i += 1;
                        out.push(b);
                        dict[w] = b;
                        w = (w + 1) % 4096;
                    } else {
                        let (Some(&hi), Some(&lo)) = (body.get(i), body.get(i + 1)) else { break 'outer };
                        i += 2;
                        let v = u16::from_be_bytes([hi, lo]) as usize;
                        let off = v >> 4;
                        let len = (v & 0xF) + 2;
                        if off == w {
                            break 'outer;
                        }
                        for k in 0..len {
                            let b = dict[(off + k) % 4096];
                            out.push(b);
                            dict[w] = b;
                            w = (w + 1) % 4096;
                        }
                    }
                }
            }
            out.truncate(limit);
            Some(out)
        }
        _ => None,
    }
}

/// The HTML wrapped in an RTF body (`\fromhtml1`, [MS-OXRTFEX]); `None` for other RTF.
pub fn unwrap_html(rtf: &[u8]) -> Option<String> {
    let head = &rtf[..rtf.len().min(1024)];
    if !head.windows(10).any(|w| w == b"\\fromhtml1") {
        return None;
    }
    struct G {
        skip: bool,
        htmlrtf: bool,
        tag: bool,
    }
    let mut stack = vec![G { skip: false, htmlrtf: false, tag: false }];
    let mut out = String::new();
    let mut bytes: Vec<u8> = Vec::new();
    let mut cp = 1252u32;
    let mut uc = 1usize;
    let mut skip_chars = 0usize;
    // A `{` was just read: the group's first control word decides whether it is skipped.
    let mut group_start = false;
    let mut star = false;
    let flush = |bytes: &mut Vec<u8>, out: &mut String, cp: u32| {
        if !bytes.is_empty() {
            out.push_str(&encoding(cp).decode(bytes).0);
            bytes.clear();
        }
    };
    let mut i = 0usize;
    while i < rtf.len() {
        if out.len() > MAX_BODY {
            break;
        }
        let top = stack.last().expect("the root group");
        let emitting = !top.skip && (top.tag || !top.htmlrtf);
        let c = rtf[i];
        match c {
            b'{' => {
                flush(&mut bytes, &mut out, cp);
                let g = G { skip: top.skip, htmlrtf: top.htmlrtf, tag: top.tag };
                if stack.len() < 1024 {
                    stack.push(g);
                }
                group_start = true;
                star = false;
                i += 1;
                continue;
            }
            b'}' => {
                flush(&mut bytes, &mut out, cp);
                if stack.len() > 1 {
                    stack.pop();
                }
                group_start = false;
                i += 1;
                continue;
            }
            b'\\' => {
                let n = rtf.get(i + 1).copied().unwrap_or(0);
                if n == b'\'' {
                    let h = rtf
                        .get(i + 2..i + 4)
                        .and_then(|h| std::str::from_utf8(h).ok())
                        .and_then(|h| u8::from_str_radix(h, 16).ok());
                    i += 4;
                    if skip_chars > 0 {
                        skip_chars -= 1;
                    } else if let Some(b) = h
                        && emitting
                    {
                        bytes.push(b);
                    }
                    group_start = false;
                    continue;
                }
                if !n.is_ascii_alphabetic() {
                    i += 2;
                    if n == b'*' {
                        star = true;
                        continue;
                    }
                    if emitting && matches!(n, b'\\' | b'{' | b'}') {
                        flush(&mut bytes, &mut out, cp);
                        out.push(n as char);
                    }
                    group_start = false;
                    continue;
                }
                let w0 = i + 1;
                let mut j = w0;
                while j < rtf.len() && rtf[j].is_ascii_alphabetic() && j - w0 < 32 {
                    j += 1;
                }
                let word = std::str::from_utf8(&rtf[w0..j]).unwrap_or("");
                let p0 = j;
                if rtf.get(j) == Some(&b'-') {
                    j += 1;
                }
                while j < rtf.len() && rtf[j].is_ascii_digit() && j - p0 < 10 {
                    j += 1;
                }
                let param: Option<i64> = std::str::from_utf8(&rtf[p0..j]).ok().and_then(|p| p.parse().ok());
                if rtf.get(j) == Some(&b' ') {
                    j += 1;
                }
                i = j;
                let first = group_start;
                group_start = false;
                flush(&mut bytes, &mut out, cp);
                let top = stack.last_mut().expect("the root group");
                if first {
                    let tag = word == "htmltag";
                    if tag {
                        top.tag = true;
                        top.skip = false;
                    } else if (star && word != "htmltag")
                        || matches!(word, "fonttbl" | "colortbl" | "stylesheet" | "info" | "pict" | "header" | "footer")
                    {
                        top.skip = true;
                    }
                }
                star = false;
                let emitting = !top.skip && (top.tag || !top.htmlrtf);
                match word {
                    "htmlrtf" => top.htmlrtf = param != Some(0),
                    "ansicpg" => cp = param.unwrap_or(1252).clamp(0, 65535) as u32,
                    "uc" => uc = param.unwrap_or(1).clamp(0, 8) as usize,
                    "u" => {
                        if emitting && let Some(v) = param {
                            let v = if v < 0 { v + 65536 } else { v };
                            if let Some(ch) = char::from_u32(v as u32) {
                                out.push(ch);
                            }
                        }
                        skip_chars = uc;
                    }
                    "par" | "line" if emitting => out.push('\n'),
                    "tab" if emitting => out.push('\t'),
                    _ => {}
                }
                continue;
            }
            b'\r' | b'\n' => {
                i += 1;
                continue;
            }
            _ => {}
        }
        group_start = false;
        if skip_chars > 0 {
            skip_chars -= 1;
        } else if emitting {
            bytes.push(c);
        }
        i += 1;
    }
    flush(&mut bytes, &mut out, cp);
    Some(out)
}
