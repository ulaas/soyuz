//! EPUB 2 / 3 → [`RichDoc`].
//!
//! `META-INF/container.xml` names the OPF package; its manifest and spine give the
//! reading order. Every spine document (XHTML) becomes a [`Section`] of kind
//! [`SectionKind::Chapter`] with its blocks: headings, paragraphs (HTML whitespace
//! collapsed), nested lists with their markers, block quotes, preformatted text, tables,
//! pictures (through the document's picture budget), rules and inline styles; scripts,
//! styles and page-break markers are left out. The EPUB 3 nav document or the EPUB 2 NCX
//! becomes the outline ([`RichDoc::toc`]), pointing at chapter starts or at the element
//! with the fragment id. Metadata (title, authors, language, publisher, date) become facts;
//! the cover picture leads the book when no chapter shows it.
//!
//! The container is a zip read in place (part names are only looked up, never written
//! anywhere), every part is size-capped, the XML events of the whole book share one
//! budget (`[viewers] max_entities`), and no XML entity is expanded beyond the predefined
//! and character ones.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;

use super::docx::{event_cap, part_cap};
use super::{
    Block, Flow, OutlineItem, Pictures, RichDoc, Section, SectionKind, Span, Style, clean_text, default_bullet,
    letters, roman, trim_spans,
};
use crate::formats::{Caps, Format, LoadCtl, LoadError};
use crate::services::preview_office::{Container, resolve};
use crate::services::preview_xml::{self, X};

/// Spine documents read per book.
pub const MAX_CHAPTERS: usize = 10_000;
/// Table of contents entries kept.
const MAX_TOC: usize = 5_000;
/// Most events between cancellation checks.
const CHECK_EVERY: usize = 4096;

type Zip<'a> = Container<Cursor<&'a [u8]>>;

fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A link target inside the book: (part path, fragment). `None`: an external or
/// unusable reference.
fn target(base_dir: &str, href: &str) -> Option<(String, Option<String>)> {
    let href = href.trim();
    if href.is_empty() || href.contains("://") || href.starts_with("data:") || href.starts_with("mailto:") {
        return None;
    }
    let (path, frag) = match href.split_once('#') {
        Some((p, f)) => (p, Some(percent_decode(f))),
        None => (href, None),
    };
    let path = path.split('?').next().unwrap_or("");
    let full = if path.is_empty() { String::new() } else { resolve(base_dir, &percent_decode(path)) };
    Some((full, frag.filter(|f| !f.is_empty())))
}

/// Metadata text for display (whitespace collapsed, controls removed, capped).
fn meta_text(s: &str) -> Option<String> {
    let t = clean_text(s).split_whitespace().collect::<Vec<_>>().join(" ");
    (!t.is_empty()).then(|| t.chars().take(300).collect())
}

struct Item {
    id: String,
    path: String,
    media: String,
    props: String,
}

/// One table of contents entry before it is placed: depth, title, (path, fragment).
struct TocRef {
    depth: u8,
    title: String,
    path: String,
    frag: Option<String>,
}

/// EPUB 3 `<nav epub:type="toc">`: nested `ol / li / a`.
fn nav_toc(ev: &[X], base: &str) -> Vec<TocRef> {
    let mut out = Vec::new();
    let mut in_toc = false;
    let mut nav_depth = 0usize;
    let mut ol_depth = 0usize;
    let mut i = 0;
    while i < ev.len() && out.len() < MAX_TOC {
        let e = &ev[i];
        match e {
            X::Start { name, empty: false, .. } if name == "nav" => {
                if in_toc {
                    nav_depth += 1;
                } else if e.attr("type").is_some_and(|t| t.split_whitespace().any(|t| t == "toc")) {
                    in_toc = true;
                    nav_depth = 0;
                }
            }
            X::End { name } if name == "nav" && in_toc => {
                if nav_depth == 0 {
                    break;
                }
                nav_depth -= 1;
            }
            X::Start { name, empty: false, .. } if in_toc && name == "ol" => ol_depth += 1,
            X::End { name } if in_toc && name == "ol" => ol_depth = ol_depth.saturating_sub(1),
            X::Start { name, .. } if in_toc && name == "a" && ol_depth > 0 => {
                let href = e.attr("href").and_then(|h| target(base, h));
                let (t, next) = preview_xml::text_until_end(ev, i);
                if let (Some(t), Some((path, frag))) = (meta_text(&t), href) {
                    out.push(TocRef { depth: (ol_depth - 1).min(5) as u8, title: t, path, frag });
                }
                i = next;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// EPUB 2 NCX: nested `navPoint / navLabel / text` + `content src`.
fn ncx_toc(ev: &[X], base: &str) -> Vec<TocRef> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    // The open navPoints' labels waiting for their `content`.
    let mut label: Option<(u8, String)> = None;
    let mut i = 0;
    while i < ev.len() && out.len() < MAX_TOC {
        match &ev[i] {
            X::Start { name, empty: false, .. } if name == "navPoint" => depth += 1,
            X::End { name } if name == "navPoint" => depth = depth.saturating_sub(1),
            X::Start { name, .. } if name == "text" && depth > 0 => {
                let (t, next) = preview_xml::text_until_end(ev, i);
                label = meta_text(&t).map(|t| ((depth - 1).min(5) as u8, t));
                i = next;
                continue;
            }
            e @ X::Start { name, .. } if name == "content" && depth > 0 => {
                if let (Some((d, t)), Some((path, frag))) = (label.take(), e.attr("src").and_then(|s| target(base, s)))
                {
                    out.push(TocRef { depth: d, title: t, path, frag });
                }
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// The book's metadata from the OPF.
#[derive(Default)]
struct Meta {
    title: Option<String>,
    authors: Vec<String>,
    language: Option<String>,
    publisher: Option<String>,
    date: Option<String>,
}

/// The package: metadata, manifest, spine (manifest ids), NCX id, EPUB 2 cover id.
struct Package {
    meta: Meta,
    items: Vec<Item>,
    spine: Vec<String>,
    ncx: Option<String>,
    cover: Option<String>,
}

fn package(opf: &str, base: &str) -> Package {
    let ev = preview_xml::events(opf, 400_000);
    let mut p = Package { meta: Meta::default(), items: Vec::new(), spine: Vec::new(), ncx: None, cover: None };
    let mut in_meta = false;
    for (i, e) in ev.iter().enumerate() {
        match e {
            X::Start { name, empty, .. } => match name.as_str() {
                "metadata" => in_meta = !empty,
                "title" if in_meta && p.meta.title.is_none() => {
                    p.meta.title = meta_text(&preview_xml::text_until_end(&ev, i).0)
                }
                "creator" if in_meta && p.meta.authors.len() < 20 => {
                    if let Some(a) = meta_text(&preview_xml::text_until_end(&ev, i).0) {
                        p.meta.authors.push(a);
                    }
                }
                "language" if in_meta && p.meta.language.is_none() => {
                    p.meta.language = meta_text(&preview_xml::text_until_end(&ev, i).0)
                }
                "publisher" if in_meta && p.meta.publisher.is_none() => {
                    p.meta.publisher = meta_text(&preview_xml::text_until_end(&ev, i).0)
                }
                "date" if in_meta && p.meta.date.is_none() => {
                    p.meta.date = meta_text(&preview_xml::text_until_end(&ev, i).0)
                }
                "meta" if in_meta && e.attr("name") == Some("cover") => {
                    p.cover = e.attr("content").map(str::to_string);
                }
                "item" => {
                    let href = e.attr("href").unwrap_or("");
                    p.items.push(Item {
                        id: e.attr("id").unwrap_or("").to_string(),
                        path: target(base, href).map(|t| t.0).unwrap_or_default(),
                        media: e.attr("media-type").unwrap_or("").to_ascii_lowercase(),
                        props: e.attr("properties").unwrap_or("").to_string(),
                    })
                }
                "spine" => p.ncx = e.attr("toc").map(str::to_string),
                "itemref" if p.spine.len() < MAX_CHAPTERS * 2 => {
                    if let Some(id) = e.attr("idref") {
                        p.spine.push(id.to_string());
                    }
                }
                _ => {}
            },
            X::End { name } if name == "metadata" => in_meta = false,
            _ => {}
        }
    }
    p
}

/// `META-INF/encryption.xml` lists resources encrypted with something other than font
/// obfuscation (DRM).
fn drm(c: &mut Zip<'_>) -> bool {
    let Some(xml) = c.text("META-INF/encryption.xml") else { return false };
    preview_xml::events(&xml, 100_000).iter().any(|e| {
        e.is_start("EncryptionMethod")
            && e.attr("Algorithm")
                .is_some_and(|a| !a.contains("idpf.org/2008/embedding") && !a.contains("ns.adobe.com/pdf/enc"))
    })
}

pub fn load(data: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<RichDoc, LoadError> {
    let mut c = Container::new(Cursor::new(data), part_cap(caps)).map_err(LoadError::Malformed)?;
    let container = c
        .text("META-INF/container.xml")
        .ok_or_else(|| LoadError::Malformed(tr!("services-epub-no-container").to_string()))?;
    let opf_path = preview_xml::events(&container, 10_000)
        .iter()
        .find(|e| e.is_start("rootfile"))
        .and_then(|e| e.attr("full-path").map(|p| percent_decode(p.trim_start_matches('/'))))
        .ok_or_else(|| LoadError::Malformed(tr!("services-epub-no-package").to_string()))?;
    let opf =
        c.text(&opf_path).ok_or_else(|| LoadError::Malformed(tr!("services-epub-package-unreadable").to_string()))?;
    let base = dir_of(&opf_path).to_string();
    let pkg = package(&opf, &base);
    drop(opf);
    ctl.check()?;
    let mut doc = RichDoc::new(Format::Epub);
    if drm(&mut c) {
        doc.warnings.push(tr!("viewer-doc-warn-drm").to_string());
    }
    let by_id: HashMap<&str, &Item> = pkg.items.iter().map(|it| (it.id.as_str(), it)).collect();

    // Table of contents: the nav document first, then the NCX.
    let mut toc: Vec<TocRef> = Vec::new();
    if let Some(nav) = pkg.items.iter().find(|it| it.props.split_whitespace().any(|p| p == "nav"))
        && let Some(x) = c.text(&nav.path)
    {
        toc = nav_toc(&preview_xml::events(&x, 400_000), dir_of(&nav.path));
    }
    if toc.is_empty() {
        let ncx = pkg
            .ncx
            .as_deref()
            .and_then(|id| by_id.get(id).copied())
            .or_else(|| pkg.items.iter().find(|it| it.media == "application/x-dtbncx+xml"));
        if let Some(n) = ncx
            && let Some(x) = c.text(&n.path)
        {
            toc = ncx_toc(&preview_xml::events(&x, 400_000), dir_of(&n.path));
        }
    }
    let wanted: HashSet<(String, String)> =
        toc.iter().filter_map(|t| t.frag.clone().map(|f| (t.path.clone(), f))).collect();

    // Chapters in spine order (each document once).
    let mut seen = HashSet::new();
    let spine: Vec<&Item> = pkg
        .spine
        .iter()
        .filter_map(|id| by_id.get(id.as_str()).copied())
        .filter(|it| !it.path.is_empty() && seen.insert(it.path.clone()))
        .filter(|it| it.media.is_empty() || it.media.contains("html") || it.media.contains("xml"))
        .take(MAX_CHAPTERS)
        .collect();
    if spine.is_empty() {
        return Err(LoadError::Malformed(tr!("viewer-doc-no-chapters").to_string()));
    }
    let mut flow = Flow::new(caps);
    let mut pics = Pictures::new();
    let mut ids: HashMap<(String, String), usize> = HashMap::new();
    let mut chapter_start: HashMap<String, usize> = HashMap::new();
    let mut used_images: HashSet<String> = HashSet::new();
    let mut events_left = event_cap(caps);
    let mut truncated = false;
    for it in &spine {
        ctl.check()?;
        if events_left == 0 {
            truncated = true;
            break;
        }
        let Some(x) = c.text(&it.path) else { continue };
        let ev = preview_xml::events(&x, events_left);
        drop(x);
        events_left = events_left.saturating_sub(ev.len());
        let start = flow.top_len();
        let mut conv = Html {
            flow: &mut flow,
            pics: &mut pics,
            c: &mut c,
            dir: dir_of(&it.path).to_string(),
            path: it.path.clone(),
            wanted: &wanted,
            ids: &mut ids,
            used: &mut used_images,
            st: State::default(),
        };
        conv.run(&ev, ctl)?;
        drop(ev);
        flow.close_tables();
        let end = flow.top_len();
        if end > start {
            chapter_start.insert(it.path.clone(), start);
            let title = toc.iter().find(|t| t.path == it.path).map(|t| t.title.clone()).unwrap_or_default();
            doc.sections.push(Section { kind: SectionKind::Chapter, title, block: start, hidden: false });
        }
        if flow.truncated {
            break;
        }
    }
    let (mut blocks, flow_trunc) = flow.finish();
    if truncated || flow_trunc {
        doc.warnings.push(tr!("viewer-doc-warn-truncated").to_string());
    }
    // Chapters without a TOC title take their first heading.
    for s in doc.sections.iter_mut() {
        if s.title.is_empty() {
            s.title = blocks[s.block.min(blocks.len())..]
                .iter()
                .take(12)
                .find_map(|b| match b {
                    Block::Heading { spans, .. } => meta_text(&super::spans_text(spans)),
                    _ => None,
                })
                .unwrap_or_default();
        }
    }
    // The outline: TOC entries placed on their chapter or fragment.
    doc.toc = toc
        .iter()
        .filter_map(|t| {
            let block = t
                .frag
                .as_ref()
                .and_then(|f| ids.get(&(t.path.clone(), f.clone())).copied())
                .or_else(|| chapter_start.get(&t.path).copied())?;
            Some(OutlineItem { level: t.depth + 1, text: t.title.clone(), block })
        })
        .collect();
    // The cover picture, when no chapter shows it.
    let cover = pkg
        .items
        .iter()
        .find(|it| it.props.split_whitespace().any(|p| p == "cover-image"))
        .or_else(|| pkg.cover.as_deref().and_then(|id| by_id.get(id).copied()))
        .filter(|it| it.media.starts_with("image/"));
    if let Some(cv) = cover
        && !used_images.contains(&cv.path)
        && !blocks.is_empty()
        && let Some(bytes) = c.bytes(&cv.path)
        && let Some(index) = pics.add(cv.path.rsplit('/').next().unwrap_or(""), &bytes)
        && pics.images[index].pixels.is_some()
    {
        blocks.insert(0, Block::Image { index, alt: tr!("viewer-doc-cover").to_string() });
        // The cover stands before the first chapter's header.
        for s in &mut doc.sections {
            s.block += 1;
        }
        for t in &mut doc.toc {
            t.block += 1;
        }
    }
    doc.blocks = blocks;
    doc.images = pics.images;
    if pics.skipped {
        doc.warnings.push(tr!("viewer-doc-warn-pictures").to_string());
    }
    // Facts.
    let m = pkg.meta;
    let facts = [
        (tr!("viewer-doc-fact-title"), m.title.clone()),
        (tr!("viewer-doc-fact-author"), (!m.authors.is_empty()).then(|| m.authors.join(", "))),
        (tr!("viewer-doc-fact-language"), m.language),
        (tr!("viewer-doc-fact-publisher"), m.publisher),
        (tr!("viewer-doc-fact-published"), m.date),
    ];
    for (k, v) in facts {
        if let Some(v) = v {
            doc.facts.push((k.to_string(), v));
        }
    }
    let chapters = doc.sections.len();
    doc.facts.push((tr!("viewer-doc-fact-chapters").to_string(), chapters.to_string()));
    doc.title = m.title;
    Ok(doc)
}

// ---- XHTML → blocks -----------------------------------------------------------------

/// What the paragraph being collected becomes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Kind {
    #[default]
    Para,
    Heading(u8),
    Pre,
}

/// An open list: ordered, its number style, the next number.
struct List {
    ordered: bool,
    style: String,
    next: u32,
}

/// An open inline element and what it sets.
struct Inline {
    name: String,
    style: Style,
    link: Option<String>,
    set_link: bool,
}

#[derive(Default)]
struct State {
    in_body: bool,
    kind: Kind,
    spans: Vec<Span>,
    /// The last character collected was a (collapsed) space.
    space: bool,
    pre: usize,
    quote: usize,
    /// The quote opened since its last block: the next block starts a new quote.
    quote_fresh: bool,
    lists: Vec<List>,
    /// The marker of the list item whose first paragraph is not out yet.
    marker: Option<String>,
    inline: Vec<Inline>,
    skip: usize,
}

struct Html<'a, 'z> {
    flow: &'a mut Flow,
    pics: &'a mut Pictures,
    c: &'a mut Zip<'z>,
    dir: String,
    path: String,
    wanted: &'a HashSet<(String, String)>,
    ids: &'a mut HashMap<(String, String), usize>,
    used: &'a mut HashSet<String>,
    st: State,
}

fn heading_level(name: &str) -> Option<u8> {
    let b = name.as_bytes();
    (b.len() == 2 && b[0] == b'h' && (b'1'..=b'6').contains(&b[1])).then(|| b[1] - b'0')
}

const BLOCKS: &[&str] = &[
    "p",
    "div",
    "section",
    "article",
    "aside",
    "header",
    "footer",
    "main",
    "nav",
    "figure",
    "figcaption",
    "address",
    "center",
    "dl",
    "dt",
    "dd",
    "caption",
    "body",
    "hgroup",
    "details",
    "summary",
    "form",
    "fieldset",
    "legend",
];

/// The marker of item `n` of a list.
fn list_marker(l: &List, n: u32, depth: u8) -> String {
    if !l.ordered {
        return default_bullet(depth).to_string();
    }
    let body = match l.style.as_str() {
        "a" | "lower-alpha" | "lower-latin" => letters(n),
        "A" | "upper-alpha" | "upper-latin" => letters(n).to_uppercase(),
        "i" | "lower-roman" => roman(n),
        "I" | "upper-roman" => roman(n).to_uppercase(),
        _ => n.to_string(),
    };
    format!("{body}.")
}

impl Html<'_, '_> {
    fn style(&self) -> (Style, Option<String>) {
        let mut s = Style::default();
        let mut link = None;
        for i in &self.st.inline {
            s.bold |= i.style.bold;
            s.italic |= i.style.italic;
            s.underline |= i.style.underline;
            s.strike |= i.style.strike;
            s.code |= i.style.code;
            s.superscript |= i.style.superscript;
            s.subscript |= i.style.subscript;
            if i.set_link {
                link = i.link.clone();
            }
        }
        if self.st.pre > 0 {
            s.code = true;
        }
        (s, link)
    }

    /// Collect text (whitespace collapsed outside `pre`).
    fn text(&mut self, t: &str) {
        if !self.st.in_body || self.st.skip > 0 {
            return;
        }
        let (style, link) = self.style();
        let text: String = if self.st.pre > 0 {
            t.to_string()
        } else {
            let mut out = String::with_capacity(t.len());
            for ch in t.chars() {
                if ch.is_whitespace() && ch != '\u{a0}' {
                    if !self.st.space && !(self.st.spans.is_empty() && out.is_empty()) {
                        out.push(' ');
                    }
                    self.st.space = true;
                } else {
                    out.push(ch);
                    self.st.space = false;
                }
            }
            out
        };
        super::push_text(&mut self.st.spans, &text, style, link.as_deref());
    }

    /// Close the paragraph being collected into a block.
    fn flush(&mut self) {
        let mut spans = std::mem::take(&mut self.st.spans);
        self.st.space = false;
        let kind = self.st.kind;
        if kind == Kind::Pre {
            let text: String = spans.iter().map(|s| s.text.as_str()).collect();
            let text = text.trim_matches('\n').to_string();
            if !text.trim().is_empty() {
                self.emit(Block::Code { text });
            }
            return;
        }
        trim_spans(&mut spans);
        if spans.is_empty() {
            return;
        }
        let block = match kind {
            Kind::Heading(level) => Block::Heading { level, spans },
            _ if !self.st.lists.is_empty() => {
                let depth = (self.st.lists.len() - 1).min(8) as u8;
                Block::ListItem { depth, marker: self.st.marker.take().unwrap_or_default(), spans }
            }
            _ => Block::Paragraph { spans },
        };
        self.emit(block);
    }

    /// Add a block (into the open quote, if any).
    fn emit(&mut self, b: Block) {
        if self.st.quote > 0 {
            if !self.st.quote_fresh
                && let Some(Block::Quote { blocks }) = self.flow.last_mut()
                && blocks.len() < 10_000
            {
                blocks.push(b);
                return;
            }
            self.st.quote_fresh = false;
            self.flow.push(Block::Quote { blocks: vec![b] });
        } else {
            self.flow.push(b);
        }
    }

    fn image(&mut self, src: &str, alt: &str) {
        let Some((path, _)) = target(&self.dir, src) else { return };
        if path.is_empty() {
            return;
        }
        let Some(bytes) = self.c.bytes(&path) else { return };
        let file = path.rsplit('/').next().unwrap_or(&path).to_string();
        if let Some(index) = self.pics.add(&file, &bytes) {
            self.used.insert(path);
            let alt = alt.trim();
            let alt = if alt.is_empty() { file } else { alt.chars().take(300).collect() };
            self.flush();
            self.emit(Block::Image { index, alt });
        }
    }

    fn start(&mut self, e: &X, name: &str, empty: bool) {
        if !self.st.in_body {
            if name == "body" && !empty {
                self.st.in_body = true;
            }
            return;
        }
        if let Some(id) = e.attr("id") {
            let key = (self.path.clone(), id.to_string());
            if self.wanted.contains(&key) {
                // A block-level element flushes first: the index is its own.
                if BLOCKS.contains(&name) || heading_level(name).is_some() || matches!(name, "li" | "table" | "pre") {
                    self.flush();
                }
                self.ids.entry(key).or_insert(self.flow.top_len());
            }
        }
        let is_type = |t: &str| e.attr("type").is_some_and(|v| v.split_whitespace().any(|x| x == t));
        match name {
            "script" | "style" | "head" | "template" | "noscript" | "video" | "audio" | "object" | "iframe"
            | "math"
                if !empty =>
            {
                self.st.skip = 1
            }
            "span" | "div" if is_type("pagebreak") && !empty => self.st.skip = 1,
            n if heading_level(n).is_some() => {
                self.flush();
                if !empty {
                    self.st.kind = Kind::Heading(heading_level(n).unwrap_or(1));
                }
            }
            "pre" => {
                self.flush();
                if !empty {
                    self.st.pre += 1;
                    self.st.kind = Kind::Pre;
                }
            }
            "blockquote" => {
                self.flush();
                if !empty {
                    self.st.quote += 1;
                    self.st.quote_fresh = true;
                }
            }
            "ul" | "ol" | "menu" => {
                self.flush();
                if !empty && self.st.lists.len() < 64 {
                    let start = e.attr("start").and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(1).min(1_000_000);
                    let style = e.attr("type").unwrap_or("").to_string();
                    self.st.lists.push(List { ordered: name == "ol", style, next: start });
                }
            }
            "li" => {
                self.flush();
                let depth = self.st.lists.len().saturating_sub(1).min(8) as u8;
                if let Some(l) = self.st.lists.last_mut() {
                    let n = e.attr("value").and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(l.next);
                    l.next = n.saturating_add(1);
                    self.st.marker = Some(list_marker(l, n, depth));
                }
                self.st.kind = Kind::Para;
            }
            "table" => {
                self.flush();
                if !empty {
                    self.flow.open_table();
                }
            }
            "tr" => {
                self.flush();
                if !empty {
                    self.flow.open_row();
                }
            }
            "td" | "th" => {
                self.flush();
                self.flow.open_cell();
                if empty {
                    self.flow.close_cell();
                } else if name == "th" {
                    self.st.inline.push(Inline {
                        name: "th".into(),
                        style: Style { bold: true, ..Style::default() },
                        link: None,
                        set_link: false,
                    });
                }
            }
            "br" => {
                let (style, link) = self.style();
                super::push_text(&mut self.st.spans, "\n", style, link.as_deref());
                self.st.space = true;
            }
            "hr" => {
                self.flush();
                self.emit(Block::Rule);
            }
            "img" => {
                let src = e.attr("src").unwrap_or("").to_string();
                let alt = e.attr("alt").unwrap_or("").to_string();
                self.image(&src, &alt);
            }
            "image" => {
                let src = e.attr("href").unwrap_or("").to_string();
                self.image(&src, "");
            }
            n if BLOCKS.contains(&n) => {
                self.flush();
                if !empty && !matches!(self.st.kind, Kind::Pre) {
                    self.st.kind = Kind::Para;
                }
            }
            _ if empty => {}
            "a" => {
                let link = e.attr("href").map(str::trim).filter(|h| {
                    let l = h.to_ascii_lowercase();
                    l.starts_with("http://") || l.starts_with("https://") || l.starts_with("mailto:")
                });
                self.st.inline.push(Inline {
                    name: "a".into(),
                    style: Style::default(),
                    link: link.map(|l| l.chars().take(2048).collect()),
                    set_link: link.is_some(),
                });
            }
            n => {
                let mut s = Style::default();
                match n {
                    "b" | "strong" => s.bold = true,
                    "i" | "em" | "cite" | "dfn" | "var" => s.italic = true,
                    "u" | "ins" => s.underline = true,
                    "s" | "strike" | "del" => s.strike = true,
                    "code" | "tt" | "kbd" | "samp" => s.code = true,
                    "sup" => s.superscript = true,
                    "sub" => s.subscript = true,
                    _ => {
                        let css = e.attr("style").unwrap_or("").to_ascii_lowercase();
                        s.bold = css.contains("font-weight:bold") || css.contains("font-weight: bold");
                        s.italic = css.contains("font-style:italic") || css.contains("font-style: italic");
                    }
                }
                if self.st.inline.len() < 256 {
                    self.st.inline.push(Inline { name: n.to_string(), style: s, link: None, set_link: false });
                }
            }
        }
    }

    fn end(&mut self, name: &str) {
        if !self.st.in_body {
            return;
        }
        match name {
            "body" => {
                self.flush();
                self.st.in_body = false;
            }
            n if heading_level(n).is_some() => {
                self.flush();
                self.st.kind = Kind::Para;
            }
            "pre" => {
                self.flush();
                self.st.pre = self.st.pre.saturating_sub(1);
                self.st.kind = Kind::Para;
            }
            "blockquote" => {
                self.flush();
                self.st.quote = self.st.quote.saturating_sub(1);
                self.st.quote_fresh = self.st.quote > 0;
            }
            "ul" | "ol" | "menu" => {
                self.flush();
                self.st.lists.pop();
                self.st.marker = None;
            }
            "li" => {
                self.flush();
                self.st.marker = None;
            }
            "td" | "th" => {
                self.flush();
                if name == "th"
                    && let Some(pos) = self.st.inline.iter().rposition(|i| i.name == "th")
                {
                    self.st.inline.truncate(pos);
                }
                self.flow.close_cell();
            }
            "tr" => {
                self.flush();
                self.flow.close_row();
            }
            "table" => {
                self.flush();
                self.flow.close_table();
            }
            n if BLOCKS.contains(&n) => {
                self.flush();
                if self.st.kind != Kind::Pre {
                    self.st.kind = Kind::Para;
                }
            }
            n => {
                if let Some(pos) = self.st.inline.iter().rposition(|i| i.name == n) {
                    self.st.inline.truncate(pos);
                }
            }
        }
    }

    fn run(&mut self, ev: &[X], ctl: &LoadCtl<'_>) -> Result<(), LoadError> {
        for (n, e) in ev.iter().enumerate() {
            if n % CHECK_EVERY == 0 {
                ctl.check()?;
            }
            if self.st.skip > 0 {
                match e {
                    X::Start { empty: false, .. } => self.st.skip += 1,
                    X::End { .. } => self.st.skip -= 1,
                    _ => {}
                }
                continue;
            }
            match e {
                X::Start { name, empty, .. } => {
                    let lower = name.to_ascii_lowercase();
                    self.start(e, &lower, *empty);
                }
                X::End { name } => self.end(&name.to_ascii_lowercase()),
                X::Text(t) => self.text(t),
            }
        }
        self.flush();
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::formats::Input;
    use crate::formats::richdoc::slides::tests::{png, zip};

    const CONTAINER: &str = r#"<container><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;

    /// An EPUB 3 book: nav TOC with a fragment, two chapters, a cover picture, lists,
    /// a quote, a table, code, a picture, links.
    pub(crate) fn epub_fixture() -> Vec<u8> {
        let opf = r#"<package version="3.0" xmlns:dc="dc"><metadata>
            <dc:title>The  Book</dc:title><dc:creator>Jane Doe</dc:creator><dc:creator>John Roe</dc:creator>
            <dc:language>en</dc:language><dc:publisher>Press</dc:publisher><dc:date>2020-01-01</dc:date></metadata>
            <manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
            <item id="cv" href="images/cover%20art.png" media-type="image/png" properties="cover-image"/>
            <item id="fig" href="images/fig.png" media-type="image/png"/>
            <item id="c1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
            <item id="c2" href="text/ch2.xhtml" media-type="application/xhtml+xml"/>
            <item id="css" href="style.css" media-type="text/css"/></manifest>
            <spine><itemref idref="c1"/><itemref idref="c2"/><itemref idref="c1"/><itemref idref="missing"/></spine></package>"#;
        let nav = r#"<html xmlns:epub="e"><body><nav epub:type="toc"><ol>
            <li><a href="text/ch1.xhtml">Opening</a><ol><li><a href="text/ch1.xhtml#later">Later on</a></li></ol></li>
            <li><a href="text/ch2.xhtml">Second</a></li></ol></nav></body></html>"#;
        let ch1 = r#"<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>x</title><style>p{}</style></head>
            <body><h1>Chapter   One</h1>
            <p>Some <b>bold</b>
               and <em>soft</em> text with a <a href="https://example.org">link</a> and <a href="ch2.xhtml">inner</a>.</p>
            <script>alert(1)</script>
            <ul><li>apple</li><li>pear<ol start="3" type="a"><li>deep</li></ol></li></ul>
            <blockquote><p>Quoted one</p><p>Quoted two</p></blockquote>
            <span epub:type="pagebreak" title="5">5</span>
            <h2 id="later">Later</h2><pre>fn main() {
    x();
}</pre>
            <table><tr><th>K</th><th>V</th></tr><tr><td>a</td><td>1</td></tr></table>
            <p><img src="../images/fig.png" alt="A figure"/></p><hr/>
            <div>Loose text<br/>next line</div></body></html>"#;
        let ch2 = r#"<html><body><h2>Two</h2><p>The end.</p></body></html>"#;
        let cover = png(6, 9);
        let fig = png(3, 3);
        zip(&[
            ("mimetype", b"application/epub+zip"),
            ("META-INF/container.xml", CONTAINER.as_bytes()),
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/nav.xhtml", nav.as_bytes()),
            ("OEBPS/text/ch1.xhtml", ch1.as_bytes()),
            ("OEBPS/text/ch2.xhtml", ch2.as_bytes()),
            ("OEBPS/images/cover art.png", &cover),
            ("OEBPS/images/fig.png", &fig),
        ])
    }

    fn load_book(data: &[u8]) -> RichDoc {
        super::super::load(Format::Epub, Input::Bytes(data), &Caps::default(), &LoadCtl::default()).unwrap()
    }

    fn texts(blocks: &[Block]) -> Vec<String> {
        let mut out = Vec::new();
        for b in blocks {
            super::super::for_each_unit(b, &mut |t| out.push(t.to_string()));
        }
        out
    }

    #[test]
    fn epub3_chapters_blocks_toc_and_facts() {
        let d = load_book(&epub_fixture());
        assert_eq!(d.format, Format::Epub);
        assert_eq!(d.sections.len(), 2, "each spine document once: {:#?}", d.sections);
        assert!(!d.is_slides());
        assert_eq!(d.sections[0].title, "Opening");
        assert_eq!(d.sections[1].title, "Second");
        assert_eq!(d.sections[0].block, 1, "after the cover");
        // The cover leads (no chapter shows it).
        assert!(matches!(&d.blocks[0], Block::Image { alt, .. } if alt.as_str() == tr!("viewer-doc-cover")));
        assert_eq!(d.images.len(), 2);
        let ch1 = &d.blocks[d.sections[0].block..d.sections[1].block];
        assert!(matches!(&ch1[0], Block::Heading { level: 1, .. }));
        let t = texts(ch1);
        assert_eq!(t[0], "Chapter One");
        assert_eq!(t[1], "Some bold and soft text with a link and inner.");
        assert!(!t.iter().any(|x| x.contains("alert")), "scripts are dropped");
        assert!(!t.iter().any(|x| x == "5"), "page-break markers are dropped");
        let Block::Paragraph { spans } = &ch1[1] else { panic!("{:?}", ch1[1]) };
        assert!(spans.iter().any(|s| s.style.bold && s.text == "bold"));
        assert!(spans.iter().any(|s| s.style.italic && s.text == "soft"));
        assert_eq!(
            spans.iter().find(|s| s.text == "link").and_then(|s| s.link.as_deref()),
            Some("https://example.org")
        );
        assert!(spans.iter().find(|s| s.text.contains("inner")).is_some_and(|s| s.link.is_none()));
        assert!(matches!(&ch1[2], Block::ListItem { depth: 0, marker, .. } if marker == "•"));
        assert!(matches!(&ch1[4], Block::ListItem { depth: 1, marker, .. } if marker == "c."));
        let Some(Block::Quote { blocks }) = ch1.iter().find(|b| matches!(b, Block::Quote { .. })) else { panic!() };
        assert_eq!(texts(blocks), ["Quoted one", "Quoted two"]);
        assert!(ch1.iter().any(|b| matches!(b, Block::Code { text } if text == "fn main() {\n    x();\n}")));
        let Some(Block::Table { rows }) = ch1.iter().find(|b| matches!(b, Block::Table { .. })) else { panic!() };
        assert_eq!(rows.len(), 2);
        assert!(ch1.iter().any(|b| matches!(b, Block::Image { alt, .. } if alt == "A figure")));
        assert!(ch1.iter().any(|b| matches!(b, Block::Rule)));
        assert!(t.contains(&"Loose text\nnext line".to_string()), "{t:?}");
        // The TOC is the outline, the fragment on its heading.
        let ol = super::super::outline(&d);
        assert_eq!(
            ol.iter().map(|o| (o.level, o.text.as_str())).collect::<Vec<_>>(),
            [(1, "Opening"), (2, "Later on"), (1, "Second")]
        );
        assert!(matches!(&d.blocks[ol[1].block], Block::Heading { spans, .. } if spans[0].text == "Later"));
        assert_eq!(ol[2].block, d.sections[1].block);
        // Facts.
        let fact = |k: &str| d.facts.iter().find(|(f, _)| f == k).map(|(_, v)| v.clone());
        assert_eq!(d.title.as_deref(), Some("The Book"));
        assert_eq!(fact(tr!("viewer-doc-fact-author")).as_deref(), Some("Jane Doe, John Roe"));
        assert_eq!(fact(tr!("viewer-doc-fact-language")).as_deref(), Some("en"));
        assert_eq!(fact(tr!("viewer-doc-fact-publisher")).as_deref(), Some("Press"));
        assert_eq!(fact(tr!("viewer-doc-fact-published")).as_deref(), Some("2020-01-01"));
        assert_eq!(fact(tr!("viewer-doc-fact-chapters")).as_deref(), Some("2"));
    }

    #[test]
    fn epub2_ncx_and_hostile_books() {
        let opf = r#"<package version="2.0"><metadata><title>Old</title></metadata>
            <manifest><item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
            <item id="a" href="a.html" media-type="application/xhtml+xml"/>
            <item id="evil" href="../../../../etc/passwd" media-type="application/xhtml+xml"/></manifest>
            <spine toc="ncx"><itemref idref="a"/><itemref idref="evil"/></spine></package>"#;
        let ncx = r#"<ncx><navMap><navPoint><navLabel><text>Only</text></navLabel><content src="a.html"/></navPoint></navMap></ncx>"#;
        let a = "<html><body><p>Hello &amp; &nbsp;bye &unknown; <unclosed></p><p>more";
        let bytes = zip(&[
            ("META-INF/container.xml", br#"<container><rootfile full-path="content.opf"/></container>"#),
            ("content.opf", opf.as_bytes()),
            ("toc.ncx", ncx.as_bytes()),
            ("a.html", a.as_bytes()),
            (
                "META-INF/encryption.xml",
                br#"<encryption><EncryptedData><EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes128-cbc"/></EncryptedData></encryption>"#,
            ),
        ]);
        let d = load_book(&bytes);
        assert_eq!(d.sections.len(), 1);
        assert_eq!(d.sections[0].title, "Only");
        assert_eq!(super::super::outline(&d)[0].text, "Only");
        assert!(texts(&d.blocks)[0].starts_with("Hello & \u{a0}bye"));
        assert!(d.warnings.iter().any(|w| w.as_str() == tr!("viewer-doc-warn-drm")));
        let caps = Caps::default();
        let ctl = LoadCtl::default();
        assert!(load(b"junk", &caps, &ctl).is_err());
        assert!(load(&zip(&[("mimetype", b"application/epub+zip")]), &caps, &ctl).is_err(), "no container");
        let empty_spine = zip(&[
            ("META-INF/container.xml", br#"<container><rootfile full-path="c.opf"/></container>"#),
            ("c.opf", b"<package><spine/></package>"),
        ]);
        assert!(load(&empty_spine, &caps, &ctl).is_err());
        // Deep nesting and the block cap.
        let deep = format!("<html><body>{}x{}</body></html>", "<ul><li>".repeat(5000), "</li></ul>".repeat(5000));
        let many = format!("<html><body>{}</body></html>", "<p>p</p>".repeat(500));
        let book = |body: &str| {
            zip(&[
                ("META-INF/container.xml", br#"<container><rootfile full-path="c.opf"/></container>"#),
                (
                    "c.opf",
                    br#"<package><manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="a"/></spine></package>"#,
                ),
                ("a.xhtml", body.as_bytes()),
            ])
        };
        let d = load_book(&book(&deep));
        assert!(matches!(&d.blocks[0], Block::ListItem { depth: 8, .. }), "{:?}", d.blocks.first());
        let small = Caps { max_entities: 50, ..Caps::default() };
        let d = load(&book(&many), &small, &ctl).unwrap();
        assert!(d.blocks.len() <= 50 && !d.warnings.is_empty());
        let stale = || true;
        assert!(matches!(load(&epub_fixture(), &caps, &LoadCtl::new(&stale)), Err(LoadError::Cancelled)));
    }
}
