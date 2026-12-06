//! The Scene2D family in the terminal: the drawing rasterized onto a Braille canvas (2 × 4
//! dots per cell), then the layer list, the facts and the warnings. Owned by the Scene2D
//! family agent (docs/VIEWERS-CONTRACT.md).

use std::collections::HashSet;

use soyuz_appcore::formats::Format;
use soyuz_appcore::formats::scene2d::{self, Scene2D, Shape};
use soyuz_appcore::tr;

/// Canvas size in cells.
const COLS: usize = 72;
const ROWS: usize = 22;
/// Most line segments rasterized (huge drawings stay quick).
const MAX_SEGMENTS: usize = 2_000_000;
/// Most layers listed.
const MAX_LAYERS: usize = 40;

/// A Braille dot canvas.
struct Canvas {
    w: usize,
    h: usize,
    dots: Vec<bool>,
}

impl Canvas {
    fn new(cols: usize, rows: usize) -> Self {
        Canvas { w: cols * 2, h: rows * 4, dots: vec![false; cols * 2 * rows * 4] }
    }

    fn set(&mut self, x: f64, y: f64) {
        if x >= 0.0 && y >= 0.0 && (x as usize) < self.w && (y as usize) < self.h {
            self.dots[y as usize * self.w + x as usize] = true;
        }
    }

    /// A line between dot positions (clipped to a generous box first).
    fn line(&mut self, a: [f64; 2], b: [f64; 2]) {
        let lim = (self.w + self.h) as f64 * 4.0;
        if [a[0], a[1], b[0], b[1]].iter().any(|v| !v.is_finite() || v.abs() > lim) {
            return;
        }
        let n = ((b[0] - a[0]).abs().max((b[1] - a[1]).abs()).ceil() as usize).max(1);
        for i in 0..=n {
            let t = i as f64 / n as f64;
            self.set(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
        }
    }

    fn rows(&self) -> Vec<String> {
        // Dot bits of a Braille cell: (dx, dy) → bit.
        const BITS: [[u32; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];
        (0..self.h / 4)
            .map(|r| {
                (0..self.w / 2)
                    .map(|c| {
                        let mut v = 0;
                        for (dy, row) in BITS.iter().enumerate() {
                            for (dx, bit) in row.iter().enumerate() {
                                if self.dots[(r * 4 + dy) * self.w + c * 2 + dx] {
                                    v |= bit;
                                }
                            }
                        }
                        char::from_u32(0x2800 + v).unwrap_or(' ')
                    })
                    .collect::<String>()
                    .trim_end_matches('\u{2800}')
                    .to_string()
            })
            .collect()
    }
}

/// The drawing on a `cols` × `rows` Braille canvas (layers off in the file stay hidden).
pub fn raster(m: &Scene2D, cols: usize, rows: usize) -> Vec<String> {
    let mut cv = Canvas::new(cols.max(1), rows.max(1));
    let Some([lo, hi]) = m.bounds else { return Vec::new() };
    let (w, h) = ((hi[0] - lo[0]).max(1e-12), (hi[1] - lo[1]).max(1e-12));
    let (dw, dh) = (cv.w as f64 - 1.0, cv.h as f64 - 1.0);
    let s = (dw / w).min(dh / h);
    let (ox, oy) = ((dw - w * s) / 2.0, (dh - h * s) / 2.0);
    let to = |p: [f64; 2]| [ox + (p[0] - lo[0]) * s, dh - (oy + (p[1] - lo[1]) * s)];
    let none = HashSet::new();
    let mut budget = MAX_SEGMENTS;
    let poly = |cv: &mut Canvas, pts: &[[f64; 2]], closed: bool, budget: &mut usize| {
        for w in pts.windows(2) {
            if *budget == 0 {
                return;
            }
            *budget -= 1;
            cv.line(to(w[0]), to(w[1]));
        }
        if closed && pts.len() > 2 {
            cv.line(to(pts[pts.len() - 1]), to(pts[0]));
        }
        if pts.len() == 1 {
            let p = to(pts[0]);
            cv.set(p[0], p[1]);
        }
    };
    for e in m.shown_entities(&none) {
        match &e.shape {
            Shape::Polyline { points, closed } => poly(&mut cv, points, *closed, &mut budget),
            Shape::Arc { center, radius, start, sweep } => {
                let n = scene2d::arc_segments(radius * s, *sweep).min(256);
                poly(&mut cv, &scene2d::arc_points(*center, *radius, *start, *sweep, n), false, &mut budget);
            }
            // Faint fills are background shading (a piano roll's black-key rows): outlines
            // of them would only be noise on the dot canvas.
            Shape::Fill { .. } if e.color[3] < 64 => {}
            Shape::Fill { loops, .. } => {
                for l in loops {
                    poly(&mut cv, l, true, &mut budget);
                }
            }
            Shape::Point { at } => {
                let p = to(*at);
                cv.set(p[0], p[1]);
            }
            // Text is too small for dots; its anchor marks the spot.
            Shape::Text { at, .. } => {
                let p = to(*at);
                cv.set(p[0], p[1]);
            }
        }
        if budget == 0 {
            break;
        }
    }
    cv.rows()
}

/// The lines of a parsed model: the drawing, its layers, facts and warnings.
pub fn lines(m: &Scene2D) -> Vec<String> {
    let safe = crate::dialog::safe;
    let mut out = raster(m, COLS, ROWS);
    if !out.is_empty() {
        out.push(String::new());
    }
    if m.bounds.is_some() && !m.layers.is_empty() {
        let shown = m.layers.iter().filter(|l| l.visible).count();
        out.push(tr!("viewer-cad-tui-layers", shown = shown as u64, count = m.layers.len() as u64).to_string());
        for l in m.layers.iter().take(MAX_LAYERS) {
            let mark = if l.visible { '■' } else { '□' };
            out.push(format!("  {mark} {} ({})", safe(&l.name), l.entities));
        }
        if m.layers.len() > MAX_LAYERS {
            out.push(format!("  … +{}", m.layers.len() - MAX_LAYERS));
        }
        out.push(String::new());
    }
    out.extend(m.facts.iter().map(|(k, v)| format!("{}: {}", safe(k), safe(v))));
    if !m.warnings.is_empty() {
        out.push(String::new());
        out.extend(m.warnings.iter().map(|w| format!("! {}", safe(w))));
    }
    out
}

/// The "<format> viewer coming" placeholder.
pub fn coming(f: Format) -> Vec<String> {
    vec![tr!("viewer-cad-coming", format = f.label()).to_string()]
}

#[cfg(test)]
mod tests {
    use soyuz_appcore::formats::{Caps, Input, LoadCtl};

    use super::*;

    #[test]
    fn a_square_and_its_layers_in_braille() {
        let dxf = "0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n0\nLAYER\n2\nWalls\n62\n1\n70\n0\n0\nLAYER\n2\nHidden\n62\n-3\n70\n0\n0\nENDTAB\n0\nENDSEC\n\
                   0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n8\nWalls\n90\n4\n70\n1\n10\n0\n20\n0\n10\n10\n20\n0\n10\n10\n20\n10\n10\n0\n20\n10\n\
                   0\nLINE\n8\nHidden\n10\n0\n20\n0\n11\n10\n21\n10\n0\nENDSEC\n0\nEOF\n";
        let m =
            scene2d::load(Format::Dxf, Input::Bytes(dxf.as_bytes()), &Caps::default(), &LoadCtl::default()).unwrap();
        let rows = raster(&m, 10, 5);
        assert_eq!(rows.len(), 5);
        // The square's left edge fills the first column of dots on every row.
        assert!(rows.iter().all(|r| r.chars().next().is_some_and(|c| (c as u32) & 0x47 != 0)), "{rows:?}");
        // The diagonal is on a hidden layer: the middle of the square stays empty.
        let mid: Vec<char> = rows[2].chars().collect();
        assert!(mid.len() < 3 || mid[2..mid.len().min(8)].iter().all(|&c| c == '\u{2800}'), "{rows:?}");
        let text = lines(&m).join("\n");
        assert!(text.contains("■ Walls (1)") && text.contains("□ Hidden (1)"), "{text}");
    }
}
