//! The 3D viewer's per-tab state (family Mesh; owned by the mesh agent,
//! `docs/VIEWERS-CONTRACT.md`): orbit camera, display mode and the `[viewers.mesh_view]`
//! options the painters follow (renderer choice, GPU triangle budget, MSAA, up axis,
//! axes).

use soyuz_core::config::{Action, MeshDisplay, MeshRenderer, UpAxis};

use super::{Outcome, ViewCfg};
use crate::formats::mesh::MeshModel;

const ZOOM_STEP: f32 = 1.2;

#[derive(Clone, Debug, PartialEq)]
pub struct MeshView {
    /// Orbit angles (radians).
    pub yaw: f32,
    pub pitch: f32,
    /// 1.0 = the model fits.
    pub zoom: f32,
    pub display: MeshDisplay,
    /// The statistics panel is shown.
    pub sidebar: bool,
    pub field_focus: bool,
    /// `[viewers.mesh_view]`.
    pub renderer: MeshRenderer,
    pub gpu_max_triangles: u64,
    pub msaa: u32,
    pub up_axis: UpAxis,
    pub show_axes: bool,
}

impl MeshView {
    pub const DEFAULT_YAW: f32 = 0.6;
    pub const DEFAULT_PITCH: f32 = 0.42;

    pub fn new(cfg: &ViewCfg) -> Self {
        let mut v = MeshView {
            yaw: Self::DEFAULT_YAW,
            pitch: Self::DEFAULT_PITCH,
            zoom: 1.0,
            display: MeshDisplay::Shaded,
            sidebar: false,
            field_focus: false,
            renderer: MeshRenderer::Auto,
            gpu_max_triangles: 0,
            msaa: 1,
            up_axis: UpAxis::Z,
            show_axes: true,
        };
        v.set_config(cfg);
        v
    }

    pub fn set_config(&mut self, cfg: &ViewCfg) {
        let m = &cfg.mesh;
        self.display = m.display;
        self.renderer = m.renderer;
        self.gpu_max_triangles = m.gpu_max_triangles_clamped();
        self.msaa = m.msaa_samples();
        self.up_axis = m.up_axis;
        self.show_axes = m.show_axes;
    }

    /// Whether the GPU path should draw a model of `triangles` (the frontend also needs a
    /// wgpu renderer).
    pub fn wants_gpu(&self, triangles: u64) -> bool {
        match self.renderer {
            MeshRenderer::Cpu => false,
            MeshRenderer::Gpu => true,
            MeshRenderer::Auto => triangles <= self.gpu_max_triangles,
        }
    }

    pub fn command(&mut self, a: &Action, model: Option<&MeshModel>) -> Outcome {
        let _ = model;
        match a {
            Action::ViewerZoomIn => self.zoom = (self.zoom * ZOOM_STEP).min(100.0),
            Action::ViewerZoomOut => self.zoom = (self.zoom / ZOOM_STEP).max(0.05),
            Action::ViewerFit => self.zoom = 1.0,
            Action::ViewerResetView => {
                self.yaw = Self::DEFAULT_YAW;
                self.pitch = Self::DEFAULT_PITCH;
                self.zoom = 1.0;
            }
            Action::ViewerToggleSidebar => self.sidebar = !self.sidebar,
            Action::ViewerToggleWireframe => {
                self.display = match self.display {
                    MeshDisplay::Shaded => MeshDisplay::Wireframe,
                    MeshDisplay::Wireframe => MeshDisplay::Both,
                    MeshDisplay::Both => MeshDisplay::Shaded,
                }
            }
            _ => return Outcome::Ignored,
        }
        Outcome::Done
    }

    pub fn close_bars(&mut self) -> bool {
        false
    }

    /// `editor:view=mesh=<cmd>=<value>` (mesh-agent commands, e.g. `orbit=30,10`).
    pub fn devscript(&mut self, cmd: &str, val: &str) -> bool {
        let _ = (cmd, val);
        false
    }
}
