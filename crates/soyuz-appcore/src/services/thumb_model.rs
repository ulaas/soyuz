//! Thumbnails of 3D models (STL, OBJ, PLY, OFF, 3MF, glTF / GLB, FBX) and CAD drawings
//! (DXF, and DWG files that carry a preview picture), made by the thumbnail workers
//! (`thumbs`), never on the UI thread.
//!
//! * Models load through `formats::mesh::load` under a thumbnail budget ([`model_caps`]:
//!   smaller file / triangle caps and a shorter timeout than the viewer's `[viewers]`
//!   caps), on a guarded thread (`formats::load_guarded`: panics caught, abandoned when the
//!   request goes stale). They are drawn by the viewer's CPU z-buffer rasterizer
//!   (`formats::mesh::raster`) from its default 3/4 view, lit, on a transparent
//!   background, at twice the size and scaled down for smooth edges; big meshes are
//!   decimated to [`MODEL_TRIS`] triangles. A 3MF package's own picture
//!   (`Metadata/thumbnail.png`) wins when it has one.
//! * Drawings load through `formats::scene2d::load` under [`drawing_caps`] and are
//!   stroked with tiny-skia (anti-aliased; the copy resvg already brings): lines, arcs,
//!   polylines, points and fills of the visible layers, text left out. The paper follows
//!   `[viewers.cad_view] background` (`light`: white with black ink; `theme` and `dark`:
//!   the CAD viewer's dark slate with light ink), fills follow `hatch_fill` and line
//!   weights `lineweights`. A DWG is never parsed: only the preview picture AutoCAD
//!   stores near its start (BMP or PNG) is shown, when there is one.
//! * Switches: `[appearance] model_thumbnails` and `drawing_thumbnails` ([`configure`]).

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use image::RgbaImage;
use parking_lot::Mutex;
use soyuz_core::config::{CadBackground, MeshDisplay, ViewersCad};

use crate::formats::mesh::{self, MeshModel, camera::Camera, raster};
use crate::formats::scene2d::{self, INK, Rgba, Scene2D, Shape};
use crate::formats::{self, Caps, Family, Format, OwnedInput, ViewModel};

/// Largest model file thumbnailed.
pub const MODEL_MAX_BYTES: u64 = 48 * 1024 * 1024;
/// Most triangles a model thumbnail loads (the rest of the file is skipped).
pub const MODEL_MAX_ENTITIES: u64 = 1_500_000;
/// Most triangles drawn into one thumbnail (every n-th past it).
pub const MODEL_TRIS: usize = 150_000;
/// Largest drawing file thumbnailed.
pub const DRAWING_MAX_BYTES: u64 = 32 * 1024 * 1024;
/// Most drawing entities (the file's and the expanded drawing's; over it: no thumbnail).
pub const DRAWING_MAX_ENTITIES: u64 = 400_000;
/// Most path points stroked into one drawing thumbnail.
const DRAWING_MAX_POINTS: usize = 2_000_000;
/// Time budget of one parse.
const PARSE_BUDGET: Duration = Duration::from_secs(10);
/// Time budget of one drawing's rasterization (what is drawn by then stays).
const DRAW_BUDGET: Duration = Duration::from_secs(4);
/// Largest embedded picture read (3MF thumbnail, DWG preview).
const MAX_EMBEDDED_BYTES: u64 = 8 * 1024 * 1024;

/// The CAD viewer's dark slate and its ink (`ui::editors::view::cad`, `background = "dark"`).
const DARK_PAPER: [u8; 3] = [0x21, 0x26, 0x30];
const DARK_INK: [u8; 3] = [0xF2, 0xF2, 0xF2];

static MODELS: AtomicBool = AtomicBool::new(true);
static DRAWINGS: AtomicBool = AtomicBool::new(true);
/// Bumped when the drawing style changes, so drawings already on screen are redrawn.
static STYLE_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static STYLE: Mutex<DrawStyle> = Mutex::new(DrawStyle { light: false, hatch_fill: true, lineweights: true });

/// How drawings are painted (from `[viewers.cad_view]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawStyle {
    /// White paper, black ink (else the dark slate).
    pub light: bool,
    pub hatch_fill: bool,
    pub lineweights: bool,
}

impl DrawStyle {
    pub fn from_config(cad: &ViewersCad) -> Self {
        DrawStyle {
            light: cad.background == CadBackground::Light,
            hatch_fill: cad.hatch_fill,
            lineweights: cad.lineweights,
        }
    }

    /// Part of the disk-cache key: a style change re-renders.
    fn tag(self) -> String {
        format!("d1{}{}{}", u8::from(self.light), u8::from(self.hatch_fill), u8::from(self.lineweights))
    }
}

/// `[appearance] model_thumbnails` / `drawing_thumbnails` and the drawing style
/// (`[viewers.cad_view]`).
pub fn configure(models: bool, drawings: bool, cad: &ViewersCad) {
    MODELS.store(models, Ordering::Relaxed);
    DRAWINGS.store(drawings, Ordering::Relaxed);
    let style = DrawStyle::from_config(cad);
    let mut s = STYLE.lock();
    if *s != style {
        *s = style;
        STYLE_GEN.fetch_add(1, Ordering::Relaxed);
    }
}

/// Changes with every drawing style change ([`configure`]).
pub fn style_generation() -> u64 {
    STYLE_GEN.load(Ordering::Relaxed)
}

/// The format of `path` by its name alone (no I/O: the views call this every frame).
fn format_of(path: &Path) -> Option<Format> {
    let name = path.file_name()?.to_str()?;
    formats::route(name, b"")
}

/// A 3D model that gets a rendered thumbnail (`[appearance] model_thumbnails`).
pub fn is_model(path: &Path) -> bool {
    MODELS.load(Ordering::Relaxed) && format_of(path).is_some_and(|f| f.family() == Family::Mesh)
}

/// A CAD drawing that gets a rendered thumbnail (`[appearance] drawing_thumbnails`).
pub fn is_drawing(path: &Path) -> bool {
    DRAWINGS.load(Ordering::Relaxed) && matches!(format_of(path), Some(Format::Dxf | Format::Dwg))
}

/// The disk-cache source tag of a model thumbnail (bump on rendering changes).
pub fn model_tag() -> String {
    "m1".into()
}

/// The disk-cache source tag of a drawing thumbnail: the renderer and the current style.
pub fn drawing_tag() -> String {
    STYLE.lock().tag()
}

/// Parser caps of a model thumbnail.
pub fn model_caps() -> Caps {
    Caps {
        max_file_bytes: MODEL_MAX_BYTES,
        max_entities: MODEL_MAX_ENTITIES,
        max_depth: 16,
        parse_timeout: PARSE_BUDGET,
        ..Caps::default()
    }
}

/// Parser caps of a drawing thumbnail.
pub fn drawing_caps() -> Caps {
    Caps {
        max_file_bytes: DRAWING_MAX_BYTES,
        max_entities: DRAWING_MAX_ENTITIES,
        max_depth: 16,
        parse_timeout: PARSE_BUDGET,
        ..Caps::default()
    }
}

/// Up to 8 KiB from the start of `path` (to confirm the format by its content).
fn head(path: &Path) -> Option<Vec<u8>> {
    let f = std::fs::File::open(path).ok()?;
    let mut buf = Vec::with_capacity(8192);
    f.take(8192).read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// The thumbnail of the model `path`, fitting `px` square (`None`: not a model, over the
/// budget, unreadable, empty or `stale()`).
pub fn model(path: &Path, size: u64, px: u32, stale: &dyn Fn() -> bool) -> Option<RgbaImage> {
    if size > MODEL_MAX_BYTES {
        return None;
    }
    let name = path.file_name()?.to_str()?;
    let format = formats::route(name, &head(path)?).filter(|f| f.family() == Family::Mesh)?;
    if format == Format::ThreeMf
        && let Some(img) = three_mf_picture(path, px)
    {
        return Some(img);
    }
    let caps = model_caps();
    let m = match formats::load_guarded(format, OwnedInput::Path(path.to_path_buf()), &caps, stale) {
        Ok(ViewModel::Mesh(m)) => m,
        Ok(_) => return None,
        Err(e) => {
            log::debug!("model thumbnail of {}: {e}", path.display());
            return None;
        }
    };
    if stale() {
        return None;
    }
    render_mesh(&m, px)
}

/// `m` from the viewer's default view, `px` square, transparent background (`None`: no
/// triangles).
pub fn render_mesh(m: &MeshModel, px: u32) -> Option<RgbaImage> {
    if m.geometry.tris.is_empty() {
        return None;
    }
    let px = px.clamp(16, 1024);
    let cam = Camera { z_up: mesh::default_z_up(m.format), ..Camera::default() };
    let o = raster::RasterOpts {
        width: px * 2,
        height: px * 2,
        display: MeshDisplay::Shaded,
        max_tris: MODEL_TRIS,
        ..raster::RasterOpts::default()
    };
    let pic = raster::render(m, &cam, &o);
    let big = RgbaImage::from_raw(pic.width, pic.height, pic.rgba)?;
    if !big.pixels().any(|p| p.0[3] > 0) {
        return None;
    }
    Some(image::imageops::resize(&big, px, px, image::imageops::FilterType::Triangle))
}

/// The picture a 3MF package carries (`Metadata/thumbnail.png`, any case; JPEG too),
/// fitted into `px`.
fn three_mf_picture(path: &Path, px: u32) -> Option<RgbaImage> {
    let f = std::fs::File::open(path).ok()?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(f)).ok()?;
    let name = zip
        .file_names()
        .filter_map(Result::ok)
        .find(|n| {
            let n = n.trim_start_matches('/').to_ascii_lowercase();
            n.starts_with("metadata/thumbnail.") && (n.ends_with(".png") || n.ends_with(".jpg") || n.ends_with(".jpeg"))
        })?
        .into_owned();
    let entry = zip.by_name(&name).ok()?;
    if entry.size() > MAX_EMBEDDED_BYTES {
        return None;
    }
    let mut buf = Vec::new();
    entry.take(MAX_EMBEDDED_BYTES + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > MAX_EMBEDDED_BYTES {
        return None;
    }
    decode_fit(&buf, None, px)
}

/// Decode a small embedded picture (bounded) and fit it into `px` (never upscaled).
fn decode_fit(bytes: &[u8], format: Option<image::ImageFormat>, px: u32) -> Option<RgbaImage> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(bytes));
    match format {
        Some(f) => r.set_format(f),
        None => r = r.with_guessed_format().ok()?,
    }
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(64 * 1024 * 1024);
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    r.limits(limits);
    let img = r.decode().ok()?;
    let fit = if img.width() > px || img.height() > px { img.thumbnail(px, px) } else { img };
    Some(fit.to_rgba8())
}

/// The thumbnail of the drawing `path`, fitting `px` (`None`: not a drawing, over the
/// budget, nothing visible, a DWG without a preview, or `stale()`).
pub fn drawing(path: &Path, size: u64, px: u32, stale: &dyn Fn() -> bool) -> Option<RgbaImage> {
    let name = path.file_name()?.to_str()?;
    let format = formats::route(name, &head(path)?)?;
    match format {
        Format::Dwg => dwg_preview(path, px),
        Format::Dxf => {
            if size > DRAWING_MAX_BYTES {
                return None;
            }
            let caps = drawing_caps();
            let scene = match formats::load_guarded(format, OwnedInput::Path(path.to_path_buf()), &caps, stale) {
                Ok(ViewModel::Scene2D(s)) => s,
                Ok(_) => return None,
                Err(e) => {
                    log::debug!("drawing thumbnail of {}: {e}", path.display());
                    return None;
                }
            };
            let style = *STYLE.lock();
            render_scene(&scene, px, style, stale)
        }
        _ => None,
    }
}

/// Paper and ink of `style`.
fn paper_ink(style: DrawStyle) -> ([u8; 3], [u8; 3]) {
    if style.light { ([0xFF; 3], [0; 3]) } else { (DARK_PAPER, DARK_INK) }
}

/// Image size for a drawing `w` × `h` units wide, fitting `px` (the aspect is kept up to
/// 2:1; past it the paper is padded).
fn canvas_size(w: f64, h: f64, px: u32) -> (u32, u32) {
    let a = if w > 0.0 && h > 0.0 && (w / h).is_finite() { (w / h).clamp(0.5, 2.0) } else { 1.0 };
    let pxf = f64::from(px);
    if a >= 1.0 { (px, (pxf / a).round().max(1.0) as u32) } else { ((pxf * a).round().max(1.0) as u32, px) }
}

/// Draw `s` fitted into `px` with `style` (`None`: nothing to draw, or `stale()`).
pub fn render_scene(s: &Scene2D, px: u32, style: DrawStyle, stale: &dyn Fn() -> bool) -> Option<RgbaImage> {
    use resvg::tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};
    let [lo, hi] = s.bounds?;
    if s.entities.is_empty() || !lo.iter().chain(hi.iter()).all(|v| v.is_finite()) {
        return None;
    }
    let px = px.clamp(16, 1024);
    let (w, h) = (hi[0] - lo[0], hi[1] - lo[1]);
    let (cw, ch) = canvas_size(w, h, px);
    let margin = (f64::from(px) * 0.06).max(2.0);
    let sx = if w > 0.0 { (f64::from(cw) - 2.0 * margin) / w } else { f64::INFINITY };
    let sy = if h > 0.0 { (f64::from(ch) - 2.0 * margin) / h } else { f64::INFINITY };
    let scale = if sx.min(sy).is_finite() { sx.min(sy).max(1e-300) } else { 1.0 };
    // Centre the drawing.
    let ox = f64::from(cw) / 2.0 - (lo[0] + w / 2.0) * scale;
    let oy = f64::from(ch) / 2.0 + (lo[1] + h / 2.0) * scale;
    let to_px = |p: [f64; 2]| -> Option<(f32, f32)> {
        let (x, y) = (ox + p[0] * scale, oy - p[1] * scale);
        // Far outside the picture: clamp, tiny-skia clips the rest (keeps f32 sane).
        let lim = 1e6;
        (x.is_finite() && y.is_finite()).then(|| (x.clamp(-lim, lim) as f32, y.clamp(-lim, lim) as f32))
    };
    let (paper, ink) = paper_ink(style);
    let mut pm = Pixmap::new(cw, ch)?;
    pm.fill(Color::from_rgba8(paper[0], paper[1], paper[2], 255));
    let color =
        |c: Rgba| -> [u8; 4] { if c == INK { [ink[0], ink[1], ink[2], 255] } else { [c[0], c[1], c[2], c[3].max(1)] } };
    let width = |mm: f32| -> f32 { if style.lineweights && mm > 0.0 { (mm * 2.0).clamp(1.0, 2.5) } else { 1.0 } };
    let start = Instant::now();
    let mut points = 0usize;
    let mut drawn = 0usize;
    let no_toggles = std::collections::HashSet::new();
    for (i, e) in s.shown_entities(&no_toggles).enumerate() {
        if i % 512 == 0 && (stale() || start.elapsed() > DRAW_BUDGET) {
            if stale() {
                return None;
            }
            break;
        }
        if points > DRAWING_MAX_POINTS {
            break;
        }
        let [r, g, b, a] = color(e.color);
        let mut paint = Paint::default();
        paint.set_color_rgba8(r, g, b, a);
        paint.anti_alias = true;
        let stroke = Stroke {
            width: width(e.weight_mm),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        let mut pb = PathBuilder::new();
        let mut add_poly = |pb: &mut PathBuilder, pts: &[[f64; 2]], closed: bool| {
            let mut first = true;
            for p in pts {
                let Some((x, y)) = to_px(*p) else { continue };
                if first {
                    pb.move_to(x, y);
                    first = false;
                } else {
                    pb.line_to(x, y);
                }
            }
            if closed && !first {
                pb.close();
            }
            points += pts.len();
        };
        let mut fill = false;
        if let Shape::Polyline { points: pts, closed } = &e.shape {
            add_poly(&mut pb, pts, *closed);
        } else if let Shape::Arc { center, radius, start: a0, sweep } = &e.shape {
            let n = scene2d::arc_segments(radius * scale, *sweep);
            let pts = scene2d::arc_points(*center, *radius, *a0, *sweep, n);
            add_poly(&mut pb, &pts, false);
        } else if let Shape::Fill { loops, hatch, .. } = &e.shape {
            fill = !*hatch || style.hatch_fill;
            for l in loops {
                add_poly(&mut pb, l, true);
            }
        } else if let Shape::Point { at } = &e.shape {
            if let Some((x, y)) = to_px(*at)
                && let Some(rect) = Rect::from_xywh(x - 0.75, y - 0.75, 1.5, 1.5)
            {
                pm.fill_rect(rect, &paint, Transform::identity(), None);
                drawn += 1;
            }
            continue;
        }
        // Text (and anything newer) is left out at thumbnail size.
        let Some(path) = pb.finish() else { continue };
        if fill {
            pm.fill_path(&path, &paint, FillRule::EvenOdd, Transform::identity(), None);
            // The outline too, so thin fills don't vanish.
            pm.stroke_path(&path, &paint, &Stroke { width: 1.0, ..stroke.clone() }, Transform::identity(), None);
        } else {
            pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
        drawn += 1;
    }
    if drawn == 0 {
        return None;
    }
    // The paper is opaque, so premultiplied pixels are straight ones.
    RgbaImage::from_raw(cw, ch, pm.take())
}

/// The preview picture stored in a DWG (R13 and later): the image seeker at 0x0D points
/// at a sentinel, then a directory of (code, start, size) entries; code 2 is a DIB
/// (BITMAPINFOHEADER, no file header), code 6 a PNG. Fitted into `px`.
pub fn dwg_preview(path: &Path, px: u32) -> Option<RgbaImage> {
    const SENTINEL: [u8; 16] =
        [0x1F, 0x25, 0x6D, 0x07, 0xD4, 0x36, 0x28, 0x28, 0x9D, 0x57, 0xCA, 0x3F, 0x9D, 0x44, 0x10, 0x2B];
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut read_at = |at: u64, n: usize| -> Option<Vec<u8>> {
        if at.checked_add(n as u64)? > len {
            return None;
        }
        f.seek(SeekFrom::Start(at)).ok()?;
        let mut buf = vec![0; n];
        f.read_exact(&mut buf).ok()?;
        Some(buf)
    };
    let u32le = |b: &[u8], i: usize| -> Option<u32> { Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?)) };
    let magic = read_at(0, 6)?;
    if !magic.starts_with(b"AC10") {
        return None;
    }
    let seeker = u64::from(u32le(&read_at(0x0D, 4)?, 0)?);
    if seeker < 0x14 {
        return None;
    }
    let dir = read_at(seeker, 16 + 4 + 1)?;
    if dir[..16] != SENTINEL {
        return None;
    }
    let count = usize::from(dir[20]).min(16);
    let entries = read_at(seeker + 21, count * 9)?;
    let mut best: Option<(u8, u64, u64)> = None;
    for e in entries.as_chunks::<9>().0 {
        let code = e[0];
        let (start, size) = (u64::from(u32le(e, 1)?), u64::from(u32le(e, 5)?));
        // PNG over BMP; WMF (3) and the header (1) are skipped.
        let rank = |c: u8| match c {
            6 => 2,
            2 => 1,
            _ => 0,
        };
        if rank(code) > 0 && size > 0 && size <= MAX_EMBEDDED_BYTES && best.is_none_or(|b| rank(code) > rank(b.0)) {
            best = Some((code, start, size));
        }
    }
    let (code, start, size) = best?;
    let data = read_at(start, usize::try_from(size).ok()?)?;
    if code == 6 {
        return decode_fit(&data, Some(image::ImageFormat::Png), px);
    }
    decode_fit(&bmp_file(&data)?, Some(image::ImageFormat::Bmp), px)
}

/// A DIB (BITMAPINFOHEADER and bits) as a `.bmp` file: prepends the 14-byte file header.
fn bmp_file(dib: &[u8]) -> Option<Vec<u8>> {
    let header = u32::from_le_bytes(dib.get(0..4)?.try_into().ok()?);
    if !(12..=124).contains(&header) || dib.len() < header as usize {
        return None;
    }
    let bits = u16::from_le_bytes(dib.get(14..16)?.try_into().ok()?);
    let used = u32::from_le_bytes(dib.get(32..36).unwrap_or(&[0; 4]).try_into().ok()?);
    let colors = if bits <= 8 { if used == 0 { 1u32 << bits } else { used.min(256) } } else { 0 };
    let offset = 14 + header + colors * 4;
    let total = u32::try_from(dib.len() + 14).ok()?;
    let mut out = Vec::with_capacity(dib.len() + 14);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&total.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&offset.to_le_bytes());
    out.extend_from_slice(dib);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUBE_OBJ: &str = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 0 1\nv 1 0 1\nv 1 1 1\nv 0 1 1\n\
        f 1 2 3 4\nf 5 6 7 8\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8\n";

    /// A binary STL tetrahedron.
    fn stl() -> Vec<u8> {
        let v = [[0.0f32, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0], [0.0, 0.0, 10.0]];
        let tris = [[0, 1, 2], [0, 1, 3], [1, 2, 3], [0, 2, 3]];
        let mut b = vec![0u8; 80];
        b.extend_from_slice(&(tris.len() as u32).to_le_bytes());
        for t in tris {
            b.extend_from_slice(&[0; 12]);
            for i in t {
                for c in v[i] {
                    b.extend_from_slice(&c.to_le_bytes());
                }
            }
            b.extend_from_slice(&[0; 2]);
        }
        b
    }

    fn dxf() -> String {
        let g = |out: &mut String, code: i32, v: &str| out.push_str(&format!("{code:>3}\n{v}\n"));
        let mut s = String::new();
        g(&mut s, 0, "SECTION");
        g(&mut s, 2, "ENTITIES");
        for (a, b) in [((0, 0), (100, 0)), ((100, 0), (100, 50)), ((100, 50), (0, 50)), ((0, 50), (0, 0))] {
            g(&mut s, 0, "LINE");
            g(&mut s, 8, "0");
            g(&mut s, 10, &a.0.to_string());
            g(&mut s, 20, &a.1.to_string());
            g(&mut s, 11, &b.0.to_string());
            g(&mut s, 21, &b.1.to_string());
        }
        g(&mut s, 0, "CIRCLE");
        g(&mut s, 8, "0");
        g(&mut s, 62, "1");
        g(&mut s, 10, "50");
        g(&mut s, 20, "25");
        g(&mut s, 40, "20");
        g(&mut s, 0, "ENDSEC");
        g(&mut s, 0, "EOF");
        s
    }

    fn never() -> bool {
        false
    }

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> (std::path::PathBuf, u64) {
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        (p, bytes.len() as u64)
    }

    fn opaque(img: &RgbaImage) -> usize {
        img.pixels().filter(|p| p.0[3] > 0).count()
    }

    #[test]
    fn models_render_lit_on_transparent() {
        let d = tempfile::tempdir().unwrap();
        for (name, bytes) in [("t.stl", stl()), ("c.obj", CUBE_OBJ.as_bytes().to_vec())] {
            let (p, size) = write(d.path(), name, &bytes);
            let img = model(&p, size, 128, &never).unwrap_or_else(|| panic!("{name} renders"));
            assert_eq!(img.dimensions(), (128, 128));
            let n = opaque(&img);
            assert!(n > 128 * 128 / 10, "{name}: the model fills part of the picture ({n})");
            assert!(n < 128 * 128, "{name}: the corners stay transparent");
            // Lit: more than one shade.
            let shades: std::collections::HashSet<u8> =
                img.pixels().filter(|p| p.0[3] == 255).map(|p| p.0[0]).collect();
            assert!(shades.len() > 2, "{name}: shaded faces");
        }
    }

    #[test]
    fn drawings_render_on_paper() {
        let d = tempfile::tempdir().unwrap();
        let (p, size) = write(d.path(), "plan.dxf", dxf().as_bytes());
        let img = drawing(&p, size, 128, &never).expect("the DXF renders");
        assert_eq!(img.dimensions(), (128, 64), "2:1 like the drawing");
        assert_eq!(img.get_pixel(0, 0).0, [DARK_PAPER[0], DARK_PAPER[1], DARK_PAPER[2], 255]);
        let inky = img.pixels().filter(|p| p.0[0] > 200 && p.0[1] > 200).count();
        assert!(inky > 100, "white lines drawn ({inky})");
        let red = img.pixels().filter(|p| p.0[0] > 150 && p.0[1] < 80).count();
        assert!(red > 20, "the red circle ({red})");
        // Light paper: black ink.
        let s = scene2d::load(
            Format::Dxf,
            formats::Input::Bytes(dxf().as_bytes()),
            &drawing_caps(),
            &formats::LoadCtl::default(),
        )
        .unwrap();
        let light = DrawStyle { light: true, hatch_fill: true, lineweights: true };
        let img = render_scene(&s, 64, light, &never).unwrap();
        assert_eq!(img.get_pixel(0, 0).0, [255; 4]);
        assert!(img.pixels().any(|p| p.0[0] < 60 && p.0[1] < 60));
        // Stale: nothing.
        assert!(render_scene(&s, 64, light, &|| true).is_none());
        assert_ne!(DrawStyle { light: true, ..light }.tag(), DrawStyle { light: false, ..light }.tag());
    }

    #[test]
    fn hostile_files_make_no_thumbnail() {
        let d = tempfile::tempdir().unwrap();
        let junk: Vec<u8> = (0..20_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        for name in ["a.stl", "a.obj", "a.ply", "a.off", "a.3mf", "a.glb", "a.gltf", "a.fbx"] {
            let (p, size) = write(d.path(), name, &junk);
            let _ = model(&p, size, 64, &never);
        }
        for name in ["a.dxf", "a.dwg"] {
            let (p, size) = write(d.path(), name, &junk);
            assert!(drawing(&p, size, 64, &never).is_none(), "{name}");
        }
        // A binary STL claiming 2^32-1 triangles in 84 bytes: no huge allocation, nothing drawn.
        let mut b = vec![0u8; 80];
        b.extend_from_slice(&u32::MAX.to_le_bytes());
        let (p, size) = write(d.path(), "huge.stl", &b);
        assert!(model(&p, size, 64, &never).is_none());
        // Over the budget by size: refused before reading.
        assert!(model(&p, MODEL_MAX_BYTES + 1, 64, &never).is_none());
        assert!(drawing(&d.path().join("a.dxf"), DRAWING_MAX_BYTES + 1, 64, &never).is_none());
        // A DWG header pointing its preview past the end.
        let mut dwg = b"AC1032".to_vec();
        dwg.resize(0x20, 0);
        dwg[0x0D..0x11].copy_from_slice(&0xFFFF_FF00u32.to_le_bytes());
        let (p, size) = write(d.path(), "x.dwg", &dwg);
        assert!(drawing(&p, size, 64, &never).is_none());
        // Stale before the parse ends: nothing.
        let (p, size) = write(d.path(), "s.stl", &stl());
        assert!(model(&p, size, 64, &|| true).is_none());
    }

    #[test]
    fn caps_are_the_thumbnail_budget() {
        let m = model_caps();
        assert!(m.max_file_bytes < Caps::default().max_file_bytes);
        assert!(m.parse_timeout <= Caps::default().parse_timeout);
        let d = drawing_caps();
        assert_eq!(d.max_entities, DRAWING_MAX_ENTITIES);
        // A DXF over the entity budget is refused (not drawn half).
        let mut s = String::from("  0\nSECTION\n  2\nENTITIES\n");
        for i in 0..50 {
            s.push_str(&format!("  0\nPOINT\n  8\n0\n 10\n{i}\n 20\n0\n"));
        }
        s.push_str("  0\nENDSEC\n  0\nEOF\n");
        let tight = Caps { max_entities: 10, ..drawing_caps() };
        let r = scene2d::load(Format::Dxf, formats::Input::Bytes(s.as_bytes()), &tight, &formats::LoadCtl::default());
        assert!(r.is_err());
    }

    #[test]
    fn three_mf_prefers_its_own_picture() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("part.3mf");
        let mut png = Vec::new();
        RgbaImage::from_pixel(200, 100, image::Rgba([10, 200, 30, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        {
            let f = std::fs::File::create(&p).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            z.start_file("Metadata/thumbnail.png", o).unwrap();
            std::io::Write::write_all(&mut z, &png).unwrap();
            z.finish().unwrap();
        }
        let size = std::fs::metadata(&p).unwrap().len();
        let img = model(&p, size, 64, &never).expect("the embedded picture");
        assert_eq!(img.dimensions(), (64, 32));
        assert_eq!(img.get_pixel(10, 10).0, [10, 200, 30, 255]);
    }

    #[test]
    fn dwg_preview_bmp_and_png() {
        let d = tempfile::tempdir().unwrap();
        // A 2×2 24-bit DIB, bottom-up.
        let mut dib = Vec::new();
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&2i32.to_le_bytes());
        dib.extend_from_slice(&2i32.to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&24u16.to_le_bytes());
        dib.extend_from_slice(&[0; 24]);
        for _ in 0..2 {
            dib.extend_from_slice(&[255, 0, 0, 255, 0, 0, 0, 0]); // two blue pixels + padding
        }
        let build = |code: u8, data: &[u8]| {
            let mut f = b"AC1018".to_vec();
            f.resize(0x40, 0);
            f[0x0D..0x11].copy_from_slice(&0x40u32.to_le_bytes());
            f.extend_from_slice(&[
                0x1F, 0x25, 0x6D, 0x07, 0xD4, 0x36, 0x28, 0x28, 0x9D, 0x57, 0xCA, 0x3F, 0x9D, 0x44, 0x10, 0x2B,
            ]);
            f.extend_from_slice(&0u32.to_le_bytes());
            f.push(1);
            let start = (f.len() + 9) as u32;
            f.push(code);
            f.extend_from_slice(&start.to_le_bytes());
            f.extend_from_slice(&(data.len() as u32).to_le_bytes());
            f.extend_from_slice(data);
            f
        };
        let (p, size) = write(d.path(), "a.dwg", &build(2, &dib));
        let img = drawing(&p, size, 64, &never).expect("BMP preview");
        assert_eq!(img.dimensions(), (2, 2));
        assert_eq!(img.get_pixel(0, 0).0, [0, 0, 255, 255]);
        let mut png = Vec::new();
        RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let (p, size) = write(d.path(), "b.dwg", &build(6, &png));
        assert_eq!(drawing(&p, size, 64, &never).unwrap().get_pixel(1, 1).0, [1, 2, 3, 255]);
    }

    #[test]
    fn switches_gate_the_kinds() {
        let cad = ViewersCad::default();
        configure(true, true, &cad);
        assert!(is_model(Path::new("a/b.STL")) && is_model(Path::new("x.3mf")) && is_model(Path::new("y.glb")));
        assert!(is_drawing(Path::new("plan.dxf")) && is_drawing(Path::new("plan.DWG")));
        assert!(!is_model(Path::new("plan.dxf")) && !is_drawing(Path::new("a.stl")) && !is_model(Path::new("a.png")));
        configure(false, true, &cad);
        assert!(!is_model(Path::new("a.stl")) && is_drawing(Path::new("plan.dxf")));
        configure(true, false, &cad);
        assert!(is_model(Path::new("a.stl")) && !is_drawing(Path::new("plan.dxf")));
        configure(true, true, &cad);
    }

    #[test]
    fn canvas_keeps_the_aspect_up_to_two_to_one() {
        assert_eq!(canvas_size(100.0, 50.0, 128), (128, 64));
        assert_eq!(canvas_size(100.0, 1.0, 128), (128, 64));
        assert_eq!(canvas_size(1.0, 100.0, 128), (64, 128));
        assert_eq!(canvas_size(0.0, 0.0, 128), (128, 128));
    }
}
