//! The CAD viewer's per-tab state (family Scene2D; owned by the CAD agent,
//! `docs/VIEWERS-CONTRACT.md`): camera (zoom around a centre in drawing units), the layer
//! panel, hidden layers, and the `[viewers.cad_view]` options the painters follow.

use std::collections::HashSet;

use soyuz_core::config::{Action, CadBackground};

use super::{Outcome, ViewCfg};
use crate::formats::scene2d::Scene2D;

/// Zoom steps of `ViewerZoomIn` / `ViewerZoomOut`.
const ZOOM_STEP: f32 = 1.25;

#[derive(Clone, Debug, PartialEq)]
pub struct CadView {
    /// 1.0 = the whole drawing fits; larger zooms in.
    pub zoom: f32,
    /// View centre in drawing units (`None`: the drawing's centre).
    pub center: Option<[f64; 2]>,
    /// The layer panel is shown.
    pub sidebar: bool,
    pub hidden_layers: HashSet<u32>,
    /// A text field (layer filter) has the keyboard.
    pub field_focus: bool,
    /// `[viewers.cad_view]`.
    pub background: CadBackground,
    pub hatch_fill: bool,
    pub lineweights: bool,
}

impl CadView {
    pub fn new(cfg: &ViewCfg) -> Self {
        let mut v = CadView {
            zoom: 1.0,
            center: None,
            sidebar: false,
            hidden_layers: HashSet::new(),
            field_focus: false,
            background: CadBackground::Theme,
            hatch_fill: true,
            lineweights: true,
        };
        v.set_config(cfg);
        v
    }

    pub fn set_config(&mut self, cfg: &ViewCfg) {
        self.background = cfg.cad.background;
        self.hatch_fill = cfg.cad.hatch_fill;
        self.lineweights = cfg.cad.lineweights;
    }

    /// A viewer command (`model`: `None` while loading or after an error).
    pub fn command(&mut self, a: &Action, model: Option<&Scene2D>) -> Outcome {
        let _ = model;
        match a {
            Action::ViewerZoomIn => self.zoom = (self.zoom * ZOOM_STEP).min(10_000.0),
            Action::ViewerZoomOut => self.zoom = (self.zoom / ZOOM_STEP).max(0.01),
            Action::ViewerFit | Action::ViewerResetView => {
                self.zoom = 1.0;
                self.center = None;
            }
            Action::ViewerToggleSidebar => self.sidebar = !self.sidebar,
            _ => return Outcome::Ignored,
        }
        Outcome::Done
    }

    pub fn close_bars(&mut self) -> bool {
        false
    }

    /// `editor:view=scene2d=<cmd>=<value>` (CAD-agent commands, e.g. `layer=<name>`).
    pub fn devscript(&mut self, cmd: &str, val: &str) -> bool {
        let _ = (cmd, val);
        false
    }
}
