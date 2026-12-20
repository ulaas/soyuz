//! The mesh readers' common sink: collects vertices and triangles under the caps,
//! drops triangles with bad indices or non-finite corners, groups them into parts and
//! finishes the [`MeshModel`] (statistics, facts, display copy).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::{Format, Geometry, MeshModel, Model, NEXT_ID, Part, stats};
use crate::formats::{Caps, LoadCtl, LoadError};

/// Parts kept at most; later groups share the last one.
const MAX_PARTS: usize = 4096;
/// Default surface colour.
pub const GREY: [f32; 3] = [0.78, 0.80, 0.84];

pub struct Builder<'c> {
    pub caps: &'c Caps,
    ctl: &'c LoadCtl<'c>,
    max: usize,
    pub positions: Vec<[f32; 3]>,
    pub tris: Vec<[u32; 3]>,
    tri_part: Vec<u16>,
    parts: Vec<Part>,
    by_key: HashMap<(String, Option<String>), u16>,
    cur: u16,
    /// Triangles dropped: a corner is NaN / infinite.
    pub nonfinite: usize,
    /// Triangles dropped: an index points nowhere.
    pub bad_index: usize,
    /// `[viewers] max_entities` was reached: the rest of the file was skipped.
    pub truncated: bool,
    pub warnings: Vec<String>,
    ticks: u32,
}

/// Untrusted names: no control or bidi-override characters, at most 120 characters.
pub fn clean(s: &str) -> String {
    let bidi = |c: char| matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
    s.trim().chars().filter(|c| !c.is_control() && !bidi(*c)).take(120).collect()
}

impl<'c> Builder<'c> {
    pub fn new(caps: &'c Caps, ctl: &'c LoadCtl<'c>) -> Self {
        Builder {
            caps,
            ctl,
            max: usize::try_from(caps.max_entities).unwrap_or(usize::MAX).max(1),
            positions: Vec::new(),
            tris: Vec::new(),
            tri_part: Vec::new(),
            parts: Vec::new(),
            by_key: HashMap::new(),
            cur: 0,
            nonfinite: 0,
            bad_index: 0,
            truncated: false,
            warnings: Vec::new(),
            ticks: 0,
        }
    }

    /// The most vertices / triangles kept.
    pub fn max(&self) -> usize {
        self.max
    }

    /// Stop reading: the caps are reached.
    pub fn full(&self) -> bool {
        self.truncated
    }

    /// Count one step of work; checks for cancellation every few thousand.
    pub fn tick(&mut self) -> Result<(), LoadError> {
        self.ticks = self.ticks.wrapping_add(1);
        if self.ticks & 0x1FFF == 0 {
            self.ctl.check()?;
        }
        Ok(())
    }

    /// Reserve room for about `n` more vertices (bounded by the caps).
    pub fn reserve_vertices(&mut self, n: usize) {
        self.positions.reserve(n.min(self.max.saturating_sub(self.positions.len())).min(1 << 24));
    }

    pub fn reserve_tris(&mut self, n: usize) {
        let n = n.min(self.max.saturating_sub(self.tris.len())).min(1 << 24);
        self.tris.reserve(n);
        self.tri_part.reserve(n);
    }

    /// Add a vertex (kept even when non-finite, so indices stay right; triangles using it
    /// are dropped). Returns its index, `None` when the cap is reached.
    pub fn vertex(&mut self, p: [f32; 3]) -> Result<Option<u32>, LoadError> {
        self.tick()?;
        if self.positions.len() >= self.max || self.positions.len() >= u32::MAX as usize {
            self.truncated = true;
            return Ok(None);
        }
        self.positions.push(p);
        Ok(Some(self.positions.len() as u32 - 1))
    }

    /// A triangle over existing vertices.
    pub fn tri(&mut self, t: [u32; 3]) -> Result<(), LoadError> {
        self.tick()?;
        let n = self.positions.len();
        if t.iter().any(|&i| i as usize >= n) {
            self.bad_index += 1;
            return Ok(());
        }
        if t.iter().any(|&i| self.positions[i as usize].iter().any(|c| !c.is_finite())) {
            self.nonfinite += 1;
            return Ok(());
        }
        if self.tris.len() >= self.max {
            self.truncated = true;
            return Ok(());
        }
        self.tris.push(t);
        self.tri_part.push(self.cur);
        Ok(())
    }

    /// A triangle given by its corners (STL, transformed instances).
    pub fn tri_pts(&mut self, p: [[f32; 3]; 3]) -> Result<(), LoadError> {
        if p.iter().flatten().any(|c| !c.is_finite()) {
            self.tick()?;
            self.nonfinite += 1;
            return Ok(());
        }
        if self.tris.len() >= self.max || self.positions.len() + 3 > self.max {
            self.truncated = true;
            return Ok(());
        }
        let base = self.positions.len() as u32;
        self.positions.extend_from_slice(&p);
        self.tri([base, base + 1, base + 2])
    }

    /// Switch to the part (`name`, `material`); `color` is used when it is new.
    pub fn part(&mut self, name: &str, material: Option<&str>, color: Option<[f32; 3]>) {
        let key = (clean(name), material.map(clean));
        if let Some(&i) = self.by_key.get(&key) {
            self.cur = i;
            return;
        }
        if self.parts.len() >= MAX_PARTS {
            self.cur = (self.parts.len() - 1) as u16;
            return;
        }
        let color = color.filter(|c| c.iter().all(|v| v.is_finite())).map(|c| c.map(|v| v.clamp(0.0, 1.0)));
        self.parts.push(Part {
            name: key.0.clone(),
            material: key.1.clone(),
            color: color.unwrap_or(GREY),
            triangles: 0,
        });
        self.cur = (self.parts.len() - 1) as u16;
        self.by_key.insert(key, self.cur);
    }

    /// Statistics, facts and the display copy.
    pub fn finish(mut self, format: Format, unit: Option<&'static str>) -> Result<MeshModel, LoadError> {
        if self.tris.is_empty() {
            return Err(LoadError::Malformed(tr!("viewer-mesh-err-no-triangles").into()));
        }
        if self.parts.is_empty() {
            self.parts.push(Part { name: String::new(), material: None, color: GREY, triangles: 0 });
        }
        // Count and drop empty parts.
        for &p in &self.tri_part {
            self.parts[p as usize].triangles += 1;
        }
        let mut remap = vec![0u16; self.parts.len()];
        let mut parts = Vec::new();
        for (i, p) in self.parts.drain(..).enumerate() {
            if p.triangles > 0 {
                remap[i] = parts.len() as u16;
                parts.push(p);
            }
        }
        for p in &mut self.tri_part {
            *p = remap[*p as usize];
        }
        let mut st = stats::compute(&self.positions, &self.tris, self.ctl)?;
        st.unit = unit;
        let mut warnings = std::mem::take(&mut self.warnings);
        if self.nonfinite > 0 {
            warnings.push(tr!("viewer-mesh-warn-nonfinite", count = self.nonfinite as u64));
        }
        if self.bad_index > 0 {
            warnings.push(tr!("viewer-mesh-warn-bad-index", count = self.bad_index as u64));
        }
        if self.truncated {
            warnings.push(tr!("viewer-mesh-warn-truncated", limit = self.max as u64));
        }
        let geometry = Geometry {
            colors: parts.iter().map(|p| p.color).collect(),
            positions: std::mem::take(&mut self.positions),
            tris: std::mem::take(&mut self.tris),
            tri_part: std::mem::take(&mut self.tri_part),
        };
        let mut facts = super::stats_rows(&st, parts.len());
        if let Some(u) = unit {
            facts.push((tr!("viewer-mesh-stat-unit").to_string(), u.to_string()));
        }
        let mut m = MeshModel {
            format,
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            display: Model::default(),
            geometry: Arc::new(geometry),
            parts,
            stats: st,
            turntable: true,
            facts,
            warnings,
        };
        m.display = display(&m);
        Ok(m)
    }
}

/// The decimated unit-sphere copy for the preview's turntable painter.
///
/// A model over [`super::DISPLAY_TRIS`] is reduced by vertex clustering: the corners
/// that fall into one cell of a grid become one corner, so the surface stays closed.
/// (Drawing every n-th triangle instead leaves a cloud of specks.)
fn display(m: &MeshModel) -> Model {
    let g = &m.geometry;
    let (c, r) = m.frame();
    let z_up = super::default_z_up(m.format);
    let mut out = Model {
        format: m.format.label(),
        colors: g.colors.clone(),
        total_tris: g.tris.len(),
        extent: m.stats.extent,
        meshes: m.parts.len().max(1),
        ..Model::default()
    };
    // The turntable turns around Y: Z-up files (all but glTF) stand up.
    let unit = |p: [f32; 3]| {
        let q = [(p[0] - c[0]) / r, (p[1] - c[1]) / r, (p[2] - c[2]) / r];
        if z_up { [q[0], q[2], -q[1]] } else { q }
    };
    let budget = super::DISPLAY_TRIS;
    if g.tris.len() <= budget {
        let mut map = vec![u32::MAX; g.positions.len()];
        for (t, &part) in g.tris.iter().zip(&g.tri_part) {
            let tri = t.map(|i| {
                let slot = &mut map[i as usize];
                if *slot == u32::MAX {
                    *slot = out.positions.len() as u32;
                    out.positions.push(unit(g.positions[i as usize]));
                }
                *slot
            });
            out.tris.push(tri);
            out.tri_color.push(part);
        }
        return out;
    }

    // The cell of every corner in a grid with `n` cells along the longest side.
    let (min, e) = (m.stats.min, m.stats.extent);
    let longest = e[0].max(e[1]).max(e[2]).max(f32::MIN_POSITIVE);
    let cells = |n: u32, into: &mut Vec<u64>| {
        let k = n as f32 / longest;
        into.clear();
        into.extend(g.positions.iter().map(|p| {
            let ax = |a: usize| (((p[a] - min[a]) * k) as u64).min(u64::from(n));
            ax(0) | ax(1) << 21 | ax(2) << 42
        }));
    };
    // Triangles left by that grid (an upper bound: equal ones are counted apiece).
    let left = |cell: &[u64]| {
        g.tris
            .iter()
            .filter(|t| {
                let [a, b, c] = t.map(|i| cell[i as usize]);
                a != b && b != c && a != c
            })
            .count()
    };
    // The finest grid within the budget.
    let mut cell = Vec::with_capacity(g.positions.len());
    let (mut lo, mut hi) = (8u32, 4096u32);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        cells(mid, &mut cell);
        if left(&cell) <= budget { lo = mid } else { hi = mid - 1 }
    }
    cells(lo, &mut cell);

    let mut slot_of: HashMap<u64, u32> = HashMap::new();
    let mut sums: Vec<([f64; 3], u32)> = Vec::new();
    let slots: Vec<u32> = cell
        .iter()
        .zip(&g.positions)
        .map(|(&k, p)| {
            let s = *slot_of.entry(k).or_insert_with(|| {
                sums.push(([0.0; 3], 0));
                sums.len() as u32 - 1
            });
            let (sum, n) = &mut sums[s as usize];
            for a in 0..3 {
                sum[a] += f64::from(p[a]);
            }
            *n += 1;
            s
        })
        .collect();
    // Each cell's corner: the middle of the corners it replaces.
    out.positions = sums
        .iter()
        .map(|(s, n)| {
            let n = f64::from((*n).max(1));
            unit([(s[0] / n) as f32, (s[1] / n) as f32, (s[2] / n) as f32])
        })
        .collect();
    let mut seen = std::collections::HashSet::new();
    for (t, &part) in g.tris.iter().zip(&g.tri_part) {
        let tri = t.map(|i| slots[i as usize]);
        if tri[0] == tri[1] || tri[1] == tri[2] || tri[0] == tri[2] {
            continue;
        }
        let mut key = tri;
        key.sort_unstable();
        if seen.insert(key) {
            out.tris.push(tri);
            out.tri_color.push(part);
        }
    }
    // Triangles far smaller than any cell (a long thin strip of them): nothing a grid
    // can keep, so every n-th one is shown.
    if out.tris.len() < budget / 16 {
        out.positions.clear();
        out.tris.clear();
        out.tri_color.clear();
        let step = g.tris.len().div_ceil(budget).max(1);
        for (t, &part) in g.tris.iter().zip(&g.tri_part).step_by(step) {
            let at = out.positions.len() as u32;
            out.positions.extend(t.map(|i| unit(g.positions[i as usize])));
            out.tris.push([at, at + 1, at + 2]);
            out.tri_color.push(part);
        }
    }
    out
}
