//! The CPU renderer: a z-buffer rasterizer into straight RGBA with the same camera,
//! lighting and wireframe as the GPU path. Used by the GUI on the glow backend, with
//! `[viewers.mesh_view] renderer = "cpu"` or past `gpu_max_triangles`, by the terminal
//! viewer (shaded characters) and for the terminal preview's still image.

use soyuz_core::config::MeshDisplay;

use super::MeshModel;
use super::camera::{self, Camera};

/// What to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct RasterOpts {
    pub width: u32,
    pub height: u32,
    pub display: MeshDisplay,
    /// Triangles drawn at most (every n-th past it).
    pub max_tris: usize,
    /// Multiplies the material colours (0–1).
    pub tint: [f32; 3],
    /// Wireframe colour (0–1).
    pub wire: [f32; 3],
}

impl Default for RasterOpts {
    fn default() -> Self {
        RasterOpts {
            width: 256,
            height: 256,
            display: MeshDisplay::Shaded,
            max_tris: 400_000,
            tint: [0.92, 0.92, 0.94],
            wire: [0.12, 0.14, 0.18],
        }
    }
}

/// A rendered picture: straight (not premultiplied) RGBA, transparent background.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Render `m` seen through `cam` (`z_up` is the camera's).
pub fn render(m: &MeshModel, cam: &Camera, o: &RasterOpts) -> Picture {
    let (w, h) = (o.width.clamp(1, 4096), o.height.clamp(1, 4096));
    let (wf, hf) = (w as f32, h as f32);
    let mut color = vec![[0f32; 4]; (w * h) as usize];
    let mut depth = vec![f32::INFINITY; (w * h) as usize];
    let (center, radius) = m.frame();
    let fr = cam.frame(center, radius, wf / hf);
    let g = &m.geometry;
    let step = g.tris.len().div_ceil(o.max_tris.max(1)).max(1);
    let shaded = o.display != MeshDisplay::Wireframe;
    let wired = o.display != MeshDisplay::Shaded;
    for (t, &part) in g.tris.iter().zip(&g.tri_part).step_by(step) {
        let vs = t.map(|i| camera::apply(&fr.view, g.positions[i as usize]));
        let v3 = vs.map(|v| [v[0], v[1], v[2]]);
        let clip = v3.map(|v| camera::apply(&fr.proj, v));
        // Near-plane rejection (the camera keeps the model in front).
        if clip.iter().any(|c| c[3] <= 1e-3) {
            continue;
        }
        let s = clip.map(|c| [(c[0] / c[3] * 0.5 + 0.5) * wf, (0.5 - c[1] / c[3] * 0.5) * hf, c[2] / c[3]]);
        let base = g.colors.get(part as usize).copied().unwrap_or([0.8; 3]);
        let shade = camera::shade(camera::normal(&v3[0], &v3[1], &v3[2]));
        let fill = [
            camera::encode(base[0] * o.tint[0] * shade),
            camera::encode(base[1] * o.tint[1] * shade),
            camera::encode(base[2] * o.tint[2] * shade),
        ];
        let edge = |a: [f32; 3], b: [f32; 3], x: f32, y: f32| (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0]);
        let area = edge(s[0], s[1], s[2][0], s[2][1]);
        if area == 0.0 || !area.is_finite() {
            continue;
        }
        let lens = [0, 1, 2].map(|k| {
            let (a, b) = (s[(k + 1) % 3], s[(k + 2) % 3]);
            ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt().max(1e-6)
        });
        let pad = if wired { 1.0 } else { 0.0 };
        let min_x = (s.iter().map(|q| q[0]).fold(f32::INFINITY, f32::min) - pad).floor().max(0.0);
        let max_x = (s.iter().map(|q| q[0]).fold(f32::NEG_INFINITY, f32::max) + pad).ceil().min(wf - 1.0);
        let min_y = (s.iter().map(|q| q[1]).fold(f32::INFINITY, f32::min) - pad).floor().max(0.0);
        let max_y = (s.iter().map(|q| q[1]).fold(f32::NEG_INFINITY, f32::max) + pad).ceil().min(hf - 1.0);
        if !(min_x <= max_x && min_y <= max_y) {
            continue;
        }
        for y in min_y as u32..=max_y as u32 {
            for x in min_x as u32..=max_x as u32 {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let e = [edge(s[1], s[2], px, py), edge(s[2], s[0], px, py), edge(s[0], s[1], px, py)];
                let b = [e[0] / area, e[1] / area, e[2] / area];
                // Distance to the nearest edge in pixels (negative outside).
                let dist = (0..3).map(|k| b[k] * area.abs() / lens[k]).fold(f32::INFINITY, f32::min);
                let inside = b.iter().all(|v| *v >= 0.0);
                let line = if wired { (1.0 - dist.abs()).clamp(0.0, 1.0) } else { 0.0 };
                if !inside && line <= 0.0 {
                    continue;
                }
                let z = b[0] * s[0][2] + b[1] * s[1][2] + b[2] * s[2][2];
                let i = (y * w + x) as usize;
                if shaded {
                    if !inside || z > depth[i] {
                        continue;
                    }
                    depth[i] = z;
                    let mut c = fill;
                    if line > 0.0 {
                        for (ck, wk) in c.iter_mut().zip(o.wire) {
                            *ck += (wk - *ck) * line * 0.85;
                        }
                    }
                    color[i] = [c[0], c[1], c[2], 1.0];
                } else if line > color[i][3] {
                    color[i] = [o.wire[0], o.wire[1], o.wire[2], line];
                }
            }
        }
    }
    let rgba = color.iter().flat_map(|c| c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)).collect();
    Picture { width: w, height: h, rgba }
}

/// The terminal's rendering: `cols` × `rows` characters, two samples per cell height
/// (cells are about twice as tall as wide), shaded with a ten-step ramp.
pub fn ascii(m: &MeshModel, cam: &Camera, display: MeshDisplay, cols: u16, rows: u16) -> Vec<String> {
    const RAMP: &[u8] = b" .:-=+*#%@";
    let (cols, rows) = (cols.clamp(4, 400) as u32, rows.clamp(2, 200) as u32);
    let o = RasterOpts { width: cols, height: rows * 2, display, max_tris: 200_000, tint: [1.0; 3], wire: [1.0; 3] };
    let pic = render(m, cam, &o);
    let lum = |x: u32, y: u32| {
        let i = ((y * pic.width + x) * 4) as usize;
        let p = &pic.rgba[i..i + 4];
        let a = p[3] as f32 / 255.0;
        (0.3 * p[0] as f32 + 0.59 * p[1] as f32 + 0.11 * p[2] as f32) / 255.0 * a
    };
    (0..rows)
        .map(|r| {
            (0..cols)
                .map(|c| {
                    let v = (lum(c, r * 2) + lum(c, r * 2 + 1)) / 2.0;
                    let k = if v <= 0.0 { 0 } else { (1.0 + v * (RAMP.len() - 2) as f32).round() as usize };
                    RAMP[k.min(RAMP.len() - 1)] as char
                })
                .collect()
        })
        .collect()
}

/// A still from the default view, `size` × `size` pixels (straight RGBA, transparent
/// background), drawn at twice the size and scaled down for smooth edges: the terminal
/// preview's picture.
pub fn still(m: &MeshModel, size: u32) -> image::RgbaImage {
    let size = size.clamp(16, 2048);
    let cam = Camera { z_up: super::default_z_up(m.format), ..Camera::default() };
    let o = RasterOpts { width: size * 2, height: size * 2, ..RasterOpts::default() };
    let pic = render(m, &cam, &o);
    let big = image::RgbaImage::from_raw(pic.width, pic.height, pic.rgba).unwrap_or_default();
    image::imageops::resize(&big, size, size, image::imageops::FilterType::Triangle)
}
