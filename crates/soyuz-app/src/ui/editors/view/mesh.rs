//! The Mesh family's egui painters (owned by the mesh family agent,
//! `docs/VIEWERS-CONTRACT.md`).
//!
//! * [`show`] draws the viewer tab: the model on the GPU ([`super::mesh_gpu`]: own
//!   colour + depth target with MSAA, shaded / wireframe / both) or, on the glow backend,
//!   with `[viewers.mesh_view] renderer = "cpu"` or past `gpu_max_triangles`, with the
//!   CPU z-buffer rasterizer (`formats::mesh::raster`) into a texture that is redrawn only
//!   when the camera, size or mode changes. Drag turns, right / middle drag pans, the
//!   wheel zooms, a double click resets; the keys are the core's (`KeyContext::Viewer`).
//!   The axes gizmo follows `show_axes`; the sidebar (`S`) lists the statistics, the parts
//!   with their colours and the reader's warnings.
//! * [`preview`] draws the preview pane and Quick Look. Quick Look draws every triangle
//!   on the GPU like the viewer tab, under the same `[viewers.mesh_view]` rules
//!   (`renderer`, `gpu_max_triangles`, `msaa`, `display`, `up_axis`; [`set_quick_look`]).
//!   The preview pane, and Quick Look where the GPU path is not used, keep the turntable
//!   painter (painter's algorithm over the model's reduced display copy, spinning with
//!   `[preview] model_turntable`): small panes need no offscreen targets of their own.

use egui::{Align2, Color32, CornerRadius, Id, PointerButton, Rect, Sense, Shape, Stroke, Ui, UiBuilder, pos2, vec2};
use soyuz_core::config::MeshDisplay;

use super::mesh_gpu;
use super::{ViewEnv, ViewOutput};
use crate::editors::view::mesh::MeshView;
use crate::formats::Format;
use crate::formats::mesh::camera::{self, Camera};
use crate::formats::mesh::{MeshModel, View, raster};
use crate::theme::Palette;
use crate::theme::font::{numbers, semibold, ui as ui_font};
use crate::theme::icons::ph;

const SIDEBAR_W: f32 = 280.0;
/// Triangles the CPU rasterizer draws at most (while dragging / at rest).
const CPU_TRIS_MOVING: usize = 120_000;
const CPU_TRIS: usize = 600_000;

fn to_f(c: Color32) -> [f32; 3] {
    [c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0]
}

/// Mostly neutral with a hint of the accent (like the preview).
fn tint(p: &Palette) -> [f32; 3] {
    to_f(p.accent).map(|a| 0.82 + 0.18 * a)
}

fn wire(p: &Palette, d: MeshDisplay) -> [f32; 3] {
    if d == MeshDisplay::Wireframe { to_f(p.accent) } else { [0.10, 0.12, 0.16] }
}

/// The viewer tab with a loaded model.
pub fn show(
    view: &mut MeshView,
    model: &MeshModel,
    ui: &mut Ui,
    rect: Rect,
    env: &mut ViewEnv<'_>,
    out: &mut ViewOutput,
) {
    let _ = out;
    let p = env.p;
    let side = view.sidebar && rect.width() >= 560.0;
    let canvas = if side { Rect::from_min_max(rect.min, pos2(rect.max.x - SIDEBAR_W, rect.max.y)) } else { rect };
    backdrop(ui, canvas, p);

    // Input.
    let cid = env.id.with("viewer.canvas");
    let resp = ui.interact(canvas, env.id.with("mesh.canvas"), Sense::click_and_drag());
    if resp.is_pointer_button_down_on() {
        ui.memory_mut(|m| m.request_focus(cid));
    }
    let d = resp.drag_delta();
    if resp.dragged_by(PointerButton::Primary) {
        view.orbit(d.x * 0.01, d.y * 0.01);
    } else if resp.dragged_by(PointerButton::Secondary) || resp.dragged_by(PointerButton::Middle) {
        view.pan_by(2.0 * d.x / canvas.width().max(1.0), -2.0 * d.y / canvas.height().max(1.0));
    }
    if resp.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y + i.zoom_delta().ln() * 200.0);
        if scroll != 0.0 {
            view.zoom_by((scroll / 300.0).exp());
        }
    }
    if resp.double_clicked() {
        view.reset();
    }
    let moving = resp.dragged();

    // The model.
    let cam = view.camera(Some(model));
    let (center, radius) = model.frame();
    let ppp = ui.ctx().pixels_per_point();
    let tris = model.stats.triangles as u64;
    let gpu = mesh_gpu::available() && view.wants_gpu(tris);
    let painter = ui.painter().with_clip_rect(canvas.intersect(ui.clip_rect()));
    let mut preparing = false;
    let mut drawn_gpu = false;
    if gpu {
        match mesh_gpu::mesh_bytes(model, ui.ctx()) {
            Some(bytes) => {
                let size = [(canvas.width() * ppp).round() as u32, (canvas.height() * ppp).round() as u32];
                let fr = cam.frame(center, radius, canvas.width() / canvas.height().max(1.0));
                let u = mesh_gpu::Uniforms {
                    view: fr.view,
                    proj: fr.proj,
                    tint: tint(p),
                    wire: wire(p, view.display),
                    mode: match view.display {
                        MeshDisplay::Shaded => 0,
                        MeshDisplay::Wireframe => 1,
                        MeshDisplay::Both => 2,
                    },
                    line_px: (0.6 * ppp).max(0.6),
                };
                mesh_gpu::paint(&painter, canvas, env.id.value(), bytes, size, view.msaa, u);
                drawn_gpu = true;
            }
            None => preparing = true,
        }
    }
    if !drawn_gpu {
        cpu(ui, &painter, canvas, model, &cam, view.display, moving, env.id, p);
    }

    // Overlays: what is shown, how to move it, the axes.
    let renderer = if drawn_gpu { tr!("viewer-mesh-renderer-gpu") } else { tr!("viewer-mesh-renderer-cpu") };
    let mut chip = format!("{} · {} · {renderer}", model.format.label(), tr!("viewer-mesh-part-tris", count = tris));
    if preparing {
        chip = format!("{chip} · {}", tr!("viewer-mesh-preparing"));
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }
    let g = painter.layout_no_wrap(chip, ui_font(11.5), p.text_secondary);
    let r = Rect::from_min_size(canvas.min + vec2(12.0, 12.0), g.size() + vec2(16.0, 8.0));
    painter.rect(
        r,
        CornerRadius::same(6),
        p.bg_surface1.gamma_multiply(0.92),
        Stroke::new(1.0, p.border_subtle),
        egui::StrokeKind::Inside,
    );
    painter.galley(r.min + vec2(8.0, 4.0), g, p.text_secondary);
    if canvas.width() > 420.0 {
        painter.text(
            canvas.left_bottom() + vec2(12.0, -10.0),
            Align2::LEFT_BOTTOM,
            tr!("viewer-mesh-hint"),
            ui_font(11.0),
            p.text_tertiary,
        );
    }
    if view.show_axes {
        axes(&painter, canvas.right_bottom() + vec2(-40.0, -40.0), &cam, p);
    }
    if side {
        sidebar(ui, Rect::from_min_max(pos2(canvas.max.x, rect.min.y), rect.max), model, env.id, p);
    }
}

/// Soft vertical gradient behind the model.
fn backdrop(ui: &Ui, rect: Rect, p: &Palette) {
    let top = if p.dark { Color32::from_gray(44) } else { Color32::from_gray(246) };
    let bottom = if p.dark { Color32::from_gray(22) } else { Color32::from_gray(214) };
    let mut bg = egui::epaint::Mesh::default();
    bg.colored_vertex(rect.left_top(), top);
    bg.colored_vertex(rect.right_top(), top);
    bg.colored_vertex(rect.right_bottom(), bottom);
    bg.colored_vertex(rect.left_bottom(), bottom);
    bg.add_triangle(0, 1, 2);
    bg.add_triangle(0, 2, 3);
    ui.painter().with_clip_rect(rect).add(Shape::mesh(bg));
}

/// The CPU picture, cached per view until the camera, size, mode or model changes.
#[derive(Clone)]
struct CpuPic {
    key: String,
    tex: egui::TextureHandle,
}

#[allow(clippy::too_many_arguments)]
fn cpu(
    ui: &Ui,
    painter: &egui::Painter,
    canvas: Rect,
    model: &MeshModel,
    cam: &Camera,
    display: MeshDisplay,
    moving: bool,
    id: Id,
    p: &Palette,
) {
    let ppp = ui.ctx().pixels_per_point();
    // Half resolution while dragging keeps the frame rate up.
    let scale = if moving { ppp * 0.5 } else { ppp };
    let w = ((canvas.width() * scale).round() as u32).clamp(1, 2048);
    let h = ((canvas.height() * scale).round() as u32).clamp(1, 2048);
    let max_tris = if moving { CPU_TRIS_MOVING } else { CPU_TRIS };
    let key = format!("{}:{w}x{h}:{display:?}:{cam:?}:{max_tris}:{:?}", model.id, p.accent);
    let slot = id.with("mesh.cpu");
    let cached = ui.data(|d| d.get_temp::<CpuPic>(slot));
    let tex = match cached {
        Some(c) if c.key == key => c.tex,
        other => {
            let o =
                raster::RasterOpts { width: w, height: h, display, max_tris, tint: tint(p), wire: wire(p, display) };
            let pic = raster::render(model, cam, &o);
            let img = egui::ColorImage::from_rgba_unmultiplied([pic.width as usize, pic.height as usize], &pic.rgba);
            let tex = match other {
                Some(mut c) => {
                    c.tex.set(img, egui::TextureOptions::LINEAR);
                    c.tex
                }
                None => ui.ctx().load_texture("viewer-mesh-cpu", img, egui::TextureOptions::LINEAR),
            };
            ui.data_mut(|d| d.insert_temp(slot, CpuPic { key, tex: tex.clone() }));
            tex
        }
    };
    painter.image(tex.id(), canvas, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
}

/// The file's axes as seen by the camera (X red, Y green, Z blue).
fn axes(painter: &egui::Painter, c: egui::Pos2, cam: &Camera, p: &Palette) {
    let m = cam.axes();
    let cols = [(p.danger, "X"), (p.success, "Y"), (p.info, "Z")];
    let mut order: Vec<usize> = vec![0, 1, 2];
    // Back to front.
    order.sort_by(|a, b| m[*a][2].total_cmp(&m[*b][2]));
    painter.circle_filled(c, 30.0, p.bg_surface1.gamma_multiply(0.6));
    for i in order {
        let d = vec2(m[i][0], -m[i][1]) * 22.0;
        let (col, label) = cols[i];
        let faint = if m[i][2] < -0.2 { 0.45 } else { 1.0 };
        painter.line_segment([c, c + d], Stroke::new(2.0, col.gamma_multiply(faint)));
        painter.text(c + d * 1.25, Align2::CENTER_CENTER, label, semibold(10.5), col.gamma_multiply(faint));
    }
}

/// The statistics, parts and warnings panel.
fn sidebar(ui: &mut Ui, rect: Rect, model: &MeshModel, id: Id, p: &Palette) {
    ui.painter().rect_filled(rect, CornerRadius::ZERO, p.bg_surface1);
    ui.painter().line_segment([rect.left_top(), rect.left_bottom()], Stroke::new(1.0, p.border_subtle));
    let inner = rect.shrink2(vec2(14.0, 12.0));
    let mut child = ui.new_child(UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
    egui::ScrollArea::vertical().id_salt(id.with("mesh.sidebar")).auto_shrink([false, false]).show(&mut child, |ui| {
        let w = ui.available_width();
        heading(ui, tr!("viewer-mesh-sidebar-stats"), p);
        for (k, v) in model.stats_lines() {
            ui.horizontal(|ui| {
                ui.set_width(w);
                ui.label(egui::RichText::new(k).font(ui_font(12.0)).color(p.text_secondary));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(v).font(numbers(12.0)).color(p.text_primary)).truncate(),
                    );
                });
            });
        }
        if let Some(u) = model.stats.unit {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(tr!("viewer-mesh-stat-unit")).font(ui_font(12.0)).color(p.text_secondary));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new(u).font(numbers(12.0)).color(p.text_primary));
                });
            });
        }
        ui.add_space(10.0);
        heading(ui, tr!("viewer-mesh-sidebar-parts"), p);
        for part in model.parts.iter().take(500) {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                let c = part.color.map(|v| (camera::encode(v) * 255.0) as u8);
                ui.painter().rect(
                    r,
                    CornerRadius::same(3),
                    Color32::from_rgb(c[0], c[1], c[2]),
                    Stroke::new(1.0, p.border_strong),
                    egui::StrokeKind::Inside,
                );
                let unnamed = tr!("viewer-mesh-part-unnamed");
                let name = match (part.name.as_str(), part.material.as_deref()) {
                    ("", None) => unnamed.to_string(),
                    ("", Some(m)) => m.to_string(),
                    (n, None) => n.to_string(),
                    (n, Some(m)) => format!("{n} · {m}"),
                };
                // Names were cleaned by the reader (no control / bidi characters).
                ui.add(
                    egui::Label::new(egui::RichText::new(name).font(ui_font(12.0)).color(p.text_primary)).truncate(),
                )
                .on_hover_text(tr!("viewer-mesh-part-tris", count = part.triangles as u64));
            });
        }
        if !model.warnings.is_empty() {
            ui.add_space(10.0);
            heading(ui, tr!("viewer-mesh-sidebar-warnings"), p);
            for w in &model.warnings {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(ph::WARNING).font(crate::theme::icons::font(12.0)).color(p.warning));
                    ui.label(egui::RichText::new(w).font(ui_font(12.0)).color(p.text_secondary));
                });
            }
        }
    });
}

fn heading(ui: &mut Ui, text: &str, p: &Palette) {
    ui.label(egui::RichText::new(text).font(semibold(12.5)).color(p.text_primary));
    ui.add_space(4.0);
}

// ---- preview pane ------------------------------------------------------------------

#[derive(Clone, Copy)]
struct PreviewState {
    view: View,
    /// Last user interaction (the turntable pauses after it).
    touched: f64,
}

/// Quick Look hands the `[viewers.mesh_view]` settings to [`preview`] (once a frame,
/// before it draws).
pub fn set_quick_look(ctx: &egui::Context, cfg: &soyuz_core::config::ViewersMesh) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("soyuz.mesh.quicklook"), cfg.clone()));
}

/// Quick Look's GPU drawing of every triangle of `model`. `false`: not drawn (no wgpu
/// renderer, `renderer = "cpu"`, past `gpu_max_triangles`, or the vertex data is still
/// being built), the turntable painter draws its reduced copy instead.
fn quick_look_gpu(ui: &Ui, rect: Rect, model: &MeshModel, view: View, id: Id, p: &Palette) -> bool {
    use soyuz_core::config::{MeshRenderer, UpAxis, ViewersMesh};
    let Some(cfg) = ui.data(|d| d.get_temp::<ViewersMesh>(Id::unique("soyuz.mesh.quicklook"))) else { return false };
    let wanted = match cfg.renderer {
        MeshRenderer::Cpu => false,
        MeshRenderer::Gpu => true,
        MeshRenderer::Auto => model.stats.triangles as u64 <= cfg.gpu_max_triangles_clamped(),
    };
    if !wanted || !mesh_gpu::available() {
        return false;
    }
    let Some(bytes) = mesh_gpu::mesh_bytes(model, ui.ctx()) else {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        return false;
    };
    let z_up = !crate::formats::mesh::fixed_y_up(model.format) && cfg.up_axis == UpAxis::Z;
    let cam = Camera { yaw: view.yaw, pitch: view.pitch, zoom: view.zoom, pan: [0.0; 2], z_up };
    let (center, radius) = model.frame();
    let ppp = ui.ctx().pixels_per_point();
    let size = [(rect.width() * ppp).round() as u32, (rect.height() * ppp).round() as u32];
    let fr = cam.frame(center, radius, rect.width() / rect.height().max(1.0));
    let u = mesh_gpu::Uniforms {
        view: fr.view,
        proj: fr.proj,
        tint: tint(p),
        wire: wire(p, cfg.display),
        mode: match cfg.display {
            MeshDisplay::Shaded => 0,
            MeshDisplay::Wireframe => 1,
            MeshDisplay::Both => 2,
        },
        line_px: (0.6 * ppp).max(0.6),
    };
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    mesh_gpu::paint(&painter, rect, id.with("mesh.quicklook").value(), bytes, size, cfg.msaa_samples(), u);
    true
}

/// The preview pane (`interactive`: Quick Look, on the GPU when it can): the turntable
/// painter.
pub fn preview(ui: &mut Ui, rect: Rect, model: &MeshModel, id: Id, p: &Palette, interactive: bool) {
    backdrop(ui, rect, p);
    let now = ui.input(|i| i.time);
    let mut st =
        ui.data(|d| d.get_temp::<PreviewState>(id)).unwrap_or(PreviewState { view: View::default(), touched: -10.0 });
    let resp = ui.interact(rect, id.with("drag"), Sense::click_and_drag());
    if resp.dragged() {
        let d = resp.drag_delta();
        st.view.yaw += d.x * 0.01;
        st.view.pitch = (st.view.pitch + d.y * 0.01).clamp(-1.55, 1.55);
        st.touched = now;
    }
    if resp.hovered() && interactive {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y + i.zoom_delta().ln() * 200.0);
        if scroll != 0.0 {
            st.view.zoom = (st.view.zoom * (scroll / 300.0).exp()).clamp(0.3, 6.0);
            st.touched = now;
        }
    }
    if resp.double_clicked() {
        st.view = View::default();
        st.touched = now;
    }
    let reduced = ui.style().animation_time <= 0.0;
    if model.turntable && !reduced && !resp.dragged() && now - st.touched > 2.5 {
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        st.view.yaw += dt * 0.45;
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| d.insert_temp(id, st));

    if !(interactive && quick_look_gpu(ui, rect, model, st.view, id, p)) {
        let radius = rect.width().min(rect.height()) * 0.36;
        let center = rect.center() - vec2(0.0, rect.height() * 0.02);
        // Soft ground shadow: stacked ellipses fading outwards.
        let sc = center + vec2(0.0, radius * 0.95);
        for k in 0..6 {
            let f = 1.0 - k as f32 * 0.12;
            ui.painter().add(Shape::ellipse_filled(
                sc,
                vec2(radius * 0.75, radius * 0.1) * f * 1.25,
                Color32::from_black_alpha(if p.dark { 22 } else { 12 }),
            ));
        }
        let tint = to_f(p.accent).map(|a| 0.75 + 0.25 * a);
        let mut mesh = crate::ui::gfx::MeshSink(egui::epaint::Mesh::default());
        crate::formats::mesh::project(&model.display, st.view, [center.x, center.y], radius, tint, &mut mesh);
        ui.painter().with_clip_rect(rect.intersect(ui.clip_rect())).add(Shape::mesh(mesh.0));
    }
    let hint = if interactive { tr!("views-rich-model-hint-full") } else { tr!("views-rich-model-hint") };
    ui.painter().text(
        rect.left_bottom() + vec2(12.0, -12.0),
        Align2::LEFT_BOTTOM,
        hint,
        ui_font(11.0),
        p.text_tertiary,
    );
}

/// "The … viewer is on its way" for `format`.
pub fn coming(ui: &Ui, rect: Rect, format: Format, p: &Palette) {
    super::message(ui, rect, ph::CUBE, format.label(), &tr!("viewer-mesh-coming", format = format.label()), p);
}
