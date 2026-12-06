//! Family **Scene2D**: 2D vector scenes (wave 1: DXF drawings, and DWG version facts).
//!
//! Owned by the CAD agent (`docs/VIEWERS-CONTRACT.md`). The model is drawing-unit
//! geometry in layers; the painters (`soyuz-app` `ui::editors::view::cad`, `soyuz-tui`
//! `view::editor::view::cad`) transform it to the screen, cull it with the [`SpatialIndex`]
//! and pick a level of detail (arcs are tessellated per zoom with [`arc_segments`]).
//!
//! * [`reader`]: the DXF group-code reader (ASCII and "AutoCAD Binary DXF").
//! * [`dxf`]: sections, tables, blocks and entities → [`Scene2D`] (block references are
//!   expanded with a depth limit, a cycle guard and an entity budget).
//! * [`geom`]: affine transforms, bulges, NURBS (de Boor), fill triangulation.
//! * [`aci`]: the AutoCAD Color Index palette.
//! * [`geo`]: GPS tracks and maps (GPX, KML / KMZ, GeoJSON) projected to metres, with
//!   track statistics and elevation profiles ([`Scene2D::geo`]).
//!
//! Untrusted input: every count is checked against [`Caps`] (`max_entities` for the file's
//! entities and the expanded drawing, `max_depth` for nested blocks), no allocation is
//! sized from a header count, and every string is cleaned of control characters.

pub mod aci;
pub mod dxf;
pub mod geo;
pub mod geom;
pub mod midi;
pub mod reader;
#[cfg(test)]
mod tests;

use super::{Caps, Format, Input, LoadCtl, LoadError};

/// The family's parsers and painters are finished: its formats route to the viewer and
/// the preview automatically ([`super::Family::ready`]).
pub const READY: bool = true;

/// An RGBA colour (`[r, g, b, a]`, straight alpha).
pub type Rgba = [u8; 4];

/// The "ink" colour: ACI 7 (and BYBLOCK at the top level), white on a dark background and
/// black on a light one. The painters substitute their foreground for it.
pub const INK: Rgba = [0, 0, 0, 0];

/// A layer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layer {
    pub name: String,
    pub color: Rgba,
    /// Shown when the drawing opens (the layer is on and not frozen).
    pub visible: bool,
    /// Frozen in the file (also not [`Layer::visible`]).
    pub frozen: bool,
    /// Entities drawn on this layer.
    pub entities: u32,
}

/// Horizontal text alignment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Vertical text alignment (`Baseline`: the insertion point is on the first line's baseline).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VAlign {
    #[default]
    Baseline,
    Bottom,
    Middle,
    Top,
}

/// One primitive in drawing units.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// An open or closed polyline (lines, polylines with their bulges, ellipses, splines).
    Polyline { points: Vec<[f64; 2]>, closed: bool },
    /// A circular arc: centre, radius, start angle and signed sweep (radians,
    /// counter-clockwise positive; a circle sweeps `TAU`). Tessellated per zoom.
    Arc { center: [f64; 2], radius: f64, start: f64, sweep: f64 },
    /// A filled area: its boundary `loops` (outline when fills are off) and the triangles
    /// of its even-odd interior (`tris`, three points each). `hatch`: a solid HATCH (follows
    /// `[viewers.cad_view] hatch_fill`); otherwise SOLID / arrowheads, always filled.
    Fill { loops: Vec<Vec<[f64; 2]>>, tris: Vec<[f64; 2]>, hatch: bool },
    /// Text (one or more lines): anchor point, cap height, rotation (radians), alignment.
    Text { at: [f64; 2], height: f64, rotation: f64, text: String, h: HAlign, v: VAlign },
    /// A point (drawn as a dot).
    Point { at: [f64; 2] },
}

/// One entity: a shape on a layer with its colour and line weight (mm; 0 = thin).
#[derive(Clone, Debug, PartialEq)]
pub struct Entity {
    pub layer: u32,
    pub color: Rgba,
    pub weight_mm: f32,
    pub shape: Shape,
}

/// A loaded 2D scene.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene2D {
    pub format: Format,
    pub layers: Vec<Layer>,
    pub entities: Vec<Entity>,
    /// Bounding box `[min, max]` in drawing units (`None`: nothing to draw, e.g. DWG facts).
    pub bounds: Option<[[f64; 2]; 2]>,
    /// The drawing unit's short name (`mm`, `in`; empty when unitless).
    pub units: String,
    /// Facts for the info card / preview (version, units, counts).
    pub facts: Vec<(String, String)>,
    /// Problems that did not stop the load (unknown entities skipped, caps hit).
    pub warnings: Vec<String>,
    /// Entity boxes binned on a grid (culling).
    pub index: SpatialIndex,
    /// A geographic scene (GPX / KML / GeoJSON): the projection behind the drawing's metres
    /// and the tracks' profiles. `None` for drawings.
    pub geo: Option<geo::GeoInfo>,
}

impl Scene2D {
    /// An empty scene of `format` (DWG facts, drawings without entities).
    pub fn empty(format: Format) -> Self {
        Scene2D {
            format,
            layers: Vec::new(),
            entities: Vec::new(),
            bounds: None,
            units: String::new(),
            facts: Vec::new(),
            warnings: Vec::new(),
            index: SpatialIndex::default(),
            geo: None,
        }
    }

    /// Layer `i` is shown, given the view's toggles (`toggled`: layers flipped from their
    /// state in the file).
    pub fn layer_shown(&self, i: u32, toggled: &std::collections::HashSet<u32>) -> bool {
        let base = self.layers.get(i as usize).is_none_or(|l| l.visible);
        base != toggled.contains(&i)
    }

    /// Entities drawn with `toggled` layers flipped (tests, the terminal).
    pub fn shown_entities<'a>(
        &'a self,
        toggled: &'a std::collections::HashSet<u32>,
    ) -> impl Iterator<Item = &'a Entity> + 'a {
        self.entities.iter().filter(move |e| self.layer_shown(e.layer, toggled))
    }
}

/// A uniform grid over the drawing's bounds; each cell lists the entities whose box meets
/// it (entities covering many cells go to `big`, checked every time).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpatialIndex {
    /// Per entity: `[min_x, min_y, max_x, max_y]`.
    pub boxes: Vec<[f64; 4]>,
    origin: [f64; 2],
    cell: [f64; 2],
    cols: usize,
    rows: usize,
    /// CSR: `items[starts[c]..starts[c + 1]]` are cell `c`'s entities.
    starts: Vec<u32>,
    items: Vec<u32>,
    big: Vec<u32>,
}

/// Cells one entity may occupy before it goes to the `big` list.
const MAX_CELLS_PER_ENTITY: usize = 16;

impl SpatialIndex {
    /// Bin `entities` over `bounds`.
    pub fn build(entities: &[Entity], bounds: Option<[[f64; 2]; 2]>) -> SpatialIndex {
        let boxes: Vec<[f64; 4]> = entities.iter().map(|e| shape_box(&e.shape)).collect();
        let Some([lo, hi]) = bounds else {
            let big = (0..boxes.len() as u32).collect();
            return SpatialIndex { boxes, big, ..Default::default() };
        };
        let n = boxes.len().max(1);
        let side = ((n as f64).sqrt() / 2.0).ceil().clamp(1.0, 256.0) as usize;
        let (w, h) = ((hi[0] - lo[0]).max(1e-9), (hi[1] - lo[1]).max(1e-9));
        let (cols, rows) = if w >= h {
            (side, ((side as f64 * h / w).ceil() as usize).clamp(1, 256))
        } else {
            (((side as f64 * w / h).ceil() as usize).clamp(1, 256), side)
        };
        let cell = [w / cols as f64, h / rows as f64];
        let mut idx = SpatialIndex { boxes, origin: lo, cell, cols, rows, ..Default::default() };
        let mut counts = vec![0u32; cols * rows + 1];
        let mut spans = Vec::with_capacity(idx.boxes.len());
        for (i, b) in idx.boxes.iter().enumerate() {
            let s = idx.span(*b);
            let cells = (s.2 - s.0 + 1) * (s.3 - s.1 + 1);
            if cells > MAX_CELLS_PER_ENTITY {
                idx.big.push(i as u32);
                spans.push(None);
                continue;
            }
            for r in s.1..=s.3 {
                for c in s.0..=s.2 {
                    counts[r * cols + c] += 1;
                }
            }
            spans.push(Some(s));
        }
        let mut starts = Vec::with_capacity(counts.len());
        let mut acc = 0u32;
        for c in &counts {
            starts.push(acc);
            acc += c;
        }
        let mut fill = starts.clone();
        let mut items = vec![0u32; acc as usize];
        for (i, s) in spans.iter().enumerate() {
            let Some(s) = s else { continue };
            for r in s.1..=s.3 {
                for c in s.0..=s.2 {
                    let k = r * cols + c;
                    items[fill[k] as usize] = i as u32;
                    fill[k] += 1;
                }
            }
        }
        idx.starts = starts;
        idx.items = items;
        idx
    }

    /// The cell span `(c0, r0, c1, r1)` of box `b` (clamped to the grid).
    fn span(&self, b: [f64; 4]) -> (usize, usize, usize, usize) {
        let cl = |v: f64, o: f64, s: f64, n: usize| -> usize {
            let x = ((v - o) / s).floor();
            if x.is_nan() || x < 0.0 { 0 } else { (x as usize).min(n - 1) }
        };
        (
            cl(b[0], self.origin[0], self.cell[0], self.cols),
            cl(b[1], self.origin[1], self.cell[1], self.rows),
            cl(b[2], self.origin[0], self.cell[0], self.cols),
            cl(b[3], self.origin[1], self.cell[1], self.rows),
        )
    }

    /// Entities whose box meets `[min_x, min_y, max_x, max_y]`, ascending (drawing order).
    pub fn query(&self, r: [f64; 4]) -> Vec<u32> {
        let meets = |b: &[f64; 4]| b[0] <= r[2] && b[2] >= r[0] && b[1] <= r[3] && b[3] >= r[1];
        let mut out: Vec<u32> = self.big.iter().copied().filter(|&i| meets(&self.boxes[i as usize])).collect();
        if self.cols > 0 {
            let s = self.span(r);
            for row in s.1..=s.3 {
                for c in s.0..=s.2 {
                    let k = row * self.cols + c;
                    let (a, b) = (self.starts[k] as usize, self.starts[k + 1] as usize);
                    out.extend(self.items[a..b].iter().copied().filter(|&i| meets(&self.boxes[i as usize])));
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// A conservative box of `s` (`[min_x, min_y, max_x, max_y]`).
pub fn shape_box(s: &Shape) -> [f64; 4] {
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    let mut add = |p: [f64; 2]| {
        b[0] = b[0].min(p[0]);
        b[1] = b[1].min(p[1]);
        b[2] = b[2].max(p[0]);
        b[3] = b[3].max(p[1]);
    };
    match s {
        Shape::Polyline { points, .. } => points.iter().for_each(|p| add(*p)),
        Shape::Fill { loops, .. } => loops.iter().flatten().for_each(|p| add(*p)),
        Shape::Point { at } => add(*at),
        Shape::Arc { center, radius, start, sweep } => {
            let r = radius.abs();
            if sweep.abs() >= std::f64::consts::TAU - 1e-9 {
                add([center[0] - r, center[1] - r]);
                add([center[0] + r, center[1] + r]);
            } else {
                let (a0, a1) = if *sweep >= 0.0 { (*start, start + sweep) } else { (start + sweep, *start) };
                let at = |a: f64| [center[0] + r * a.cos(), center[1] + r * a.sin()];
                add(at(a0));
                add(at(a1));
                // The axis extremes the arc passes.
                let q = std::f64::consts::FRAC_PI_2;
                let mut k = (a0 / q).ceil();
                while k * q <= a1 && k * q - a0 < std::f64::consts::TAU + q {
                    add(at(k * q));
                    k += 1.0;
                }
            }
        }
        Shape::Text { at, height, text, .. } => {
            let lines = text.lines().count().max(1) as f64;
            let longest = text.lines().map(|l| l.chars().count()).max().unwrap_or(0) as f64;
            let r = height.abs() * (longest * 0.7 + lines * 1.7 + 1.0);
            add([at[0] - r, at[1] - r]);
            add([at[0] + r, at[1] + r]);
        }
    }
    if !b[0].is_finite() {
        return [0.0; 4];
    }
    b
}

/// Segments of an arc of `radius_px` screen pixels sweeping `sweep` radians, so the chord
/// error stays under a quarter pixel (4..=1024).
pub fn arc_segments(radius_px: f64, sweep: f64) -> usize {
    if radius_px.is_nan() || radius_px <= 0.25 || !sweep.is_finite() {
        return 4;
    }
    let step = 2.0 * (1.0 - 0.25 / radius_px).clamp(-1.0, 1.0).acos();
    let n = (sweep.abs() / step.max(1e-3)).ceil();
    (n as usize).clamp(4, 1024)
}

/// Points of an arc (`segments + 1` of them).
pub fn arc_points(center: [f64; 2], radius: f64, start: f64, sweep: f64, segments: usize) -> Vec<[f64; 2]> {
    let n = segments.max(1);
    (0..=n)
        .map(|i| {
            let a = start + sweep * (i as f64 / n as f64);
            [center[0] + radius * a.cos(), center[1] + radius * a.sin()]
        })
        .collect()
}

/// AutoCAD version names of `$ACADVER` / the DWG header (`AC1032` → `AutoCAD 2018`).
pub fn acad_version(code: &str) -> Option<&'static str> {
    Some(match code {
        "AC1.2" => "AutoCAD R1.2",
        "AC1.40" => "AutoCAD R1.40",
        "AC1.50" | "AC2.10" => "AutoCAD R2",
        "AC1001" | "AC1002" => "AutoCAD R2.5",
        "AC1003" => "AutoCAD R2.6",
        "AC1004" => "AutoCAD R9",
        "AC1006" => "AutoCAD R10",
        "AC1009" => "AutoCAD R11 / R12",
        "AC1012" => "AutoCAD R13",
        "AC1014" => "AutoCAD R14",
        "AC1015" => "AutoCAD 2000",
        "AC1018" => "AutoCAD 2004",
        "AC1021" => "AutoCAD 2007",
        "AC1024" => "AutoCAD 2010",
        "AC1027" => "AutoCAD 2013",
        "AC1032" => "AutoCAD 2018",
        _ => return None,
    })
}

/// Parse `input` (`format` is [`Format::Dxf`], [`Format::Dwg`] or one of the geographic
/// formats).
pub fn load(format: Format, input: Input<'_>, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<Scene2D, LoadError> {
    ctl.check()?;
    match format {
        Format::Dxf => {
            let data = input.read_capped(caps.max_file_bytes)?;
            dxf::parse(&data, caps, ctl)
        }
        Format::Dwg => {
            // Only the header matters: never read more than a few bytes.
            let head = match input {
                Input::Bytes(b) => b[..b.len().min(64)].to_vec(),
                Input::Path(p) => {
                    let f = std::fs::File::open(p).map_err(|e| LoadError::Io(e.to_string()))?;
                    let mut buf = Vec::new();
                    std::io::Read::read_to_end(&mut std::io::Read::take(f, 64), &mut buf)
                        .map_err(|e| LoadError::Io(e.to_string()))?;
                    buf
                }
            };
            dwg_facts(&head)
        }
        Format::Gpx | Format::Kml | Format::Kmz | Format::GeoJson => geo::load(format, input, caps, ctl),
        Format::Midi => {
            let data = input.read_capped(caps.max_file_bytes)?;
            midi::parse(&data, caps, ctl)
        }
        other => Err(LoadError::Unsupported(other)),
    }
}

/// The facts card of a DWG file: its AutoCAD version (DWG drawings are not drawn).
pub fn dwg_facts(head: &[u8]) -> Result<Scene2D, LoadError> {
    if head.len() < 6 || !head.starts_with(b"AC") || !head[2..6].iter().all(|b| b.is_ascii_alphanumeric() || *b == b'.')
    {
        return Err(LoadError::Malformed("no AutoCAD DWG header".into()));
    }
    let code = String::from_utf8_lossy(&head[..6]).into_owned();
    let mut s = Scene2D::empty(Format::Dwg);
    let version = match acad_version(&code) {
        Some(v) => format!("{v} ({code})"),
        None => code.clone(),
    };
    s.facts.push((tr!("viewer-cad-fact-version").to_string(), version));
    // R2004 and later: the maintenance release and the code page sit right after it.
    if head.len() >= 0x15 && code.as_str() >= "AC1015" {
        let cp = u16::from_le_bytes([head[0x13], head[0x14]]);
        if cp != 0 {
            s.facts.push((tr!("viewer-cad-fact-codepage").to_string(), cp.to_string()));
        }
    }
    s.warnings.push(tr!("viewer-cad-dwg-facts-only").to_string());
    Ok(s)
}
