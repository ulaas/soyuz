//! The Scene2D family's egui painters (owned by the CAD agent, `docs/VIEWERS-CONTRACT.md`):
//! [`show`] draws the viewer tab (pan by dragging, wheel zoom at the pointer, the layer
//! panel, a status line), [`preview`] the preview pane / Quick Look with the same painter,
//! [`coming`] the placeholder of a family that is not finished.
//!
//! Drawing: the visible part of the drawing (plus a margin) is tessellated once into one
//! egui mesh and cached in the context's temporary data; panning translates the cached mesh,
//! zooming rebuilds it (on big drawings, while the wheel still turns, the cached mesh is
//! scaled and the rebuild waits until the zoom settles). Level of detail: entities smaller
//! than a pixel become dots, polyline points closer than half a pixel merge, arcs get as
//! many segments as their screen radius needs, and text under 4 px is not drawn.
//!
//! Maps (GPX, KML / KMZ, GeoJSON) add pins, track ends, a scale bar, an elevation profile
//! and a latitude / longitude readout: [`geo`].

mod geo;

use std::collections::HashSet;
use std::sync::Arc;

use egui::epaint::{Mesh, PathShape, PathStroke, TessellationOptions, Tessellator, TextShape};
use egui::{Align2, Color32, CornerRadius, CursorIcon, FontId, Id, Pos2, Rect, Sense, Ui, UiBuilder, Vec2, pos2, vec2};
use soyuz_core::config::CadBackground;

use super::{ViewEnv, ViewOutput};
use crate::editors::view::cad::CadView;
use crate::formats::Format;
use crate::formats::scene2d::{self, HAlign, INK, Rgba, Scene2D, Shape, VAlign};
use crate::theme::Palette;
use crate::theme::icons::{self, ph};
use crate::theme::tokens::space;

/// Width of the layer panel.
const SIDEBAR_W: f32 = 240.0;
/// Height of the status line.
const STATUS_H: f32 = 24.0;
/// Most text entities drawn in one frame.
const MAX_TEXTS: usize = 4000;
/// Text smaller than this (screen px) is not drawn.
const MIN_TEXT_PX: f64 = 4.0;
/// Entities from which [`build`] splits the work across threads.
const PARALLEL_FROM: usize = 20_000;
/// A rebuild slower than this keeps scaling the cached mesh while the zoom changes.
const SLOW_BUILD_SECS: f64 = 0.012;

/// The viewer tab with a loaded model.
pub fn show(view: &mut CadView, model: &Scene2D, ui: &mut Ui, rect: Rect, env: &mut ViewEnv<'_>, out: &mut ViewOutput) {
    let _ = out;
    let p = env.p;
    view.apply_pending(model);
    if model.bounds.is_none() {
        facts_card(ui, rect, model, p);
        return;
    }
    let status = Rect::from_min_max(pos2(rect.left(), rect.bottom() - STATUS_H), rect.max);
    let mut canvas = Rect::from_min_max(rect.min, pos2(rect.right(), status.top()));
    if let Some(g) = model.geo.as_ref().filter(|_| geo::has_profile(model))
        && canvas.height() > geo::PROFILE_H * 2.5
    {
        let strip = Rect::from_min_max(pos2(canvas.left(), canvas.bottom() - geo::PROFILE_H), canvas.max);
        canvas.max.y = strip.top();
        geo::profile(ui, strip, view, g, env.id, p);
    } else {
        view.profile_hover = None;
    }
    if view.sidebar && canvas.width() > SIDEBAR_W * 2.0 {
        let side = Rect::from_min_max(pos2(canvas.right() - SIDEBAR_W, canvas.top()), canvas.max);
        canvas.max.x = side.left();
        layers_panel(ui, side, view, model, env.id, p);
    }
    let id = env.id.with("cad.canvas");
    env.focus.push(id);
    canvas_ui(ui, canvas, model, view, id, p, true, env.name);
    status_line(ui, status, view, model, p);
}

/// The preview pane (`interactive`: Quick Look, which pans and zooms too).
pub fn preview(ui: &mut Ui, rect: Rect, model: &Scene2D, id: Id, p: &Palette, interactive: bool) {
    if model.bounds.is_none() {
        facts_card(ui, rect, model, p);
        return;
    }
    let cfg = crate::editors::view::ViewCfg::default();
    let vid = id.with("cad.preview.view");
    let mut view = ui.data(|d| d.get_temp::<CadView>(vid)).unwrap_or_else(|| CadView::new(&cfg));
    if !interactive {
        view.zoom = 1.0;
        view.center = None;
    }
    canvas_ui(ui, rect, model, &mut view, id.with("cad.preview"), p, interactive, "");
    if interactive {
        ui.data_mut(|d| d.insert_temp(vid, view));
    }
}

/// "The … viewer is on its way" for `format`.
pub fn coming(ui: &Ui, rect: Rect, format: Format, p: &Palette) {
    super::message(ui, rect, ph::COMPASS_TOOL, format.label(), &tr!("viewer-cad-coming", format = format.label()), p);
}

/// DWG files and drawings without entities: the facts as a card.
fn facts_card(ui: &Ui, rect: Rect, model: &Scene2D, p: &Palette) {
    let (title, body) = if model.format == Format::Dwg {
        (model.format.label().to_string(), model.warnings.join("\n"))
    } else if matches!(model.format, Format::Gpx | Format::Kml | Format::Kmz | Format::GeoJson) {
        let mut body = vec![tr!("viewer-geo-empty-body").to_string()];
        body.extend(model.warnings.iter().cloned());
        (tr!("viewer-cad-empty").to_string(), body.join("\n"))
    } else {
        (tr!("viewer-cad-empty").to_string(), tr!("viewer-cad-empty-body").to_string())
    };
    let c = rect.center();
    let painter = ui.painter_at(rect);
    painter.text(c - vec2(0.0, 70.0), Align2::CENTER_CENTER, ph::COMPASS_TOOL, icons::font(30.0), p.text_tertiary);
    painter.text(c - vec2(0.0, 38.0), Align2::CENTER_CENTER, title, crate::theme::font::semibold(14.0), p.text_primary);
    let wrap = (rect.width() - 48.0).clamp(120.0, 460.0);
    let galley = painter.layout(body, crate::theme::font::ui(12.5), p.text_secondary, wrap);
    let mut y = c.y - 20.0;
    painter.galley(pos2(c.x - galley.size().x / 2.0, y), galley.clone(), p.text_secondary);
    y += galley.size().y + space::LG;
    let key_w = 120.0;
    for (k, v) in &model.facts {
        painter.text(pos2(c.x - space::MD, y), Align2::RIGHT_TOP, k, crate::theme::font::ui(12.5), p.text_tertiary);
        let g = painter.layout(v.clone(), crate::theme::font::ui(12.5), p.text_primary, wrap - key_w);
        let h = g.size().y;
        painter.galley(pos2(c.x + space::MD, y), g, p.text_primary);
        y += h + space::XS;
    }
}

/// Drawing units ↔ screen.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cam {
    center: [f64; 2],
    /// Points per drawing unit.
    scale: f64,
    /// The canvas centre on screen.
    origin: Pos2,
}

impl Cam {
    fn new(model: &Scene2D, view: &CadView, canvas: Rect) -> Cam {
        let [lo, hi] = model.bounds.unwrap_or([[0.0, 0.0], [1.0, 1.0]]);
        let (w, h) = (hi[0] - lo[0], hi[1] - lo[1]);
        let (cw, ch) = ((canvas.width() as f64 - 24.0).max(8.0), (canvas.height() as f64 - 24.0).max(8.0));
        let fit = match (w > 0.0, h > 0.0) {
            (true, true) => (cw / w).min(ch / h),
            (true, false) => cw / w,
            (false, true) => ch / h,
            _ => 1.0,
        };
        let fit = if fit.is_finite() && fit > 0.0 { fit } else { 1.0 };
        Cam {
            center: view.center.unwrap_or([(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0]),
            scale: fit * view.zoom as f64,
            origin: canvas.center(),
        }
    }

    fn to_screen(self, p: [f64; 2]) -> Pos2 {
        pos2(
            self.origin.x + ((p[0] - self.center[0]) * self.scale) as f32,
            self.origin.y - ((p[1] - self.center[1]) * self.scale) as f32,
        )
    }

    fn to_world(self, s: Pos2) -> [f64; 2] {
        [
            self.center[0] + (s.x - self.origin.x) as f64 / self.scale,
            self.center[1] - (s.y - self.origin.y) as f64 / self.scale,
        ]
    }

    /// The world rectangle `[min_x, min_y, max_x, max_y]` under `r` grown by `margin`
    /// times its size on every side.
    fn world_rect(&self, r: Rect, margin: f64) -> [f64; 4] {
        let a = self.to_world(r.left_bottom());
        let b = self.to_world(r.right_top());
        let (mx, my) = ((b[0] - a[0]) * margin, (b[1] - a[1]) * margin);
        [a[0] - mx, a[1] - my, b[0] + mx, b[1] + my]
    }
}

/// The drawing's colours (`[viewers.cad_view] background`).
fn colors(view: &CadView, p: &Palette) -> (Color32, Color32) {
    match view.background {
        CadBackground::Theme => (p.bg_sunken, p.text_primary),
        CadBackground::Dark => (Color32::from_rgb(0x21, 0x26, 0x30), Color32::from_rgb(0xF2, 0xF2, 0xF2)),
        CadBackground::Light => (Color32::WHITE, Color32::BLACK),
    }
}

fn color(c: Rgba, ink: Color32) -> Color32 {
    if c == INK { ink } else { Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]) }
}

/// The interactive (or fitted) drawing in `canvas`.
#[allow(clippy::too_many_arguments)]
fn canvas_ui(
    ui: &mut Ui,
    canvas: Rect,
    model: &Scene2D,
    view: &mut CadView,
    id: Id,
    p: &Palette,
    interactive: bool,
    name: &str,
) {
    let (bg, ink) = colors(view, p);
    ui.painter().rect_filled(canvas, CornerRadius::ZERO, bg);
    if interactive {
        let resp = ui.interact(canvas, id, Sense::click_and_drag());
        if !name.is_empty() {
            crate::ui::a11y::container(
                ui.ctx(),
                resp.id,
                egui::accesskit::Role::Image,
                &tr!("viewer-cad-canvas", name = name),
            );
        }
        if resp.clicked() || resp.drag_started() {
            resp.request_focus();
        }
        let cam = Cam::new(model, view, canvas);
        if resp.double_clicked() {
            view.zoom = 1.0;
            view.center = None;
        } else if resp.dragged() {
            let d = resp.drag_delta();
            let c = cam.center;
            view.center = Some([c[0] - d.x as f64 / cam.scale, c[1] + d.y as f64 / cam.scale]);
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }
        if resp.hovered() {
            let (scroll, pinch, ptr) =
                ui.input_mut(|i| (std::mem::take(&mut i.smooth_scroll_delta), i.zoom_delta(), i.pointer.hover_pos()));
            let factor = pinch * (scroll.y / 200.0).exp();
            if (factor - 1.0).abs() > 1e-4 {
                let cam = Cam::new(model, view, canvas);
                view.zoom_at(factor, ptr.map(|p| cam.to_world(p)), cam.center);
            }
        }
        let cam = Cam::new(model, view, canvas);
        view.cursor = resp.hover_pos().map(|p| cam.to_world(p));
    }
    let cam = Cam::new(model, view, canvas);
    paint(ui, canvas, model, view, &cam, id, ink);
    if let Some(g) = &model.geo {
        geo::overlay(ui, canvas, model, g, view, &cam, p);
    }
}

/// What a cached mesh was built for.
#[derive(Clone, Debug, PartialEq)]
struct Key {
    model: usize,
    entities: usize,
    toggled: Vec<u32>,
    ink: Color32,
    hatch_fill: bool,
    lineweights: bool,
    ppp: f32,
}

#[derive(Clone)]
struct Cache {
    key: Key,
    cam: Cam,
    /// World rectangle the mesh covers.
    region: [f64; 4],
    mesh: Arc<Mesh>,
    /// Text entities in `region`.
    texts: Arc<Vec<u32>>,
    slow: bool,
    /// The scale seen last frame and when it last changed (seconds).
    last_scale: f64,
    changed_at: f64,
}

fn contains(outer: [f64; 4], inner: [f64; 4]) -> bool {
    outer[0] <= inner[0] && outer[1] <= inner[1] && outer[2] >= inner[2] && outer[3] >= inner[3]
}

fn paint(ui: &Ui, canvas: Rect, model: &Scene2D, view: &CadView, cam: &Cam, id: Id, ink: Color32) {
    let ctx = ui.ctx();
    let ppp = ctx.pixels_per_point();
    let mut toggled: Vec<u32> = view.toggled_layers.iter().copied().collect();
    toggled.sort_unstable();
    let key = Key {
        model: model as *const Scene2D as usize,
        entities: model.entities.len(),
        toggled,
        ink,
        hatch_fill: view.hatch_fill,
        lineweights: view.lineweights,
        ppp,
    };
    let now = ui.input(|i| i.time);
    let visible = cam.world_rect(canvas, 0.0);
    let cache_id = id.with("cad.mesh");
    let mut cache = ctx.data(|d| d.get_temp::<Cache>(cache_id));
    if let Some(c) = &mut cache
        && c.last_scale != cam.scale
    {
        c.last_scale = cam.scale;
        c.changed_at = now;
    }
    let fresh = match &cache {
        None => false,
        Some(c) => {
            let same_scale = (c.cam.scale - cam.scale).abs() <= 1e-12 * cam.scale && c.cam.origin == cam.origin;
            let settling = c.slow && now - c.changed_at < 0.15;
            c.key == key && contains(c.region, visible) && (same_scale || settling)
        }
    };
    if !fresh {
        let region = cam.world_rect(canvas, 1.0);
        let t0 = std::time::Instant::now();
        let (mesh, texts) = build(model, view, cam, region, &key, &view.toggled_layers);
        let slow = t0.elapsed().as_secs_f64() > SLOW_BUILD_SECS;
        cache = Some(Cache {
            key,
            cam: *cam,
            region,
            mesh: Arc::new(mesh),
            texts: Arc::new(texts),
            slow,
            last_scale: cam.scale,
            changed_at: cache.as_ref().map_or(now, |c| c.changed_at),
        });
    }
    let Some(c) = cache else { return };
    let painter = ui.painter_at(canvas);
    // From the mesh's build-time camera to this frame's: moved, or (while zooming a big
    // drawing) scaled until the rebuild.
    let k = (cam.scale / c.cam.scale) as f32;
    let shift = vec2(
        ((c.cam.center[0] - cam.center[0]) * cam.scale) as f32,
        ((cam.center[1] - c.cam.center[1]) * cam.scale) as f32,
    );
    let base = cam.origin + shift;
    if super::cad_gpu::available() {
        let x = super::cad_gpu::Xform { base, origin: c.cam.origin, k };
        super::cad_gpu::paint(&painter, canvas, id.value(), c.mesh.clone(), x);
    } else if c.cam == *cam {
        painter.add(egui::Shape::Mesh(c.mesh.clone()));
    } else {
        let mut m = (*c.mesh).clone();
        for v in &mut m.vertices {
            v.pos = base + (v.pos - c.cam.origin) * k;
        }
        painter.add(egui::Shape::mesh(m));
    }
    if c.slow && c.cam.scale != cam.scale {
        ctx.request_repaint_after(std::time::Duration::from_millis(160));
    }
    texts(&painter, canvas, model, cam, &c.texts, ink);
    ctx.data_mut(|d| d.insert_temp(cache_id, c));
}

/// Line width in points of an entity (`[viewers.cad_view] lineweights`: about 4 points
/// per millimetre, at least 1).
fn width(view: &CadView, mm: f32) -> f32 {
    if view.lineweights && mm > 0.0 { (mm * 4.0).clamp(1.0, 8.0) } else { 1.0 }
}

/// Tessellate the entities meeting `region` (texts are listed, drawn per frame).
fn build(
    model: &Scene2D,
    view: &CadView,
    cam: &Cam,
    region: [f64; 4],
    key: &Key,
    toggled: &HashSet<u32>,
) -> (Mesh, Vec<u32>) {
    let ids: Vec<u32> = match model.bounds {
        Some([lo, hi]) if region[0] <= lo[0] && region[1] <= lo[1] && region[2] >= hi[0] && region[3] >= hi[1] => {
            (0..model.entities.len() as u32).collect()
        }
        _ => model.index.query(region),
    };
    // Big drawings: tessellate slices on scoped threads, then join them in drawing order.
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
    if ids.len() < PARALLEL_FROM || threads < 2 {
        return build_slice(model, view, cam, &ids, key, toggled);
    }
    let parts: Vec<(Mesh, Vec<u32>)> = std::thread::scope(|s| {
        let handles: Vec<_> = ids
            .chunks(ids.len().div_ceil(threads))
            .map(|chunk| s.spawn(move || build_slice(model, view, cam, chunk, key, toggled)))
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let mut mesh = Mesh::default();
    let mut texts = Vec::new();
    for (m, t) in parts {
        mesh.append(m);
        texts.extend(t);
    }
    (mesh, texts)
}

/// Tessellate entities `ids` (see [`build`]).
fn build_slice(
    model: &Scene2D,
    view: &CadView,
    cam: &Cam,
    ids: &[u32],
    key: &Key,
    toggled: &HashSet<u32>,
) -> (Mesh, Vec<u32>) {
    let mut mesh = Mesh::default();
    let mut texts = Vec::new();
    let mut tess = Tessellator::new(key.ppp, TessellationOptions::default(), [1, 1], Vec::new());
    let mut path = PathShape {
        points: Vec::new(),
        closed: false,
        fill: Color32::TRANSPARENT,
        stroke: PathStroke::new(1.0, Color32::WHITE),
    };
    let dot = 1.0 / key.ppp.max(0.5);
    let half_px = 0.5 / key.ppp.max(0.5);
    for &i in ids {
        let Some(e) = model.entities.get(i as usize) else { continue };
        if !model.layer_shown(e.layer, toggled) {
            continue;
        }
        if matches!(e.shape, Shape::Text { .. }) {
            texts.push(i);
            continue;
        }
        let col = color(e.color, key.ink);
        let b = model.index.boxes.get(i as usize).copied().unwrap_or([0.0; 4]);
        let extent = ((b[2] - b[0]).max(b[3] - b[1]) * cam.scale) as f32;
        if extent < dot && !matches!(e.shape, Shape::Point { .. }) {
            let c = cam.to_screen([(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0]);
            mesh.add_colored_rect(Rect::from_center_size(c, Vec2::splat(dot)), col);
            continue;
        }
        let w = width(view, e.weight_mm);
        path.stroke = PathStroke::new(w, col);
        match &e.shape {
            Shape::Polyline { points, closed } => {
                path.points.clear();
                for p in points {
                    let s = cam.to_screen(*p);
                    match path.points.last() {
                        Some(l) if (l.x - s.x).abs() < half_px && (l.y - s.y).abs() < half_px => {}
                        _ => path.points.push(s),
                    }
                }
                if let (Some(&last), Some(&p)) = (path.points.last(), points.last().map(|p| cam.to_screen(*p)).as_ref())
                    && last != p
                {
                    path.points.push(p);
                }
                path.closed = *closed;
                stroke(&mut tess, &mut path, &mut mesh, col, dot);
            }
            Shape::Arc { center, radius, start, sweep } => {
                let n = scene2d::arc_segments(radius * cam.scale * key.ppp as f64, *sweep);
                let full = sweep.abs() >= std::f64::consts::TAU - 1e-9;
                path.points.clear();
                path.points.extend(
                    scene2d::arc_points(*center, *radius, *start, *sweep, n).into_iter().map(|p| cam.to_screen(p)),
                );
                if full {
                    path.points.pop();
                }
                path.closed = full;
                stroke(&mut tess, &mut path, &mut mesh, col, dot);
            }
            Shape::Fill { loops, tris, hatch } => {
                if tris.is_empty() || (*hatch && !view.hatch_fill) {
                    for l in loops {
                        path.points.clear();
                        path.points.extend(l.iter().map(|p| cam.to_screen(*p)));
                        path.closed = true;
                        stroke(&mut tess, &mut path, &mut mesh, col, dot);
                    }
                } else {
                    for t in tris.as_chunks::<3>().0 {
                        let base = mesh.vertices.len() as u32;
                        for p in t {
                            mesh.colored_vertex(cam.to_screen(*p), col);
                        }
                        mesh.add_triangle(base, base + 1, base + 2);
                    }
                }
            }
            Shape::Point { at } => {
                mesh.add_colored_rect(Rect::from_center_size(cam.to_screen(*at), Vec2::splat(2.0 * dot)), col);
            }
            Shape::Text { .. } => {}
        }
    }
    (mesh, texts)
}

fn stroke(tess: &mut Tessellator, path: &mut PathShape, mesh: &mut Mesh, col: Color32, dot: f32) {
    match path.points.len() {
        0 => {}
        1 => mesh.add_colored_rect(Rect::from_center_size(path.points[0], Vec2::splat(dot)), col),
        _ => {
            if path.points.len() == 2 {
                path.closed = false;
            }
            tess.tessellate_path(path, mesh);
        }
    }
}

/// Font size of text with cap height `px` (Inter's cap height is 0.727 em), on quarter
/// octaves so zooming does not fill the font atlas with one size per frame.
fn font_px(px: f64) -> f32 {
    let em = (px / 0.727).clamp(4.0, 192.0);
    let q = (em.log2() * 4.0).round() / 4.0;
    2f64.powf(q) as f32
}

fn texts(painter: &egui::Painter, canvas: Rect, model: &Scene2D, cam: &Cam, ids: &[u32], ink: Color32) {
    let mut drawn = 0;
    for &i in ids {
        let Some(e) = model.entities.get(i as usize) else { continue };
        let Shape::Text { at, height, rotation, text, h, v } = &e.shape else { continue };
        let px = height * cam.scale;
        if px.is_nan() || px < MIN_TEXT_PX || px > 4000.0 {
            continue;
        }
        let anchor = cam.to_screen(*at);
        let reach = (px * (text.chars().count() as f64 * 0.75 + 2.0)) as f32;
        if !canvas.expand(reach).contains(anchor) {
            continue;
        }
        let size = font_px(px);
        let galley = painter.layout_no_wrap(text.clone(), FontId::proportional(size), color(e.color, ink));
        let sz = galley.size();
        let ox = match h {
            HAlign::Left => 0.0,
            HAlign::Center => -sz.x / 2.0,
            HAlign::Right => -sz.x,
        };
        let line = sz.y / text.lines().count().max(1) as f32;
        let oy = match v {
            VAlign::Top => -(line - size * 0.727) / 2.0,
            VAlign::Middle => -sz.y / 2.0,
            VAlign::Bottom => -sz.y + (line - size * 0.727) / 2.0 - size * 0.2,
            VAlign::Baseline => -(line + size * 0.727) / 2.0,
        };
        let angle = -(*rotation as f32);
        let (s, c) = angle.sin_cos();
        let pos = anchor + vec2(ox * c - oy * s, ox * s + oy * c);
        painter.add(TextShape::new(pos, galley, color(e.color, ink)).with_angle(angle));
        drawn += 1;
        if drawn >= MAX_TEXTS {
            break;
        }
    }
}

/// The layer panel: a swatch, the name, the entity count and an eye per layer.
fn layers_panel(ui: &mut Ui, side: Rect, view: &mut CadView, model: &Scene2D, id: Id, p: &Palette) {
    ui.painter().rect_filled(side, CornerRadius::ZERO, p.bg_surface1);
    ui.painter().vline(side.left(), side.y_range(), egui::Stroke::new(1.0, p.border_subtle));
    let head = Rect::from_min_size(side.min, vec2(side.width(), 34.0));
    ui.painter().text(
        pos2(head.left() + space::LG, head.center().y),
        Align2::LEFT_CENTER,
        tr!("viewer-cad-layers"),
        crate::theme::font::semibold(13.0),
        p.text_primary,
    );
    if !view.toggled_layers.is_empty() {
        let r = Rect::from_min_max(
            pos2(head.right() - 96.0, head.top() + 6.0),
            pos2(head.right() - space::MD, head.bottom() - 6.0),
        );
        let resp = ui.interact(r, id.with("cad.layers.all"), Sense::click());
        let label = tr!("viewer-cad-layers-show-all");
        crate::ui::a11y::button(&resp, label);
        let fg = if resp.hovered() { p.accent_hover } else { p.accent };
        ui.painter().text(r.right_center(), Align2::RIGHT_CENTER, label, crate::theme::font::ui(12.0), fg);
        if resp.clicked() {
            // Back to the file's own state, then switch on whatever it had off.
            view.toggled_layers.clear();
            for (i, l) in model.layers.iter().enumerate() {
                if !l.visible {
                    view.toggled_layers.insert(i as u32);
                }
            }
        }
    }
    let body = Rect::from_min_max(pos2(side.left() + 1.0, head.bottom()), side.max);
    let mut child = ui.new_child(UiBuilder::new().max_rect(body).id_salt("cad.layers"));
    egui::ScrollArea::vertical().id_salt(id.with("cad.layers.scroll")).auto_shrink([false, false]).show_rows(
        &mut child,
        28.0,
        model.layers.len(),
        |ui, range| {
            for i in range {
                let l = &model.layers[i];
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
                let shown = model.layer_shown(i as u32, &view.toggled_layers);
                let name = l.name.clone();
                crate::ui::a11y::toggle(&resp, &tr!("viewer-cad-layer-toggle", name = name.as_str()), shown);
                if resp.hovered() {
                    ui.painter().rect_filled(
                        r.shrink2(vec2(space::XS, 1.0)),
                        crate::theme::tokens::radius::same(crate::theme::tokens::radius::ROW),
                        p.bg_surface2,
                    );
                }
                let sw = Rect::from_center_size(pos2(r.left() + space::LG + 5.0, r.center().y), Vec2::splat(10.0));
                let (_, ink) = colors(view, p);
                let mut swatch = color(l.color, ink);
                let text = if shown { p.text_primary } else { p.text_tertiary };
                if !shown {
                    swatch = swatch.gamma_multiply(0.35);
                }
                ui.painter().rect_filled(sw, CornerRadius::same(2), swatch);
                ui.painter().rect_stroke(
                    sw,
                    CornerRadius::same(2),
                    egui::Stroke::new(1.0, p.border_subtle),
                    egui::StrokeKind::Outside,
                );
                let eye = if shown { ph::EYE } else { ph::EYE_SLASH };
                ui.painter().text(
                    pos2(r.right() - space::LG, r.center().y),
                    Align2::RIGHT_CENTER,
                    eye,
                    icons::font(14.0),
                    text,
                );
                let count = l.entities.to_string();
                let cg = ui.painter().layout_no_wrap(count, crate::theme::font::numbers(11.0), p.text_tertiary);
                let cx = r.right() - space::LG - 22.0;
                ui.painter().galley(
                    pos2(cx - cg.size().x, r.center().y - cg.size().y / 2.0),
                    cg.clone(),
                    p.text_tertiary,
                );
                let name_left = sw.right() + space::MD;
                let max_w = (cx - cg.size().x - space::MD - name_left).max(20.0);
                let mut job = egui::text::LayoutJob::simple_singleline(name, crate::theme::font::ui(12.5), text);
                job.wrap = egui::text::TextWrapping::truncate_at_width(max_w);
                let g = ui.painter().layout_job(job);
                ui.painter().galley(pos2(name_left, r.center().y - g.size().y / 2.0), g, text);
                if resp.clicked() {
                    if ui.input(|i| i.modifiers.alt) {
                        // Alt+click: only this layer.
                        view.toggled_layers.clear();
                        for (j, o) in model.layers.iter().enumerate() {
                            if (j == i) != o.visible {
                                view.toggled_layers.insert(j as u32);
                            }
                        }
                    } else {
                        view.toggle_layer(i as u32);
                    }
                }
            }
        },
    );
}

/// Units, extents, zoom and the pointer's coordinates.
fn status_line(ui: &Ui, r: Rect, view: &CadView, model: &Scene2D, p: &Palette) {
    ui.painter().rect_filled(r, CornerRadius::ZERO, p.bg_surface1);
    ui.painter().hline(r.x_range(), r.top(), egui::Stroke::new(1.0, p.border_subtle));
    let units = if model.units.is_empty() { String::new() } else { format!(" {}", model.units) };
    let mut parts = Vec::new();
    if let Some(ext) = model.geo.as_ref().and_then(|_| geo::extent_text(model)) {
        parts.push(ext);
    } else if let Some([lo, hi]) = model.bounds {
        parts.push(format!(
            "{} × {}{units}",
            scene2d::dxf::short_num(hi[0] - lo[0]),
            scene2d::dxf::short_num(hi[1] - lo[1])
        ));
    }
    parts.push(tr!("viewer-cad-entity-count", count = model.entities.len() as u64).to_string());
    parts.push(tr!("viewer-cad-zoom", percent = (view.zoom as f64 * 100.0).round() as u64).to_string());
    let left = parts.join("   ·   ");
    let font = crate::theme::font::ui(11.5);
    ui.painter().text(
        pos2(r.left() + space::LG, r.center().y),
        Align2::LEFT_CENTER,
        left,
        font.clone(),
        p.text_secondary,
    );
    if let Some([x, y]) = view.cursor {
        let s = match &model.geo {
            Some(g) => geo::cursor_text(g, [x, y]),
            None => format!("{}, {}{units}", scene2d::dxf::short_num(x), scene2d::dxf::short_num(y)),
        };
        ui.painter().text(
            pos2(r.right() - space::LG, r.center().y),
            Align2::RIGHT_CENTER,
            s,
            crate::theme::font::numbers(11.5),
            p.text_secondary,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_sizes_are_quantized() {
        assert_eq!(font_px(1.0), 4.0);
        let a = font_px(10.0);
        let b = font_px(10.2);
        assert_eq!(a, b);
        assert!(font_px(10_000.0) <= 192.0);
    }

    #[test]
    fn camera_round_trips() {
        let mut m = Scene2D::empty(Format::Dxf);
        m.bounds = Some([[0.0, 0.0], [100.0, 50.0]]);
        let v = CadView::new(&crate::editors::view::ViewCfg::default());
        let cam = Cam::new(&m, &v, Rect::from_min_size(Pos2::ZERO, vec2(824.0, 424.0)));
        let s = cam.to_screen([25.0, 10.0]);
        let w = cam.to_world(s);
        assert!((w[0] - 25.0).abs() < 1e-3 && (w[1] - 10.0).abs() < 1e-3);
        // Fit: 800 px across 100 units, 400 px over 50.
        assert!((cam.scale - 8.0).abs() < 1e-9);
    }
}
