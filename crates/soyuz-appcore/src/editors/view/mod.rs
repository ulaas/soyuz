//! The format viewers' document model (`DocKind::View`): one read-only tab per file in
//! the editor panel, for every [`crate::formats`] family (CAD drawings, 3D meshes, rich
//! documents, grids, info cards).
//!
//! * [`ViewDoc`] parses the file on a guarded worker ([`formats::load_guarded`], `[viewers]`
//!   caps and timeout) and holds the shared [`ViewModel`]; the frontends draw it with the
//!   family painters (`soyuz-app` `ui::editors::view`, `soyuz-tui` `view::editor::view`).
//! * [`FamilyView`] is the per-tab view state of the family (camera, zoom, sheet, scroll,
//!   expanded sections); each family module ([`cad`], [`mesh`], [`doc`], [`grid`],
//!   [`info`]) owns its state and the [`Action::is_viewer`] commands it takes.
//! * Commands come from `KeyContext::Viewer` (`editors::commands::BindDoc::View`) and the
//!   palette; `ViewerCopy` hands text back through [`ViewDoc::take_copy`] (the core puts it
//!   on the clipboard).

pub mod cad;
pub mod doc;
pub mod grid;
pub mod info;
pub mod mesh;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crossbeam_channel::{Receiver, bounded};
use soyuz_core::config::{Action, Config, ViewerLinks, ViewersCad, ViewersGrid, ViewersMesh};

use crate::formats::{self, Caps, Family, Format, LoadError, OwnedInput, ViewModel};
use crate::services::mailbox::Wake;

/// The viewer settings a tab follows (from `[viewers]`, refreshed every frame).
#[derive(Clone, Debug, PartialEq)]
pub struct ViewCfg {
    pub caps: Caps,
    pub mesh: ViewersMesh,
    pub cad: ViewersCad,
    pub grid: ViewersGrid,
    /// `[viewers] external_links`: links in documents and info cards.
    pub external_links: ViewerLinks,
}

impl ViewCfg {
    pub fn from_config(c: &Config) -> Self {
        ViewCfg {
            caps: Caps::from_config(&c.viewers),
            mesh: c.viewers.mesh_view.clone(),
            cad: c.viewers.cad_view.clone(),
            grid: c.viewers.grid.clone(),
            external_links: c.viewers.external_links,
        }
    }
}

impl Default for ViewCfg {
    fn default() -> Self {
        ViewCfg::from_config(&Config::default())
    }
}

/// What a family's command did.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// The command means nothing here (no sheets in a drawing, …).
    Ignored,
    Done,
    /// Put this text on the clipboard (`ViewerCopy`).
    Copy(String),
}

/// Where the parse stands.
pub enum ViewState {
    Loading,
    Ready(Arc<ViewModel>),
    /// `LoadError::Unsupported`: the family is not finished (the frontends show its
    /// "coming" placeholder).
    Failed(LoadError),
}

/// The per-tab view state of the document's family.
pub enum FamilyView {
    Cad(cad::CadView),
    Mesh(mesh::MeshView),
    Doc(doc::DocView),
    Grid(grid::GridView),
    Info(info::InfoView),
}

impl FamilyView {
    pub fn new(format: Format, cfg: &ViewCfg) -> Self {
        match format.family() {
            Family::Scene2D => FamilyView::Cad(cad::CadView::new(cfg)),
            Family::Mesh => FamilyView::Mesh(mesh::MeshView::new(cfg)),
            Family::RichDoc => FamilyView::Doc(doc::DocView::new(cfg)),
            Family::Grid => FamilyView::Grid(grid::GridView::new(cfg)),
            Family::Info => FamilyView::Info(info::InfoView::new(cfg)),
        }
    }

    fn set_config(&mut self, cfg: &ViewCfg) {
        match self {
            FamilyView::Cad(v) => v.set_config(cfg),
            FamilyView::Mesh(v) => v.set_config(cfg),
            FamilyView::Doc(v) => v.set_config(cfg),
            FamilyView::Grid(v) => v.set_config(cfg),
            FamilyView::Info(v) => v.set_config(cfg),
        }
    }

    fn command(&mut self, a: &Action, model: Option<&ViewModel>) -> Outcome {
        match (self, model) {
            (FamilyView::Cad(v), Some(ViewModel::Scene2D(m))) => v.command(a, Some(m)),
            (FamilyView::Cad(v), _) => v.command(a, None),
            (FamilyView::Mesh(v), Some(ViewModel::Mesh(m))) => v.command(a, Some(m)),
            (FamilyView::Mesh(v), _) => v.command(a, None),
            (FamilyView::Doc(v), Some(ViewModel::RichDoc(m))) => v.command(a, Some(m)),
            (FamilyView::Doc(v), _) => v.command(a, None),
            (FamilyView::Grid(v), Some(ViewModel::Grid(m))) => v.command(a, Some(m)),
            (FamilyView::Grid(v), _) => v.command(a, None),
            (FamilyView::Info(v), Some(ViewModel::Info(m))) => v.command(a, Some(m)),
            (FamilyView::Info(v), _) => v.command(a, None),
        }
    }

    fn close_bars(&mut self) -> bool {
        match self {
            FamilyView::Cad(v) => v.close_bars(),
            FamilyView::Mesh(v) => v.close_bars(),
            FamilyView::Doc(v) => v.close_bars(),
            FamilyView::Grid(v) => v.close_bars(),
            FamilyView::Info(v) => v.close_bars(),
        }
    }

    /// A text field of the view (find, go to cell) has the keyboard.
    pub fn field_focus(&self) -> bool {
        match self {
            FamilyView::Cad(v) => v.field_focus,
            FamilyView::Mesh(v) => v.field_focus,
            FamilyView::Doc(v) => v.field_focus,
            FamilyView::Grid(v) => v.field_focus,
            FamilyView::Info(v) => v.field_focus,
        }
    }

    fn devscript(&mut self, cmd: &str, val: &str) -> bool {
        match self {
            FamilyView::Cad(v) => v.devscript(cmd, val),
            FamilyView::Mesh(v) => v.devscript(cmd, val),
            FamilyView::Doc(v) => v.devscript(cmd, val),
            FamilyView::Grid(v) => v.devscript(cmd, val),
            FamilyView::Info(v) => v.devscript(cmd, val),
        }
    }
}

/// One viewer tab.
pub struct ViewDoc {
    pub path: PathBuf,
    pub format: Format,
    /// File size when it was opened.
    pub len: u64,
    pub state: ViewState,
    pub view: FamilyView,
    pub cfg: ViewCfg,
    /// The frontend should give the view keyboard focus.
    pub focus_request: bool,
    copy: Option<String>,
    rx: Option<Receiver<Result<ViewModel, LoadError>>>,
    /// Set when the tab closes or reloads: the running parse stops waiting.
    cancel: Arc<AtomicBool>,
    wake: Wake,
}

impl ViewDoc {
    /// Open `path` as `format` and start parsing it on a worker.
    pub fn new(path: PathBuf, format: Format, len: u64, cfg: ViewCfg, wake: Wake) -> Self {
        let view = FamilyView::new(format, &cfg);
        let mut d = ViewDoc {
            path,
            format,
            len,
            state: ViewState::Loading,
            view,
            cfg,
            focus_request: true,
            copy: None,
            rx: None,
            cancel: Arc::new(AtomicBool::new(false)),
            wake,
        };
        d.start();
        d
    }

    fn start(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = bounded(1);
        self.rx = Some(rx);
        self.state = ViewState::Loading;
        let (path, format, caps, cancel, wake) =
            (self.path.clone(), self.format, self.cfg.caps.clone(), self.cancel.clone(), self.wake.clone());
        let spawned = std::thread::Builder::new().name("soyuz-viewer-load".into()).spawn(move || {
            let stale = || cancel.load(Ordering::Relaxed);
            let r = formats::load_guarded(format, OwnedInput::Path(path), &caps, &stale);
            if !stale() {
                let _ = tx.send(r);
                wake();
            }
        });
        if let Err(e) = spawned {
            self.state = ViewState::Failed(LoadError::Io(e.to_string()));
            self.rx = None;
        }
    }

    /// Parse the file again (it changed on disk); the view state stays.
    pub fn reload(&mut self) {
        self.start();
    }

    /// Apply a finished parse. `true` when the state changed (repaint).
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.rx else { return false };
        let Ok(r) = rx.try_recv() else { return false };
        self.rx = None;
        self.state = match r {
            Ok(m) => ViewState::Ready(Arc::new(m)),
            Err(e) => ViewState::Failed(e),
        };
        true
    }

    pub fn set_config(&mut self, cfg: &ViewCfg) {
        if *cfg != self.cfg {
            self.cfg = cfg.clone();
            self.view.set_config(cfg);
        }
    }

    pub fn model(&self) -> Option<&Arc<ViewModel>> {
        match &self.state {
            ViewState::Ready(m) => Some(m),
            _ => None,
        }
    }

    pub fn is_ready(&self) -> bool {
        self.model().is_some()
    }

    pub fn family(&self) -> Family {
        self.format.family()
    }

    /// Run a viewer command ([`Action::is_viewer`]). `false` when the family ignored it.
    pub fn command(&mut self, a: &Action) -> bool {
        let model = self.model().cloned();
        match self.view.command(a, model.as_deref()) {
            Outcome::Ignored => false,
            Outcome::Done => true,
            Outcome::Copy(text) => {
                self.copy = Some(text);
                true
            }
        }
    }

    /// A key the core did not bind (the terminal UI: arrows, Page Up / Down, Home / End,
    /// Enter, Backspace in a bar) for families that navigate with them (the grid).
    /// `false` when unused.
    pub fn key(&mut self, key: soyuz_core::config::KeyName, mods: soyuz_core::config::Mods) -> bool {
        let model = self.model().cloned();
        match (&mut self.view, model.as_deref()) {
            (FamilyView::Grid(g), Some(ViewModel::Grid(m))) => g.key(key, mods, Some(m), 0),
            _ => false,
        }
    }

    /// Text typed while the family's bar has the keyboard (the terminal UI).
    pub fn type_text(&mut self, text: &str) -> bool {
        let model = self.model().cloned();
        match (&mut self.view, model.as_deref()) {
            (FamilyView::Grid(g), Some(ViewModel::Grid(m))) => g.type_text(Some(m), text),
            _ => false,
        }
    }

    /// An editor command the family reuses (find for documents). `false` when ignored.
    pub fn editor_command(&mut self, a: &Action) -> bool {
        let model = self.model().cloned();
        match (&mut self.view, model.as_deref()) {
            (FamilyView::Doc(v), Some(ViewModel::RichDoc(m))) => v.editor_command(a, Some(m)),
            (FamilyView::Doc(v), _) => v.editor_command(a, None),
            _ => false,
        }
    }

    /// Esc: close the view's open bar (find, go to). `false` when none was open.
    pub fn close_bars(&mut self) -> bool {
        self.view.close_bars()
    }

    /// Text a command asked to copy (taken by the core, which puts it on the clipboard).
    pub fn take_copy(&mut self) -> Option<String> {
        self.copy.take()
    }

    /// `SOYUZ_SCRIPT` `editor:view=<cmd>[=<value>]`: `zoom=in|out`, `fit`, `reset`,
    /// `sidebar`, `wireframe`, `sheet=next|prev`, `source`, `copy`, or a family's own
    /// commands (`<family>=<cmd>`, see each family's `devscript`).
    pub fn devscript(&mut self, arg: &str) {
        let (cmd, val) = arg.split_once('=').unwrap_or((arg, ""));
        let action = match (cmd, val) {
            ("zoom", "out") => Some(Action::ViewerZoomOut),
            ("zoom", _) => Some(Action::ViewerZoomIn),
            ("fit", _) => Some(Action::ViewerFit),
            ("reset", _) => Some(Action::ViewerResetView),
            ("sidebar", _) => Some(Action::ViewerToggleSidebar),
            ("wireframe", _) => Some(Action::ViewerToggleWireframe),
            ("sheet", "prev") => Some(Action::ViewerPrevSheet),
            ("sheet", _) => Some(Action::ViewerNextSheet),
            ("source", _) => Some(Action::ViewerToggleSource),
            ("copy", _) => Some(Action::ViewerCopy),
            _ => None,
        };
        let handled = match action {
            Some(a) => self.command(&a),
            None => {
                let (sub, rest) = val.split_once('=').unwrap_or((val, ""));
                cmd == self.family().id() && self.view.devscript(sub, rest)
            }
        };
        if !handled {
            log::warn!("SOYUZ_SCRIPT editor:view={arg}: not applicable to {}", self.format.id());
        }
    }
}

impl Drop for ViewDoc {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn wait(d: &mut ViewDoc) {
        let t = Instant::now();
        while !d.poll() {
            assert!(t.elapsed() < Duration::from_secs(10), "the parse never finished");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn every_family_opens_answers_commands_and_reloads() {
        let dir = tempfile::tempdir().unwrap();
        for f in [Format::Dxf, Format::Stl, Format::Docx, Format::Csv, Format::Pem] {
            let p = dir.path().join(format!("x.{}", f.id()));
            std::fs::write(&p, b"0\nEOF\n").unwrap();
            let mut d = ViewDoc::new(p, f, 6, ViewCfg::default(), Arc::new(|| {}));
            wait(&mut d);
            // A stub family says "not supported yet"; a finished one rejects the junk
            // calmly (no panic, no timeout).
            match &d.state {
                ViewState::Failed(e) => {
                    assert!(!matches!(e, LoadError::Panicked | LoadError::TimedOut), "{f:?}: {e}");
                    assert!(f.family().ready() || *e == LoadError::Unsupported(f), "{f:?}: {e}");
                }
                ViewState::Ready(m) => assert_eq!(m.format(), f),
                ViewState::Loading => unreachable!(),
            }
            assert!(d.command(&Action::ViewerZoomIn), "{f:?}: zoom works without a model");
            assert!(!d.close_bars());
            d.devscript("fit");
            d.reload();
            wait(&mut d);
            assert_eq!(d.family(), f.family());
        }
    }

    #[test]
    fn config_changes_reach_the_view() {
        let mut d = ViewDoc::new(PathBuf::from("missing.stl"), Format::Stl, 0, ViewCfg::default(), Arc::new(|| {}));
        let mut c = Config::default();
        c.viewers.mesh_view.display = soyuz_core::config::MeshDisplay::Wireframe;
        d.set_config(&ViewCfg::from_config(&c));
        let FamilyView::Mesh(m) = &d.view else { panic!() };
        assert_eq!(m.display, soyuz_core::config::MeshDisplay::Wireframe);
    }
}
