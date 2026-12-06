//! Whole-file statistics: bounds, welded vertex count, area, signed volume and the edge
//! manifold check (boundary / non-manifold edges, degenerate triangles). Welding uses
//! exact positions (`-0.0` = `0.0`), so an STL soup and an indexed mesh agree.

use super::MeshStats;
use crate::formats::{LoadCtl, LoadError};

fn key(p: &[f32; 3]) -> [u32; 3] {
    // `+ 0.0` turns −0.0 into 0.0.
    p.map(|c| (c + 0.0).to_bits())
}

pub fn compute(positions: &[[f32; 3]], tris: &[[u32; 3]], ctl: &LoadCtl<'_>) -> Result<MeshStats, LoadError> {
    let mut s = MeshStats { triangles: tris.len(), ..MeshStats::default() };
    // Used vertices (every index was checked by the builder).
    let mut used = vec![false; positions.len()];
    for t in tris {
        for &i in t {
            used[i as usize] = true;
        }
    }
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for (p, _) in positions.iter().zip(&used).filter(|(_, u)| **u) {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    if lo[0] > hi[0] {
        lo = [0.0; 3];
        hi = [0.0; 3];
    }
    s.min = lo;
    s.max = hi;
    s.extent = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    ctl.check()?;

    // Weld: sort the used vertices by position, one id per distinct position.
    let mut order: Vec<u32> = (0..positions.len() as u32).filter(|&i| used[i as usize]).collect();
    drop(used);
    order.sort_unstable_by_key(|&i| key(&positions[i as usize]));
    let mut weld = vec![u32::MAX; positions.len()];
    let mut next = 0u32;
    let mut prev: Option<[u32; 3]> = None;
    for &i in &order {
        let k = key(&positions[i as usize]);
        if prev.is_some_and(|p| p != k) {
            next += 1;
        }
        prev = Some(k);
        weld[i as usize] = next;
    }
    s.vertices = if order.is_empty() { 0 } else { next as usize + 1 };
    drop(order);
    ctl.check()?;

    // Area and volume (f64, relative to the box centre for precision); edges.
    let c =
        [(lo[0] as f64 + hi[0] as f64) / 2.0, (lo[1] as f64 + hi[1] as f64) / 2.0, (lo[2] as f64 + hi[2] as f64) / 2.0];
    let diag2 = s.extent.iter().map(|e| (*e as f64) * (*e as f64)).sum::<f64>();
    let eps = (diag2 * diag2 * 1e-24).max(f64::MIN_POSITIVE);
    let mut edges: Vec<u64> = Vec::with_capacity(tris.len().saturating_mul(3));
    let (mut area, mut vol) = (0f64, 0f64);
    for (n, t) in tris.iter().enumerate() {
        if n & 0xFFFF == 0xFFFF {
            ctl.check()?;
        }
        let p = t.map(|i| {
            let q = positions[i as usize];
            [q[0] as f64 - c[0], q[1] as f64 - c[1], q[2] as f64 - c[2]]
        });
        let u = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]];
        let v = [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]];
        let x = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let len2 = x[0] * x[0] + x[1] * x[1] + x[2] * x[2];
        area += len2.sqrt() / 2.0;
        // Signed tetrahedron volume to the origin: a · (b × c) / 6.
        let (b, cc) = (p[1], p[2]);
        let bxc = [b[1] * cc[2] - b[2] * cc[1], b[2] * cc[0] - b[0] * cc[2], b[0] * cc[1] - b[1] * cc[0]];
        vol += (p[0][0] * bxc[0] + p[0][1] * bxc[1] + p[0][2] * bxc[2]) / 6.0;
        let w = t.map(|i| weld[i as usize]);
        if w[0] == w[1] || w[1] == w[2] || w[0] == w[2] || len2 <= eps {
            s.degenerate += 1;
            continue;
        }
        for (a, b) in [(w[0], w[1]), (w[1], w[2]), (w[2], w[0])] {
            let (lo, hi) = if a < b { (a, b) } else { (b, a) };
            edges.push(((lo as u64) << 32) | hi as u64);
        }
    }
    ctl.check()?;
    edges.sort_unstable();
    let mut i = 0;
    while i < edges.len() {
        let mut j = i + 1;
        while j < edges.len() && edges[j] == edges[i] {
            j += 1;
        }
        match j - i {
            1 => s.boundary_edges += 1,
            2 => {}
            _ => s.non_manifold_edges += 1,
        }
        i = j;
    }
    s.area = area;
    s.volume = vol;
    s.watertight = !edges.is_empty() && s.boundary_edges == 0 && s.non_manifold_edges == 0;
    Ok(s)
}
