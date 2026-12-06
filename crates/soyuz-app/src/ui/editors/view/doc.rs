//! The RichDoc family's egui painters (owned by the doc family agent,
//! `docs/VIEWERS-CONTRACT.md`): [`show`] draws the viewer tab, [`preview`] the preview
//! pane / Quick Look with the same renderer in a compact size, [`coming`] the placeholder.
//!
//! * A readable page column (max width, zoomed with `+` / `-`) on the sunken background.
//! * Virtualized by item: every top-level block, table row and note is one item, laid
//!   out only when it comes into view (estimated heights elsewhere); the position is an
//!   anchor (item, offset) so late layouts never make the view jump.
//! * Text is painted as galleys through egui's label selection, so drag-selecting across
//!   paragraphs and `Ctrl+C` copy work; links show their target and open per
//!   `[viewers] external_links` (ask shows a banner).
//! * Find (the editor's Find keys) highlights every hit, the current one stronger; the
//!   outline sidebar (`S`) lists the headings; `U` shows the Markdown / RTF source.
//! * Sectioned documents (PPTX / ODP slides, EPUB chapters): a header marks where each
//!   section starts, a pill at the bottom says "Slide 3 of 12" with previous / next
//!   buttons (`[` / `]`), the sidebar lists the slides or the book's contents, and books
//!   read in a narrower column with larger type.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex};

use egui::text::{LayoutJob, TextFormat};
use egui::text_selection::LabelSelectionState;
use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, Event, Galley, Id, Key, Pos2, Rect, Sense, Stroke, StrokeKind,
    TextureHandle, Ui, Vec2, pos2, vec2,
};

use super::{ViewEnv, ViewOutput};
use crate::editors::view::doc::{DocView, Hit};
use crate::formats::Format;
use crate::formats::richdoc::{self, Block, Image, RichDoc, SectionKind, Span};
use crate::theme::Palette;
use crate::theme::icons::ph;
use crate::ui::editors::widgets as ew;
use soyuz_core::config::ViewerLinks;

/// Widest page column at zoom 1 (points).
const PAGE_MAX: f32 = 780.0;
/// Widest column of a book (reader layout).
const BOOK_MAX: f32 = 660.0;
/// The slide / chapter pill at the bottom of the tab.
const PILL_H: f32 = 30.0;
const SIDEBAR_W: f32 = 236.0;
const FIND_H: f32 = 34.0;
/// Source lines per item in the source view.
const SOURCE_CHUNK: usize = 40;

/// The viewer tab with a loaded model.
pub fn show(view: &mut DocView, model: &RichDoc, ui: &mut Ui, rect: Rect, env: &mut ViewEnv<'_>, out: &mut ViewOutput) {
    let p = env.p;
    let id = env.id.with("doc.view");
    view.sync(model);
    view.refresh_find(model);
    if std::mem::take(&mut view.copy_selection) {
        ui.ctx().input_mut(|i| i.events.push(Event::Copy));
    }
    let mut area = rect;
    view.field_focus = false;
    if view.find.open {
        let bar = Rect::from_min_max(area.min, pos2(area.right(), area.top() + FIND_H));
        area.min.y = bar.bottom();
        find_bar(view, model, ui, bar, env);
    }
    if view.sidebar && area.width() > SIDEBAR_W + 240.0 {
        let side = Rect::from_min_max(area.min, pos2(area.left() + SIDEBAR_W, area.bottom()));
        area.min.x = side.right();
        sidebar(view, model, ui, side, id, p);
    }
    let canvas_focus = ui.memory(|m| m.has_focus(env.id.with("viewer.canvas")));
    let opts =
        Opts { compact: false, zoom: view.zoom, source: view.source && model.source.is_some(), keys: canvas_focus };
    let action = canvas(ui, area, model, id, p, opts, Some(view));
    if model.sections.len() > 1 && !opts.source {
        section_pill(view, model, ui, area, id, p);
    }
    if let Some(url) = action {
        match view.links {
            ViewerLinks::Off => {}
            ViewerLinks::Open => out.open_link = Some(url),
            ViewerLinks::Ask => engine(ui, id).lock().expect("engine").ask_link = Some(url),
        }
    }
    // "Open this link?"
    let ask = engine(ui, id).lock().expect("engine").ask_link.clone();
    if let Some(url) = ask {
        let r = Rect::from_min_size(area.min + vec2(10.0, 8.0), vec2(area.width() - 20.0 - ew::SCROLLBAR, 30.0));
        let text = tr!("viewer-doc-link-ask", url = url.as_str());
        match ew::banner(ui, r, p, ph::LINK, p.info, &text, &[tr!("viewer-doc-link-open"), tr!("common-cancel")]) {
            Some(0) => {
                out.open_link = Some(url);
                engine(ui, id).lock().expect("engine").ask_link = None;
            }
            Some(_) => engine(ui, id).lock().expect("engine").ask_link = None,
            None => {}
        }
    }
    view.has_selection = ui.ctx().with_plugin(|s: &mut LabelSelectionState| s.has_selection()).unwrap_or(false);
}

/// The preview pane (`interactive`: Quick Look).
pub fn preview(ui: &mut Ui, rect: Rect, model: &RichDoc, id: Id, p: &Palette, interactive: bool) {
    ui.painter().rect_filled(rect, CornerRadius::ZERO, p.bg_sunken);
    let opts = Opts { compact: !interactive, zoom: 1.0, source: false, keys: false };
    let _ = canvas(ui, rect, model, id.with("doc.preview"), p, opts, None);
}

/// "The … viewer is on its way" for `format`.
pub fn coming(ui: &Ui, rect: Rect, format: Format, p: &Palette) {
    super::message(ui, rect, ph::FILE_DOC, format.label(), &tr!("viewer-doc-coming", format = format.label()), p);
}

// ---- layout engine ------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
struct Opts {
    compact: bool,
    zoom: f32,
    source: bool,
    /// Arrow / page keys scroll (the canvas has the keyboard).
    keys: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Item {
    /// Space above / below the text.
    Pad,
    Warnings,
    Block(usize),
    Row {
        block: usize,
        row: usize,
        unit0: usize,
    },
    NotesTitle(usize),
    Note {
        block: usize,
        note: usize,
        unit0: usize,
    },
    Source(Range<usize>),
    /// Where slide / chapter `section` starts (before its first block, `block`).
    Section {
        section: usize,
        block: usize,
    },
}

impl Item {
    fn block(&self) -> Option<usize> {
        match self {
            Item::Block(b) | Item::NotesTitle(b) | Item::Section { block: b, .. } => Some(*b),
            Item::Row { block, .. } | Item::Note { block, .. } => Some(*block),
            _ => None,
        }
    }
}

enum Piece {
    Text { pos: Vec2, galley: Arc<Galley>, links: Vec<(Range<usize>, String)> },
    Fill { rect: Rect, color: Color32, radius: f32 },
    Frame { rect: Rect, stroke: Stroke },
    Line { a: Pos2, b: Pos2, stroke: Stroke },
    Picture { rect: Rect, index: usize },
}

struct Laid {
    h: f32,
    pieces: Vec<Piece>,
}

/// Find hits per (block, text unit): the byte range and whether it is the
/// current one.
type HitMap = HashMap<(usize, usize), Vec<(Range<usize>, bool)>>;

#[derive(Clone, PartialEq)]
struct LayoutKey {
    model: usize,
    width: i32,
    zoom: u32,
    dark: bool,
    opts_compact: bool,
    source: bool,
    find: Option<(String, bool, bool, Option<usize>, usize)>,
}

#[derive(Default)]
struct Engine {
    key: Option<LayoutKey>,
    items: Vec<Item>,
    laid: Vec<Option<Arc<Laid>>>,
    est: Vec<f32>,
    /// Column widths of top-level tables (by block).
    cols: HashMap<usize, Vec<f32>>,
    /// Hits by (block, unit): (range, current).
    hits: HitMap,
    /// Line starts of the source text.
    lines: Vec<usize>,
    anchor: (usize, f32),
    /// Height of [`Item::Pad`].
    pad: f32,
    /// Height of the last [`Item::Pad`] (room for the slide / chapter pill).
    pad_end: f32,
    textures: HashMap<usize, TextureHandle>,
    ask_link: Option<String>,
    sidebar_scroll: f32,
}

fn engine(ui: &Ui, id: Id) -> Arc<Mutex<Engine>> {
    ui.ctx().data_mut(|d| d.get_temp_mut_or_insert_with(id, || Arc::new(Mutex::new(Engine::default()))).clone())
}

/// Sizes for one layout pass.
struct Lc<'a> {
    painter: &'a egui::Painter,
    p: &'a Palette,
    /// Body text size (design points, zoom applied).
    s: f32,
    hits: &'a HitMap,
    block: usize,
    unit: usize,
    images: &'a [Image],
    page_bg: Color32,
}

impl Lc<'_> {
    fn em(&self) -> f32 {
        crate::theme::font::px(self.s)
    }
}

fn heading_scale(level: u8) -> f32 {
    match level {
        1 => 1.85,
        2 => 1.5,
        3 => 1.27,
        4 => 1.12,
        _ => 1.0,
    }
}

/// Relative luminance (sRGB) for the contrast check of document colours.
fn luminance(c: Color32) -> f32 {
    let f = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
}

fn contrast(a: Color32, b: Color32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Body,
    Heading(u8),
    Mono,
    Small,
}

/// A layout job for `spans` (find hits highlighted) and its link ranges.
fn job(spans: &[Span], kind: Kind, w: f32, lc: &mut Lc<'_>) -> (LayoutJob, Vec<(Range<usize>, String)>) {
    let p = lc.p;
    let hits = lc.hits.get(&(lc.block, lc.unit)).cloned().unwrap_or_default();
    lc.unit += 1;
    let size = match kind {
        Kind::Heading(l) => lc.s * heading_scale(l),
        Kind::Small => lc.s * 0.86,
        _ => lc.s,
    };
    let mut job = LayoutJob::default();
    job.wrap.max_width = w.max(16.0);
    let mut links = Vec::new();
    let mut off = 0usize;
    for sp in spans {
        let st = sp.style;
        let mut cuts: Vec<usize> = vec![0, sp.text.len()];
        for (r, _) in &hits {
            for x in [r.start, r.end] {
                if x > off && x < off + sp.text.len() && sp.text.is_char_boundary(x - off) {
                    cuts.push(x - off);
                }
            }
        }
        cuts.sort_unstable();
        cuts.dedup();
        for win in cuts.windows(2) {
            let (a, b) = (win[0], win[1]);
            let piece = &sp.text[a..b];
            let abs = off + a;
            let small = st.superscript || st.subscript;
            let fs = if small { size * 0.72 } else { size };
            let font = match kind {
                Kind::Heading(_) => crate::theme::font::semibold(fs),
                Kind::Mono => crate::theme::font::mono(fs * 0.94),
                _ if st.code => crate::theme::font::mono(fs * 0.94),
                _ if st.bold => crate::theme::font::semibold(fs),
                _ => crate::theme::font::ui(fs),
            };
            let mut color = match kind {
                Kind::Small => p.text_secondary,
                _ => p.text_primary,
            };
            if let Some([r, g, b]) = st.color {
                let c = Color32::from_rgb(r, g, b);
                if contrast(c, lc.page_bg) >= 3.0 {
                    color = c;
                }
            }
            if sp.link.is_some() {
                color = p.accent;
            }
            let mut f = TextFormat::simple(font, color);
            f.italics = st.italic;
            f.line_height = Some(crate::theme::font::px(size) * if kind == Kind::Mono { 1.35 } else { 1.5 });
            if st.underline || sp.link.is_some() {
                f.underline = Stroke::new(1.0, color.gamma_multiply(0.7));
            }
            if st.strike {
                f.strikethrough = Stroke::new(1.0, color);
            }
            if st.superscript {
                f.valign = Align::TOP;
            } else if st.subscript {
                f.valign = Align::BOTTOM;
            }
            if st.code && kind != Kind::Mono {
                f.background = p.bg_surface2;
            }
            if let Some((_, cur)) = hits.iter().find(|(r, _)| r.start <= abs && abs < r.end) {
                f.background = if *cur { p.warning.gamma_multiply(0.85) } else { p.warning.gamma_multiply(0.35) };
                if *cur {
                    f.color = Color32::BLACK;
                }
            }
            let start = job.text.len();
            job.append(piece, 0.0, f);
            if let Some(url) = &sp.link {
                links.push((start..job.text.len(), url.clone()));
            }
        }
        off += sp.text.len();
    }
    (job, links)
}

/// Lay out `spans` at (x, y) in width `w`; the new y.
fn text(spans: &[Span], kind: Kind, x: f32, y: f32, w: f32, lc: &mut Lc<'_>, out: &mut Vec<Piece>) -> f32 {
    let (job, links) = job(spans, kind, w, lc);
    let galley = lc.painter.layout_job(job);
    let h = galley.size().y;
    out.push(Piece::Text { pos: vec2(x, y), galley, links });
    y + h
}

/// Lay out blocks at (x, y) in width `w`; the new y.
fn blocks(list: &[Block], x: f32, mut y: f32, w: f32, lc: &mut Lc<'_>, out: &mut Vec<Piece>) -> f32 {
    for (i, b) in list.iter().enumerate() {
        y = block(b, x, y, w, i == 0, lc, out);
    }
    y
}

/// One block; `first` (no top margin).
fn block(b: &Block, x: f32, y: f32, w: f32, first: bool, lc: &mut Lc<'_>, out: &mut Vec<Piece>) -> f32 {
    let em = lc.em();
    let p = lc.p;
    match b {
        Block::Heading { level, spans } => {
            let top = if first { 0.0 } else { em * if *level <= 2 { 1.1 } else { 0.7 } };
            let y2 = text(spans, Kind::Heading(*level), x, y + top, w, lc, out);
            if *level == 1 {
                let ly = y2 + em * 0.25;
                out.push(Piece::Line { a: pos2(x, ly), b: pos2(x + w, ly), stroke: Stroke::new(1.0, p.border_subtle) });
                return ly + em * 0.5;
            }
            y2 + em * 0.4
        }
        Block::Paragraph { spans } => text(spans, Kind::Body, x, y, w, lc, out) + em * 0.6,
        Block::ListItem { depth, marker, spans } => {
            let indent = em * 1.5 * (*depth as f32).min(8.0);
            let gutter = em * 1.9;
            let mx = x + indent;
            if !marker.is_empty() {
                let g = lc.painter.layout_no_wrap(
                    marker.clone(),
                    crate::theme::font::ui(lc.s),
                    if marker.chars().count() == 1 { p.text_tertiary } else { p.text_secondary },
                );
                let gx = mx + gutter - g.size().x - em * 0.45;
                out.push(Piece::Text { pos: vec2(gx.max(mx), y + em * 0.1), galley: g, links: Vec::new() });
            }
            text(spans, Kind::Body, mx + gutter, y, (w - indent - gutter).max(em * 4.0), lc, out) + em * 0.3
        }
        Block::Code { text: t } => {
            let pad = em * 0.6;
            let spans = [Span { text: t.clone(), ..Span::default() }];
            let mut inner = Vec::new();
            let y2 = text(&spans, Kind::Mono, x + pad, y + pad, w - 2.0 * pad, lc, &mut inner);
            let r = Rect::from_min_max(pos2(x, y), pos2(x + w, y2 + pad));
            out.push(Piece::Fill { rect: r, color: p.bg_surface2, radius: 6.0 });
            out.push(Piece::Frame { rect: r, stroke: Stroke::new(1.0, p.border_subtle) });
            out.extend(inner);
            r.bottom() + em * 0.7
        }
        Block::Quote { blocks: inner } => {
            let bar = em * 0.95;
            let y2 = blocks(inner, x + bar, y, w - bar, lc, out);
            out.push(Piece::Fill {
                rect: Rect::from_min_max(pos2(x, y), pos2(x + 3.0, (y2 - em * 0.5).max(y + em))),
                color: p.accent.gamma_multiply(0.55),
                radius: 1.5,
            });
            y2 + em * 0.2
        }
        Block::Table { rows } => {
            let widths = table_widths(rows, w, lc);
            let mut yy = y;
            for (ri, row) in rows.iter().enumerate() {
                yy = table_row(row, &widths, x, yy, ri == 0 && rows.len() > 1, lc, out);
            }
            yy + em * 0.7
        }
        Block::Image { index, alt } => picture(*index, alt, x, y, w, lc, out) + em * 0.7,
        Block::Rule => {
            let ly = y + em * 0.6;
            out.push(Piece::Line { a: pos2(x, ly), b: pos2(x + w, ly), stroke: Stroke::new(1.0, p.border_strong) });
            ly + em * 0.9
        }
        Block::PageBreak => {
            let ly = y + em * 0.9;
            let g = lc.painter.layout_no_wrap(
                tr!("viewer-doc-page-break").to_string(),
                crate::theme::font::ui(lc.s * 0.75),
                p.text_tertiary,
            );
            let gx = x + (w - g.size().x) / 2.0;
            let stroke = Stroke::new(1.0, p.border_subtle);
            out.push(Piece::Line { a: pos2(x, ly), b: pos2(gx - 8.0, ly), stroke });
            out.push(Piece::Line { a: pos2(gx + g.size().x + 8.0, ly), b: pos2(x + w, ly), stroke });
            let gh = g.size().y;
            out.push(Piece::Text { pos: vec2(gx, ly - gh / 2.0), galley: g, links: Vec::new() });
            ly + em * 1.1
        }
        Block::Footnotes { notes } => {
            let mut yy = notes_title(x, y, w, lc, out);
            for n in notes {
                yy = note(n, x, yy, w, lc, out);
            }
            yy
        }
    }
}

/// The header where slide / chapter `k` starts: a numbered tab and a rule for slides
/// (with "Hidden" for slides left out of the show), a centered "Chapter 2" between rules
/// for books.
fn section_head(model: &RichDoc, k: usize, w: f32, lc: &mut Lc<'_>, out: &mut Vec<Piece>) -> f32 {
    let em = lc.em();
    let p = lc.p;
    let Some(sec) = model.sections.get(k) else { return 0.0 };
    let top = if k == 0 { 0.0 } else { em * 1.6 };
    match sec.kind {
        SectionKind::Slide => {
            let label = tr!("viewer-doc-slide-n", n = k + 1).to_uppercase();
            let g = lc.painter.layout_no_wrap(label, crate::theme::font::semibold(lc.s * 0.72), p.accent);
            let pad = vec2(em * 0.55, em * 0.22);
            let tab = Rect::from_min_size(pos2(0.0, top), g.size() + pad * 2.0);
            out.push(Piece::Fill { rect: tab, color: p.accent_subtle, radius: 4.0 });
            out.push(Piece::Text { pos: tab.min.to_vec2() + pad, galley: g, links: Vec::new() });
            let mut x = tab.right() + em * 0.5;
            if sec.hidden {
                let h = lc.painter.layout_no_wrap(
                    tr!("viewer-doc-hidden").to_string(),
                    crate::theme::font::ui(lc.s * 0.72),
                    p.text_tertiary,
                );
                let r = Rect::from_min_size(pos2(x, top), h.size() + pad * 2.0);
                out.push(Piece::Frame { rect: r, stroke: Stroke::new(1.0, p.border_strong) });
                out.push(Piece::Text { pos: r.min.to_vec2() + pad, galley: h, links: Vec::new() });
                x = r.right() + em * 0.5;
            }
            let ly = tab.center().y;
            if x < w {
                out.push(Piece::Line { a: pos2(x, ly), b: pos2(w, ly), stroke: Stroke::new(1.0, p.border_subtle) });
            }
            tab.bottom() + em * 0.7
        }
        SectionKind::Chapter => {
            let label = tr!("viewer-doc-chapter-n", n = k + 1).to_uppercase();
            let g = lc.painter.layout_no_wrap(label, crate::theme::font::ui(lc.s * 0.7), p.text_tertiary);
            let ly = top + g.size().y / 2.0;
            let gx = (w - g.size().x) / 2.0;
            let rule = (em * 4.0).min(gx - 10.0).max(0.0);
            let stroke = Stroke::new(1.0, p.border_subtle);
            out.push(Piece::Line { a: pos2(gx - 10.0 - rule, ly), b: pos2(gx - 10.0, ly), stroke });
            out.push(Piece::Line {
                a: pos2(gx + g.size().x + 10.0, ly),
                b: pos2(gx + g.size().x + 10.0 + rule, ly),
                stroke,
            });
            let h = g.size().y;
            out.push(Piece::Text { pos: vec2(gx, top), galley: g, links: Vec::new() });
            top + h + em * 1.1
        }
    }
}

fn notes_title(x: f32, y: f32, w: f32, lc: &mut Lc<'_>, out: &mut Vec<Piece>) -> f32 {
    let em = lc.em();
    let ly = y + em * 0.8;
    out.push(Piece::Line {
        a: pos2(x, ly),
        b: pos2(x + w.min(em * 10.0), ly),
        stroke: Stroke::new(1.0, lc.p.border_strong),
    });
    let g = lc.painter.layout_no_wrap(
        tr!("viewer-doc-notes").to_string(),
        crate::theme::font::semibold(lc.s * 0.86),
        lc.p.text_secondary,
    );
    let h = g.size().y;
    out.push(Piece::Text { pos: vec2(x, ly + em * 0.4), galley: g, links: Vec::new() });
    ly + em * 0.4 + h + em * 0.3
}

fn note(n: &richdoc::Note, x: f32, y: f32, w: f32, lc: &mut Lc<'_>, out: &mut Vec<Piece>) -> f32 {
    let em = lc.em();
    let gutter = em * 1.8;
    let g = lc.painter.layout_no_wrap(n.label.clone(), crate::theme::font::ui(lc.s * 0.8), lc.p.accent);
    out.push(Piece::Text { pos: vec2(x, y), galley: g, links: Vec::new() });
    let saved = lc.s;
    lc.s *= 0.88;
    let y2 = blocks(&n.blocks, x + gutter, y, w - gutter, lc, out);
    lc.s = saved;
    y2.max(y + em)
}

fn picture(index: usize, alt: &str, x: f32, y: f32, w: f32, lc: &mut Lc<'_>, out: &mut Vec<Piece>) -> f32 {
    let em = lc.em();
    match lc.images.get(index).and_then(|i| i.pixels.as_ref()) {
        Some(px) => {
            let ppp = lc.painter.pixels_per_point().max(0.5);
            let natural = vec2(px.width as f32, px.height as f32) / ppp;
            let scale = (w / natural.x).min(1.0).min(em * 40.0 / natural.y.max(1.0));
            let size = natural * scale;
            let r = Rect::from_min_size(pos2(x + (w - size.x) / 2.0, y), size);
            out.push(Piece::Picture { rect: r, index });
            let mut yy = r.bottom();
            if !alt.trim().is_empty() && !alt.contains('.') {
                let spans = [Span { text: alt.to_string(), ..Span::default() }];
                let mut cap = Vec::new();
                let (j, _) = job(&spans, Kind::Small, w, lc);
                lc.unit -= 1;
                let g = lc.painter.layout_job(j);
                cap.push(Piece::Text {
                    pos: vec2(x + (w - g.size().x).max(0.0) / 2.0, yy + em * 0.3),
                    galley: g.clone(),
                    links: Vec::new(),
                });
                yy += em * 0.3 + g.size().y;
                out.extend(cap);
            }
            yy
        }
        None => {
            let name = lc.images.get(index).map(|i| i.name.as_str()).filter(|n| !n.is_empty()).unwrap_or(alt);
            let g = lc.painter.layout_no_wrap(
                format!("{}  {}", ph::IMAGE, tr!("viewer-doc-picture", name = name)),
                crate::theme::font::ui(lc.s * 0.86),
                lc.p.text_tertiary,
            );
            let r = Rect::from_min_size(pos2(x, y), vec2(w.min(g.size().x + em * 2.0), g.size().y + em));
            out.push(Piece::Frame { rect: r, stroke: Stroke::new(1.0, lc.p.border_subtle) });
            out.push(Piece::Text { pos: r.min.to_vec2() + vec2(em, em / 2.0), galley: g, links: Vec::new() });
            r.bottom()
        }
    }
}

/// Column widths of a table in width `w`: proportional to the longest cell text, never
/// below a few characters.
fn table_widths(rows: &[Vec<Vec<Block>>], w: f32, lc: &Lc<'_>) -> Vec<f32> {
    let em = lc.em();
    let n = rows.iter().map(Vec::len).max().unwrap_or(1).clamp(1, 64);
    let mut want = vec![em * 3.0; n];
    for row in rows.iter().take(400) {
        for (c, cell) in row.iter().enumerate().take(n) {
            let mut chars = 0usize;
            for b in cell {
                richdoc::for_each_unit(b, &mut |t| chars = chars.max(t.chars().count()));
            }
            want[c] = want[c].max((chars.min(60) as f32) * em * 0.62 + em * 1.4);
        }
    }
    let sum: f32 = want.iter().sum();
    if sum <= w {
        return want;
    }
    let min = (em * 2.2).min(w / n as f32);
    let scale = w / sum;
    let mut out: Vec<f32> = want.iter().map(|v| (v * scale).max(min)).collect();
    let total: f32 = out.iter().sum();
    if total > w {
        out = vec![w / n as f32; n];
    }
    out
}

fn table_row(
    row: &[Vec<Block>],
    widths: &[f32],
    x: f32,
    y: f32,
    header: bool,
    lc: &mut Lc<'_>,
    out: &mut Vec<Piece>,
) -> f32 {
    let em = lc.em();
    let pad = em * 0.45;
    let mut cells = Vec::new();
    let mut h: f32 = em * 1.2;
    let mut cx = x;
    let mut xs = Vec::new();
    for (c, wcol) in widths.iter().enumerate() {
        xs.push((cx, *wcol));
        if let Some(cell) = row.get(c) {
            let y2 = blocks(cell, cx + pad, y + pad, (wcol - 2.0 * pad).max(em), lc, &mut cells);
            // The last block's bottom margin is padding enough.
            h = h.max(y2 - y + pad * 0.3);
        }
        cx += wcol;
    }
    let stroke = Stroke::new(1.0, lc.p.border_strong.gamma_multiply(0.8));
    for (cx, wcol) in xs {
        let r = Rect::from_min_size(pos2(cx, y), vec2(wcol, h));
        if header {
            out.push(Piece::Fill { rect: r, color: lc.p.bg_surface2, radius: 0.0 });
        }
        out.push(Piece::Frame { rect: r, stroke });
    }
    out.extend(cells);
    y + h
}

/// Build the item list of a model (or its source).
fn items(model: &RichDoc, source: bool, lines: &mut Vec<usize>) -> Vec<Item> {
    let mut out = vec![Item::Pad];
    if source {
        let src = model.source.as_deref().unwrap_or("");
        lines.clear();
        lines.push(0);
        lines.extend(src.match_indices('\n').map(|(i, _)| i + 1));
        let n = lines.len();
        let mut i = 0;
        while i < n {
            out.push(Item::Source(i..(i + SOURCE_CHUNK).min(n)));
            i += SOURCE_CHUNK;
        }
        out.push(Item::Pad);
        return out;
    }
    if !model.warnings.is_empty() {
        out.push(Item::Warnings);
    }
    let mut next_section = 0;
    for (bi, b) in model.blocks.iter().enumerate() {
        while let Some(sec) = model.sections.get(next_section)
            && sec.block <= bi
        {
            if sec.block == bi {
                out.push(Item::Section { section: next_section, block: bi });
            }
            next_section += 1;
        }
        match b {
            Block::Table { rows } if rows.len() > 1 => {
                let mut unit0 = 0;
                for (r, row) in rows.iter().enumerate() {
                    out.push(Item::Row { block: bi, row: r, unit0 });
                    unit0 += row.iter().map(|c| richdoc::count_units(c)).sum::<usize>();
                }
            }
            Block::Footnotes { notes } => {
                out.push(Item::NotesTitle(bi));
                let mut unit0 = 0;
                for (n, note) in notes.iter().enumerate() {
                    out.push(Item::Note { block: bi, note: n, unit0 });
                    unit0 += richdoc::count_units(&note.blocks);
                }
            }
            _ => out.push(Item::Block(bi)),
        }
    }
    out.push(Item::Pad);
    out
}

/// A cheap height guess for an item not laid out yet.
fn estimate(item: &Item, model: &RichDoc, w: f32, em: f32, pad: f32) -> f32 {
    let per_line = (w / (em * 0.5)).max(10.0);
    let lines = |chars: usize| (chars as f32 / per_line).ceil().max(1.0);
    let units = |b: &Block| {
        let mut n = 0.0;
        richdoc::for_each_unit(b, &mut |t| n += lines(t.chars().count()));
        n
    };
    match item {
        Item::Pad => pad,
        Item::Warnings => em * 2.0,
        Item::Block(b) => match &model.blocks[*b] {
            Block::Image { .. } => em * 12.0,
            Block::PageBreak | Block::Rule => em * 2.0,
            b => units(b) * em * 1.5 + em * 0.7,
        },
        Item::Row { block, row, .. } => match &model.blocks[*block] {
            Block::Table { rows } => {
                let ncols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1) as f32;
                let cw = w / ncols;
                let per = (cw / (em * 0.5)).max(4.0);
                let mut h: f32 = 1.0;
                for cell in &rows[*row] {
                    let mut n = 0.0;
                    for b in cell {
                        richdoc::for_each_unit(b, &mut |t| n += (t.chars().count() as f32 / per).ceil().max(1.0));
                    }
                    h = h.max(n);
                }
                h * em * 1.5 + em
            }
            _ => em * 2.0,
        },
        Item::NotesTitle(_) => em * 3.0,
        Item::Note { .. } => em * 2.0,
        Item::Source(r) => r.len() as f32 * em * 1.35,
        Item::Section { section, .. } => em * if *section == 0 { 1.8 } else { 3.6 },
    }
}

/// Lay out item `i`.
fn lay_item(e: &Engine, i: usize, model: &RichDoc, w: f32, lc: &mut Lc<'_>) -> Laid {
    let mut pieces = Vec::new();
    let em = lc.em();
    let h = match &e.items[i] {
        Item::Pad if i + 1 == e.items.len() => e.pad_end,
        Item::Pad => e.pad,
        Item::Warnings => {
            let spans: Vec<Span> =
                model.warnings.iter().map(|w| Span { text: format!("{w}\n"), ..Span::default() }).collect();
            lc.block = usize::MAX;
            let mut j = job(&spans, Kind::Small, w, lc).0;
            for s in &mut j.sections {
                s.format.color = lc.p.warning;
            }
            let g = lc.painter.layout_job(j);
            let h = g.size().y;
            pieces.push(Piece::Text { pos: vec2(0.0, 0.0), galley: g, links: Vec::new() });
            h + em * 0.4
        }
        Item::Block(b) => {
            lc.block = *b;
            lc.unit = 0;
            // No top margin at the start, or right under a slide / chapter header.
            let first = *b == 0 || (i > 0 && matches!(e.items[i - 1], Item::Section { .. }));
            block(&model.blocks[*b], 0.0, 0.0, w, first, lc, &mut pieces)
        }
        Item::Row { block: b, row, unit0 } => {
            lc.block = *b;
            lc.unit = *unit0;
            let Block::Table { rows } = &model.blocks[*b] else { return Laid { h: 0.0, pieces } };
            let widths = e.cols.get(b).cloned().unwrap_or_else(|| table_widths(rows, w, lc));
            let y = table_row(&rows[*row], &widths, 0.0, 0.0, *row == 0, lc, &mut pieces);
            if *row + 1 == rows.len() { y + em * 0.7 } else { y }
        }
        Item::NotesTitle(_) => notes_title(0.0, 0.0, w, lc, &mut pieces),
        Item::Note { block: b, note: n, unit0 } => {
            lc.block = *b;
            lc.unit = *unit0;
            let Block::Footnotes { notes } = &model.blocks[*b] else { return Laid { h: 0.0, pieces } };
            note(&notes[*n], 0.0, 0.0, w, lc, &mut pieces) + em * 0.2
        }
        Item::Section { section, .. } => section_head(model, *section, w, lc, &mut pieces),
        Item::Source(r) => {
            let src = model.source.as_deref().unwrap_or("");
            let start = e.lines[r.start];
            let end = e.lines.get(r.end).copied().unwrap_or(src.len());
            let chunk = src[start..end].trim_end_matches('\n').replace('\t', "    ");
            let spans = [Span { text: chunk, ..Span::default() }];
            lc.block = usize::MAX;
            text(&spans, Kind::Mono, 0.0, 0.0, w, lc, &mut pieces)
        }
    };
    Laid { h, pieces }
}

/// The scrolling document column; returns a clicked link.
fn canvas(
    ui: &mut Ui,
    area: Rect,
    model: &RichDoc,
    id: Id,
    p: &Palette,
    o: Opts,
    mut view: Option<&mut DocView>,
) -> Option<String> {
    if area.width() < 40.0 || area.height() < 20.0 {
        return None;
    }
    let eng = engine(ui, id);
    let mut e = eng.lock().expect("engine");
    // Books read in a narrower column with larger type.
    let book = model.sections.first().is_some_and(|s| s.kind == SectionKind::Chapter) && !o.source;
    let base = match (o.compact, book) {
        (true, _) => 12.0,
        (false, true) => 15.0,
        (false, false) => 13.5,
    };
    let s = base * o.zoom;
    let em = crate::theme::font::px(s);
    let margin = if o.compact { 14.0 } else { (area.width() * 0.06).clamp(18.0, 56.0) };
    let max_w = if book { BOOK_MAX } else { PAGE_MAX };
    let page_w = (area.width() - 2.0 * margin - ew::SCROLLBAR).min(max_w * o.zoom).max(60.0);
    let page_x = area.left() + ((area.width() - ew::SCROLLBAR - page_w) / 2.0).max(margin.min(area.width() * 0.05));
    let dark = ui.visuals().dark_mode;
    let find = view
        .as_ref()
        .filter(|v| v.find.active())
        .map(|v| (v.find.query.clone(), v.find.case, v.find.whole_word, v.find.current, v.find.hits.len()));
    let key = LayoutKey {
        model: model as *const RichDoc as usize,
        width: page_w.round() as i32,
        zoom: s.to_bits(),
        dark,
        opts_compact: o.compact,
        source: o.source,
        find: find.clone(),
    };
    if e.key.as_ref() != Some(&key) {
        let rebuild = e.key.as_ref().is_none_or(|k| k.model != key.model || k.source != key.source);
        if rebuild {
            let mut lines = std::mem::take(&mut e.lines);
            e.items = items(model, o.source, &mut lines);
            e.lines = lines;
            e.textures.clear();
            if e.key.as_ref().is_some_and(|k| k.source != key.source) || e.key.is_none() {
                e.anchor = (0, 0.0);
            }
        }
        e.laid = vec![None; e.items.len()];
        e.pad = if o.compact { 12.0 } else { 28.0 };
        let pill = !o.compact && !o.source && view.is_some() && model.sections.len() > 1;
        e.pad_end = e.pad + if pill { PILL_H + 14.0 } else { 0.0 };
        let (pad, pad_end, last) = (e.pad, e.pad_end, e.items.len().saturating_sub(1));
        e.est = e
            .items
            .iter()
            .enumerate()
            .map(|(k, it)| if k == last { pad_end } else { estimate(it, model, page_w, em, pad) })
            .collect();
        e.hits.clear();
        if let Some(v) = view.as_ref().filter(|v| v.find.active()) {
            for (k, h) in v.find.hits.iter().enumerate() {
                let Hit { block, unit, range } = h;
                e.hits.entry((*block, *unit)).or_default().push((range.clone(), v.find.current == Some(k)));
            }
        }
        e.cols.clear();
        e.key = Some(key);
    }
    let n = e.items.len();
    if n <= 2 || model.blocks.is_empty() && !o.source {
        drop(e);
        super::message(ui, area, ph::FILE_DOC, "", tr!("viewer-doc-empty"), p);
        return None;
    }
    let painter = ui.painter_at(area);
    let hits = std::mem::take(&mut e.hits);
    let mut lc =
        Lc { painter: &painter, p, s, hits: &hits, block: 0, unit: 0, images: &model.images, page_bg: p.bg_surface1 };
    // Table column widths are shared by all rows of a table.
    let ensure = |e: &mut Engine, i: usize, lc: &mut Lc<'_>| -> f32 {
        if let Some(l) = &e.laid[i] {
            return l.h;
        }
        if let Item::Row { block, .. } = &e.items[i]
            && !e.cols.contains_key(block)
            && let Block::Table { rows } = &model.blocks[*block]
        {
            let w = table_widths(rows, page_w, lc);
            e.cols.insert(*block, w);
        }
        let l = lay_item(e, i, model, page_w, lc);
        let h = l.h;
        e.laid[i] = Some(Arc::new(l));
        h
    };
    let view_h = area.height();
    // ---- requests: go to a block (outline, find) ----
    if let Some(v) = view.as_deref_mut()
        && let Some(b) = v.goto.take()
    {
        let unit = v.find.current.and_then(|c| v.find.hits.get(c)).filter(|h| h.block == b).map(|h| h.unit);
        let mut target = e.items.iter().position(|it| it.block().is_some_and(|x| x >= b)).unwrap_or(n - 1);
        if let Some(u) = unit {
            // The table row / note holding the hit.
            let mut k = target;
            while k + 1 < n && e.items[k + 1].block() == Some(b) {
                let next0 = match &e.items[k + 1] {
                    Item::Row { unit0, .. } | Item::Note { unit0, .. } => *unit0,
                    _ => usize::MAX,
                };
                if next0 > u {
                    break;
                }
                k += 1;
            }
            target = k;
        }
        let back = if unit.is_some() { view_h * 0.3 } else { 0.0 };
        e.anchor = (target, -back);
    }
    // ---- scrolling input ----
    let resp = ui.interact(area, id.with("scroll"), Sense::hover());
    let mut dy = 0.0;
    if resp.hovered() || resp.contains_pointer() {
        dy -= ui.input(|i| i.smooth_scroll_delta.y);
    }
    if o.keys {
        let line = em * 3.0;
        ui.input(|i| {
            if i.key_pressed(Key::ArrowDown) {
                dy += line;
            }
            if i.key_pressed(Key::ArrowUp) {
                dy -= line;
            }
            if i.key_pressed(Key::PageDown) || (i.key_pressed(Key::Space) && !i.modifiers.shift) {
                dy += view_h * 0.9;
            }
            if i.key_pressed(Key::PageUp) || (i.key_pressed(Key::Space) && i.modifiers.shift) {
                dy -= view_h * 0.9;
            }
        });
        if ui.input(|i| i.key_pressed(Key::Home)) {
            e.anchor = (0, 0.0);
        }
        if ui.input(|i| i.key_pressed(Key::End)) {
            e.anchor = (n - 1, 1e9);
        }
    }
    e.anchor.1 += dy;
    // Normalize the anchor onto an item.
    loop {
        let (i, off) = e.anchor;
        if off < 0.0 && i > 0 {
            let h = ensure(&mut e, i - 1, &mut lc);
            e.anchor = (i - 1, off + h);
            continue;
        }
        if off < 0.0 {
            e.anchor.1 = 0.0;
        }
        let h = ensure(&mut e, i, &mut lc);
        if off >= h && i + 1 < n {
            e.anchor = (i + 1, off - h);
            continue;
        }
        break;
    }
    // Keep the end of the document at the bottom (no scrolling past it).
    {
        let mut below = -e.anchor.1;
        let mut k = e.anchor.0;
        while k < n && below < view_h {
            below += ensure(&mut e, k, &mut lc);
            k += 1;
        }
        if k >= n && below < view_h {
            let mut deficit = view_h - below;
            while deficit > 0.0 && (e.anchor.0 > 0 || e.anchor.1 > 0.0) {
                if e.anchor.1 >= deficit {
                    e.anchor.1 -= deficit;
                    deficit = 0.0;
                } else {
                    deficit -= e.anchor.1;
                    if e.anchor.0 == 0 {
                        e.anchor.1 = 0.0;
                        break;
                    }
                    let prev = e.anchor.0 - 1;
                    let h = ensure(&mut e, prev, &mut lc);
                    e.anchor = (e.anchor.0 - 1, h);
                }
            }
        }
    }
    // ---- paint ----
    let col = Rect::from_min_max(
        pos2(page_x - margin * 0.6, area.top()),
        pos2(page_x + page_w + margin * 0.6, area.bottom()),
    );
    painter.rect_filled(col, CornerRadius::ZERO, p.bg_surface1);
    painter.vline(col.left(), area.y_range(), Stroke::new(1.0, p.border_subtle));
    painter.vline(col.right(), area.y_range(), Stroke::new(1.0, p.border_subtle));
    let mut clicked: Option<String> = None;
    let mut y = area.top() - e.anchor.1;
    let mut cu = ui.new_child(egui::UiBuilder::new().max_rect(area));
    cu.set_clip_rect(area.intersect(ui.clip_rect()));
    let mut i = e.anchor.0;
    let hover = ui.input(|inp| inp.pointer.hover_pos());
    while i < n && y < area.bottom() {
        ensure(&mut e, i, &mut lc);
        let laid = e.laid[i].clone().expect("laid out");
        let origin = vec2(page_x, y);
        for (k, piece) in laid.pieces.iter().enumerate() {
            match piece {
                Piece::Fill { rect, color, radius } => {
                    painter.rect_filled(rect.translate(origin), CornerRadius::same(*radius as u8), *color);
                }
                Piece::Frame { rect, stroke } => {
                    painter.rect_stroke(rect.translate(origin), CornerRadius::ZERO, *stroke, StrokeKind::Inside);
                }
                Piece::Line { a, b, stroke } => {
                    painter.line_segment([*a + origin, *b + origin], *stroke);
                }
                Piece::Picture { rect, index } => {
                    let r = rect.translate(origin);
                    if r.intersects(area) {
                        let tex = e.textures.get(index).cloned().or_else(|| {
                            let px = model.images.get(*index)?.pixels.as_ref()?;
                            let img = egui::ColorImage::from_rgba_unmultiplied(
                                [px.width as usize, px.height as usize],
                                &px.rgba,
                            );
                            let t = ui.ctx().load_texture(
                                format!("soyuz.doc.{id:?}.{index}"),
                                img,
                                egui::TextureOptions::LINEAR,
                            );
                            e.textures.insert(*index, t.clone());
                            Some(t)
                        });
                        if let Some(t) = tex {
                            painter.image(
                                t.id(),
                                r,
                                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                    }
                }
                Piece::Text { pos, galley, links } => {
                    let at = pos2(origin.x + pos.x, origin.y + pos.y);
                    let r = Rect::from_min_size(at, galley.size());
                    if !r.intersects(area) {
                        continue;
                    }
                    let tid = id.with(("t", i, k));
                    let resp = cu.interact(r.intersect(area), tid, Sense::click_and_drag());
                    let mut link_hit = None;
                    if !links.is_empty()
                        && let Some(hp) = hover
                        && r.contains(hp)
                    {
                        let cc = galley.cursor_from_pos(hp - at);
                        let byte = galley
                            .job
                            .text
                            .char_indices()
                            .nth(cc.index.into())
                            .map(|x| x.0)
                            .unwrap_or(galley.job.text.len());
                        link_hit = links.iter().find(|(rg, _)| rg.contains(&byte)).map(|(_, u)| u.clone());
                    }
                    if let Some(url) = &link_hit {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        resp.clone().on_hover_text(url.as_str());
                        if resp.clicked() {
                            clicked = Some(url.clone());
                        }
                    }
                    LabelSelectionState::label_text_selection(
                        &cu,
                        &resp,
                        at,
                        galley.clone(),
                        p.text_primary,
                        Stroke::NONE,
                    );
                }
            }
        }
        y += laid.h;
        i += 1;
    }
    // ---- scrollbar ----
    let total: f64 = (0..n).map(|k| e.laid[k].as_ref().map(|l| l.h).unwrap_or(e.est[k]) as f64).sum::<f64>();
    let mut pos: f64 = (0..e.anchor.0).map(|k| e.laid[k].as_ref().map(|l| l.h).unwrap_or(e.est[k]) as f64).sum::<f64>()
        + e.anchor.1 as f64;
    let bar = Rect::from_min_max(pos2(area.right() - ew::SCROLLBAR, area.top()), area.max);
    let before = pos;
    ew::vscroll(ui, bar, id.with("vbar"), total, view_h as f64, &mut pos, p);
    if (pos - before).abs() > 0.5 {
        let mut acc = 0.0f64;
        let mut k = 0;
        while k < n {
            let h = e.laid[k].as_ref().map(|l| l.h).unwrap_or(e.est[k]) as f64;
            if acc + h > pos {
                break;
            }
            acc += h;
            k += 1;
        }
        e.anchor = (k.min(n - 1), (pos - acc).max(0.0) as f32);
    }
    e.hits = hits;
    if let Some(v) = view {
        // The first block in view (the outline marks its heading).
        v.scroll = e.items.get(e.anchor.0).and_then(Item::block).unwrap_or(0);
        if !o.source {
            v.report_top(model, v.scroll);
        }
    }
    clicked
}

// ---- outline and find bar -----------------------------------------------------------

fn sidebar(view: &mut DocView, model: &RichDoc, ui: &mut Ui, r: Rect, id: Id, p: &Palette) {
    ui.painter().rect_filled(r, CornerRadius::ZERO, p.bg_surface1);
    ui.painter().vline(r.right() - 0.5, r.y_range(), Stroke::new(1.0, p.border_subtle));
    let title = if model.is_slides() {
        tr!("viewer-doc-slides")
    } else if !model.toc.is_empty() {
        tr!("viewer-doc-contents")
    } else {
        tr!("viewer-doc-outline")
    };
    ui.painter().text(
        pos2(r.left() + 14.0, r.top() + 16.0),
        Align2::LEFT_CENTER,
        title,
        crate::theme::font::semibold(11.5),
        p.text_secondary,
    );
    let list = Rect::from_min_max(pos2(r.left(), r.top() + 32.0), r.max);
    let items = richdoc::outline(model);
    if items.is_empty() {
        ui.painter().text(
            pos2(r.left() + 14.0, list.top() + 12.0),
            Align2::LEFT_CENTER,
            tr!("viewer-doc-outline-empty"),
            crate::theme::font::ui(11.5),
            p.text_tertiary,
        );
        return;
    }
    let row_h = 24.0;
    let eng = engine(ui, id);
    let mut scroll = eng.lock().expect("engine").sidebar_scroll;
    let resp = ui.interact(list, id.with("outline"), Sense::hover());
    if resp.contains_pointer() {
        scroll -= ui.input(|i| i.smooth_scroll_delta.y);
    }
    let total = items.len() as f32 * row_h;
    scroll = scroll.clamp(0.0, (total - list.height()).max(0.0));
    let slides = model.is_slides();
    let current = if slides { view.section } else { items.iter().rposition(|it| it.block <= view.scroll) };
    let painter = ui.painter_at(list);
    let min_level = items.iter().map(|i| i.level).min().unwrap_or(1);
    for (k, it) in items.iter().enumerate() {
        let y = list.top() + k as f32 * row_h - scroll;
        if y + row_h < list.top() || y > list.bottom() {
            continue;
        }
        let rr = Rect::from_min_size(pos2(list.left() + 4.0, y), vec2(list.width() - 8.0, row_h));
        let resp = ui.interact(rr.intersect(list), id.with(("ol", k)), Sense::click());
        crate::ui::a11y::list_item(ui, resp.id, rr, &it.text, current == Some(k), k, items.len());
        if current == Some(k) {
            painter.rect_filled(rr, CornerRadius::same(4), p.accent_subtle);
        } else if resp.hovered() {
            painter.rect_filled(rr, CornerRadius::same(4), p.bg_surface2);
        }
        let indent = (it.level.saturating_sub(min_level)) as f32 * 12.0;
        let font =
            if it.level <= min_level { crate::theme::font::semibold(12.0) } else { crate::theme::font::ui(12.0) };
        let hidden = slides && model.sections.get(k).is_some_and(|s| s.hidden);
        let color = if current == Some(k) {
            p.accent
        } else if hidden {
            p.text_tertiary
        } else {
            p.text_primary
        };
        let g = crate::ui::widgets::trunc_galley(&painter, &it.text, font, color, rr.width() - 16.0 - indent);
        painter.galley(pos2(rr.left() + 8.0 + indent, rr.center().y - g.size().y / 2.0), g, color);
        if resp.clicked() {
            if slides {
                view.goto_section(model, k);
            } else {
                view.goto = Some(it.block);
            }
        }
    }
    eng.lock().expect("engine").sidebar_scroll = scroll;
}

/// "Slide 3 of 12" with previous / next buttons, floating at the bottom of the page.
fn section_pill(view: &mut DocView, model: &RichDoc, ui: &mut Ui, area: Rect, id: Id, p: &Palette) {
    let Some(label) = view.section_label(model) else { return };
    let font = crate::theme::font::ui(11.5);
    let g = ui.painter().layout_no_wrap(label, font, p.text_secondary);
    let w = g.size().x + 2.0 * 28.0 + 16.0;
    if area.width() < w + 40.0 || area.height() < PILL_H * 3.0 {
        return;
    }
    let cx = area.center().x - ew::SCROLLBAR / 2.0;
    let r = Rect::from_center_size(pos2(cx, area.bottom() - 14.0 - PILL_H / 2.0), vec2(w, PILL_H));
    let painter = ui.painter_at(area);
    painter.rect_filled(
        r.translate(vec2(0.0, 1.5)),
        CornerRadius::same(15),
        Color32::from_black_alpha((p.shadow_alpha * 255.0) as u8),
    );
    painter.rect_filled(r, CornerRadius::same(15), p.bg_surface2);
    painter.rect_stroke(r, CornerRadius::same(15), Stroke::new(1.0, p.border_subtle), StrokeKind::Inside);
    painter.galley(pos2(r.center().x - g.size().x / 2.0, r.center().y - g.size().y / 2.0), g, p.text_secondary);
    let slides = model.is_slides();
    let (prev_tip, next_tip) = if slides {
        (tr!("viewer-doc-prev-slide"), tr!("viewer-doc-next-slide"))
    } else {
        (tr!("viewer-doc-prev-chapter"), tr!("viewer-doc-next-chapter"))
    };
    let cur = view.section.unwrap_or(0);
    let last = model.sections.len() - 1;
    let br = |x: f32| Rect::from_center_size(pos2(x, r.center().y), vec2(24.0, 24.0));
    if ew::icon_at(ui, br(r.left() + 17.0), id.with("sec.prev"), ph::CARET_LEFT, prev_tip, cur > 0, p) {
        view.step_section(model, false);
    }
    if ew::icon_at(ui, br(r.right() - 17.0), id.with("sec.next"), ph::CARET_RIGHT, next_tip, cur < last, p) {
        view.step_section(model, true);
    }
}

fn find_bar(view: &mut DocView, model: &RichDoc, ui: &mut Ui, r: Rect, env: &mut ViewEnv<'_>) {
    let p = env.p;
    let id = env.id.with("doc.find");
    ui.painter().rect_filled(r, CornerRadius::ZERO, p.bg_surface2.gamma_multiply(0.5));
    let field_w = (r.width() - 260.0).clamp(110.0, 420.0);
    let fr = Rect::from_min_size(pos2(r.left() + 8.0, r.center().y - 12.0), vec2(field_w, 24.0));
    let fid = id.with("field");
    let resp = ew::field(ui, fr, fid, &mut view.find.query, tr!("viewer-doc-find-hint"), false);
    env.focus.push(fid);
    if std::mem::take(&mut view.find.focus) {
        resp.request_focus();
        if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), fid) {
            let n = view.find.query.chars().count();
            st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(n),
            )));
            st.store(ui.ctx(), fid);
        }
    }
    view.field_focus |= resp.has_focus();
    if (resp.has_focus() || resp.lost_focus()) && ui.input(|i| i.key_pressed(Key::Enter)) {
        let back = ui.input(|i| i.modifiers.shift);
        view.find_step(Some(model), !back);
        resp.request_focus();
    }
    let mut x = fr.right() + 6.0;
    let mut chip = |ui: &mut Ui, label: &str, tip: &str, v: &mut bool| {
        let cr = Rect::from_min_size(pos2(x, r.center().y - 11.0), vec2(26.0, 22.0));
        x += 28.0;
        if ew::chip(ui, cr, id.with(("chip", label)), label, tip, *v, p) {
            *v = !*v;
        }
    };
    chip(ui, "Aa", tr!("editors-find-match-case"), &mut view.find.case);
    chip(ui, "W", tr!("editors-find-whole-word"), &mut view.find.whole_word);
    view.refresh_find(model);
    let right = r.right() - 8.0;
    let ir = |i: f32| Rect::from_min_size(pos2(right - 26.0 * (i + 1.0), r.center().y - 12.0), vec2(24.0, 24.0));
    let count = if view.find.query.is_empty() {
        String::new()
    } else if view.find.hits.is_empty() {
        tr!("viewer-doc-find-none").to_string()
    } else {
        tr!("viewer-doc-find-of", current = view.find.current.map(|c| c + 1).unwrap_or(0), count = view.find.hits.len())
            .to_string()
    };
    let room = (ir(2.0).left() - x - 10.0).max(0.0);
    if room > 20.0 && !count.is_empty() {
        let color = if view.find.hits.is_empty() { p.warning } else { p.text_secondary };
        let g = crate::ui::widgets::trunc_galley(ui.painter(), &count, crate::theme::font::ui(11.5), color, room);
        ui.painter().galley(pos2(x + 4.0, r.center().y - g.size().y / 2.0), g, color);
    }
    if ew::icon_at(ui, ir(0.0), id.with("close"), ph::X, tr!("editors-find-close"), true, p) {
        view.close_bars();
    }
    let any = !view.find.hits.is_empty();
    if ew::icon_at(ui, ir(1.0), id.with("next"), ph::ARROW_DOWN, tr!("editors-find-next"), any, p) {
        view.find_step(Some(model), true);
    }
    if ew::icon_at(ui, ir(2.0), id.with("prev"), ph::ARROW_UP, tr!("editors-find-prev"), any, p) {
        view.find_step(Some(model), false);
    }
    ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, p.border_subtle));
}
