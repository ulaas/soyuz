//! The 3D viewer's per-tab state (family Mesh; owned by the mesh agent,
//! `docs/VIEWERS-CONTRACT.md`): orbit camera, display mode and the `[viewers.mesh_view]`
//! options the painters follow (renderer choice, GPU triangle budget, MSAA, up axis,
//! axes). Keys: `+` / `-` zoom, `F` fit, `0` reset, `W` shaded → wireframe → both, `S`
//! statistics, `]` / `[` turn the model 15° (orbit without a mouse), `Ctrl+C` copies the
//! statistics.

use soyuz_core::config::{Action, MeshDisplay, MeshRenderer, UpAxis};

use super::{Outcome, ViewCfg};
use crate::formats::mesh::MeshModel;
use crate::formats::mesh::camera::Camera;

const ZOOM_STEP: f32 = 1.2;
const TURN: f32 = std::f32::consts::PI / 12.0;
pub const PITCH_LIMIT: f32 = 1.55;

#[derive(Clone, Debug, PartialEq)]
pub struct MeshView {
    /// Orbit angles (radians).
    pub yaw: f32,
    pub pitch: f32,
    /// 1.0 = the model fits.
    pub zoom: f32,
    /// Pan in normalized device units.
    pub pan: [f32; 2],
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
    pub const DEFAULT_YAW: f32 = Camera::DEFAULT_YAW;
    pub const DEFAULT_PITCH: f32 = Camera::DEFAULT_PITCH;

    pub fn new(cfg: &ViewCfg) -> Self {
        let mut v = MeshView {
            yaw: Self::DEFAULT_YAW,
            pitch: Self::DEFAULT_PITCH,
            zoom: 1.0,
            pan: [0.0; 2],
            display: MeshDisplay::Shaded,
            sidebar: true,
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

    /// The camera for `model` (glTF is always Y-up; the others follow `up_axis`).
    pub fn camera(&self, model: Option<&MeshModel>) -> Camera {
        let fixed_y = model.is_some_and(|m| crate::formats::mesh::fixed_y_up(m.format));
        Camera {
            yaw: self.yaw,
            pitch: self.pitch,
            zoom: self.zoom,
            pan: self.pan,
            z_up: !fixed_y && self.up_axis == UpAxis::Z,
        }
    }

    /// Orbit by a drag of (`dx`, `dy`) radians.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        if dx.is_finite() && dy.is_finite() {
            self.yaw = (self.yaw + dx).rem_euclid(std::f32::consts::TAU);
            self.pitch = (self.pitch + dy).clamp(-PITCH_LIMIT, PITCH_LIMIT);
        }
    }

    /// Zoom by `factor` (clamped).
    pub fn zoom_by(&mut self, factor: f32) {
        if factor.is_finite() && factor > 0.0 {
            self.zoom = (self.zoom * factor).clamp(0.05, 100.0);
        }
    }

    /// Pan by (`dx`, `dy`) normalized device units.
    pub fn pan_by(&mut self, dx: f32, dy: f32) {
        if dx.is_finite() && dy.is_finite() {
            self.pan = [(self.pan[0] + dx).clamp(-20.0, 20.0), (self.pan[1] + dy).clamp(-20.0, 20.0)];
        }
    }

    pub fn fit(&mut self) {
        self.zoom = 1.0;
        self.pan = [0.0; 2];
    }

    pub fn reset(&mut self) {
        self.fit();
        self.yaw = Self::DEFAULT_YAW;
        self.pitch = Self::DEFAULT_PITCH;
    }

    pub fn command(&mut self, a: &Action, model: Option<&MeshModel>) -> Outcome {
        match a {
            Action::ViewerZoomIn => self.zoom_by(ZOOM_STEP),
            Action::ViewerZoomOut => self.zoom_by(1.0 / ZOOM_STEP),
            Action::ViewerFit => self.fit(),
            Action::ViewerResetView => self.reset(),
            Action::ViewerToggleSidebar => self.sidebar = !self.sidebar,
            Action::ViewerToggleWireframe => {
                self.display = match self.display {
                    MeshDisplay::Shaded => MeshDisplay::Wireframe,
                    MeshDisplay::Wireframe => MeshDisplay::Both,
                    MeshDisplay::Both => MeshDisplay::Shaded,
                }
            }
            Action::ViewerNextSheet => self.orbit(TURN, 0.0),
            Action::ViewerPrevSheet => self.orbit(-TURN, 0.0),
            Action::ViewerCopy => {
                let Some(m) = model else { return Outcome::Ignored };
                let mut s = format!("{}\n", m.format.label());
                for (k, v) in m.stats_lines() {
                    s.push_str(&format!("{k}: {v}\n"));
                }
                return Outcome::Copy(s);
            }
            _ => return Outcome::Ignored,
        }
        Outcome::Done
    }

    pub fn close_bars(&mut self) -> bool {
        false
    }

    /// `editor:view=mesh=<cmd>=<value>`: `orbit=<yaw°>,<pitch°>`, `zoom=<factor>`,
    /// `pan=<x>,<y>`, `display=shaded|wireframe|both`, `renderer=auto|gpu|cpu`,
    /// `sidebar=on|off`, `axes=on|off`, `up=z|y`.
    pub fn devscript(&mut self, cmd: &str, val: &str) -> bool {
        let pair = || {
            let (a, b) = val.split_once(',')?;
            Some((a.trim().parse::<f32>().ok()?, b.trim().parse::<f32>().ok()?))
        };
        let on = || matches!(val, "on" | "true" | "1" | "");
        match cmd {
            "orbit" => {
                let Some((y, p)) = pair() else { return false };
                self.yaw = 0.0;
                self.pitch = 0.0;
                self.orbit(y.to_radians(), p.to_radians());
            }
            "zoom" => match val.parse::<f32>() {
                Ok(z) if z.is_finite() && z > 0.0 => self.zoom = z.clamp(0.05, 100.0),
                _ => return false,
            },
            "pan" => {
                let Some((x, y)) = pair() else { return false };
                self.pan = [0.0; 2];
                self.pan_by(x, y);
            }
            "display" => {
                self.display = match val {
                    "shaded" => MeshDisplay::Shaded,
                    "wireframe" => MeshDisplay::Wireframe,
                    "both" => MeshDisplay::Both,
                    _ => return false,
                }
            }
            "renderer" => {
                self.renderer = match val {
                    "auto" => MeshRenderer::Auto,
                    "gpu" => MeshRenderer::Gpu,
                    "cpu" => MeshRenderer::Cpu,
                    _ => return false,
                }
            }
            "sidebar" => self.sidebar = on(),
            "axes" => self.show_axes = on(),
            "up" => {
                self.up_axis = match val {
                    "z" => UpAxis::Z,
                    "y" => UpAxis::Y,
                    _ => return false,
                }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_and_devscript() {
        let mut v = MeshView::new(&ViewCfg::default());
        assert!(v.sidebar);
        assert_eq!(v.command(&Action::ViewerZoomIn, None), Outcome::Done);
        assert!(v.zoom > 1.0);
        v.pan_by(0.5, 0.0);
        v.command(&Action::ViewerFit, None);
        assert_eq!((v.zoom, v.pan), (1.0, [0.0; 2]));
        let y = v.yaw;
        v.command(&Action::ViewerNextSheet, None);
        assert!((v.yaw - y - TURN).abs() < 1e-5);
        v.command(&Action::ViewerToggleWireframe, None);
        assert_eq!(v.display, MeshDisplay::Wireframe);
        assert_eq!(v.command(&Action::ViewerCopy, None), Outcome::Ignored);
        assert!(v.devscript("orbit", "30,10"));
        assert!((v.yaw - 30f32.to_radians()).abs() < 1e-5);
        v.orbit(0.0, 10.0);
        assert_eq!(v.pitch, PITCH_LIMIT);
        assert!(v.devscript("renderer", "cpu") && !v.wants_gpu(1));
        assert!(v.devscript("display", "both") && v.display == MeshDisplay::Both);
        assert!(!v.devscript("zoom", "nan") && !v.devscript("bogus", ""));
        v.command(&Action::ViewerResetView, None);
        assert_eq!(v.yaw, MeshView::DEFAULT_YAW);
    }
}
