//! Geometry for the DXF loader: 2D affine transforms (block references, mirrored OCS),
//! polyline bulges, ellipses, NURBS curves (de Boor) and the even-odd triangulation of
//! filled areas. Every loop is bounded by its inputs or by an explicit cap.

use std::f64::consts::{PI, TAU};

pub type P = [f64; 2];

/// `x' = a·x + b·y + e`, `y' = c·x + d·y + f`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Affine {
    pub const IDENTITY: Affine = Affine { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    pub fn translate(x: f64, y: f64) -> Affine {
        Affine { e: x, f: y, ..Affine::IDENTITY }
    }

    pub fn rotate(r: f64) -> Affine {
        let (s, c) = r.sin_cos();
        Affine { a: c, b: -s, c: s, d: c, e: 0.0, f: 0.0 }
    }

    pub fn scale(x: f64, y: f64) -> Affine {
        Affine { a: x, d: y, ..Affine::IDENTITY }
    }

    /// `self ∘ o` (apply `o` first).
    pub fn then(&self, o: &Affine) -> Affine {
        Affine {
            a: self.a * o.a + self.b * o.c,
            b: self.a * o.b + self.b * o.d,
            c: self.c * o.a + self.d * o.c,
            d: self.c * o.b + self.d * o.d,
            e: self.a * o.e + self.b * o.f + self.e,
            f: self.c * o.e + self.d * o.f + self.f,
        }
    }

    pub fn apply(&self, p: P) -> P {
        [self.a * p[0] + self.b * p[1] + self.e, self.c * p[0] + self.d * p[1] + self.f]
    }

    /// Apply to a direction (no translation).
    pub fn apply_v(&self, v: P) -> P {
        [self.a * v[0] + self.b * v[1], self.c * v[0] + self.d * v[1]]
    }

    pub fn det(&self) -> f64 {
        self.a * self.d - self.b * self.c
    }

    /// Uniform scale (`sqrt |det|`).
    pub fn scale_factor(&self) -> f64 {
        self.det().abs().sqrt()
    }

    /// `Some((scale, rotation, mirrored))` when this is a similarity (circles stay circles).
    pub fn similarity(&self) -> Option<(f64, f64, bool)> {
        let sx = self.a.hypot(self.c);
        let sy = self.b.hypot(self.d);
        let dot = self.a * self.b + self.c * self.d;
        if sx <= 0.0 || (sx - sy).abs() > 1e-9 * sx.max(1.0) || dot.abs() > 1e-9 * sx * sy.max(1.0) {
            return None;
        }
        Some((sx, self.c.atan2(self.a), self.det() < 0.0))
    }

    pub fn is_finite(&self) -> bool {
        [self.a, self.b, self.c, self.d, self.e, self.f].iter().all(|v| v.is_finite())
    }
}

/// The points of a bulge arc from `a` to `b` (`bulge` = tan(sweep / 4)), without `a`,
/// ending with `b`.
pub fn bulge_points(a: P, b: P, bulge: f64, out: &mut Vec<P>) {
    if bulge.abs() < 1e-9 || !bulge.is_finite() || a == b {
        out.push(b);
        return;
    }
    let sweep = 4.0 * bulge.clamp(-1e6, 1e6).atan();
    let chord = (b[0] - a[0]).hypot(b[1] - a[1]);
    let r = chord / (2.0 * (sweep / 2.0).sin()).abs();
    // Centre: on the chord's normal, at distance r·cos(sweep/2) from its middle.
    let m = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    let n = [-(b[1] - a[1]) / chord, (b[0] - a[0]) / chord];
    let h = r * (sweep / 2.0).cos() * sweep.signum();
    let c = [m[0] + n[0] * h, m[1] + n[1] * h];
    let start = (a[1] - c[1]).atan2(a[0] - c[0]);
    let segs = ((sweep.abs() / (PI / 48.0)).ceil() as usize).clamp(2, 96);
    for i in 1..segs {
        let t = start + sweep * i as f64 / segs as f64;
        out.push([c[0] + r * t.cos(), c[1] + r * t.sin()]);
    }
    out.push(b);
}

/// An elliptical arc: centre, major axis end (relative), minor / major ratio, parameter
/// range (radians; `p1 < p0` wraps).
pub fn ellipse_points(c: P, major: P, ratio: f64, p0: f64, p1: f64) -> Vec<P> {
    let mut sweep = p1 - p0;
    if sweep <= 1e-12 {
        sweep += TAU;
    }
    let sweep = sweep.min(TAU);
    let minor = [-major[1] * ratio, major[0] * ratio];
    let segs = ((sweep / (PI / 48.0)).ceil() as usize).clamp(4, 96);
    (0..=segs)
        .map(|i| {
            let t = p0 + sweep * i as f64 / segs as f64;
            let (s, co) = t.sin_cos();
            [c[0] + major[0] * co + minor[0] * s, c[1] + major[1] * co + minor[1] * s]
        })
        .collect()
}

/// Largest NURBS degree evaluated.
const MAX_DEGREE: usize = 11;

/// Sample a NURBS curve (de Boor). `None` when the data is inconsistent (wrong knot count,
/// decreasing knots, degree out of range): the caller falls back to fit points.
// De Boor's recurrence reads clearest with indices.
#[allow(clippy::needless_range_loop)]
pub fn nurbs_points(degree: usize, knots: &[f64], ctrl: &[P], weights: &[f64]) -> Option<Vec<P>> {
    let n = ctrl.len();
    let p = degree;
    if p == 0 || p > MAX_DEGREE || n < p + 1 || knots.len() != n + p + 1 {
        return None;
    }
    if knots.windows(2).any(|w| w[1] < w[0]) || knots.iter().any(|k| !k.is_finite()) {
        return None;
    }
    let w = |i: usize| -> f64 {
        match weights.get(i) {
            Some(&v) if weights.len() == n && v.is_finite() && v > 0.0 => v,
            _ => 1.0,
        }
    };
    let (u0, u1) = (knots[p], knots[n]);
    if u1.partial_cmp(&u0) != Some(std::cmp::Ordering::Greater) {
        return None;
    }
    let samples = (n * 8).clamp(16, 1024);
    let mut out = Vec::with_capacity(samples + 1);
    let mut d = [[0.0f64; 3]; MAX_DEGREE + 1];
    for s in 0..=samples {
        let u = u0 + (u1 - u0) * s as f64 / samples as f64;
        // Span k: knots[k] <= u < knots[k + 1], k in p..n.
        let mut k = p;
        while k + 1 < n && knots[k + 1] <= u {
            k += 1;
        }
        for j in 0..=p {
            let i = k + j - p;
            let wi = w(i);
            d[j] = [ctrl[i][0] * wi, ctrl[i][1] * wi, wi];
        }
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = k + j - p;
                let den = knots[i + p + 1 - r] - knots[i];
                let a = if den.abs() < 1e-300 { 0.0 } else { (u - knots[i]) / den };
                for c in 0..3 {
                    d[j][c] = (1.0 - a) * d[j - 1][c] + a * d[j][c];
                }
            }
        }
        let h = d[p];
        if h[2].abs() < 1e-300 {
            return None;
        }
        out.push([h[0] / h[2], h[1] / h[2]]);
    }
    Some(out)
}

/// A smooth curve through `fit` points (Catmull-Rom, 8 steps per span).
pub fn fit_curve(fit: &[P], closed: bool) -> Vec<P> {
    let n = fit.len();
    if n < 3 {
        return fit.to_vec();
    }
    let get = |i: isize| -> P {
        if closed { fit[i.rem_euclid(n as isize) as usize] } else { fit[i.clamp(0, n as isize - 1) as usize] }
    };
    let spans = if closed { n } else { n - 1 };
    let mut out = Vec::with_capacity(spans * 8 + 1);
    for s in 0..spans as isize {
        let (p0, p1, p2, p3) = (get(s - 1), get(s), get(s + 1), get(s + 2));
        for k in 0..8 {
            let t = k as f64 / 8.0;
            let (t2, t3) = (t * t, t * t * t);
            let f = |a: f64, b: f64, c: f64, d: f64| {
                0.5 * (2.0 * b
                    + (-a + c) * t
                    + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2
                    + (-a + 3.0 * b - 3.0 * c + d) * t3)
            };
            out.push([f(p0[0], p1[0], p2[0], p3[0]), f(p0[1], p1[1], p2[1], p3[1])]);
        }
    }
    out.push(if closed { fit[0] } else { fit[n - 1] });
    out
}

/// Most edges triangulated in one fill; larger fills stay outlines.
const MAX_FILL_EDGES: usize = 20_000;
/// Most triangles of one fill.
const MAX_FILL_TRIS: usize = 400_000;

/// Triangles (3 points each) of the even-odd interior of `loops`, by horizontal slabs:
/// between two consecutive vertex heights, the crossing edges pair up into trapezoids.
/// Empty when the fill is too large (the caller draws the outline).
pub fn triangulate(loops: &[Vec<P>]) -> Vec<P> {
    struct Edge {
        lo: P,
        hi: P,
    }
    let mut edges = Vec::new();
    for l in loops {
        if l.len() < 3 {
            continue;
        }
        for i in 0..l.len() {
            let (a, b) = (l[i], l[(i + 1) % l.len()]);
            if a[1] == b[1] || !a[1].is_finite() || !b[1].is_finite() || !a[0].is_finite() || !b[0].is_finite() {
                continue;
            }
            let (lo, hi) = if a[1] < b[1] { (a, b) } else { (b, a) };
            edges.push(Edge { lo, hi });
        }
    }
    if edges.is_empty() || edges.len() > MAX_FILL_EDGES {
        return Vec::new();
    }
    edges.sort_by(|a, b| a.lo[1].total_cmp(&b.lo[1]));
    let mut ys: Vec<f64> = edges.iter().flat_map(|e| [e.lo[1], e.hi[1]]).collect();
    ys.sort_by(f64::total_cmp);
    ys.dedup();
    let x_at = |e: &Edge, y: f64| e.lo[0] + (e.hi[0] - e.lo[0]) * (y - e.lo[1]) / (e.hi[1] - e.lo[1]);
    let mut out = Vec::new();
    let mut active: Vec<usize> = Vec::new();
    let mut next = 0;
    let mut cross: Vec<(f64, f64, f64)> = Vec::new();
    for w in ys.windows(2) {
        let (y0, y1) = (w[0], w[1]);
        while next < edges.len() && edges[next].lo[1] <= y0 {
            active.push(next);
            next += 1;
        }
        active.retain(|&i| edges[i].hi[1] > y0);
        cross.clear();
        let ym = (y0 + y1) / 2.0;
        for &i in &active {
            let e = &edges[i];
            if e.lo[1] <= y0 && e.hi[1] >= y1 {
                cross.push((x_at(e, ym), x_at(e, y0), x_at(e, y1)));
            }
        }
        cross.sort_by(|a, b| a.0.total_cmp(&b.0));
        for pair in cross.as_chunks::<2>().0 {
            let (l, r) = (pair[0], pair[1]);
            let (a, b, c, d) = ([l.1, y0], [r.1, y0], [r.2, y1], [l.2, y1]);
            out.extend_from_slice(&[a, b, c, a, c, d]);
        }
        if out.len() / 3 > MAX_FILL_TRIS {
            return Vec::new();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: P, b: P) -> bool {
        (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
    }

    #[test]
    fn half_circle_bulge() {
        let mut out = vec![[0.0, 0.0]];
        bulge_points([0.0, 0.0], [2.0, 0.0], 1.0, &mut out);
        assert!(close(*out.last().unwrap(), [2.0, 0.0]));
        // Bulge 1 counter-clockwise from (0,0) to (2,0): the arc dips below the chord.
        for p in &out {
            assert!(((p[0] - 1.0).hypot(p[1]) - 1.0).abs() < 1e-9);
            assert!(p[1] <= 1e-9);
        }
        assert!(out.iter().any(|p| close(*p, [1.0, -1.0])));
    }

    #[test]
    fn clamped_quadratic_is_a_bezier() {
        let ctrl = [[0.0, 0.0], [1.0, 2.0], [2.0, 0.0]];
        let pts = nurbs_points(2, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], &ctrl, &[]).unwrap();
        assert!(close(pts[0], [0.0, 0.0]));
        assert!(close(*pts.last().unwrap(), [2.0, 0.0]));
        let mid = pts[pts.len() / 2];
        assert!(close(mid, [1.0, 1.0]), "{mid:?}");
        assert!(nurbs_points(2, &[0.0, 1.0], &ctrl, &[]).is_none());
        assert!(nurbs_points(2, &[0.0, 0.0, 0.0, 1.0, 0.5, 1.0], &ctrl, &[]).is_none());
    }

    #[test]
    fn rational_quarter_circle() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let pts =
            nurbs_points(2, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], &[[1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], &[1.0, w, 1.0])
                .unwrap();
        for p in pts {
            assert!((p[0].hypot(p[1]) - 1.0).abs() < 1e-9);
        }
    }

    #[test]
    fn square_with_hole_area() {
        let outer = vec![[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        let hole = vec![[1.0, 1.0], [3.0, 1.0], [3.0, 3.0], [1.0, 3.0]];
        let t = triangulate(&[outer, hole]);
        let area: f64 = t
            .as_chunks::<3>()
            .0
            .iter()
            .map(|c| {
                ((c[1][0] - c[0][0]) * (c[2][1] - c[0][1]) - (c[2][0] - c[0][0]) * (c[1][1] - c[0][1])).abs() / 2.0
            })
            .sum();
        assert!((area - 12.0).abs() < 1e-9, "{area}");
    }

    #[test]
    fn similarity_detects_mirror() {
        let m = Affine::rotate(0.5).then(&Affine::scale(-2.0, 2.0));
        let (s, _, mir) = m.similarity().unwrap();
        assert!((s - 2.0).abs() < 1e-12 && mir);
        assert!(Affine::scale(1.0, 2.0).similarity().is_none());
    }
}
