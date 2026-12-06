//! Family **Scene2D**: 2D vector scenes (wave 1: DXF drawings, and DWG version facts).
//!
//! Owned by the CAD agent (`docs/VIEWERS-CONTRACT.md`). The model is drawing-unit
//! geometry in layers; the painters (`soyuz-app` `ui::editors::view::cad`, `soyuz-tui`
//! `view::editor::view::cad`) transform it to the screen, bin it spatially and pick a
//! level of detail. Untrusted input: every count is checked against [`Caps`]
//! (`max_entities`, `max_depth` for nested blocks) and block references are cycle-guarded.

use super::{Caps, Format, Input, LoadCtl, LoadError};

/// The family's parsers and painters are finished: its formats route to the viewer and
/// the preview automatically ([`super::Family::ready`]). Flip when done.
pub const READY: bool = false;

/// An RGBA colour (`[r, g, b, a]`, straight alpha).
pub type Rgba = [u8; 4];

/// A layer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layer {
    pub name: String,
    pub color: Rgba,
    pub visible: bool,
}

/// One primitive, already flattened (arcs and splines become polylines at load or draw
/// time, as the CAD agent decides).
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// An open or closed polyline in drawing units.
    Polyline { points: Vec<[f64; 2]>, closed: bool },
    /// A filled polygon (solid hatch, SOLID, 3DFACE projection).
    Fill { points: Vec<[f64; 2]> },
    /// Single-line text: insertion point, height, rotation (radians).
    Text { at: [f64; 2], height: f64, rotation: f64, text: String },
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
    /// Facts for the info card / preview (version, units, counts).
    pub facts: Vec<(String, String)>,
    /// Problems that did not stop the load (unknown entities skipped, caps hit).
    pub warnings: Vec<String>,
}

/// Parse `input` (`format` is [`Format::Dxf`] or [`Format::Dwg`]).
pub fn load(format: Format, input: Input<'_>, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<Scene2D, LoadError> {
    let _ = (input, caps);
    ctl.check()?;
    Err(LoadError::Unsupported(format))
}
