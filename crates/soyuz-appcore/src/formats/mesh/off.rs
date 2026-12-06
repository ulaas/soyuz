//! OFF (Object File Format, Geomview): `OFF` / `COFF` / `NOFF` / `CNOFF` / `STOFF`
//! headers, then `nv nf ne`, vertex lines (the first three numbers; colours, normals
//! and texture coordinates after them are ignored) and face lines `n i1 … in [colour]`
//! (fanned). `#` starts a comment. Counts are checked against the bytes left.

use super::build::Builder;
use crate::formats::LoadError;

fn bad() -> LoadError {
    LoadError::Malformed(tr!("viewer-mesh-err-off").into())
}

pub fn parse(data: &[u8], b: &mut Builder<'_>) -> Result<(), LoadError> {
    let mut lines = data.split(|&c| c == b'\n').map(|l| {
        let l = match l.iter().position(|&c| c == b'#') {
            Some(i) => &l[..i],
            None => l,
        };
        String::from_utf8_lossy(l).into_owned()
    });
    let mut consumed = 0usize;
    let mut next_line = |consumed: &mut usize| -> Option<String> {
        for l in lines.by_ref() {
            *consumed += l.len() + 1;
            if !l.trim().is_empty() {
                return Some(l);
            }
        }
        None
    };
    // Header keyword, maybe with the counts on the same line.
    let first = next_line(&mut consumed).ok_or_else(bad)?;
    let mut toks: Vec<String> = first.split_ascii_whitespace().map(str::to_string).collect();
    let kw = toks.first().cloned().unwrap_or_default();
    let ok_kw = kw.ends_with("OFF")
        && kw.trim_end_matches("OFF").chars().all(|c| matches!(c, 'S' | 'T' | 'C' | 'N'))
        && kw.len() <= 8;
    if !ok_kw {
        return Err(bad());
    }
    toks.remove(0);
    if toks.len() < 2 {
        let l = next_line(&mut consumed).ok_or_else(bad)?;
        toks = l.split_ascii_whitespace().map(str::to_string).collect();
    }
    let count = |i: usize| toks.get(i).and_then(|t| t.parse::<u64>().ok()).ok_or_else(bad);
    let (nv, nf) = (count(0)?, count(1)?);
    if nv > b.caps.max_entities || nf > b.caps.max_entities {
        return Err(LoadError::Limit { key: "viewers.max_entities" });
    }
    // "0 0 0" per vertex and "3 0 1 2" per face at the least.
    let left = data.len().saturating_sub(consumed) as u64 + 1;
    if nv.saturating_mul(6).saturating_add(nf.saturating_mul(8)) > left.saturating_add(nf + nv) {
        return Err(LoadError::Malformed(tr!("viewer-mesh-err-off-counts").into()));
    }
    b.reserve_vertices(nv as usize);
    b.reserve_tris(nf as usize);
    b.part("", None, None);
    for _ in 0..nv {
        let Some(l) = next_line(&mut consumed) else { return Err(truncated()) };
        let mut it = l.split_ascii_whitespace().map(|t| t.parse::<f32>().unwrap_or(f32::NAN));
        let p = [it.next().unwrap_or(f32::NAN), it.next().unwrap_or(f32::NAN), it.next().unwrap_or(f32::NAN)];
        b.vertex(p)?;
        if b.full() {
            return Ok(());
        }
    }
    let mut idx: Vec<u32> = Vec::new();
    for _ in 0..nf {
        // A truncated file keeps the faces read so far.
        let Some(l) = next_line(&mut consumed) else {
            b.warnings.push(tr!("viewer-mesh-err-truncated").into());
            return Ok(());
        };
        let mut it = l.split_ascii_whitespace();
        let n = it.next().and_then(|t| t.parse::<usize>().ok()).unwrap_or(0).min(4096);
        idx.clear();
        for t in it.take(n) {
            idx.push(t.parse::<u32>().unwrap_or(u32::MAX));
        }
        if idx.len() < n {
            b.bad_index += 1;
            continue;
        }
        for k in 1..idx.len().saturating_sub(1) {
            b.tri([idx[0], idx[k], idx[k + 1]])?;
        }
        if b.full() {
            return Ok(());
        }
    }
    Ok(())
}

fn truncated() -> LoadError {
    LoadError::Malformed(tr!("viewer-mesh-err-truncated").into())
}
