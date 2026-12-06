//! STL, binary and ASCII. A file is binary unless it starts with `solid`, is not exactly
//! the size its triangle count says, and reads as facet text. A truncated binary file
//! loads the whole triangles it holds; each ASCII `solid` becomes a part.

use super::build::Builder;
use crate::formats::LoadError;

fn f32le(b: &[u8]) -> f32 {
    f32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

pub fn parse(data: &[u8], b: &mut Builder<'_>) -> Result<(), LoadError> {
    let declared = data.get(80..84).map(|h| u32::from_le_bytes([h[0], h[1], h[2], h[3]]) as u64);
    let exact = declared.is_some_and(|n| 84 + n * 50 == data.len() as u64);
    let head = &data[..data.len().min(1024)];
    let starts_solid = data.trim_ascii_start().starts_with(b"solid");
    let has_facet = head.windows(5).any(|w| w == b"facet") || head.windows(8).any(|w| w == b"endsolid");
    let no_nul = !data[..data.len().min(512)].contains(&0);
    if starts_solid && !exact && has_facet && no_nul {
        return ascii(data, b);
    }
    let Some(declared) = declared else {
        return Err(LoadError::Malformed(tr!("viewer-mesh-err-not-stl").into()));
    };
    let avail = (data.len() as u64 - 84) / 50;
    let n = declared.min(avail) as usize;
    if declared > avail {
        b.warnings.push(tr!("viewer-mesh-warn-stl-short", count = avail, declared = declared));
    }
    b.part("", None, None);
    b.reserve_vertices(n.saturating_mul(3));
    b.reserve_tris(n);
    for rec in data[84..].as_chunks::<50>().0.iter().take(n) {
        let v = |k: usize| {
            let o = 12 + k * 12;
            [f32le(&rec[o..]), f32le(&rec[o + 4..]), f32le(&rec[o + 8..])]
        };
        b.tri_pts([v(0), v(1), v(2)])?;
        if b.full() {
            break;
        }
    }
    Ok(())
}

fn ascii(data: &[u8], b: &mut Builder<'_>) -> Result<(), LoadError> {
    let mut corners: Vec<[f32; 3]> = Vec::with_capacity(3);
    let mut named = false;
    for line in data.split(|&c| c == b'\n') {
        let text = String::from_utf8_lossy(line);
        let mut it = text.split_ascii_whitespace();
        match it.next() {
            Some("solid") => {
                let name: Vec<&str> = it.collect();
                b.part(&name.join(" "), None, None);
                named = true;
            }
            Some("facet") => corners.clear(),
            Some("vertex") => {
                if !named {
                    b.part("", None, None);
                    named = true;
                }
                let mut v = [0f32; 3];
                for c in &mut v {
                    *c = it
                        .next()
                        .and_then(|t| t.parse().ok())
                        .ok_or_else(|| LoadError::Malformed(tr!("viewer-mesh-err-bad-ascii-stl").into()))?;
                }
                corners.push(v);
                if corners.len() == 3 {
                    b.tri_pts([corners[0], corners[1], corners[2]])?;
                    corners.clear();
                    if b.full() {
                        break;
                    }
                }
            }
            _ => b.tick()?,
        }
    }
    Ok(())
}
