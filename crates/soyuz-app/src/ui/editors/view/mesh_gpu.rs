//! The 3D viewer's GPU path (owned by the mesh agent, `docs/VIEWERS-CONTRACT.md`): an
//! `egui_wgpu` paint callback that renders a mesh into its own colour + Depth32 target
//! (MSAA from `[viewers.mesh_view] msaa`) and composites it into the egui pass, with the
//! shader in `mesh_gpu.wgsl` (lit surfaces, barycentric wireframe).
//!
//! Like `ui::preview::video_gpu`: [`init`] registers this module's [`Resources`] in
//! egui-wgpu's callback resources when the app starts (wgpu renderer only) and records the
//! device limits; [`available`] is `false` otherwise (glow renderer, tests) and the CPU
//! rasterizer draws instead. Wave 0 registers an empty slot: the mesh agent adds the
//! pipeline, per-view targets and buffers to [`Resources`] and implements [`paint`].

use std::collections::HashMap;
use std::sync::OnceLock;

use eframe::egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::wgpu;

/// The WGSL source of the mesh pipeline.
pub const SHADER: &str = include_str!("mesh_gpu.wgsl");

/// What [`init`] found: the target format and the device's limits.
#[derive(Clone, Copy, Debug)]
pub struct GpuInfo {
    pub target_format: wgpu::TextureFormat,
    pub max_texture_side: u32,
    /// Largest MSAA sample count the target format supports (1 when none).
    pub max_samples: u32,
}

static INFO: OnceLock<GpuInfo> = OnceLock::new();

/// The callback resources of the mesh pipeline (one per app; per-view targets keyed by
/// the view's id).
#[derive(Default)]
pub struct Resources {
    /// Per-view GPU state (colour / depth targets, vertex buffers), keyed by view id.
    pub views: HashMap<u64, ViewTargets>,
}

/// One view's GPU state (the mesh agent fills it).
#[derive(Default)]
pub struct ViewTargets {}

/// Register the (empty) resource slot with the wgpu renderer (once, at start-up).
/// Nothing happens with another renderer.
pub fn init(cc: &eframe::CreationContext<'_>) {
    let Some(rs) = cc.wgpu_render_state.as_ref() else { return };
    let flags = rs.adapter.get_texture_format_features(rs.target_format).flags;
    let max_samples = [8, 4, 2].into_iter().find(|n| flags.sample_count_supported(*n)).unwrap_or(1);
    rs.renderer.write().callback_resources.insert(Resources::default());
    let _ = INFO.set(GpuInfo {
        target_format: rs.target_format,
        max_texture_side: rs.device.limits().max_texture_dimension_2d,
        max_samples,
    });
}

/// The GPU path can draw (wgpu renderer, [`init`] ran).
pub fn available() -> bool {
    INFO.get().is_some()
}

/// What [`init`] found (`None` without the GPU path).
pub fn info() -> Option<GpuInfo> {
    INFO.get().copied()
}

/// Draw view `view` of a mesh into `rect` (wave 0: registers a callback that draws
/// nothing; the mesh agent passes the model and camera through [`MeshCallback`]).
pub fn paint(painter: &egui::Painter, rect: egui::Rect, view: u64) {
    painter.add(egui_wgpu::Callback::new_paint_callback(rect, MeshCallback { view }));
}

/// The paint callback of one view.
pub struct MeshCallback {
    pub view: u64,
}

impl CallbackTrait for MeshCallback {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        _screen: &ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(r) = resources.get_mut::<Resources>() {
            r.views.entry(self.view).or_default();
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        _pass: &mut wgpu::RenderPass<'static>,
        _resources: &CallbackResources,
    ) {
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn shader_has_both_entry_points() {
        assert!(super::SHADER.contains("fn vs_main") && super::SHADER.contains("fn fs_main"));
        // No GPU in unit tests: the CPU path draws.
        assert!(!super::available());
    }
}
