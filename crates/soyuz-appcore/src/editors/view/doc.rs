//! The document viewer's per-tab state (family RichDoc; owned by the documents agent,
//! `docs/VIEWERS-CONTRACT.md`): text zoom, scroll, the outline sidebar, the source view
//! (Markdown / RTF text), find, and slide / chapter stepping for sectioned documents
//! (PPTX, ODP, EPUB: `ViewerNextSheet` / `ViewerPrevSheet`, `]` / `[`).
//!
//! Find works on the model's text units (`formats::richdoc::for_each_unit`: one per
//! paragraph-like block, in reading order). A match is `(top-level block, unit within it,
//! byte range)`; the painters number the units the same way to highlight them, and
//! [`DocView::goto`] asks them to bring a block into view.

use std::ops::Range;

use soyuz_core::config::{Action, ViewerLinks};

use super::{Outcome, ViewCfg};
use crate::formats::richdoc::{self, RichDoc};

const ZOOM_STEP: f32 = 1.1;
/// Matches kept by one search.
pub const MAX_MATCHES: usize = 20_000;

/// One find hit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// Index into `RichDoc::blocks`.
    pub block: usize,
    /// The text unit within the block (see `richdoc::for_each_unit`).
    pub unit: usize,
    /// Byte range in the unit's text.
    pub range: Range<usize>,
}

/// The find bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DocFind {
    pub open: bool,
    pub query: String,
    pub case: bool,
    pub whole_word: bool,
    /// The frontend should focus (and select) the query field.
    pub focus: bool,
    pub hits: Vec<Hit>,
    /// The current hit.
    pub current: Option<usize>,
    /// What `hits` were computed for: (query, case, whole word, model identity).
    key: Option<(String, bool, bool, usize)>,
}

impl DocFind {
    /// The active query (open and non-empty).
    pub fn active(&self) -> bool {
        self.open && !self.query.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DocView {
    /// Text scale (1.0 = the UI font size).
    pub zoom: f32,
    /// First line in view (the terminal; the GUI keeps its own pixel position).
    pub scroll: usize,
    /// Bring this top-level block into view (outline, find), taken by the painter.
    pub goto: Option<usize>,
    /// The outline (headings) is shown.
    pub sidebar: bool,
    /// The file's own text instead of the rendered document (Markdown, RTF).
    pub source: bool,
    pub field_focus: bool,
    /// `[viewers] external_links`.
    pub links: ViewerLinks,
    pub find: DocFind,
    /// The GUI has a text selection: `ViewerCopy` copies it instead of the whole text.
    pub has_selection: bool,
    /// Copy the selection on the next frame (set by `ViewerCopy`, taken by the painter).
    pub copy_selection: bool,
    /// The slide / chapter in view (`RichDoc::sections`), kept by [`DocView::report_top`]
    /// and the section steps.
    pub section: Option<usize>,
    /// The top-level block at the top of the view, as last reported by a painter.
    top_block: Option<usize>,
    /// A section step happened: the next report keeps its section even when the view
    /// could not scroll that far (the last slides fit on one screen).
    pinned: bool,
    /// A devscript `section=<n>` waiting for the model ([`DocView::sync`]).
    pub pending_section: Option<usize>,
}

impl DocView {
    pub fn new(cfg: &ViewCfg) -> Self {
        let mut v = DocView {
            zoom: 1.0,
            scroll: 0,
            goto: None,
            sidebar: false,
            source: false,
            field_focus: false,
            links: ViewerLinks::Ask,
            find: DocFind::default(),
            has_selection: false,
            copy_selection: false,
            section: None,
            top_block: None,
            pinned: false,
            pending_section: None,
        };
        v.set_config(cfg);
        v
    }

    pub fn set_config(&mut self, cfg: &ViewCfg) {
        self.links = cfg.external_links;
    }

    pub fn command(&mut self, a: &Action, model: Option<&RichDoc>) -> Outcome {
        match a {
            Action::ViewerZoomIn => self.zoom = (self.zoom * ZOOM_STEP).min(4.0),
            Action::ViewerZoomOut => self.zoom = (self.zoom / ZOOM_STEP).max(0.5),
            Action::ViewerFit | Action::ViewerResetView => self.zoom = 1.0,
            Action::ViewerToggleSidebar => self.sidebar = !self.sidebar,
            Action::ViewerToggleSource => {
                if model.is_some_and(|m| m.source.is_none()) {
                    return Outcome::Ignored;
                }
                self.source = !self.source;
                self.scroll = 0;
            }
            Action::ViewerNextSheet | Action::ViewerPrevSheet => {
                let Some(m) = model.filter(|m| m.sections.len() > 1) else { return Outcome::Ignored };
                self.step_section(m, *a == Action::ViewerNextSheet);
            }
            Action::ViewerCopy => {
                if self.has_selection {
                    self.copy_selection = true;
                    return Outcome::Done;
                }
                let Some(m) = model else { return Outcome::Ignored };
                return Outcome::Copy(if self.source { m.source.clone().unwrap_or_default() } else { plain_text(m) });
            }
            _ => return Outcome::Ignored,
        }
        Outcome::Done
    }

    /// The editor commands a document takes (find, next / previous, match case, whole
    /// word). `false`: not one of them.
    pub fn editor_command(&mut self, a: &Action, model: Option<&RichDoc>) -> bool {
        match a {
            Action::EditorFind => {
                self.find.open = true;
                self.find.focus = true;
                self.source = false;
            }
            Action::EditorFindNext => self.find_step(model, true),
            Action::EditorFindPrev => self.find_step(model, false),
            Action::EditorMatchCase if self.find.open => self.find.case = !self.find.case,
            Action::EditorWholeWord if self.find.open => self.find.whole_word = !self.find.whole_word,
            _ => return false,
        }
        if let Some(m) = model {
            self.refresh_find(m);
        }
        true
    }

    pub fn close_bars(&mut self) -> bool {
        if self.find.open {
            self.find.open = false;
            self.find.hits.clear();
            self.find.current = None;
            self.find.key = None;
            self.field_focus = false;
            return true;
        }
        false
    }

    /// Recompute the hits when the query, its options or the model changed (cheap when
    /// nothing did). The current hit becomes the first one at or after the view.
    pub fn refresh_find(&mut self, m: &RichDoc) {
        let ident = m as *const RichDoc as usize;
        let key = (self.find.query.clone(), self.find.case, self.find.whole_word, ident);
        if !self.find.active() {
            self.find.hits.clear();
            self.find.current = None;
            self.find.key = None;
            return;
        }
        if self.find.key.as_ref() == Some(&key) {
            return;
        }
        self.find.key = Some(key);
        self.find.hits = find_hits(m, &self.find.query, self.find.case, self.find.whole_word);
        self.find.current = if self.find.hits.is_empty() { None } else { Some(0) };
        if let Some(h) = self.find.current.and_then(|i| self.find.hits.get(i)) {
            self.goto = Some(h.block);
        }
    }

    /// Next / previous hit (wrapping), brought into view.
    pub fn find_step(&mut self, model: Option<&RichDoc>, forward: bool) {
        if !self.find.open {
            self.find.open = true;
            self.find.focus = true;
            return;
        }
        if let Some(m) = model {
            self.refresh_find(m);
        }
        let n = self.find.hits.len();
        if n == 0 {
            return;
        }
        let next = match self.find.current {
            None => 0,
            Some(c) if forward => (c + 1) % n,
            Some(c) => (c + n - 1) % n,
        };
        self.find.current = Some(next);
        self.goto = Some(self.find.hits[next].block);
    }

    /// `editor:view=richdoc=<cmd>=<value>`: `find=<text>`, `next`, `prev`, `outline`,
    /// `goto=<block>`, `section=<n>` (1-based slide / chapter; applied on the next frame).
    pub fn devscript(&mut self, cmd: &str, val: &str) -> bool {
        match cmd {
            "find" => {
                self.find.open = true;
                self.find.query = val.to_string();
                self.source = false;
            }
            "next" => self.find_step(None, true),
            "prev" => self.find_step(None, false),
            "outline" => self.sidebar = true,
            "goto" => match val.parse() {
                Ok(b) => self.goto = Some(b),
                Err(_) => return false,
            },
            "section" => match val.parse::<usize>() {
                Ok(n) if n > 0 => self.pending_section = Some(n - 1),
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    /// Apply requests that needed the model (called by the painters every frame).
    pub fn sync(&mut self, m: &RichDoc) {
        if let Some(k) = self.pending_section.take() {
            self.goto_section(m, k);
        }
    }

    /// Go to section `k` (clamped) of `m`.
    pub fn goto_section(&mut self, m: &RichDoc, k: usize) {
        let Some(last) = m.sections.len().checked_sub(1) else { return };
        let k = k.min(last);
        self.section = Some(k);
        self.goto = Some(m.sections[k].block);
        self.pinned = true;
        self.source = false;
    }

    /// The next / previous slide or chapter.
    pub fn step_section(&mut self, m: &RichDoc, forward: bool) {
        let cur = self.section.or_else(|| self.top_block.and_then(|b| m.section_at(b)));
        let k = match (cur, forward) {
            (None, _) => 0,
            (Some(c), true) => c + 1,
            (Some(c), false) => c.saturating_sub(1),
        };
        self.goto_section(m, k);
    }

    /// A painter tells which top-level block is at the top of the view: the current
    /// section follows it (but not right after a step, see `pinned`).
    pub fn report_top(&mut self, m: &RichDoc, block: usize) {
        if std::mem::take(&mut self.pinned) {
            self.top_block = Some(block);
            return;
        }
        if self.top_block != Some(block) || self.section.is_none() {
            self.top_block = Some(block);
            self.section = m.section_at(block).or((!m.sections.is_empty()).then_some(0));
        }
    }

    /// "Slide 3 of 12" / "Chapter 2 of 9" for a sectioned document.
    pub fn section_label(&self, m: &RichDoc) -> Option<String> {
        let n = m.sections.len();
        if n == 0 {
            return None;
        }
        let current = self.section.unwrap_or(0).min(n - 1) + 1;
        Some(if m.is_slides() {
            tr!("viewer-doc-slide-of", current = current, count = n).to_string()
        } else {
            tr!("viewer-doc-chapter-of", current = current, count = n).to_string()
        })
    }

    /// Scroll the terminal view by `delta` lines (clamped by the renderer).
    pub fn scroll_by(&mut self, delta: isize) {
        self.scroll = self.scroll.saturating_add_signed(delta);
    }
}

/// Byte ranges of `query` in `hay` (case-insensitive unless `case`; `whole` keeps hits
/// with no letter or digit on either side).
pub fn find_in(hay: &str, query: &str, case: bool, whole: bool) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    if query.is_empty() {
        return out;
    }
    let fold = |c: char| if case { c } else { c.to_lowercase().next().unwrap_or(c) };
    let q: Vec<char> = query.chars().map(fold).collect();
    let h: Vec<(usize, char)> = hay.char_indices().map(|(i, c)| (i, fold(c))).collect();
    if q.len() > h.len() {
        return out;
    }
    let mut i = 0;
    while i + q.len() <= h.len() {
        if h[i..i + q.len()].iter().map(|x| x.1).eq(q.iter().copied()) {
            let end_i = i + q.len();
            let ok = !whole
                || ((i == 0 || !h[i - 1].1.is_alphanumeric()) && (end_i == h.len() || !h[end_i].1.is_alphanumeric()));
            if ok {
                let end = h.get(end_i).map(|x| x.0).unwrap_or(hay.len());
                out.push(h[i].0..end);
                i = end_i;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Every hit of `query` in the document (at most [`MAX_MATCHES`]).
pub fn find_hits(m: &RichDoc, query: &str, case: bool, whole: bool) -> Vec<Hit> {
    let mut hits = Vec::new();
    for (bi, b) in m.blocks.iter().enumerate() {
        let mut unit = 0;
        richdoc::for_each_unit(b, &mut |t| {
            if hits.len() < MAX_MATCHES {
                for r in find_in(t, query, case, whole) {
                    hits.push(Hit { block: bi, unit, range: r });
                }
            }
            unit += 1;
        });
        if hits.len() >= MAX_MATCHES {
            hits.truncate(MAX_MATCHES);
            break;
        }
    }
    hits
}

/// The document as plain text (paragraphs on their own lines, table cells tab-separated,
/// list markers kept).
pub fn plain_text(m: &RichDoc) -> String {
    use crate::formats::richdoc::Block;
    fn walk(blocks: &[Block], out: &mut Vec<String>) {
        for b in blocks {
            match b {
                Block::Heading { spans: s, .. } | Block::Paragraph { spans: s } => out.push(richdoc::spans_text(s)),
                Block::ListItem { depth, marker, spans } => out.push(format!(
                    "{}{}{}",
                    "  ".repeat(*depth as usize),
                    if marker.is_empty() { String::new() } else { format!("{marker} ") },
                    richdoc::spans_text(spans)
                )),
                Block::Code { text } => out.push(text.clone()),
                Block::Quote { blocks } => walk(blocks, out),
                Block::Table { rows } => {
                    for row in rows {
                        let mut cells = Vec::new();
                        for cell in row {
                            let mut c = Vec::new();
                            walk(cell, &mut c);
                            cells.push(c.join(" "));
                        }
                        out.push(cells.join("\t"));
                    }
                }
                Block::Footnotes { notes } => {
                    for n in notes {
                        let mut c = Vec::new();
                        walk(&n.blocks, &mut c);
                        out.push(format!("[{}] {}", n.label, c.join(" ")));
                    }
                }
                Block::Image { alt, .. } => out.push(format!("[{alt}]")),
                Block::Rule | Block::PageBreak => out.push(String::new()),
            }
        }
    }
    let mut out = Vec::new();
    walk(&m.blocks, &mut out);
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::Format;
    use crate::formats::richdoc::{Block, Span};

    fn doc() -> RichDoc {
        let p = |t: &str| Block::Paragraph { spans: vec![Span { text: t.into(), ..Span::default() }] };
        RichDoc {
            format: Format::Markdown,
            title: None,
            blocks: vec![
                p("Alpha beta"),
                Block::Table { rows: vec![vec![vec![p("beta")], vec![p("gamma Beta")]]] },
                p("alphabet"),
            ],
            images: Vec::new(),
            facts: Vec::new(),
            warnings: Vec::new(),
            source: Some("# x".into()),
            sections: Vec::new(),
            toc: Vec::new(),
        }
    }

    #[test]
    fn find_counts_units_and_steps() {
        assert_eq!(find_in("İstanbul ISTANBUL", "istanbul", false, false).len(), 2);
        assert_eq!(find_in("aaa", "aa", false, false), vec![0..2]);
        assert_eq!(find_in("alpha alphabet", "alpha", false, true), vec![0..5]);
        let m = doc();
        let hits = find_hits(&m, "beta", false, false);
        assert_eq!(hits.len(), 3, "not inside \"alphabet\"");
        assert_eq!(hits[1], Hit { block: 1, unit: 0, range: 0..4 });
        assert_eq!(hits[2], Hit { block: 1, unit: 1, range: 6..10 });
        assert_eq!(find_hits(&m, "beta", true, false).len(), 2);
        assert_eq!(find_hits(&m, "alpha", false, true).len(), 1, "whole word");
        let mut v = DocView::new(&ViewCfg::default());
        assert!(v.editor_command(&Action::EditorFind, Some(&m)));
        v.find.query = "beta".into();
        v.refresh_find(&m);
        assert_eq!(v.find.current, Some(0));
        v.find_step(Some(&m), false);
        assert_eq!(v.find.current, Some(2));
        assert_eq!(v.goto, Some(1));
        assert!(v.close_bars());
        assert!(!v.close_bars());
    }

    #[test]
    fn copy_source_and_selection() {
        let m = doc();
        let mut v = DocView::new(&ViewCfg::default());
        assert_eq!(
            v.command(&Action::ViewerCopy, Some(&m)),
            Outcome::Copy("Alpha beta\nbeta\tgamma Beta\nalphabet".into())
        );
        v.command(&Action::ViewerToggleSource, Some(&m));
        assert_eq!(v.command(&Action::ViewerCopy, Some(&m)), Outcome::Copy("# x".into()));
        v.has_selection = true;
        assert_eq!(v.command(&Action::ViewerCopy, Some(&m)), Outcome::Done);
        assert!(v.copy_selection);
        assert!(v.devscript("goto", "2") && v.goto == Some(2));
    }

    #[test]
    fn section_steps_follow_the_view() {
        use crate::formats::richdoc::{Section, SectionKind};
        let mut m = doc();
        assert_eq!(DocView::new(&ViewCfg::default()).command(&Action::ViewerNextSheet, Some(&m)), Outcome::Ignored);
        m.sections = (0..3)
            .map(|k| Section { kind: SectionKind::Slide, title: format!("s{k}"), block: k, hidden: false })
            .collect();
        let mut v = DocView::new(&ViewCfg::default());
        v.report_top(&m, 0);
        assert_eq!(v.section, Some(0));
        assert_eq!(v.section_label(&m), Some(tr!("viewer-doc-slide-of", current = 1, count = 3).to_string()));
        assert_eq!(v.command(&Action::ViewerNextSheet, Some(&m)), Outcome::Done);
        assert_eq!((v.section, v.goto), (Some(1), Some(1)));
        // The view could not scroll that far: the step still counts.
        v.report_top(&m, 0);
        assert_eq!(v.section, Some(1));
        v.command(&Action::ViewerNextSheet, Some(&m));
        v.command(&Action::ViewerNextSheet, Some(&m));
        assert_eq!(v.section, Some(2), "clamped at the last slide");
        v.command(&Action::ViewerPrevSheet, Some(&m));
        assert_eq!(v.section, Some(1));
        // Scrolling moves the current section.
        v.report_top(&m, 1);
        v.report_top(&m, 2);
        assert_eq!(v.section, Some(2));
        assert!(v.devscript("section", "1"));
        assert!(!v.devscript("section", "0"));
        v.sync(&m);
        assert_eq!((v.section, v.goto), (Some(0), Some(0)));
    }
}
