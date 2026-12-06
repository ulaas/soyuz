//! Wavefront OBJ: `v`, `f` (polygons fanned, `v/vt/vn` forms, negative indices), `o` /
//! `g` objects and `usemtl` materials as parts. Material colours (`Kd`) come from the
//! `mtllib` files next to the OBJ (plain names only, size-capped); never from elsewhere.

use std::collections::HashMap;
use std::path::{Component, Path};

use super::build::Builder;
use crate::formats::{Caps, LoadError};

/// `mtllib` files read at most, and their size cap.
const MAX_MTL_FILES: usize = 8;
const MAX_MTL_BYTES: u64 = 16 << 20;

fn num(t: Option<&str>) -> f32 {
    t.and_then(|t| t.parse().ok()).unwrap_or(f32::NAN)
}

pub fn parse(data: &[u8], dir: Option<&Path>, caps: &Caps, b: &mut Builder<'_>) -> Result<(), LoadError> {
    let mut colors: HashMap<String, [f32; 3]> = HashMap::new();
    let mut mtl_files = 0usize;
    let mut object = String::new();
    let mut material: Option<String> = None;
    let mut idx: Vec<u32> = Vec::new();
    b.part("", None, None);
    for line in data.split(|&c| c == b'\n') {
        let text = String::from_utf8_lossy(line);
        let mut it = text.split_ascii_whitespace();
        match it.next() {
            Some("v") => {
                let p = [num(it.next()), num(it.next()), num(it.next())];
                b.vertex(p)?;
            }
            Some("f") => {
                let n = b.positions.len() as i64;
                idx.clear();
                for t in it {
                    let Some(i) = t.split('/').next().and_then(|s| s.parse::<i64>().ok()) else {
                        b.bad_index += 1;
                        continue;
                    };
                    let i = if i < 0 { n + i } else { i - 1 };
                    match u32::try_from(i) {
                        Ok(i) => idx.push(i),
                        Err(_) => idx.push(u32::MAX),
                    }
                }
                for k in 1..idx.len().saturating_sub(1) {
                    b.tri([idx[0], idx[k], idx[k + 1]])?;
                }
            }
            Some("o" | "g") => {
                object = it.collect::<Vec<_>>().join(" ");
                b.part(&object, material.as_deref(), material.as_ref().and_then(|m| colors.get(m)).copied());
            }
            Some("usemtl") => {
                let m = it.collect::<Vec<_>>().join(" ");
                let color = colors.get(&m).copied();
                material = Some(m);
                b.part(&object, material.as_deref(), color);
            }
            Some("mtllib") => {
                if let Some(dir) = dir {
                    for name in it {
                        if mtl_files >= MAX_MTL_FILES {
                            break;
                        }
                        mtl_files += 1;
                        read_mtl(dir, name, caps, &mut colors);
                    }
                }
            }
            _ => b.tick()?,
        }
        if b.full() {
            break;
        }
    }
    Ok(())
}

/// Read `Kd` colours of a material library next to the OBJ.
fn read_mtl(dir: &Path, name: &str, caps: &Caps, out: &mut HashMap<String, [f32; 3]>) {
    let rel = Path::new(name);
    if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return;
    }
    let p = dir.join(rel);
    let cap = caps.max_file_bytes.min(MAX_MTL_BYTES);
    match std::fs::metadata(&p) {
        Ok(md) if md.is_file() && md.len() <= cap => {}
        _ => return,
    }
    let Ok(bytes) = std::fs::read(&p) else { return };
    parse_mtl(&bytes, out);
}

pub(super) fn parse_mtl(bytes: &[u8], out: &mut HashMap<String, [f32; 3]>) {
    let mut cur: Option<String> = None;
    for line in bytes.split(|&c| c == b'\n') {
        let text = String::from_utf8_lossy(line);
        let mut it = text.split_ascii_whitespace();
        match it.next() {
            Some("newmtl") => cur = Some(it.collect::<Vec<_>>().join(" ")),
            Some("Kd") => {
                if let Some(m) = &cur {
                    let c = [num(it.next()), num(it.next()), num(it.next())];
                    if c.iter().all(|v| v.is_finite()) && out.len() < 4096 {
                        out.insert(m.clone(), c);
                    }
                }
            }
            _ => {}
        }
    }
}
