//! Family **Mesh**: triangle meshes (STL, OBJ, glTF / GLB, PLY, 3MF, OFF, FBX).
//!
//! Owned by the mesh agent (`docs/VIEWERS-CONTRACT.md`).
//!
//! * [`load`] parses one file with the format's reader ([`stl`], [`obj`], [`gltf`],
//!   [`ply`], [`three_mf`], [`off`], [`fbx`]) into a [`MeshModel`]: one triangle soup in file units
//!   ([`Geometry`], shared by `Arc` with the GPU upload), the parts (objects / materials)
//!   with their colours, the [`MeshStats`] of the whole file (welded-edge watertightness,
//!   area, signed volume, degenerate triangles) and a small decimated display copy
//!   ([`Model`]) for the preview pane's turntable.
//! * The painters share one camera ([`camera::Camera`]): the GUI's wgpu path
//!   (`soyuz-app` `ui::editors::view::mesh_gpu`) and the CPU z-buffer rasterizer
//!   ([`raster`]) used on the glow backend, for very large meshes, by the terminal UI and
//!   for the terminal preview's still.
//! * Untrusted input: every reader checks declared counts against the bytes left and
//!   `[viewers] max_entities`, drops triangles with NaN / infinite corners or bad indices
//!   (counted in the warnings), loads what a truncated file holds, follows nesting at most
//!   `[viewers] max_depth` deep and calls [`LoadCtl::check`] in its loops.
//!
//! The older preview API stays here too ([`parse`], [`project`], [`View`], [`Model`]):
//! `services::preview_model` re-exports it for the legacy 3D preview used while the
//! family is switched off.

pub mod camera;
pub mod raster;

mod build;
pub mod fbx;
mod gltf;
mod obj;
mod off;
mod ply;
mod stats;
mod stl;
mod three_mf;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use crate::services::preview_gfx::{self as gfx, TriSink};

use super::{Caps, Format, Input, LoadCtl, LoadError};

/// The family's parsers and painters are finished ([`super::Family::ready`]): mesh files
/// route to [`load`] and the viewer tab instead of the legacy preview.
pub const READY: bool = true;

/// Mesh statistics of the whole file (shown in the sidebar, the facts and the TUI).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshStats {
    /// Distinct corner positions in use (corners at the same position are welded).
    pub vertices: usize,
    pub triangles: usize,
    /// Bounding box in file units.
    pub min: [f32; 3],
    pub max: [f32; 3],
    /// `max - min`.
    pub extent: [f32; 3],
    /// The file's unit (`mm`, `in`, …) when it says (3MF, FBX); `None`: unitless.
    pub unit: Option<&'static str>,
    /// Surface area (file units²).
    pub area: f64,
    /// Signed enclosed volume (file units³); meaningful when [`MeshStats::watertight`].
    pub volume: f64,
    /// Every welded edge is shared by exactly two triangles.
    pub watertight: bool,
    /// Edges used by one triangle only (holes).
    pub boundary_edges: usize,
    /// Edges shared by more than two triangles.
    pub non_manifold_edges: usize,
    /// Zero-area triangles (repeated or collinear corners).
    pub degenerate: usize,
}

/// One object / material group of the file.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// Object or mesh name from the file (untrusted; empty when the file has none).
    pub name: String,
    /// Material name (untrusted).
    pub material: Option<String>,
    /// Display colour (0–1 RGB).
    pub color: [f32; 3],
    pub triangles: usize,
}

/// The triangles of a model in file units: one flat soup, indexed. Shared by `Arc`, so
/// the painters' worker threads (GPU vertex upload) can keep it.
#[derive(Default)]
pub struct Geometry {
    pub positions: Vec<[f32; 3]>,
    pub tris: Vec<[u32; 3]>,
    /// Part (index into [`MeshModel::parts`]) of each triangle.
    pub tri_part: Vec<u16>,
    /// Colour of each part.
    pub colors: Vec<[f32; 3]>,
}

impl std::fmt::Debug for Geometry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Geometry")
            .field("positions", &self.positions.len())
            .field("tris", &self.tris.len())
            .field("parts", &self.colors.len())
            .finish()
    }
}

/// A loaded mesh for the viewer.
#[derive(Clone, Debug)]
pub struct MeshModel {
    pub format: Format,
    /// Unique per load (GPU buffers are cached by it).
    pub id: u64,
    pub geometry: Arc<Geometry>,
    pub parts: Vec<Part>,
    pub stats: MeshStats,
    /// Decimated, unit-sphere copy for the preview pane's turntable painter.
    pub display: Model,
    /// The preview pane spins the model (`[preview] model_turntable`; set by the preview
    /// loader).
    pub turntable: bool,
    /// Facts for the info card / preview.
    pub facts: Vec<(String, String)>,
    pub warnings: Vec<String>,
}

impl MeshModel {
    /// Centre and radius of the bounding sphere (file units) the camera frames.
    pub fn frame(&self) -> ([f32; 3], f32) {
        let s = &self.stats;
        let c = [(s.min[0] + s.max[0]) / 2.0, (s.min[1] + s.max[1]) / 2.0, (s.min[2] + s.max[2]) / 2.0];
        let e = s.extent;
        let r = 0.5 * (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt();
        (c, if r.is_finite() && r > 0.0 { r } else { 1.0 })
    }

    /// The statistics as text (`ViewerCopy`, the terminal tab).
    pub fn stats_lines(&self) -> Vec<(String, String)> {
        stats_rows(&self.stats, self.parts.len())
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// The format fixes its up axis: glTF is Y-up by specification and an FBX file names its
/// own (the reader turns it to Y); the others follow `[viewers.mesh_view] up_axis` (Z by
/// default, the CAD / 3D-printing convention).
pub fn fixed_y_up(format: Format) -> bool {
    matches!(format, Format::Gltf | Format::Glb | Format::Fbx)
}

/// The up axis the preview's turntable uses (no config there): Z except for glTF and FBX.
pub(crate) fn default_z_up(format: Format) -> bool {
    !fixed_y_up(format)
}

/// Parse `input` as `format` (on a worker: [`super::load_guarded`]).
pub fn load(format: Format, input: Input<'_>, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<MeshModel, LoadError> {
    ctl.check()?;
    let data = input.read_capped(caps.max_file_bytes)?;
    let dir = input.path().and_then(Path::parent);
    load_bytes(format, &data, dir, caps, ctl)
}

fn load_bytes(
    format: Format,
    data: &[u8],
    dir: Option<&Path>,
    caps: &Caps,
    ctl: &LoadCtl<'_>,
) -> Result<MeshModel, LoadError> {
    let mut b = build::Builder::new(caps, ctl);
    let mut unit = None;
    match format {
        Format::Stl => stl::parse(data, &mut b)?,
        Format::Obj => obj::parse(data, dir, caps, &mut b)?,
        Format::Gltf | Format::Glb => gltf::parse(data, dir, caps, &mut b)?,
        Format::Ply => ply::parse(data, &mut b)?,
        Format::ThreeMf => unit = three_mf::parse(data, caps, &mut b)?,
        Format::Off => off::parse(data, &mut b)?,
        Format::Fbx => unit = fbx::parse(data, caps, &mut b)?,
        other => return Err(LoadError::Unsupported(other)),
    }
    b.finish(format, unit)
}

/// The statistics rows (label, value) shared by the facts, the sidebar and copy.
fn stats_rows(s: &MeshStats, parts: usize) -> Vec<(String, String)> {
    let unit = s.unit.unwrap_or("");
    let sq = if unit.is_empty() { String::new() } else { format!(" {unit}²") };
    let cu = if unit.is_empty() { String::new() } else { format!(" {unit}³") };
    let len = |v: f32| format!("{}{}", fmt_len(v), if unit.is_empty() { String::new() } else { format!(" {unit}") });
    let mut out = vec![
        (tr!("viewer-mesh-stat-triangles").to_string(), group(s.triangles as u64)),
        (tr!("viewer-mesh-stat-vertices").to_string(), group(s.vertices as u64)),
        (
            tr!("viewer-mesh-stat-size").to_string(),
            format!("{} × {} × {}", fmt_len(s.extent[0]), fmt_len(s.extent[1]), len(s.extent[2])),
        ),
        (tr!("viewer-mesh-stat-area").to_string(), format!("{}{sq}", fmt_num(s.area))),
    ];
    if s.watertight {
        out.push((tr!("viewer-mesh-stat-volume").to_string(), format!("{}{cu}", fmt_num(s.volume.abs()))));
    }
    let tight = if s.watertight {
        tr!("viewer-mesh-watertight-yes").to_string()
    } else {
        tr!(
            "viewer-mesh-watertight-no",
            boundary = group(s.boundary_edges as u64),
            nonmanifold = group(s.non_manifold_edges as u64)
        )
    };
    out.push((tr!("viewer-mesh-stat-watertight").to_string(), tight));
    if s.degenerate > 0 {
        out.push((tr!("viewer-mesh-stat-degenerate").to_string(), group(s.degenerate as u64)));
    }
    if parts > 1 {
        out.push((tr!("viewer-mesh-stat-parts").to_string(), group(parts as u64)));
    }
    out
}

/// `1234567` → `1,234,567` (`1.234.567` in Turkish).
fn group(n: u64) -> String {
    soyuz_core::locale::group_int(n)
}

/// A length for display (3 significant decimals at most).
pub fn fmt_len(v: f32) -> String {
    fmt_num(v as f64)
}

fn fmt_num(v: f64) -> String {
    let a = v.abs();
    let s = if !v.is_finite() {
        return "—".into();
    } else if a >= 1e7 || (a > 0.0 && a < 1e-4) {
        format!("{v:.3e}")
    } else if a >= 100.0 {
        format!("{v:.1}")
    } else if a >= 1.0 {
        format!("{v:.3}")
    } else {
        format!("{v:.4}")
    };
    // Trim trailing zeros of the fixed forms ("12.500" → "12.5").
    if s.contains('.') && !s.contains('e') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

// ---- the legacy preview API (`services::preview_model`) -------------------------------

/// Triangles drawn per frame at most by the turntable painter (larger models are
/// decimated).
pub const DISPLAY_TRIS: usize = 80_000;

/// The preview's display model: unit-sphere positions, decimated triangles.
#[derive(Clone, Debug, Default)]
pub struct Model {
    pub format: &'static str,
    /// Unit-sphere positions.
    pub positions: Vec<[f32; 3]>,
    pub tris: Vec<[u32; 3]>,
    /// Material colour index per triangle (into `colors`).
    pub tri_color: Vec<u16>,
    pub colors: Vec<[f32; 3]>,
    /// Triangles in the file (before decimation).
    pub total_tris: usize,
    /// Size of the original bounding box.
    pub extent: [f32; 3],
    pub meshes: usize,
}

pub fn kind_for_ext(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "stl" => "STL",
        "obj" => "Wavefront OBJ",
        "gltf" => "glTF",
        "glb" => tr!("services-model-gltf-binary"),
        _ => return None,
    })
}

/// Parse by extension into a display model; `dir` resolves side-car files (`None`
/// inside archives).
pub fn parse(data: &[u8], ext: &str, dir: Option<&Path>, cap: u64) -> Result<Model, String> {
    let format = match ext {
        "stl" => Format::Stl,
        "obj" => Format::Obj,
        "gltf" => Format::Gltf,
        "glb" => Format::Glb,
        "ply" => Format::Ply,
        "3mf" => Format::ThreeMf,
        "off" => Format::Off,
        "fbx" => Format::Fbx,
        _ => return Err(tr!("services-model-unknown").into()),
    };
    let caps = Caps { max_file_bytes: cap, ..Caps::default() };
    if data.len() as u64 > cap {
        return Err(LoadError::TooLarge { len: data.len() as u64, cap }.to_string());
    }
    load_bytes(format, data, dir, &caps, &LoadCtl::default()).map(|m| m.display).map_err(|e| e.to_string())
}

/// A binary or ASCII STL as a display model.
pub fn stl(data: &[u8]) -> Result<Model, String> {
    parse(data, "stl", None, u64::MAX)
}

/// A Wavefront OBJ as a display model.
pub fn obj(text: &str) -> Result<Model, String> {
    parse(text.as_bytes(), "obj", None, u64::MAX)
}

/// The preview's camera: yaw / pitch in radians, zoom factor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
}

impl Default for View {
    fn default() -> Self {
        View { yaw: camera::Camera::DEFAULT_YAW, pitch: camera::Camera::DEFAULT_PITCH, zoom: 1.0 }
    }
}

/// Project, shade and depth-sort the model into `out` (back to front), centred on
/// `center`, with the unit sphere `radius` points wide. `tint` multiplies the material
/// colours.
pub fn project(m: &Model, view: View, center: [f32; 2], radius: f32, tint: [f32; 3], out: &mut impl TriSink) {
    let (sy, cy) = view.yaw.sin_cos();
    let (sp, cp) = view.pitch.sin_cos();
    let rot = |p: &[f32; 3]| -> [f32; 3] {
        // Yaw around Y, then pitch around X; +Z points at the viewer.
        let x = cy * p[0] + sy * p[2];
        let z = -sy * p[0] + cy * p[2];
        let y = cp * p[1] - sp * z;
        let z = sp * p[1] + cp * z;
        [x, y, z]
    };
    let pts: Vec<[f32; 3]> = m.positions.iter().map(rot).collect();
    let d = 4.0f32;
    let scale = radius * view.zoom;
    let screen = |p: &[f32; 3]| -> [f32; 2] {
        let f = d / (d - p[2]).max(0.5);
        [center[0] + p[0] * f * scale, center[1] - p[1] * f * scale]
    };
    let mut order: Vec<(f32, usize)> = Vec::with_capacity(m.tris.len());
    for (i, t) in m.tris.iter().enumerate() {
        let (Some(a), Some(b), Some(c)) = (pts.get(t[0] as usize), pts.get(t[1] as usize), pts.get(t[2] as usize))
        else {
            continue;
        };
        order.push(((a[2] + b[2] + c[2]) / 3.0, i));
    }
    order.sort_unstable_by(|x, y| x.0.total_cmp(&y.0));
    out.reserve(order.len());
    for (_, i) in order {
        let t = m.tris[i];
        let (a, b, c) = (&pts[t[0] as usize], &pts[t[1] as usize], &pts[t[2] as usize]);
        let shade = camera::shade(camera::normal(a, b, c));
        let base = m.colors.get(*m.tri_color.get(i).unwrap_or(&0) as usize).copied().unwrap_or([0.8; 3]);
        let to8 = |c: f32| (camera::encode(c) * 255.0) as u8;
        let col =
            gfx::rgb(to8(base[0] * tint[0] * shade), to8(base[1] * tint[1] * shade), to8(base[2] * tint[2] * shade));
        out.tri([screen(a), screen(b), screen(c)], col);
    }
}

#[cfg(test)]
mod tests;
