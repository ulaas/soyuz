//! FBX (Autodesk Filmbox): binary files (6.x and 7.x, 32- and 64-bit node records,
//! zlib-packed arrays) and ASCII files, with our own reader.
//!
//! Only the nodes the viewer needs are kept ([`KEEP`]): the meshes (`Vertices`,
//! `PolygonVertexIndex`; polygons are fanned), the models with their transform
//! properties (translation, rotation with its order, scaling, pre- and post-rotation,
//! pivots and offsets, the geometric transform), the materials (diffuse colour, per
//! polygon or one for the mesh), the connections that tie them together and the global
//! settings (up axis, unit). Everything else (normals, UVs, animation, textures) is
//! stepped over without being decoded. A mesh is drawn once per model that uses it, in
//! world space, turned so that Y points up whatever the file's up axis is.
//!
//! Untrusted input: record offsets and lengths are checked against the bytes left,
//! decoded array data is bounded by a budget derived from `[viewers] max_entities`,
//! nesting by `[viewers] max_depth`, and a parent chain ends after `max_depth` steps
//! (cycles too). A truncated file loads what it holds.

use std::collections::HashMap;
use std::io::Read;

use super::build::Builder;
use crate::formats::{Caps, LoadError};

/// What a binary file starts with (then `\0 \x1a \0` and the version).
pub const MAGIC: &[u8] = b"Kaydara FBX Binary";
/// Magic (21 bytes with its padding), two marker bytes, the `u32` version.
const HEADER: usize = 27;

/// The node names kept; every other node is skipped with its children.
const KEEP: &[&str] = &[
    "GlobalSettings",
    "Objects",
    "Connections",
    "C",
    "Connect",
    "Geometry",
    "Model",
    "Material",
    "Vertices",
    "PolygonVertexIndex",
    "LayerElementMaterial",
    "Materials",
    "MappingInformationType",
    "Properties70",
    "Properties60",
    "P",
    "Property",
];

/// The properties (`P` / `Property`, by their first value) kept.
const PROPS: &[&str] = &[
    "Lcl Translation",
    "Lcl Rotation",
    "Lcl Scaling",
    "PreRotation",
    "PostRotation",
    "RotationOffset",
    "RotationPivot",
    "ScalingOffset",
    "ScalingPivot",
    "RotationOrder",
    "GeometricTranslation",
    "GeometricRotation",
    "GeometricScaling",
    "DiffuseColor",
    "UpAxis",
    "UnitScaleFactor",
];

/// Values kept of one node that is not an array (a property has eight at most).
const MAX_PROPS: usize = 16;
/// Bytes kept of one string value.
const MAX_STR: usize = 256;
/// Nodes kept at most.
const MAX_NODES: usize = 4_000_000;
/// The nodes we read sit five levels deep at most.
const MAX_NEST: u32 = 16;

fn keep(name: &[u8]) -> Option<&'static str> {
    KEEP.iter().copied().find(|k| k.as_bytes() == name)
}

/// The number array a node holds.
#[derive(Clone, Copy, PartialEq)]
enum Arr {
    Floats,
    Ints,
}

fn arr_kind(name: &str) -> Option<Arr> {
    match name {
        "Vertices" => Some(Arr::Floats),
        "PolygonVertexIndex" | "Materials" => Some(Arr::Ints),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Prop {
    Int(i64),
    Num(f64),
    Str(String),
}

impl Prop {
    fn num(&self) -> Option<f64> {
        match self {
            Prop::Int(i) => Some(*i as f64),
            Prop::Num(f) => Some(*f),
            Prop::Str(_) => None,
        }
    }

    fn str(&self) -> Option<&str> {
        match self {
            Prop::Str(s) => Some(s),
            _ => None,
        }
    }
}

#[derive(Default)]
struct Node {
    name: &'static str,
    props: Vec<Prop>,
    floats: Vec<f64>,
    ints: Vec<i32>,
    children: Vec<Node>,
}

impl Node {
    fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    fn first_str(&self) -> Option<&str> {
        self.props.iter().find_map(Prop::str)
    }

    fn push_str(&mut self, bytes: &[u8]) {
        if self.props.len() < MAX_PROPS {
            let cut = &bytes[..bytes.len().min(MAX_STR)];
            self.props.push(Prop::Str(String::from_utf8_lossy(cut).into_owned()));
        }
    }
}

/// The readers' shared state.
struct Cx<'b, 'c> {
    b: &'b mut Builder<'c>,
    /// Bytes of array data that may still be decoded.
    budget: u64,
    nodes: usize,
    max_depth: u32,
    /// A budget ran out: part of the file was left out.
    over: bool,
    /// A record reaches past the end of the file.
    short: bool,
}

impl Cx<'_, '_> {
    /// Charge `bytes` of array data; false (and `over`) once the budget is spent.
    fn charge(&mut self, bytes: u64) -> bool {
        if bytes > self.budget {
            self.over = true;
            return false;
        }
        self.budget -= bytes;
        true
    }

    fn number(&mut self, node: &mut Node, arr: Option<Arr>, int: Option<i64>, num: f64) {
        match arr {
            Some(Arr::Floats) => {
                if self.charge(8) {
                    node.floats.push(num);
                }
            }
            Some(Arr::Ints) => {
                if self.charge(8) {
                    // A whole number written as a float is still an index.
                    let whole = (num.fract() == 0.0).then_some(num as i64);
                    node.ints.push(int.or(whole).map_or(i32::MAX, clamp_i32));
                }
            }
            None if node.props.len() < MAX_PROPS => node.props.push(match int {
                Some(i) => Prop::Int(i),
                None => Prop::Num(num),
            }),
            None => {}
        }
    }

    /// Keep a finished node: properties we do not read are dropped, and an array's
    /// numbers move up from its `a` child (ASCII 7.x).
    fn push(&mut self, out: &mut Vec<Node>, mut node: Node) {
        if matches!(node.name, "P" | "Property") && !node.first_str().is_some_and(|s| PROPS.contains(&s)) {
            return;
        }
        if arr_kind(node.name).is_some()
            && let Some(a) = node.children.iter_mut().find(|c| c.name == "a")
        {
            node.floats = std::mem::take(&mut a.floats);
            node.ints = std::mem::take(&mut a.ints);
            node.children.clear();
        }
        if self.nodes >= MAX_NODES {
            self.over = true;
            return;
        }
        self.nodes += 1;
        out.push(node);
    }
}

fn clamp_i32(i: i64) -> i32 {
    i.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

fn bad() -> LoadError {
    LoadError::Malformed(tr!("viewer-mesh-err-fbx").into())
}

/// Parse an FBX file into `b`; returns the unit symbol when the file's unit is a
/// common one.
pub fn parse(data: &[u8], caps: &Caps, b: &mut Builder<'_>) -> Result<Option<&'static str>, LoadError> {
    let mut root = Vec::new();
    let mut cx = Cx {
        budget: caps.max_entities.saturating_mul(48),
        nodes: 0,
        max_depth: caps.max_depth.min(MAX_NEST),
        over: false,
        short: false,
        b: &mut *b,
    };
    if data.starts_with(MAGIC) {
        if data.len() < HEADER {
            return Err(bad());
        }
        let version = u32::from_le_bytes([data[23], data[24], data[25], data[26]]);
        binary(data, version >= 7500, HEADER, data.len(), 0, &mut root, &mut cx)?;
    } else {
        let mut a = Ascii { d: data, i: 0 };
        while a.i < data.len() {
            a.nodes(0, None, &mut root, &mut cx)?;
            // A stray closing brace at the top level.
            a.i += 1;
        }
    }
    let (over, short) = (cx.over, cx.short);
    if root.is_empty() {
        return Err(bad());
    }
    if short {
        b.warnings.push(tr!("viewer-mesh-err-truncated").into());
    }
    if over {
        b.truncated = true;
    }
    scene(&root, caps, b)
}

// ---- binary ---------------------------------------------------------------------------

fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn u64_at(d: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(d.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

/// The node records from `pos` up to `end` (a null record ends the list early).
fn binary(
    d: &[u8],
    wide: bool,
    mut pos: usize,
    end: usize,
    depth: u32,
    out: &mut Vec<Node>,
    cx: &mut Cx<'_, '_>,
) -> Result<(), LoadError> {
    let head = if wide { 25 } else { 13 };
    while end.saturating_sub(pos) >= head {
        cx.b.tick()?;
        let (node_end, count, props_len) = if wide {
            (u64_at(d, pos), u64_at(d, pos + 8), u64_at(d, pos + 16))
        } else {
            let w = |at| u32_at(d, at).map(u64::from);
            (w(pos), w(pos + 4), w(pos + 8))
        };
        let (Some(node_end), Some(count), Some(props_len)) = (node_end, count, props_len) else { break };
        if node_end == 0 {
            break;
        }
        let name_len = usize::from(d[pos + head - 1]);
        let props_at = pos + head + name_len;
        let mut node_end = usize::try_from(node_end).unwrap_or(usize::MAX);
        if node_end > end {
            cx.short = true;
            node_end = end;
        }
        if node_end <= pos || props_at > node_end {
            cx.short = true;
            break;
        }
        let kids_at = props_at + usize::try_from(props_len).unwrap_or(usize::MAX).min(node_end - props_at);
        if let Some(name) = keep(&d[pos + head..props_at]) {
            let mut node = Node { name, ..Node::default() };
            props(&d[props_at..kids_at], count, arr_kind(name), &mut node, cx)?;
            if kids_at < node_end && depth < cx.max_depth {
                binary(d, wide, kids_at, node_end, depth + 1, &mut node.children, cx)?;
            }
            cx.push(out, node);
        }
        pos = node_end;
    }
    Ok(())
}

/// The values of one record. Numbers of an array node (`arr`) are collected whether
/// they come as one packed array (7.x) or as single values (6.x).
fn props(mut p: &[u8], count: u64, arr: Option<Arr>, node: &mut Node, cx: &mut Cx<'_, '_>) -> Result<(), LoadError> {
    fn take<'a>(p: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (a, rest) = p.split_at_checked(n)?;
        *p = rest;
        Some(a)
    }
    for _ in 0..count {
        cx.b.tick()?;
        let Some(&[kind]) = take(&mut p, 1) else { break };
        match kind {
            b'Y' | b'C' | b'I' | b'L' | b'F' | b'D' => {
                let size = match kind {
                    b'C' => 1,
                    b'Y' => 2,
                    b'I' | b'F' => 4,
                    _ => 8,
                };
                let Some(v) = take(&mut p, size) else { break };
                let (int, num) = scalar(kind, v);
                cx.number(node, arr, int, num);
            }
            b'S' | b'R' => {
                let Some(len) = u32_at(p, 0) else { break };
                p = &p[4..];
                let Some(v) = take(&mut p, len as usize) else { break };
                if kind == b'S' && arr.is_none() {
                    node.push_str(v);
                }
            }
            b'f' | b'd' | b'l' | b'i' | b'b' => {
                let (Some(len), Some(encoding), Some(packed)) = (u32_at(p, 0), u32_at(p, 4), u32_at(p, 8)) else {
                    break;
                };
                p = &p[12..];
                let size: usize = match kind {
                    b'b' => 1,
                    b'f' | b'i' => 4,
                    _ => 8,
                };
                let want = (len as usize).saturating_mul(size);
                let Some(payload) = take(&mut p, if encoding == 0 { want } else { packed as usize }) else {
                    // The array runs past the record: nothing after it can be read.
                    cx.short = true;
                    break;
                };
                if let Some(a) = arr
                    && kind != b'b'
                {
                    array(kind, want, encoding != 0, payload, a, node, cx);
                }
            }
            _ => break,
        }
    }
    Ok(())
}

/// A single value as (integer, number).
fn scalar(kind: u8, v: &[u8]) -> (Option<i64>, f64) {
    let int = |i: i64| (Some(i), i as f64);
    match (kind, v) {
        (b'C', &[a]) => int(i64::from(a & 1)),
        (b'Y', &[a, b]) => int(i64::from(i16::from_le_bytes([a, b]))),
        (b'I', &[a, b, c, d]) => int(i64::from(i32::from_le_bytes([a, b, c, d]))),
        (b'F', &[a, b, c, d]) => (None, f64::from(f32::from_le_bytes([a, b, c, d]))),
        (b'L', v) => int(v.try_into().map(i64::from_le_bytes).unwrap_or(0)),
        (_, v) => (None, v.try_into().map(f64::from_le_bytes).unwrap_or(f64::NAN)),
    }
}

/// Decode one packed array (`want` bytes of `size`-byte values, zlib when `packed`).
fn array(kind: u8, want: usize, packed: bool, payload: &[u8], arr: Arr, node: &mut Node, cx: &mut Cx<'_, '_>) {
    let size = if matches!(kind, b'f' | b'i') { 4 } else { 8 };
    // Each value becomes eight bytes at most in the node.
    if !cx.charge((want as u64 / size as u64).saturating_mul(8)) {
        return;
    }
    let inflated;
    let raw = if packed {
        let mut out = Vec::new();
        // A damaged stream keeps what came out of it.
        let _ = flate2::read::ZlibDecoder::new(payload).take(want as u64).read_to_end(&mut out);
        inflated = out;
        &inflated[..]
    } else {
        payload
    };
    let values = raw.chunks_exact(size);
    match arr {
        Arr::Floats => {
            node.floats.reserve(values.len());
            node.floats.extend(values.map(|v| match kind {
                b'f' | b'd' => scalar(kind.to_ascii_uppercase(), v).1,
                b'i' => scalar(b'I', v).1,
                _ => scalar(b'L', v).1,
            }));
        }
        Arr::Ints => {
            node.ints.reserve(values.len());
            node.ints.extend(values.map(|v| match kind {
                b'i' => clamp_i32(scalar(b'I', v).0.unwrap_or(0)),
                b'l' => clamp_i32(scalar(b'L', v).0.unwrap_or(0)),
                // Not an index.
                _ => i32::MAX,
            }));
        }
    }
}

// ---- ASCII ----------------------------------------------------------------------------

/// The text form: `Name: value, value { children }`, one node per line, `;` comments.
/// A value list goes on over line ends after a comma; arrays are `*count { a: 1,2,… }`
/// (7.x) or plain values (6.x).
struct Ascii<'a> {
    d: &'a [u8],
    i: usize,
}

impl Ascii<'_> {
    fn peek(&self) -> Option<u8> {
        self.d.get(self.i).copied()
    }

    /// Step over blanks and comments, and over line ends when `lines`.
    fn skip(&mut self, lines: bool) {
        while let Some(c) = self.peek() {
            match c {
                b' ' | b'\t' | b'\r' => self.i += 1,
                b'\n' if lines => self.i += 1,
                b';' => self.skip_line(),
                _ => break,
            }
        }
    }

    fn skip_line(&mut self) {
        while self.peek().is_some_and(|c| c != b'\n') {
            self.i += 1;
        }
    }

    /// The nodes up to the closing brace of their parent (left for the caller) or the
    /// end of the file.
    fn nodes(
        &mut self,
        depth: u32,
        parent: Option<Arr>,
        out: &mut Vec<Node>,
        cx: &mut Cx<'_, '_>,
    ) -> Result<(), LoadError> {
        loop {
            cx.b.tick()?;
            self.skip(true);
            let start = self.i;
            match self.peek() {
                None | Some(b'}') => return Ok(()),
                Some(_) => {}
            }
            while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_') {
                self.i += 1;
            }
            if self.peek() != Some(b':') {
                // Not a node name: step over it.
                self.i = self.i.max(start + 1);
                continue;
            }
            let name = &self.d[start..self.i];
            self.i += 1;
            let kept = if name == b"a" && parent.is_some() { Some("a") } else { keep(name) };
            let arr = match kept {
                Some("a") => parent,
                Some(n) => arr_kind(n),
                None => None,
            };
            let mut node = Node { name: kept.unwrap_or(""), ..Node::default() };
            self.values(kept.is_some(), arr, &mut node, cx)?;
            self.skip(false);
            if self.peek() == Some(b'{') {
                self.i += 1;
                if kept.is_some() && depth < cx.max_depth {
                    self.nodes(depth + 1, arr, &mut node.children, cx)?;
                    if self.peek() == Some(b'}') {
                        self.i += 1;
                    }
                } else {
                    self.skip_block(cx)?;
                }
            }
            if kept.is_some() {
                cx.push(out, node);
            }
        }
    }

    /// The comma-separated values after a node's name.
    fn values(&mut self, store: bool, arr: Option<Arr>, node: &mut Node, cx: &mut Cx<'_, '_>) -> Result<(), LoadError> {
        loop {
            cx.b.tick()?;
            self.skip(false);
            match self.peek() {
                None | Some(b'\n' | b'{' | b'}') => return Ok(()),
                Some(b',') => {}
                Some(b'"') => {
                    self.i += 1;
                    let start = self.i;
                    while self.peek().is_some_and(|c| c != b'"' && c != b'\n') {
                        self.i += 1;
                    }
                    if store && arr.is_none() {
                        node.push_str(&self.d[start..self.i]);
                    }
                    if self.peek() == Some(b'"') {
                        self.i += 1;
                    }
                }
                Some(_) => {
                    let start = self.i;
                    while self.peek().is_some_and(|c| !b", \t\r\n{}\";".contains(&c)) {
                        self.i += 1;
                    }
                    let token = std::str::from_utf8(&self.d[start..self.i]).unwrap_or("");
                    // `*24` is the length of the array that follows.
                    if store && !token.starts_with('*') {
                        let int = token.parse::<i64>().ok();
                        match int.map(|i| i as f64).or_else(|| token.parse::<f64>().ok()) {
                            Some(num) => cx.number(node, arr, int, num),
                            None if arr.is_some() => cx.number(node, arr, None, f64::NAN),
                            None => node.push_str(token.as_bytes()),
                        }
                    }
                }
            }
            self.skip(false);
            // Some writers start the next line with the comma.
            let line_end = self.i;
            if self.peek() == Some(b'\n') {
                self.skip(true);
            }
            if self.peek() != Some(b',') {
                self.i = line_end;
                return Ok(());
            }
            self.i += 1;
            self.skip(true);
        }
    }

    /// Step over a `{ … }` block whose opening brace was just read.
    fn skip_block(&mut self, cx: &mut Cx<'_, '_>) -> Result<(), LoadError> {
        let mut open = 1u32;
        while let Some(c) = self.peek() {
            self.i += 1;
            match c {
                b'{' => open = open.saturating_add(1),
                b'}' => {
                    open -= 1;
                    if open == 0 {
                        break;
                    }
                }
                b'"' => {
                    while self.peek().is_some_and(|c| c != b'"' && c != b'\n') {
                        self.i += 1;
                    }
                    self.i += 1;
                }
                b';' => self.skip_line(),
                b'\n' => cx.b.tick()?,
                _ => {}
            }
        }
        Ok(())
    }
}

// ---- the scene ------------------------------------------------------------------------

/// A 3×4 affine transform, row-major (`p' = M · (p, 1)`).
type Affine = [[f64; 4]; 3];
const IDENT: Affine = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];

fn mul(a: &Affine, b: &Affine) -> Affine {
    let mut out = [[0.0; 4]; 3];
    for (r, row) in out.iter_mut().enumerate() {
        for (c, cell) in row.iter_mut().enumerate() {
            *cell = (0..3).map(|k| a[r][k] * b[k][c]).sum::<f64>() + if c == 3 { a[r][3] } else { 0.0 };
        }
    }
    out
}

fn apply(m: &Affine, p: [f64; 3]) -> [f32; 3] {
    let row = |r: usize| (m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3]) as f32;
    [row(0), row(1), row(2)]
}

fn translate(t: [f64; 3]) -> Affine {
    [[1.0, 0.0, 0.0, t[0]], [0.0, 1.0, 0.0, t[1]], [0.0, 0.0, 1.0, t[2]]]
}

fn scale(s: [f64; 3]) -> Affine {
    [[s[0], 0.0, 0.0, 0.0], [0.0, s[1], 0.0, 0.0], [0.0, 0.0, s[2], 0.0]]
}

/// A turn of `degrees` around the X (0), Y (1) or Z (2) axis.
fn turn(axis: usize, degrees: f64) -> Affine {
    let (s, c) = degrees.to_radians().sin_cos();
    match axis {
        0 => [[1.0, 0.0, 0.0, 0.0], [0.0, c, -s, 0.0], [0.0, s, c, 0.0]],
        1 => [[c, 0.0, s, 0.0], [0.0, 1.0, 0.0, 0.0], [-s, 0.0, c, 0.0]],
        _ => [[c, -s, 0.0, 0.0], [s, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
    }
}

/// Euler angles (degrees, per axis) turned in `order` (the first axis first).
fn euler(angles: [f64; 3], order: [usize; 3]) -> Affine {
    let r = |k: usize| turn(order[k], angles[order[k]]);
    mul(&r(2), &mul(&r(1), &r(0)))
}

/// The inverse of a pure rotation.
fn transposed(m: &Affine) -> Affine {
    let mut out = IDENT;
    for (r, row) in out.iter_mut().enumerate() {
        for (c, cell) in row.iter_mut().take(3).enumerate() {
            *cell = m[c][r];
        }
    }
    out
}

fn det(m: &Affine) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

/// The property `name` of an object or of the global settings.
fn prop<'n>(node: &'n Node, name: &str) -> Option<&'n Node> {
    node.children
        .iter()
        .filter(|c| matches!(c.name, "Properties70" | "Properties60"))
        .flat_map(|c| &c.children)
        .find(|p| p.first_str() == Some(name))
}

/// The last `N` values of the property `name`, when they are numbers.
fn numbers<const N: usize>(node: &Node, name: &str) -> Option<[f64; N]> {
    let p = &prop(node, name)?.props;
    let mut out = [0.0; N];
    for (slot, v) in out.iter_mut().zip(p.get(p.len().checked_sub(N)?..)?) {
        *slot = v.num()?;
    }
    Some(out)
}

fn vec3(node: &Node, name: &str) -> Option<[f64; 3]> {
    numbers::<3>(node, name)
}

/// A model's transform to its parent: `T · Roff · Rp · Rpre · R · Rpost⁻¹ · Rp⁻¹ · Soff ·
/// Sp · S · Sp⁻¹`.
fn local(node: &Node) -> Affine {
    const XYZ: [usize; 3] = [0, 1, 2];
    let order = match numbers::<1>(node, "RotationOrder").map(|o| o[0] as i64) {
        Some(1) => [0, 2, 1],
        Some(2) => [1, 2, 0],
        Some(3) => [1, 0, 2],
        Some(4) => [2, 0, 1],
        Some(5) => [2, 1, 0],
        _ => XYZ,
    };
    let neg = |v: [f64; 3]| [-v[0], -v[1], -v[2]];
    let mut m = IDENT;
    let mut then = |next: Option<Affine>| {
        if let Some(n) = next {
            m = mul(&m, &n);
        }
    };
    let rp = vec3(node, "RotationPivot");
    let sp = vec3(node, "ScalingPivot");
    then(vec3(node, "Lcl Translation").map(translate));
    then(vec3(node, "RotationOffset").map(translate));
    then(rp.map(translate));
    then(vec3(node, "PreRotation").map(|a| euler(a, XYZ)));
    then(vec3(node, "Lcl Rotation").map(|a| euler(a, order)));
    then(vec3(node, "PostRotation").map(|a| transposed(&euler(a, XYZ))));
    then(rp.map(|p| translate(neg(p))));
    then(vec3(node, "ScalingOffset").map(translate));
    then(sp.map(translate));
    then(vec3(node, "Lcl Scaling").map(scale));
    then(sp.map(|p| translate(neg(p))));
    m
}

/// The transform of a model's own geometry only (its children do not inherit it).
fn geometric(node: &Node) -> Affine {
    let mut m = vec3(node, "GeometricTranslation").map_or(IDENT, translate);
    if let Some(a) = vec3(node, "GeometricRotation") {
        m = mul(&m, &euler(a, [0, 1, 2]));
    }
    if let Some(s) = vec3(node, "GeometricScaling") {
        m = mul(&m, &scale(s));
    }
    m
}

/// What ties objects together: a number (7.x) or the object's full name (6.x).
#[derive(PartialEq, Eq, Hash)]
enum Key<'n> {
    Id(i64),
    Name(&'n str),
}

fn key(p: Option<&Prop>) -> Option<Key<'_>> {
    match p? {
        Prop::Int(i) => Some(Key::Id(*i)),
        Prop::Str(s) => Some(Key::Name(s)),
        Prop::Num(_) => None,
    }
}

/// An object's own name: `Cube` of `Cube\0\x01Model` (binary) or `Model::Cube` (ASCII).
fn object_name(node: &Node) -> &str {
    let s = node.first_str().unwrap_or("");
    if let Some((name, _)) = s.split_once("\0\u{1}") { name } else { s.split_once("::").map_or(s, |(_, name)| name) }
}

struct Geo<'n> {
    verts: &'n [f64],
    index: &'n [i32],
    /// Material slot per polygon (`by_polygon`) or one for all.
    mats: &'n [i32],
    by_polygon: bool,
}

fn geo_of(node: &Node) -> Option<Geo<'_>> {
    let verts = &node.child("Vertices")?.floats;
    let index = &node.child("PolygonVertexIndex")?.ints;
    let layer = node.child("LayerElementMaterial");
    let mats = layer.and_then(|l| l.child("Materials")).map_or(&[][..], |m| &m.ints);
    let by_polygon =
        layer.and_then(|l| l.child("MappingInformationType")).and_then(Node::first_str) == Some("ByPolygon");
    Some(Geo { verts, index, mats, by_polygon })
}

struct ModelRec<'n> {
    name: &'n str,
    node: &'n Node,
    parent: Option<usize>,
    geos: Vec<usize>,
    mats: Vec<usize>,
}

struct Mat<'n> {
    name: &'n str,
    color: Option<[f32; 3]>,
}

#[derive(Clone, Copy)]
enum Obj {
    Geo(usize),
    Model(usize),
    Mat(usize),
}

fn scene(root: &[Node], caps: &Caps, b: &mut Builder<'_>) -> Result<Option<&'static str>, LoadError> {
    let objects = || root.iter().filter(|n| n.name == "Objects").flat_map(|n| &n.children);
    let mut geos: Vec<Geo<'_>> = Vec::new();
    let mut models: Vec<ModelRec<'_>> = Vec::new();
    let mut mats: Vec<Mat<'_>> = Vec::new();
    let mut by_key: HashMap<Key<'_>, Obj> = HashMap::new();
    for n in objects() {
        b.tick()?;
        let obj = match n.name {
            "Geometry" => {
                let Some(g) = geo_of(n) else { continue };
                geos.push(g);
                Obj::Geo(geos.len() - 1)
            }
            "Model" => {
                let mut m =
                    ModelRec { name: object_name(n), node: n, parent: None, geos: Vec::new(), mats: Vec::new() };
                // 6.x keeps the mesh inside its model.
                if let Some(g) = geo_of(n) {
                    geos.push(g);
                    m.geos.push(geos.len() - 1);
                }
                models.push(m);
                Obj::Model(models.len() - 1)
            }
            "Material" => {
                let color = vec3(n, "DiffuseColor").map(|c| c.map(|v| v as f32));
                mats.push(Mat { name: object_name(n), color });
                Obj::Mat(mats.len() - 1)
            }
            _ => continue,
        };
        if let Some(k) = key(n.props.first()) {
            by_key.insert(k, obj);
        }
    }
    for c in root.iter().filter(|n| n.name == "Connections").flat_map(|n| &n.children) {
        b.tick()?;
        if c.first_str() != Some("OO") {
            continue;
        }
        let find = |i: usize| key(c.props.get(i)).and_then(|k| by_key.get(&k)).copied();
        match (find(1), find(2)) {
            (Some(Obj::Geo(g)), Some(Obj::Model(m))) => models[m].geos.push(g),
            (Some(Obj::Mat(x)), Some(Obj::Model(m))) => models[m].mats.push(x),
            (Some(Obj::Model(child)), Some(Obj::Model(parent))) if child != parent => {
                models[child].parent = Some(parent);
            }
            _ => {}
        }
    }

    // The global settings: a top-level node (7.x) or one of the objects (6.x).
    let settings =
        root.iter().find(|n| n.name == "GlobalSettings").or_else(|| objects().find(|n| n.name == "GlobalSettings"));
    let setting = |name: &str| settings.and_then(|s| numbers::<1>(s, name)).map(|v| v[0]);
    // Turn the file's up axis to Y.
    let up: Affine = match setting("UpAxis").map(|a| a as i64) {
        Some(2) => [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, -1.0, 0.0, 0.0]],
        Some(0) => [[0.0, -1.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]],
        _ => IDENT,
    };

    let before = b.tris.len();
    let mut deep = false;
    for m in models.iter().filter(|m| !m.geos.is_empty()) {
        let mut world = local(m.node);
        let mut parent = m.parent;
        let mut steps = 0;
        while let Some(p) = parent {
            b.tick()?;
            if steps >= caps.max_depth {
                if !deep {
                    deep = true;
                    b.warnings.push(tr!("viewer-mesh-warn-depth", depth = caps.max_depth));
                }
                break;
            }
            steps += 1;
            world = mul(&local(models[p].node), &world);
            parent = models[p].parent;
        }
        let to_world = mul(&up, &mul(&world, &geometric(m.node)));
        let used: Vec<&Mat<'_>> = m.mats.iter().map(|&i| &mats[i]).collect();
        for &g in &m.geos {
            emit(&geos[g], &to_world, m.name, &used, b)?;
            if b.full() {
                return Ok(unit(setting("UnitScaleFactor")));
            }
        }
    }
    // No model uses a mesh (the connections are missing): show the meshes as they are.
    if b.tris.len() == before {
        for g in &geos {
            emit(g, &up, "", &[], b)?;
            if b.full() {
                break;
            }
        }
    }
    Ok(unit(setting("UnitScaleFactor")))
}

/// The unit symbol of `UnitScaleFactor` (centimetres per file unit; 1 when missing).
fn unit(factor: Option<f64>) -> Option<&'static str> {
    let f = factor.unwrap_or(1.0);
    let is = |v: f64| (f - v).abs() <= v * 1e-4;
    [(0.1, "mm"), (1.0, "cm"), (2.54, "in"), (30.48, "ft"), (100.0, "m")].into_iter().find(|u| is(u.0)).map(|u| u.1)
}

/// Add one mesh under `to_world`: its vertices, then its polygons as triangle fans, in
/// parts by model and material.
fn emit(g: &Geo<'_>, to_world: &Affine, name: &str, mats: &[&Mat<'_>], b: &mut Builder<'_>) -> Result<(), LoadError> {
    // A mirroring transform turns the faces inside out: wind them back.
    let flip = det(to_world) < 0.0;
    let base = b.positions.len() as u32;
    let total = g.verts.len() / 3;
    b.reserve_vertices(total);
    for v in g.verts.as_chunks::<3>().0 {
        if b.vertex(apply(to_world, *v))?.is_none() {
            break;
        }
    }
    let count = b.positions.len() as u32 - base;
    if count == 0 {
        return Ok(());
    }
    let mut part: Option<Option<usize>> = None;
    let mut corners: Vec<u32> = Vec::new();
    let mut polygon = 0usize;
    for &raw in g.index {
        // The last corner of a polygon is stored as its bitwise complement.
        let last = raw < 0;
        let corner = if last { !raw } else { raw };
        corners.push(corner as u32);
        if !last {
            continue;
        }
        b.tick()?;
        let slot = if g.by_polygon { g.mats.get(polygon) } else { g.mats.first() };
        // Without a material layer the mesh takes its model's first material.
        let mat = slot.map_or(0, |&s| s as usize);
        let mat = Some(mat).filter(|&s| s < mats.len());
        if part != Some(mat) {
            part = Some(mat);
            let m = mat.map(|s| mats[s]);
            b.part(name, m.map(|m| m.name), m.and_then(|m| m.color));
        }
        for k in 1..corners.len().saturating_sub(1) {
            let t =
                if flip { [corners[0], corners[k + 1], corners[k]] } else { [corners[0], corners[k], corners[k + 1]] };
            if t.iter().all(|&i| i < count) {
                b.tri(t.map(|i| base + i))?;
            } else if t.iter().any(|&i| i as usize >= total) {
                b.bad_index += 1;
            }
        }
        corners.clear();
        polygon += 1;
        if b.full() {
            break;
        }
    }
    Ok(())
}
