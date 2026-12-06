//! The document viewer's per-tab state (family RichDoc; owned by the documents agent,
//! `docs/VIEWERS-CONTRACT.md`): text zoom, scroll, the outline sidebar, the source view
//! (Markdown / RTF text) and find.

use soyuz_core::config::{Action, ViewerLinks};

use super::{Outcome, ViewCfg};
use crate::formats::richdoc::RichDoc;

const ZOOM_STEP: f32 = 1.1;

#[derive(Clone, Debug, PartialEq)]
pub struct DocView {
    /// Text scale (1.0 = the UI font size).
    pub zoom: f32,
    /// First block in view.
    pub scroll: usize,
    /// The outline (headings) is shown.
    pub sidebar: bool,
    /// The file's own text instead of the rendered document (textual formats).
    pub source: bool,
    pub field_focus: bool,
    /// `[viewers] external_links`.
    pub links: ViewerLinks,
}

impl DocView {
    pub fn new(cfg: &ViewCfg) -> Self {
        let mut v = DocView {
            zoom: 1.0,
            scroll: 0,
            sidebar: false,
            source: false,
            field_focus: false,
            links: ViewerLinks::Ask,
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
            Action::ViewerToggleSource => self.source = !self.source,
            Action::ViewerCopy => {
                let Some(m) = model else { return Outcome::Ignored };
                return Outcome::Copy(plain_text(m));
            }
            _ => return Outcome::Ignored,
        }
        Outcome::Done
    }

    pub fn close_bars(&mut self) -> bool {
        false
    }

    /// `editor:view=richdoc=<cmd>=<value>` (documents-agent commands, e.g. `find=text`).
    pub fn devscript(&mut self, cmd: &str, val: &str) -> bool {
        let _ = (cmd, val);
        false
    }
}

/// The document as plain text (paragraphs on their own lines).
pub fn plain_text(m: &RichDoc) -> String {
    use crate::formats::richdoc::Block;
    fn spans(s: &[crate::formats::richdoc::Span]) -> String {
        s.iter().map(|s| s.text.as_str()).collect()
    }
    fn walk(blocks: &[Block], out: &mut Vec<String>) {
        for b in blocks {
            match b {
                Block::Heading { spans: s, .. } | Block::Paragraph { spans: s } | Block::ListItem { spans: s, .. } => {
                    out.push(spans(s))
                }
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
                Block::Image { .. } | Block::Rule => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(&m.blocks, &mut out);
    out.join("\n")
}
