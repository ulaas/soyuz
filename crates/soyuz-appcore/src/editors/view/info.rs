//! The info card viewer's per-tab state (family Info; owned by the info agent,
//! `docs/VIEWERS-CONTRACT.md`): scroll, collapsed sections, the raw-text view.

use std::collections::HashSet;

use soyuz_core::config::{Action, ViewerLinks};

use super::{Outcome, ViewCfg};
use crate::formats::info::{InfoDoc, InfoSection};

#[derive(Clone, Debug, PartialEq)]
pub struct InfoView {
    /// First row in view.
    pub scroll: usize,
    /// Collapsed sections, by their path of indices (`[0, 2]` = the third child of the
    /// first section).
    pub collapsed: HashSet<Vec<usize>>,
    /// The file's own text (PEM, ICS, VCF) instead of the cards.
    pub source: bool,
    pub zoom: f32,
    pub field_focus: bool,
    /// `[viewers] external_links` (torrent / calendar URLs).
    pub links: ViewerLinks,
}

impl InfoView {
    pub fn new(cfg: &ViewCfg) -> Self {
        let mut v = InfoView {
            scroll: 0,
            collapsed: HashSet::new(),
            source: false,
            zoom: 1.0,
            field_focus: false,
            links: ViewerLinks::Ask,
        };
        v.set_config(cfg);
        v
    }

    pub fn set_config(&mut self, cfg: &ViewCfg) {
        self.links = cfg.external_links;
    }

    pub fn command(&mut self, a: &Action, model: Option<&InfoDoc>) -> Outcome {
        match a {
            Action::ViewerZoomIn => self.zoom = (self.zoom * 1.1).min(3.0),
            Action::ViewerZoomOut => self.zoom = (self.zoom / 1.1).max(0.5),
            Action::ViewerFit | Action::ViewerResetView => {
                self.zoom = 1.0;
                self.collapsed.clear();
            }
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

    /// `editor:view=info=<cmd>=<value>` (info-agent commands, e.g. `collapse=0`).
    pub fn devscript(&mut self, cmd: &str, val: &str) -> bool {
        let _ = (cmd, val);
        false
    }
}

/// The cards as `key: value` lines, sections titled and indented.
pub fn plain_text(m: &InfoDoc) -> String {
    fn walk(s: &InfoSection, depth: usize, out: &mut Vec<String>) {
        let pad = "  ".repeat(depth);
        out.push(format!("{pad}{}", s.title));
        for r in &s.rows {
            out.push(format!("{pad}  {}: {}", r.key, r.value));
        }
        for c in &s.children {
            walk(c, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    for s in &m.sections {
        walk(s, 0, &mut out);
    }
    out.join("\n")
}
