//! Mail messages → [`RichDoc`]: RFC 5322 `.eml` through `mail-parser`, Outlook `.msg`
//! through its compound file ([`msg`]).
//!
//! The document reads like a mail client's reading pane:
//! * the subject as the title heading, then one line per From / To / Cc / Bcc / Reply to /
//!   Date (bold label, value);
//! * the body: the plain-text version when there is one (quoted `>` lines become quotes,
//!   bare http / https / mailto addresses become links), else the HTML version through
//!   [`html`] (no remote content is ever loaded: only pictures carried in the message,
//!   `cid:` parts and `data:` URIs, show; links keep http, https and mailto and open only
//!   through `[viewers] external_links`);
//! * the attachments as a table (name, type, size). Saving an attachment is not offered
//!   here (it would have to go through the jobs engine).
//!
//! Every header of the message is also a fact for the info card. Counts (headers,
//! attachments, inline pictures, blocks) are capped; text is cleaned of control and
//! bidi-override characters.

pub mod html;
pub mod msg;

use super::{Block, Pictures, RichDoc, Span, Style, clean_text, push_text};
use crate::formats::{Caps, Format, LoadCtl, LoadError};

/// Headers listed in the facts.
pub const MAX_HEADER_FACTS: usize = 200;
/// Characters kept of a header value (facts and header lines).
pub const MAX_VALUE: usize = 1000;
/// Attachments listed.
pub const MAX_ATTACHMENTS: usize = 1000;
/// Pictures carried in the message that are shown inline.
pub const MAX_INLINE_IMAGES: usize = 64;
/// Characters of one body read (the rest is cut with a warning).
pub const MAX_BODY: usize = 4 << 20;

/// One attachment line.
#[derive(Clone, Debug, PartialEq)]
pub struct Attachment {
    pub name: String,
    pub mime: String,
    pub size: u64,
}

/// A message read by either parser, before it becomes blocks.
#[derive(Default)]
pub struct Mail {
    pub subject: Option<String>,
    /// The header lines shown above the body: (label, value).
    pub lines: Vec<(String, String)>,
    pub body: Vec<Block>,
    pub attachments: Vec<Attachment>,
    /// Every header as written (name, value) for the facts.
    pub headers: Vec<(String, String)>,
    pub pictures: Pictures,
    pub warnings: Vec<String>,
    /// The attachment list was cut at [`MAX_ATTACHMENTS`].
    pub more_attachments: bool,
}

/// A value from the file made safe and short enough to show on one line.
pub fn one_line(s: &str) -> String {
    let c = clean_text(s);
    let mut out = String::with_capacity(c.len().min(MAX_VALUE));
    let mut space = false;
    for ch in c.chars() {
        if ch.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        if out.len() >= MAX_VALUE {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

/// Parse an `.eml` file.
pub fn load_eml(data: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<RichDoc, LoadError> {
    use mail_parser::{HeaderForm, MessageParser, PartKind};
    ctl.check()?;
    let parser = MessageParser::new()
        .unknown_headers(HeaderForm::Text)
        .max_depth((caps.max_depth as usize).clamp(2, 64))
        .max_parts((caps.max_entities as usize).clamp(16, 10_000))
        .max_encoded_nesting(2);
    let msg = parser
        .parse(data)
        .filter(|m| m.header_count() > 0)
        .ok_or_else(|| LoadError::Malformed(tr!("viewer-doc-mail-not-mail").to_string()))?;
    ctl.check()?;
    let mut m = Mail::default();
    let root = msg.root();
    let hs = root.headers();
    m.subject = root.subject().map(one_line).filter(|s| !s.is_empty());
    let addr_line = |label: &str, list: Option<mail_parser::AddressList<'_>>, lines: &mut Vec<(String, String)>| {
        if let Some(l) = list.map(|l| addresses(&l)).filter(|s| !s.is_empty()) {
            lines.push((label.to_string(), l));
        }
    };
    addr_line(tr!("viewer-doc-mail-from"), root.from(), &mut m.lines);
    addr_line(tr!("viewer-doc-mail-to"), root.to(), &mut m.lines);
    addr_line(tr!("viewer-doc-mail-cc"), root.cc(), &mut m.lines);
    addr_line(tr!("viewer-doc-mail-bcc"), root.bcc(), &mut m.lines);
    addr_line(tr!("viewer-doc-mail-reply-to"), root.reply_to(), &mut m.lines);
    if let Some(d) = root.date() {
        m.lines.push((tr!("viewer-doc-mail-date").to_string(), fmt_date(&d)));
    }
    for h in hs.iter() {
        if m.headers.len() >= MAX_HEADER_FACTS {
            break;
        }
        let name = one_line(h.raw_name());
        if !name.is_empty() {
            m.headers.push((name, header_value(&h)));
        }
    }

    // Pictures the HTML may point at: `cid:` → part.
    let mut cids: Vec<(String, mail_parser::PartId)> = Vec::new();
    for p in msg.parts() {
        if let Some(id) = p.content_id()
            && p.content_type().is_some_and(|c| c.ctype().eq_ignore_ascii_case("image"))
            && cids.len() < MAX_ATTACHMENTS
        {
            cids.push((id.trim().trim_matches(['<', '>']).to_ascii_lowercase(), p.id()));
        }
    }
    let max_blocks = caps.max_entities.clamp(1, usize::MAX as u64) as usize;
    let mut inline_used = 0usize;
    // Parts shown in the body (not listed again as attachments).
    let mut shown: Vec<mail_parser::PartId> = Vec::new();
    let mut truncated = false;
    let mut body_cut = false;
    for part in root.text_body() {
        ctl.check()?;
        match part.kind() {
            PartKind::Text => {
                let flowed = part
                    .content_type()
                    .and_then(|c| c.attribute("format"))
                    .is_some_and(|f| f.eq_ignore_ascii_case("flowed"));
                let text = part.text_prefix(MAX_BODY).unwrap_or_default();
                body_cut |= part.decoded_len() > MAX_BODY;
                m.body.extend(text_blocks(&text, flowed));
            }
            PartKind::Html => {
                let text = part.text_prefix(MAX_BODY).unwrap_or_default();
                body_cut |= part.decoded_len() > MAX_BODY;
                let pics = &mut m.pictures;
                let (blocks, cut) = html::convert(&text, max_blocks, ctl, &mut |src: &str, alt: &str| {
                    if inline_used >= MAX_INLINE_IMAGES {
                        return None;
                    }
                    let bytes =
                        if let Some(cid) = src.get(..4).filter(|s| s.eq_ignore_ascii_case("cid:")).map(|_| &src[4..]) {
                            let cid = html::decode_entities(cid).trim().trim_matches(['<', '>']).to_ascii_lowercase();
                            let id = cids.iter().find(|(c, _)| *c == cid)?.1;
                            shown.push(id);
                            msg.part(id)?.decoded().into_owned()
                        } else {
                            data_uri(src)?
                        };
                    inline_used += 1;
                    pics.add(if alt.is_empty() { src } else { alt }, &bytes)
                })?;
                truncated |= cut;
                m.body.extend(blocks);
            }
            PartKind::InlineBinary | PartKind::Binary
                if part.content_type().is_some_and(|c| c.ctype().eq_ignore_ascii_case("image"))
                    && inline_used < MAX_INLINE_IMAGES =>
            {
                inline_used += 1;
                shown.push(part.id());
                let name = part.attachment_name().map(one_line).unwrap_or_default();
                if let Some(index) = m.pictures.add(&name, &part.decoded()) {
                    m.body.push(Block::Image { index, alt: name });
                }
            }
            _ => {}
        }
    }
    if body_cut {
        m.warnings.push(tr!("viewer-doc-warn-truncated").to_string());
    }
    if truncated {
        m.warnings.push(tr!("viewer-doc-warn-truncated").to_string());
    }
    for a in root.attachments().filter(|a| !shown.contains(&a.id())) {
        if m.attachments.len() >= MAX_ATTACHMENTS {
            m.more_attachments = true;
            break;
        }
        let mime = a
            .content_type()
            .map(|c| format!("{}/{}", c.ctype(), c.subtype().unwrap_or("")).to_ascii_lowercase())
            .unwrap_or_default();
        let name = match a.kind() {
            PartKind::Message(inner) => inner.subject().map(one_line),
            _ => None,
        }
        .or_else(|| a.attachment_name().map(one_line))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| tr!("viewer-doc-mail-unnamed").to_string());
        m.attachments.push(Attachment { name, mime: one_line(&mime), size: a.decoded_len() as u64 });
    }
    let mut doc = assemble(m, Format::Eml, caps);
    doc.source = Some(String::from_utf8_lossy(&data[..data.len().min(super::MAX_SOURCE)]).into_owned());
    Ok(doc)
}

/// `data:image/…;base64,…` → bytes (other `data:` kinds and remote URLs: `None`).
pub fn data_uri(src: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    let rest = src.trim().strip_prefix("data:").or_else(|| src.trim().strip_prefix("DATA:"))?;
    let (meta, payload) = rest.split_once(',')?;
    let meta = meta.to_ascii_lowercase();
    if !meta.starts_with("image/") || !meta.ends_with(";base64") || payload.len() > 64 << 20 {
        return None;
    }
    let clean: String = payload.chars().filter(|c| !c.is_whitespace() && *c != '=').collect();
    base64::engine::general_purpose::STANDARD_NO_PAD.decode(clean).ok()
}

/// "Name <addr>, addr, Group: a, b;"
fn addresses(l: &mail_parser::AddressList<'_>) -> String {
    use mail_parser::Address;
    let mbox = |m: mail_parser::Mailbox<'_>| {
        let a = m.address().map(one_line).unwrap_or_default();
        match m.name().map(one_line).filter(|n| !n.is_empty() && *n != a) {
            Some(n) if !a.is_empty() => format!("{n} <{a}>"),
            Some(n) => n,
            None => a,
        }
    };
    let mut parts: Vec<String> = Vec::new();
    for a in l.iter().take(500) {
        match a {
            Address::Mailbox(m) => parts.push(mbox(m)),
            Address::Group(g) => {
                let members: Vec<String> = g.mailboxes().take(500).map(mbox).collect();
                parts.push(format!("{}: {};", g.name().map(one_line).unwrap_or_default(), members.join(", ")));
            }
        }
    }
    one_line(&parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(", "))
}

fn fmt_date(d: &mail_parser::DateTime) -> String {
    crate::formats::info::fmt_unix(d.to_timestamp()).unwrap_or_else(|| one_line(&d.to_rfc822()))
}

/// A header's value as text.
fn header_value(h: &mail_parser::Header<'_>) -> String {
    use mail_parser::HeaderValue as V;
    match h.value() {
        V::Text(s) => one_line(s),
        V::TextList(l) => one_line(&l.iter().collect::<Vec<_>>().join(", ")),
        V::Address(a) => addresses(&a),
        V::DateTime(d) => fmt_date(&d),
        _ => one_line(&String::from_utf8_lossy(h.raw_value())),
    }
}

/// A plain-text body → paragraphs (blank-line separated, line breaks kept; `flowed`:
/// RFC 3676 soft breaks joined), `>` lines → quotes, bare links → links.
pub fn text_blocks(text: &str, flowed: bool) -> Vec<Block> {
    // (quote depth, paragraph text) in reading order.
    let mut paras: Vec<(usize, String)> = Vec::new();
    let mut cur: Option<(usize, String)> = None;
    let mut emit = |cur: &mut Option<(usize, String)>| {
        if let Some((d, t)) = cur.take() {
            let t = t.trim_end_matches(['\n', ' ']).to_string();
            if !t.trim().is_empty() {
                paras.push((d, t));
            }
        }
    };
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let mut depth = 0usize;
        let mut l = line;
        while let Some(r) = l.strip_prefix('>') {
            depth += 1;
            l = r.strip_prefix(' ').unwrap_or(r);
        }
        let depth = depth.min(8);
        if l.trim().is_empty() || cur.as_ref().is_some_and(|(d, _)| *d != depth) {
            emit(&mut cur);
            if l.trim().is_empty() {
                continue;
            }
        }
        let (_, buf) = cur.get_or_insert_with(|| (depth, String::new()));
        let soft = flowed && l.ends_with(' ') && l != "-- ";
        buf.push_str(if flowed { l } else { l.trim_end() });
        if !soft {
            buf.push('\n');
        }
    }
    emit(&mut cur);
    nest(&paras)
}

/// Paragraphs at quote depths → blocks, consecutive quoted ones in one quote.
fn nest(paras: &[(usize, String)]) -> Vec<Block> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < paras.len() {
        if paras[i].0 == 0 {
            out.push(Block::Paragraph { spans: linkify(&paras[i].1) });
            i += 1;
            continue;
        }
        let j = i + paras[i..].iter().take_while(|p| p.0 > 0).count();
        let inner: Vec<(usize, String)> = paras[i..j].iter().map(|(d, t)| (d - 1, t.clone())).collect();
        out.push(Block::Quote { blocks: nest(&inner) });
        i = j;
    }
    out
}

/// Spans with the bare `http://`, `https://` and `mailto:` addresses of `t` as links.
pub fn linkify(t: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut rest = t;
    loop {
        let lower = rest.to_ascii_lowercase();
        let at = ["https://", "http://", "mailto:"].iter().filter_map(|p| lower.find(p)).min();
        let Some(at) = at else {
            push_text(&mut spans, rest, Style::default(), None);
            break;
        };
        let end =
            rest[at..].find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"')).map_or(rest.len(), |e| at + e);
        let url = rest[at..end].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '\'']);
        let end = at + url.len();
        push_text(&mut spans, &rest[..at], Style::default(), None);
        let link = html::safe_link(url).filter(|u| u.len() > 8);
        push_text(&mut spans, url, Style::default(), link.as_deref());
        rest = &rest[end..];
        if url.is_empty() {
            // `mailto:` alone: step over it.
            push_text(&mut spans, &rest[..rest.len().min(1)], Style::default(), None);
            rest = rest.get(1..).unwrap_or("");
        }
    }
    spans
}

/// The blocks of a read message.
pub fn assemble(m: Mail, format: Format, caps: &Caps) -> RichDoc {
    let mut doc = RichDoc::new(format);
    let subject = m.subject.clone().unwrap_or_else(|| tr!("viewer-doc-mail-no-subject").to_string());
    doc.title = m.subject.clone();
    doc.blocks.push(Block::Heading { level: 1, spans: vec![Span { text: subject.clone(), ..Span::default() }] });
    for (label, value) in &m.lines {
        let mut spans = Vec::new();
        push_text(&mut spans, &format!("{label}: "), Style { bold: true, ..Style::default() }, None);
        spans.extend(linkify(value));
        doc.blocks.push(Block::Paragraph { spans });
    }
    doc.blocks.push(Block::Rule);
    let max = caps.max_entities.clamp(1, usize::MAX as u64) as usize;
    let mut body = m.body;
    let mut warnings = m.warnings;
    if body.len() > max {
        body.truncate(max);
        warnings.push(tr!("viewer-doc-warn-truncated").to_string());
    }
    if body.is_empty() {
        doc.blocks.push(Block::Paragraph {
            spans: vec![Span {
                text: tr!("viewer-doc-mail-no-body").to_string(),
                style: Style { italic: true, ..Style::default() },
                link: None,
            }],
        });
    }
    doc.blocks.extend(body);
    if !m.attachments.is_empty() {
        let n = m.attachments.len() as u64;
        doc.blocks.push(Block::Heading {
            level: 2,
            spans: vec![Span { text: tr!("viewer-doc-mail-attachments", count = n).to_string(), ..Span::default() }],
        });
        let cell = |t: &str, bold: bool| {
            vec![Block::Paragraph {
                spans: vec![Span { text: t.to_string(), style: Style { bold, ..Style::default() }, link: None }],
            }]
        };
        let mut rows = vec![vec![
            cell(tr!("viewer-doc-mail-att-name"), true),
            cell(tr!("viewer-doc-mail-att-type"), true),
            cell(tr!("viewer-doc-mail-att-size"), true),
        ]];
        for a in &m.attachments {
            rows.push(vec![
                cell(&a.name, false),
                cell(&a.mime, false),
                cell(&soyuz_core::size::format_size(a.size, soyuz_core::size::SizeStyle::Binary), false),
            ]);
        }
        doc.blocks.push(Block::Table { rows });
        if m.more_attachments {
            warnings.push(tr!("viewer-doc-mail-more-attachments", count = n).to_string());
        }
    }
    if m.pictures.skipped {
        warnings.push(tr!("viewer-doc-warn-pictures").to_string());
    }
    doc.images = m.pictures.images;
    // Facts: the summary first, then every header as written.
    doc.facts.push((tr!("viewer-doc-fact-subject").to_string(), subject));
    for (label, value) in &m.lines {
        doc.facts.push((label.clone(), value.clone()));
    }
    if !m.attachments.is_empty() {
        doc.facts.push((tr!("viewer-doc-fact-attachments").to_string(), m.attachments.len().to_string()));
    }
    // (The summary already holds these.)
    const SUMMARY: [&str; 7] = ["from", "to", "cc", "bcc", "reply-to", "date", "subject"];
    doc.facts.extend(m.headers.into_iter().filter(|(n, _)| !SUMMARY.contains(&n.to_ascii_lowercase().as_str())));
    warnings.dedup();
    doc.warnings = warnings;
    doc
}

#[cfg(test)]
mod tests;
