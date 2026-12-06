//! Presentations → [`RichDoc`]: PPTX (PresentationML) and ODP (OpenDocument).
//!
//! Every slide becomes a [`Section`] of kind [`SectionKind::Slide`]: its title as a
//! heading, then its text frames in reading order (top to bottom, left to right when the
//! frames carry positions, else in the order of the slide's shape tree), with bullet
//! levels, numbered paragraphs, tables and pictures, and the speaker notes as a quote at
//! the end. Parts are size-capped, the XML event stream and the block count are bounded
//! by `[viewers]` caps, pictures go through the document's picture budget.

use std::collections::HashMap;
use std::io::Cursor;

use super::docx::{event_cap, part_cap};
use super::odt::Styles as OdfStyles;
use super::{
    Block, Pictures, RichDoc, Section, SectionKind, Span, Style, bullet_glyph, default_bullet, hex_color, is_mono_font,
    letters, push_text, roman, trim_spans,
};
use crate::formats::{Caps, Format, LoadCtl, LoadError};
use crate::services::preview_office::{Container, resolve};
use crate::services::preview_xml::{self, X};

/// Slides read per presentation.
pub const MAX_SLIDES: usize = 5_000;
/// Most events between cancellation checks.
const CHECK_EVERY: usize = 4096;

type Zip<'a> = Container<Cursor<&'a [u8]>>;

/// Blocks of the whole presentation, with the `[viewers] max_entities` cap.
struct Out {
    blocks: Vec<Block>,
    left: u64,
    truncated: bool,
}

impl Out {
    fn new(caps: &Caps) -> Out {
        Out { blocks: Vec::new(), left: caps.max_entities.max(1), truncated: false }
    }

    fn push(&mut self, b: Block) {
        if self.left == 0 {
            self.truncated = true;
            return;
        }
        self.left -= 1;
        self.blocks.push(b);
    }
}

/// One text frame, table or picture of a slide.
#[derive(Default)]
struct Frame {
    /// Position on the slide (y, x) in the file's units, when it has one.
    pos: Option<(f64, f64)>,
    title: bool,
    blocks: Vec<Block>,
}

/// Put a slide's frames in reading order: the title first, then by row (y bucketed by
/// `row` units) and column, when every frame has a position; else the tree order.
fn reading_order(mut frames: Vec<Frame>, row: f64) -> Vec<Frame> {
    let row = row.max(1.0);
    let all_placed = frames.iter().filter(|f| !f.title).all(|f| f.pos.is_some());
    if all_placed {
        frames.sort_by(|a, b| {
            let key = |f: &Frame| {
                let (y, x) = f.pos.unwrap_or((0.0, 0.0));
                (!f.title, (y / row).floor() as i64, x)
            };
            let (ka, kb) = (key(a), key(b));
            ka.0.cmp(&kb.0).then(ka.1.cmp(&kb.1)).then(ka.2.total_cmp(&kb.2))
        });
    } else {
        frames.sort_by_key(|f| !f.title);
    }
    frames
}

/// Add one slide's blocks and its section.
fn emit_slide(doc: &mut RichDoc, out: &mut Out, title: String, frames: Vec<Frame>, notes: Vec<Block>, hidden: bool) {
    let start = out.blocks.len();
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(300).collect::<String>();
    for f in frames {
        for b in f.blocks {
            out.push(b);
        }
    }
    if out.blocks.len() == start && notes.is_empty() {
        let spans = vec![Span {
            text: tr!("viewer-doc-slide-empty").to_string(),
            style: Style { italic: true, ..Style::default() },
            link: None,
        }];
        out.push(Block::Paragraph { spans });
    }
    if !notes.is_empty() {
        let mut inner = vec![Block::Paragraph {
            spans: vec![Span {
                text: tr!("viewer-doc-speaker-notes").to_string(),
                style: Style { bold: true, ..Style::default() },
                link: None,
            }],
        }];
        inner.extend(notes);
        out.push(Block::Quote { blocks: inner });
    }
    if out.blocks.len() > start {
        doc.sections.push(Section { kind: SectionKind::Slide, title, block: start, hidden });
    }
}

fn slide_facts(doc: &mut RichDoc, notes: usize) {
    let n = doc.sections.len();
    doc.facts.push((tr!("viewer-doc-fact-slides").to_string(), n.to_string()));
    let hidden = doc.sections.iter().filter(|s| s.hidden).count();
    if hidden > 0 {
        doc.facts.push((tr!("viewer-doc-fact-hidden-slides").to_string(), hidden.to_string()));
    }
    if notes > 0 {
        doc.facts.push((tr!("viewer-doc-fact-notes").to_string(), notes.to_string()));
    }
}

fn finish_out(doc: &mut RichDoc, out: Out, pics: Pictures) {
    if out.truncated {
        doc.warnings.push(tr!("viewer-doc-warn-truncated").to_string());
    }
    doc.blocks = out.blocks;
    doc.images = pics.images;
    if pics.skipped {
        doc.warnings.push(tr!("viewer-doc-warn-pictures").to_string());
    }
}

// ---- PPTX ---------------------------------------------------------------------------

/// A relationship: target (resolved unless external), external, type.
struct Rel {
    target: String,
    external: bool,
    kind: String,
}

fn rels(c: &mut Zip<'_>, part: &str) -> HashMap<String, Rel> {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    let rels_part = if dir.is_empty() { format!("_rels/{file}.rels") } else { format!("{dir}/_rels/{file}.rels") };
    let mut out = HashMap::new();
    let Some(xml) = c.text(&rels_part) else { return out };
    for e in preview_xml::events(&xml, 200_000) {
        if e.is_start("Relationship")
            && let (Some(id), Some(t)) = (e.attr("Id"), e.attr("Target"))
        {
            let external = e.attr("TargetMode").is_some_and(|m| m.eq_ignore_ascii_case("External"));
            let target = if external { t.chars().take(2048).collect() } else { resolve(dir, t) };
            let kind = e.attr("Type").unwrap_or("").rsplit('/').next().unwrap_or("").to_string();
            out.insert(id.to_string(), Rel { target, external, kind });
        }
    }
    out
}

/// Every value of attributes named `key` (PresentationML repeats local names across
/// namespaces, e.g. `id` and `r:id` on `p:sldId`).
fn attrs<'a>(e: &'a X, key: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    let list: &[(String, String)] = match e {
        X::Start { attrs, .. } => attrs,
        _ => &[],
    };
    list.iter().filter(move |(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// The numeral of an `a:buAutoNum` scheme (`arabicPeriod`, `romanUcParenR`, …).
fn auto_num(scheme: &str, n: u32) -> String {
    let body = if scheme.starts_with("alphaLc") {
        letters(n)
    } else if scheme.starts_with("alphaUc") {
        letters(n).to_uppercase()
    } else if scheme.starts_with("romanLc") {
        roman(n)
    } else if scheme.starts_with("romanUc") {
        roman(n).to_uppercase()
    } else {
        n.to_string()
    };
    if scheme.ends_with("ParenBoth") {
        format!("({body})")
    } else if scheme.ends_with("ParenR") {
        format!("{body})")
    } else if scheme.ends_with("Plain") {
        body
    } else {
        format!("{body}.")
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
enum Bullet {
    /// Not set on the paragraph: the placeholder decides.
    #[default]
    Inherit,
    None,
    Char(String),
    Num {
        scheme: String,
        start: u32,
    },
}

#[derive(Default)]
struct PPara {
    lvl: u8,
    bullet: Bullet,
    spans: Vec<Span>,
}

/// A shape being read.
#[derive(Default)]
struct Shape {
    frame: Frame,
    /// A body / object placeholder (bulleted unless a paragraph says otherwise).
    bulleted: bool,
    /// Header / footer / date / slide number placeholders are left out.
    skip: bool,
    /// Auto-number counters per level: (scheme, next).
    counters: [Option<(String, u32)>; 10],
    title_text: String,
}

/// Run properties being read.
#[derive(Default)]
struct Run {
    style: Style,
    link: Option<String>,
}

/// One slide (or notes page) read: its title, frames and show flag.
struct SlideRead {
    title: String,
    frames: Vec<Frame>,
    hidden: bool,
}

fn pptx_slide(
    ev: &[X],
    rels: &HashMap<String, Rel>,
    c: &mut Zip<'_>,
    pics: &mut Pictures,
    notes_mode: bool,
    ctl: &LoadCtl<'_>,
) -> Result<SlideRead, LoadError> {
    let mut read = SlideRead { title: String::new(), frames: Vec::new(), hidden: false };
    let mut shape: Option<Shape> = None;
    // Graphic frame (tables, charts) or picture being read.
    let mut gframe: Option<Frame> = None;
    let mut pic: Option<(Frame, String, Option<String>)> = None;
    let mut groups: Vec<Option<(f64, f64)>> = Vec::new();
    let mut group_pr = false;
    let mut para: Option<PPara> = None;
    let mut run: Option<Run> = None;
    let mut in_t = false;
    let mut in_rpr = false;
    let mut in_tx = false;
    // Table being read: rows of cells of blocks.
    let mut table: Option<Vec<Vec<Vec<Block>>>> = None;
    let mut skip = 0usize;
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
                match name.as_str() {
                    "sld" => read.hidden = e.attr("show") == Some("0"),
                    // Markup compatibility: read the choice, not its fallback twin.
                    "Fallback" if !empty => skip = 1,
                    "grpSp" if !empty => {
                        groups.push(groups.last().copied().flatten());
                    }
                    "grpSpPr" if !empty => group_pr = true,
                    "sp" | "cxnSp" if !empty => {
                        shape = Some(Shape {
                            frame: Frame { pos: groups.last().copied().flatten(), ..Frame::default() },
                            ..Shape::default()
                        })
                    }
                    "graphicFrame" if !empty => {
                        gframe = Some(Frame { pos: groups.last().copied().flatten(), ..Frame::default() })
                    }
                    "pic" if !empty => {
                        pic = Some((
                            Frame { pos: groups.last().copied().flatten(), ..Frame::default() },
                            String::new(),
                            None,
                        ))
                    }
                    "cNvPr" => {
                        if let Some((_, alt, _)) = pic.as_mut() {
                            let d = e.attr("descr").filter(|d| !d.trim().is_empty()).or(e.attr("name")).unwrap_or("");
                            *alt = d.chars().take(300).collect();
                        }
                    }
                    "cNvSpPr" => {
                        if let Some(s) = shape.as_mut()
                            && e.attr("txBox") == Some("1")
                        {
                            s.bulleted = false;
                        }
                    }
                    "ph" => {
                        if let Some(s) = shape.as_mut() {
                            match e.attr("type").unwrap_or("body") {
                                "title" | "ctrTitle" => s.frame.title = !notes_mode,
                                "body" | "obj" => s.bulleted = !notes_mode,
                                "subTitle" => {}
                                "dt" | "ftr" | "sldNum" | "hdr" | "sldImg" => s.skip = true,
                                _ => {}
                            }
                            // Notes pages: only the notes body is read.
                            if notes_mode && e.attr("type").unwrap_or("body") != "body" {
                                s.skip = true;
                            }
                        }
                    }
                    "off" => {
                        let (Some(x), Some(y)) = (
                            e.attr("x").and_then(|v| v.parse::<f64>().ok()),
                            e.attr("y").and_then(|v| v.parse::<f64>().ok()),
                        ) else {
                            continue;
                        };
                        if group_pr {
                            if let Some(g) = groups.last_mut() {
                                *g = Some((y, x));
                            }
                        } else if let Some(s) = shape.as_mut() {
                            s.frame.pos = Some((y, x));
                        } else if let Some(f) = gframe.as_mut() {
                            f.pos = Some((y, x));
                        } else if let Some((f, _, _)) = pic.as_mut() {
                            f.pos = Some((y, x));
                        }
                    }
                    "blip" => {
                        if let Some((_, _, emb)) = pic.as_mut()
                            && emb.is_none()
                        {
                            *emb = e.attr("embed").map(str::to_string);
                        }
                    }
                    "txBody" if !empty => in_tx = true,
                    "tbl" if !empty && gframe.is_some() => table = Some(Vec::new()),
                    "tr" if !empty => {
                        if let Some(t) = table.as_mut() {
                            t.push(Vec::new());
                        }
                    }
                    "tc" => {
                        if let Some(row) = table.as_mut().and_then(|t| t.last_mut()) {
                            row.push(Vec::new());
                        }
                    }
                    "chart" | "relIds" => {
                        if let Some(f) = gframe.as_mut() {
                            let label =
                                if name == "chart" { tr!("viewer-doc-chart") } else { tr!("viewer-doc-diagram") };
                            f.blocks.push(Block::Paragraph {
                                spans: vec![Span {
                                    text: format!("[{label}]"),
                                    style: Style { italic: true, ..Style::default() },
                                    link: None,
                                }],
                            });
                        }
                    }
                    "p" if !empty && (in_tx || table.is_some()) => para = Some(PPara::default()),
                    "pPr" => {
                        if let Some(p) = para.as_mut() {
                            p.lvl = e.attr("lvl").and_then(|l| l.parse::<u8>().ok()).unwrap_or(0).min(8);
                        }
                    }
                    "buNone" => {
                        if let Some(p) = para.as_mut() {
                            p.bullet = Bullet::None;
                        }
                    }
                    "buChar" => {
                        if let Some(p) = para.as_mut() {
                            p.bullet = Bullet::Char(e.attr("char").unwrap_or("").chars().take(4).collect());
                        }
                    }
                    "buAutoNum" => {
                        if let Some(p) = para.as_mut() {
                            p.bullet = Bullet::Num {
                                scheme: e.attr("type").unwrap_or("arabicPeriod").chars().take(40).collect(),
                                start: e.attr("startAt").and_then(|v| v.parse().ok()).unwrap_or(1).clamp(1, 100_000),
                            };
                        }
                    }
                    "r" | "fld" if !empty && para.is_some() => run = Some(Run::default()),
                    "rPr" => {
                        if let Some(r) = run.as_mut() {
                            let on = |k: &str| e.attr(k).is_some_and(|v| v == "1" || v == "true");
                            r.style.bold = on("b");
                            r.style.italic = on("i");
                            r.style.underline = e.attr("u").is_some_and(|u| u != "none");
                            r.style.strike = e.attr("strike").is_some_and(|s| s != "noStrike");
                            let base = e.attr("baseline").and_then(|b| b.parse::<i32>().ok()).unwrap_or(0);
                            r.style.superscript = base > 0;
                            r.style.subscript = base < 0;
                            in_rpr = !empty;
                        }
                    }
                    "srgbClr" if in_rpr => {
                        if let Some(r) = run.as_mut() {
                            r.style.color = e.attr("val").and_then(hex_color);
                        }
                    }
                    "latin" if in_rpr => {
                        if let Some(r) = run.as_mut() {
                            r.style.code = e.attr("typeface").is_some_and(is_mono_font);
                        }
                    }
                    "hlinkClick" if in_rpr => {
                        if let Some(r) = run.as_mut()
                            && let Some(rel) = attrs(e, "id").find_map(|id| rels.get(id))
                            && rel.external
                        {
                            r.link = Some(rel.target.clone());
                        }
                    }
                    "t" => in_t = !empty && run.is_some(),
                    "br" => {
                        if let Some(p) = para.as_mut() {
                            push_text(&mut p.spans, "\n", Style::default(), None);
                        }
                    }
                    _ => {}
                }
            }
            X::End { name } => match name.as_str() {
                "grpSp" => {
                    groups.pop();
                }
                "grpSpPr" => group_pr = false,
                "t" => in_t = false,
                "rPr" => in_rpr = false,
                "r" | "fld" => run = None,
                "txBody" => in_tx = false,
                "p" => {
                    let Some(mut p) = para.take() else { continue };
                    trim_spans(&mut p.spans);
                    if p.spans.is_empty() {
                        continue;
                    }
                    if let Some(row) = table.as_mut().and_then(|t| t.last_mut())
                        && let Some(cell) = row.last_mut()
                    {
                        cell.push(Block::Paragraph { spans: p.spans });
                        continue;
                    }
                    let Some(s) = shape.as_mut() else { continue };
                    if s.skip {
                        continue;
                    }
                    if s.frame.title {
                        if !s.title_text.is_empty() {
                            s.title_text.push(' ');
                        }
                        s.title_text.push_str(&super::spans_text(&p.spans));
                        // Several title paragraphs make one heading.
                        if let Some(Block::Heading { spans, .. }) = s.frame.blocks.last_mut() {
                            spans.push(Span { text: " ".into(), ..Span::default() });
                            spans.extend(p.spans);
                        } else {
                            s.frame.blocks.push(Block::Heading { level: 2, spans: p.spans });
                        }
                        continue;
                    }
                    let lvl = p.lvl as usize;
                    let bullet = match p.bullet {
                        Bullet::Inherit if s.bulleted => Bullet::Char(String::new()),
                        Bullet::Inherit => Bullet::None,
                        b => b,
                    };
                    let block = match bullet {
                        Bullet::None | Bullet::Inherit => {
                            s.counters[lvl] = None;
                            Block::Paragraph { spans: p.spans }
                        }
                        Bullet::Char(ch) => {
                            s.counters[lvl] = None;
                            Block::ListItem { depth: p.lvl, marker: bullet_glyph(&ch, p.lvl), spans: p.spans }
                        }
                        Bullet::Num { scheme, start } => {
                            let next = match &s.counters[lvl] {
                                Some((sc, n)) if *sc == scheme => *n,
                                _ => start,
                            };
                            s.counters[lvl] = Some((scheme.clone(), next.saturating_add(1)));
                            for deeper in s.counters.iter_mut().skip(lvl + 1) {
                                *deeper = None;
                            }
                            Block::ListItem { depth: p.lvl, marker: auto_num(&scheme, next), spans: p.spans }
                        }
                    };
                    s.frame.blocks.push(block);
                }
                "tbl" => {
                    if let (Some(rows), Some(f)) = (table.take(), gframe.as_mut())
                        && !rows.is_empty()
                    {
                        f.blocks.push(Block::Table { rows });
                    }
                }
                "sp" | "cxnSp" => {
                    if let Some(s) = shape.take()
                        && !s.skip
                        && !s.frame.blocks.is_empty()
                    {
                        if s.frame.title && read.title.is_empty() {
                            read.title = s.title_text.clone();
                        }
                        read.frames.push(s.frame);
                    }
                }
                "graphicFrame" => {
                    if let Some(f) = gframe.take()
                        && !f.blocks.is_empty()
                    {
                        read.frames.push(f);
                    }
                }
                "pic" => {
                    if let Some((mut f, alt, Some(id))) = pic.take()
                        && let Some(rel) = rels.get(&id)
                        && !rel.external
                        && let Some(bytes) = c.bytes(&rel.target)
                    {
                        let file = rel.target.rsplit('/').next().unwrap_or(&rel.target).to_string();
                        if let Some(index) = pics.add(&file, &bytes) {
                            let alt = if alt.trim().is_empty() { file } else { alt };
                            f.blocks.push(Block::Image { index, alt });
                            read.frames.push(f);
                        }
                    }
                }
                _ => {}
            },
            X::Text(t) => {
                if in_t && let (Some(p), Some(r)) = (para.as_mut(), run.as_ref()) {
                    push_text(&mut p.spans, t, r.style, r.link.as_deref());
                }
            }
        }
    }
    Ok(read)
}

/// The slide parts of a presentation in show order.
fn pptx_order(c: &mut Zip<'_>) -> (Vec<String>, f64) {
    let pres = rels(c, "ppt/presentation.xml");
    let mut order = Vec::new();
    let mut height = 6_858_000.0;
    if let Some(xml) = c.text("ppt/presentation.xml") {
        for e in preview_xml::events(&xml, 200_000) {
            if e.is_start("sldId")
                && let Some(rel) = attrs(&e, "id").find_map(|id| pres.get(id))
                && !rel.external
            {
                order.push(rel.target.clone());
            } else if e.is_start("sldSz")
                && let Some(cy) = e.attr("cy").and_then(|v| v.parse::<f64>().ok())
                && cy > 0.0
            {
                height = cy;
            }
        }
    }
    if order.is_empty() {
        let mut names: Vec<String> = c
            .names()
            .into_iter()
            .filter(|n| n.starts_with("ppt/slides/slide") && n.ends_with(".xml") && !n.contains("/_rels/"))
            .collect();
        let num = |p: &str| -> u32 {
            p.rsplit('/')
                .next()
                .unwrap_or("")
                .chars()
                .filter(char::is_ascii_digit)
                .collect::<String>()
                .parse()
                .unwrap_or(u32::MAX)
        };
        names.sort_by_key(|n| num(n));
        order = names;
    }
    let mut seen = std::collections::HashSet::new();
    order.retain(|p| seen.insert(p.clone()));
    (order, height)
}

pub fn load_pptx(data: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<RichDoc, LoadError> {
    let mut c = Container::new(Cursor::new(data), part_cap(caps)).map_err(LoadError::Malformed)?;
    let max_ev = event_cap(caps);
    let (order, height) = pptx_order(&mut c);
    if order.is_empty() {
        return Err(LoadError::Malformed(tr!("viewer-doc-no-slides").to_string()));
    }
    let mut doc = RichDoc::new(Format::Pptx);
    let mut out = Out::new(caps);
    let mut pics = Pictures::new();
    let mut events_left = max_ev;
    let mut with_notes = 0usize;
    if order.len() > MAX_SLIDES {
        doc.warnings.push(tr!("viewer-doc-warn-truncated").to_string());
    }
    for part in order.iter().take(MAX_SLIDES) {
        ctl.check()?;
        if events_left == 0 || out.left == 0 {
            out.truncated = true;
            break;
        }
        let Some(xml) = c.text(part) else { continue };
        let ev = preview_xml::events(&xml, events_left);
        drop(xml);
        events_left = events_left.saturating_sub(ev.len());
        let r = rels(&mut c, part);
        let slide = pptx_slide(&ev, &r, &mut c, &mut pics, false, ctl)?;
        drop(ev);
        let mut notes = Vec::new();
        if let Some(n) = r.values().find(|r| r.kind == "notesSlide" && !r.external)
            && let Some(xml) = c.text(&n.target)
        {
            let ev = preview_xml::events(&xml, events_left.min(400_000));
            events_left = events_left.saturating_sub(ev.len());
            let nr = HashMap::new();
            let read = pptx_slide(&ev, &nr, &mut c, &mut pics, true, ctl)?;
            notes = read.frames.into_iter().flat_map(|f| f.blocks).collect();
        }
        if !notes.is_empty() {
            with_notes += 1;
        }
        let frames = reading_order(slide.frames, height / 24.0);
        emit_slide(&mut doc, &mut out, slide.title, frames, notes, slide.hidden);
    }
    finish_out(&mut doc, out, pics);
    let (title, author, _) = super::docx::props(&mut c);
    if let Some(t) = &title {
        doc.facts.push((tr!("viewer-doc-fact-title").to_string(), t.clone()));
    }
    if let Some(a) = author {
        doc.facts.push((tr!("viewer-doc-fact-author").to_string(), a));
    }
    doc.title = title;
    slide_facts(&mut doc, with_notes);
    Ok(doc)
}

// ---- ODP ----------------------------------------------------------------------------

/// A length like `2.5cm` / `720pt` as a number (the unit is the same across a file).
fn length(v: &str) -> Option<f64> {
    let num: String = v.chars().take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+')).collect();
    num.parse().ok()
}

/// An ODP paragraph being read.
#[derive(Default)]
struct OPara {
    style: Option<String>,
    spans: Vec<Span>,
}

/// What an ODP frame is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OClass {
    Title,
    Body,
    Skip,
}

pub fn load_odp(data: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<RichDoc, LoadError> {
    let mut c = Container::new(Cursor::new(data), part_cap(caps)).map_err(LoadError::Malformed)?;
    let max_ev = event_cap(caps);
    let mut styles = OdfStyles::default();
    if let Some(xml) = c.text("styles.xml") {
        styles.read(&preview_xml::events(&xml, max_ev.min(2_000_000)));
    }
    let xml = c
        .text("content.xml")
        .ok_or_else(|| LoadError::Malformed(tr!("services-office-no-body-slides", part = "content.xml").to_string()))?;
    ctl.check()?;
    let ev = preview_xml::events(&xml, max_ev);
    drop(xml);
    styles.read(&ev);
    let mut doc = RichDoc::new(Format::Odp);
    if ev.len() >= max_ev {
        doc.warnings.push(tr!("viewer-doc-warn-truncated").to_string());
    }
    let mut out = Out::new(caps);
    let mut pics = Pictures::new();
    let mut with_notes = 0usize;

    // Slide state.
    let mut in_page = false;
    let mut title = String::new();
    let mut frames: Vec<Frame> = Vec::new();
    let mut notes: Vec<Block> = Vec::new();
    let mut in_notes = false;
    // Frame state: (frame, class, nesting of frame-like elements).
    let mut frame: Option<(Frame, OClass)> = None;
    let mut frame_depth = 0usize;
    let mut para: Option<OPara> = None;
    let mut spans: Vec<Option<String>> = Vec::new();
    let mut links: Vec<Option<String>> = Vec::new();
    let mut lists = 0usize;
    let mut item_pending = false;
    let mut table: Option<Vec<Vec<Vec<Block>>>> = None;
    let mut skip = 0usize;
    let mut slides = 0usize;

    const FRAMES: [&str; 8] = ["frame", "custom-shape", "rect", "ellipse", "polygon", "polyline", "caption", "measure"];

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
                match name {
                    "page" if !empty && !in_page => {
                        in_page = true;
                        title.clear();
                        frames.clear();
                        notes.clear();
                    }
                    "notes" if !empty && in_page => in_notes = true,
                    "page-thumbnail" if !empty => skip = 1,
                    n if FRAMES.contains(&n) && in_page && !empty => {
                        frame_depth += 1;
                        if frame_depth == 1 {
                            let class = match e.attr("class") {
                                Some("title") => OClass::Title,
                                Some("page-number" | "footer" | "header" | "date-time" | "page") => OClass::Skip,
                                Some("notes") if !in_notes => OClass::Skip,
                                _ => OClass::Body,
                            };
                            let pos = match (e.attr("y").and_then(length), e.attr("x").and_then(length)) {
                                (Some(y), Some(x)) => Some((y, x)),
                                _ => None,
                            };
                            frame = Some((Frame { pos, title: class == OClass::Title, ..Frame::default() }, class));
                        }
                    }
                    "image" if frame.is_some() => {
                        if let (Some((f, OClass::Body)), Some(h)) = (frame.as_mut(), e.attr("href"))
                            && !h.contains("://")
                            && let Some(bytes) = c.bytes(h.trim_start_matches("./"))
                        {
                            let file = h.rsplit('/').next().unwrap_or(h).to_string();
                            if let Some(index) = pics.add(&file, &bytes) {
                                f.blocks.push(Block::Image { index, alt: file });
                            }
                        }
                    }
                    "object" | "object-ole" if frame.is_some() => {
                        if let Some((f, OClass::Body)) = frame.as_mut() {
                            f.blocks.push(Block::Paragraph {
                                spans: vec![Span {
                                    text: format!("[{}]", tr!("viewer-doc-chart")),
                                    style: Style { italic: true, ..Style::default() },
                                    link: None,
                                }],
                            });
                        }
                        if !empty {
                            skip = 1;
                        }
                    }
                    "table" if !empty && frame.is_some() => table = Some(Vec::new()),
                    "table-row" if !empty => {
                        if let Some(t) = table.as_mut() {
                            t.push(Vec::new());
                        }
                    }
                    "table-cell" | "covered-table-cell" => {
                        if let Some(row) = table.as_mut().and_then(|t| t.last_mut()) {
                            row.push(Vec::new());
                        }
                    }
                    "list" if !empty => lists += 1,
                    "list-item" if !empty => item_pending = true,
                    "list-header" if !empty => item_pending = false,
                    "h" | "p" if !empty && frame.is_some() => {
                        para = Some(OPara { style: e.attr("style-name").map(str::to_string), spans: Vec::new() });
                        spans.clear();
                    }
                    "span" if !empty => spans.push(e.attr("style-name").map(str::to_string)),
                    "a" if !empty => links
                        .push(e.attr("href").filter(|h| !h.starts_with('#')).map(|h| h.chars().take(2048).collect())),
                    "s" | "tab" | "line-break" => {
                        if let Some(p) = para.as_mut() {
                            let t = match name {
                                "s" => {
                                    " ".repeat(e.attr("c").and_then(|c| c.parse::<usize>().ok()).unwrap_or(1).min(64))
                                }
                                "tab" => "\t".into(),
                                _ => "\n".into(),
                            };
                            push_text(&mut p.spans, &t, Style::default(), None);
                        }
                    }
                    _ => {}
                }
            }
            X::End { name } => match name.as_str() {
                "page" if in_page => {
                    in_page = false;
                    slides += 1;
                    if !notes.is_empty() {
                        with_notes += 1;
                    }
                    let fr = reading_order(std::mem::take(&mut frames), 1.0);
                    emit_slide(&mut doc, &mut out, std::mem::take(&mut title), fr, std::mem::take(&mut notes), false);
                    ctl.check()?;
                    if slides >= MAX_SLIDES || out.left == 0 {
                        out.truncated |= slides >= MAX_SLIDES;
                        break;
                    }
                }
                "notes" => in_notes = false,
                n if FRAMES.contains(&n) && frame_depth > 0 => {
                    frame_depth -= 1;
                    if frame_depth == 0
                        && let Some((f, class)) = frame.take()
                        && class != OClass::Skip
                        && !f.blocks.is_empty()
                    {
                        if in_notes {
                            notes.extend(f.blocks);
                        } else {
                            frames.push(f);
                        }
                    }
                }
                "table" => {
                    if let (Some(rows), Some((f, _))) = (table.take(), frame.as_mut())
                        && !rows.is_empty()
                    {
                        f.blocks.push(Block::Table { rows });
                    }
                }
                "list" => lists = lists.saturating_sub(1),
                "list-item" => item_pending = false,
                "span" => {
                    spans.pop();
                }
                "a" => {
                    links.pop();
                }
                "h" | "p" => {
                    let Some(mut p) = para.take() else { continue };
                    trim_spans(&mut p.spans);
                    let Some((f, class)) = frame.as_mut() else { continue };
                    if p.spans.is_empty() || *class == OClass::Skip {
                        continue;
                    }
                    if let Some(row) = table.as_mut().and_then(|t| t.last_mut())
                        && let Some(cell) = row.last_mut()
                    {
                        cell.push(Block::Paragraph { spans: p.spans });
                        continue;
                    }
                    if *class == OClass::Title && !in_notes {
                        if !title.is_empty() {
                            title.push(' ');
                        }
                        title.push_str(&super::spans_text(&p.spans));
                        if let Some(Block::Heading { spans, .. }) = f.blocks.last_mut() {
                            spans.push(Span { text: " ".into(), ..Span::default() });
                            spans.extend(p.spans);
                        } else {
                            f.blocks.push(Block::Heading { level: 2, spans: p.spans });
                        }
                    } else if lists > 0 && !in_notes {
                        let depth = (lists - 1).min(8) as u8;
                        let marker = if std::mem::take(&mut item_pending) {
                            default_bullet(depth).to_string()
                        } else {
                            String::new()
                        };
                        f.blocks.push(Block::ListItem { depth, marker, spans: p.spans });
                    } else {
                        f.blocks.push(Block::Paragraph { spans: p.spans });
                    }
                }
                _ => {}
            },
            X::Text(t) => {
                if let Some(p) = para.as_mut() {
                    let mut pr = styles.props(p.style.as_deref());
                    for s in &spans {
                        pr = styles.props(s.as_deref()).over(pr);
                    }
                    let link = links.iter().rev().flatten().next().cloned();
                    push_text(&mut p.spans, t, pr.style(), link.as_deref());
                }
            }
        }
    }
    drop(ev);
    finish_out(&mut doc, out, pics);
    super::odt::meta(&mut c, &mut doc);
    // ODF's page count is the slide count here: the slides fact says it.
    let pages = tr!("viewer-doc-fact-pages").to_string();
    doc.facts.retain(|(k, _)| *k != pages);
    slide_facts(&mut doc, with_notes);
    Ok(doc)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::{Cursor, Write};

    use super::*;
    use crate::formats::Input;

    pub(crate) fn zip(parts: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, body) in parts {
            w.start_file(*name, opts).unwrap();
            w.write_all(body).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    pub(crate) fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([30, 90, 200, 255]));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    const NS: &str = r#"xmlns:p="p" xmlns:a="a" xmlns:r="r" xmlns:mc="mc""#;

    fn sp(ph: &str, pos: Option<(u32, u32)>, body: &str) -> String {
        let off = pos.map(|(x, y)| format!(r#"<a:xfrm><a:off x="{x}" y="{y}"/></a:xfrm>"#)).unwrap_or_default();
        format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="s"/><p:cNvSpPr/><p:nvPr>{ph}</p:nvPr></p:nvSpPr><p:spPr>{off}</p:spPr><p:txBody><a:bodyPr/>{body}</p:txBody></p:sp>"#
        )
    }

    fn para(ppr: &str, text: &str) -> String {
        format!(r#"<a:p>{ppr}<a:r><a:rPr lang="en"/><a:t>{text}</a:t></a:r></a:p>"#)
    }

    /// A three-slide deck: bullets and reading order, a table / picture / notes slide, a
    /// hidden empty slide.
    pub(crate) fn pptx_fixture() -> Vec<u8> {
        let s1 = format!(
            r#"<p:sld {NS}><p:cSld><p:spTree>{}{}{}{}</p:spTree></p:cSld></p:sld>"#,
            sp(r#"<p:ph type="title"/>"#, None, &para("", "Welcome &amp; agenda")),
            sp(
                r#"<p:ph idx="1"/>"#,
                Some((457_200, 1_600_200)),
                &format!(
                    "{}{}{}{}{}",
                    para("", "First point"),
                    para(r#"<a:pPr lvl="1"/>"#, "Sub point"),
                    para(r#"<a:pPr><a:buNone/></a:pPr>"#, "Plain line"),
                    para(r#"<a:pPr><a:buAutoNum type="arabicParenR"/></a:pPr>"#, "One"),
                    para(r#"<a:pPr><a:buAutoNum type="arabicParenR"/></a:pPr>"#, "Two"),
                )
            ),
            sp(
                r#""#,
                Some((457_200, 900_000)),
                r#"<a:p><a:r><a:rPr b="1"><a:hlinkClick r:id="rIdL"/></a:rPr><a:t>Site</a:t></a:r></a:p>"#
            ),
            sp(r#"<p:ph type="sldNum"/>"#, None, &para("", "1")),
        );
        let s2 = format!(
            r#"<p:sld {NS}><p:cSld><p:spTree>{}
            <p:graphicFrame><p:xfrm><a:off x="0" y="1000"/></p:xfrm><a:graphic><a:graphicData><a:tbl>
              <a:tr><a:tc><a:txBody>{}</a:txBody></a:tc><a:tc><a:txBody>{}</a:txBody></a:tc></a:tr>
              <a:tr><a:tc><a:txBody>{}</a:txBody></a:tc><a:tc hMerge="1"/></a:tr>
            </a:tbl></a:graphicData></a:graphic></p:graphicFrame>
            <p:pic><p:nvPicPr><p:cNvPr id="5" name="Picture 4" descr="A blue box"/></p:nvPicPr><p:blipFill><a:blip r:embed="rIdP"/></p:blipFill><p:spPr><a:xfrm><a:off x="0" y="3000"/></a:xfrm></p:spPr></p:pic>
            <mc:AlternateContent><mc:Choice>{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent>
            </p:spTree></p:cSld></p:sld>"#,
            sp(r#"<p:ph type="title"/>"#, None, &para("", "Results")),
            para("", "Q1"),
            para("", "Q2"),
            para("", "10"),
            sp("", Some((0, 4000)), &para("", "Chosen")),
            sp("", Some((0, 4000)), &para("", "Fallback copy")),
        );
        let s3 = format!(r#"<p:sld {NS} show="0"><p:cSld><p:spTree/></p:cSld></p:sld>"#);
        let notes = format!(
            r#"<p:notes {NS}><p:cSld><p:spTree>{}{}</p:spTree></p:cSld></p:notes>"#,
            sp(r#"<p:ph type="sldImg"/>"#, None, ""),
            sp(r#"<p:ph type="body" idx="1"/>"#, None, &para("", "Mention the growth")),
        );
        let pres = format!(
            r#"<p:presentation {NS}><p:sldIdLst><p:sldId id="257" r:id="rId3"/><p:sldId id="256" r:id="rId2"/><p:sldId id="258" r:id="rId4"/></p:sldIdLst><p:sldSz cx="9144000" cy="6858000"/></p:presentation>"#
        );
        let pres_rels = r#"<Relationships><Relationship Id="rId2" Type="x/slide" Target="slides/slide2.xml"/><Relationship Id="rId3" Type="x/slide" Target="slides/slide1.xml"/><Relationship Id="rId4" Type="x/slide" Target="slides/slide3.xml"/></Relationships>"#;
        let s1_rels = r#"<Relationships><Relationship Id="rIdL" Type="x/hyperlink" Target="https://example.org/" TargetMode="External"/></Relationships>"#;
        let s2_rels = r#"<Relationships><Relationship Id="rIdP" Type="x/image" Target="../media/image1.png"/><Relationship Id="rIdN" Type="http://schemas/notesSlide" Target="../notesSlides/notesSlide1.xml"/></Relationships>"#;
        let core = r#"<cp:coreProperties xmlns:cp="cp" xmlns:dc="dc"><dc:title>Quarterly</dc:title><dc:creator>Ada</dc:creator></cp:coreProperties>"#;
        let pic = png(8, 4);
        zip(&[
            ("ppt/presentation.xml", pres.as_bytes()),
            ("ppt/_rels/presentation.xml.rels", pres_rels.as_bytes()),
            ("ppt/slides/slide1.xml", s1.as_bytes()),
            ("ppt/slides/_rels/slide1.xml.rels", s1_rels.as_bytes()),
            ("ppt/slides/slide2.xml", s2.as_bytes()),
            ("ppt/slides/_rels/slide2.xml.rels", s2_rels.as_bytes()),
            ("ppt/slides/slide3.xml", s3.as_bytes()),
            ("ppt/notesSlides/notesSlide1.xml", notes.as_bytes()),
            ("ppt/media/image1.png", &pic),
            ("docProps/core.xml", core.as_bytes()),
        ])
    }

    fn load(f: Format, data: &[u8]) -> RichDoc {
        super::super::load(f, Input::Bytes(data), &Caps::default(), &LoadCtl::default()).unwrap()
    }

    fn texts(blocks: &[Block]) -> Vec<String> {
        let mut out = Vec::new();
        for b in blocks {
            super::super::for_each_unit(b, &mut |t| out.push(t.to_string()));
        }
        out
    }

    fn fact<'a>(d: &'a RichDoc, key: &str) -> Option<&'a str> {
        d.facts.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    #[test]
    fn pptx_slides_in_order_with_bullets_tables_pictures_notes() {
        let d = load(Format::Pptx, &pptx_fixture());
        assert_eq!(d.format, Format::Pptx);
        assert_eq!(d.sections.len(), 3, "{:#?}", d.sections);
        assert!(d.is_slides());
        assert_eq!(d.sections[0].title, "Welcome & agenda");
        assert_eq!(d.sections[1].title, "Results");
        assert!(d.sections[2].hidden && !d.sections[0].hidden);
        // Slide 1: title, then the text box above the body (reading order).
        let s1 = &d.blocks[d.sections[0].block..d.sections[1].block];
        assert!(matches!(&s1[0], Block::Heading { level: 2, .. }));
        assert_eq!(texts(s1), ["Welcome & agenda", "Site", "First point", "Sub point", "Plain line", "One", "Two"]);
        let Block::Paragraph { spans } = &s1[1] else { panic!("{:?}", s1[1]) };
        assert_eq!(spans[0].link.as_deref(), Some("https://example.org/"));
        assert!(spans[0].style.bold);
        assert!(matches!(&s1[2], Block::ListItem { depth: 0, marker, .. } if marker == "•"));
        assert!(matches!(&s1[3], Block::ListItem { depth: 1, marker, .. } if marker == "◦"));
        assert!(matches!(&s1[4], Block::Paragraph { .. }));
        assert!(matches!(&s1[5], Block::ListItem { marker, .. } if marker == "1)"));
        assert!(matches!(&s1[6], Block::ListItem { marker, .. } if marker == "2)"));
        assert!(!texts(s1).iter().any(|t| t == "1"), "slide number placeholder left out");
        // Slide 2: table, picture, the AlternateContent choice only, notes last.
        let s2 = &d.blocks[d.sections[1].block..d.sections[2].block];
        let Some(Block::Table { rows }) = s2.iter().find(|b| matches!(b, Block::Table { .. })) else { panic!() };
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].len(), 2);
        assert!(s2.iter().any(|b| matches!(b, Block::Image { alt, .. } if alt == "A blue box")));
        assert_eq!(d.images.len(), 1);
        assert!(d.images[0].pixels.is_some());
        let all = texts(s2);
        assert!(all.contains(&"Chosen".to_string()) && !all.contains(&"Fallback copy".to_string()));
        let Some(Block::Quote { blocks }) = s2.last() else { panic!("{:?}", s2.last()) };
        assert_eq!(texts(blocks), [tr!("viewer-doc-speaker-notes").to_string(), "Mention the growth".into()]);
        // Slide 3: hidden and empty, still a section.
        assert_eq!(texts(&d.blocks[d.sections[2].block..]), [tr!("viewer-doc-slide-empty").to_string()]);
        // Facts and the outline.
        assert_eq!(d.title.as_deref(), Some("Quarterly"));
        assert_eq!(fact(&d, tr!("viewer-doc-fact-slides")), Some("3"));
        assert_eq!(fact(&d, tr!("viewer-doc-fact-hidden-slides")), Some("1"));
        assert_eq!(fact(&d, tr!("viewer-doc-fact-notes")), Some("1"));
        assert_eq!(fact(&d, tr!("viewer-doc-fact-author")), Some("Ada"));
        let ol = super::super::outline(&d);
        assert_eq!(ol.len(), 3);
        assert_eq!(ol[1].text, "2. Results");
        assert_eq!(ol[2].text, tr!("viewer-doc-slide-n", n = 3).to_string());
        assert_eq!(d.section_at(ol[1].block + 1), Some(1));
    }

    pub(crate) fn odp_fixture() -> Vec<u8> {
        let content = r#"<office:document-content xmlns:office="o" xmlns:draw="d" xmlns:text="t" xmlns:presentation="p" xmlns:svg="s" xmlns:table="tb" xmlns:style="st" xmlns:fo="fo" xmlns:xlink="x">
        <office:automatic-styles><style:style style:name="T1"><style:text-properties fo:font-weight="bold"/></style:style></office:automatic-styles>
        <office:body><office:presentation>
          <draw:page draw:name="page1">
            <draw:frame presentation:class="outline" svg:x="1cm" svg:y="5cm"><draw:text-box>
              <text:list><text:list-item><text:p>Alpha <text:span text:style-name="T1">bold</text:span></text:p>
                <text:list><text:list-item><text:p>Nested</text:p></text:list-item></text:list></text:list-item></text:list>
            </draw:text-box></draw:frame>
            <draw:frame presentation:class="title" svg:x="1cm" svg:y="1cm"><draw:text-box><text:p>Intro</text:p></draw:text-box></draw:frame>
            <draw:frame presentation:class="page-number"><draw:text-box><text:p>1</text:p></draw:text-box></draw:frame>
            <presentation:notes><draw:page-thumbnail/><draw:frame presentation:class="notes"><draw:text-box><text:p>Say hello</text:p></draw:text-box></draw:frame></presentation:notes>
          </draw:page>
          <draw:page draw:name="page2">
            <draw:frame svg:x="0cm" svg:y="2cm"><table:table><table:table-row><table:table-cell><text:p>a</text:p></table:table-cell><table:table-cell><text:p>b</text:p></table:table-cell></table:table-row></table:table></draw:frame>
            <draw:frame svg:x="0cm" svg:y="1cm"><draw:image xlink:href="Pictures/p.png"/></draw:frame>
            <draw:custom-shape svg:x="0cm" svg:y="9cm"><text:p>Link <text:a xlink:href="https://x.org">here</text:a></text:p></draw:custom-shape>
          </draw:page>
        </office:presentation></office:body></office:document-content>"#;
        let meta = r#"<office:document-meta xmlns:office="o" xmlns:dc="dc" xmlns:meta="m"><office:meta><dc:title>Deck</dc:title><meta:document-statistic meta:page-count="2"/></office:meta></office:document-meta>"#;
        let pic = png(4, 4);
        zip(&[("content.xml", content.as_bytes()), ("meta.xml", meta.as_bytes()), ("Pictures/p.png", &pic)])
    }

    #[test]
    fn odp_slides_lists_tables_pictures_notes() {
        let d = load(Format::Odp, &odp_fixture());
        assert_eq!(d.sections.len(), 2, "{:#?}", d.blocks);
        assert_eq!(d.sections[0].title, "Intro");
        let s1 = &d.blocks[..d.sections[1].block];
        assert_eq!(texts(s1), ["Intro", "Alpha bold", "Nested", tr!("viewer-doc-speaker-notes"), "Say hello"]);
        assert!(
            matches!(&s1[1], Block::ListItem { depth: 0, marker, spans } if marker == "•" && spans.iter().any(|s| s.style.bold))
        );
        assert!(matches!(&s1[2], Block::ListItem { depth: 1, .. }));
        let s2 = &d.blocks[d.sections[1].block..];
        assert!(matches!(&s2[0], Block::Image { .. }), "picture above the table: {s2:?}");
        assert!(matches!(&s2[1], Block::Table { .. }));
        let Block::Paragraph { spans } = &s2[2] else { panic!() };
        assert_eq!(spans.last().and_then(|s| s.link.as_deref()), Some("https://x.org"));
        assert_eq!(d.title.as_deref(), Some("Deck"));
        assert_eq!(fact(&d, tr!("viewer-doc-fact-slides")), Some("2"));
        assert_eq!(fact(&d, tr!("viewer-doc-fact-pages")), None);
    }

    #[test]
    fn hostile_decks_fail_cleanly() {
        let caps = Caps::default();
        let ctl = LoadCtl::default();
        assert!(load_pptx(b"not a zip", &caps, &ctl).is_err());
        assert!(load_pptx(&zip(&[("x", b"y")]), &caps, &ctl).is_err(), "no slides");
        assert!(load_odp(&zip(&[("x", b"y")]), &caps, &ctl).is_err(), "no content.xml");
        // Broken XML and junk numbers.
        let bad = zip(&[(
            "ppt/slides/slide1.xml",
            br#"<p:sld><p:sp><p:txBody><a:p><a:pPr lvl="99999"><a:buAutoNum type="??" startAt="-5"/></a:pPr><a:r><a:t>x"#,
        )]);
        let d = load_pptx(&bad, &caps, &ctl).unwrap();
        assert_eq!(d.sections.len(), 1);
        // The block cap holds.
        let many: String = (0..50).map(|i| para("", &format!("p{i}"))).collect();
        let big = zip(&[("ppt/slides/slide1.xml", format!("<p:sld>{}</p:sld>", sp("", None, &many)).as_bytes())]);
        let small = Caps { max_entities: 10, ..Caps::default() };
        let d = load_pptx(&big, &small, &ctl).unwrap();
        assert!(d.blocks.len() <= 10);
        assert!(!d.warnings.is_empty());
        // Cancellation.
        let stale = || true;
        assert!(matches!(load_pptx(&pptx_fixture(), &caps, &LoadCtl::new(&stale)), Err(LoadError::Cancelled)));
    }
}
