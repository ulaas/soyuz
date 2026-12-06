//! The CAD viewer's per-tab state (family Scene2D; owned by the CAD agent,
//! `docs/VIEWERS-CONTRACT.md`): camera (zoom around a centre in drawing units), the layer
//! panel, layers the user switched on or off, and the `[viewers.cad_view]` options the
//! painters follow. Geographic scenes (GPX / KML / GeoJSON) add the track whose elevation
//! profile is shown (`ViewerNextSheet` / `ViewerPrevSheet` switch it) and the profile
//! point under the pointer, which the map marks.

use std::collections::HashSet;

use soyuz_core::config::{Action, CadBackground};

use super::{Outcome, ViewCfg};
use crate::formats::scene2d::Scene2D;

/// Zoom steps of `ViewerZoomIn` / `ViewerZoomOut`.
const ZOOM_STEP: f32 = 1.25;
/// Zoom range relative to "fit".
pub const MIN_ZOOM: f32 = 0.01;
pub const MAX_ZOOM: f32 = 100_000.0;

#[derive(Clone, Debug, PartialEq)]
pub struct CadView {
    /// 1.0 = the whole drawing fits; larger zooms in.
    pub zoom: f32,
    /// View centre in drawing units (`None`: the drawing's centre).
    pub center: Option<[f64; 2]>,
    /// The layer panel is shown.
    pub sidebar: bool,
    /// Layers flipped from their state in the file (an off layer the user showed, an on
    /// layer the user hid): [`Scene2D::layer_shown`].
    pub toggled_layers: HashSet<u32>,
    /// Layer names to flip once the drawing is loaded (devscript `scene2d=layer=<name>`).
    pub pending_layers: Vec<String>,
    /// The pointer's position in drawing units (status line, `ViewerCopy`).
    pub cursor: Option<[f64; 2]>,
    /// A text field (layer filter) has the keyboard.
    pub field_focus: bool,
    /// `[viewers.cad_view]`.
    pub background: CadBackground,
    pub hatch_fill: bool,
    pub lineweights: bool,
    /// Geographic scenes: the profiled track shown in the elevation strip (an index into
    /// [`crate::formats::scene2d::geo::GeoInfo::profiled`]).
    pub track: usize,
    /// Geographic scenes: the profile point under the pointer, scene metres (the map marks it).
    pub profile_hover: Option<[f64; 2]>,
}

impl CadView {
    pub fn new(cfg: &ViewCfg) -> Self {
        let mut v = CadView {
            zoom: 1.0,
            center: None,
            sidebar: false,
            toggled_layers: HashSet::new(),
            pending_layers: Vec::new(),
            cursor: None,
            field_focus: false,
            background: CadBackground::Theme,
            hatch_fill: true,
            lineweights: true,
            track: 0,
            profile_hover: None,
        };
        v.set_config(cfg);
        v
    }

    pub fn set_config(&mut self, cfg: &ViewCfg) {
        self.background = cfg.cad.background;
        self.hatch_fill = cfg.cad.hatch_fill;
        self.lineweights = cfg.cad.lineweights;
    }

    /// Zoom by `factor` keeping drawing point `anchor` where it is on screen (`anchor`:
    /// `None` zooms around the view centre). `centre` is the current view centre.
    pub fn zoom_at(&mut self, factor: f32, anchor: Option<[f64; 2]>, centre: [f64; 2]) {
        let old = self.zoom;
        let new = (old * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if let Some(a) = anchor {
            let k = (old / new) as f64;
            self.center = Some([a[0] + (centre[0] - a[0]) * k, a[1] + (centre[1] - a[1]) * k]);
        }
        self.zoom = new;
    }

    /// Flip layer `i` on or off.
    pub fn toggle_layer(&mut self, i: u32) {
        if !self.toggled_layers.remove(&i) {
            self.toggled_layers.insert(i);
        }
    }

    /// Apply the devscript's pending layer flips (names compare case-insensitively).
    pub fn apply_pending(&mut self, model: &Scene2D) {
        for name in std::mem::take(&mut self.pending_layers) {
            match model.layers.iter().position(|l| l.name.eq_ignore_ascii_case(&name)) {
                Some(i) => self.toggle_layer(i as u32),
                None => log::warn!("SOYUZ_SCRIPT scene2d=layer={name}: no such layer"),
            }
        }
    }

    /// A viewer command (`model`: `None` while loading or after an error).
    pub fn command(&mut self, a: &Action, model: Option<&Scene2D>) -> Outcome {
        match a {
            Action::ViewerZoomIn => self.zoom = (self.zoom * ZOOM_STEP).min(MAX_ZOOM),
            Action::ViewerZoomOut => self.zoom = (self.zoom / ZOOM_STEP).max(MIN_ZOOM),
            Action::ViewerFit => {
                self.zoom = 1.0;
                self.center = None;
            }
            Action::ViewerResetView => {
                self.zoom = 1.0;
                self.center = None;
                self.toggled_layers.clear();
                self.track = 0;
            }
            Action::ViewerNextSheet | Action::ViewerPrevSheet => {
                return self.step_track(model, matches!(a, Action::ViewerNextSheet));
            }
            Action::ViewerToggleSidebar => self.sidebar = !self.sidebar,
            Action::ViewerCopy => {
                let Some(m) = model else { return Outcome::Ignored };
                return Outcome::Copy(self.copy_text(m));
            }
            _ => return Outcome::Ignored,
        }
        Outcome::Done
    }

    /// Geographic scenes: the next / previous profiled track (wraps).
    fn step_track(&mut self, model: Option<&Scene2D>, next: bool) -> Outcome {
        let n = model.and_then(|m| m.geo.as_ref()).map_or(0, |g| g.profiled().len());
        if n < 2 {
            return Outcome::Ignored;
        }
        let cur = self.track.min(n - 1);
        self.track = if next { (cur + 1) % n } else { (cur + n - 1) % n };
        Outcome::Done
    }

    /// `ViewerCopy`: the pointer's coordinates when it is over the drawing (latitude,
    /// longitude on a map), else the facts.
    fn copy_text(&self, m: &Scene2D) -> String {
        if let (Some(p), Some(g)) = (self.cursor, m.geo.as_ref()) {
            let (lat, lon) = g.unproject(p);
            return format!("{lat:.6}, {lon:.6}");
        }
        if let Some([x, y]) = self.cursor {
            return format!(
                "{}, {}",
                crate::formats::scene2d::dxf::short_num(x),
                crate::formats::scene2d::dxf::short_num(y)
            );
        }
        m.facts.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join("\n")
    }

    pub fn close_bars(&mut self) -> bool {
        if self.sidebar {
            self.sidebar = false;
            return true;
        }
        false
    }

    /// `editor:view=scene2d=<cmd>=<value>`: `layer=<name>` (flip a layer), `zoom=<factor>`
    /// (relative to fit), `center=<x>,<y>` (drawing units), `track=<n>` (the n-th profiled
    /// track of a map, from 1).
    pub fn devscript(&mut self, cmd: &str, val: &str) -> bool {
        match cmd {
            "layer" if !val.is_empty() => self.pending_layers.push(val.to_string()),
            "track" => match val.parse::<usize>() {
                Ok(n) if n >= 1 => self.track = n - 1,
                _ => return false,
            },
            "zoom" => match val.parse::<f32>() {
                Ok(z) if z.is_finite() && z > 0.0 => self.zoom = z.clamp(MIN_ZOOM, MAX_ZOOM),
                _ => return false,
            },
            "center" => {
                let mut it = val.split(',').map(|s| s.trim().parse::<f64>());
                match (it.next(), it.next()) {
                    (Some(Ok(x)), Some(Ok(y))) if x.is_finite() && y.is_finite() => self.center = Some([x, y]),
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
    fn zoom_keeps_the_anchor_in_place() {
        let mut v = CadView::new(&ViewCfg::default());
        v.zoom_at(2.0, Some([10.0, 0.0]), [0.0, 0.0]);
        assert_eq!(v.zoom, 2.0);
        // The anchor was 10 units right of the centre; at twice the zoom it must be 5.
        assert_eq!(v.center, Some([5.0, 0.0]));
    }

    #[test]
    fn commands_and_devscript() {
        let mut v = CadView::new(&ViewCfg::default());
        assert_eq!(v.command(&Action::ViewerToggleSidebar, None), Outcome::Done);
        assert!(v.close_bars());
        assert!(!v.close_bars());
        assert!(v.devscript("zoom", "4"));
        assert!(v.devscript("center", "1,2"));
        assert_eq!((v.zoom, v.center), (4.0, Some([1.0, 2.0])));
        assert!(!v.devscript("center", "x"));
        v.toggle_layer(3);
        assert_eq!(v.command(&Action::ViewerResetView, None), Outcome::Done);
        assert!(v.toggled_layers.is_empty() && v.center.is_none());
        assert_eq!(v.command(&Action::ViewerCopy, None), Outcome::Ignored);
        assert_eq!(v.command(&Action::ViewerNextSheet, None), Outcome::Ignored);
    }

    #[test]
    fn map_tracks_switch_and_copy_lat_lon() {
        use crate::formats::scene2d::geo::{GeoInfo, GeoTrack, ProfilePoint};
        let mut m = Scene2D::empty(crate::formats::Format::Gpx);
        let prof = vec![ProfilePoint::default(); 2];
        let t = |n: &str| GeoTrack { name: n.into(), profile: prof.clone(), ..Default::default() };
        m.geo = Some(GeoInfo { lat0: 41.0, lon0: 29.0, tracks: vec![t("a"), t("b"), t("c")], ..Default::default() });
        let mut v = CadView::new(&ViewCfg::default());
        assert_eq!(v.command(&Action::ViewerPrevSheet, Some(&m)), Outcome::Done);
        assert_eq!(v.track, 2);
        assert_eq!(v.command(&Action::ViewerNextSheet, Some(&m)), Outcome::Done);
        assert_eq!(v.track, 0);
        assert!(v.devscript("track", "2") && v.track == 1);
        assert!(!v.devscript("track", "0"));
        v.cursor = Some([0.0, 0.0]);
        assert_eq!(v.command(&Action::ViewerCopy, Some(&m)), Outcome::Copy("41.000000, 29.000000".into()));
    }
}
