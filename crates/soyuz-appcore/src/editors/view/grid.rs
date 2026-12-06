//! The spreadsheet / CSV viewer's per-tab state (family Grid; owned by the grid agent,
//! `docs/VIEWERS-CONTRACT.md`): the sheet shown, the cell cursor and scroll, column zoom
//! and the `[viewers.grid]` options the painters follow.

use soyuz_core::config::Action;

use super::{Outcome, ViewCfg};
use crate::formats::grid::{Cell, GridModel};

const ZOOM_STEP: f32 = 1.1;

#[derive(Clone, Debug, PartialEq)]
pub struct GridView {
    pub sheet: usize,
    /// The cell cursor (row, column).
    pub cursor: (u32, u32),
    /// First row / column in view.
    pub scroll: (u32, u32),
    pub zoom: f32,
    /// The sheet list is shown.
    pub sidebar: bool,
    pub field_focus: bool,
    /// `[viewers.grid]`.
    pub frozen_header: bool,
    pub max_col_width: f32,
}

impl GridView {
    pub fn new(cfg: &ViewCfg) -> Self {
        let mut v = GridView {
            sheet: 0,
            cursor: (0, 0),
            scroll: (0, 0),
            zoom: 1.0,
            sidebar: false,
            field_focus: false,
            frozen_header: true,
            max_col_width: 0.0,
        };
        v.set_config(cfg);
        v
    }

    pub fn set_config(&mut self, cfg: &ViewCfg) {
        self.frozen_header = cfg.grid.frozen_header;
        self.max_col_width = cfg.grid.max_col_width_clamped();
    }

    pub fn command(&mut self, a: &Action, model: Option<&GridModel>) -> Outcome {
        let sheets = model.map_or(0, |m| m.source.sheets().len());
        match a {
            Action::ViewerZoomIn => self.zoom = (self.zoom * ZOOM_STEP).min(3.0),
            Action::ViewerZoomOut => self.zoom = (self.zoom / ZOOM_STEP).max(0.5),
            Action::ViewerFit | Action::ViewerResetView => self.zoom = 1.0,
            Action::ViewerToggleSidebar => self.sidebar = !self.sidebar,
            Action::ViewerNextSheet | Action::ViewerPrevSheet if sheets > 1 => {
                let step = if *a == Action::ViewerNextSheet { 1 } else { sheets - 1 };
                self.sheet = (self.sheet + step) % sheets;
                self.cursor = (0, 0);
                self.scroll = (0, 0);
            }
            Action::ViewerCopy => {
                let Some(m) = model else { return Outcome::Ignored };
                let (r, c) = self.cursor;
                return Outcome::Copy(m.source.cell(self.sheet, r, c).map(|c| cell_text(&c)).unwrap_or_default());
            }
            _ => return Outcome::Ignored,
        }
        Outcome::Done
    }

    pub fn close_bars(&mut self) -> bool {
        false
    }

    /// `editor:view=grid=<cmd>=<value>` (grid-agent commands, e.g. `cell=B12`).
    pub fn devscript(&mut self, cmd: &str, val: &str) -> bool {
        let _ = (cmd, val);
        false
    }
}

/// A cell as text (what `ViewerCopy` copies and the terminal UI prints).
pub fn cell_text(c: &Cell) -> String {
    match c {
        Cell::Empty => String::new(),
        Cell::Text(s) | Cell::DateTime(s) | Cell::Error(s) => s.clone(),
        Cell::Number(n) => n.to_string(),
        Cell::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
    }
}
