//! The info card viewer's per-tab state (family Info; owned by the info agent,
//! `docs/VIEWERS-CONTRACT.md`): scroll, collapsed sections, folded tree nodes, the filter,
//! the raw-text view, plus the filter matching both frontends use.

use std::collections::HashSet;

use soyuz_core::config::{Action, ViewerLinks};

use super::{Outcome, ViewCfg};
use crate::formats::info::{InfoDoc, InfoNode, InfoSection};

#[derive(Clone, Debug, PartialEq)]
pub struct InfoView {
    /// First row in view (the terminal; the GUI keeps its own scroll offset).
    pub scroll: usize,
    /// Collapsed sections, by their path of indices (`[0, 2]` = the third child of the
    /// first section).
    pub collapsed: HashSet<Vec<usize>>,
    /// Tree nodes whose open state differs from the default (top level open, deeper
    /// folders folded): `(section path, node path)`.
    pub toggled: HashSet<(Vec<usize>, Vec<usize>)>,
    /// The filter text (matches titles, keys, values and tree names).
    pub filter: String,
    /// The filter field should take the keyboard (devscript, first open).
    pub focus_filter: bool,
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
            toggled: HashSet::new(),
            filter: String::new(),
            focus_filter: false,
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
                self.toggled.clear();
                self.scroll = 0;
            }
            Action::ViewerToggleSource => {
                if model.is_some_and(|m| m.source.is_none()) {
                    return Outcome::Ignored;
                }
                self.source = !self.source;
            }
            Action::ViewerCopy => {
                let Some(m) = model else { return Outcome::Ignored };
                if self.source
                    && let Some(s) = &m.source
                {
                    return Outcome::Copy(s.clone());
                }
                return Outcome::Copy(plain_text(m));
            }
            _ => return Outcome::Ignored,
        }
        Outcome::Done
    }

    /// Esc: clear the filter, then leave the source view.
    pub fn close_bars(&mut self) -> bool {
        if !self.filter.is_empty() {
            self.filter.clear();
            return true;
        }
        if self.source {
            self.source = false;
            return true;
        }
        false
    }

    /// `editor:view=info=<cmd>=<value>`: `filter=<text>`, `collapse=<i>`, `expand=<i>`
    /// (top-level section index, or `all`), `tree=<section>.<node>.<node>` (toggle a
    /// folder), `cards` (leave the source view).
    pub fn devscript(&mut self, cmd: &str, val: &str) -> bool {
        match cmd {
            "filter" => {
                self.filter = val.to_string();
                true
            }
            "collapse" | "expand" => {
                let all = val == "all";
                let idx: Option<usize> = val.parse().ok();
                if !all && idx.is_none() {
                    return false;
                }
                if cmd == "expand" {
                    match idx {
                        Some(i) => {
                            self.collapsed.remove(&vec![i]);
                        }
                        None => self.collapsed.clear(),
                    }
                } else {
                    match idx {
                        Some(i) => {
                            self.collapsed.insert(vec![i]);
                        }
                        // The GUI / TUI know the count; 4096 covers any real file.
                        None => self.collapsed.extend((0..4096).map(|i| vec![i])),
                    }
                }
                true
            }
            "tree" => {
                let parts: Vec<usize> = val.split('.').filter_map(|p| p.parse().ok()).collect();
                let Some((sec, node)) = parts.split_first() else { return false };
                self.toggle_node(&[*sec], node);
                true
            }
            "cards" => {
                self.source = false;
                true
            }
            _ => false,
        }
    }

    pub fn is_collapsed(&self, path: &[usize]) -> bool {
        self.collapsed.contains(path)
    }

    pub fn toggle_section(&mut self, path: &[usize]) {
        if !self.collapsed.remove(path) {
            self.collapsed.insert(path.to_vec());
        }
    }

    /// A tree folder is open: top-level nodes by default, deeper ones when toggled.
    pub fn node_open(&self, section: &[usize], node: &[usize]) -> bool {
        self.node_open_in(section, node, false)
    }

    /// [`InfoView::node_open`] for a section whose branches start `folded` (name lists:
    /// [`crate::formats::info::InfoSection::items`]).
    pub fn node_open_in(&self, section: &[usize], node: &[usize], folded: bool) -> bool {
        let default = node.len() <= 1 && !folded;
        default != self.toggled.contains(&(section.to_vec(), node.to_vec()))
    }

    pub fn toggle_node(&mut self, section: &[usize], node: &[usize]) {
        let k = (section.to_vec(), node.to_vec());
        if !self.toggled.remove(&k) {
            self.toggled.insert(k);
        }
    }
}

/// The filter folded for matching (`None` when empty).
pub fn query(filter: &str) -> Option<String> {
    let q = soyuz_core::locale::fold_for_match(filter.trim());
    (!q.is_empty()).then_some(q)
}

fn hit(s: &str, q: &str) -> bool {
    soyuz_core::locale::fold_for_match(s).contains(q)
}

/// What of a section the filter `q` keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Keep {
    /// Everything (no filter, or the title matches).
    All,
    /// These rows, children and tree branches only.
    Some {
        rows: Vec<usize>,
        children: Vec<usize>,
        tree: bool,
    },
    None,
}

/// A tree node or one of its descendants matches.
pub fn node_matches(n: &InfoNode, q: &str) -> bool {
    hit(&n.name, q) || n.children.iter().any(|c| node_matches(c, q))
}

pub fn keep(s: &InfoSection, q: Option<&str>) -> Keep {
    let Some(q) = q else { return Keep::All };
    if hit(&s.title, q) {
        return Keep::All;
    }
    let rows: Vec<usize> =
        s.rows.iter().enumerate().filter(|(_, r)| hit(&r.key, q) || hit(&r.value, q)).map(|(i, _)| i).collect();
    let children: Vec<usize> =
        s.children.iter().enumerate().filter(|(_, c)| keep(c, Some(q)) != Keep::None).map(|(i, _)| i).collect();
    let tree = s.tree.iter().any(|n| node_matches(n, q));
    if rows.is_empty() && children.is_empty() && !tree { Keep::None } else { Keep::Some { rows, children, tree } }
}

/// The cards as `key: value` lines, sections titled and indented.
pub fn plain_text(m: &InfoDoc) -> String {
    fn tree(n: &InfoNode, depth: usize, out: &mut Vec<String>) {
        let pad = "  ".repeat(depth);
        match n.size {
            Some(sz) if !n.is_dir() => out.push(format!("{pad}{} ({sz})", n.name)),
            _ => out.push(format!("{pad}{}/", n.name)),
        }
        for c in &n.children {
            tree(c, depth + 1, out);
        }
    }
    fn walk(s: &InfoSection, depth: usize, out: &mut Vec<String>) {
        let pad = "  ".repeat(depth);
        match &s.badge {
            Some(b) => out.push(format!("{pad}{} [{}]", s.title, b.text)),
            None => out.push(format!("{pad}{}", s.title)),
        }
        if let Some(w) = &s.warning {
            out.push(format!("{pad}  ! {w}"));
        }
        for r in &s.rows {
            let mut lines = r.value.lines();
            out.push(format!("{pad}  {}: {}", r.key, lines.next().unwrap_or("")));
            for l in lines {
                out.push(format!("{pad}    {l}"));
            }
        }
        for n in &s.tree {
            tree(n, depth + 1, out);
        }
        for c in &s.children {
            walk(c, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    for s in &m.sections {
        walk(s, 0, &mut out);
        out.push(String::new());
    }
    for w in &m.warnings {
        out.push(format!("! {w}"));
    }
    out.join("\n").trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::Format;
    use crate::formats::info::{InfoRow, SectionKind};

    fn doc() -> InfoDoc {
        let mut a = InfoSection::new(SectionKind::Certificate, "alpha.example");
        a.rows.push(InfoRow::new("Serial", "01:02"));
        a.rows.push(InfoRow::new("Names", "DNS: one\nDNS: two"));
        let mut f = InfoSection::new(SectionKind::Files, "Files");
        f.tree = vec![InfoNode {
            name: "root".into(),
            size: None,
            children: vec![InfoNode { name: "Ünïcode.bin".into(), size: Some(3), children: vec![] }],
        }];
        let mut d = InfoDoc::new(Format::Torrent);
        d.sections = vec![a, f];
        d.source = Some("raw".into());
        d
    }

    #[test]
    fn filter_keeps_matching_rows_and_branches() {
        let d = doc();
        assert_eq!(keep(&d.sections[0], None), Keep::All);
        assert_eq!(keep(&d.sections[0], query("ALPHA").as_deref()), Keep::All);
        assert_eq!(
            keep(&d.sections[0], query("two").as_deref()),
            Keep::Some { rows: vec![1], children: vec![], tree: false }
        );
        assert_eq!(keep(&d.sections[0], query("zzz").as_deref()), Keep::None);
        assert_eq!(
            keep(&d.sections[1], query("ÜNÏ").as_deref()),
            Keep::Some { rows: vec![], children: vec![], tree: true },
            "case-folded match in the tree"
        );
    }

    #[test]
    fn commands_devscript_and_text() {
        let mut v = InfoView::new(&ViewCfg::default());
        let d = doc();
        assert_eq!(v.command(&Action::ViewerToggleSource, Some(&d)), Outcome::Done);
        assert_eq!(v.command(&Action::ViewerCopy, Some(&d)), Outcome::Copy("raw".into()));
        assert!(v.close_bars() && !v.source && !v.close_bars());
        assert!(v.devscript("filter", "two") && v.close_bars() && v.filter.is_empty());
        assert!(v.devscript("collapse", "1") && v.is_collapsed(&[1]));
        assert!(v.devscript("expand", "all") && !v.is_collapsed(&[1]));
        assert!(v.node_open(&[1], &[0]) && !v.node_open(&[1], &[0, 0]));
        assert!(v.devscript("tree", "1.0") && !v.node_open(&[1], &[0]));
        assert!(!v.devscript("nope", ""));
        let Outcome::Copy(t) = v.command(&Action::ViewerCopy, Some(&d)) else { panic!() };
        assert!(t.contains("alpha.example\n  Serial: 01:02\n  Names: DNS: one\n    DNS: two"), "{t}");
        assert!(t.contains("Ünïcode.bin (3)"));
        let mut no_src = doc();
        no_src.source = None;
        assert_eq!(v.command(&Action::ViewerToggleSource, Some(&no_src)), Outcome::Ignored);
    }
}
