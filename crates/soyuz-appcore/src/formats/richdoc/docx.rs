//! DOCX (WordprocessingML) → [`RichDoc`].
//!
//! Reads `word/styles.xml` (heading levels from the built-in names or `w:outlineLvl`,
//! quote / code styles, run properties with `w:basedOn` inheritance), `word/numbering.xml`
//! (list markers: bullets, decimal, letters, roman, multi-level `%1.%2.` texts with
//! counters), `word/document.xml` (paragraphs, runs, tables, pictures through the part
//! relationships, `w:hyperlink`, HYPERLINK fields) and `word/footnotes.xml` /
//! `word/endnotes.xml`. Every part is size-capped before it is inflated and the XML event
//! stream is bounded by `[viewers] max_entities`.

use std::collections::HashMap;
use std::io::Cursor;

use super::{
    Block, Flow, Note, Pictures, RichDoc, Span, Style, bullet_glyph, hex_color, is_mono_font, letters, push_text,
    roman, trim_spans,
};
use crate::formats::{Caps, Format, LoadCtl, LoadError};
use crate::services::preview_office::{Container, resolve};
use crate::services::preview_xml::{self, X};

/// Most events between cancellation checks.
const CHECK_EVERY: usize = 4096;

/// The event cap of one XML part.
pub(super) fn event_cap(caps: &Caps) -> usize {
    caps.max_entities.clamp(1_000, 50_000_000) as usize
}

/// The size cap of one zip part.
pub(super) fn part_cap(caps: &Caps) -> u64 {
    caps.max_file_bytes.clamp(1 << 20, 512 << 20)
}

/// Run properties, each `None` when the level does not set it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct RunProps {
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    strike: Option<bool>,
    /// `Some(true)` superscript, `Some(false)` subscript.
    vert: Option<Option<bool>>,
    color: Option<Option<[u8; 3]>>,
    mono: Option<bool>,
}

impl RunProps {
    /// `self` over `base`.
    fn over(self, base: RunProps) -> RunProps {
        RunProps {
            bold: self.bold.or(base.bold),
            italic: self.italic.or(base.italic),
            underline: self.underline.or(base.underline),
            strike: self.strike.or(base.strike),
            vert: self.vert.or(base.vert),
            color: self.color.or(base.color),
            mono: self.mono.or(base.mono),
        }
    }

    fn style(self) -> Style {
        Style {
            bold: self.bold.unwrap_or(false),
            italic: self.italic.unwrap_or(false),
            underline: self.underline.unwrap_or(false),
            strike: self.strike.unwrap_or(false),
            code: self.mono.unwrap_or(false),
            superscript: self.vert == Some(Some(true)),
            subscript: self.vert == Some(Some(false)),
            color: self.color.flatten(),
        }
    }

    /// Apply one `w:rPr` child element.
    fn apply(&mut self, e: &X, name: &str) {
        match name {
            "b" => self.bold = Some(toggle_on(e)),
            "i" => self.italic = Some(toggle_on(e)),
            "u" => self.underline = Some(!matches!(e.attr("val"), Some("none" | "0" | "false"))),
            "strike" | "dstrike" => self.strike = Some(toggle_on(e)),
            "vertAlign" => {
                self.vert = Some(match e.attr("val") {
                    Some("superscript") => Some(true),
                    Some("subscript") => Some(false),
                    _ => None,
                })
            }
            "color" => self.color = Some(e.attr("val").and_then(hex_color)),
            "rFonts" => {
                if let Some(f) = e.attr("ascii").or_else(|| e.attr("hAnsi")) {
                    self.mono = Some(is_mono_font(f));
                }
            }
            _ => {}
        }
    }
}

/// `w:val` toggles: absent / "true" / "1" / "on" = on.
fn toggle_on(e: &X) -> bool {
    !matches!(e.attr("val"), Some("0" | "false" | "off" | "none"))
}

/// Heading level from a style name ("heading 1", "Title").
pub(super) fn heading_from_name(name: &str) -> Option<u8> {
    let n = name.to_ascii_lowercase().replace([' ', '_'], "");
    if n == "title" {
        return Some(1);
    }
    let rest = n.strip_prefix("heading")?;
    rest.parse::<u8>().ok().filter(|l| (1..=9).contains(l)).map(|l| l.min(6))
}

/// What a paragraph style makes of its paragraphs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ParaKind {
    #[default]
    Body,
    Quote,
    Code,
}

pub(super) fn para_kind_from_name(name: &str) -> ParaKind {
    let n = name.to_ascii_lowercase();
    if n.contains("quote") || n == "quotations" || n == "block text" {
        ParaKind::Quote
    } else if n.contains("code") || n.contains("preformatted") || n == "plain text" || n == "source text" {
        ParaKind::Code
    } else {
        ParaKind::Body
    }
}

#[derive(Clone, Debug, Default)]
struct StyleDef {
    based_on: Option<String>,
    heading: Option<u8>,
    kind: ParaKind,
    run: RunProps,
    num: Option<(String, u8)>,
}

/// Style id → definition.
struct Styles(HashMap<String, StyleDef>);

impl Styles {
    fn parse(xml: &str, max_events: usize) -> Styles {
        let mut map: HashMap<String, StyleDef> = HashMap::new();
        let ev = preview_xml::events(xml, max_events);
        let mut cur: Option<(String, StyleDef)> = None;
        let (mut in_rpr, mut in_num) = (false, false);
        for e in &ev {
            match e {
                X::Start { name, empty, .. } => match name.as_str() {
                    "style" if !empty => {
                        cur = e.attr("styleId").map(|id| (id.to_string(), StyleDef::default()));
                    }
                    "name" => {
                        if let (Some((_, d)), Some(v)) = (cur.as_mut(), e.attr("val")) {
                            if let Some(l) = heading_from_name(v) {
                                d.heading = Some(l);
                            }
                            d.kind = para_kind_from_name(v);
                        }
                    }
                    "basedOn" => {
                        if let (Some((_, d)), Some(v)) = (cur.as_mut(), e.attr("val")) {
                            d.based_on = Some(v.to_string());
                        }
                    }
                    "outlineLvl" => {
                        if let (Some((_, d)), Some(l)) =
                            (cur.as_mut(), e.attr("val").and_then(|v| v.parse::<u8>().ok()))
                            && l < 9
                        {
                            d.heading.get_or_insert((l + 1).min(6));
                        }
                    }
                    "rPr" => in_rpr = !empty,
                    "numPr" => in_num = !empty,
                    "numId" if in_num => {
                        if let (Some((_, d)), Some(v)) = (cur.as_mut(), e.attr("val")) {
                            let lvl = d.num.as_ref().map(|n| n.1).unwrap_or(0);
                            d.num = Some((v.to_string(), lvl));
                        }
                    }
                    "ilvl" if in_num => {
                        if let (Some((_, d)), Some(l)) =
                            (cur.as_mut(), e.attr("val").and_then(|v| v.parse::<u8>().ok()))
                        {
                            let id = d.num.take().map(|n| n.0).unwrap_or_default();
                            d.num = Some((id, l.min(8)));
                        }
                    }
                    n if in_rpr => {
                        if let Some((_, d)) = cur.as_mut() {
                            d.run.apply(e, n);
                        }
                    }
                    _ => {}
                },
                X::End { name } => match name.as_str() {
                    "style" => {
                        if let Some((id, d)) = cur.take() {
                            map.insert(id, d);
                        }
                    }
                    "rPr" => in_rpr = false,
                    "numPr" => in_num = false,
                    _ => {}
                },
                X::Text(_) => {}
            }
        }
        Styles(map)
    }

    /// The style chain from `id` up (at most 12 levels; cycles stop).
    fn chain(&self, id: &str) -> Vec<&StyleDef> {
        let mut out = Vec::new();
        let mut cur = Some(id);
        while let Some(i) = cur {
            let Some(d) = self.0.get(i) else { break };
            out.push(d);
            if out.len() >= 12 {
                break;
            }
            cur = d.based_on.as_deref();
        }
        out
    }

    fn run(&self, id: Option<&str>) -> RunProps {
        let Some(id) = id else { return RunProps::default() };
        self.chain(id).into_iter().fold(RunProps::default(), |acc, d| acc.over(d.run))
    }

    fn heading(&self, id: &str) -> Option<u8> {
        self.chain(id).into_iter().find_map(|d| d.heading)
    }

    fn kind(&self, id: &str) -> ParaKind {
        self.chain(id).into_iter().map(|d| d.kind).find(|k| *k != ParaKind::Body).unwrap_or_default()
    }

    fn num(&self, id: &str) -> Option<(String, u8)> {
        self.chain(id).into_iter().find_map(|d| d.num.clone())
    }
}

#[derive(Clone, Debug, Default)]
struct Level {
    fmt: String,
    text: String,
    start: u32,
}

/// `word/numbering.xml`: list definitions and the running counters.
#[derive(Default)]
struct Numbering {
    /// numId → (abstractNumId, start overrides by level).
    nums: HashMap<String, (String, HashMap<u8, u32>)>,
    abstracts: HashMap<String, HashMap<u8, Level>>,
    counters: HashMap<String, [Option<u32>; 9]>,
}

impl Numbering {
    fn parse(xml: &str, max_events: usize) -> Numbering {
        let mut n = Numbering::default();
        let ev = preview_xml::events(xml, max_events);
        let mut abs: Option<(String, HashMap<u8, Level>)> = None;
        let mut lvl: Option<(u8, Level)> = None;
        let mut num: Option<(String, String, HashMap<u8, u32>)> = None;
        let mut override_lvl: Option<u8> = None;
        for e in &ev {
            match e {
                X::Start { name, empty, .. } => match name.as_str() {
                    "abstractNum" if !empty => {
                        abs = e.attr("abstractNumId").map(|id| (id.to_string(), HashMap::new()));
                    }
                    "lvl" if !empty && abs.is_some() => {
                        lvl = e
                            .attr("ilvl")
                            .and_then(|v| v.parse::<u8>().ok())
                            .filter(|l| *l < 9)
                            .map(|l| (l, Level { fmt: "decimal".into(), text: String::new(), start: 1 }));
                    }
                    "start" => {
                        if let (Some((_, l)), Some(v)) = (lvl.as_mut(), e.attr("val").and_then(|v| v.parse().ok())) {
                            l.start = v;
                        }
                    }
                    "numFmt" => {
                        if let (Some((_, l)), Some(v)) = (lvl.as_mut(), e.attr("val")) {
                            l.fmt = v.to_string();
                        }
                    }
                    "lvlText" => {
                        if let (Some((_, l)), Some(v)) = (lvl.as_mut(), e.attr("val")) {
                            l.text = v.chars().take(40).collect();
                        }
                    }
                    "num" if !empty => {
                        num = e.attr("numId").map(|id| (id.to_string(), String::new(), HashMap::new()));
                    }
                    "abstractNumId" => {
                        if let (Some(nm), Some(v)) = (num.as_mut(), e.attr("val")) {
                            nm.1 = v.to_string();
                        }
                    }
                    "lvlOverride" if !empty => {
                        override_lvl = e.attr("ilvl").and_then(|v| v.parse::<u8>().ok());
                    }
                    "startOverride" => {
                        if let (Some(nm), Some(l), Some(v)) =
                            (num.as_mut(), override_lvl, e.attr("val").and_then(|v| v.parse::<u32>().ok()))
                        {
                            nm.2.insert(l, v);
                        }
                    }
                    _ => {}
                },
                X::End { name } => match name.as_str() {
                    "lvl" => {
                        if let (Some((_, map)), Some((i, l))) = (abs.as_mut(), lvl.take()) {
                            map.insert(i, l);
                        }
                    }
                    "abstractNum" => {
                        if let Some((id, map)) = abs.take() {
                            n.abstracts.insert(id, map);
                        }
                    }
                    "num" => {
                        if let Some((id, a, o)) = num.take() {
                            n.nums.insert(id, (a, o));
                        }
                    }
                    "lvlOverride" => override_lvl = None,
                    _ => {}
                },
                X::Text(_) => {}
            }
        }
        n
    }

    /// The marker of the next item of list `num_id` at `ilvl` (`None`: not a list,
    /// `numId` 0 turns numbering off).
    fn next(&mut self, num_id: &str, ilvl: u8) -> Option<String> {
        if num_id == "0" {
            return None;
        }
        let ilvl = ilvl.min(8);
        let (abs_id, overrides) = self.nums.get(num_id).cloned().unwrap_or_default();
        let levels = self.abstracts.get(&abs_id).cloned().unwrap_or_default();
        let level = |i: u8| -> Level {
            let mut l =
                levels.get(&i).cloned().unwrap_or(Level { fmt: "bullet".into(), text: String::new(), start: 1 });
            if let Some(s) = overrides.get(&i) {
                l.start = *s;
            }
            l
        };
        let c = self.counters.entry(num_id.to_string()).or_insert([None; 9]);
        let me = level(ilvl);
        c[ilvl as usize] = Some(match c[ilvl as usize] {
            Some(v) => v.saturating_add(1),
            None => me.start,
        });
        for d in c.iter_mut().skip(ilvl as usize + 1) {
            *d = None;
        }
        let counters = *c;
        if me.fmt == "bullet" {
            return Some(bullet_glyph(&me.text, ilvl));
        }
        if me.fmt == "none" {
            return Some(String::new());
        }
        let text = if me.text.is_empty() { format!("%{}.", ilvl + 1) } else { me.text.clone() };
        let mut out = String::new();
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '%'
                && let Some(d) = chars.peek().and_then(|d| d.to_digit(10))
                && (1..=9).contains(&d)
            {
                chars.next();
                let li = (d - 1) as u8;
                let l = level(li);
                let v = counters[li as usize].unwrap_or(l.start);
                out.push_str(&format_number(v, &l.fmt));
            } else {
                out.push(ch);
            }
        }
        Some(out)
    }
}

/// A counter value in a WordprocessingML number format.
fn format_number(v: u32, fmt: &str) -> String {
    match fmt {
        "lowerLetter" => letters(v),
        "upperLetter" => letters(v).to_uppercase(),
        "lowerRoman" => roman(v),
        "upperRoman" => roman(v).to_uppercase(),
        "decimalZero" => format!("{v:02}"),
        "none" => String::new(),
        _ => v.to_string(),
    }
}

/// Relationship id → (target, external) of a `.rels` part.
fn rels(c: &mut Container<Cursor<&[u8]>>, part: &str, base: &str) -> HashMap<String, (String, bool)> {
    let mut out = HashMap::new();
    let Some(xml) = c.text(part) else { return out };
    for e in preview_xml::events(&xml, 200_000) {
        if e.is_start("Relationship")
            && let (Some(id), Some(t)) = (e.attr("Id"), e.attr("Target"))
        {
            let external = e.attr("TargetMode").is_some_and(|m| m.eq_ignore_ascii_case("External"));
            let target = if external { t.to_string() } else { resolve(base, t) };
            out.insert(id.to_string(), (target, external));
        }
    }
    out
}

/// The URL of a `HYPERLINK "url" \o "tip"` field (internal `\l` bookmarks: `None`).
pub(super) fn field_link(instr: &str) -> Option<String> {
    let t = instr.trim();
    let rest = t.strip_prefix("HYPERLINK").or_else(|| t.strip_prefix("hyperlink"))?.trim();
    if rest.starts_with("\\l") {
        return None;
    }
    let url = if let Some(r) = rest.strip_prefix('"') {
        r.split('"').next().unwrap_or("")
    } else {
        rest.split_whitespace().next().unwrap_or("")
    };
    let url = url.trim();
    (!url.is_empty()).then(|| url.chars().take(2048).collect())
}

/// A paragraph being read.
#[derive(Clone, Debug, Default)]
struct Para {
    style: Option<String>,
    outline: Option<u8>,
    num: Option<(String, u8)>,
    /// `w:numPr` named only a level (the style supplies the list).
    num_lvl: Option<u8>,
    spans: Vec<Span>,
    images: Vec<(usize, String)>,
    break_before: bool,
}

/// A complex field (`w:fldChar` begin … separate … end).
struct Field {
    instr: String,
    link: Option<String>,
    result: bool,
}

/// One body parser over a part (document, footnotes or endnotes).
struct Parser<'a> {
    styles: &'a Styles,
    numbering: &'a mut Numbering,
    rels: HashMap<String, (String, bool)>,
    pics: &'a mut Pictures,
    flow: Flow,
    para: Option<Para>,
    outer: Vec<Para>,
    run: RunProps,
    rstyle: Option<String>,
    in_ppr: bool,
    in_rpr: bool,
    in_text: bool,
    in_instr: bool,
    in_num: bool,
    /// Depth of a skipped subtree (`mc:Fallback`, moved-away text).
    skip: usize,
    links: Vec<Option<String>>,
    fields: Vec<Field>,
    /// docPr description of the picture being read.
    pic_alt: String,
    /// Footnote / endnote references in order: (endnote, id, label).
    refs: Vec<(bool, String, String)>,
    /// Note bodies while reading a notes part: id → blocks.
    notes: HashMap<String, Vec<Block>>,
    /// The note being read (its id and the body flow it interrupted).
    note: Option<(String, Flow)>,
    caps: &'a Caps,
}

impl<'a> Parser<'a> {
    fn link(&self) -> Option<&str> {
        let f = self.fields.iter().rev().find(|f| f.result && f.link.is_some()).and_then(|f| f.link.as_deref());
        self.links.iter().rev().flatten().next().map(String::as_str).or(f)
    }

    fn text(&mut self, t: &str) {
        let style = self.run.over(self.styles.run(self.rstyle.as_deref())).over(self.para_run()).style();
        let link = self.link().map(str::to_string);
        if let Some(p) = self.para.as_mut() {
            push_text(&mut p.spans, t, style, link.as_deref());
        }
    }

    fn para_run(&self) -> RunProps {
        self.styles.run(self.para.as_ref().and_then(|p| p.style.as_deref()))
    }

    /// Close the paragraph into blocks.
    fn finish_para(&mut self, mut p: Para) {
        if p.break_before {
            self.flow.push(Block::PageBreak);
        }
        let images = std::mem::take(&mut p.images);
        let style = p.style.as_deref();
        let kind = style.map(|s| self.styles.kind(s)).unwrap_or_default();
        let heading = p.outline.or_else(|| style.and_then(|s| self.styles.heading(s)));
        let num = match (&p.num, p.num_lvl) {
            (Some(n), _) => Some(n.clone()),
            (None, lvl) => style.and_then(|s| self.styles.num(s)).map(|(id, l)| (id, lvl.unwrap_or(l))),
        };
        if kind == ParaKind::Code {
            let text: String = p.spans.iter().map(|s| s.text.as_str()).collect();
            if let Some(Block::Code { text: prev }) = self.flow.last_mut() {
                prev.push('\n');
                prev.push_str(&text);
            } else {
                self.flow.push(Block::Code { text });
            }
        } else {
            trim_spans(&mut p.spans);
            if !p.spans.is_empty() {
                let marker = num.as_ref().and_then(|(id, l)| self.numbering.next(id, *l).map(|m| (m, *l)));
                let block = match (heading, marker) {
                    (Some(level), _) => Block::Heading { level: level.clamp(1, 6), spans: p.spans },
                    (None, Some((marker, depth))) => Block::ListItem { depth, marker, spans: p.spans },
                    (None, None) => Block::Paragraph { spans: p.spans },
                };
                if kind == ParaKind::Quote {
                    if let Some(Block::Quote { blocks }) = self.flow.last_mut() {
                        blocks.push(block);
                    } else {
                        self.flow.push(Block::Quote { blocks: vec![block] });
                    }
                } else {
                    self.flow.push(block);
                }
            }
        }
        for (index, alt) in images {
            self.flow.push(Block::Image { index, alt });
        }
    }
}

/// Parse a body part's events into `parser` (pictures read from `c`).
fn parse_part(
    ev: &[X],
    parser: &mut Parser<'_>,
    c: &mut Container<Cursor<&[u8]>>,
    ctl: &LoadCtl<'_>,
) -> Result<(), LoadError> {
    let mut endnote_no = 0u32;
    let mut footnote_no = 0u32;
    for (n, e) in ev.iter().enumerate() {
        if n % CHECK_EVERY == 0 {
            ctl.check()?;
        }
        if parser.skip > 0 {
            match e {
                X::Start { empty: false, .. } => parser.skip += 1,
                X::End { .. } => parser.skip -= 1,
                _ => {}
            }
            continue;
        }
        match e {
            X::Start { name, empty, .. } => {
                let empty = *empty;
                match name.as_str() {
                    "Fallback" | "moveFrom" | "del" if !empty => parser.skip = 1,
                    "instrText" if !empty => parser.in_instr = true,
                    "footnote" | "endnote" if !empty => {
                        let id = e.attr("id").unwrap_or("").to_string();
                        let sep = e.attr("type").is_some_and(|t| t != "normal");
                        if sep {
                            parser.skip = 1;
                        } else {
                            let body = std::mem::replace(&mut parser.flow, Flow::new(parser.caps));
                            parser.note = Some((id, body));
                        }
                    }
                    "p" if !empty => {
                        if let Some(p) = parser.para.take() {
                            parser.outer.push(p);
                        }
                        parser.para = Some(Para::default());
                    }
                    "pPr" => parser.in_ppr = !empty,
                    "pStyle" if parser.in_ppr => {
                        if let (Some(p), Some(v)) = (parser.para.as_mut(), e.attr("val")) {
                            p.style = Some(v.to_string());
                        }
                    }
                    "outlineLvl" if parser.in_ppr => {
                        if let (Some(p), Some(l)) =
                            (parser.para.as_mut(), e.attr("val").and_then(|v| v.parse::<u8>().ok()))
                            && l < 9
                        {
                            p.outline = Some((l + 1).min(6));
                        }
                    }
                    "pageBreakBefore" if parser.in_ppr && toggle_on(e) => {
                        if let Some(p) = parser.para.as_mut() {
                            p.break_before = true;
                        }
                    }
                    "numPr" if parser.in_ppr => parser.in_num = !empty,
                    "ilvl" if parser.in_num => {
                        if let (Some(p), Some(l)) =
                            (parser.para.as_mut(), e.attr("val").and_then(|v| v.parse::<u8>().ok()))
                        {
                            let l = l.min(8);
                            p.num_lvl = Some(l);
                            if let Some(n) = p.num.as_mut() {
                                n.1 = l;
                            }
                        }
                    }
                    "numId" if parser.in_num => {
                        if let (Some(p), Some(v)) = (parser.para.as_mut(), e.attr("val")) {
                            p.num = Some((v.to_string(), p.num_lvl.unwrap_or(0)));
                        }
                    }
                    "r" if !empty => {
                        parser.run = RunProps::default();
                        parser.rstyle = None;
                    }
                    "rPr" if !parser.in_ppr => parser.in_rpr = !empty,
                    "rStyle" if parser.in_rpr => parser.rstyle = e.attr("val").map(str::to_string),
                    n if parser.in_rpr => parser.run.apply(e, n),
                    "t" => parser.in_text = !empty,
                    "tab" if !parser.in_ppr => parser.text("\t"),
                    "noBreakHyphen" => parser.text("\u{2011}"),
                    "br" => {
                        if e.attr("type") == Some("page") {
                            if let Some(p) = parser.para.take() {
                                let rest = Para { style: p.style.clone(), ..Para::default() };
                                parser.finish_para(p);
                                parser.flow.push(Block::PageBreak);
                                parser.para = Some(rest);
                            }
                        } else {
                            parser.text("\n");
                        }
                    }
                    "cr" => parser.text("\n"),
                    "hyperlink" if !empty => {
                        let url = e
                            .attr("id")
                            .and_then(|id| parser.rels.get(id))
                            .filter(|(_, ext)| *ext)
                            .map(|(t, _)| t.clone());
                        parser.links.push(url);
                    }
                    "fldSimple" if !empty => {
                        parser.links.push(e.attr("instr").and_then(field_link));
                    }
                    "fldChar" => match e.attr("fldCharType") {
                        Some("begin") => {
                            if parser.fields.len() < 32 {
                                parser.fields.push(Field { instr: String::new(), link: None, result: false })
                            }
                        }
                        Some("separate") => {
                            if let Some(f) = parser.fields.last_mut() {
                                f.link = field_link(&f.instr);
                                f.result = true;
                            }
                        }
                        Some("end") => {
                            parser.fields.pop();
                        }
                        _ => {}
                    },
                    "footnoteReference" | "endnoteReference" => {
                        let endnote = name == "endnoteReference";
                        let label = if endnote {
                            endnote_no += 1;
                            roman(endnote_no)
                        } else {
                            footnote_no += 1;
                            footnote_no.to_string()
                        };
                        if let Some(id) = e.attr("id") {
                            parser.refs.push((endnote, id.to_string(), label.clone()));
                        }
                        let style = Style { superscript: true, ..parser.run.over(parser.para_run()).style() };
                        if let Some(p) = parser.para.as_mut() {
                            push_text(&mut p.spans, &label, style, None);
                        }
                    }
                    "docPr" => {
                        parser.pic_alt = e
                            .attr("descr")
                            .filter(|d| !d.trim().is_empty())
                            .or_else(|| e.attr("title"))
                            .unwrap_or("")
                            .to_string();
                    }
                    "blip" => {
                        if let Some(rid) = e.attr("embed") {
                            picture(parser, c, rid);
                        }
                    }
                    "imagedata" => {
                        if let Some(rid) = e.attr("id") {
                            if let Some(t) = e.attr("title") {
                                parser.pic_alt = t.to_string();
                            }
                            picture(parser, c, rid);
                        }
                    }
                    "tbl" if !empty => parser.flow.open_table(),
                    "tr" if !empty => parser.flow.open_row(),
                    "tc" if !empty => parser.flow.open_cell(),
                    _ => {}
                }
            }
            X::End { name } => match name.as_str() {
                "p" => {
                    if let Some(p) = parser.para.take() {
                        parser.finish_para(p);
                    }
                    parser.para = parser.outer.pop();
                }
                "pPr" => parser.in_ppr = false,
                "rPr" => parser.in_rpr = false,
                "numPr" => parser.in_num = false,
                "t" => parser.in_text = false,
                "instrText" => parser.in_instr = false,
                "hyperlink" | "fldSimple" => {
                    parser.links.pop();
                }
                "tc" => parser.flow.close_cell(),
                "tr" => parser.flow.close_row(),
                "tbl" => parser.flow.close_table(),
                "footnote" | "endnote" => {
                    if let Some(p) = parser.para.take() {
                        parser.finish_para(p);
                    }
                    if let Some((id, body)) = parser.note.take() {
                        let note = std::mem::replace(&mut parser.flow, body);
                        let (blocks, _) = note.finish();
                        parser.notes.insert(id, blocks);
                    }
                }
                _ => {}
            },
            X::Text(t) => {
                if parser.in_text {
                    parser.text(t);
                } else if parser.in_instr
                    && let Some(f) = parser.fields.last_mut()
                    && f.instr.len() < 4096
                {
                    f.instr.push_str(t);
                }
            }
        }
    }
    Ok(())
}

/// Read and decode the picture of relationship `rid`.
fn picture(parser: &mut Parser<'_>, c: &mut Container<Cursor<&[u8]>>, rid: &str) {
    let Some((target, false)) = parser.rels.get(rid).cloned() else { return };
    let alt = std::mem::take(&mut parser.pic_alt);
    let name = target.rsplit('/').next().unwrap_or(&target).to_string();
    let Some(bytes) = c.bytes(&target) else { return };
    let Some(idx) = parser.pics.add(&name, &bytes) else { return };
    let alt = if alt.trim().is_empty() { name } else { alt.trim().chars().take(300).collect() };
    match parser.para.as_mut() {
        Some(p) => p.images.push((idx, alt)),
        None => parser.flow.push(Block::Image { index: idx, alt }),
    }
}

/// `docProps/core.xml` title and creator, `docProps/app.xml` pages.
pub(super) fn props(c: &mut Container<Cursor<&[u8]>>) -> (Option<String>, Option<String>, Option<String>) {
    let mut title = None;
    let mut author = None;
    if let Some(xml) = c.text("docProps/core.xml") {
        let ev = preview_xml::events(&xml, 10_000);
        for (i, e) in ev.iter().enumerate() {
            if e.is_start("title") {
                title = Some(preview_xml::text_until_end(&ev, i).0);
            } else if e.is_start("creator") {
                author = Some(preview_xml::text_until_end(&ev, i).0);
            }
        }
    }
    let mut pages = None;
    if let Some(xml) = c.text("docProps/app.xml") {
        let ev = preview_xml::events(&xml, 10_000);
        if let Some(i) = ev.iter().position(|e| e.is_start("Pages")) {
            pages = Some(preview_xml::text_until_end(&ev, i).0);
        }
    }
    let clean = |s: Option<String>| {
        s.map(|s| super::clean_text(s.trim()).chars().take(300).collect::<String>()).filter(|s| !s.is_empty())
    };
    (clean(title), clean(author), clean(pages))
}

pub fn load(data: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<RichDoc, LoadError> {
    let mut c = Container::new(Cursor::new(data), part_cap(caps)).map_err(LoadError::Malformed)?;
    let max_ev = event_cap(caps);
    let styles =
        c.text("word/styles.xml").map(|x| Styles::parse(&x, max_ev.min(2_000_000))).unwrap_or(Styles(HashMap::new()));
    let mut numbering =
        c.text("word/numbering.xml").map(|x| Numbering::parse(&x, max_ev.min(2_000_000))).unwrap_or_default();
    let xml = c
        .text("word/document.xml")
        .ok_or_else(|| LoadError::Malformed(tr!("services-office-no-body", part = "word/document.xml").to_string()))?;
    ctl.check()?;
    let ev = preview_xml::events(&xml, max_ev);
    drop(xml);
    let mut doc = RichDoc::new(Format::Docx);
    let mut pics = Pictures::new();
    let doc_rels = rels(&mut c, "word/_rels/document.xml.rels", "word");
    let mut p = Parser {
        styles: &styles,
        numbering: &mut numbering,
        rels: doc_rels,
        pics: &mut pics,
        flow: Flow::new(caps),
        para: None,
        outer: Vec::new(),
        run: RunProps::default(),
        rstyle: None,
        in_ppr: false,
        in_rpr: false,
        in_text: false,
        in_instr: false,
        in_num: false,
        skip: 0,
        links: Vec::new(),
        fields: Vec::new(),
        pic_alt: String::new(),
        refs: Vec::new(),
        notes: HashMap::new(),
        note: None,
        caps,
    };
    parse_part(&ev, &mut p, &mut c, ctl)?;
    if ev.len() >= max_ev {
        doc.warnings.push(tr!("viewer-doc-warn-truncated").to_string());
    }
    drop(ev);
    let refs = std::mem::take(&mut p.refs);
    let (mut blocks, truncated) = std::mem::replace(&mut p.flow, Flow::new(caps)).finish();
    if truncated {
        doc.warnings.push(tr!("viewer-doc-warn-truncated").to_string());
    }
    // The notes parts, only when something refers to them.
    let mut bodies: [HashMap<String, Vec<Block>>; 2] = [HashMap::new(), HashMap::new()];
    for (i, (part, rels_part)) in
        [("word/footnotes.xml", "word/_rels/footnotes.xml.rels"), ("word/endnotes.xml", "word/_rels/endnotes.xml.rels")]
            .into_iter()
            .enumerate()
    {
        if !refs.iter().any(|r| r.0 == (i == 1)) {
            continue;
        }
        let Some(xml) = c.text(part) else { continue };
        let ev = preview_xml::events(&xml, max_ev);
        p.rels = rels(&mut c, rels_part, "word");
        p.notes.clear();
        parse_part(&ev, &mut p, &mut c, ctl)?;
        bodies[i] = std::mem::take(&mut p.notes);
    }
    let notes: Vec<Note> = refs
        .into_iter()
        .filter_map(|(end, id, label)| {
            let blocks = bodies[usize::from(end)].remove(&id)?;
            Some(Note { label, blocks })
        })
        .collect();
    if !notes.is_empty() {
        blocks.push(Block::Footnotes { notes });
    }
    drop(p);
    doc.blocks = blocks;
    doc.images = pics.images;
    if pics.skipped {
        doc.warnings.push(tr!("viewer-doc-warn-pictures").to_string());
    }
    let (title, author, pages) = props(&mut c);
    if let Some(a) = author {
        doc.facts.push((tr!("viewer-doc-fact-author").to_string(), a));
    }
    if let Some(pg) = pages {
        doc.facts.push((tr!("viewer-doc-fact-pages").to_string(), pg));
    }
    if let Some(t) = &title {
        doc.facts.insert(0, (tr!("viewer-doc-fact-title").to_string(), t.clone()));
    }
    doc.title = title;
    Ok(doc)
}
