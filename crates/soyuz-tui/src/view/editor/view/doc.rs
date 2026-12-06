//! The RichDoc family in the terminal: styled, wrapped lines for the viewer tab and the
//! preview panel. Owned by the RichDoc family agent (docs/VIEWERS-CONTRACT.md).
//!
//! Headings are bold titles (underlined with `═` / `─` for levels 1 and 2), runs keep
//! bold / italic / underline where the terminal has them, links are accent-coloured,
//! lists hang their markers, quotes get a bar, tables are aligned text with box-drawing
//! rules (nested tables flattened into their cell), and pictures show their name. The tab
//! scrolls (`DocView::scroll`), shows the outline on the left with `S` and the source
//! with `U`. All file text passes through `dialog::safe`.
//!
//! Sectioned documents (PPTX / ODP slides, EPUB chapters) get a header line where each
//! slide or chapter starts and a status line ("Slide 3 of 12"); `]` / `[` step between
//! them and the sidebar lists the slides or the book's contents.

use soyuz_appcore::editors::view::doc::DocView;
use soyuz_appcore::editors::view::{FamilyView, ViewDoc, ViewState};
use soyuz_appcore::formats::richdoc::{self, Block, RichDoc, SectionKind, Span};
use soyuz_appcore::formats::{Format, ViewModel};
use soyuz_appcore::services::preview_office::DocModel;
use soyuz_appcore::tr;

use crate::theme::Role;
use crate::view::preview::{PLine, Seg};
use crate::view::text;

/// Widest text column of the tab (characters).
const MAX_COLS: usize = 100;
/// Width of the outline column.
const OUTLINE_W: usize = 28;

/// The lines of a parsed model, unstyled (the generic tab / preview message path).
pub fn lines(m: &RichDoc) -> Vec<String> {
    styled(m, 80, false).0.iter().map(PLine::text).collect()
}

/// The "<format> viewer coming" placeholder.
pub fn coming(f: Format) -> Vec<String> {
    vec![tr!("viewer-doc-coming", format = f.label()).to_string()]
}

/// File text made safe for the terminal: tabs become spaces, controls are revealed.
fn clean(s: &str) -> String {
    crate::dialog::safe(&s.replace('\t', "    ").replace('\n', " "))
}

fn seg(text: String, role: Role) -> Seg {
    Seg::new(text, role)
}

/// A styled segment for a span.
fn span_seg(s: &Span, text: String, base: Role, heading: bool) -> Seg {
    let role = if s.link.is_some() {
        Role::Accent
    } else if s.style.code {
        Role::Muted
    } else {
        base
    };
    Seg {
        text,
        color: None,
        role: Some(role),
        bold: heading || s.style.bold,
        italic: s.style.italic,
        underline: s.style.underline || s.link.is_some(),
    }
}

/// Word-wrap styled spans into lines of `w` cells; the first line starts after `first`
/// (marker / prefix segments), later ones after `rest`.
fn wrap_spans(spans: &[Span], w: usize, base: Role, heading: bool, first: Vec<Seg>, rest: Vec<Seg>) -> Vec<PLine> {
    let prefix_w = |p: &[Seg]| p.iter().map(|s| text::width(&s.text)).sum::<usize>();
    let avail = w.saturating_sub(prefix_w(&first).max(prefix_w(&rest))).max(8);
    // Paragraph text by hard line (newlines in runs), each with its styled chars.
    let mut hard: Vec<Vec<(char, usize)>> = vec![Vec::new()];
    for (si, s) in spans.iter().enumerate() {
        for ch in s.text.chars() {
            if ch == '\n' {
                hard.push(Vec::new());
            } else if ch == '\t' {
                hard.last_mut().expect("one line").extend(std::iter::repeat_n((' ', si), 4));
            } else {
                hard.last_mut().expect("one line").push((ch, si));
            }
        }
    }
    let mut out = Vec::new();
    for chars in hard {
        let plain: String = chars.iter().map(|c| c.0).collect();
        let wrapped = if plain.is_empty() { vec![String::new()] } else { text::wrap(&plain, avail) };
        let mut src = chars.iter().peekable();
        for line in wrapped {
            let mut segs = if out.is_empty() { first.clone() } else { rest.clone() };
            let mut cur: Option<(usize, String)> = None;
            for lc in line.chars() {
                // Skip what the wrapper dropped (spaces at the break).
                while let Some(&&(c, _)) = src.peek() {
                    if c == lc {
                        break;
                    }
                    src.next();
                }
                let si = src.next().map(|x| x.1).unwrap_or(0);
                match &mut cur {
                    Some((s, t)) if *s == si => t.push(lc),
                    _ => {
                        if let Some((s, t)) = cur.take() {
                            segs.push(span_seg(&spans[s], crate::dialog::safe(&t), base, heading));
                        }
                        cur = Some((si, lc.to_string()));
                    }
                }
            }
            if let Some((s, t)) = cur.take() {
                segs.push(span_seg(
                    &spans[s.min(spans.len().saturating_sub(1))],
                    crate::dialog::safe(&t),
                    base,
                    heading,
                ));
            }
            out.push(PLine { segs });
        }
    }
    out
}

/// One cell's text, flattened (nested tables included).
fn cell_text(cell: &[Block]) -> String {
    let mut parts = Vec::new();
    for b in cell {
        richdoc::for_each_unit(b, &mut |t| parts.push(clean(t)));
    }
    parts.join(" ")
}

fn table(rows: &[Vec<Vec<Block>>], w: usize, indent: &str, out: &mut Vec<PLine>) {
    let n = rows.iter().map(Vec::len).max().unwrap_or(0).min(32);
    if n == 0 {
        return;
    }
    let cells: Vec<Vec<String>> =
        rows.iter().map(|r| (0..n).map(|c| r.get(c).map(|x| cell_text(x)).unwrap_or_default()).collect()).collect();
    let mut widths: Vec<usize> =
        (0..n).map(|c| cells.iter().map(|r| text::width(&r[c])).max().unwrap_or(0).clamp(1, 40)).collect();
    let room = w.saturating_sub(text::width(indent) + 3 * n + 1).max(n * 3);
    while widths.iter().sum::<usize>() > room {
        let (i, max) = widths.iter().enumerate().max_by_key(|x| *x.1).map(|(i, v)| (i, *v)).unwrap_or((0, 0));
        if max <= 3 {
            break;
        }
        widths[i] = max - 1;
    }
    let rule = |l: &str, m: &str, r: &str| {
        let mid: Vec<String> = widths.iter().map(|w| "─".repeat(w + 2)).collect();
        PLine::plain(format!("{indent}{l}{}{r}", mid.join(m)), Role::Faint)
    };
    out.push(rule("┌", "┬", "┐"));
    for (ri, row) in cells.iter().enumerate() {
        let wrapped: Vec<Vec<String>> = row.iter().zip(&widths).map(|(t, w)| text::wrap(t, *w)).collect();
        let h = wrapped.iter().map(Vec::len).max().unwrap_or(1).max(1);
        for k in 0..h {
            let mut segs = vec![seg(format!("{indent}│"), Role::Faint)];
            for (c, wr) in wrapped.iter().enumerate() {
                let t = wr.get(k).cloned().unwrap_or_default();
                let mut s = seg(format!(" {} ", text::fit(&t, widths[c])), Role::Text);
                s.bold = ri == 0 && rows.len() > 1;
                segs.push(s);
                segs.push(seg("│".into(), Role::Faint));
            }
            out.push(PLine { segs });
        }
        if ri == 0 && rows.len() > 1 {
            out.push(rule("├", "┼", "┤"));
        }
    }
    out.push(rule("└", "┴", "┘"));
}

/// Lay out `blocks` into `out` at width `w` with `indent`; quotes nest the bar.
fn blocks(list: &[Block], w: usize, quote: usize, m: &RichDoc, out: &mut Vec<PLine>) {
    let bar = || if quote > 0 { vec![seg("│ ".repeat(quote), Role::Faint)] } else { Vec::new() };
    for b in list {
        match b {
            Block::Heading { level, spans } => {
                let lines = wrap_spans(spans, w, Role::Title, true, bar(), bar());
                let width = lines.iter().map(|l| text::width(&l.text())).max().unwrap_or(0).min(w);
                out.extend(lines);
                match level {
                    1 => out.push(PLine::plain("═".repeat(width), Role::Faint)),
                    2 => out.push(PLine::plain("─".repeat(width), Role::Faint)),
                    _ => {}
                }
            }
            Block::Paragraph { spans } => out.extend(wrap_spans(spans, w, Role::Text, false, bar(), bar())),
            Block::ListItem { depth, marker, spans } => {
                let pad = "  ".repeat((*depth as usize).min(8));
                let mk = crate::dialog::safe(marker);
                let mk_w = text::width(&mk).max(1);
                let mut first = bar();
                first.push(seg(format!("{pad}{mk} "), Role::Muted));
                let mut rest = bar();
                rest.push(seg(format!("{pad}{} ", " ".repeat(mk_w)), Role::Muted));
                out.extend(wrap_spans(spans, w, Role::Text, false, first, rest));
                continue;
            }
            Block::Code { text: t } => {
                for l in t.lines() {
                    let mut segs = bar();
                    segs.push(seg(format!("  {}", text::truncate_end(&clean(l), w.saturating_sub(2))), Role::Muted));
                    out.push(PLine { segs });
                }
            }
            Block::Quote { blocks: inner } => {
                blocks(inner, w.saturating_sub(2), quote + 1, m, out);
                continue;
            }
            Block::Table { rows } => table(rows, w, &"│ ".repeat(quote), out),
            Block::Image { index, alt } => {
                let name = m.images.get(*index).map(|i| i.name.as_str()).unwrap_or("");
                let label = if alt.trim().is_empty() { name } else { alt.as_str() };
                out.push(PLine::plain(format!("[▣ {}]", tr!("viewer-doc-picture", name = clean(label))), Role::Faint));
            }
            Block::Rule => out.push(PLine::plain("─".repeat(w.min(40)), Role::Faint)),
            Block::PageBreak => {
                let t = format!(" {} ", tr!("viewer-doc-page-break"));
                let side = w.saturating_sub(text::width(&t)) / 2;
                out.push(PLine::plain(
                    format!("{}{t}{}", "┄".repeat(side.min(20)), "┄".repeat(side.min(20))),
                    Role::Faint,
                ));
            }
            Block::Footnotes { notes } => {
                out.push(PLine::plain("─".repeat(w.min(12)), Role::Faint));
                out.push(PLine {
                    segs: vec![Seg { bold: true, ..seg(tr!("viewer-doc-notes").to_string(), Role::Muted) }],
                });
                for n in notes {
                    let label = format!("[{}] ", crate::dialog::safe(&n.label));
                    let mut inner = Vec::new();
                    blocks(&n.blocks, w.saturating_sub(text::width(&label)), 0, m, &mut inner);
                    inner.retain(|l| !l.text().trim().is_empty());
                    for (k, mut l) in inner.into_iter().enumerate() {
                        let pre = if k == 0 { label.clone() } else { " ".repeat(text::width(&label)) };
                        l.segs.insert(0, seg(pre, Role::Accent));
                        out.push(l);
                    }
                }
                continue;
            }
        }
        // A blank line between blocks (list items stay together).
        out.push(PLine::default());
    }
}

/// The document as styled lines at width `w`, and the first line of every top-level
/// block (scrolling to headings and find hits). `source`: the file's own text.
pub fn styled(m: &RichDoc, w: usize, source: bool) -> (Vec<PLine>, Vec<usize>) {
    let w = w.clamp(16, MAX_COLS);
    let mut out = Vec::new();
    let mut starts = Vec::with_capacity(m.blocks.len());
    if source && let Some(src) = &m.source {
        for l in src.lines() {
            out.push(PLine::plain(text::truncate_end(&clean(l), w), Role::Text));
        }
        return (out, starts);
    }
    for warn in &m.warnings {
        for l in text::wrap(&clean(warn), w) {
            out.push(PLine::plain(l, Role::Warning));
        }
    }
    let mut next_section = 0;
    for (bi, b) in m.blocks.iter().enumerate() {
        starts.push(out.len());
        while let Some(sec) = m.sections.get(next_section)
            && sec.block <= bi
        {
            if sec.block == bi {
                section_head(m, next_section, w, &mut out);
            }
            next_section += 1;
        }
        blocks(std::slice::from_ref(b), w, 0, m, &mut out);
    }
    // Lists end with a blank line only before the next non-list block.
    let mut tidy: Vec<PLine> = Vec::with_capacity(out.len());
    for l in out {
        if l.segs.is_empty() && tidy.last().is_some_and(|x: &PLine| x.segs.is_empty()) {
            continue;
        }
        tidy.push(l);
    }
    // Block starts moved by the tidy-up are close enough for scrolling.
    let n = tidy.len();
    for s in &mut starts {
        *s = (*s).min(n.saturating_sub(1));
    }
    if tidy.is_empty() {
        tidy.push(PLine::plain(tr!("viewer-doc-empty").to_string(), Role::Muted));
    }
    (tidy, starts)
}

/// The line(s) where slide / chapter `k` starts.
fn section_head(m: &RichDoc, k: usize, w: usize, out: &mut Vec<PLine>) {
    let Some(sec) = m.sections.get(k) else { return };
    if k > 0 && out.last().is_some_and(|l| !l.segs.is_empty()) {
        out.push(PLine::default());
    }
    match sec.kind {
        SectionKind::Slide => {
            let mut label = format!(" {} ", tr!("viewer-doc-slide-n", n = k + 1));
            if sec.hidden {
                label.push_str(&format!("· {} ", tr!("viewer-doc-hidden")));
            }
            let rest = w.saturating_sub(text::width(&label) + 2);
            out.push(PLine {
                segs: vec![
                    seg("──".into(), Role::Faint),
                    Seg { bold: true, ..seg(label, Role::Accent) },
                    seg("─".repeat(rest), Role::Faint),
                ],
            });
        }
        SectionKind::Chapter => {
            if k > 0 {
                out.push(PLine::default());
            }
            let label = format!(" {} ", tr!("viewer-doc-chapter-n", n = k + 1));
            let side = w.saturating_sub(text::width(&label)) / 2;
            let rule = "┄".repeat(side.min(12));
            let pad = " ".repeat(side.saturating_sub(side.min(12)));
            out.push(PLine {
                segs: vec![seg(format!("{pad}{rule}"), Role::Faint), seg(label, Role::Muted), seg(rule, Role::Faint)],
            });
        }
    }
    out.push(PLine::default());
}

/// The outline column: headings (the book's contents, the slides), the current one
/// marked.
fn outline(m: &RichDoc, current: usize, section: Option<usize>, w: usize) -> Vec<PLine> {
    let items = richdoc::outline(m);
    let title = if m.is_slides() {
        tr!("viewer-doc-slides")
    } else if !m.toc.is_empty() {
        tr!("viewer-doc-contents")
    } else {
        tr!("viewer-doc-outline")
    };
    let mut out = vec![PLine { segs: vec![Seg { bold: true, ..seg(title.to_string(), Role::Muted) }] }];
    if items.is_empty() {
        out.push(PLine::plain(text::truncate_end(tr!("viewer-doc-outline-empty"), w), Role::Faint));
    }
    let min = items.iter().map(|i| i.level).min().unwrap_or(1);
    let cur = if m.is_slides() { section } else { items.iter().rposition(|i| i.block <= current) };
    for (k, it) in items.iter().enumerate() {
        let pad = " ".repeat(usize::from(it.level.saturating_sub(min)).min(6));
        let t = text::truncate_end(&format!("{pad}{}", clean(&it.text)), w);
        let hidden = m.is_slides() && m.sections.get(k).is_some_and(|s| s.hidden);
        let role = if cur == Some(k) {
            Role::Accent
        } else if hidden {
            Role::Faint
        } else {
            Role::Text
        };
        out.push(PLine::plain(t, role));
    }
    out
}

/// The tab body of a document viewer: `None` while the model is not a loaded document.
/// Applies `goto` requests and clamps the scroll.
pub fn body(d: &mut ViewDoc, width: u16, height: u16) -> Option<Vec<PLine>> {
    let ViewState::Ready(m) = &d.state else { return None };
    let ViewModel::RichDoc(m) = &**m else { return None };
    let FamilyView::Doc(v) = &mut d.view else { return None };
    Some(body_of(m, v, usize::from(width), usize::from(height)))
}

/// [`body`] for a model and its view state.
pub fn body_of(m: &RichDoc, v: &mut DocView, width: usize, height: usize) -> Vec<PLine> {
    let side = v.sidebar && width >= OUTLINE_W + 40;
    let doc_w = if side { width - OUTLINE_W - 2 } else { width }.saturating_sub(1).max(16);
    let source = v.source && m.source.is_some();
    v.sync(m);
    let (all, starts) = styled(m, doc_w, source);
    if let Some(b) = v.goto.take() {
        v.scroll = starts.get(b).copied().unwrap_or(v.scroll);
    }
    // Sectioned documents keep the last row for "Slide 3 of 12".
    let status = !source && m.sections.len() > 1 && height >= 4;
    let h = height.saturating_sub(usize::from(status)).max(1);
    v.scroll = v.scroll.min(all.len().saturating_sub(h));
    let current = starts.iter().rposition(|s| *s <= v.scroll).unwrap_or(0);
    if !source {
        v.report_top(m, current);
    }
    let mut shown: Vec<PLine> = all.into_iter().skip(v.scroll).take(h).collect();
    let pad = width.saturating_sub(doc_w + if side { OUTLINE_W + 2 } else { 0 }) / 2;
    if side {
        let ol = outline(m, current, v.section, OUTLINE_W);
        shown.resize_with(h.min(shown.len().max(ol.len().min(h))), PLine::default);
        for (k, line) in shown.iter_mut().enumerate() {
            let left = ol.get(k).cloned().unwrap_or_default();
            let lw = text::width(&left.text());
            let mut segs = left.segs;
            segs.push(seg(format!("{} │ ", " ".repeat(OUTLINE_W.saturating_sub(lw))), Role::Faint));
            segs.append(&mut line.segs);
            line.segs = segs;
        }
    } else if pad > 0 {
        for line in &mut shown {
            line.segs.insert(0, seg(" ".repeat(pad.min(20)), Role::Text));
        }
    }
    if status && let Some(label) = v.section_label(m) {
        shown.resize_with(h, PLine::default);
        let label = format!("[ ‹ {label} › ]");
        let left = width.saturating_sub(text::width(&label)) / 2;
        shown.push(PLine { segs: vec![seg(" ".repeat(left), Role::Text), seg(label, Role::Muted)] });
    }
    shown
}

/// The Office preview's document model as styled lines (the preview panel).
pub fn office_lines(d: &DocModel, w: usize) -> Vec<PLine> {
    let w = w.clamp(16, MAX_COLS);
    let mut out = Vec::new();
    if let Some(t) = &d.title {
        out.push(PLine { segs: vec![Seg { bold: true, ..seg(clean(t), Role::Title) }] });
        out.push(PLine::default());
    }
    for p in &d.paras {
        let spans: Vec<Span> = p
            .runs
            .iter()
            .map(|r| Span {
                text: r.text.clone(),
                style: richdoc::Style { bold: r.bold, italic: r.italic, ..Default::default() },
                link: None,
            })
            .collect();
        if p.text().trim().is_empty() {
            out.push(PLine::default());
            continue;
        }
        let (base, heading) = if p.level > 0 { (Role::Title, true) } else { (Role::Text, false) };
        let (first, rest) = if p.list {
            (vec![seg("• ".into(), Role::Muted)], vec![seg("  ".into(), Role::Muted)])
        } else {
            (Vec::new(), Vec::new())
        };
        out.extend(wrap_spans(&spans, w, base, heading, first, rest));
        if !p.list {
            out.push(PLine::default());
        }
    }
    if d.paras.is_empty() {
        out.push(PLine::plain(tr!("viewer-doc-empty").to_string(), Role::Muted));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use soyuz_appcore::editors::view::ViewCfg;
    use soyuz_appcore::formats::{Caps, Input, LoadCtl};

    fn md(src: &str) -> RichDoc {
        richdoc::load(Format::Markdown, Input::Bytes(src.as_bytes()), &Caps::default(), &LoadCtl::default()).unwrap()
    }

    #[test]
    fn styled_lines_wrap_lists_tables_and_scroll() {
        let m = md(
            "# Title\n\nSome **bold** text with a [link](https://x.org) and more words to wrap around.\n\n- one\n  - two\n\n| a | bb |\n|---|---|\n| 1 | 2 |\n\n## Second\n\nEnd.\n",
        );
        let (lines, starts) = styled(&m, 30, false);
        let text: Vec<String> = lines.iter().map(PLine::text).collect();
        assert_eq!(text[0], "Title");
        assert!(text[1].starts_with('═'));
        assert!(lines[0].segs[0].bold);
        let bold = lines.iter().flat_map(|l| &l.segs).find(|s| s.text.contains("bold")).unwrap();
        assert!(bold.bold);
        let link = lines.iter().flat_map(|l| &l.segs).find(|s| s.text.contains("link")).unwrap();
        assert!(link.underline && link.role == Some(Role::Accent));
        assert!(text.iter().all(|l| text::width(l) <= 30), "{text:#?}");
        assert!(text.iter().any(|l| l.starts_with("• one")));
        assert!(text.iter().any(|l| l.starts_with("  ◦ two")));
        assert!(text.iter().any(|l| l.starts_with("┌───┬────┐")), "{text:#?}");
        assert!(text.iter().any(|l| l == "│ 1 │ 2  │"), "{text:#?}");
        assert_eq!(starts.len(), m.blocks.len());
        // Scrolling, the outline column and go-to.
        let mut v = DocView::new(&ViewCfg::default());
        v.scroll = 10_000;
        let shown = body_of(&m, &mut v, 40, 5);
        assert_eq!(shown.len(), 5);
        assert!(v.scroll < 10_000);
        v.sidebar = true;
        v.goto = Some(0);
        let shown = body_of(&m, &mut v, 90, 8);
        assert_eq!(v.scroll, 0);
        assert!(shown[0].text().starts_with(&tr!("viewer-doc-outline").to_string()));
        assert!(shown[1].text().contains("Title") && shown[1].text().contains("│"));
        v.source = true;
        v.sidebar = false;
        let src = body_of(&m, &mut v, 60, 3);
        assert!(src[0].text().contains("# Title"));
    }

    #[test]
    fn sections_get_headers_status_and_steps() {
        use soyuz_appcore::formats::richdoc::Section;
        use soyuz_core::config::Action;
        let mut m = md("# One\n\nAlpha\n\n# Two\n\nBeta\n\n# Three\n\nGamma\n");
        let heads: Vec<usize> =
            m.blocks.iter().enumerate().filter(|(_, b)| matches!(b, Block::Heading { .. })).map(|(i, _)| i).collect();
        m.sections = heads
            .iter()
            .enumerate()
            .map(|(k, b)| Section { kind: SectionKind::Chapter, title: String::new(), block: *b, hidden: k == 9 })
            .collect();
        let (lines, starts) = styled(&m, 40, false);
        let text: Vec<String> = lines.iter().map(PLine::text).collect();
        let ch2 = tr!("viewer-doc-chapter-n", n = 2).to_string();
        let at = text.iter().position(|l| l.contains(&ch2)).expect("chapter header");
        assert!(starts[heads[1]] <= at, "go-to lands on the header");
        let mut v = DocView::new(&ViewCfg::default());
        let shown = body_of(&m, &mut v, 60, 6);
        let last = shown.last().unwrap().text();
        assert!(last.contains(&tr!("viewer-doc-chapter-of", current = 1, count = 3).to_string()), "{last}");
        v.command(&Action::ViewerNextSheet, Some(&m));
        v.command(&Action::ViewerNextSheet, Some(&m));
        let shown = body_of(&m, &mut v, 60, 6);
        assert!(shown.iter().any(|l| l.text().contains("Three")));
        assert!(
            shown.last().unwrap().text().contains(&tr!("viewer-doc-chapter-of", current = 3, count = 3).to_string())
        );
        // Slides: a tab per slide, hidden ones marked, the sidebar lists them.
        for s in &mut m.sections {
            s.kind = SectionKind::Slide;
        }
        m.sections[1].hidden = true;
        let (lines, _) = styled(&m, 40, false);
        let t: Vec<String> = lines.iter().map(PLine::text).collect();
        assert!(t.iter().any(|l| l.starts_with("── ") && l.contains(&tr!("viewer-doc-hidden").to_string())), "{t:#?}");
        v.sidebar = true;
        let shown = body_of(&m, &mut v, 100, 8);
        assert!(shown[0].text().starts_with(&tr!("viewer-doc-slides").to_string()));
    }

    #[test]
    fn hostile_text_is_safe() {
        let m = md("Bad \u{1b}[31m escape\tand tab\n");
        let (lines, _) = styled(&m, 60, false);
        let t: String = lines.iter().map(PLine::text).collect();
        assert!(!t.contains('\u{1b}') && !t.contains('\t'), "{t:?}");
    }
}
