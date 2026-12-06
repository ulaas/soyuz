//! Markdown → [`RichDoc`]: the preview's own parser (`services::preview_text::
//! parse_markdown`) mapped onto the blocks, so the preview pane and the viewer tab read
//! Markdown the same way. Table rows are split into cells; the source is kept for the
//! source view (`U`).

use super::{Block, RichDoc, Span, Style, default_bullet, push_text};
use crate::formats::{Caps, Format, LoadCtl, LoadError};
use crate::services::preview_text::{self, Block as Md, Span as MdSpan};

fn spans(s: &[MdSpan]) -> Vec<Span> {
    let mut out = Vec::new();
    for x in s {
        let style = Style { bold: x.bold, italic: x.italic, code: x.code, underline: false, ..Style::default() };
        let link = if x.link { x.url.as_deref() } else { None };
        push_text(&mut out, &x.text, style, link);
    }
    out
}

/// One `| a | b |` row → cells (`None` for the `|---|:-:|` separator).
fn row_cells(row: &str) -> Option<Vec<Vec<Block>>> {
    let t = row.trim().trim_start_matches('|').trim_end_matches('|');
    let cells: Vec<&str> = t.split('|').map(str::trim).collect();
    if cells.iter().all(|c| !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':' | ' '))) {
        return None;
    }
    Some(
        cells
            .into_iter()
            .map(|c| {
                let s = spans(&preview_text::inline(c));
                if s.is_empty() { Vec::new() } else { vec![Block::Paragraph { spans: s }] }
            })
            .collect(),
    )
}

pub fn load(data: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<RichDoc, LoadError> {
    let (text, _) = preview_text::decode_text(data);
    ctl.check()?;
    let parsed = preview_text::parse_markdown(&text);
    ctl.check()?;
    let mut doc = RichDoc::new(Format::Markdown);
    let max = caps.max_entities.max(1) as usize;
    if parsed.len() > max {
        doc.warnings.push(tr!("viewer-doc-warn-truncated").to_string());
    }
    for b in parsed.into_iter().take(max) {
        let block = match b {
            Md::Heading(l, s) => Block::Heading { level: l.clamp(1, 6), spans: spans(&s) },
            Md::Para(s) => Block::Paragraph { spans: spans(&s) },
            Md::Bullet(d, s) => Block::ListItem { depth: d.min(9), marker: default_bullet(d).into(), spans: spans(&s) },
            Md::Numbered(d, label, s) => Block::ListItem { depth: d.min(9), marker: label, spans: spans(&s) },
            Md::Task(d, done, s) => {
                Block::ListItem { depth: d.min(9), marker: if done { "[x]" } else { "[ ]" }.into(), spans: spans(&s) }
            }
            Md::Quote(s) => {
                let inner = Block::Paragraph { spans: spans(&s) };
                if let Some(Block::Quote { blocks }) = doc.blocks.last_mut() {
                    blocks.push(inner);
                    continue;
                }
                Block::Quote { blocks: vec![inner] }
            }
            Md::Code { lines, .. } => Block::Code { text: super::clean_text(&lines.join("\n")).into_owned() },
            Md::Table(rows) => Block::Table { rows: rows.iter().filter_map(|r| row_cells(r)).collect() },
            Md::Rule => Block::Rule,
        };
        doc.blocks.push(block);
    }
    doc.title = doc.blocks.iter().find_map(|b| match b {
        Block::Heading { level: 1, spans } => Some(super::spans_text(spans)),
        _ => None,
    });
    doc.source = Some(text.chars().take(super::MAX_SOURCE).collect());
    Ok(doc)
}
