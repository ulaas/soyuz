//! Keys while the sidebar has focus (step T2.6). The core's dispatcher runs first in the
//! sidebar context (global shortcuts keep working), then what it left:
//!
//! | Key | Place rows / headers | Tree rows |
//! |---|---|---|
//! | Up / Down | previous / next row (into and out of the tree) | `models::tree::keyboard` |
//! | Home / End, PageUp / PageDown | first / last row, a page | the tree's (tree-only mode) |
//! | Enter | open the place (`FocusPane` + `Navigate`, the GUI's click); mount / unlock a device; toggle a header | open the folder |
//! | Right / Left | expand / collapse a header; Left on a place goes to its header | expand / collapse, child / parent |
//! | Esc | back to the list (`Action::FocusList`) | the same (the tree's Esc) |
//! | typing | the next place starting with the letter | type-ahead |
//! | Shift+Up / Shift+Down | on a section header: move the section ([`move_section`]) | |
//!
//! Shift+F10 (or the Menu key, or a right click) opens the row's menu ([`menu`], from the
//! core's catalogue `models::context_menu`): a place on disk ([`place_menu`]), a saved
//! connection (open in a new tab, edit, disconnect, copy the address, remove), a smart
//! folder (open, open in a new tab, edit, delete, new), the smart folders header or its
//! "New smart folder" row (new, index settings, rebuild the index), a saved search
//! (run, remove); a mounted volume adds its device entries (unmount, lock, eject:
//! `models::devices::device_menu`), an unmounted / locked device has its own (mount,
//! mount read-only, unlock, lock, hide, copy the device path:
//! `models::devices::candidate_menu`). A click on a volume's eject mark ejects it
//! ([`on_mouse`]).
//!
//! A section header's menu moves the section up, down or to the top, hides it, or shows
//! a hidden one (`models::context_menu::sidebar_section_menu`, the GUI's; the smart
//! folders' header keeps its own entries above). Dragging a header with the mouse onto
//! another section moves it there ([`press_header`], [`drag_mouse`]); a click without
//! a drag folds it, as before. All of them write `[sidebar] sections`.
//!
//! The cursor itself (new compared with the GUI) is a `crate::view::sidebar::SidebarNav`
//! kept in [`State`], which the view reads too. Enter on a place moves the keyboard to the
//! list (the GUI's `FocusPane`); on a tree row it stays in the sidebar, like the GUI's
//! tree.

use crossterm::event::Event;
use soyuz_appcore::cmd::Cmd;
use soyuz_appcore::core::{AppCore, Focus};
use soyuz_appcore::keys::input::InputEvent;
use soyuz_appcore::models::context_menu as catalogue;
use soyuz_appcore::models::devices::{self, DeviceCmd};
use soyuz_appcore::models::remote::RemoteCmd;
use soyuz_appcore::models::smart::SmartCmd;
use soyuz_appcore::models::tree::model::Nav;
use soyuz_appcore::models::tree::{KeyInput, TreeIo};
use soyuz_appcore::services::places::drive_volumes;
use soyuz_core::Location;
use soyuz_core::config::{Action, KeyName, Mods, SidebarMode, SidebarSection};

use super::{TuiFocus, core_input, key_context};
use crate::app::App;
use crate::view::sidebar::{
    Entry, HeaderDrag, Mark, Section, SidebarNav, Target, cursor_index, ejectable, entries, section_of, shown_sections,
    sync_focus,
};
use soyuz_appcore::models::sidebar::{SectionCmd, apply_section_cmd, step_gap};

/// What the sidebar keeps between frames.
#[derive(Debug, Default)]
pub struct State {
    /// The keyboard cursor and scroll position (the view model reads it too).
    pub nav: SidebarNav,
}

pub fn route(app: &mut App, events: &[Event]) {
    let (kctx, text) = key_context(TuiFocus::Sidebar);
    let frame = core_input(app, events, kctx, text);
    for i in frame.live() {
        // A shortcut may have moved the focus (palette, address bar, a prompt).
        if crate::input::focus(&app.core, &app.input) != TuiFocus::Sidebar {
            return;
        }
        match &frame.events[i] {
            InputEvent::Chord(c)
                if c.mods == Mods::SHIFT
                    && matches!(c.key, KeyName::ArrowUp | KeyName::ArrowDown)
                    && move_section(app, c.key == KeyName::ArrowDown) => {}
            InputEvent::Chord(c) if !c.mods.intersects(Mods::CTRL | Mods::ALT | Mods::CMD) => key(app, c.key),
            InputEvent::Text(t) if !frame.command_held => typed(&mut app.core, &mut app.input.sidebar.nav, t),
            _ => {}
        }
    }
}

/// The entry the cursor is on, with the list.
fn current(core: &AppCore, n: &mut SidebarNav) -> (Vec<Entry>, Option<usize>) {
    let list = entries(core);
    sync_focus(core, n, &list);
    let cur = cursor_index(core, &list, n);
    (list, cur)
}

fn key(app: &mut App, k: KeyName) {
    let (core, n) = (&mut app.core, &mut app.input.sidebar.nav);
    let (list, cur) = current(core, n);
    let on = cur.and_then(|c| list.get(c));
    let tree_only = core.config.sidebar.mode == SidebarMode::Tree;
    let page = usize::from(n.rows.max(2) - 1);
    match (k, on) {
        (KeyName::Escape, Some(Entry::Tree(_))) => tree_key(core, n, KeyInput { escape: true, ..KeyInput::default() }),
        (KeyName::Escape, _) => core.cmds.push(Cmd::Action(Action::FocusList)),
        (KeyName::ArrowUp | KeyName::ArrowDown, _) => {
            let down = k == KeyName::ArrowDown;
            if let Some(Entry::Tree(j)) = on {
                let edge = if down { j + 1 >= core.ui.tree.rows().len() } else { *j == 0 };
                if !edge {
                    tree_step(core, n, if down { Nav::Down } else { Nav::Up });
                    return;
                }
            }
            match cur {
                Some(c) => step(core, n, &list, c, down),
                None => first(core, n, &list),
            }
        }
        (KeyName::Home | KeyName::End | KeyName::PageUp | KeyName::PageDown, Some(Entry::Tree(_))) if tree_only => {
            tree_step(
                core,
                n,
                match k {
                    KeyName::Home => Nav::Home,
                    KeyName::End => Nav::End,
                    KeyName::PageUp => Nav::PageUp(page),
                    _ => Nav::PageDown(page),
                },
            );
        }
        (KeyName::Home, _) => first(core, n, &list),
        (KeyName::End, _) => {
            if let Some(t) = list.iter().rposition(Entry::selectable) {
                select(core, n, &list, t);
            }
        }
        (KeyName::PageUp | KeyName::PageDown, _) => {
            let c = cur.unwrap_or(0);
            let t = if k == KeyName::PageUp { c.saturating_sub(page) } else { (c + page).min(list.len() - 1) };
            let near = (t..list.len()).chain((0..t).rev()).find(|&i| list[i].selectable());
            if let Some(t) = near {
                select(core, n, &list, t);
            }
        }
        (KeyName::ArrowLeft, Some(Entry::Tree(_))) => tree_step(core, n, Nav::Left),
        (KeyName::ArrowRight, Some(Entry::Tree(_))) => tree_step(core, n, Nav::Right),
        (KeyName::Enter, Some(Entry::Tree(_))) => tree_key(core, n, KeyInput { enter: true, ..KeyInput::default() }),
        (KeyName::ArrowLeft | KeyName::ArrowRight | KeyName::Enter, Some(Entry::Header { section, open, .. })) => {
            let want = match k {
                KeyName::ArrowLeft => false,
                KeyName::ArrowRight => true,
                _ => !*open,
            };
            section.set_open(core, want);
        }
        (KeyName::ArrowLeft, Some(Entry::Place { .. } | Entry::Device { .. })) => {
            if let Some(h) = cur.and_then(|c| list[..c].iter().rposition(|e| matches!(e, Entry::Header { .. }))) {
                select(core, n, &list, h);
            }
        }
        (KeyName::Enter, Some(Entry::Place { target, .. })) => activate(core, target.clone()),
        (KeyName::Enter, Some(Entry::Device { cand, .. })) => activate_device(core, *cand),
        _ => {}
    }
}

/// Shift+Up / Shift+Down on a listed section's header: move the section one place among
/// the sections shown; the cursor follows its header. Returns `false` off a header (the
/// key then moves the cursor like Up / Down).
fn move_section(app: &mut App, down: bool) -> bool {
    let (core, n) = (&mut app.core, &mut app.input.sidebar.nav);
    let (list, cur) = current(core, n);
    let Some(Entry::Header { section: Section::Of(sec), .. }) = cur.and_then(|c| list.get(c)) else { return false };
    let sections = core.config.sidebar.sections.clone();
    if !sections.contains(sec) {
        return false;
    }
    let shown = shown_sections(core, &list);
    if let Some(to) = step_gap(&sections, &shown, *sec, down) {
        push_move(core, n, *sec, to);
    }
    true
}

/// Queue moving `sec` to gap `to` of `[sidebar] sections`; the cursor follows its header.
fn push_move(core: &mut AppCore, n: &mut SidebarNav, sec: SidebarSection, to: usize) {
    let cmd = SectionCmd::MoveTo { section: sec, to };
    let Some(want) = apply_section_cmd(&core.config.sidebar.sections, cmd) else { return };
    n.follow = want.iter().position(|s| *s == sec).map(|at| (sec, at));
    core.cmds.push(Cmd::SidebarSection(cmd));
}

/// Move the cursor to the next selectable entry above / below `c`.
fn step(core: &mut AppCore, n: &mut SidebarNav, list: &[Entry], c: usize, down: bool) {
    let next = if down {
        (c + 1..list.len()).find(|&i| list[i].selectable())
    } else {
        (0..c).rev().find(|&i| list[i].selectable())
    };
    if let Some(t) = next {
        select(core, n, list, t);
    }
}

fn first(core: &mut AppCore, n: &mut SidebarNav, list: &[Entry]) {
    if let Some(t) = list.iter().position(Entry::selectable) {
        select(core, n, list, t);
    }
}

/// Put the cursor on entry `t`. Entering the tree selects its row without opening it.
fn select(core: &mut AppCore, n: &mut SidebarNav, list: &[Entry], t: usize) {
    match list.get(t) {
        Some(Entry::Tree(j)) => {
            let Some(key) = core.ui.tree.rows().get(*j).map(|r| r.key.clone()) else { return };
            core.ui.tree.selected = Some(key);
            n.on_tree = true;
        }
        Some(_) => {
            n.on_tree = false;
            n.line = t;
        }
        None => {}
    }
}

/// Do what a place row stands for (the GUI's click).
pub fn activate(core: &mut AppCore, target: Target) {
    let pane = core.ws.pane().id;
    match target {
        Target::Go(location) => {
            core.cmds.push(Cmd::FocusPane(pane));
            core.cmds.push(Cmd::Navigate { pane, location, select: None });
        }
        Target::Smart(index) => core.cmds.push(Cmd::Smart(SmartCmd::Open { index, new_tab: false })),
        Target::Search(i) => core.cmds.push(Cmd::RunSavedSearch(i)),
        Target::Remote { uri, .. } => {
            core.cmds.push(Cmd::FocusPane(pane));
            core.cmds.push(Cmd::Navigate { pane, location: Location::Remote(uri), select: None });
        }
        Target::Connect => core.cmds.push(Cmd::Remote(RemoteCmd::ConnectDialog { uri: None, edit: None, note: None })),
        Target::NewSmart => core.cmds.push(Cmd::Smart(SmartCmd::Edit(None))),
        Target::IndexSettings => core.cmds.push(Cmd::Smart(SmartCmd::OpenSettings)),
    }
}

/// Mount an unmounted device or ask for a locked one's passphrase (the GUI's click on a
/// device row); nothing while an operation runs on it or for unsupported filesystems.
pub fn activate_device(core: &mut AppCore, cand: usize) {
    use soyuz_fs::udisks::CandidateState as S;
    let Some(c) = core.ui.sidebar.devices.list().get(cand).cloned() else { return };
    if devices::busy().contains_key(&c.dev.object) {
        return;
    }
    let name = devices::candidate_name(&c);
    match c.state {
        S::Unmounted => core.cmds.push(Cmd::Device(DeviceCmd::Mount { dev: Box::new(c.dev), name, read_only: false })),
        S::Locked => {
            core.cmds.push(Cmd::Device(DeviceCmd::Unlock { object: c.dev.object.clone(), name, kind: c.dev.fs_type }))
        }
        S::Unsupported => {}
    }
}

/// The menu of sidebar entry `i` (see the module docs; empty for rows without one).
pub fn menu(core: &AppCore, i: usize) -> Vec<catalogue::Entry> {
    use soyuz_appcore::services::remote as svc;
    let list = entries(core);
    match list.get(i) {
        Some(Entry::Place { target: Target::Go(Location::Dir(path)), mark, label, .. }) => {
            let removable = core.ui.sidebar.favorites.iter().any(|f| &f.path == path);
            let system = !removable
                && soyuz_appcore::models::system_folders::shown(&core.config.sidebar, &core.ui.sidebar.favorites)
                    .iter()
                    .any(|f| &f.path == path);
            let mut out =
                if system { catalogue::system_folder_menu(path) } else { catalogue::place_menu(path, removable) };
            // A mounted volume: its device's entries (unmount, lock, eject).
            let all = devices::block_devices();
            if *mark == Mark::Volume
                && !all.is_empty()
                && let Some(dev) = devices::device_at(&all, path)
            {
                out.push(catalogue::Entry::Separator);
                out.extend(devices::device_menu(&dev, &all, label));
            }
            out
        }
        Some(Entry::Device { cand, label, busy, .. }) => match core.ui.sidebar.devices.list().get(*cand) {
            Some(c) => devices::candidate_menu(c, label, !*busy),
            None => Vec::new(),
        },
        Some(Entry::Place { target: Target::Remote { id, .. }, .. }) => {
            let Some(conn) = svc::connections().into_iter().find(|c| &c.id == id) else { return Vec::new() };
            let Some(uri) = conn.parsed() else { return Vec::new() };
            let state = svc::conn_state(&uri);
            catalogue::remote_connection(&conn, &uri, &state, svc::is_saved(id))
        }
        Some(Entry::Place { target: Target::Smart(i), .. }) => catalogue::smart_folder(*i),
        Some(Entry::Place { target: Target::NewSmart, .. }) => {
            catalogue::smart_section(soyuz_appcore::models::smart::index_failed())
        }
        Some(Entry::Header { section: Section::Of(sec), .. }) => {
            let shown = shown_sections(core, &list);
            let mut out = catalogue::sidebar_section_menu(&core.config.sidebar.sections, &shown, *sec);
            if *sec == SidebarSection::Smart {
                let mut smart = catalogue::smart_section(soyuz_appcore::models::smart::index_failed());
                if !out.is_empty() {
                    smart.push(catalogue::Entry::Separator);
                }
                smart.append(&mut out);
                out = smart;
            }
            out
        }
        Some(Entry::Place { target: Target::Search(i), .. }) => {
            catalogue::saved_search(*i, core.ui.search.config_count())
        }
        _ => Vec::new(),
    }
}

/// A click on entry `index` (`HitTarget::SidebarRow`, for the mouse handler): the
/// keyboard moves to the sidebar with the cursor there; a header toggles, a place opens,
/// a tree row opens its folder (like the GUI's click).
pub fn click(app: &mut App, index: usize) {
    let (core, n) = (&mut app.core, &mut app.input.sidebar.nav);
    let list = entries(core);
    let Some(e) = list.get(index) else { return };
    core.ui.focus = Focus::Sidebar;
    sync_focus(core, n, &list);
    select(core, n, &list, index);
    match e {
        Entry::Header { section, open, .. } => section.set_open(core, !*open),
        Entry::Place { target, .. } => activate(core, target.clone()),
        Entry::Device { cand, .. } => activate_device(core, *cand),
        Entry::Tree(j) => {
            let pane = core.ws.pane().id;
            if let Some(key) = core.ui.tree.rows().get(*j).map(|r| r.key.clone()) {
                core.ui.tree.open_row(key, pane, &mut core.cmds);
            }
        }
        Entry::Message(_) => {}
    }
}

/// A left press on entry `index`: on a listed section's header it puts the cursor there
/// and holds the header for a drag ([`drag_mouse`]; the release folds it when the
/// pointer stayed on it). Returns `false` elsewhere ([`click`] then runs).
pub fn press_header(app: &mut App, index: usize) -> bool {
    let (core, n) = (&mut app.core, &mut app.input.sidebar.nav);
    let list = entries(core);
    let Some(Entry::Header { section: Section::Of(sec), .. }) = list.get(index) else { return false };
    if !core.config.sidebar.sections.contains(sec) {
        return false;
    }
    core.ui.focus = Focus::Sidebar;
    sync_focus(core, n, &list);
    select(core, n, &list, index);
    n.drag = Some(HeaderDrag { section: *sec, index, moved: false, target: None });
    true
}

/// Mouse events while a section header is held ([`press_header`]); returns whether it
/// took `m`. A drag marks the listed section under the pointer; the release moves the
/// held section to its place (after it when dragging down, before it when up), or folds
/// the header when the pointer never left it. Any other button ends the drag.
pub fn drag_mouse(app: &mut App, m: &crossterm::event::MouseEvent) -> bool {
    use crossterm::event::{MouseButton, MouseEventKind};
    let Some(mut d) = app.input.sidebar.nav.drag else { return false };
    let row = match crate::input::mouse::hit(&app.hits, m.column, m.row) {
        Some((_, crate::layout::HitTarget::SidebarRow(j))) => Some(j),
        _ => None,
    };
    let core = &mut app.core;
    let n = &mut app.input.sidebar.nav;
    match m.kind {
        MouseEventKind::Drag(MouseButton::Left) => {
            let list = entries(core);
            if row != Some(d.index) {
                d.moved = true;
            }
            d.target = row.and_then(|j| match section_of(&list, j) {
                Some(Section::Of(s)) if s != d.section && core.config.sidebar.sections.contains(&s) => Some(s),
                _ => None,
            });
            n.drag = Some(d);
        }
        MouseEventKind::Up(MouseButton::Left) => {
            n.drag = None;
            if !d.moved {
                if let Some(Entry::Header { section, open, .. }) = entries(core).get(d.index) {
                    section.set_open(core, !*open);
                }
            } else if let Some(t) = d.target {
                let list = &core.config.sidebar.sections;
                let (Some(from), Some(at)) =
                    (list.iter().position(|s| *s == d.section), list.iter().position(|s| *s == t))
                else {
                    return true;
                };
                push_move(core, n, d.section, if at > from { at + 1 } else { at });
            }
        }
        // Moves without a button, wheel: keep holding.
        MouseEventKind::Moved | MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {}
        _ => {
            n.drag = None;
            return false;
        }
    }
    true
}

/// A middle click on entry `index` (`HitTarget::SidebarRow`): open a place on disk or on a
/// connection, a smart folder or a tree folder in a new tab in the background, like the
/// GUI's sidebar; the focus and the cursor stay where they are. Other rows ignore it.
pub fn middle_click(app: &mut App, index: usize) {
    let core = &mut app.core;
    let list = entries(core);
    let location = match list.get(index) {
        Some(Entry::Place { target: Target::Go(location), .. }) => location.clone(),
        Some(Entry::Place { target: Target::Remote { uri, .. }, .. }) => Location::Remote(uri.clone()),
        Some(Entry::Place { target: Target::Smart(index), .. }) => {
            core.cmds.push(Cmd::Smart(SmartCmd::Open { index: *index, new_tab: true }));
            return;
        }
        Some(Entry::Tree(j)) => match core.ui.tree.rows().get(*j) {
            Some(r) => Location::Dir(r.key.path.clone()),
            None => return,
        },
        _ => return,
    };
    core.cmds.push(Cmd::OpenInNewTab { location, activate: false });
}

fn tree_step(core: &mut AppCore, n: &mut SidebarNav, step: Nav) {
    tree_key(core, n, KeyInput { steps: vec![step], ..KeyInput::default() });
}

/// One key for the folder tree (`models::tree::keyboard`).
fn tree_key(core: &mut AppCore, n: &mut SidebarNav, k: KeyInput) {
    let current = core.ws.pane().location.clone();
    let pane = core.ws.pane().id;
    let vols = drive_volumes(&core.ui.volumes, &core.ui.cloud);
    let mut io = TreeIo { volumes: &vols, current: &current, pane, cmds: &mut core.cmds };
    soyuz_appcore::models::tree::keyboard(&mut core.ui.tree, k, &mut io);
    n.on_tree = true;
}

/// Typed text: type-ahead in the tree; on places, the next place whose name starts
/// with it (wrapping).
fn typed(core: &mut AppCore, n: &mut SidebarNav, t: &str) {
    let (list, cur) = current(core, n);
    if let Some(Entry::Tree(_)) = cur.and_then(|c| list.get(c)) {
        tree_key(core, n, KeyInput { typed: t.to_string(), ..KeyInput::default() });
        return;
    }
    let needle = soyuz_core::fold_for_match(t.trim());
    if needle.is_empty() || list.is_empty() {
        return;
    }
    let start = cur.map_or(0, |c| c + 1);
    let hit = (start..list.len()).chain(0..start).find(|&i| match &list[i] {
        Entry::Place { label, .. } | Entry::Device { label, .. } => {
            soyuz_core::fold_for_match(label).starts_with(&needle)
        }
        _ => false,
    });
    if let Some(i) = hit {
        select(core, n, &list, i);
    }
}

/// A mouse event over one of the sidebar's Phase T7 targets (`HitTarget::SidebarEject`,
/// from `crate::input::mouse`); returns whether it was taken. A left press on a volume's
/// eject mark ejects its drive (`DeviceCmd::Eject`: unmount, lock, eject or power off).
pub fn on_mouse(app: &mut App, target: crate::layout::HitTarget, ev: &crossterm::event::MouseEvent) -> bool {
    use crossterm::event::{MouseButton, MouseEventKind};
    let crate::layout::HitTarget::SidebarEject(i) = target else { return false };
    if ev.kind != MouseEventKind::Down(MouseButton::Left) {
        return true;
    }
    let core = &mut app.core;
    if let Some(Entry::Place { target: Target::Go(Location::Dir(path)), mark: Mark::Volume, .. }) = entries(core).get(i)
        && let Some(dev) = ejectable(&devices::block_devices(), path)
    {
        core.cmds.push(Cmd::Device(DeviceCmd::Eject { dev: Box::new(dev) }));
    }
    true
}
