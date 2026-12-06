//! Mail / notebook HTML → [`Block`]s: a tolerant tokenizer (no DOM, no scripting, no
//! network), enough for the HTML bodies of mail and the `text/html` outputs of notebooks.
//!
//! * Scripts, styles, `<head>`, SVG, frames and forms are skipped whole.
//! * Pictures come only from the caller's `resolve` (`cid:` parts of the message,
//!   `data:` URIs); a remote `src` is never fetched: its alt text shows instead.
//! * Links keep http, https and mailto targets (they open only through the viewer's
//!   `[viewers] external_links` policy); other schemes are dropped.
//! * Layout tables (one column, `role="presentation"`, nested scaffolding) are read flat;
//!   tables that look like data stay tables. Nesting, block count and the open-tag
//!   stack are capped.

use std::borrow::Cow;

use super::super::{Block, MAX_TABLE_DEPTH, Span, Style, clean_text, default_bullet, push_text, trim_spans};
use crate::formats::{LoadCtl, LoadError};

/// Open inline tags followed (deeper ones are ignored).
const MAX_INLINE: usize = 128;
/// Nested lists followed.
const MAX_LISTS: usize = 12;
/// Nested quotes followed (deeper ones flow into the deepest).
const MAX_QUOTES: usize = 8;
/// Longest link target kept.
const MAX_LINK: usize = 2048;
/// Tags between cancellation checks.
const CHECK_EVERY: usize = 4096;

/// What an `<img>` became: `resolve(src, alt)` returns the picture's index in the
/// document, or `None` (remote, broken, over budget).
pub type Resolve<'r> = dyn FnMut(&str, &str) -> Option<usize> + 'r;

/// Convert `html` into blocks (at most `max_blocks`); `truncated` when blocks were dropped.
pub fn convert(
    html: &str,
    max_blocks: usize,
    ctl: &LoadCtl<'_>,
    resolve: &mut Resolve<'_>,
) -> Result<(Vec<Block>, bool), LoadError> {
    let mut c = Conv {
        frames: vec![Frame::Body(Vec::new())],
        spans: Vec::new(),
        inline: Vec::new(),
        heading: None,
        lists: Vec::new(),
        marker: None,
        pre: 0,
        pre_text: String::new(),
        left: max_blocks.max(1),
        truncated: false,
        quote_overflow: 0,
    };
    let b = html.as_bytes();
    let mut i = 0usize;
    let mut text_from = 0usize;
    let mut tags = 0usize;
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        let Some(tag) = parse_tag(html, i) else {
            i += 1;
            continue;
        };
        if text_from < i {
            c.text(&html[text_from..i]);
        }
        tags += 1;
        if tags.is_multiple_of(CHECK_EVERY) {
            ctl.check()?;
        }
        i = tag.end;
        match tag.kind {
            TagKind::Skip => {}
            TagKind::Close(name) => c.close(&name),
            TagKind::Open { name, attrs, self_closing } => {
                if let Some(raw) = skip_whole(&name) {
                    // Jump past the element's end (`None`: unclosed `<head>` and friends
                    // drop only the tag; unclosed scripts and styles run to the end).
                    match find_close(html, i, &name) {
                        Some(end) => i = end,
                        None if raw => i = b.len(),
                        None => {}
                    }
                } else {
                    c.open(&name, &attrs, self_closing, resolve);
                }
            }
        }
        text_from = i;
    }
    if text_from < b.len() {
        c.text(&html[text_from..]);
    }
    Ok(c.finish())
}

/// Elements skipped with their content: `Some(true)` for raw text (no tags inside).
fn skip_whole(name: &str) -> Option<bool> {
    match name {
        "script" | "style" | "title" | "textarea" => Some(true),
        "head" | "svg" | "math" | "template" | "object" | "iframe" | "noscript" | "select" | "audio" | "video"
        | "frameset" | "noframes" | "xml" | "o:p" => Some(false),
        _ => None,
    }
}

/// Position just past `</name …>` searching from `from` (ASCII case-insensitive).
fn find_close(html: &str, from: usize, name: &str) -> Option<usize> {
    let b = html.as_bytes();
    let n = name.as_bytes();
    let mut i = from;
    while i + 2 + n.len() <= b.len() {
        if b[i] == b'<'
            && b[i + 1] == b'/'
            && b[i + 2..i + 2 + n.len()].eq_ignore_ascii_case(n)
            && b.get(i + 2 + n.len()).is_none_or(|c| !c.is_ascii_alphanumeric())
        {
            return Some(b[i..].iter().position(|&c| c == b'>').map_or(b.len(), |p| i + p + 1));
        }
        i += 1;
    }
    None
}

enum TagKind {
    Open {
        name: String,
        attrs: Vec<(String, String)>,
        self_closing: bool,
    },
    Close(String),
    /// A comment, doctype or processing instruction.
    Skip,
}

struct Tag {
    kind: TagKind,
    /// Byte position just past the tag.
    end: usize,
}

/// Attributes kept per tag.
const MAX_ATTRS: usize = 32;

/// The tag starting at `at` (`b[at] == b'<'`); `None`: a literal `<`.
fn parse_tag(html: &str, at: usize) -> Option<Tag> {
    let b = html.as_bytes();
    let rest = &b[at + 1..];
    let past = |from: usize, pat: &[u8]| -> usize {
        b[from.min(b.len())..].windows(pat.len()).position(|w| w == pat).map_or(b.len(), |p| from + p + pat.len())
    };
    if rest.starts_with(b"!--") {
        return Some(Tag { kind: TagKind::Skip, end: past(at + 4, b"-->") });
    }
    if rest.first().is_some_and(|c| *c == b'!' || *c == b'?') {
        return Some(Tag { kind: TagKind::Skip, end: past(at + 1, b">") });
    }
    let (close, name_at) = if rest.first() == Some(&b'/') { (true, at + 2) } else { (false, at + 1) };
    if !b.get(name_at).is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    let mut j = name_at;
    while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b':' || b[j] == b'-') {
        j += 1;
    }
    let name = html[name_at..j].to_ascii_lowercase();
    if close {
        return Some(Tag { kind: TagKind::Close(name), end: past(j, b">") });
    }
    let mut attrs = Vec::new();
    let mut self_closing = false;
    loop {
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        match b.get(j) {
            None => break,
            Some(b'>') => {
                j += 1;
                break;
            }
            Some(b'/') => {
                self_closing = b.get(j + 1) == Some(&b'>');
                j += 1;
                continue;
            }
            _ => {}
        }
        let n0 = j;
        while j < b.len() && !b[j].is_ascii_whitespace() && !matches!(b[j], b'=' | b'>' | b'/') {
            j += 1;
        }
        if j == n0 {
            // A stray quote or `=`: step over it.
            j += 1;
            continue;
        }
        let an = html[n0..j].to_ascii_lowercase();
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        let mut val = String::new();
        if b.get(j) == Some(&b'=') {
            j += 1;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            match b.get(j) {
                Some(&q @ (b'"' | b'\'')) => {
                    let v0 = j + 1;
                    let v1 = b[v0..].iter().position(|&c| c == q).map_or(b.len(), |p| v0 + p);
                    val = html[v0..v1].to_string();
                    j = (v1 + 1).min(b.len());
                }
                _ => {
                    let v0 = j;
                    while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'>' {
                        j += 1;
                    }
                    val = html[v0..j].to_string();
                }
            }
        }
        if attrs.len() < MAX_ATTRS {
            attrs.push((an, val));
        }
    }
    Some(Tag { kind: TagKind::Open { name, attrs, self_closing }, end: j.min(b.len()) })
}

fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
}

/// `&amp;`, `&#233;`, `&#xE9;` and the common named references.
pub fn decode_entities(s: &str) -> Cow<'_, str> {
    if !s.contains('&') {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        let tail = &rest[p + 1..];
        let end = tail.char_indices().take(12).find(|(_, c)| *c == ';').map(|(i, _)| i);
        let decoded = end.and_then(|e| {
            let name = &tail[..e];
            let ch = if let Some(num) = name.strip_prefix('#') {
                let v = if let Some(h) = num.strip_prefix(['x', 'X']) {
                    u32::from_str_radix(h, 16).ok()
                } else {
                    num.parse::<u32>().ok()
                };
                v.filter(|v| *v != 0).and_then(char::from_u32).map(|c| c.to_string())
            } else {
                named_entity(name).map(str::to_string)
            };
            ch.map(|c| (c, e + 1))
        });
        match decoded {
            Some((c, used)) => {
                out.push_str(&c);
                rest = &tail[used..];
            }
            None => {
                out.push('&');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

fn named_entity(n: &str) -> Option<&'static str> {
    Some(match n {
        "amp" | "AMP" => "&",
        "lt" | "LT" => "<",
        "gt" | "GT" => ">",
        "quot" | "QUOT" => "\"",
        "apos" => "'",
        "nbsp" => "\u{a0}",
        "ensp" | "emsp" | "thinsp" => " ",
        "zwnj" | "zwj" | "shy" | "lrm" | "rlm" => "",
        "copy" => "©",
        "reg" => "®",
        "trade" => "™",
        "hellip" => "…",
        "mdash" => "—",
        "ndash" => "–",
        "lsquo" => "‘",
        "rsquo" => "’",
        "sbquo" => "‚",
        "ldquo" => "“",
        "rdquo" => "”",
        "bdquo" => "„",
        "laquo" => "«",
        "raquo" => "»",
        "bull" => "•",
        "middot" => "·",
        "euro" => "€",
        "pound" => "£",
        "yen" => "¥",
        "cent" => "¢",
        "deg" => "°",
        "times" => "×",
        "divide" => "÷",
        "plusmn" => "±",
        "sect" => "§",
        "para" => "¶",
        "larr" => "←",
        "rarr" => "→",
        "uarr" => "↑",
        "darr" => "↓",
        "check" => "✓",
        _ => return None,
    })
}

/// Link targets kept: http, https, mailto.
pub fn safe_link(href: &str) -> Option<String> {
    let h = decode_entities(href.trim());
    let h = h.trim();
    let lower = h.get(..8).unwrap_or(h).to_ascii_lowercase();
    let ok = lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:");
    (ok && h.len() <= MAX_LINK && !h.chars().any(char::is_control)).then(|| h.to_string())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Inl {
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
    Sup,
    Sub,
    Link,
}

enum Frame {
    Body(Vec<Block>),
    Quote(Vec<Block>),
    Table(Table),
}

#[derive(Default)]
struct Table {
    rows: Vec<Vec<Vec<Block>>>,
    row: Option<Vec<Vec<Block>>>,
    cell: Option<Vec<Block>>,
    /// `border` above 0 or header cells: a data table.
    data: bool,
    /// `role="presentation"`, or past the nesting cap: always read flat.
    flat: bool,
    /// A table closed inside this one (layout scaffolding).
    nested: bool,
}

impl Table {
    fn end_cell(&mut self) {
        if let Some(c) = self.cell.take() {
            self.row.get_or_insert_with(Vec::new).push(c);
        }
    }

    fn end_row(&mut self) {
        self.end_cell();
        if let Some(r) = self.row.take()
            && !r.is_empty()
        {
            self.rows.push(r);
        }
    }

    fn cell_mut(&mut self) -> &mut Vec<Block> {
        self.cell.get_or_insert_with(Vec::new)
    }

    /// Kept as a table (else its cells flow in reading order).
    fn real(&self) -> bool {
        let cols = self.rows.iter().map(Vec::len).max().unwrap_or(0);
        !self.flat && cols >= 2 && (self.data || (!self.nested && self.rows.len() >= 2))
    }
}

struct Conv {
    frames: Vec<Frame>,
    spans: Vec<Span>,
    inline: Vec<(String, Inl, Option<String>)>,
    heading: Option<u8>,
    /// Open lists: (ordered, next number).
    lists: Vec<(bool, u32)>,
    /// The marker of the list item being read.
    marker: Option<(u8, String)>,
    pre: usize,
    pre_text: String,
    left: usize,
    truncated: bool,
    quote_overflow: usize,
}

impl Conv {
    fn style(&self) -> (Style, Option<String>) {
        let mut st = Style::default();
        let mut link = None;
        for (_, k, l) in &self.inline {
            match k {
                Inl::Bold => st.bold = true,
                Inl::Italic => st.italic = true,
                Inl::Underline => st.underline = true,
                Inl::Strike => st.strike = true,
                Inl::Code => st.code = true,
                Inl::Sup => st.superscript = true,
                Inl::Sub => st.subscript = true,
                Inl::Link => link = l.clone(),
            }
        }
        if self.heading.is_some() {
            st.bold = false;
        }
        (st, link)
    }

    fn text(&mut self, raw: &str) {
        let t = decode_entities(raw);
        if self.pre > 0 {
            self.pre_text.push_str(&t);
            return;
        }
        let mut buf = String::with_capacity(t.len());
        let mut space = self.spans.last().is_none_or(|s| s.text.ends_with([' ', '\n']));
        for ch in t.chars() {
            if ch.is_whitespace() && ch != '\u{a0}' {
                if !space {
                    buf.push(' ');
                    space = true;
                }
            } else {
                buf.push(ch);
                space = false;
            }
        }
        if buf.is_empty() {
            return;
        }
        let (st, link) = self.style();
        push_text(&mut self.spans, &buf, st, link.as_deref());
    }

    /// The blocks of the innermost body, quote or table cell (layout tables are
    /// transparent only once closed: until then their cells collect blocks).
    fn container(&mut self) -> &mut Vec<Block> {
        match self.frames.last_mut() {
            Some(Frame::Body(b) | Frame::Quote(b)) => b,
            Some(Frame::Table(t)) => t.cell_mut(),
            None => unreachable!("the body frame is never popped"),
        }
    }

    fn push(&mut self, b: Block) {
        if self.left == 0 {
            self.truncated = true;
            return;
        }
        self.left -= 1;
        self.container().push(b);
    }

    /// End the paragraph being read.
    fn flush(&mut self) {
        let mut spans = std::mem::take(&mut self.spans);
        trim_spans(&mut spans);
        if spans.is_empty() {
            return;
        }
        let b = if let Some(level) = self.heading {
            Block::Heading { level, spans }
        } else if let Some((depth, marker)) = self.marker.take() {
            Block::ListItem { depth, marker, spans }
        } else {
            Block::Paragraph { spans }
        };
        self.push(b);
    }

    fn real_tables(&self) -> usize {
        self.frames.iter().filter(|f| matches!(f, Frame::Table(t) if !t.flat)).count()
    }

    /// Pop frames until `len` remain, folding each into its parent.
    fn close_to(&mut self, len: usize) {
        while self.frames.len() > len.max(1) {
            let Some(f) = self.frames.pop() else { break };
            match f {
                Frame::Body(_) => unreachable!("only the first frame is a body"),
                Frame::Quote(v) => {
                    if !v.is_empty() {
                        // The quote's blocks were already counted.
                        self.container().push(Block::Quote { blocks: v });
                    }
                }
                Frame::Table(mut t) => {
                    t.end_row();
                    if let Some(Frame::Table(parent)) = self.frames.last_mut() {
                        parent.nested = true;
                    }
                    if t.real() {
                        self.container().push(Block::Table { rows: t.rows });
                    } else {
                        let flat: Vec<Block> = t.rows.into_iter().flatten().flatten().collect();
                        self.container().extend(flat);
                    }
                }
            }
        }
    }

    fn innermost_table(&self) -> Option<usize> {
        self.frames.iter().rposition(|f| matches!(f, Frame::Table(_)))
    }

    fn open(&mut self, name: &str, attrs: &[(String, String)], self_closing: bool, resolve: &mut Resolve<'_>) {
        match name {
            "br" => {
                if self.pre > 0 {
                    self.pre_text.push('\n');
                } else {
                    let (st, link) = self.style();
                    push_text(&mut self.spans, "\n", st, link.as_deref());
                }
            }
            "p" | "div" | "section" | "article" | "header" | "footer" | "center" | "address" | "figure"
            | "figcaption" | "main" | "nav" | "aside" | "form" | "fieldset" | "details" | "summary" | "caption"
            | "dl" | "dt" | "dd" | "tbody" | "thead" | "tfoot" | "body" | "html" | "legend" => self.flush(),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush();
                let n = name.as_bytes()[1] - b'0';
                if !self_closing {
                    self.heading = Some((n + 1).min(6));
                }
            }
            "ul" | "ol" | "menu" => {
                self.flush();
                if self_closing {
                    return;
                }
                let start = attr(attrs, "start").and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(1);
                if self.lists.len() < MAX_LISTS {
                    self.lists.push((name == "ol", start.min(1_000_000)));
                }
            }
            "li" => {
                self.flush();
                let depth = self.lists.len().saturating_sub(1) as u8;
                let marker = match self.lists.last_mut() {
                    Some((true, n)) => {
                        let m = format!("{n}.");
                        *n = n.saturating_add(1);
                        m
                    }
                    _ => default_bullet(depth).to_string(),
                };
                self.marker = Some((depth, marker));
            }
            "blockquote" => {
                self.flush();
                if self_closing {
                    return;
                }
                let quotes = self.frames.iter().filter(|f| matches!(f, Frame::Quote(_))).count();
                if quotes < MAX_QUOTES {
                    self.frames.push(Frame::Quote(Vec::new()));
                } else {
                    self.quote_overflow += 1;
                }
            }
            "pre" | "xmp" | "listing" | "plaintext" => {
                self.flush();
                if !self_closing {
                    self.pre += 1;
                }
            }
            "hr" => {
                self.flush();
                self.push(Block::Rule);
            }
            "table" => {
                self.flush();
                if self_closing {
                    return;
                }
                let border = attr(attrs, "border").is_some_and(|b| b.trim().parse::<u32>().map_or(true, |v| v > 0));
                let presentation = attr(attrs, "role").is_some_and(|r| r.eq_ignore_ascii_case("presentation"));
                let flat = presentation || self.real_tables() >= MAX_TABLE_DEPTH;
                self.frames.push(Frame::Table(Table { data: border, flat, ..Table::default() }));
            }
            "tr" => {
                self.flush();
                if let Some(at) = self.innermost_table() {
                    self.close_to(at + 1);
                    if let Some(Frame::Table(t)) = self.frames.last_mut() {
                        t.end_row();
                        t.row = Some(Vec::new());
                    }
                }
            }
            "td" | "th" => {
                self.flush();
                if let Some(at) = self.innermost_table() {
                    self.close_to(at + 1);
                    if let Some(Frame::Table(t)) = self.frames.last_mut() {
                        t.end_cell();
                        t.cell = Some(Vec::new());
                        t.data |= name == "th";
                    }
                }
            }
            "img" => {
                let src = attr(attrs, "src").unwrap_or("").trim();
                let alt = clean_text(&decode_entities(attr(attrs, "alt").unwrap_or(""))).trim().to_string();
                if let Some(index) = (!src.is_empty()).then(|| resolve(src, &alt)).flatten() {
                    self.flush();
                    self.push(Block::Image { index, alt });
                } else if !alt.is_empty() {
                    let (mut st, link) = self.style();
                    st.italic = true;
                    let alt: String = alt.chars().take(200).collect();
                    push_text(&mut self.spans, &format!("[{alt}]"), st, link.as_deref());
                }
            }
            _ => {
                let kind = match name {
                    "b" | "strong" => Inl::Bold,
                    "i" | "em" | "cite" | "var" | "dfn" => Inl::Italic,
                    "u" | "ins" => Inl::Underline,
                    "s" | "strike" | "del" => Inl::Strike,
                    "code" | "tt" | "kbd" | "samp" => Inl::Code,
                    "sup" => Inl::Sup,
                    "sub" => Inl::Sub,
                    "a" => Inl::Link,
                    _ => return,
                };
                if self_closing || self.inline.len() >= MAX_INLINE {
                    return;
                }
                let link = if kind == Inl::Link { attr(attrs, "href").and_then(safe_link) } else { None };
                self.inline.push((name.to_string(), kind, link));
            }
        }
    }

    fn close(&mut self, name: &str) {
        match name {
            "p" | "div" | "section" | "article" | "header" | "footer" | "center" | "address" | "figure"
            | "figcaption" | "main" | "nav" | "aside" | "form" | "fieldset" | "details" | "summary" | "caption"
            | "dl" | "dt" | "dd" | "tbody" | "thead" | "tfoot" | "body" | "html" | "legend" => self.flush(),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush();
                self.heading = None;
            }
            "ul" | "ol" | "menu" => {
                self.flush();
                self.marker = None;
                self.lists.pop();
            }
            "li" => {
                self.flush();
                self.marker = None;
            }
            "blockquote" => {
                self.flush();
                if self.quote_overflow > 0 {
                    self.quote_overflow -= 1;
                } else if let Some(at) = self.frames.iter().rposition(|f| matches!(f, Frame::Quote(_))) {
                    self.close_to(at);
                }
            }
            "pre" | "xmp" | "listing" | "plaintext" => {
                if self.pre > 0 {
                    self.pre -= 1;
                    if self.pre == 0 {
                        let t = std::mem::take(&mut self.pre_text);
                        let t = clean_text(t.trim_start_matches(['\n', '\r']).trim_end()).into_owned();
                        if !t.is_empty() {
                            self.push(Block::Code { text: t });
                        }
                    }
                }
            }
            "table" => {
                self.flush();
                if let Some(at) = self.innermost_table() {
                    self.close_to(at);
                }
            }
            "tr" => {
                self.flush();
                if let Some(at) = self.innermost_table() {
                    self.close_to(at + 1);
                    if let Some(Frame::Table(t)) = self.frames.last_mut() {
                        t.end_row();
                    }
                }
            }
            "td" | "th" => {
                self.flush();
                if let Some(at) = self.innermost_table() {
                    self.close_to(at + 1);
                    if let Some(Frame::Table(t)) = self.frames.last_mut() {
                        t.end_cell();
                    }
                }
            }
            _ => {
                if let Some(at) = self.inline.iter().rposition(|(n, _, _)| n == name) {
                    self.inline.truncate(at);
                }
            }
        }
    }

    fn finish(mut self) -> (Vec<Block>, bool) {
        if self.pre > 0 {
            self.pre = 1;
            self.close("pre");
        }
        self.flush();
        self.close_to(1);
        let truncated = self.truncated;
        match self.frames.pop() {
            Some(Frame::Body(b)) => (b, truncated),
            _ => (Vec::new(), truncated),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::richdoc::spans_text;

    fn conv(h: &str) -> Vec<Block> {
        let mut n = 0;
        convert(h, 10_000, &LoadCtl::default(), &mut |src: &str, _alt: &str| {
            src.starts_with("cid:").then(|| {
                n += 1;
                n - 1
            })
        })
        .unwrap()
        .0
    }

    fn para(b: &Block) -> String {
        match b {
            Block::Paragraph { spans } | Block::Heading { spans, .. } | Block::ListItem { spans, .. } => {
                spans_text(spans)
            }
            other => panic!("not a paragraph: {other:?}"),
        }
    }

    #[test]
    fn paragraphs_styles_links_and_entities() {
        let b = conv(
            "<html><head><title>T</title><style>p{color:red}</style></head><body>\
             <p>Hello <b>bold</b> &amp; <a href='https://x.test/?a=1&amp;b=2'>link</a>\
             <a href=\"javascript:alert(1)\">js</a></p><script>evil()</script>\
             <div>two&nbsp;words<br>next&#x21;</div><!-- c --><h1>Head</h1></body></html>",
        );
        assert_eq!(b.len(), 3, "{b:?}");
        let Block::Paragraph { spans } = &b[0] else { panic!() };
        assert_eq!(spans_text(spans), "Hello bold & linkjs");
        assert!(spans.iter().any(|s| s.text == "bold" && s.style.bold));
        assert_eq!(spans.iter().find(|s| s.text == "link").unwrap().link.as_deref(), Some("https://x.test/?a=1&b=2"));
        assert!(spans.iter().find(|s| s.text == "js").unwrap().link.is_none());
        assert_eq!(para(&b[1]), "two\u{a0}words\nnext!");
        assert!(matches!(&b[2], Block::Heading { level: 2, .. }));
    }

    #[test]
    fn lists_quotes_pre_tables_and_images() {
        let b = conv(
            "<ol start=3><li>a</li><li>b<ul><li>c</li></ul></li></ol>\
             <blockquote><p>quoted</p><blockquote>deeper</blockquote></blockquote>\
             <pre>  x = 1\n  y = 2\n</pre>\
             <table role=presentation><tr><td>layout</td></tr></table>\
             <table><tr><th>K</th><th>V</th></tr><tr><td>a</td><td>1</td></tr></table>\
             <img src='cid:pic1' alt='inline'><img src='https://track.test/p.gif' alt='Logo'><img src='http://x/1.gif'>",
        );
        assert!(matches!(&b[0], Block::ListItem { marker, depth: 0, .. } if marker == "3."));
        assert!(matches!(&b[1], Block::ListItem { marker, .. } if marker == "4."));
        assert!(matches!(&b[2], Block::ListItem { depth: 1, .. }));
        let Block::Quote { blocks } = &b[3] else { panic!("{:?}", b[3]) };
        assert_eq!(para(&blocks[0]), "quoted");
        assert!(matches!(&blocks[1], Block::Quote { .. }));
        assert_eq!(b[4], Block::Code { text: "  x = 1\n  y = 2".into() });
        assert_eq!(para(&b[5]), "layout");
        let Block::Table { rows } = &b[6] else { panic!("{:?}", b[6]) };
        assert_eq!(rows.len(), 2);
        assert_eq!(b[7], Block::Image { index: 0, alt: "inline".into() });
        assert_eq!(para(&b[8]), "[Logo]");
        assert_eq!(b.len(), 9);
    }

    #[test]
    fn hostile_markup_stays_bounded() {
        let deep = "<blockquote><table><tr><td><b>".repeat(500) + "x";
        let b = conv(&deep);
        assert!(!b.is_empty());
        let (b, trunc) =
            convert(&"<p>x</p>".repeat(100), 10, &LoadCtl::default(), &mut |_: &str, _: &str| None).unwrap();
        assert!(trunc && b.len() == 10);
        for junk in ["<", "<a", "<a href='", "</", "<!--", "<p <<>>", "&#xFFFFFFFF;&#0;&", "<script>", "<head>x"] {
            let _ = conv(junk);
        }
        assert_eq!(para(&conv("<head>x")[0]), "x", "an unclosed head drops only the tag");
    }
}
