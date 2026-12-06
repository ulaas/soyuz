//! ODT (OpenDocument text) → [`RichDoc`].
//!
//! Reads the styles of `styles.xml` and the automatic styles of `content.xml` (text
//! properties, heading levels, quote / code paragraph styles, list styles with their
//! number formats and bullets), then `office:text`: headings, paragraphs, spans, links,
//! nested lists, tables, frames with pictures, footnotes / endnotes. Parts are size-capped
//! and the event stream is bounded like DOCX.

use std::collections::HashMap;
use std::io::Cursor;

use super::docx::{ParaKind, event_cap, heading_from_name, para_kind_from_name, part_cap};
use super::{
    Block, Flow, Note, Pictures, RichDoc, Span, Style, bullet_glyph, default_bullet, hex_color, is_mono_font, letters,
    push_text, roman, trim_spans,
};
use crate::formats::{Caps, Format, LoadCtl, LoadError};
use crate::services::preview_office::Container;
use crate::services::preview_xml::{self, X};

const CHECK_EVERY: usize = 4096;

/// Text properties of a style (each `None` when unset).
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Props {
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    strike: Option<bool>,
    vert: Option<Option<bool>>,
    color: Option<[u8; 3]>,
    mono: Option<bool>,
}

impl Props {
    pub(super) fn over(self, b: Props) -> Props {
        Props {
            bold: self.bold.or(b.bold),
            italic: self.italic.or(b.italic),
            underline: self.underline.or(b.underline),
            strike: self.strike.or(b.strike),
            vert: self.vert.or(b.vert),
            color: self.color.or(b.color),
            mono: self.mono.or(b.mono),
        }
    }

    pub(super) fn style(self) -> Style {
        Style {
            bold: self.bold.unwrap_or(false),
            italic: self.italic.unwrap_or(false),
            underline: self.underline.unwrap_or(false),
            strike: self.strike.unwrap_or(false),
            code: self.mono.unwrap_or(false),
            superscript: self.vert == Some(Some(true)),
            subscript: self.vert == Some(Some(false)),
            color: self.color,
        }
    }

    fn read(e: &X, fonts: &HashMap<String, bool>) -> Props {
        let mut p = Props::default();
        if let Some(w) = e.attr("font-weight") {
            p.bold = Some(w == "bold" || w.parse::<u32>().is_ok_and(|n| n >= 600));
        }
        if let Some(s) = e.attr("font-style") {
            p.italic = Some(s == "italic" || s == "oblique");
        }
        if let Some(u) = e.attr("text-underline-style") {
            p.underline = Some(u != "none");
        }
        if let Some(u) = e.attr("text-line-through-style") {
            p.strike = Some(u != "none");
        }
        if let Some(pos) = e.attr("text-position") {
            let first = pos.split_whitespace().next().unwrap_or("");
            p.vert = Some(if first == "super" || first.trim_end_matches('%').parse::<f32>().is_ok_and(|v| v > 0.0) {
                Some(true)
            } else if first == "sub" || first.trim_end_matches('%').parse::<f32>().is_ok_and(|v| v < 0.0) {
                Some(false)
            } else {
                None
            });
        }
        if let Some(c) = e.attr("color").and_then(hex_color) {
            p.color = Some(c);
        }
        if let Some(f) = e.attr("font-name") {
            p.mono = Some(fonts.get(f).copied().unwrap_or_else(|| is_mono_font(f)));
        } else if let Some(f) = e.attr("font-family") {
            p.mono = Some(is_mono_font(f));
        }
        p
    }
}

#[derive(Clone, Debug, Default)]
struct StyleDef {
    parent: Option<String>,
    heading: Option<u8>,
    kind: ParaKind,
    props: Props,
}

/// One level of a list style.
#[derive(Clone, Debug)]
enum ListLevel {
    Number { fmt: String, prefix: String, suffix: String, start: u32, display: u8 },
    Bullet(String),
}

#[derive(Default)]
pub(super) struct Styles {
    map: HashMap<String, StyleDef>,
    lists: HashMap<String, HashMap<u8, ListLevel>>,
    fonts: HashMap<String, bool>,
}

impl Styles {
    pub(super) fn read(&mut self, ev: &[X]) {
        let mut cur: Option<(String, StyleDef)> = None;
        let mut list: Option<(String, HashMap<u8, ListLevel>)> = None;
        for e in ev {
            match e {
                X::Start { name, empty, .. } => match name.as_str() {
                    "font-face" => {
                        if let (Some(n), Some(f)) = (e.attr("name"), e.attr("font-family")) {
                            let pitch_fixed = e.attr("font-pitch") == Some("fixed");
                            self.fonts.insert(n.to_string(), pitch_fixed || is_mono_font(f));
                        }
                    }
                    "style" | "default-style" => {
                        let Some(n) = e.attr("name") else {
                            cur = None;
                            continue;
                        };
                        let mut d =
                            StyleDef { parent: e.attr("parent-style-name").map(str::to_string), ..Default::default() };
                        let shown = e.attr("display-name").unwrap_or(n);
                        d.heading = heading_from_name(shown).or_else(|| heading_from_name(&n.replace("_20_", " ")));
                        if let Some(l) = e.attr("default-outline-level").and_then(|l| l.parse::<u8>().ok())
                            && l > 0
                        {
                            d.heading = Some(l.min(6));
                        }
                        d.kind = para_kind_from_name(&shown.replace("_20_", " "));
                        if *empty {
                            self.map.insert(n.to_string(), d);
                        } else {
                            cur = Some((n.to_string(), d));
                        }
                    }
                    "text-properties" => {
                        if let Some((_, d)) = cur.as_mut() {
                            d.props = Props::read(e, &self.fonts).over(d.props);
                        }
                    }
                    "list-style" if !empty => list = e.attr("name").map(|n| (n.to_string(), HashMap::new())),
                    "list-level-style-number" | "list-level-style-bullet" | "list-level-style-image" => {
                        let Some((_, levels)) = list.as_mut() else { continue };
                        let Some(l) =
                            e.attr("level").and_then(|l| l.parse::<u8>().ok()).filter(|l| (1..=10).contains(l))
                        else {
                            continue;
                        };
                        let lvl = if name == "list-level-style-number" {
                            ListLevel::Number {
                                fmt: e.attr("num-format").unwrap_or("").to_string(),
                                prefix: e.attr("num-prefix").unwrap_or("").chars().take(8).collect(),
                                suffix: e.attr("num-suffix").unwrap_or("").chars().take(8).collect(),
                                start: e.attr("start-value").and_then(|v| v.parse().ok()).unwrap_or(1),
                                display: e
                                    .attr("display-levels")
                                    .and_then(|v| v.parse().ok())
                                    .unwrap_or(1)
                                    .clamp(1, 10),
                            }
                        } else {
                            ListLevel::Bullet(e.attr("bullet-char").unwrap_or("").to_string())
                        };
                        levels.insert(l - 1, lvl);
                    }
                    _ => {}
                },
                X::End { name } => match name.as_str() {
                    "style" | "default-style" => {
                        if let Some((n, d)) = cur.take() {
                            self.map.insert(n, d);
                        }
                    }
                    "list-style" => {
                        if let Some((n, l)) = list.take() {
                            self.lists.insert(n, l);
                        }
                    }
                    _ => {}
                },
                X::Text(_) => {}
            }
        }
    }

    fn chain(&self, name: &str) -> Vec<&StyleDef> {
        let mut out = Vec::new();
        let mut cur = Some(name);
        while let Some(n) = cur {
            let Some(d) = self.map.get(n) else { break };
            out.push(d);
            if out.len() >= 12 {
                break;
            }
            cur = d.parent.as_deref();
        }
        out
    }

    pub(super) fn props(&self, name: Option<&str>) -> Props {
        let Some(n) = name else { return Props::default() };
        self.chain(n).into_iter().fold(Props::default(), |a, d| a.over(d.props))
    }

    fn heading(&self, name: &str) -> Option<u8> {
        self.chain(name).into_iter().find_map(|d| d.heading)
    }

    fn kind(&self, name: &str) -> ParaKind {
        self.chain(name).into_iter().map(|d| d.kind).find(|k| *k != ParaKind::Body).unwrap_or_default()
    }
}

fn format_number(v: u32, fmt: &str) -> String {
    match fmt {
        "a" => letters(v),
        "A" => letters(v).to_uppercase(),
        "i" => roman(v),
        "I" => roman(v).to_uppercase(),
        "" => String::new(),
        _ => v.to_string(),
    }
}

/// An open `text:list`.
struct List {
    style: Option<String>,
}

#[derive(Default)]
struct Para {
    heading: Option<u8>,
    style: Option<String>,
    spans: Vec<Span>,
    images: Vec<(usize, String)>,
}

/// A note body being read: its label, the outer flow, paragraph and link
/// stack to restore when the note ends.
type NoteFlow = (String, Flow, Option<Para>, Vec<Option<String>>);

/// A frame being read: its picture path and description.
#[derive(Default)]
struct Frame {
    href: Option<String>,
    alt: String,
    in_alt: bool,
}

pub fn load(data: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<RichDoc, LoadError> {
    let mut c = Container::new(Cursor::new(data), part_cap(caps)).map_err(LoadError::Malformed)?;
    let max_ev = event_cap(caps);
    let mut styles = Styles::default();
    if let Some(xml) = c.text("styles.xml") {
        styles.read(&preview_xml::events(&xml, max_ev.min(2_000_000)));
    }
    let xml = c
        .text("content.xml")
        .ok_or_else(|| LoadError::Malformed(tr!("services-office-no-body", part = "content.xml").to_string()))?;
    ctl.check()?;
    let ev = preview_xml::events(&xml, max_ev);
    drop(xml);
    styles.read(&ev);
    let mut doc = RichDoc::new(Format::Odt);
    if ev.len() >= max_ev {
        doc.warnings.push(tr!("viewer-doc-warn-truncated").to_string());
    }
    let mut pics = Pictures::new();
    let mut flow = Flow::new(caps);
    let mut para: Option<Para> = None;
    let mut outer: Vec<Para> = Vec::new();
    let mut spans: Vec<Option<String>> = Vec::new();
    let mut links: Vec<Option<String>> = Vec::new();
    let mut lists: Vec<List> = Vec::new();
    let mut counters = [0u32; 10];
    let mut item_pending = false;
    let mut in_body = false;
    let mut skip = 0usize;
    let mut frame: Option<Frame> = None;
    let mut citation: Option<String> = None;
    let mut note_flows: Vec<NoteFlow> = Vec::new();
    let mut notes: Vec<Note> = Vec::new();

    let text_style = |styles: &Styles, para: &Option<Para>, spans: &[Option<String>]| -> Style {
        let mut p = styles.props(para.as_ref().and_then(|p| p.style.as_deref()));
        for s in spans {
            p = styles.props(s.as_deref()).over(p);
        }
        p.style()
    };

    for (n, e) in ev.iter().enumerate() {
        if n % CHECK_EVERY == 0 {
            ctl.check()?;
        }
        if skip > 0 {
            match e {
                X::Start { empty: false, .. } => skip += 1,
                X::End { .. } => skip -= 1,
                _ => {}
            }
            continue;
        }
        match e {
            X::Start { name, empty, .. } => {
                let empty = *empty;
                let name = name.as_str();
                if !in_body {
                    if name == "text" && !empty {
                        in_body = true;
                    }
                    continue;
                }
                match name {
                    "annotation" | "tracked-changes" | "sequence-decls" | "variable-decls" | "user-field-decls"
                    | "forms"
                        if !empty =>
                    {
                        skip = 1
                    }
                    n if n.ends_with("-source") && !empty => skip = 1,
                    "h" | "p" if !empty => {
                        if let Some(p) = para.take() {
                            outer.push(p);
                        }
                        let style = e.attr("style-name").map(str::to_string);
                        let heading = if name == "h" {
                            Some(e.attr("outline-level").and_then(|l| l.parse::<u8>().ok()).unwrap_or(1).clamp(1, 6))
                        } else {
                            style.as_deref().and_then(|s| styles.heading(s))
                        };
                        para = Some(Para { heading, style, ..Para::default() });
                        spans.clear();
                    }
                    "list" if !empty => {
                        let style = e
                            .attr("style-name")
                            .map(str::to_string)
                            .or_else(|| lists.last().and_then(|l| l.style.clone()));
                        let cont = e.attr("continue-numbering") == Some("true") || e.attr("continue-list").is_some();
                        let d = lists.len().min(9);
                        if !cont {
                            counters[d] = 0;
                            if d == 0 {
                                counters = [0; 10];
                            }
                        }
                        lists.push(List { style });
                    }
                    "list-item" if !empty => {
                        let d = lists.len().saturating_sub(1).min(9);
                        counters[d] = counters[d].saturating_add(1);
                        for c in counters.iter_mut().skip(d + 1) {
                            *c = 0;
                        }
                        item_pending = true;
                    }
                    "list-header" if !empty => item_pending = false,
                    "span" if !empty => spans.push(e.attr("style-name").map(str::to_string)),
                    "a" if !empty => links
                        .push(e.attr("href").filter(|h| !h.starts_with('#')).map(|h| h.chars().take(2048).collect())),
                    "s" => {
                        let n = e.attr("c").and_then(|c| c.parse::<usize>().ok()).unwrap_or(1).min(64);
                        let st = text_style(&styles, &para, &spans);
                        let link = links.iter().rev().flatten().next().cloned();
                        if let Some(p) = para.as_mut() {
                            push_text(&mut p.spans, &" ".repeat(n), st, link.as_deref());
                        }
                    }
                    "tab" | "line-break" => {
                        let st = text_style(&styles, &para, &spans);
                        if let Some(p) = para.as_mut() {
                            push_text(&mut p.spans, if name == "tab" { "\t" } else { "\n" }, st, None);
                        }
                    }
                    "table" if !empty => flow.open_table(),
                    "table-row" if !empty => flow.open_row(),
                    "table-cell" | "covered-table-cell" => {
                        flow.open_cell();
                        if empty {
                            flow.close_cell();
                        }
                    }
                    "frame" if !empty => {
                        frame = Some(Frame { alt: e.attr("name").unwrap_or("").to_string(), ..Frame::default() })
                    }
                    "image" => {
                        if let (Some(f), Some(h)) = (frame.as_mut(), e.attr("href"))
                            && f.href.is_none()
                        {
                            f.href = Some(h.to_string());
                        }
                    }
                    "title" | "desc" if !empty => {
                        if let Some(f) = frame.as_mut() {
                            f.alt.clear();
                            f.in_alt = true;
                        }
                    }
                    "note-citation" if !empty => citation = Some(String::new()),
                    "note-body" if !empty => {
                        let label = citation.take().unwrap_or_default().trim().chars().take(12).collect::<String>();
                        let label =
                            if label.is_empty() { (notes.len() + note_flows.len() + 1).to_string() } else { label };
                        let st = Style { superscript: true, ..text_style(&styles, &para, &spans) };
                        if let Some(p) = para.as_mut() {
                            push_text(&mut p.spans, &label, st, None);
                        }
                        let body = std::mem::replace(&mut flow, Flow::new(caps));
                        note_flows.push((label, body, para.take(), std::mem::take(&mut spans)));
                    }
                    _ => {}
                }
            }
            X::End { name } => {
                if !in_body {
                    continue;
                }
                match name.as_str() {
                    "text" => in_body = false,
                    "h" | "p" => {
                        if let Some(p) = para.take() {
                            finish_para(p, &styles, &mut flow, &lists, &counters, &mut item_pending);
                        }
                        para = outer.pop();
                        spans.clear();
                    }
                    "span" => {
                        spans.pop();
                    }
                    "a" => {
                        links.pop();
                    }
                    "list" => {
                        lists.pop();
                    }
                    "list-item" => item_pending = false,
                    "table-cell" | "covered-table-cell" => flow.close_cell(),
                    "table-row" => flow.close_row(),
                    "table" => flow.close_table(),
                    "title" | "desc" => {
                        if let Some(f) = frame.as_mut() {
                            f.in_alt = false;
                        }
                    }
                    "frame" => {
                        if let Some(f) = frame.take()
                            && let Some(href) = f.href
                            && !href.contains("://")
                            && let Some(bytes) = c.bytes(href.trim_start_matches("./"))
                        {
                            let file = href.rsplit('/').next().unwrap_or(&href).to_string();
                            if let Some(idx) = pics.add(&file, &bytes) {
                                let alt = if f.alt.trim().is_empty() {
                                    file
                                } else {
                                    f.alt.trim().chars().take(300).collect()
                                };
                                match para.as_mut() {
                                    Some(p) => p.images.push((idx, alt)),
                                    None => flow.push(Block::Image { index: idx, alt }),
                                }
                            }
                        }
                    }
                    "note-citation" => {}
                    "note-body" => {
                        if let Some(p) = para.take() {
                            finish_para(p, &styles, &mut flow, &lists, &counters, &mut item_pending);
                        }
                        if let Some((label, body, p, sp)) = note_flows.pop() {
                            let (blocks, _) = std::mem::replace(&mut flow, body).finish();
                            notes.push(Note { label, blocks });
                            para = p;
                            spans = sp;
                        }
                    }
                    _ => {}
                }
            }
            X::Text(t) => {
                if let Some(c) = citation.as_mut() {
                    if c.len() < 64 {
                        c.push_str(t);
                    }
                    continue;
                }
                if let Some(f) = frame.as_mut()
                    && f.in_alt
                {
                    if f.alt.len() < 600 {
                        f.alt.push_str(t);
                    }
                    continue;
                }
                let st = text_style(&styles, &para, &spans);
                let link = links.iter().rev().flatten().next().cloned();
                if let Some(p) = para.as_mut() {
                    push_text(&mut p.spans, t, st, link.as_deref());
                }
            }
        }
    }
    drop(ev);
    let (mut blocks, truncated) = flow.finish();
    if truncated {
        doc.warnings.push(tr!("viewer-doc-warn-truncated").to_string());
    }
    if !notes.is_empty() {
        blocks.push(Block::Footnotes { notes });
    }
    doc.blocks = blocks;
    doc.images = pics.images;
    if pics.skipped {
        doc.warnings.push(tr!("viewer-doc-warn-pictures").to_string());
    }
    meta(&mut c, &mut doc);
    Ok(doc)
}

/// Close a paragraph: heading, list item (marker from the list style and counters),
/// quote / code by style, or a plain paragraph; then its pictures.
fn finish_para(
    mut p: Para,
    styles: &Styles,
    flow: &mut Flow,
    lists: &[List],
    counters: &[u32; 10],
    pending: &mut bool,
) {
    let kind = p.style.as_deref().map(|s| styles.kind(s)).unwrap_or_default();
    let images = std::mem::take(&mut p.images);
    if kind == ParaKind::Code && p.heading.is_none() {
        let text: String = p.spans.iter().map(|s| s.text.as_str()).collect();
        if let Some(Block::Code { text: prev }) = flow.last_mut() {
            prev.push('\n');
            prev.push_str(&text);
        } else {
            flow.push(Block::Code { text });
        }
    } else {
        trim_spans(&mut p.spans);
        if !p.spans.is_empty() {
            let block = if let Some(level) = p.heading {
                Block::Heading { level, spans: p.spans }
            } else if !lists.is_empty() {
                let depth = (lists.len() - 1).min(9) as u8;
                let marker =
                    if std::mem::take(pending) { marker(styles, lists, counters, depth) } else { String::new() };
                Block::ListItem { depth, marker, spans: p.spans }
            } else {
                Block::Paragraph { spans: p.spans }
            };
            if kind == ParaKind::Quote {
                if let Some(Block::Quote { blocks }) = flow.last_mut() {
                    blocks.push(block);
                } else {
                    flow.push(Block::Quote { blocks: vec![block] });
                }
            } else {
                flow.push(block);
            }
        }
    }
    for (index, alt) in images {
        flow.push(Block::Image { index, alt });
    }
}

fn marker(styles: &Styles, lists: &[List], counters: &[u32; 10], depth: u8) -> String {
    let style = lists.iter().rev().find_map(|l| l.style.as_deref());
    let level = style.and_then(|s| styles.lists.get(s)).and_then(|l| l.get(&depth));
    match level {
        Some(ListLevel::Bullet(c)) => bullet_glyph(c, depth),
        Some(ListLevel::Number { fmt, prefix, suffix, start, display }) => {
            let d = depth as usize;
            let first = (d + 1).saturating_sub(*display as usize);
            let nums: Vec<String> = (first..=d)
                .map(|i| {
                    let lv = style.and_then(|s| styles.lists.get(s)).and_then(|l| l.get(&(i as u8)));
                    let (f, st) = match lv {
                        Some(ListLevel::Number { fmt, start, .. }) => (fmt.as_str(), *start),
                        _ => (fmt.as_str(), *start),
                    };
                    format_number(counters[i].saturating_sub(1).saturating_add(st), f)
                })
                .collect();
            let body = nums.join(".");
            if body.is_empty() { default_bullet(depth).to_string() } else { format!("{prefix}{body}{suffix}") }
        }
        None => default_bullet(depth).to_string(),
    }
}

/// `meta.xml`: title, author, pages.
pub(super) fn meta(c: &mut Container<Cursor<&[u8]>>, doc: &mut RichDoc) {
    let Some(xml) = c.text("meta.xml") else { return };
    let ev = preview_xml::events(&xml, 10_000);
    let (mut title, mut author, mut pages) = (None, None, None);
    for (i, e) in ev.iter().enumerate() {
        if e.is_start("title") {
            title = Some(preview_xml::text_until_end(&ev, i).0);
        } else if e.is_start("creator") || (e.is_start("initial-creator") && author.is_none()) {
            author = Some(preview_xml::text_until_end(&ev, i).0);
        } else if e.is_start("document-statistic") {
            pages = e.attr("page-count").map(str::to_string);
        }
    }
    let clean = |s: Option<String>| {
        s.map(|s| super::clean_text(s.trim()).chars().take(300).collect::<String>()).filter(|s| !s.is_empty())
    };
    if let Some(a) = clean(author) {
        doc.facts.push((tr!("viewer-doc-fact-author").to_string(), a));
    }
    if let Some(p) = clean(pages) {
        doc.facts.push((tr!("viewer-doc-fact-pages").to_string(), p));
    }
    doc.title = clean(title);
    if let Some(t) = &doc.title {
        doc.facts.insert(0, (tr!("viewer-doc-fact-title").to_string(), t.clone()));
    }
}
