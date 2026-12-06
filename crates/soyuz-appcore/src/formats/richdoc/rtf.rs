//! RTF → [`RichDoc`] with our own tokenizer.
//!
//! * Groups keep a state stack (character style, font, `\ucN`, destination); the stack is
//!   capped (`[viewers] max_depth` × 4, 64–1024): deeper groups share the deepest state,
//!   so a file of 100 000 nested braces reads in linear time with bounded memory.
//! * Text bytes and `\'hh` go through the code page (`\ansicpgN`, a font's `\fcharsetN`;
//!   double-byte pages included) with `encoding_rs`; `\uN` (with `\ucN` fallback skipping
//!   and surrogate pairs) gives Unicode directly.
//! * Destinations we don't show are skipped (`\*` unknown ones, headers / footers,
//!   objects, themes, …); the font, colour and style sheets are read for code pages,
//!   colours, monospace runs and heading names; `\info` gives title and author.
//! * Fields (`HYPERLINK`) become links, `\footnote` groups footnotes, `\pict` PNG / JPEG
//!   data becomes pictures, `\listtext` / `\pntext` give list markers, and table rows
//!   (`\intbl`, `\itapN`, `\cell`, `\nestcell`, `\row`, `\nestrow`) are read best effort.

use super::docx::{field_link, heading_from_name};
use super::{Block, Flow, Note, Pictures, RichDoc, Span, Style, default_bullet, push_text, trim_spans};
use crate::formats::{Caps, Format, LoadCtl, LoadError};

const CHECK_EVERY: usize = 1 << 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dest {
    Text,
    Skip,
    FontTbl,
    ColorTbl,
    StyleSheet,
    Info,
    Title,
    Author,
    Footnote,
    FldInst,
    ListText,
    Pict,
}

#[derive(Clone, Debug)]
struct G {
    style: Style,
    font: i32,
    uc: u32,
    dest: Dest,
    hidden: bool,
    link: Option<String>,
    /// A `\pict` blip we can decode (PNG / JPEG).
    pict_ok: bool,
}

impl G {
    fn root() -> G {
        G { style: Style::default(), font: -1, uc: 1, dest: Dest::Text, hidden: false, link: None, pict_ok: false }
    }
}

#[derive(Clone, Debug, Default)]
struct Para {
    spans: Vec<Span>,
    outline: Option<u8>,
    style: i32,
    intbl: bool,
    itap: usize,
    list: Option<u8>,
    marker: Option<String>,
}

impl Para {
    /// `\pard`: reset the paragraph properties (the text read so far stays).
    fn reset_props(&mut self) {
        self.outline = None;
        self.style = 0;
        self.intbl = false;
        self.itap = 1;
        self.list = None;
        self.marker = None;
    }
}

/// A footnote being read: the body it interrupted.
struct Saved {
    depth: usize,
    label: String,
    flow: Flow,
    para: Para,
}

/// Windows code page of an RTF `\fcharsetN`.
fn charset_cp(n: i32) -> u16 {
    match n {
        77 => 10000,
        128 => 932,
        129 => 949,
        134 => 936,
        136 => 950,
        161 => 1253,
        162 => 1254,
        163 => 1258,
        177 => 1255,
        178 => 1256,
        186 => 1257,
        204 => 1251,
        222 => 874,
        238 => 1250,
        _ => 1252,
    }
}

fn encoding(cp: u16) -> &'static encoding_rs::Encoding {
    use encoding_rs as e;
    match cp {
        65001 => e::UTF_8,
        874 => e::WINDOWS_874,
        932 => e::SHIFT_JIS,
        936 => e::GBK,
        949 => e::EUC_KR,
        950 => e::BIG5,
        1250 => e::WINDOWS_1250,
        1251 => e::WINDOWS_1251,
        1253 => e::WINDOWS_1253,
        1254 => e::WINDOWS_1254,
        1255 => e::WINDOWS_1255,
        1256 => e::WINDOWS_1256,
        1257 => e::WINDOWS_1257,
        1258 => e::WINDOWS_1258,
        10000 => e::MACINTOSH,
        866 => e::IBM866,
        _ => e::WINDOWS_1252,
    }
}

struct Reader<'a> {
    caps: &'a Caps,
    stack: Vec<G>,
    /// Groups opened past the cap (sharing the top state).
    overflow: usize,
    cap: usize,
    default_cp: u16,
    fonts: std::collections::HashMap<i32, (u16, bool)>,
    font_cur: (i32, u16, bool),
    font_name: String,
    colors: Vec<Option<[u8; 3]>>,
    rgb: [Option<u8>; 3],
    styles: std::collections::HashMap<i32, u8>,
    style_cur: Option<i32>,
    style_name: String,
    bytes: Vec<u8>,
    /// Characters still to skip after `\uN`.
    skip_chars: u32,
    high_surrogate: Option<u16>,
    para: Para,
    flow: Flow,
    fields: Vec<(usize, String)>,
    saved: Vec<Saved>,
    notes: Vec<Note>,
    note_no: u32,
    pics: Pictures,
    pict: Vec<u8>,
    pict_depth: Option<usize>,
    title: String,
    author: String,
    /// The next control word follows `\*`.
    star: bool,
    warned_depth: bool,
}

impl<'a> Reader<'a> {
    fn g(&self) -> &G {
        self.stack.last().expect("root group")
    }

    fn gm(&mut self) -> &mut G {
        self.stack.last_mut().expect("root group")
    }

    fn depth(&self) -> usize {
        self.stack.len() + self.overflow
    }

    fn codepage(&self) -> u16 {
        let f = self.g().font;
        self.fonts.get(&f).map(|x| x.0).unwrap_or(self.default_cp)
    }

    fn open(&mut self) {
        self.flush();
        self.skip_chars = 0;
        if self.stack.len() >= self.cap {
            self.overflow += 1;
            self.warned_depth = true;
            return;
        }
        let mut g = self.g().clone();
        g.pict_ok = false;
        self.stack.push(g);
    }

    fn close(&mut self) {
        self.flush();
        self.skip_chars = 0;
        let depth = self.depth();
        // Destinations ending with this group.
        let g = self.g().clone();
        match g.dest {
            Dest::FontTbl => self.commit_font(),
            Dest::StyleSheet => self.commit_style(),
            _ => {}
        }
        if self.pict_depth == Some(depth) {
            self.pict_depth = None;
            let nibbles = std::mem::take(&mut self.pict);
            let data: Vec<u8> = nibbles.as_chunks::<2>().0.iter().map(|c| (c[0] << 4) | c[1]).collect();
            if g.pict_ok && !data.is_empty() {
                let n = self.pics.images.len() + 1;
                if let Some(index) = self.pics.add(&format!("picture {n}"), &data) {
                    self.flow_para_end();
                    self.flow.push(Block::Image { index, alt: format!("picture {n}") });
                }
            }
        }
        if let Some(s) = self.saved.pop_if(|s| s.depth == depth) {
            self.end_para();
            let note_flow = std::mem::replace(&mut self.flow, s.flow);
            self.para = s.para;
            let (blocks, _) = note_flow.finish();
            self.notes.push(Note { label: s.label, blocks });
        }
        while self.fields.last().is_some_and(|f| f.0 >= depth) {
            self.fields.pop();
        }
        if self.overflow > 0 {
            self.overflow -= 1;
        } else if self.stack.len() > 1 {
            self.stack.pop();
        }
    }

    /// Decode the pending code-page bytes into text.
    fn flush(&mut self) {
        if self.bytes.is_empty() {
            return;
        }
        let bytes = std::mem::take(&mut self.bytes);
        let (text, _, _) = encoding(self.codepage()).decode(&bytes);
        self.text(&text);
    }

    fn text(&mut self, t: &str) {
        let g = self.g().clone();
        if g.hidden {
            return;
        }
        match g.dest {
            Dest::Text | Dest::Footnote => push_text(&mut self.para.spans, t, g.style, g.link.as_deref()),
            Dest::ListText => {
                let m = self.para.marker.get_or_insert_with(String::new);
                if m.len() < 32 {
                    m.push_str(t);
                }
            }
            Dest::FldInst => {
                if let Some(f) = self.fields.last_mut()
                    && f.1.len() < 4096
                {
                    f.1.push_str(t);
                }
            }
            Dest::Title if self.title.len() < 600 => self.title.push_str(t),
            Dest::Author if self.author.len() < 600 => self.author.push_str(t),
            Dest::FontTbl => {
                for ch in t.chars() {
                    if ch == ';' {
                        self.commit_font();
                    } else if self.font_name.len() < 128 {
                        self.font_name.push(ch);
                    }
                }
            }
            Dest::StyleSheet => {
                for ch in t.chars() {
                    if ch == ';' {
                        self.commit_style();
                    } else if self.style_name.len() < 128 {
                        self.style_name.push(ch);
                    }
                }
            }
            Dest::ColorTbl => {
                for ch in t.chars() {
                    if ch == ';' && self.colors.len() < 4096 {
                        let c = match self.rgb {
                            [None, None, None] => None,
                            [r, g, b] => Some([r.unwrap_or(0), g.unwrap_or(0), b.unwrap_or(0)]),
                        };
                        self.colors.push(c);
                        self.rgb = [None; 3];
                    }
                }
            }
            Dest::Pict => {}
            _ => {}
        }
    }

    fn commit_font(&mut self) {
        let (id, cp, mono) = self.font_cur;
        if id >= 0 {
            let mono = mono || super::is_mono_font(&self.font_name);
            if self.fonts.len() < 4096 {
                self.fonts.insert(id, (cp, mono));
            }
        }
        self.font_cur = (-1, self.default_cp, false);
        self.font_name.clear();
    }

    fn commit_style(&mut self) {
        if let Some(s) = self.style_cur.take()
            && let Some(l) = heading_from_name(self.style_name.trim())
            && self.styles.len() < 4096
        {
            self.styles.insert(s, l);
        }
        self.style_name.clear();
    }

    /// A text byte (or `\'hh`), honouring the `\uN` fallback skip.
    fn byte(&mut self, b: u8) {
        if self.skip_chars > 0 {
            self.skip_chars -= 1;
            return;
        }
        if self.g().dest == Dest::Pict {
            if self.g().pict_ok && self.pict.len() < (64 << 20) {
                // Hex digits of the picture data.
                if let Some(v) = (b as char).to_digit(16) {
                    self.pict.push(v as u8);
                }
            }
            return;
        }
        self.bytes.push(b);
    }

    fn unicode(&mut self, n: i32) {
        self.flush();
        let u = if n < 0 { (n + 65536) as u32 } else { n as u32 } & 0xFFFF;
        let ch = if (0xD800..0xDC00).contains(&u) {
            self.high_surrogate = Some(u as u16);
            None
        } else if (0xDC00..0xE000).contains(&u) {
            self.high_surrogate.take().and_then(|h| char::decode_utf16([h, u as u16]).next()?.ok())
        } else {
            self.high_surrogate = None;
            char::from_u32(u)
        };
        if let Some(c) = ch {
            let mut buf = [0u8; 4];
            self.text(c.encode_utf8(&mut buf));
        }
        self.skip_chars = self.g().uc;
    }

    /// End the paragraph: a heading, a list item or a paragraph into the flow (or the
    /// current table cell).
    fn end_para(&mut self) {
        self.flush();
        let mut p = std::mem::take(&mut self.para);
        let props = Para { spans: Vec::new(), ..p.clone() };
        self.para = props;
        self.para.marker = None;
        trim_spans(&mut p.spans);
        self.place(p.intbl, p.itap);
        if p.spans.is_empty() {
            return;
        }
        let heading = p.outline.or_else(|| self.styles.get(&p.style).copied());
        let block = match (heading, p.list) {
            (Some(level), _) => Block::Heading { level, spans: p.spans },
            (None, Some(depth)) => {
                let marker = p
                    .marker
                    .map(|m| m.trim().trim_end_matches('\t').trim().to_string())
                    .filter(|m| !m.is_empty())
                    .map(|m| {
                        if m.chars().count() == 1 && m.chars().all(|c| ('\u{E000}'..='\u{F8FF}').contains(&c)) {
                            default_bullet(depth).to_string()
                        } else {
                            m
                        }
                    })
                    .unwrap_or_else(|| default_bullet(depth).to_string());
                Block::ListItem { depth, marker, spans: p.spans }
            }
            (None, None) => Block::Paragraph { spans: p.spans },
        };
        self.flow.push(block);
    }

    /// Before pushing a block: open / close tables to match `\intbl` / `\itapN`.
    fn place(&mut self, intbl: bool, itap: usize) {
        let want = if intbl { itap.clamp(1, 64) } else { 0 };
        while self.flow.table_depth() > want {
            self.flow.close_table();
        }
        while self.flow.table_depth() < want {
            self.flow.open_table();
            if self.flow.table_depth() >= super::MAX_TABLE_DEPTH {
                break;
            }
        }
    }

    /// A block arriving between paragraphs (pictures, page breaks).
    fn flow_para_end(&mut self) {
        if !self.para.spans.is_empty() || !self.bytes.is_empty() {
            self.end_para();
        }
    }

    fn cell(&mut self, nested: bool) {
        let itap = if nested { self.para.itap.max(2) } else { 1 };
        self.para.intbl = true;
        if !nested {
            self.para.itap = 1;
        }
        self.end_para();
        self.place(true, itap);
        self.flow.close_cell();
    }

    fn row(&mut self, nested: bool) {
        self.flush();
        let itap = if nested { self.para.itap.max(2) } else { 1 };
        self.place(true, itap);
        self.flow.close_row();
    }

    fn control(&mut self, word: &str, param: Option<i32>) {
        self.flush();
        let star = std::mem::take(&mut self.star);
        let dest = self.g().dest;
        // Destinations first.
        let new_dest = match word {
            "fonttbl" => Some(Dest::FontTbl),
            "colortbl" => Some(Dest::ColorTbl),
            "stylesheet" => Some(Dest::StyleSheet),
            "info" => Some(Dest::Info),
            "title" if dest == Dest::Info => Some(Dest::Title),
            "author" if dest == Dest::Info => Some(Dest::Author),
            "fldinst" => Some(Dest::FldInst),
            "listtext" | "pntext" => Some(Dest::ListText),
            "pict" => Some(Dest::Pict),
            "footnote" => Some(Dest::Footnote),
            "header" | "footer" | "headerl" | "headerr" | "headerf" | "footerl" | "footerr" | "footerf" | "object"
            | "themedata" | "colorschememapping" | "latentstyles" | "datastore" | "xmlnstbl" | "listtable"
            | "listoverridetable" | "rsidtbl" | "generator" | "mmathPr" | "pgdsctbl" | "revtbl" | "filetbl"
            | "bkmkstart" | "bkmkend" | "nonshppict" | "atnid" | "atnauthor" | "annotation" | "xe" | "tc" | "txe"
            | "template" | "docvar" | "userprops" | "pnseclvl" | "pn" | "fldtype" | "datafield" | "falt" | "panose"
            | "shpinst" | "sp" | "background" | "factoidname" | "wgrffmtfilter" | "protusertbl" | "ftnsep"
            | "ftnsepc" | "ftncn" | "aftnsep" | "aftnsepc" | "aftncn" | "comment" | "subject" | "keywords"
            | "operator" | "doccomm" | "company" | "category" | "manager" | "hlinkbase" => Some(Dest::Skip),
            _ => None,
        };
        if let Some(d) = new_dest {
            if dest == Dest::Skip {
                return;
            }
            self.flush();
            match d {
                Dest::Footnote => {
                    // Footnotes inside footnotes are not followed.
                    if !self.saved.is_empty() {
                        self.gm().dest = Dest::Skip;
                        return;
                    }
                    let label = self.note_no.max(1).to_string();
                    let depth = self.depth();
                    let para = std::mem::take(&mut self.para);
                    let flow = std::mem::replace(&mut self.flow, Flow::new(self.caps));
                    self.para.itap = 1;
                    self.saved.push(Saved { depth, label, flow, para });
                }
                Dest::Pict => self.pict_depth = Some(self.depth()),
                Dest::ListText => self.para.marker = Some(String::new()),
                Dest::FontTbl => self.font_cur = (-1, self.default_cp, false),
                _ => {}
            }
            self.gm().dest = d;
            return;
        }
        if star {
            // An ignorable destination we don't know.
            self.flush();
            self.gm().dest = Dest::Skip;
            return;
        }
        if dest == Dest::Skip {
            return;
        }
        let on = param.is_none_or(|v| v != 0);
        // Tables in the style / font / colour sheets.
        match dest {
            Dest::FontTbl => {
                match word {
                    "f" => {
                        self.commit_font_if_named();
                        self.font_cur.0 = param.unwrap_or(-1);
                    }
                    "fcharset" => self.font_cur.1 = charset_cp(param.unwrap_or(0)),
                    "cpg" => self.font_cur.1 = param.and_then(|v| u16::try_from(v).ok()).unwrap_or(self.default_cp),
                    "fmodern" => self.font_cur.2 = true,
                    "fprq" if param == Some(1) => self.font_cur.2 = true,
                    _ => {}
                }
                return;
            }
            Dest::ColorTbl => {
                let v = param.map(|v| v.clamp(0, 255) as u8);
                match word {
                    "red" => self.rgb[0] = v,
                    "green" => self.rgb[1] = v,
                    "blue" => self.rgb[2] = v,
                    _ => {}
                }
                return;
            }
            Dest::StyleSheet => {
                if word == "s" {
                    self.style_cur = param;
                } else if matches!(word, "cs" | "ds" | "ts") {
                    self.style_cur = None;
                }
                return;
            }
            Dest::Pict => {
                if matches!(word, "pngblip" | "jpegblip") {
                    self.gm().pict_ok = true;
                }
                return;
            }
            _ => {}
        }
        self.flush();
        match word {
            // Document.
            "ansicpg" => self.default_cp = param.and_then(|v| u16::try_from(v).ok()).unwrap_or(1252),
            "mac" => self.default_cp = 10000,
            "uc" => self.gm().uc = param.unwrap_or(1).clamp(0, 8) as u32,
            "u" => self.unicode(param.unwrap_or(0)),
            // Paragraphs.
            "par" | "sect" => self.end_para(),
            "page" => {
                self.end_para();
                self.place(false, 1);
                self.flow.push(Block::PageBreak);
            }
            // `\pard` inside a list marker group belongs to the marker.
            "pard" if dest != Dest::ListText => self.para.reset_props(),
            "intbl" => self.para.intbl = true,
            "itap" => {
                let v = param.unwrap_or(1).clamp(0, 64) as usize;
                self.para.itap = v.max(1);
                self.para.intbl = v > 0;
            }
            "cell" => self.cell(false),
            "nestcell" => self.cell(true),
            "row" => self.row(false),
            "nestrow" => self.row(true),
            "outlinelevel" => self.para.outline = param.filter(|v| (0..9).contains(v)).map(|v| (v as u8 + 1).min(6)),
            "s" => self.para.style = param.unwrap_or(0),
            "ls" => {
                let lvl = self.para.list.unwrap_or(0);
                self.para.list = Some(lvl);
            }
            "ilvl" => self.para.list = Some(param.unwrap_or(0).clamp(0, 8) as u8),
            "pnlvlblt" | "pnlvlbody" => {
                self.para.list.get_or_insert(0);
            }
            // Characters.
            "plain" => {
                let g = self.gm();
                g.style = Style::default();
                g.hidden = false;
            }
            "b" => self.gm().style.bold = on,
            "i" => self.gm().style.italic = on,
            "ul" | "uld" | "uldb" | "ulw" | "ulwave" | "uldash" | "ulth" => self.gm().style.underline = on,
            "ulnone" => self.gm().style.underline = false,
            "strike" | "striked" => self.gm().style.strike = on,
            "super" => {
                let s = &mut self.gm().style;
                s.superscript = on;
                s.subscript = false;
            }
            "sub" => {
                let s = &mut self.gm().style;
                s.subscript = on;
                s.superscript = false;
            }
            "nosupersub" => {
                let s = &mut self.gm().style;
                s.subscript = false;
                s.superscript = false;
            }
            "v" => self.gm().hidden = on,
            "cf" => {
                let c = param.and_then(|i| usize::try_from(i).ok()).and_then(|i| self.colors.get(i).copied()).flatten();
                self.gm().style.color = c;
            }
            "f" => {
                let f = param.unwrap_or(0);
                let mono = self.fonts.get(&f).is_some_and(|x| x.1);
                let g = self.gm();
                g.font = f;
                g.style.code = mono;
            }
            // Fields.
            "field" => {
                let d = self.depth();
                if self.fields.len() < 32 {
                    self.fields.push((d, String::new()));
                }
            }
            "fldrslt" => {
                let link = self.fields.last().and_then(|f| field_link(&f.1));
                let g = self.gm();
                g.dest = if dest == Dest::FldInst { Dest::Text } else { dest };
                if link.is_some() {
                    g.link = link;
                }
            }
            // Footnote numbers.
            "chftn" => {
                if self.saved.is_empty() {
                    self.note_no += 1;
                    let label = self.note_no.to_string();
                    let style = Style { superscript: true, ..self.g().style };
                    push_text(&mut self.para.spans, &label, style, None);
                }
            }
            // Characters by name.
            "tab" => self.text("\t"),
            "line" => self.text("\n"),
            "emdash" => self.text("—"),
            "endash" => self.text("–"),
            "bullet" => self.text("•"),
            "lquote" => self.text("‘"),
            "rquote" => self.text("’"),
            "ldblquote" => self.text("“"),
            "rdblquote" => self.text("”"),
            "emspace" | "enspace" | "qmspace" => self.text(" "),
            _ => {}
        }
    }

    fn commit_font_if_named(&mut self) {
        if self.font_cur.0 >= 0 && !self.font_name.is_empty() {
            self.commit_font();
        }
    }
}

pub fn load(data: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<RichDoc, LoadError> {
    let start =
        data.iter().position(|b| !b.is_ascii_whitespace() && *b != 0xEF && *b != 0xBB && *b != 0xBF).unwrap_or(0);
    if !data[start..].starts_with(b"{\\rtf") {
        return Err(LoadError::Malformed(tr!("viewer-doc-not-rtf").to_string()));
    }
    let mut r = Reader {
        caps,
        stack: vec![G::root()],
        overflow: 0,
        cap: (caps.max_depth as usize).saturating_mul(4).clamp(64, 1024),
        default_cp: 1252,
        fonts: Default::default(),
        font_cur: (-1, 1252, false),
        font_name: String::new(),
        colors: Vec::new(),
        rgb: [None; 3],
        styles: Default::default(),
        style_cur: None,
        style_name: String::new(),
        bytes: Vec::new(),
        skip_chars: 0,
        high_surrogate: None,
        para: Para { itap: 1, ..Para::default() },
        flow: Flow::new(caps),
        fields: Vec::new(),
        saved: Vec::new(),
        notes: Vec::new(),
        note_no: 0,
        pics: Pictures::new(),
        pict: Vec::new(),
        pict_depth: None,
        title: String::new(),
        author: String::new(),
        star: false,
        warned_depth: false,
    };
    let d = &data[start..];
    let mut i = 0usize;
    let mut steps = 0usize;
    // The root `{` is a group like any other.
    let mut seen_root = false;
    while i < d.len() {
        steps += 1;
        if steps.is_multiple_of(CHECK_EVERY) {
            ctl.check()?;
        }
        let b = d[i];
        match b {
            b'{' => {
                if seen_root {
                    r.open();
                }
                seen_root = true;
                i += 1;
            }
            b'}' => {
                if r.depth() <= 1 {
                    // The end of the document.
                    r.flush();
                    break;
                }
                r.close();
                i += 1;
            }
            b'\\' => {
                i += 1;
                let Some(&c) = d.get(i) else { break };
                if c.is_ascii_alphabetic() {
                    let s = i;
                    while i < d.len() && d[i].is_ascii_alphabetic() {
                        i += 1;
                    }
                    let word = std::str::from_utf8(&d[s..i.min(s + 32)]).unwrap_or("");
                    let mut param: Option<i32> = None;
                    let neg = d.get(i) == Some(&b'-') && d.get(i + 1).is_some_and(u8::is_ascii_digit);
                    if neg {
                        i += 1;
                    }
                    if d.get(i).is_some_and(u8::is_ascii_digit) {
                        let mut v: i64 = 0;
                        while i < d.len() && d[i].is_ascii_digit() {
                            v = (v * 10 + i64::from(d[i] - b'0')).min(i64::from(i32::MAX));
                            i += 1;
                        }
                        param = Some(if neg { -v } else { v } as i32);
                    }
                    if d.get(i) == Some(&b' ') {
                        i += 1;
                    }
                    if word == "bin" {
                        // Raw binary data: skip it (keep it for a picture).
                        let n = param.unwrap_or(0).max(0) as usize;
                        let end = i.saturating_add(n).min(d.len());
                        if r.g().dest == Dest::Pict && r.g().pict_ok && r.pict.len() < (64 << 20) {
                            // Store as hex digits, like the text form.
                            for &x in &d[i..end] {
                                r.pict.push(x >> 4);
                                r.pict.push(x & 15);
                            }
                        }
                        i = end;
                        continue;
                    }
                    if word != "u" {
                        r.skip_chars = 0;
                    }
                    r.control(word, param);
                } else {
                    i += 1;
                    match c {
                        b'\'' => {
                            let h = d
                                .get(i..i + 2)
                                .and_then(|h| std::str::from_utf8(h).ok())
                                .and_then(|h| u8::from_str_radix(h, 16).ok());
                            if let Some(v) = h {
                                i += 2;
                                if r.g().dest == Dest::Pict {
                                    continue;
                                }
                                r.byte(v);
                            }
                        }
                        b'*' => r.star = true,
                        b'\\' | b'{' | b'}' => r.byte(c),
                        b'~' => {
                            r.flush();
                            r.text("\u{a0}");
                        }
                        b'_' => {
                            r.flush();
                            r.text("\u{2011}");
                        }
                        b'\n' | b'\r' => {
                            r.flush();
                            r.end_para();
                        }
                        b'\t' => {
                            r.flush();
                            r.text("\t");
                        }
                        _ => {}
                    }
                }
            }
            b'\r' | b'\n' => i += 1,
            _ => {
                // A run of plain text bytes.
                let s = i;
                while i < d.len() && !matches!(d[i], b'{' | b'}' | b'\\' | b'\r' | b'\n') {
                    i += 1;
                }
                for &x in &d[s..i] {
                    r.byte(x);
                }
            }
        }
    }
    r.flush();
    while let Some(s) = r.saved.pop() {
        r.end_para();
        let note_flow = std::mem::replace(&mut r.flow, s.flow);
        r.para = s.para;
        r.notes.push(Note { label: s.label, blocks: note_flow.finish().0 });
    }
    r.end_para();
    let mut doc = RichDoc::new(Format::Rtf);
    let warned_depth = r.warned_depth;
    let notes = std::mem::take(&mut r.notes);
    let (mut blocks, truncated) = r.flow.finish();
    if !notes.is_empty() {
        blocks.push(Block::Footnotes { notes });
    }
    doc.blocks = blocks;
    doc.images = r.pics.images;
    if truncated {
        doc.warnings.push(tr!("viewer-doc-warn-truncated").to_string());
    }
    if warned_depth {
        doc.warnings.push(tr!("viewer-doc-warn-depth").to_string());
    }
    let clean = |s: &str| super::clean_text(s.trim()).chars().take(300).collect::<String>();
    let (title, author) = (clean(&r.title), clean(&r.author));
    if !title.is_empty() {
        doc.facts.push((tr!("viewer-doc-fact-title").to_string(), title.clone()));
        doc.title = Some(title);
    }
    if !author.is_empty() {
        doc.facts.push((tr!("viewer-doc-fact-author").to_string(), author));
    }
    let (src, _) = crate::services::preview_text::decode_text(&data[..data.len().min(super::MAX_SOURCE)]);
    doc.source = Some(src);
    Ok(doc)
}
