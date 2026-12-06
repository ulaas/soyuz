//! DXF → [`Scene2D`]: one pass over the group codes collects the header, the layer table,
//! the blocks and the model-space entities (geometry in world units, OCS mirroring
//! noted); a second pass expands block references (INSERT arrays, DIMENSION blocks) into
//! the flat entity list, resolving BYLAYER / BYBLOCK colours and line weights.
//!
//! Limits: the file's own entities count against `[viewers] max_entities` (over it: an
//! error); the expanded drawing is truncated at the same number with a warning, nesting
//! stops at 16 levels (or `max_depth` when lower), recursive blocks are skipped, and the
//! expansion work (array instances included) has its own budget so an empty block in a
//! 65535 × 65535 array cannot hang the worker.

use std::collections::{BTreeMap, HashMap};
use std::f64::consts::TAU;

use super::geom::{self, Affine, P};
use super::reader::{Pair, Reader, Val};
use super::{Entity, HAlign, INK, Layer, Rgba, Scene2D, Shape, SpatialIndex, VAlign, aci};
use crate::formats::{Caps, Format, LoadCtl, LoadError};

/// Deepest block nesting followed (AutoCAD's practical limit).
const MAX_NESTING: u32 = 16;
/// Longest text kept per entity (characters).
const MAX_TEXT: usize = 8192;
/// Most groups in one record (a hostile file could make one record of everything).
const MAX_RECORD_PAIRS: usize = 4 << 20;

#[derive(Default)]
struct Header {
    acadver: String,
    insunits: Option<i64>,
    extmin: Option<P>,
    extmax: Option<P>,
    codepage: String,
    dimasz: Option<f64>,
    dimscale: Option<f64>,
    measurement: Option<i64>,
}

struct LayerDef {
    name: String,
    color: Rgba,
    on: bool,
    frozen: bool,
    lw: f32,
}

#[derive(Clone, Copy)]
struct ColorSpec {
    /// 0 BYBLOCK, 256 BYLAYER, 1–255 ACI.
    aci: i32,
    rgb: Option<[u8; 3]>,
}

impl Default for ColorSpec {
    fn default() -> Self {
        ColorSpec { aci: 256, rgb: None }
    }
}

enum Geo {
    Poly {
        pts: Vec<P>,
        closed: bool,
    },
    Arc {
        c: P,
        r: f64,
        start: f64,
        sweep: f64,
    },
    Text {
        at: P,
        h: f64,
        rot: f64,
        text: String,
        ha: HAlign,
        va: VAlign,
    },
    Insert(Box<Insert>),
    /// A DIMENSION's picture block (drawn in place).
    Dim {
        block: String,
    },
    Fill {
        loops: Vec<Vec<P>>,
        tris: Vec<P>,
        hatch: bool,
    },
    Point(P),
}

struct Insert {
    block: String,
    at: P,
    sx: f64,
    sy: f64,
    rot: f64,
    cols: u32,
    rows: u32,
    cs: f64,
    rs: f64,
}

struct Raw {
    layer: u32,
    color: ColorSpec,
    /// `370`: hundredths of mm, -1 BYLAYER, -2 BYBLOCK, -3 default.
    lw: i32,
    /// The entity's OCS points down (extrusion z < 0): x is mirrored.
    mirror: bool,
    geo: Geo,
}

struct Block {
    base: P,
    ents: Vec<Raw>,
}

/// Text decoding: UTF-8 from AutoCAD 2007 on (and whenever valid), else `$DWGCODEPAGE`.
struct Decoder {
    legacy: Option<&'static encoding_rs::Encoding>,
}

impl Decoder {
    fn text(&self, b: &[u8]) -> String {
        let s = match std::str::from_utf8(b) {
            Ok(s) => std::borrow::Cow::Borrowed(s),
            Err(_) => match self.legacy {
                Some(enc) => enc.decode_without_bom_handling(b).0,
                None => String::from_utf8_lossy(b),
            },
        };
        clean(&unescape_unicode(&s))
    }
}

/// `\U+XXXX` escapes (and `\M+nXXXX` multibyte escapes, dropped).
fn unescape_unicode(s: &str) -> String {
    if !s.contains("\\U+") && !s.contains("\\u+") && !s.contains("\\M+") {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let b = s.as_bytes();
    let mut i = 0;
    while i < s.len() {
        if b[i] == b'\\'
            && i + 7 <= s.len()
            && (b[i + 1] == b'U' || b[i + 1] == b'u')
            && b[i + 2] == b'+'
            && let Some(c) = s.get(i + 3..i + 7).and_then(|h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32)
        {
            out.push(c);
            i += 7;
            continue;
        }
        if b[i] == b'\\' && i + 8 <= s.len() && b[i + 1] == b'M' && b[i + 2] == b'+' && s.is_char_boundary(i + 8) {
            out.push('\u{fffd}');
            i += 8;
            continue;
        }
        let c = s[i..].chars().next().unwrap_or('\u{fffd}');
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// Control and bidi-override characters removed (newlines kept), length capped.
pub(super) fn clean(s: &str) -> String {
    s.chars()
        .filter(|&c| c == '\n' || !(c.is_control() || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')))
        .take(MAX_TEXT)
        .collect()
}

fn codepage(label: &str) -> Option<&'static encoding_rs::Encoding> {
    let l = label.trim().to_ascii_uppercase();
    let name = match l.as_str() {
        "ANSI_874" => "windows-874",
        "ANSI_932" | "DOS932" => "shift_jis",
        "ANSI_936" | "GB2312" => "gbk",
        "ANSI_949" | "KSC5601" => "euc-kr",
        "ANSI_950" | "BIG5" => "big5",
        "ANSI_1250" => "windows-1250",
        "ANSI_1251" | "DOS866" => "windows-1251",
        "ANSI_1253" => "windows-1253",
        "ANSI_1254" | "DOS857" => "windows-1254",
        "ANSI_1255" => "windows-1255",
        "ANSI_1256" => "windows-1256",
        "ANSI_1257" => "windows-1257",
        "ANSI_1258" => "windows-1258",
        "UTF8" | "UTF-8" => return None,
        _ => "windows-1252",
    };
    encoding_rs::Encoding::for_label(name.as_bytes())
}

/// The parse state of pass one.
struct Loader<'c> {
    caps: &'c Caps,
    header: Header,
    dec: Decoder,
    layers: Vec<LayerDef>,
    layer_ix: HashMap<String, u32>,
    blocks: Vec<Block>,
    block_ix: HashMap<String, usize>,
    top: Vec<Raw>,
    raw_count: u64,
    skipped: BTreeMap<String, u32>,
    paper: u32,
}

impl Loader<'_> {
    fn layer(&mut self, name: &str) -> u32 {
        let key = name.trim().to_uppercase();
        if let Some(&i) = self.layer_ix.get(&key) {
            return i;
        }
        let i = self.layers.len() as u32;
        let name = if name.trim().is_empty() { "0".to_string() } else { name.trim().to_string() };
        self.layers.push(LayerDef { name, color: INK, on: true, frozen: false, lw: 0.0 });
        self.layer_ix.insert(key, i);
        i
    }

    fn text(&self, v: &Val<'_>) -> String {
        self.dec.text(v.bytes())
    }

    fn header(&mut self, pairs: &[Pair<'_>]) {
        let mut var = String::new();
        for p in pairs {
            if p.code == 9 {
                var = p.val.key();
                continue;
            }
            let h = &mut self.header;
            match (var.as_str(), p.code) {
                ("$ACADVER", 1) => h.acadver = p.val.key(),
                ("$INSUNITS", 70) => h.insunits = p.val.i(),
                ("$MEASUREMENT", 70) => h.measurement = p.val.i(),
                ("$DWGCODEPAGE", 3) => h.codepage = p.val.key(),
                ("$DIMASZ", 40) => h.dimasz = p.val.f(),
                ("$DIMSCALE", 40) => h.dimscale = p.val.f(),
                ("$EXTMIN", 10) => h.extmin = Some([p.val.f0(), 0.0]),
                ("$EXTMIN", 20) => {
                    if let Some(e) = &mut h.extmin {
                        e[1] = p.val.f0();
                    }
                }
                ("$EXTMAX", 10) => h.extmax = Some([p.val.f0(), 0.0]),
                ("$EXTMAX", 20) => {
                    if let Some(e) = &mut h.extmax {
                        e[1] = p.val.f0();
                    }
                }
                _ => {}
            }
        }
        let utf8 = self.header.acadver.as_str() >= "AC1021";
        self.dec.legacy = if utf8 { None } else { codepage(&self.header.codepage) };
    }

    fn layer_entry(&mut self, pairs: &[Pair<'_>]) {
        let (mut name, mut aci, mut rgb, mut flags, mut lw) = (String::new(), 7i64, None, 0i64, -3i64);
        for p in pairs {
            match p.code {
                2 => name = self.text(&p.val),
                62 => aci = p.val.i0(),
                420 => rgb = p.val.i(),
                70 => flags = p.val.i0(),
                370 => lw = p.val.i0(),
                _ => {}
            }
        }
        let i = self.layer(&name);
        let l = &mut self.layers[i as usize];
        l.on = aci >= 0;
        l.frozen = flags & 1 != 0;
        l.color = match rgb {
            Some(v) => [(v >> 16) as u8, (v >> 8) as u8, v as u8, 255],
            None => aci::color(aci.unsigned_abs().min(1000) as i32),
        };
        l.lw = if lw >= 0 { lw.min(211) as f32 / 100.0 } else { 0.0 };
    }

    /// Store a raw entity in the current container.
    fn push(&mut self, raw: Raw, block: &mut Option<Block>, section: &str) -> Result<(), LoadError> {
        self.raw_count += 1;
        if self.raw_count > self.caps.max_entities {
            return Err(LoadError::Limit { key: "viewers.max_entities" });
        }
        match (section, block) {
            ("BLOCKS", Some(b)) => b.ents.push(raw),
            ("ENTITIES", _) => self.top.push(raw),
            _ => {}
        }
        Ok(())
    }

    /// Layer, colour, line weight, paper space, invisibility and OCS mirroring.
    fn common(&mut self, pairs: &[Pair<'_>]) -> (u32, ColorSpec, i32, bool, bool) {
        let (mut layer, mut color, mut lw, mut skip, mut mirror) =
            (String::from("0"), ColorSpec::default(), -1, false, false);
        for p in pairs {
            match p.code {
                8 => layer = self.text(&p.val),
                62 => color.aci = p.val.i0().clamp(-1000, 1000) as i32,
                420 => {
                    let v = p.val.i0();
                    color.rgb = Some([(v >> 16) as u8, (v >> 8) as u8, v as u8]);
                }
                370 => lw = p.val.i0().clamp(-3, 211) as i32,
                67 if p.val.i0() == 1 => skip = true,
                60 if p.val.i0() == 1 => skip = true,
                230 => mirror = p.val.f0() < 0.0,
                _ => {}
            }
        }
        (self.layer(&layer), color, lw, skip, mirror)
    }

    fn arrow_size(&self) -> f64 {
        let metric = self.header.measurement == Some(1) || matches!(self.header.insunits, Some(4..=7));
        let a = self.header.dimasz.filter(|v| *v > 0.0).unwrap_or(if metric { 2.5 } else { 0.18 });
        a * self.header.dimscale.filter(|v| *v > 0.0).unwrap_or(1.0)
    }
}

fn first<'a>(pairs: &[Pair<'a>], code: i32) -> Option<Val<'a>> {
    pairs.iter().find(|p| p.code == code).map(|p| p.val)
}

fn num(pairs: &[Pair<'_>], code: i32, default: f64) -> f64 {
    first(pairs, code).and_then(|v| v.f()).unwrap_or(default)
}

fn pt(pairs: &[Pair<'_>], xc: i32) -> Option<P> {
    let x = first(pairs, xc)?.f()?;
    Some([x, num(pairs, xc + 10, 0.0)])
}

/// Every `(x, y)` of groups `xc` / `xc + 10`, in order.
fn pts(pairs: &[Pair<'_>], xc: i32) -> Vec<P> {
    let mut out: Vec<P> = Vec::new();
    for p in pairs {
        if p.code == xc {
            out.push([p.val.f0(), 0.0]);
        } else if p.code == xc + 10
            && let Some(l) = out.last_mut()
        {
            l[1] = p.val.f0();
        }
    }
    out
}

/// A polyline from `(point, bulge)` vertices.
fn bulged(verts: &[(P, f64)], closed: bool) -> Vec<P> {
    let mut out = Vec::with_capacity(verts.len());
    let Some(&(p0, _)) = verts.first() else { return out };
    out.push(p0);
    for w in verts.windows(2) {
        geom::bulge_points(w[0].0, w[1].0, w[0].1, &mut out);
    }
    if closed && verts.len() > 1 {
        let (last, b) = verts[verts.len() - 1];
        if b.abs() > 1e-9 {
            geom::bulge_points(last, p0, b, &mut out);
            out.pop();
        }
    }
    out
}

/// `%%` control codes of TEXT / ATTRIB.
fn text_codes(s: &str) -> String {
    if !s.contains("%%") {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("%%") {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 2..];
        let mut chars = tail.chars();
        match chars.next().map(|c| c.to_ascii_lowercase()) {
            Some('c') => out.push('\u{2300}'),
            Some('d') => out.push('°'),
            Some('p') => out.push('±'),
            Some('%') => out.push('%'),
            Some('u' | 'o' | 'k') => {}
            Some(c) if c.is_ascii_digit() => {
                let digits: String = tail.chars().take(3).take_while(char::is_ascii_digit).collect();
                if let Some(ch) = digits.parse::<u32>().ok().and_then(char::from_u32).filter(|c| !c.is_control()) {
                    out.push(ch);
                }
                rest = &tail[digits.len()..];
                continue;
            }
            Some(_) => {
                out.push_str("%%");
                rest = tail;
                continue;
            }
            None => {
                out.push_str("%%");
                rest = tail;
                continue;
            }
        }
        rest = chars.as_str();
    }
    out.push_str(rest);
    out
}

/// MTEXT with its inline formatting removed (`\P` → new line, stacked `\Sa^b;` → `a/b`).
pub(super) fn mtext_plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\\' => match it.next() {
                Some('P' | 'n') => out.push('\n'),
                Some('~') => out.push('\u{a0}'),
                Some(c @ ('\\' | '{' | '}')) => out.push(c),
                Some('L' | 'l' | 'O' | 'o' | 'K' | 'k' | 'N' | 'X') => {}
                Some('S') => {
                    for c in it.by_ref() {
                        match c {
                            ';' => break,
                            '^' | '#' | '/' => out.push('/'),
                            c => out.push(c),
                        }
                    }
                }
                Some('A' | 'H' | 'W' | 'Q' | 'T' | 'C' | 'c' | 'F' | 'f' | 'p') => {
                    for c in it.by_ref() {
                        if c == ';' {
                            break;
                        }
                    }
                }
                Some(c) => out.push(c),
                None => {}
            },
            '{' | '}' => {}
            '^' => match it.peek() {
                Some('I') => {
                    it.next();
                    out.push(' ');
                }
                Some('J') => {
                    it.next();
                    out.push('\n');
                }
                Some(' ') => {
                    it.next();
                    out.push('^');
                }
                _ => out.push('^'),
            },
            c => out.push(c),
        }
    }
    out
}

/// Wrap `text` to `width` drawing units at cap height `h` (approximate glyph widths).
fn wrap(text: &str, width: f64, h: f64) -> String {
    if width.is_nan() || h.is_nan() || width <= 0.0 || h <= 0.0 {
        return text.to_string();
    }
    let per_line = (width / (h * 0.62)).floor();
    if per_line < 4.0 {
        return text.to_string();
    }
    let max = per_line as usize;
    let mut out = String::with_capacity(text.len());
    for (k, para) in text.split('\n').enumerate() {
        if k > 0 {
            out.push('\n');
        }
        let mut len = 0;
        for (j, word) in para.split(' ').enumerate() {
            let wl = word.chars().count();
            if j > 0 {
                if len + 1 + wl > max && len > 0 {
                    out.push('\n');
                    len = 0;
                } else {
                    out.push(' ');
                    len += 1;
                }
            }
            out.push_str(word);
            len += wl;
        }
    }
    out
}

/// A POLYLINE being read (its VERTEX records follow until SEQEND).
struct PolyBuilder {
    pairs_common: (u32, ColorSpec, i32, bool, bool),
    flags: i64,
    m: usize,
    n: usize,
    verts: Vec<(P, f64, i64, [i64; 4])>,
}

impl PolyBuilder {
    fn finish(self) -> Vec<Geo> {
        let mut out = Vec::new();
        if self.flags & 64 != 0 {
            // Polyface mesh: positions (flag 64 set), then face records (flag 128 only).
            let pos: Vec<P> = self.verts.iter().filter(|v| v.2 & 64 != 0).map(|v| v.0).collect();
            for v in self.verts.iter().filter(|v| v.2 & 128 != 0 && v.2 & 64 == 0) {
                let face: Vec<P> =
                    v.3.iter()
                        .filter(|&&i| i != 0)
                        .filter_map(|&i| pos.get((i.unsigned_abs() as usize).wrapping_sub(1)).copied())
                        .collect();
                if face.len() >= 2 {
                    out.push(Geo::Poly { pts: face, closed: true });
                }
            }
        } else if self.flags & 16 != 0 && self.m > 0 && self.n > 0 && self.m.saturating_mul(self.n) == self.verts.len()
        {
            // M × N mesh: its rows and columns.
            let at = |i: usize, j: usize| self.verts[i * self.n + j].0;
            let (cm, cn) = (self.flags & 1 != 0, self.flags & 32 != 0);
            for i in 0..self.m {
                out.push(Geo::Poly { pts: (0..self.n).map(|j| at(i, j)).collect(), closed: cn });
            }
            for j in 0..self.n {
                out.push(Geo::Poly { pts: (0..self.m).map(|i| at(i, j)).collect(), closed: cm });
            }
        } else {
            let closed = self.flags & 1 != 0;
            let verts: Vec<(P, f64)> = self.verts.iter().filter(|v| v.2 & 16 == 0).map(|v| (v.0, v.1)).collect();
            if !verts.is_empty() {
                out.push(Geo::Poly { pts: bulged(&verts, closed), closed });
            }
        }
        out
    }
}

/// Parse a DXF file (ASCII or binary).
pub fn parse(data: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<Scene2D, LoadError> {
    let mut r = Reader::new(data).map_err(LoadError::Malformed)?;
    let mut ld = Loader {
        caps,
        header: Header::default(),
        dec: Decoder { legacy: None },
        layers: Vec::new(),
        layer_ix: HashMap::new(),
        blocks: Vec::new(),
        block_ix: HashMap::new(),
        top: Vec::new(),
        raw_count: 0,
        skipped: BTreeMap::new(),
        paper: 0,
    };
    ld.layer("0");
    let mut section = String::new();
    let mut block: Option<Block> = None;
    let mut block_name = String::new();
    let mut poly: Option<PolyBuilder> = None;
    let mut pairs: Vec<Pair<'_>> = Vec::new();
    let mut records = 0u64;
    let mut saw_section = false;
    loop {
        records += 1;
        if records.is_multiple_of(4096) {
            ctl.check()?;
        }
        let Some(p) = r.next().map_err(LoadError::Malformed)? else { break };
        if p.code != 0 {
            if !saw_section && records > 64 {
                return Err(LoadError::Malformed("no DXF sections".into()));
            }
            continue;
        }
        let kind = p.val.key();
        pairs.clear();
        while let Some(q) = r.peek().map_err(LoadError::Malformed)? {
            if q.code == 0 {
                break;
            }
            pairs.push(q);
            r.next().map_err(LoadError::Malformed)?;
            if pairs.len() > MAX_RECORD_PAIRS {
                return Err(LoadError::Malformed("record too long".into()));
            }
        }
        // A POLYLINE's vertices end with SEQEND (or, in damaged files, the next entity).
        if let Some(pb) = poly.take() {
            match kind.as_str() {
                "VERTEX" => {
                    let mut pb = pb;
                    let mut idx = [0i64; 4];
                    for (k, c) in (71..=74).enumerate() {
                        idx[k] = first(&pairs, c).map(|v| v.i0()).unwrap_or(0);
                    }
                    let v = (
                        pt(&pairs, 10).unwrap_or([0.0, 0.0]),
                        num(&pairs, 42, 0.0),
                        first(&pairs, 70).map(|v| v.i0()).unwrap_or(0),
                        idx,
                    );
                    pb.verts.push(v);
                    ld.raw_count += 1;
                    if ld.raw_count > caps.max_entities {
                        return Err(LoadError::Limit { key: "viewers.max_entities" });
                    }
                    poly = Some(pb);
                    continue;
                }
                _ => {
                    let (layer, color, lw, skip, mirror) = pb.pairs_common;
                    for geo in pb.finish() {
                        if !skip {
                            ld.push(Raw { layer, color, lw, mirror, geo }, &mut block, &section)?;
                        }
                    }
                    if kind == "SEQEND" {
                        continue;
                    }
                }
            }
        }
        match kind.as_str() {
            "SECTION" => {
                saw_section = true;
                section = first(&pairs, 2).map(|v| v.key()).unwrap_or_default();
                if section == "HEADER" {
                    ld.header(&pairs);
                }
                continue;
            }
            "ENDSEC" => {
                section.clear();
                continue;
            }
            "EOF" => break,
            _ => {}
        }
        if !saw_section {
            return Err(LoadError::Malformed("no DXF sections".into()));
        }
        match section.as_str() {
            "TABLES" if kind == "LAYER" => ld.layer_entry(&pairs),
            "BLOCKS" if kind == "BLOCK" => {
                block_name = first(&pairs, 2).map(|v| ld.text(&v)).unwrap_or_default().trim().to_uppercase();
                block = Some(Block { base: pt(&pairs, 10).unwrap_or([0.0, 0.0]), ents: Vec::new() });
            }
            "BLOCKS" if kind == "ENDBLK" => {
                if let Some(b) = block.take() {
                    ld.block_ix.insert(std::mem::take(&mut block_name), ld.blocks.len());
                    ld.blocks.push(b);
                }
            }
            "BLOCKS" | "ENTITIES" => {
                if kind == "POLYLINE" {
                    poly = Some(PolyBuilder {
                        pairs_common: ld.common(&pairs),
                        flags: num(&pairs, 70, 0.0) as i64,
                        m: num(&pairs, 71, 0.0).clamp(0.0, 1e6) as usize,
                        n: num(&pairs, 72, 0.0).clamp(0.0, 1e6) as usize,
                        verts: Vec::new(),
                    });
                    continue;
                }
                entity(&mut ld, &kind, &pairs, &mut block, &section)?;
            }
            _ => {}
        }
    }
    if !saw_section {
        return Err(LoadError::Malformed("no DXF sections".into()));
    }
    if let Some(pb) = poly.take() {
        let (layer, color, lw, skip, mirror) = pb.pairs_common;
        for geo in pb.finish() {
            if !skip {
                ld.push(Raw { layer, color, lw, mirror, geo }, &mut block, &section)?;
            }
        }
    }
    ctl.check()?;
    build(ld, r.is_binary(), caps, ctl)
}

/// One entity record of BLOCKS / ENTITIES.
fn entity(
    ld: &mut Loader<'_>,
    kind: &str,
    pairs: &[Pair<'_>],
    block: &mut Option<Block>,
    section: &str,
) -> Result<(), LoadError> {
    let mut geos: Vec<Geo> = Vec::new();
    match kind {
        "LINE" => {
            let a = pt(pairs, 10).unwrap_or([0.0, 0.0]);
            let b = pt(pairs, 11).unwrap_or(a);
            geos.push(Geo::Poly { pts: vec![a, b], closed: false });
        }
        "CIRCLE" => {
            let r = num(pairs, 40, 0.0).abs();
            geos.push(Geo::Arc { c: pt(pairs, 10).unwrap_or([0.0, 0.0]), r, start: 0.0, sweep: TAU });
        }
        "ARC" => {
            let r = num(pairs, 40, 0.0).abs();
            let s = num(pairs, 50, 0.0).to_radians();
            let e = num(pairs, 51, 360.0).to_radians();
            let mut sweep = (e - s).rem_euclid(TAU);
            if sweep < 1e-12 {
                sweep = TAU;
            }
            geos.push(Geo::Arc { c: pt(pairs, 10).unwrap_or([0.0, 0.0]), r, start: s, sweep });
        }
        "ELLIPSE" => {
            let c = pt(pairs, 10).unwrap_or([0.0, 0.0]);
            let major = pt(pairs, 11).unwrap_or([1.0, 0.0]);
            let ratio = num(pairs, 40, 1.0).clamp(1e-6, 1.0);
            let (p0, p1) = (num(pairs, 41, 0.0), num(pairs, 42, TAU));
            let full = ((p1 - p0).abs() - TAU).abs() < 1e-9 || (p1 - p0).abs() < 1e-12;
            if major[0].hypot(major[1]) > 0.0 {
                let mut pts = geom::ellipse_points(c, major, ratio, p0, p1);
                if full {
                    pts.pop();
                }
                geos.push(Geo::Poly { pts, closed: full });
            }
        }
        "LWPOLYLINE" => {
            let flags = num(pairs, 70, 0.0) as i64;
            let mut verts: Vec<(P, f64)> = Vec::new();
            for p in pairs {
                match p.code {
                    10 => verts.push(([p.val.f0(), 0.0], 0.0)),
                    20 => {
                        if let Some(v) = verts.last_mut() {
                            v.0[1] = p.val.f0();
                        }
                    }
                    42 => {
                        if let Some(v) = verts.last_mut() {
                            v.1 = p.val.f0();
                        }
                    }
                    _ => {}
                }
            }
            if !verts.is_empty() {
                let closed = flags & 1 != 0;
                geos.push(Geo::Poly { pts: bulged(&verts, closed), closed });
            }
        }
        "SPLINE" => {
            let flags = num(pairs, 70, 0.0) as i64;
            let degree = num(pairs, 71, 3.0).clamp(0.0, 64.0) as usize;
            let knots: Vec<f64> = pairs.iter().filter(|p| p.code == 40).map(|p| p.val.f0()).collect();
            let weights: Vec<f64> = pairs.iter().filter(|p| p.code == 41).map(|p| p.val.f0()).collect();
            let ctrl = pts(pairs, 10);
            let fit = pts(pairs, 11);
            let closed = flags & 1 != 0;
            let pts = match geom::nurbs_points(degree, &knots, &ctrl, &weights) {
                Some(p) => p,
                None if fit.len() >= 2 => geom::fit_curve(&fit, closed),
                None => ctrl,
            };
            if pts.len() >= 2 {
                geos.push(Geo::Poly { pts, closed: false });
            }
        }
        "TEXT" | "ATTRIB" => {
            if kind == "ATTRIB" && num(pairs, 70, 0.0) as i64 & 1 != 0 {
                return Ok(());
            }
            let raw = first(pairs, 1).map(|v| ld.text(&v)).unwrap_or_default();
            let text = text_codes(&raw);
            let (h72, v73) = (num(pairs, 72, 0.0) as i64, num(pairs, if kind == "TEXT" { 73 } else { 74 }, 0.0) as i64);
            let (ha, mut va) = match h72 {
                1 => (HAlign::Center, VAlign::Baseline),
                2 => (HAlign::Right, VAlign::Baseline),
                4 => (HAlign::Center, VAlign::Middle),
                _ => (HAlign::Left, VAlign::Baseline),
            };
            if h72 != 4 {
                va = match v73 {
                    1 => VAlign::Bottom,
                    2 => VAlign::Middle,
                    3 => VAlign::Top,
                    _ => va,
                };
            }
            let p10 = pt(pairs, 10).unwrap_or([0.0, 0.0]);
            let at = if (h72 != 0 && h72 != 3 && h72 != 5) || v73 != 0 { pt(pairs, 11).unwrap_or(p10) } else { p10 };
            let h = num(pairs, 40, 1.0).abs();
            if !text.trim().is_empty() {
                geos.push(Geo::Text { at, h, rot: num(pairs, 50, 0.0).to_radians(), text, ha, va });
            }
        }
        "MTEXT" => {
            let mut raw = Vec::new();
            for p in pairs.iter().filter(|p| p.code == 3) {
                raw.extend_from_slice(p.val.bytes());
            }
            if let Some(v) = first(pairs, 1) {
                raw.extend_from_slice(v.bytes());
            }
            let h = num(pairs, 40, 1.0).abs();
            let text = wrap(&mtext_plain(&ld.dec.text(&raw)), num(pairs, 41, 0.0), h);
            let att = num(pairs, 71, 1.0) as i64;
            let ha = match (att - 1).rem_euclid(3) {
                1 => HAlign::Center,
                2 => HAlign::Right,
                _ => HAlign::Left,
            };
            let va = match att {
                4..=6 => VAlign::Middle,
                7..=9 => VAlign::Bottom,
                _ => VAlign::Top,
            };
            let rot = match pt(pairs, 11) {
                Some(d) if d[0] != 0.0 || d[1] != 0.0 => d[1].atan2(d[0]),
                _ => num(pairs, 50, 0.0).to_radians(),
            };
            if !text.trim().is_empty() {
                geos.push(Geo::Text { at: pt(pairs, 10).unwrap_or([0.0, 0.0]), h, rot, text, ha, va });
            }
        }
        "INSERT" => {
            let name = first(pairs, 2).map(|v| ld.text(&v)).unwrap_or_default().trim().to_uppercase();
            geos.push(Geo::Insert(Box::new(Insert {
                block: name,
                at: pt(pairs, 10).unwrap_or([0.0, 0.0]),
                sx: num(pairs, 41, 1.0),
                sy: num(pairs, 42, 1.0),
                rot: num(pairs, 50, 0.0).to_radians(),
                cols: num(pairs, 70, 1.0).clamp(1.0, 65535.0) as u32,
                rows: num(pairs, 71, 1.0).clamp(1.0, 65535.0) as u32,
                cs: num(pairs, 44, 0.0),
                rs: num(pairs, 45, 0.0),
            })));
        }
        "DIMENSION" => {
            let name = first(pairs, 2).map(|v| ld.text(&v)).unwrap_or_default().trim().to_uppercase();
            if !name.is_empty() {
                geos.push(Geo::Dim { block: name });
            }
        }
        "SOLID" | "TRACE" => {
            let a = pt(pairs, 10).unwrap_or([0.0, 0.0]);
            let b = pt(pairs, 11).unwrap_or(a);
            let c = pt(pairs, 12).unwrap_or(b);
            let d = pt(pairs, 13).unwrap_or(c);
            // Corner order is 1, 2, 4, 3.
            let mut quad = vec![a, b, d, c];
            quad.dedup();
            let tris = geom::triangulate(std::slice::from_ref(&quad));
            geos.push(Geo::Fill { loops: vec![quad], tris, hatch: false });
        }
        "3DFACE" => {
            let a = pt(pairs, 10).unwrap_or([0.0, 0.0]);
            let b = pt(pairs, 11).unwrap_or(a);
            let c = pt(pairs, 12).unwrap_or(b);
            let d = pt(pairs, 13).unwrap_or(c);
            let hidden = num(pairs, 70, 0.0) as i64;
            if hidden & 15 == 0 {
                geos.push(Geo::Poly { pts: vec![a, b, c, d], closed: true });
            } else {
                for (k, (p, q)) in [(a, b), (b, c), (c, d), (d, a)].into_iter().enumerate() {
                    if hidden & (1 << k) == 0 && p != q {
                        geos.push(Geo::Poly { pts: vec![p, q], closed: false });
                    }
                }
            }
        }
        "POINT" => geos.push(Geo::Point(pt(pairs, 10).unwrap_or([0.0, 0.0]))),
        "LEADER" => {
            let v = pts(pairs, 10);
            if v.len() >= 2 {
                if num(pairs, 71, 1.0) as i64 != 0 {
                    let (tip, next) = (v[0], v[1]);
                    let len = (next[0] - tip[0]).hypot(next[1] - tip[1]);
                    let size = ld.arrow_size().min(len / 2.0);
                    if size > 0.0 && len > 0.0 {
                        let d = [(next[0] - tip[0]) / len, (next[1] - tip[1]) / len];
                        let base = [tip[0] + d[0] * size, tip[1] + d[1] * size];
                        let n = [-d[1] * size / 6.0, d[0] * size / 6.0];
                        let tri = vec![tip, [base[0] + n[0], base[1] + n[1]], [base[0] - n[0], base[1] - n[1]]];
                        geos.push(Geo::Fill { tris: tri.clone(), loops: vec![tri], hatch: false });
                    }
                }
                geos.push(Geo::Poly { pts: v, closed: false });
            }
        }
        "HATCH" => {
            if let Some(g) = hatch(pairs) {
                geos.push(g);
            }
        }
        "SEQEND" | "ATTDEF" | "VERTEX" | "VIEWPORT" | "ENDBLK" | "BLOCK" => {}
        other => {
            let name: String = other.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(32).collect();
            *ld.skipped.entry(name).or_default() += 1;
            return Ok(());
        }
    }
    if geos.is_empty() {
        return Ok(());
    }
    let (layer, color, lw, skip, mirror) = ld.common(pairs);
    if skip {
        if section == "ENTITIES" {
            ld.paper += 1;
        }
        return Ok(());
    }
    // World-coordinate entities ignore the extrusion's mirroring.
    let ocs =
        matches!(kind, "CIRCLE" | "ARC" | "LWPOLYLINE" | "TEXT" | "ATTRIB" | "INSERT" | "SOLID" | "TRACE" | "HATCH");
    for geo in geos {
        ld.push(Raw { layer, color, lw, mirror: mirror && ocs, geo }, block, section)?;
    }
    Ok(())
}

/// The boundary of a HATCH (solid or pattern).
fn hatch(pairs: &[Pair<'_>]) -> Option<Geo> {
    let solid = first(pairs, 70).map(|v| v.i0()) == Some(1);
    let start = pairs.iter().position(|p| p.code == 91)?;
    let n_paths = pairs[start].val.i0().clamp(0, 100_000) as usize;
    let mut i = start + 1;
    let mut loops: Vec<Vec<P>> = Vec::new();
    let at = |i: usize| pairs.get(i).map(|p| p.code);
    for _ in 0..n_paths {
        // 92: path type flags.
        while i < pairs.len() && pairs[i].code != 92 {
            if matches!(pairs[i].code, 75 | 76 | 98) {
                break;
            }
            i += 1;
        }
        if at(i) != Some(92) {
            break;
        }
        let flags = pairs[i].val.i0();
        i += 1;
        let mut lp: Vec<P> = Vec::new();
        if flags & 2 != 0 {
            let mut verts: Vec<(P, f64)> = Vec::new();
            while let Some(c) = at(i) {
                match c {
                    72 | 73 | 93 => {}
                    10 => verts.push(([pairs[i].val.f0(), 0.0], 0.0)),
                    20 => {
                        if let Some(v) = verts.last_mut() {
                            v.0[1] = pairs[i].val.f0();
                        }
                    }
                    42 => {
                        if let Some(v) = verts.last_mut() {
                            v.1 = pairs[i].val.f0();
                        }
                    }
                    _ => break,
                }
                i += 1;
            }
            lp = bulged(&verts, true);
            if lp.len() > 1 && lp.first() == lp.last() {
                lp.pop();
            }
        } else {
            let n_edges = if at(i) == Some(93) {
                i += 1;
                pairs[i - 1].val.i0().clamp(0, 1_000_000) as usize
            } else {
                0
            };
            for _ in 0..n_edges {
                if at(i) != Some(72) {
                    break;
                }
                let ty = pairs[i].val.i0();
                i += 1;
                // The edge's groups, up to the next edge / the path's end.
                let mut f: HashMap<i32, f64> = HashMap::new();
                let (mut knots, mut ctrl, mut weights, mut fit) =
                    (Vec::new(), Vec::<P>::new(), Vec::new(), Vec::<P>::new());
                while let Some(c) = at(i) {
                    if matches!(c, 72 | 92 | 75 | 76 | 98) {
                        break;
                    }
                    if c == 97 {
                        // A spline's fit-point count, or the path's source-object count.
                        let fit_follows =
                            ty == 4 && (at(i + 1) == Some(11) || (pairs[i].val.i0() == 0 && at(i + 1) == Some(97)));
                        if !fit_follows {
                            break;
                        }
                    }
                    let v = pairs[i].val.f0();
                    match (ty, c) {
                        (4, 40) => knots.push(v),
                        (4, 42) => weights.push(v),
                        (4, 10) => ctrl.push([v, 0.0]),
                        (4, 20) => {
                            if let Some(p) = ctrl.last_mut() {
                                p[1] = v;
                            }
                        }
                        (4, 11) => fit.push([v, 0.0]),
                        (4, 21) => {
                            if let Some(p) = fit.last_mut() {
                                p[1] = v;
                            }
                        }
                        _ => {
                            f.entry(c).or_insert(v);
                        }
                    }
                    i += 1;
                }
                let g = |c: i32, d: f64| f.get(&c).copied().unwrap_or(d);
                let prev = lp.last().copied();
                let mut seg: Vec<P> = match ty {
                    1 => vec![[g(10, 0.0), g(20, 0.0)], [g(11, 0.0), g(21, 0.0)]],
                    2 => {
                        let (c, r) = ([g(10, 0.0), g(20, 0.0)], g(40, 0.0).abs());
                        let (s, e) = (g(50, 0.0).to_radians(), g(51, 360.0).to_radians());
                        let sweep = {
                            let w = (e - s).rem_euclid(TAU);
                            if w < 1e-12 { TAU } else { w }
                        };
                        let ccw = super::arc_points(c, r, s, sweep, 48);
                        let cw = super::arc_points(c, r, -s, -sweep, 48);
                        pick(ccw, cw, g(73, 1.0) != 0.0, prev)
                    }
                    3 => {
                        let (c, major, ratio) =
                            ([g(10, 0.0), g(20, 0.0)], [g(11, 1.0), g(21, 0.0)], g(40, 1.0).clamp(1e-6, 1.0));
                        let (s, e) = (g(50, 0.0).to_radians(), g(51, 360.0).to_radians());
                        let ccw = geom::ellipse_points(c, major, ratio, s, e);
                        let mut cw = geom::ellipse_points(c, major, ratio, -e, -s);
                        cw.reverse();
                        pick(ccw, cw, g(73, 1.0) != 0.0, prev)
                    }
                    4 => {
                        let degree = g(94, 3.0).clamp(0.0, 64.0) as usize;
                        match geom::nurbs_points(degree, &knots, &ctrl, &weights) {
                            Some(p) => p,
                            None if fit.len() >= 2 => geom::fit_curve(&fit, false),
                            None => ctrl,
                        }
                    }
                    _ => Vec::new(),
                };
                if let (Some(p), Some(q)) = (prev, seg.first())
                    && (p[0] - q[0]).abs() < 1e-9
                    && (p[1] - q[1]).abs() < 1e-9
                {
                    seg.remove(0);
                }
                lp.extend(seg);
            }
            if lp.len() > 1 {
                let (a, b) = (lp[0], lp[lp.len() - 1]);
                if (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9 {
                    lp.pop();
                }
            }
        }
        if lp.len() >= 2 {
            loops.push(lp);
        }
    }
    if loops.is_empty() {
        return None;
    }
    let tris = if solid { geom::triangulate(&loops) } else { Vec::new() };
    Some(Geo::Fill { loops, tris, hatch: true })
}

/// The arc direction of a hatch edge: its flag says counter-clockwise or not, but writers
/// disagree on how clockwise angles are stored; the candidate that starts where the
/// previous edge ended wins.
fn pick(ccw: Vec<P>, cw: Vec<P>, is_ccw: bool, prev: Option<P>) -> Vec<P> {
    let d = |v: &Vec<P>, p: P| v.first().map(|q| (q[0] - p[0]).hypot(q[1] - p[1])).unwrap_or(f64::INFINITY);
    match prev {
        Some(p) if d(&ccw, p) + 1e-9 < d(&cw, p) => ccw,
        Some(p) if d(&cw, p) + 1e-9 < d(&ccw, p) => cw,
        _ => {
            if is_ccw {
                ccw
            } else {
                cw
            }
        }
    }
}

/// The block-expansion context.
#[derive(Clone, Copy)]
struct Ctx {
    m: Affine,
    layer: u32,
    color: Rgba,
    lw: f32,
    depth: u32,
}

struct Expander<'a> {
    layers: &'a [LayerDef],
    blocks: &'a [Block],
    block_ix: &'a HashMap<String, usize>,
    layer0: u32,
    out: Vec<Entity>,
    limit: usize,
    max_depth: u32,
    work: u64,
    work_cap: u64,
    stack: Vec<usize>,
    truncated: bool,
    cycles: u32,
    too_deep: u32,
    missing: u32,
}

impl Expander<'_> {
    fn full(&self) -> bool {
        self.truncated
    }

    fn resolve(&self, raw: &Raw, ctx: &Ctx) -> (u32, Rgba, f32) {
        let layer = if raw.layer == self.layer0 && ctx.depth > 0 { ctx.layer } else { raw.layer };
        let ld = self.layers.get(layer as usize);
        let color = match (raw.color.rgb, raw.color.aci) {
            (Some([r, g, b]), _) => [r, g, b, 255],
            (None, 0) => ctx.color,
            (None, 1..=255) => aci::color(raw.color.aci),
            _ => ld.map_or(INK, |l| l.color),
        };
        let lw = match raw.lw {
            -1 => ld.map_or(0.0, |l| l.lw),
            -2 => ctx.lw,
            v if v >= 0 => v as f32 / 100.0,
            _ => 0.0,
        };
        (layer, color, lw)
    }

    fn put(&mut self, layer: u32, color: Rgba, weight_mm: f32, shape: Shape) {
        if self.out.len() >= self.limit {
            self.truncated = true;
            return;
        }
        self.out.push(Entity { layer, color, weight_mm, shape });
    }

    fn emit(&mut self, raw: &Raw, ctx: &Ctx, ctl: &LoadCtl<'_>) -> Result<(), LoadError> {
        if self.full() {
            return Ok(());
        }
        self.work += 1;
        if self.work.is_multiple_of(4096) {
            ctl.check()?;
        }
        if self.work > self.work_cap {
            self.truncated = true;
            return Ok(());
        }
        let m = if raw.mirror { ctx.m.then(&Affine::scale(-1.0, 1.0)) } else { ctx.m };
        let (layer, color, lw) = self.resolve(raw, ctx);
        match &raw.geo {
            Geo::Poly { pts, closed } => {
                let points: Vec<P> = pts.iter().map(|p| m.apply(*p)).collect();
                if points.iter().all(|p| p[0].is_finite() && p[1].is_finite()) {
                    self.put(layer, color, lw, Shape::Polyline { points, closed: *closed });
                }
            }
            Geo::Arc { c, r, start, sweep } => match m.similarity() {
                Some((s, rot, mir)) => {
                    let (start, sweep) = if mir { (rot - start, -sweep) } else { (start + rot, *sweep) };
                    let center = m.apply(*c);
                    if center[0].is_finite() && center[1].is_finite() && (r * s).is_finite() {
                        self.put(layer, color, lw, Shape::Arc { center, radius: r * s, start, sweep });
                    }
                }
                None => {
                    let full = sweep.abs() >= TAU - 1e-9;
                    let mut points: Vec<P> =
                        super::arc_points(*c, *r, *start, *sweep, 96).into_iter().map(|p| m.apply(p)).collect();
                    if full {
                        points.pop();
                    }
                    if points.iter().all(|p| p[0].is_finite() && p[1].is_finite()) {
                        self.put(layer, color, lw, Shape::Polyline { points, closed: full });
                    }
                }
            },
            Geo::Text { at, h, rot, text, ha, va } => {
                let d = m.apply_v([rot.cos(), rot.sin()]);
                let at = m.apply(*at);
                let height = h * m.scale_factor();
                if at[0].is_finite() && at[1].is_finite() && height.is_finite() {
                    let shape =
                        Shape::Text { at, height, rotation: d[1].atan2(d[0]), text: text.clone(), h: *ha, v: *va };
                    self.put(layer, color, lw, shape);
                }
            }
            Geo::Fill { loops, tris, hatch } => {
                let loops: Vec<Vec<P>> = loops.iter().map(|l| l.iter().map(|p| m.apply(*p)).collect()).collect();
                let tris: Vec<P> = tris.iter().map(|p| m.apply(*p)).collect();
                if loops.iter().flatten().all(|p| p[0].is_finite() && p[1].is_finite()) {
                    self.put(layer, color, lw, Shape::Fill { loops, tris, hatch: *hatch });
                }
            }
            Geo::Point(p) => {
                let at = m.apply(*p);
                if at[0].is_finite() && at[1].is_finite() {
                    self.put(layer, color, lw, Shape::Point { at });
                }
            }
            Geo::Dim { block } => {
                let child = Ctx { m, layer, color, lw, depth: ctx.depth + 1 };
                self.block(block, &child, ctl)?;
            }
            Geo::Insert(ins) => {
                let child_base = Ctx { m, layer, color, lw, depth: ctx.depth + 1 };
                for row in 0..ins.rows {
                    for col in 0..ins.cols {
                        if self.full() {
                            return Ok(());
                        }
                        let Some(&bi) = self.block_ix.get(&ins.block) else {
                            self.missing += 1;
                            return Ok(());
                        };
                        let base = self.blocks[bi].base;
                        let local = Affine::translate(ins.at[0], ins.at[1])
                            .then(&Affine::rotate(ins.rot))
                            .then(&Affine::translate(col as f64 * ins.cs, row as f64 * ins.rs))
                            .then(&Affine::scale(ins.sx, ins.sy))
                            .then(&Affine::translate(-base[0], -base[1]));
                        let cm = m.then(&local);
                        if !cm.is_finite() {
                            continue;
                        }
                        self.work += 1;
                        if self.work > self.work_cap {
                            self.truncated = true;
                            return Ok(());
                        }
                        if self.work.is_multiple_of(4096) {
                            ctl.check()?;
                        }
                        let child = Ctx { m: cm, ..child_base };
                        self.block(&ins.block, &child, ctl)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Draw block `name` in `ctx` (its depth already counts this level).
    fn block(&mut self, name: &str, ctx: &Ctx, ctl: &LoadCtl<'_>) -> Result<(), LoadError> {
        let Some(&bi) = self.block_ix.get(name) else {
            self.missing += 1;
            return Ok(());
        };
        if self.stack.contains(&bi) {
            self.cycles += 1;
            return Ok(());
        }
        if ctx.depth > self.max_depth {
            self.too_deep += 1;
            return Ok(());
        }
        self.stack.push(bi);
        let blocks = self.blocks;
        for raw in &blocks[bi].ents {
            if self.full() {
                break;
            }
            self.emit(raw, ctx, ctl)?;
        }
        self.stack.pop();
        Ok(())
    }
}

fn units_name(u: i64) -> &'static str {
    match u {
        1 => "in",
        2 => "ft",
        3 => "mi",
        4 => "mm",
        5 => "cm",
        6 => "m",
        7 => "km",
        8 => "µin",
        9 => "mil",
        10 => "yd",
        11 => "Å",
        12 => "nm",
        13 => "µm",
        14 => "dm",
        15 => "dam",
        16 => "hm",
        17 => "Gm",
        18 => "AU",
        19 => "ly",
        20 => "pc",
        _ => "",
    }
}

/// A short number for the facts (`12.5`, `1200`, `0.0035`).
pub fn short_num(v: f64) -> String {
    if !v.is_finite() {
        return "–".into();
    }
    let a = v.abs();
    let s = if a >= 1000.0 {
        format!("{v:.0}")
    } else if a >= 1.0 {
        format!("{v:.2}")
    } else {
        format!("{v:.4}")
    };
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

/// Pass two: expand, bound, bin and describe.
fn build(ld: Loader<'_>, binary: bool, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<Scene2D, LoadError> {
    let layer0 = ld.layer_ix.get("0").copied().unwrap_or(0);
    let limit = usize::try_from(caps.max_entities).unwrap_or(usize::MAX);
    let mut ex = Expander {
        layers: &ld.layers,
        blocks: &ld.blocks,
        block_ix: &ld.block_ix,
        layer0,
        out: Vec::with_capacity(ld.top.len().min(1 << 20)),
        limit,
        max_depth: MAX_NESTING.min(caps.max_depth.max(1)),
        work: 0,
        work_cap: caps.max_entities.saturating_mul(4).max(4096),
        stack: Vec::new(),
        truncated: false,
        cycles: 0,
        too_deep: 0,
        missing: 0,
    };
    let top = Ctx { m: Affine::IDENTITY, layer: layer0, color: INK, lw: 0.0, depth: 0 };
    for raw in &ld.top {
        if ex.full() {
            break;
        }
        ex.emit(raw, &top, ctl)?;
    }
    ctl.check()?;
    let (entities, truncated, cycles, too_deep, missing) = (ex.out, ex.truncated, ex.cycles, ex.too_deep, ex.missing);

    let mut layers: Vec<Layer> = ld
        .layers
        .iter()
        .map(|l| Layer {
            name: l.name.clone(),
            color: l.color,
            visible: l.on && !l.frozen,
            frozen: l.frozen,
            entities: 0,
        })
        .collect();
    for e in &entities {
        if let Some(l) = layers.get_mut(e.layer as usize) {
            l.entities = l.entities.saturating_add(1);
        }
    }

    // Bounds: the entities (text by its anchor), falling back to $EXTMIN / $EXTMAX.
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for e in &entities {
        let bx = match &e.shape {
            Shape::Text { at, height, .. } => [at[0], at[1], at[0] + height, at[1] + height],
            s => super::shape_box(s),
        };
        b = [b[0].min(bx[0]), b[1].min(bx[1]), b[2].max(bx[2]), b[3].max(bx[3])];
    }
    let mut bounds = b[0].is_finite().then_some([[b[0], b[1]], [b[2], b[3]]]);
    if bounds.is_none()
        && let (Some(lo), Some(hi)) = (ld.header.extmin, ld.header.extmax)
        && lo[0] < hi[0]
        && lo[1] < hi[1]
        && lo.iter().chain(&hi).all(|v| v.is_finite() && v.abs() < 1e19)
    {
        bounds = Some([lo, hi]);
    }
    if entities.is_empty() {
        bounds = None;
    }
    let index = SpatialIndex::build(&entities, bounds);

    let mut s = Scene2D::empty(Format::Dxf);
    s.units = ld.header.insunits.map(units_name).unwrap_or("").to_string();
    let f = &mut s.facts;
    let ver = &ld.header.acadver;
    if !ver.is_empty() {
        let v = clean(ver);
        f.push((
            tr!("viewer-cad-fact-version").to_string(),
            match super::acad_version(&v) {
                Some(name) => format!("{name} ({v})"),
                None => v,
            },
        ));
    }
    f.push((
        tr!("viewer-cad-fact-encoding").to_string(),
        if binary { tr!("viewer-cad-binary").to_string() } else { tr!("viewer-cad-ascii").to_string() },
    ));
    if !ld.header.codepage.is_empty() && ver.as_str() < "AC1021" {
        f.push((tr!("viewer-cad-fact-codepage").to_string(), clean(&ld.header.codepage)));
    }
    f.push((
        tr!("viewer-cad-fact-units").to_string(),
        if s.units.is_empty() { tr!("viewer-cad-unitless").to_string() } else { s.units.clone() },
    ));
    if let Some([lo, hi]) = bounds {
        f.push((
            tr!("viewer-cad-fact-extents").to_string(),
            format!("{} × {} {}", short_num(hi[0] - lo[0]), short_num(hi[1] - lo[1]), s.units).trim_end().to_string(),
        ));
    }
    f.push((tr!("viewer-cad-fact-layers").to_string(), layers.len().to_string()));
    let user_blocks = ld.block_ix.keys().filter(|k| !k.starts_with('*')).count();
    f.push((tr!("viewer-cad-fact-blocks").to_string(), user_blocks.to_string()));
    f.push((tr!("viewer-cad-fact-entities").to_string(), entities.len().to_string()));

    let w = &mut s.warnings;
    if truncated {
        w.push(tr!("viewer-cad-warn-truncated", count = entities.len() as u64).to_string());
    }
    if cycles > 0 {
        w.push(tr!("viewer-cad-warn-cycle", count = cycles as u64).to_string());
    }
    if too_deep > 0 {
        w.push(tr!("viewer-cad-warn-depth", count = too_deep as u64, depth = ex.max_depth as u64).to_string());
    }
    if missing > 0 {
        w.push(tr!("viewer-cad-warn-missing-block", count = missing as u64).to_string());
    }
    if !ld.skipped.is_empty() {
        let total: u64 = ld.skipped.values().map(|&v| v as u64).sum();
        let kinds: Vec<&str> = ld.skipped.keys().take(6).map(String::as_str).collect();
        w.push(tr!("viewer-cad-warn-skipped", count = total, kinds = kinds.join(", ")).to_string());
    }
    if ld.paper > 0 {
        w.push(tr!("viewer-cad-warn-hidden", count = ld.paper as u64).to_string());
    }
    s.layers = std::mem::take(&mut layers);
    s.entities = entities;
    s.bounds = bounds;
    s.index = index;
    Ok(s)
}
