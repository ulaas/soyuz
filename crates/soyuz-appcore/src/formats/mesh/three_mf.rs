//! 3MF (3D Manufacturing Format): the zip package's root model part (found through
//! `_rels/.rels`, else `3D/3dmodel.model`), streamed with quick-xml. Objects hold a mesh
//! or components (other objects with a transform); build items place objects. Colours
//! come from `basematerials` / `colorgroup` (the object's `pid` / `pindex`, a triangle's
//! `pid` / `p1`). The model's `unit` is kept for the statistics. Components nest at most
//! `[viewers] max_depth` deep (cycles end there); parts read are capped by the file cap.

use std::collections::HashMap;
use std::io::{Cursor, Read};

use quick_xml::events::{BytesStart, Event};

use super::build::Builder;
use crate::formats::{Caps, LoadError};

/// 3MF's 3×4 affine transform, row-major `m00 m01 m02 m10 … m32` (`p' = p · M`).
type Mat = [f32; 12];
const IDENT: Mat = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];

/// A colour reference: (property group id, index).
type ColorKey = (u32, u32);

#[derive(Default)]
struct Object {
    name: String,
    verts: Vec<[f32; 3]>,
    /// Triangle and its colour key (`(pid, index)`), when it has one.
    tris: Vec<([u32; 3], Option<ColorKey>)>,
    color: Option<(u32, u32)>,
    components: Vec<(u32, Mat)>,
}

fn bad(why: &str) -> LoadError {
    LoadError::Malformed(tr!("viewer-mesh-err-3mf", detail = why))
}

fn read_entry(zip: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str, cap: u64) -> Result<Option<Vec<u8>>, LoadError> {
    let Ok(mut f) = zip.by_name(name) else { return Ok(None) };
    if f.size() > cap {
        return Err(LoadError::TooLarge { len: f.size(), cap });
    }
    let mut buf = Vec::with_capacity(f.size().min(cap) as usize);
    f.by_ref().take(cap + 1).read_to_end(&mut buf).map_err(|_| bad("zip"))?;
    if buf.len() as u64 > cap {
        return Err(LoadError::TooLarge { len: buf.len() as u64, cap });
    }
    Ok(Some(buf))
}

fn attr(e: &BytesStart<'_>, key: &[u8]) -> Option<String> {
    for a in e.attributes().with_checks(false).flatten() {
        let k = a.key.as_ref();
        let local = k.rsplit(':').next().unwrap_or(k);
        if local.as_bytes() == key {
            return Some(a.value.to_string());
        }
    }
    None
}

fn fnum(e: &BytesStart<'_>, key: &[u8]) -> f32 {
    attr(e, key).and_then(|v| v.trim().parse().ok()).unwrap_or(f32::NAN)
}

fn unum(e: &BytesStart<'_>, key: &[u8]) -> Option<u32> {
    attr(e, key).and_then(|v| v.trim().parse().ok())
}

fn local(name: &str) -> &[u8] {
    name.rsplit(':').next().unwrap_or(name).as_bytes()
}

fn matrix(s: Option<String>) -> Mat {
    let Some(s) = s else { return IDENT };
    let v: Vec<f32> = s.split_ascii_whitespace().filter_map(|t| t.parse().ok()).collect();
    if v.len() == 12 && v.iter().all(|x| x.is_finite()) { v.try_into().unwrap_or(IDENT) } else { IDENT }
}

/// `a` then `b` (`p · A · B`).
fn compose(a: &Mat, b: &Mat) -> Mat {
    let m = |m: &Mat, r: usize, c: usize| m[r * 3 + c];
    let mut out = [0f32; 12];
    for r in 0..4 {
        for c in 0..3 {
            let mut v: f32 = (0..3).map(|k| m(a, r, k) * m(b, k, c)).sum();
            if r == 3 {
                v += m(b, 3, c);
            }
            out[r * 3 + c] = v;
        }
    }
    out
}

fn apply(m: &Mat, p: [f32; 3]) -> [f32; 3] {
    [
        p[0] * m[0] + p[1] * m[3] + p[2] * m[6] + m[9],
        p[0] * m[1] + p[1] * m[4] + p[2] * m[7] + m[10],
        p[0] * m[2] + p[1] * m[5] + p[2] * m[8] + m[11],
    ]
}

/// `#RRGGBB` / `#RRGGBBAA`.
fn color(s: &str) -> Option<[f32; 3]> {
    let h = s.trim().strip_prefix('#')?;
    if h.len() != 6 && h.len() != 8 {
        return None;
    }
    let c = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok().map(|v| v as f32 / 255.0);
    Some([c(0)?, c(2)?, c(4)?])
}

fn unit_symbol(u: &str) -> &'static str {
    match u {
        "micron" => "µm",
        "centimeter" => "cm",
        "inch" => "in",
        "foot" => "ft",
        "meter" => "m",
        _ => "mm",
    }
}

/// The root model part's name from the package relationships.
fn root_part(rels: &[u8]) -> Option<String> {
    let mut r = quick_xml::Reader::from_reader(rels);
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if local(e.name().as_ref()) == b"Relationship" => {
                if attr(&e, b"Type").is_some_and(|t| t.ends_with("/3dmodel"))
                    && let Some(t) = attr(&e, b"Target")
                {
                    return Some(t.trim_start_matches('/').to_string());
                }
            }
            Ok(Event::Eof) | Err(_) => return None,
            _ => {}
        }
    }
}

/// Parse a 3MF package; returns the unit symbol.
pub fn parse(data: &[u8], caps: &Caps, b: &mut Builder<'_>) -> Result<Option<&'static str>, LoadError> {
    let mut zip = zip::ZipArchive::new(Cursor::new(data)).map_err(|_| bad("zip"))?;
    let cap = caps.max_file_bytes;
    let mut name = read_entry(&mut zip, "_rels/.rels", 1 << 20)?
        .and_then(|r| root_part(&r))
        .unwrap_or_else(|| "3D/3dmodel.model".to_string());
    if zip.index_for_name(&name).is_none() {
        // Any model part.
        name = zip
            .file_names()
            .filter_map(Result::ok)
            .find(|n| n.ends_with(".model"))
            .map(|n| n.to_string())
            .ok_or_else(|| bad("model"))?;
    }
    let xml = read_entry(&mut zip, &name, cap)?.ok_or_else(|| bad("model"))?;
    model(&xml, b)
}

fn model(xml: &[u8], b: &mut Builder<'_>) -> Result<Option<&'static str>, LoadError> {
    let max = b.max();
    let mut r = quick_xml::Reader::from_reader(xml);
    r.config_mut().check_end_names = false;
    let mut unit = "mm";
    let mut objects: HashMap<u32, Object> = HashMap::new();
    let mut cur: Option<(u32, Object)> = None;
    // Colour groups: (id) → colours; names of base materials.
    let mut groups: HashMap<u32, Vec<([f32; 3], String)>> = HashMap::new();
    let mut group: Option<u32> = None;
    let mut items: Vec<(u32, Mat)> = Vec::new();
    let mut stored = 0usize;
    let mut buf = Vec::new();
    loop {
        b.tick()?;
        let ev = match r.read_event_into(&mut buf) {
            Ok(ev) => ev,
            Err(_) => break,
        };
        match ev {
            Event::Start(_) | Event::Empty(_) => {
                let (e, empty) = match &ev {
                    Event::Start(e) => (e, false),
                    Event::Empty(e) => (e, true),
                    _ => unreachable!(),
                };
                let tag = local(e.name().as_ref()).to_vec();
                match tag.as_slice() {
                    b"model" => unit = unit_symbol(&attr(e, b"unit").unwrap_or_default()),
                    b"basematerials" | b"colorgroup" => {
                        group = unum(e, b"id");
                        if let Some(g) = group {
                            groups.entry(g).or_default();
                        }
                    }
                    b"base" | b"color" => {
                        let key = if tag == b"base" { &b"displaycolor"[..] } else { &b"color"[..] };
                        if let (Some(g), Some(c)) = (group, attr(e, key).and_then(|c| color(&c)))
                            && let Some(list) = groups.get_mut(&g)
                            && list.len() < 65_536
                        {
                            list.push((c, attr(e, b"name").unwrap_or_default()));
                        }
                    }
                    b"object" => {
                        let id = unum(e, b"id").unwrap_or(u32::MAX);
                        let color = unum(e, b"pid").map(|p| (p, unum(e, b"pindex").unwrap_or(0)));
                        let name = attr(e, b"name").unwrap_or_default();
                        if let Some((id, o)) = cur.take() {
                            objects.insert(id, o);
                        }
                        cur = Some((id, Object { name, color, ..Object::default() }));
                    }
                    b"vertex" => {
                        if let Some((_, o)) = cur.as_mut() {
                            if stored >= max {
                                b.truncated = true;
                            } else {
                                o.verts.push([fnum(e, b"x"), fnum(e, b"y"), fnum(e, b"z")]);
                                stored += 1;
                            }
                        }
                    }
                    b"triangle" => {
                        if let Some((_, o)) = cur.as_mut() {
                            let v = [unum(e, b"v1"), unum(e, b"v2"), unum(e, b"v3")];
                            let t = v.map(|i| i.unwrap_or(u32::MAX));
                            let c = unum(e, b"pid")
                                .or(o.color.map(|c| c.0))
                                .map(|p| (p, unum(e, b"p1").or(o.color.map(|c| c.1)).unwrap_or(0)));
                            if stored >= max {
                                b.truncated = true;
                            } else {
                                o.tris.push((t, c));
                                stored += 1;
                            }
                        }
                    }
                    b"component" => {
                        if let (Some((_, o)), Some(id)) = (cur.as_mut(), unum(e, b"objectid"))
                            && o.components.len() < 65_536
                        {
                            o.components.push((id, matrix(attr(e, b"transform"))));
                        }
                    }
                    b"item" => {
                        if let Some(id) = unum(e, b"objectid")
                            && items.len() < 65_536
                        {
                            items.push((id, matrix(attr(e, b"transform"))));
                        }
                    }
                    _ => {}
                }
                if empty
                    && tag == b"object"
                    && let Some((id, o)) = cur.take()
                {
                    objects.insert(id, o);
                }
            }
            Event::End(e) => match local(e.name().as_ref()) {
                b"object" => {
                    if let Some((id, o)) = cur.take() {
                        objects.insert(id, o);
                    }
                }
                b"basematerials" | b"colorgroup" => group = None,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    if let Some((id, o)) = cur.take() {
        objects.insert(id, o);
    }
    if items.is_empty() {
        // No build section: show every object that has a mesh.
        let mut ids: Vec<u32> = objects.iter().filter(|(_, o)| !o.tris.is_empty()).map(|(id, _)| *id).collect();
        ids.sort_unstable();
        items = ids.into_iter().map(|id| (id, IDENT)).collect();
    }
    let depth = b.caps.max_depth as usize;
    let mut deep = false;
    let mut stack: Vec<(u32, Mat, usize, String)> =
        items.into_iter().rev().map(|(id, m)| (id, m, 0, String::new())).collect();
    while let Some((id, m, d, parent)) = stack.pop() {
        b.tick()?;
        let Some(o) = objects.get(&id) else { continue };
        let name = if o.name.is_empty() { parent.clone() } else { o.name.clone() };
        if !o.tris.is_empty() {
            let pts: Vec<[f32; 3]> = o.verts.iter().map(|p| apply(&m, *p)).collect();
            let mut last: Option<Option<(u32, u32)>> = None;
            for (t, c) in &o.tris {
                if last != Some(*c) {
                    let (rgb, mat) = c
                        .and_then(|(g, i)| groups.get(&g).and_then(|l| l.get(i as usize)))
                        .map(|(rgb, n)| (Some(*rgb), Some(n.as_str())))
                        .unwrap_or((None, None));
                    b.part(&name, mat.filter(|n| !n.is_empty()), rgb);
                    last = Some(*c);
                }
                match t.map(|i| pts.get(i as usize).copied()) {
                    [Some(p0), Some(p1), Some(p2)] => b.tri_pts([p0, p1, p2])?,
                    _ => b.bad_index += 1,
                }
                if b.full() {
                    return Ok(Some(unit));
                }
            }
        }
        if d < depth {
            for (cid, cm) in o.components.iter().rev() {
                stack.push((*cid, compose(cm, &m), d + 1, name.clone()));
            }
        } else if !o.components.is_empty() && !deep {
            deep = true;
            b.warnings.push(tr!("viewer-mesh-warn-depth", depth = depth as u64));
        }
    }
    Ok(Some(unit))
}
