//! Family **RichDoc**: flowing documents (wave 1: DOCX, ODT, Markdown, RTF).
//!
//! Owned by the documents agent (`docs/VIEWERS-CONTRACT.md`). One block model for every
//! source format, so the painters (`soyuz-app` `ui::editors::view::doc`, `soyuz-tui`
//! `view::editor::view::doc`) handle styles, lists, tables, images, links, footnotes, the
//! outline and find once.
//!
//! * [`docx`]: WordprocessingML (styles with heading levels, numbering markers, tables,
//!   pictures through the part relationships, hyperlinks and HYPERLINK fields,
//!   footnotes / endnotes).
//! * [`odt`]: OpenDocument text (the same features from `content.xml` / `styles.xml`).
//! * [`rtf`]: our own tokenizer (group depth capped, `\uN` and `\'hh` through the code page,
//!   destinations skipped, fields, footnotes, tables best effort).
//! * [`markdown`]: `services::preview_text::parse_markdown` mapped onto the blocks.
//! * [`slides`]: PPTX and ODP presentations, one [`Section`] per slide (title, text frames
//!   in reading order, bullet levels, tables, pictures, speaker notes).
//! * [`epub`]: EPUB 2 / 3 books, one [`Section`] per spine document, the nav / NCX table of
//!   contents as the outline ([`RichDoc::toc`]).
//!
//! File contents are untrusted: every count, depth and size is checked against [`Caps`],
//! text is stripped of control and bidi-override characters, pictures are decoded here on
//! the loading worker with the image crate's allocation limit and downscaled. Links are
//! kept as written; they open only through `[viewers] external_links` (http, https,
//! mailto).

pub mod docx;
pub mod epub;
pub mod ipynb;
pub mod mail;
pub mod markdown;
pub mod odt;
pub mod rtf;
pub mod slides;

use std::sync::Arc;

use super::{Caps, Format, Input, LoadCtl, LoadError};

/// The family's parsers and painters are finished ([`super::Family::ready`]).
pub const READY: bool = true;

/// Deepest table nesting kept (deeper tables are flattened into their cell).
pub const MAX_TABLE_DEPTH: usize = 4;
/// Longest edge of a decoded picture (larger ones are downscaled on the worker).
pub const MAX_IMAGE_EDGE: u32 = 2048;
/// Decoded picture bytes kept per document (RGBA); later pictures show their name.
pub const MAX_IMAGE_BYTES: usize = 192 << 20;
/// Pictures decoded per document.
pub const MAX_IMAGES: usize = 400;
/// Characters kept of a Markdown / RTF source for the source view.
pub const MAX_SOURCE: usize = 8 << 20;

/// Inline run style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// Monospace (inline code, a fixed-pitch font).
    pub code: bool,
    pub superscript: bool,
    pub subscript: bool,
    /// The document's text colour (`None`: the theme's).
    pub color: Option<[u8; 3]>,
}

/// A run of text with one style (and an optional link target).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub style: Style,
    pub link: Option<String>,
}

/// One footnote / endnote: its label ("1", "ii") and body.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub label: String,
    pub blocks: Vec<Block>,
}

/// A block of the document.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    /// A heading (level 1–6).
    Heading {
        level: u8,
        spans: Vec<Span>,
    },
    Paragraph {
        spans: Vec<Span>,
    },
    /// A list item at `depth` (0 = top) with its marker ("•", "3.", "b)", "iv.").
    ListItem {
        depth: u8,
        marker: String,
        spans: Vec<Span>,
    },
    /// Rows of cells, each cell a list of blocks (nested tables up to
    /// [`MAX_TABLE_DEPTH`]).
    Table {
        rows: Vec<Vec<Vec<Block>>>,
    },
    /// Preformatted text (code blocks).
    Code {
        text: String,
    },
    Quote {
        blocks: Vec<Block>,
    },
    /// An embedded picture: index into [`RichDoc::images`].
    Image {
        index: usize,
        alt: String,
    },
    Rule,
    PageBreak,
    /// The footnotes and endnotes (the last block when there are any).
    Footnotes {
        notes: Vec<Note>,
    },
}

/// Decoded RGBA pixels of a picture.
#[derive(Clone, Debug, PartialEq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}

/// An embedded picture: decoded on the loading worker (`None`: an unknown or broken
/// format, or past the document's picture budget: the painters show its name).
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub name: String,
    pub pixels: Option<Pixels>,
}

/// What the sections of a sectioned document are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionKind {
    /// A presentation slide (PPTX, ODP).
    Slide,
    /// A book chapter: one spine document (EPUB).
    Chapter,
}

/// A slide or chapter: the painters number them, mark where each starts and step
/// between them (`ViewerNextSheet` / `ViewerPrevSheet`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub kind: SectionKind,
    /// The slide title or chapter name (may be empty: the painters say "Slide 3").
    pub title: String,
    /// Index into [`RichDoc::blocks`] of the section's first block (strictly increasing).
    pub block: usize,
    /// A slide hidden in the slide show.
    pub hidden: bool,
}

/// A loaded document.
#[derive(Clone, Debug, PartialEq)]
pub struct RichDoc {
    pub format: Format,
    pub title: Option<String>,
    pub blocks: Vec<Block>,
    pub images: Vec<Image>,
    /// Facts for the info card / preview (author, words, pages).
    pub facts: Vec<(String, String)>,
    pub warnings: Vec<String>,
    /// The file's own text (Markdown, RTF) for the source view (capped).
    pub source: Option<String>,
    /// Slides / chapters in order (empty for flowing documents).
    pub sections: Vec<Section>,
    /// The document's own table of contents (EPUB nav / NCX); when set, it is the outline.
    pub toc: Vec<OutlineItem>,
}

impl RichDoc {
    fn new(format: Format) -> Self {
        RichDoc {
            format,
            title: None,
            blocks: Vec::new(),
            images: Vec::new(),
            facts: Vec::new(),
            warnings: Vec::new(),
            source: None,
            sections: Vec::new(),
            toc: Vec::new(),
        }
    }

    /// The section holding top-level block `block` (`None`: before the first one, or
    /// no sections).
    pub fn section_at(&self, block: usize) -> Option<usize> {
        self.sections.iter().rposition(|s| s.block <= block)
    }

    /// The sections are slides.
    pub fn is_slides(&self) -> bool {
        self.sections.first().is_some_and(|s| s.kind == SectionKind::Slide)
    }
}

/// Parse `input` as `format` ([`Format::Docx`], [`Format::Odt`], [`Format::Markdown`],
/// [`Format::Rtf`], [`Format::Pptx`], [`Format::Odp`], [`Format::Epub`]).
pub fn load(format: Format, input: Input<'_>, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<RichDoc, LoadError> {
    ctl.check()?;
    let data = input.read_capped(caps.max_file_bytes)?;
    let mut doc = match format {
        Format::Docx => docx::load(&data, caps, ctl)?,
        Format::Odt => odt::load(&data, caps, ctl)?,
        Format::Markdown => markdown::load(&data, caps, ctl)?,
        Format::Rtf => rtf::load(&data, caps, ctl)?,
        Format::Eml => mail::load_eml(&data, caps, ctl)?,
        Format::Msg => mail::msg::load(&data, caps, ctl)?,
        Format::Ipynb => ipynb::load(&data, caps, ctl)?,
        Format::Pptx => slides::load_pptx(&data, caps, ctl)?,
        Format::Odp => slides::load_odp(&data, caps, ctl)?,
        Format::Epub => epub::load(&data, caps, ctl)?,
        other => return Err(LoadError::Unsupported(other)),
    };
    doc.format = format;
    finish(&mut doc);
    Ok(doc)
}

/// Common facts (words, headings, tables, pictures) and tidy-ups.
fn finish(doc: &mut RichDoc) {
    let mut words = 0usize;
    let mut tables = 0usize;
    for b in &doc.blocks {
        walk_blocks(b, &mut |b| {
            if matches!(b, Block::Table { .. }) {
                tables += 1;
            }
        });
        for_each_unit(b, &mut |t| words += t.split_whitespace().count());
    }
    // Slide titles and chapter headings are counted by their own facts.
    let headings = if doc.sections.is_empty() { outline(doc).len() } else { 0 };
    let mut add = |k: String, v: String| {
        if !doc.facts.iter().any(|(fk, _)| *fk == k) {
            doc.facts.push((k, v));
        }
    };
    add(tr!("viewer-doc-fact-words").to_string(), words.to_string());
    if headings > 0 {
        add(tr!("viewer-doc-fact-headings").to_string(), headings.to_string());
    }
    if tables > 0 {
        add(tr!("viewer-doc-fact-tables").to_string(), tables.to_string());
    }
    if !doc.images.is_empty() {
        add(tr!("viewer-doc-fact-pictures").to_string(), doc.images.len().to_string());
    }
}

// ---- walking ------------------------------------------------------------------------

/// The plain text of a span list.
pub fn spans_text(s: &[Span]) -> String {
    s.iter().map(|s| s.text.as_str()).collect()
}

/// Visit `b` and every block nested in it (quotes, table cells, notes), depth first.
pub fn walk_blocks(b: &Block, f: &mut dyn FnMut(&Block)) {
    f(b);
    match b {
        Block::Quote { blocks } => blocks.iter().for_each(|b| walk_blocks(b, f)),
        Block::Table { rows } => rows.iter().flatten().flatten().for_each(|b| walk_blocks(b, f)),
        Block::Footnotes { notes } => notes.iter().flat_map(|n| &n.blocks).for_each(|b| walk_blocks(b, f)),
        _ => {}
    }
}

/// The text units of `b` in reading order (one per paragraph-like block): find counts
/// its matches per unit, and the painters number the units the same way.
pub fn for_each_unit(b: &Block, f: &mut dyn FnMut(&str)) {
    match b {
        Block::Heading { spans, .. } | Block::Paragraph { spans } | Block::ListItem { spans, .. } => {
            f(&spans_text(spans))
        }
        Block::Code { text } => f(text),
        Block::Quote { blocks } => blocks.iter().for_each(|b| for_each_unit(b, f)),
        Block::Table { rows } => rows.iter().flatten().flatten().for_each(|b| for_each_unit(b, f)),
        Block::Footnotes { notes } => notes.iter().flat_map(|n| &n.blocks).for_each(|b| for_each_unit(b, f)),
        Block::Image { .. } | Block::Rule | Block::PageBreak => {}
    }
}

/// How many text units `blocks` hold ([`for_each_unit`]).
pub fn count_units(blocks: &[Block]) -> usize {
    let mut n = 0;
    for b in blocks {
        for_each_unit(b, &mut |_| n += 1);
    }
    n
}

/// One entry of the outline: a top-level heading.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineItem {
    pub level: u8,
    pub text: String,
    /// Index into [`RichDoc::blocks`].
    pub block: usize,
}

/// The outline: the document's own table of contents (EPUB), the slides (titles), or
/// the top-level headings, in order.
pub fn outline(doc: &RichDoc) -> Vec<OutlineItem> {
    if !doc.toc.is_empty() {
        return doc.toc.clone();
    }
    if doc.is_slides() {
        return doc
            .sections
            .iter()
            .enumerate()
            .map(|(i, s)| OutlineItem {
                level: 1,
                text: if s.title.is_empty() {
                    tr!("viewer-doc-slide-n", n = i + 1).to_string()
                } else {
                    format!("{}. {}", i + 1, s.title)
                },
                block: s.block,
            })
            .collect();
    }
    doc.blocks
        .iter()
        .enumerate()
        .filter_map(|(i, b)| match b {
            Block::Heading { level, spans } => {
                let text = spans_text(spans).split_whitespace().collect::<Vec<_>>().join(" ");
                (!text.is_empty()).then_some(OutlineItem { level: *level, text, block: i })
            }
            _ => None,
        })
        .collect()
}

// ---- building -----------------------------------------------------------------------

/// Text from a file made safe to show: control characters (but tab and newline),
/// bidi overrides and the replacement-prone NUL go; carriage returns become newlines.
pub fn clean_text(s: &str) -> std::borrow::Cow<'_, str> {
    let bad = |c: char| {
        (c.is_control() && c != '\t' && c != '\n')
            || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{FEFF}')
    };
    if !s.chars().any(bad) {
        return std::borrow::Cow::Borrowed(s);
    }
    std::borrow::Cow::Owned(
        s.chars()
            .filter_map(|c| {
                if c == '\r' {
                    Some('\n')
                } else if bad(c) {
                    None
                } else {
                    Some(c)
                }
            })
            .collect(),
    )
}

/// Append `text` to `spans`, merging with the last span when the style and link match.
pub fn push_text(spans: &mut Vec<Span>, text: &str, style: Style, link: Option<&str>) {
    let text = clean_text(text);
    if text.is_empty() {
        return;
    }
    if let Some(last) = spans.last_mut()
        && last.style == style
        && last.link.as_deref() == link
    {
        last.text.push_str(&text);
        return;
    }
    spans.push(Span { text: text.into_owned(), style, link: link.map(str::to_string) });
}

/// Trim leading / trailing blanks of a paragraph (keeping inner spacing).
pub fn trim_spans(spans: &mut Vec<Span>) {
    while let Some(f) = spans.first_mut() {
        let t = f.text.trim_start_matches([' ', '\n', '\t', '\u{a0}']);
        if t.is_empty() {
            spans.remove(0);
        } else {
            if t.len() != f.text.len() {
                f.text = t.to_string();
            }
            break;
        }
    }
    while let Some(l) = spans.last_mut() {
        let t = l.text.trim_end_matches([' ', '\n', '\t', '\u{a0}']);
        if t.is_empty() {
            spans.pop();
        } else {
            if t.len() != l.text.len() {
                l.text.truncate(t.len());
            }
            break;
        }
    }
}

/// A frame of [`Flow`]'s container stack.
enum Frame {
    Body(Vec<Block>),
    /// `real: false`: a table past [`MAX_TABLE_DEPTH`] (its cells flow into the enclosing
    /// cell).
    Table {
        rows: Vec<Vec<Vec<Block>>>,
        real: bool,
    },
    Row(Vec<Vec<Block>>),
    Cell(Vec<Block>),
}

/// Builds the block tree from a stream of open / close / block events (DOCX, ODT, RTF):
/// tables nest, broken nesting is repaired, and the block count is capped.
pub struct Flow {
    stack: Vec<Frame>,
    max_depth: usize,
    blocks_left: u64,
    /// Blocks were dropped at the cap.
    pub truncated: bool,
}

impl Flow {
    pub fn new(caps: &Caps) -> Flow {
        Flow {
            stack: vec![Frame::Body(Vec::new())],
            max_depth: MAX_TABLE_DEPTH.min(caps.max_depth.max(1) as usize),
            blocks_left: caps.max_entities.max(1),
            truncated: false,
        }
    }

    fn real_tables(&self) -> usize {
        self.stack.iter().filter(|f| matches!(f, Frame::Table { real: true, .. })).count()
    }

    /// The innermost table frame is a flattened one.
    fn in_fake_table(&self) -> bool {
        self.stack.iter().rev().find_map(|f| match f {
            Frame::Table { real, .. } => Some(!real),
            _ => None,
        }) == Some(true)
    }

    /// The blocks of the innermost body or cell.
    fn container(&mut self) -> &mut Vec<Block> {
        // A block arriving directly in a table or row (broken nesting) opens a cell.
        if matches!(self.stack.last(), Some(Frame::Table { real: true, .. })) {
            self.stack.push(Frame::Row(Vec::new()));
        }
        if matches!(self.stack.last(), Some(Frame::Row(_))) {
            self.stack.push(Frame::Cell(Vec::new()));
        }
        for f in self.stack.iter_mut().rev() {
            match f {
                Frame::Body(b) | Frame::Cell(b) => return b,
                _ => {}
            }
        }
        unreachable!("the body frame is never popped")
    }

    /// The last block of the innermost container (merging code / quote runs).
    pub fn last_mut(&mut self) -> Option<&mut Block> {
        self.container().last_mut()
    }

    pub fn push(&mut self, b: Block) {
        if self.blocks_left == 0 {
            self.truncated = true;
            return;
        }
        self.blocks_left -= 1;
        self.container().push(b);
    }

    pub fn open_table(&mut self) {
        let real = self.real_tables() < self.max_depth && !self.in_fake_table();
        self.stack.push(Frame::Table { rows: Vec::new(), real });
    }

    pub fn open_row(&mut self) {
        if self.in_fake_table() {
            return;
        }
        self.close_to_table();
        if matches!(self.stack.last(), Some(Frame::Table { .. })) {
            self.stack.push(Frame::Row(Vec::new()));
        }
    }

    pub fn open_cell(&mut self) {
        if self.in_fake_table() {
            return;
        }
        if matches!(self.stack.last(), Some(Frame::Cell(_))) {
            self.close_cell();
        }
        if matches!(self.stack.last(), Some(Frame::Table { .. })) {
            self.stack.push(Frame::Row(Vec::new()));
        }
        if matches!(self.stack.last(), Some(Frame::Row(_))) {
            self.stack.push(Frame::Cell(Vec::new()));
        }
    }

    pub fn close_cell(&mut self) {
        if self.in_fake_table() {
            return;
        }
        if let Some(Frame::Cell(_)) = self.stack.last()
            && let Some(Frame::Cell(c)) = self.stack.pop()
            && let Some(Frame::Row(r)) = self.stack.last_mut()
        {
            r.push(c);
        }
    }

    pub fn close_row(&mut self) {
        if self.in_fake_table() {
            return;
        }
        self.close_cell();
        if let Some(Frame::Row(_)) = self.stack.last()
            && let Some(Frame::Row(r)) = self.stack.pop()
            && let Some(Frame::Table { rows, .. }) = self.stack.last_mut()
        {
            rows.push(r);
        }
    }

    fn close_to_table(&mut self) {
        while matches!(self.stack.last(), Some(Frame::Row(_) | Frame::Cell(_))) {
            match self.stack.last() {
                Some(Frame::Cell(_)) => self.close_cell(),
                _ => self.close_row(),
            }
        }
    }

    /// Close the innermost table (and any row / cell left open in it).
    pub fn close_table(&mut self) {
        if !self.stack.iter().any(|f| matches!(f, Frame::Table { .. })) {
            return;
        }
        if !self.in_fake_table() {
            self.close_to_table();
        }
        // A fake table sits on top of the frames of the cell it flows into.
        let Some(pos) = self.stack.iter().rposition(|f| matches!(f, Frame::Table { .. })) else { return };
        let Frame::Table { rows, real } = self.stack.remove(pos) else { return };
        if real && !rows.is_empty() {
            self.push(Block::Table { rows });
        }
    }

    /// Top-level blocks so far (the index the next top-level block gets).
    pub fn top_len(&self) -> usize {
        match self.stack.first() {
            Some(Frame::Body(b)) => b.len(),
            _ => 0,
        }
    }

    /// Close every open table (a chapter or slide ends).
    pub fn close_tables(&mut self) {
        while self.table_depth() > 0 {
            self.close_table();
        }
    }

    /// Open tables of nesting `depth` (1 = top level), closing deeper ones (RTF `\itap`).
    pub fn table_depth(&self) -> usize {
        self.stack.iter().filter(|f| matches!(f, Frame::Table { .. })).count()
    }

    pub fn finish(mut self) -> (Vec<Block>, bool) {
        while self.table_depth() > 0 {
            self.close_table();
        }
        let truncated = self.truncated;
        match self.stack.into_iter().next() {
            Some(Frame::Body(b)) => (b, truncated),
            _ => (Vec::new(), truncated),
        }
    }
}

/// Pictures of one document: decoded with a budget.
pub struct Pictures {
    pub images: Vec<Image>,
    bytes: usize,
    pub skipped: bool,
}

impl Default for Pictures {
    fn default() -> Self {
        Self::new()
    }
}

impl Pictures {
    pub fn new() -> Self {
        Pictures { images: Vec::new(), bytes: 0, skipped: false }
    }

    /// Decode `bytes` (PNG, JPEG, GIF, WebP, BMP, TIFF, ICO) and keep it; the index into
    /// the images. Past the budget, or undecodable: an entry without pixels.
    pub fn add(&mut self, name: &str, bytes: &[u8]) -> Option<usize> {
        if self.images.len() >= MAX_IMAGES {
            self.skipped = true;
            return None;
        }
        let pixels = if self.bytes < MAX_IMAGE_BYTES { decode_picture(bytes) } else { None };
        if let Some(px) = &pixels {
            self.bytes += px.rgba.len();
        } else {
            self.skipped |= self.bytes >= MAX_IMAGE_BYTES;
        }
        let name = clean_text(name).chars().take(200).collect();
        self.images.push(Image { name, pixels });
        Some(self.images.len() - 1)
    }
}

/// Decode a picture with the preview's allocation limit, downscaled to
/// [`MAX_IMAGE_EDGE`].
pub fn decode_picture(bytes: &[u8]) -> Option<Pixels> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    r.format()?;
    let mut lim = image::Limits::default();
    lim.max_alloc = Some(256 << 20);
    lim.max_image_width = Some(30_000);
    lim.max_image_height = Some(30_000);
    r.limits(lim);
    let mut img = r.decode().ok()?;
    if img.width() == 0 || img.height() == 0 {
        return None;
    }
    if img.width() > MAX_IMAGE_EDGE || img.height() > MAX_IMAGE_EDGE {
        img = img.resize(MAX_IMAGE_EDGE, MAX_IMAGE_EDGE, image::imageops::FilterType::Triangle);
    }
    let rgba = img.to_rgba8();
    Some(Pixels { width: rgba.width(), height: rgba.height(), rgba: Arc::from(rgba.into_raw()) })
}

/// Lower-case roman numeral (1–3999; decimal beyond).
pub fn roman(mut n: u32) -> String {
    if n == 0 || n > 3999 {
        return n.to_string();
    }
    const T: [(u32, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut s = String::new();
    for (v, r) in T {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}

/// Lower-case letters: 1 → a, 26 → z, 27 → aa (Word's repeating style).
pub fn letters(n: u32) -> String {
    if n == 0 {
        return "0".into();
    }
    let c = (b'a' + ((n - 1) % 26) as u8) as char;
    let reps = ((n - 1) / 26 + 1).min(8) as usize;
    std::iter::repeat_n(c, reps).collect()
}

/// A colour from `RRGGBB` (`auto` and junk: `None`).
pub fn hex_color(s: &str) -> Option<[u8; 3]> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 || !s.is_ascii() {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// A font family name that is fixed-pitch.
pub fn is_mono_font(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["courier", "consolas", "mono", "menlo", "monaco", "lucida console", "source code", "fixedsys", "code"]
        .iter()
        .any(|m| n.contains(m))
}

/// A bullet glyph from a symbol-font private-use character (Word writes U+F0B7 and
/// friends for the Symbol / Wingdings bullets).
pub fn bullet_glyph(text: &str, depth: u8) -> String {
    let t = text.trim();
    let pua = t.chars().any(|c| ('\u{E000}'..='\u{F8FF}').contains(&c));
    match t {
        "" => default_bullet(depth).into(),
        "o" => "◦".into(),
        _ if pua => match t.chars().next() {
            Some('\u{F0A7}') | Some('\u{F06E}') => "▪".into(),
            Some('\u{F0D8}') | Some('\u{F0E0}') => "➢".into(),
            Some('\u{F0FC}') => "✓".into(),
            _ => default_bullet(depth).into(),
        },
        _ => t.chars().take(4).collect(),
    }
}

/// The bullet of an unordered list at `depth` without a glyph of its own.
pub fn default_bullet(depth: u8) -> &'static str {
    match depth % 3 {
        0 => "•",
        1 => "◦",
        _ => "▪",
    }
}

#[cfg(test)]
mod tests;
