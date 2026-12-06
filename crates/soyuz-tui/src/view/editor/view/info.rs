//! The Info family in the terminal: text lines for the viewer tab and the preview.
//! Owned by the Info family agent (docs/VIEWERS-CONTRACT.md).
//!
//! Each card becomes a title line (`▌ Title  [Badge]`), an optional warning line, aligned
//! `key  value` lines (multi-line values continue under the value column) and the tree
//! (`▾ folder/`, `  file  12.0 KiB`), capped at [`TREE_MAX`] lines. Every string from the
//! file goes through `dialog::safe`.

use soyuz_appcore::formats::Format;
use soyuz_appcore::formats::info::{InfoDoc, InfoNode, InfoSection};
use soyuz_appcore::tr;

/// Most tree lines listed per card.
pub const TREE_MAX: usize = 1000;

fn safe(s: &str) -> String {
    crate::dialog::safe(s)
}

fn tree(n: &InfoNode, depth: usize, out: &mut Vec<String>, left: &mut usize, items: bool) {
    if *left == 0 {
        return;
    }
    *left -= 1;
    let pad = "  ".repeat(depth + 1);
    if items {
        // Name lists (imports, libraries): branches carry their count, leaves no size.
        if n.children.is_empty() {
            out.push(format!("{pad}  {}", safe(&n.name)));
        } else {
            out.push(format!("{pad}▾ {}  ({})", safe(&n.name), n.children.len()));
        }
        for c in &n.children {
            tree(c, depth + 1, out, left, items);
        }
        return;
    }
    let size = soyuz_core::size::format_size(n.total(), soyuz_core::size::SizeStyle::Binary);
    if n.is_dir() {
        out.push(format!("{pad}▾ {}/  {size}", safe(&n.name)));
    } else {
        out.push(format!("{pad}  {}  {size}", safe(&n.name)));
    }
    for c in &n.children {
        tree(c, depth + 1, out, left, false);
    }
}

fn section(s: &InfoSection, depth: usize, out: &mut Vec<String>) {
    let pad = "  ".repeat(depth);
    let mut title = format!("{pad}▌ {}", safe(&s.title));
    if let Some(b) = &s.badge {
        title.push_str(&format!("  [{}]", safe(&b.text)));
    }
    out.push(title);
    if let Some(w) = &s.warning {
        out.push(format!("{pad}  ! {}", safe(w)));
    }
    let key_w = s.rows.iter().map(|r| r.key.chars().count()).max().unwrap_or(0).min(28);
    for r in &s.rows {
        let mut lines = r.value.split('\n');
        let key = safe(&r.key);
        let first = lines.next().unwrap_or("");
        out.push(format!("{pad}  {key:<key_w$}  {}", safe(first)));
        for l in lines {
            out.push(format!("{pad}  {:<key_w$}  {}", "", safe(l)));
        }
    }
    let mut left = TREE_MAX;
    let total: u64 = s.tree.iter().map(count_nodes).sum();
    for n in &s.tree {
        tree(n, depth, out, &mut left, s.items);
    }
    if total > TREE_MAX as u64 {
        out.push(format!("{pad}  {}", tr!("viewer-info-more", count = total - TREE_MAX as u64)));
    }
    for c in &s.children {
        section(c, depth + 1, out);
    }
}

fn count_nodes(n: &InfoNode) -> u64 {
    1 + n.children.iter().map(count_nodes).sum::<u64>()
}

/// The lines of a parsed model.
pub fn lines(m: &InfoDoc) -> Vec<String> {
    let mut out = Vec::new();
    for (i, s) in m.sections.iter().enumerate() {
        if i > 0 {
            out.push(String::new());
        }
        section(s, 0, &mut out);
    }
    if !m.warnings.is_empty() {
        out.push(String::new());
        for w in &m.warnings {
            out.push(format!("! {}", safe(w)));
        }
    }
    out
}

/// The "<format> viewer coming" placeholder.
pub fn coming(f: Format) -> Vec<String> {
    vec![tr!("viewer-info-coming", format = f.label()).to_string()]
}

#[cfg(test)]
mod tests {
    use soyuz_appcore::formats::info::{Badge, InfoRow, SectionKind, Tone};

    use super::*;

    #[test]
    fn cards_rows_and_tree_as_lines() {
        let mut s = InfoSection::new(SectionKind::Certificate, "evil\u{202E}name");
        s.badge = Some(Badge { text: "Expired".into(), tone: Tone::Danger });
        s.warning = Some("Old".into());
        s.rows.push(InfoRow::new("Subject", "CN=a\nO=b"));
        s.rows.push(InfoRow::new("Serial", "01"));
        let mut f = InfoSection::new(SectionKind::Files, "Files");
        f.tree = vec![InfoNode {
            name: "dir".into(),
            size: None,
            children: vec![InfoNode { name: "x\u{7}.bin".into(), size: Some(2048), children: vec![] }],
        }];
        let mut d = InfoDoc::new(Format::Torrent);
        d.sections = vec![s, f];
        let l = lines(&d);
        assert!(l[0].starts_with("▌ evil⟨U+202E⟩name") && l[0].ends_with("[Expired]"), "{l:?}");
        assert_eq!(l[1], "  ! Old");
        assert_eq!(l[2], "  Subject  CN=a");
        assert_eq!(l[3], "           O=b");
        assert_eq!(l[4], "  Serial   01");
        assert!(l.iter().any(|x| x.contains("▾ dir/")));
        assert!(l.iter().any(|x| x.contains("x⟨U+0007⟩.bin") && x.contains("2")), "{l:?}");
        assert!(l.iter().all(|x| !x.chars().any(|c| c.is_control())));
    }
}
