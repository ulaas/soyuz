//! Jupyter notebooks (nbformat 4, and the `worksheets` of nbformat 3) → [`RichDoc`].
//!
//! * Markdown cells go through the Markdown reader ([`super::markdown`]), so their
//!   headings make the outline.
//! * Code cells: an `In [n]:` label (the execution count) and the source as a code block;
//!   then the outputs: stream text, `text/plain`, `text/markdown`, `text/html` (through
//!   the mail HTML reader: no scripts, no remote content), PNG / JPEG / GIF pictures
//!   (base64, size capped) and error tracebacks with their ANSI colour codes removed.
//! * Raw cells: code blocks.
//! * Facts: kernel, language, nbformat, cell counts.
//!
//! The JSON is checked for nesting deeper than `[viewers] max_depth` before it is
//! parsed; cells past `max_entities` are dropped with a warning, outputs are cut at
//! [`MAX_OUTPUT`] characters.

use serde_json::Value;

use super::mail::html;
use super::{Block, Pictures, RichDoc, Span, Style, clean_text, markdown};
use crate::formats::{Caps, Format, LoadCtl, LoadError};

/// Characters kept of one output / source text.
pub const MAX_OUTPUT: usize = 256 << 10;
/// Base64 characters of one picture output decoded.
pub const MAX_IMAGE_B64: usize = 24 << 20;
/// HTML outputs longer than this show their `text/plain` version instead.
pub const MAX_HTML: usize = 2 << 20;

fn not_notebook() -> LoadError {
    LoadError::Malformed(tr!("viewer-doc-nb-not-notebook").to_string())
}

/// Deepest `{` / `[` nesting of `data` (strings skipped).
fn json_depth(data: &[u8], limit: usize) -> bool {
    let mut depth = 0usize;
    let mut in_str = false;
    let mut esc = false;
    for &b in data {
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' | b'[' => {
                depth += 1;
                if depth > limit {
                    return false;
                }
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    true
}

/// A notebook text: a string or a list of strings (lines).
fn text_of(v: &Value) -> String {
    let mut s = match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => {
            let mut out = String::new();
            for x in a {
                if let Value::String(s) = x {
                    out.push_str(s);
                }
                if out.len() > MAX_OUTPUT {
                    break;
                }
            }
            out
        }
        _ => String::new(),
    };
    if s.len() > MAX_OUTPUT {
        let mut cut = MAX_OUTPUT;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
        s.push('…');
    }
    s
}

/// Terminal escape sequences (colours in tracebacks) removed.
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match it.peek() {
            Some('[') => {
                it.next();
                // CSI: parameters then one final byte in @..~.
                for d in it.by_ref() {
                    if ('@'..='~').contains(&d) {
                        break;
                    }
                }
            }
            Some(']') => {
                it.next();
                // OSC: up to BEL or ESC \.
                while let Some(d) = it.next() {
                    if d == '\u{7}' {
                        break;
                    }
                    if d == '\u{1b}' {
                        if it.peek() == Some(&'\\') {
                            it.next();
                        }
                        break;
                    }
                }
            }
            Some(_) => {
                it.next();
            }
            None => {}
        }
    }
    out
}

fn label(text: String) -> Block {
    Block::Paragraph {
        spans: vec![Span { text, style: Style { code: true, italic: true, ..Style::default() }, link: None }],
    }
}

fn code(text: &str) -> Option<Block> {
    let t = clean_text(text.trim_end_matches(['\n', '\r'])).into_owned();
    (!t.trim().is_empty()).then_some(Block::Code { text: t })
}

/// The execution count as written (`" "` when the cell never ran).
fn count(v: Option<&Value>) -> String {
    match v.and_then(Value::as_i64) {
        Some(n) => n.to_string(),
        None => " ".into(),
    }
}

struct Ctx<'a, 'c> {
    caps: &'a Caps,
    ctl: &'a LoadCtl<'c>,
    pics: Pictures,
    blocks: Vec<Block>,
    warnings: Vec<String>,
}

impl Ctx<'_, '_> {
    fn markdown(&mut self, src: &str) -> Result<(), LoadError> {
        let d = markdown::load(src.as_bytes(), self.caps, self.ctl)?;
        self.blocks.extend(d.blocks);
        Ok(())
    }

    /// One output's `data` bundle, the richest kind first.
    fn data(&mut self, data: &serde_json::Map<String, Value>) -> Result<(), LoadError> {
        for kind in ["image/png", "image/jpeg", "image/gif"] {
            let Some(v) = data.get(kind) else { continue };
            let mut b64 = String::new();
            match v {
                Value::String(s) => b64.push_str(s),
                Value::Array(a) => {
                    for s in a.iter().filter_map(Value::as_str) {
                        if b64.len() > MAX_IMAGE_B64 {
                            break;
                        }
                        b64.push_str(s);
                    }
                }
                _ => continue,
            }
            if b64.len() > MAX_IMAGE_B64 {
                self.pics.skipped = true;
                continue;
            }
            use base64::Engine as _;
            let clean: String = b64.chars().filter(|c| !c.is_whitespace() && *c != '=').collect();
            if let Ok(bytes) = base64::engine::general_purpose::STANDARD_NO_PAD.decode(clean)
                && let Some(index) = self.pics.add(kind, &bytes)
            {
                self.blocks.push(Block::Image { index, alt: String::new() });
                return Ok(());
            }
        }
        if let Some(v) = data.get("text/markdown") {
            return self.markdown(&text_of(v));
        }
        if let Some(v) = data.get("text/html") {
            let h = text_of(v);
            if h.len() < MAX_HTML {
                let pics = &mut self.pics;
                let max = self.caps.max_entities.clamp(1, usize::MAX as u64) as usize;
                let (b, cut) = html::convert(&h, max, self.ctl, &mut |src: &str, alt: &str| {
                    let bytes = super::mail::data_uri(src)?;
                    pics.add(if alt.is_empty() { "image" } else { alt }, &bytes)
                })?;
                if cut {
                    self.warnings.push(tr!("viewer-doc-warn-truncated").to_string());
                }
                if !b.is_empty() {
                    self.blocks.extend(b);
                    return Ok(());
                }
            }
        }
        if let Some(v) = data.get("text/plain") {
            self.blocks.extend(code(&strip_ansi(&text_of(v))));
            return Ok(());
        }
        if let Some(kind) = data.keys().next() {
            self.blocks
                .push(label(tr!("viewer-doc-nb-output-omitted", kind = super::mail::one_line(kind)).to_string()));
        }
        Ok(())
    }

    fn outputs(&mut self, outs: &[Value]) -> Result<(), LoadError> {
        for o in outs.iter().take(1000) {
            self.ctl.check()?;
            let Some(o) = o.as_object() else { continue };
            match o.get("output_type").and_then(Value::as_str).unwrap_or("") {
                "stream" => {
                    self.blocks.extend(code(&strip_ansi(&text_of(o.get("text").unwrap_or(&Value::Null)))));
                }
                "execute_result" | "pyout" => {
                    let n = count(o.get("execution_count").or_else(|| o.get("prompt_number")));
                    self.blocks.push(label(tr!("viewer-doc-nb-out", n = n).to_string()));
                    if let Some(d) = o.get("data").and_then(Value::as_object) {
                        self.data(d)?;
                    } else {
                        // nbformat 3 keeps the bundle in the output itself.
                        self.data(o)?;
                    }
                }
                "display_data" => {
                    if let Some(d) = o.get("data").and_then(Value::as_object) {
                        self.data(d)?;
                    } else {
                        self.data(o)?;
                    }
                }
                "error" | "pyerr" => {
                    let tb = o.get("traceback").map(text_lines).unwrap_or_default();
                    let text = if tb.trim().is_empty() {
                        format!(
                            "{}: {}",
                            o.get("ename").and_then(Value::as_str).unwrap_or("Error"),
                            o.get("evalue").and_then(Value::as_str).unwrap_or("")
                        )
                    } else {
                        tb
                    };
                    self.blocks.extend(code(&strip_ansi(&text)));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// A traceback: a list of lines without their newlines.
fn text_lines(v: &Value) -> String {
    match v {
        Value::Array(a) => {
            let mut out = String::new();
            for s in a.iter().filter_map(Value::as_str) {
                if out.len() > MAX_OUTPUT {
                    break;
                }
                out.push_str(s);
                out.push('\n');
            }
            out
        }
        other => text_of(other),
    }
}

/// Parse a notebook.
pub fn load(data: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<RichDoc, LoadError> {
    ctl.check()?;
    let limit = (caps.max_depth as usize).clamp(8, 128);
    if !json_depth(data, limit) {
        return Err(LoadError::Limit { key: "viewers.max_depth" });
    }
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    let root: Value = serde_json::from_slice(data).map_err(|_| not_notebook())?;
    ctl.check()?;
    let root = root.as_object().ok_or_else(not_notebook)?;
    let v3_cells = root
        .get("worksheets")
        .and_then(Value::as_array)
        .and_then(|w| w.first())
        .and_then(|w| w.get("cells"))
        .and_then(Value::as_array);
    let cells = root.get("cells").and_then(Value::as_array).or(v3_cells).ok_or_else(not_notebook)?;
    let meta = root.get("metadata").and_then(Value::as_object);
    let kernel = meta
        .and_then(|m| m.get("kernelspec"))
        .and_then(|k| k.get("display_name").or_else(|| k.get("name")))
        .and_then(Value::as_str);
    let language = meta
        .and_then(|m| m.get("language_info"))
        .and_then(|l| l.get("name"))
        .or_else(|| meta.and_then(|m| m.get("kernelspec")).and_then(|k| k.get("language")))
        .and_then(Value::as_str);

    let mut cx = Ctx { caps, ctl, pics: Pictures::new(), blocks: Vec::new(), warnings: Vec::new() };
    let max = caps.max_entities.clamp(1, usize::MAX as u64) as usize;
    if cells.len() > max {
        cx.warnings.push(tr!("viewer-doc-warn-truncated").to_string());
    }
    let (mut n_code, mut n_md, mut n_raw) = (0usize, 0usize, 0usize);
    for c in cells.iter().take(max) {
        ctl.check()?;
        if cx.blocks.len() > max {
            cx.warnings.push(tr!("viewer-doc-warn-truncated").to_string());
            break;
        }
        let Some(c) = c.as_object() else { continue };
        let src = text_of(c.get("source").or_else(|| c.get("input")).unwrap_or(&Value::Null));
        match c.get("cell_type").and_then(Value::as_str).unwrap_or("") {
            "markdown" => {
                n_md += 1;
                cx.markdown(&src)?;
            }
            "heading" => {
                // nbformat 3.
                n_md += 1;
                let level = c.get("level").and_then(Value::as_u64).unwrap_or(1).clamp(1, 6) as u8;
                let mut spans = Vec::new();
                super::push_text(&mut spans, src.trim(), Style::default(), None);
                if !spans.is_empty() {
                    cx.blocks.push(Block::Heading { level, spans });
                }
            }
            "code" => {
                n_code += 1;
                let n = count(c.get("execution_count").or_else(|| c.get("prompt_number")));
                cx.blocks.push(label(tr!("viewer-doc-nb-in", n = n).to_string()));
                cx.blocks.push(code(&src).unwrap_or(Block::Code { text: String::new() }));
                if let Some(outs) = c.get("outputs").and_then(Value::as_array) {
                    cx.outputs(outs)?;
                }
            }
            _ => {
                n_raw += 1;
                cx.blocks.extend(code(&src));
            }
        }
    }
    let mut doc = RichDoc::new(Format::Ipynb);
    doc.title = cx.blocks.iter().find_map(|b| match b {
        Block::Heading { level: 1, spans } => Some(super::spans_text(spans)),
        _ => None,
    });
    let one = super::mail::one_line;
    if let Some(k) = kernel {
        doc.facts.push((tr!("viewer-doc-fact-kernel").to_string(), one(k)));
    }
    if let Some(l) = language {
        doc.facts.push((tr!("viewer-doc-fact-language").to_string(), one(l)));
    }
    let major = root.get("nbformat").and_then(Value::as_u64);
    let minor = root.get("nbformat_minor").and_then(Value::as_u64);
    if let Some(ma) = major {
        let v = minor.map_or(ma.to_string(), |mi| format!("{ma}.{mi}"));
        doc.facts.push((tr!("viewer-doc-fact-nbformat").to_string(), v));
    }
    doc.facts.push((tr!("viewer-doc-fact-cells").to_string(), cells.len().to_string()));
    doc.facts.push((tr!("viewer-doc-fact-code-cells").to_string(), n_code.to_string()));
    doc.facts.push((tr!("viewer-doc-fact-markdown-cells").to_string(), n_md.to_string()));
    if n_raw > 0 {
        doc.facts.push((tr!("viewer-doc-fact-raw-cells").to_string(), n_raw.to_string()));
    }
    if cx.pics.skipped {
        cx.warnings.push(tr!("viewer-doc-warn-pictures").to_string());
    }
    cx.warnings.dedup();
    doc.warnings = cx.warnings;
    doc.blocks = cx.blocks;
    doc.images = cx.pics.images;
    let text = String::from_utf8_lossy(data);
    doc.source = Some(text.chars().take(super::MAX_SOURCE).collect());
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::Input;

    fn png_b64() -> String {
        use base64::Engine as _;
        let img = image::RgbaImage::from_pixel(3, 2, image::Rgba([10, 200, 30, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        base64::engine::general_purpose::STANDARD.encode(out.into_inner())
    }

    pub(crate) fn notebook() -> String {
        serde_json::json!({
            "nbformat": 4, "nbformat_minor": 5,
            "metadata": {
                "kernelspec": {"display_name": "Python 3 (ipykernel)", "language": "python", "name": "python3"},
                "language_info": {"name": "python"}
            },
            "cells": [
                {"cell_type": "markdown", "metadata": {}, "source": ["# Analysis\n", "Some *text* here.\n"]},
                {"cell_type": "code", "execution_count": 3, "metadata": {}, "source": ["import math\n", "print(math.pi)"],
                 "outputs": [
                    {"output_type": "stream", "name": "stdout", "text": ["3.141592653589793\n"]},
                    {"output_type": "execute_result", "execution_count": 3, "metadata": {},
                     "data": {"text/plain": ["42"]}},
                    {"output_type": "display_data", "metadata": {},
                     "data": {"image/png": png_b64() + "\n", "text/plain": ["<Figure>"]}},
                    {"output_type": "display_data", "metadata": {},
                     "data": {"text/html": ["<table><tr><th>a</th><th>b</th></tr><tr><td>1</td><td>2</td></tr></table><script>x()</script>"],
                              "text/plain": ["a b"]}},
                    {"output_type": "error", "ename": "ValueError", "evalue": "bad",
                     "traceback": ["\u{1b}[0;31mValueError\u{1b}[0m: bad", "line 2"]}
                 ]},
                {"cell_type": "code", "execution_count": null, "metadata": {}, "source": "x = 1", "outputs": []},
                {"cell_type": "raw", "metadata": {}, "source": "raw text"}
            ]
        })
        .to_string()
    }

    #[test]
    fn cells_outputs_and_facts() {
        let nb = notebook();
        let d = super::super::load(Format::Ipynb, Input::Bytes(nb.as_bytes()), &Caps::default(), &LoadCtl::default())
            .unwrap();
        assert_eq!(d.title.as_deref(), Some("Analysis"));
        let fact = |k: &str| d.facts.iter().find(|(f, _)| f == k).map(|(_, v)| v.as_str());
        assert_eq!(fact("Kernel"), Some("Python 3 (ipykernel)"));
        assert_eq!(fact("Language"), Some("python"));
        assert_eq!(fact("Cells"), Some("4"));
        assert_eq!(fact("Code cells"), Some("2"));
        assert_eq!(fact("Notebook format"), Some("4.5"));
        let texts: Vec<String> = d
            .blocks
            .iter()
            .map(|b| match b {
                Block::Code { text } => format!("code:{text}"),
                Block::Paragraph { spans } | Block::Heading { spans, .. } => super::super::spans_text(spans),
                Block::Image { index, .. } => format!("img:{index}"),
                Block::Table { rows } => format!("table:{}", rows.len()),
                other => format!("{other:?}"),
            })
            .collect();
        let want = [
            "Analysis",
            "Some text here.",
            "In [3]:",
            "code:import math\nprint(math.pi)",
            "code:3.141592653589793",
            "Out [3]:",
            "code:42",
            "img:0",
            "table:2",
            "code:ValueError: bad\nline 2",
            "In [ ]:",
            "code:x = 1",
            "code:raw text",
        ];
        assert_eq!(texts, want);
        assert_eq!(d.images[0].pixels.as_ref().map(|p| (p.width, p.height)), Some((3, 2)));
        assert!(d.source.as_deref().is_some_and(|s| s.contains("nbformat")));
    }

    #[test]
    fn not_a_notebook_and_too_deep() {
        let ld = |b: &[u8], caps: &Caps| load(b, caps, &LoadCtl::default());
        assert!(matches!(ld(b"{\"a\": 1}", &Caps::default()), Err(LoadError::Malformed(_))));
        assert!(matches!(ld(b"not json", &Caps::default()), Err(LoadError::Malformed(_))));
        let deep = "[".repeat(10_000);
        assert_eq!(ld(deep.as_bytes(), &Caps::default()), Err(LoadError::Limit { key: "viewers.max_depth" }));
        // Strings don't count.
        assert!(json_depth(b"{\"x\": \"[[[[[[[[[[[[\"}", 2));
        assert_eq!(strip_ansi("\u{1b}[1;32mok\u{1b}[0m \u{1b}]0;title\u{7}done"), "ok done");
    }
}
