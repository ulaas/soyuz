//! BitTorrent metainfo (BEP 3, v2 BEP 52, hybrid) over an own bencode reader.
//!
//! The reader borrows from the input (no copies of strings), checks every string length
//! against the bytes that are left before slicing, caps nesting at
//! `min(64, [viewers] max_depth)` and the number of values at `max_entities`. The v1 info
//! hash is the SHA-1 of the raw `info` dictionary bytes as they appear in the file; v2 is
//! their SHA-256.

use std::collections::BTreeMap;
use std::ops::Range;

use sha1::Sha1;
use sha2::{Digest, Sha256};

use super::{InfoDoc, InfoNode, InfoRow, InfoSection, SectionKind, Tone, clean_max, clean_text, hex_plain};
use crate::formats::{Caps, Format, LoadCtl, LoadError};

/// Deepest bencode nesting followed, whatever `[viewers] max_depth` says.
pub const MAX_DEPTH: u32 = 64;

/// A bencode value borrowing from the input.
#[derive(Clone, Debug, PartialEq)]
pub enum Value<'a> {
    Int(i64),
    Bytes(&'a [u8]),
    List(Vec<Value<'a>>),
    /// Entries in file order, and the dictionary's byte range in the input.
    Dict(Vec<(&'a [u8], Value<'a>)>, Range<usize>),
}

impl<'a> Value<'a> {
    pub fn get(&self, key: &str) -> Option<&Value<'a>> {
        match self {
            Value::Dict(e, _) => e.iter().find(|(k, _)| *k == key.as_bytes()).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn int(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            _ => None,
        }
    }

    pub fn bytes(&self) -> Option<&'a [u8]> {
        match self {
            Value::Bytes(b) => Some(b),
            _ => None,
        }
    }

    pub fn list(&self) -> Option<&[Value<'a>]> {
        match self {
            Value::List(l) => Some(l),
            _ => None,
        }
    }

    pub fn str(&self) -> Option<String> {
        self.bytes().map(|b| String::from_utf8_lossy(b).into_owned())
    }
}

/// The bencode reader.
pub struct Reader<'a, 'c> {
    b: &'a [u8],
    pos: usize,
    max_depth: u32,
    nodes: u64,
    max_nodes: u64,
    ctl: &'c LoadCtl<'c>,
}

fn bad(why: &str) -> LoadError {
    LoadError::Malformed(why.to_string())
}

impl<'a, 'c> Reader<'a, 'c> {
    pub fn new(b: &'a [u8], caps: &Caps, ctl: &'c LoadCtl<'c>) -> Self {
        Reader {
            b,
            pos: 0,
            max_depth: caps.max_depth.clamp(1, MAX_DEPTH),
            nodes: 0,
            max_nodes: caps.max_entities.max(1),
            ctl,
        }
    }

    /// Parse one value at the start of the input (trailing bytes are left alone).
    pub fn parse(&mut self) -> Result<Value<'a>, LoadError> {
        self.value(0)
    }

    fn peek(&self) -> Option<u8> {
        self.b.get(self.pos).copied()
    }

    fn value(&mut self, depth: u32) -> Result<Value<'a>, LoadError> {
        if depth >= self.max_depth {
            return Err(LoadError::Limit { key: "viewers.max_depth" });
        }
        self.nodes += 1;
        if self.nodes > self.max_nodes {
            return Err(LoadError::Limit { key: "viewers.max_entities" });
        }
        if self.nodes.is_multiple_of(4096) {
            self.ctl.check()?;
        }
        match self.peek() {
            Some(b'i') => {
                self.pos += 1;
                let end = self.b[self.pos..].iter().take(21).position(|c| *c == b'e').ok_or_else(|| bad("integer"))?;
                let s = std::str::from_utf8(&self.b[self.pos..self.pos + end]).map_err(|_| bad("integer"))?;
                let v: i64 = s.parse().map_err(|_| bad("integer"))?;
                self.pos += end + 1;
                Ok(Value::Int(v))
            }
            Some(b'l') => {
                self.pos += 1;
                let mut out = Vec::new();
                loop {
                    match self.peek() {
                        Some(b'e') => {
                            self.pos += 1;
                            return Ok(Value::List(out));
                        }
                        None => return Err(bad("list")),
                        _ => out.push(self.value(depth + 1)?),
                    }
                }
            }
            Some(b'd') => {
                let start = self.pos;
                self.pos += 1;
                let mut out = Vec::new();
                loop {
                    match self.peek() {
                        Some(b'e') => {
                            self.pos += 1;
                            return Ok(Value::Dict(out, start..self.pos));
                        }
                        None => return Err(bad("dictionary")),
                        _ => {
                            let k = self.string()?;
                            let v = self.value(depth + 1)?;
                            out.push((k, v));
                        }
                    }
                }
            }
            Some(c) if c.is_ascii_digit() => Ok(Value::Bytes(self.string()?)),
            _ => Err(bad("value")),
        }
    }

    fn string(&mut self) -> Result<&'a [u8], LoadError> {
        let rest = &self.b[self.pos..];
        let colon = rest.iter().take(20).position(|c| *c == b':').ok_or_else(|| bad("string"))?;
        let digits = &rest[..colon];
        if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
            return Err(bad("string"));
        }
        let len: u64 = std::str::from_utf8(digits).ok().and_then(|s| s.parse().ok()).ok_or_else(|| bad("string"))?;
        let left = (rest.len() - colon - 1) as u64;
        if len > left {
            return Err(bad("string length"));
        }
        let start = self.pos + colon + 1;
        let end = start + len as usize;
        self.pos = end;
        Ok(&self.b[start..end])
    }
}

/// A folder of the file tree being built (sorted by name; folders first when shown).
#[derive(Default)]
struct Dir {
    size: Option<u64>,
    children: BTreeMap<String, Dir>,
}

impl Dir {
    fn insert(&mut self, path: &[String], size: u64) {
        match path {
            [] => {}
            [name] => {
                let e = self.children.entry(name.clone()).or_default();
                e.size = Some(e.size.unwrap_or(0).saturating_add(size));
            }
            [first, rest @ ..] => self.children.entry(first.clone()).or_default().insert(rest, size),
        }
    }

    fn into_nodes(self) -> Vec<InfoNode> {
        let mut v: Vec<InfoNode> = self
            .children
            .into_iter()
            .map(|(name, d)| {
                let size = if d.children.is_empty() { d.size } else { None };
                InfoNode { name, size, children: d.into_nodes() }
            })
            .collect();
        v.sort_by_key(|n| !n.is_dir());
        v
    }
}

fn path_of(f: &Value<'_>) -> Option<Vec<String>> {
    let p = f.get("path.utf-8").or_else(|| f.get("path"))?.list()?;
    let parts: Vec<String> = p.iter().filter_map(|x| x.str()).map(|s| clean_max(&s, 1024)).collect();
    (!parts.is_empty() && parts.len() == p.len()).then_some(parts)
}

/// v2 `file tree`: `{name: {…}}` folders, files hold `"": {length, pieces root}`.
fn walk_tree(t: &Value<'_>, path: &mut Vec<String>, out: &mut Dir, count: &mut u64, cap: u64) {
    let Value::Dict(entries, _) = t else { return };
    for (k, v) in entries {
        if *count >= cap {
            return;
        }
        if k.is_empty() {
            if let Some(len) = v.get("length").and_then(Value::int) {
                out.insert(path, len.max(0) as u64);
                *count += 1;
            }
            continue;
        }
        path.push(clean_max(&String::from_utf8_lossy(k), 1024));
        walk_tree(v, path, out, count, cap);
        path.pop();
    }
}

fn pct(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

/// A `.torrent` file.
pub fn load(data: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<InfoDoc, LoadError> {
    let mut r = Reader::new(data, caps, ctl);
    let top = r.parse()?;
    let info = top.get("info").ok_or_else(|| LoadError::Malformed(tr!("viewer-info-no-info-dict").into()))?;
    let Value::Dict(_, span) = info else {
        return Err(LoadError::Malformed(tr!("viewer-info-no-info-dict").into()));
    };
    let raw = &data[span.clone()];
    let mut doc = InfoDoc::new(Format::Torrent);
    let name = info.get("name.utf-8").or_else(|| info.get("name")).and_then(Value::str).map(|s| clean_max(&s, 1024));
    let name = name.filter(|n| !n.is_empty()).unwrap_or_else(|| tr!("viewer-info-unnamed").into());
    let version = info.get("meta version").and_then(Value::int).unwrap_or(1);
    let has_v1 = info.get("pieces").is_some();
    let has_v2 = version >= 2 && info.get("file tree").is_some();

    // Files.
    let cap = caps.max_entities.max(1);
    let mut root = Dir::default();
    let mut count = 0u64;
    let mut pads = 0u64;
    let mut single = false;
    if let Some(files) = info.get("files").and_then(Value::list) {
        for f in files {
            if count >= cap {
                break;
            }
            let pad = f.get("attr").and_then(Value::bytes).is_some_and(|a| a.contains(&b'p'));
            let Some(path) = path_of(f) else { continue };
            if pad || path.last().is_some_and(|p| p.starts_with(".pad")) {
                pads += 1;
                continue;
            }
            let len = f.get("length").and_then(Value::int).unwrap_or(0).max(0) as u64;
            root.insert(&path, len);
            count += 1;
        }
    } else if let Some(len) = info.get("length").and_then(Value::int) {
        root.insert(std::slice::from_ref(&name), len.max(0) as u64);
        count = 1;
        single = true;
    } else if has_v2 {
        let mut path = Vec::new();
        walk_tree(info.get("file tree").expect("checked"), &mut path, &mut root, &mut count, cap);
        // A v2 single-file torrent names its one file after the torrent.
        single = root.children.len() == 1 && root.children.values().all(|d| d.children.is_empty());
    }
    if count >= cap {
        doc.warnings.push(tr!("viewer-info-truncated", count = cap));
    }
    let nodes = root.into_nodes();
    let tree = if single || nodes.is_empty() {
        nodes
    } else {
        vec![InfoNode { name: name.clone(), size: None, children: nodes }]
    };
    let total: u64 = tree.iter().map(InfoNode::total).sum();

    let mut s = InfoSection::new(SectionKind::Torrent, name.clone());
    s.row(tr!("viewer-info-k-name"), name.clone());
    s.row(tr!("viewer-info-k-total-size"), super::fmt_size(total));
    s.row(tr!("viewer-info-k-files"), count.to_string());
    if pads > 0 {
        s.row(tr!("viewer-info-k-padding-files"), pads.to_string()).tone = Tone::Muted;
    }
    if let Some(pl) = info.get("piece length").and_then(Value::int).filter(|p| *p > 0) {
        s.row(tr!("viewer-info-k-piece-size"), super::fmt_size(pl as u64));
        if let Some(p) = info.get("pieces").and_then(Value::bytes) {
            s.row(tr!("viewer-info-k-pieces"), (p.len() / 20).to_string());
            if !p.len().is_multiple_of(20) {
                doc.warnings.push(tr!("viewer-info-warn-pieces").into());
            }
        } else if total > 0 {
            s.row(tr!("viewer-info-k-pieces"), total.div_ceil(pl as u64).to_string());
        }
    }
    let protocol = match (has_v1, has_v2) {
        (true, true) => tr!("viewer-info-bt-hybrid"),
        (false, true) => tr!("viewer-info-bt-v2"),
        _ => tr!("viewer-info-bt-v1"),
    };
    s.row(tr!("viewer-info-k-protocol"), protocol);
    let v1 = has_v1.then(|| hex_plain(&Sha1::digest(raw)));
    let v2 = has_v2.then(|| hex_plain(&Sha256::digest(raw)));
    if let Some(h) = &v1 {
        s.row(tr!("viewer-info-k-hash-v1"), h.clone()).mono = true;
    }
    if let Some(h) = &v2 {
        s.row(tr!("viewer-info-k-hash-v2"), h.clone()).mono = true;
    }
    if v1.is_none() && v2.is_none() {
        // Neither pieces nor a file tree: still name the info dictionary by its SHA-1.
        let h = hex_plain(&Sha1::digest(raw));
        s.row(tr!("viewer-info-k-hash-v1"), h).mono = true;
    }
    let mut magnet = String::from("magnet:?");
    let mut first = true;
    if let Some(h) = &v1 {
        magnet.push_str(&format!("xt=urn:btih:{h}"));
        first = false;
    }
    if let Some(h) = &v2 {
        if !first {
            magnet.push('&');
        }
        magnet.push_str(&format!("xt=urn:btmh:1220{h}"));
        first = false;
    }
    if !first {
        magnet.push_str(&format!("&dn={}", pct(&name)));
        s.row(tr!("viewer-info-k-magnet"), magnet).mono = true;
    }
    let private = info.get("private").and_then(Value::int) == Some(1);
    s.row(tr!("viewer-info-k-private"), if private { tr!("viewer-info-yes") } else { tr!("viewer-info-no") }).tone =
        if private { Tone::Warning } else { Tone::Normal };
    if let Some(c) = top.get("created by").and_then(Value::str) {
        s.opt(tr!("viewer-info-k-created-by"), clean_max(&c, 512));
    }
    if let Some(t) = top.get("creation date").and_then(Value::int).and_then(super::fmt_unix) {
        s.row(tr!("viewer-info-k-created"), t);
    }
    if let Some(c) = top.get("comment.utf-8").or_else(|| top.get("comment")).and_then(Value::str)
        && let Some(r) = s.opt(tr!("viewer-info-k-comment"), clean_text(&c, 2000))
    {
        *r = InfoRow { link: super::is_web_link(&r.value), ..r.clone() };
    }
    if let Some(c) = info.get("source").and_then(Value::str) {
        s.opt(tr!("viewer-info-k-source"), clean_max(&c, 512));
    }
    if let Some(c) = top.get("encoding").and_then(Value::str)
        && let Some(r) = s.opt(tr!("viewer-info-k-encoding"), clean_max(&c, 128))
    {
        r.tone = Tone::Muted;
    }

    // Trackers and web seeds.
    let mut tr_sec = InfoSection::new(SectionKind::Trackers, tr!("viewer-info-trackers"));
    let mut seen = std::collections::HashSet::new();
    let mut tiers: Vec<Vec<String>> = Vec::new();
    if let Some(list) = top.get("announce-list").and_then(Value::list) {
        for tier in list.iter().take(256) {
            let urls: Vec<String> = tier
                .list()
                .unwrap_or_default()
                .iter()
                .take(256)
                .filter_map(Value::str)
                .map(|u| clean_max(u.trim(), 2048))
                .filter(|u| !u.is_empty() && seen.insert(u.clone()))
                .collect();
            if !urls.is_empty() {
                tiers.push(urls);
            }
        }
    }
    if let Some(a) = top.get("announce").and_then(Value::str).map(|u| clean_max(u.trim(), 2048))
        && !a.is_empty()
        && seen.insert(a.clone())
    {
        tiers.insert(0, vec![a]);
    }
    for (i, t) in tiers.iter().enumerate() {
        for u in t {
            tr_sec.rows.push(InfoRow::new(tr!("viewer-info-tier", n = (i + 1) as u64), u.clone()).linked());
        }
    }
    let seeds: Vec<String> = match top.get("url-list") {
        Some(Value::Bytes(b)) => vec![String::from_utf8_lossy(b).into_owned()],
        Some(Value::List(l)) => l.iter().take(256).filter_map(Value::str).collect(),
        _ => Vec::new(),
    };
    for u in seeds.iter().map(|u| clean_max(u.trim(), 2048)).filter(|u| !u.is_empty()) {
        tr_sec.rows.push(InfoRow::new(tr!("viewer-info-web-seed"), u).linked());
    }
    if let Some(nodes) = top.get("nodes").and_then(Value::list) {
        tr_sec.row(tr!("viewer-info-k-dht-nodes"), nodes.len().to_string()).tone = Tone::Muted;
    }
    if tr_sec.rows.is_empty() {
        tr_sec.row(tr!("viewer-info-trackers"), tr!("viewer-info-trackerless")).tone = Tone::Muted;
    }

    let mut files = InfoSection::new(SectionKind::Files, tr!("viewer-info-files-title", count = count));
    files.tree = tree;

    doc.facts.push((tr!("viewer-info-k-name").into(), name));
    doc.facts.push((tr!("viewer-info-k-total-size").into(), super::fmt_size(total)));
    doc.facts.push((tr!("viewer-info-k-files").into(), count.to_string()));
    if let Some(h) = v1.or(v2) {
        doc.facts.push((tr!("viewer-info-k-info-hash").into(), h));
    }
    doc.sections.push(s);
    doc.sections.push(files);
    doc.sections.push(tr_sec);
    Ok(doc)
}
