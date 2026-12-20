//! Operations that combine state and services: navigation, listing lifecycle, message
//! handling, opening entries, tabs/panes management and [`Cmd`] application.

pub mod fileops;
#[cfg(test)]
mod refresh_tests;
pub mod window;

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use soyuz_core::config::{Action, OpenFoldersIn, TypeAhead};
use soyuz_core::{Location, OpControl};
use soyuz_fs::WatchKind;

use crate::cmd::Cmd;
use crate::core::{AppCore, Focus};
use crate::host::Host;
use crate::models::toasts::Toast;
use crate::services::mailbox::UiMsg;
use crate::services::{AuxState, Services};
use crate::state::history::HistoryEntry;
use crate::state::pane::{ListingStatus, Pane, PaneId};
use crate::state::session::{FavoriteEntry, PaneSession, TabSession};
use crate::state::workspace::{ClosedTab, Tab, Workspace};

/// Options for [`navigate`].
#[derive(Clone, Debug, Default)]
pub struct NavOpts {
    /// Record the current place in the back history.
    pub push_history: bool,
    /// Put the cursor on this name once listed ("go up selects the folder you came from").
    pub select: Option<String>,
    /// Restore cursor/scroll from a history entry.
    pub restore: Option<HistoryEntry>,
    /// Apply synchronized navigation to the other pane.
    pub sync: bool,
    /// Back / forward / history-graph jump: revisit the existing node of the tab's
    /// "where was I" graph instead of starting a branch.
    pub revisit: bool,
    /// Typed by hand: a path that does not exist keeps the error page.
    pub typed: bool,
}

impl NavOpts {
    pub fn user() -> Self {
        NavOpts { push_history: true, sync: true, ..Default::default() }
    }
}

/// (Re)start the listing of a pane. `soft` keeps the current contents until the new
/// listing is complete (refresh / watcher rescan).
pub fn start_listing(pane: &mut Pane, services: &mut Services, soft: bool) {
    if let Some(c) = pane.ctl.take() {
        c.cancel();
    }
    pane.generation += 1;
    match pane.location.clone() {
        Location::Dir(path) => {
            let soft = soft && matches!(pane.status, ListingStatus::Ready);
            if soft {
                pane.refreshing = true;
            } else {
                pane.clear_listing();
                pane.status = ListingStatus::Loading { since: Instant::now() };
                services.watcher.watch(pane.id, &path);
            }
            if let Some(media_only) = pane.subtree {
                // The gallery: the files of every subfolder too.
                crate::services::search::attach_subtree(pane, &path, media_only, soft);
            } else {
                let ctl = OpControl::new();
                pane.ctl = Some(ctl.clone());
                services.lister.list(pane.id, pane.generation, &path, ctl, soft);
            }
        }
        Location::Remote(uri) => {
            // Listed on the lister pool through `services::remote` (cached; a soft
            // relist = Refresh bypasses the cache). No watcher: `[remote] poll_secs`.
            let ctl = OpControl::new();
            pane.ctl = Some(ctl.clone());
            let soft = soft && matches!(pane.status, ListingStatus::Ready);
            if soft {
                pane.refreshing = true;
            } else {
                pane.clear_listing();
                pane.status = ListingStatus::Loading { since: Instant::now() };
            }
            services.watcher.unwatch(pane.id);
            services.lister.list(pane.id, pane.generation, Path::new(&uri), ctl, soft);
        }
        Location::Archive { archive, inner } => {
            pane.clear_listing();
            pane.status = ListingStatus::Loading { since: Instant::now() };
            services.watcher.unwatch(pane.id);
            crate::services::archive::list(pane.id, pane.generation, &archive, &inner, services.mailbox.postman());
        }
        Location::Search(id) => {
            pane.clear_listing();
            services.watcher.unwatch(pane.id);
            crate::services::search::attach(pane, id);
        }
        Location::Recent => {
            pane.clear_listing();
            services.watcher.unwatch(pane.id);
            crate::services::recent::attach(pane, services.mailbox.postman());
        }
        Location::Tags(tag) => {
            pane.clear_listing();
            services.watcher.unwatch(pane.id);
            crate::services::tags::attach(pane, &tag, services.mailbox.postman());
        }
        Location::Timeline => {
            pane.clear_listing();
            services.watcher.unwatch(pane.id);
            crate::services::timeline::attach(pane, services.mailbox.postman());
        }
        _ => {
            pane.clear_listing();
            pane.status = ListingStatus::Virtual;
            services.watcher.unwatch(pane.id);
        }
    }
}

/// Does `pane` list its folder with the files of all subfolders? The gallery view of a
/// local folder with `[general] gallery_subfolders`: `Some(media only)`
/// (`[general] gallery_media_only`). Hidden items are never listed there.
pub(crate) fn subtree_wanted(config: &soyuz_core::config::Config, pane: &Pane) -> Option<bool> {
    (config.general.gallery_subfolders
        && pane.view.mode == soyuz_core::ViewMode::Gallery
        && matches!(pane.location, Location::Dir(_)))
    .then_some(config.general.gallery_media_only)
}

/// Keep every folder pane's listing in step with its view (every frame, all windows): a
/// pane that entered or left the gallery, or whose gallery switched between media only
/// and every file, is listed again, and so is a subfolder listing that a change or a
/// finished job asked to repeat while it was running.
pub fn sync_subtree_listings(app: &mut AppCore) {
    let AppCore { ws, workspaces, services, config, .. } = app;
    let all = std::iter::once(&mut *ws).chain(workspaces.windows.iter_mut().map(|w| &mut w.ws));
    for pane in all.flat_map(|ws| ws.tabs.iter_mut()).flat_map(|t| t.panes.iter_mut()) {
        let want = subtree_wanted(config, pane);
        if pane.subtree != want {
            pane.subtree = want;
            // A pane not shown yet lists itself on first show. The others keep what they
            // show, cursor and selection included, until the new listing is complete.
            if pane.generation > 0 {
                start_listing(pane, services, true);
            }
        } else if want.is_some() && pane.relist_pending && !pane.is_loading() && !pane.refreshing {
            pane.relist_pending = false;
            start_listing(pane, services, true);
        }
    }
}

/// Start a pane's first listing lazily (restored background tabs list on first show).
pub fn ensure_started(pane: &mut Pane, services: &mut Services) {
    if pane.generation == 0 {
        start_listing(pane, services, false);
    }
}

/// Stop background work for a pane that is going away.
pub fn dispose_pane(pane: &mut Pane, services: &mut Services) {
    if let Some(c) = pane.ctl.take() {
        c.cancel();
    }
    services.watcher.unwatch(pane.id);
}

pub fn navigate(app: &mut AppCore, id: PaneId, loc: Location, opts: NavOpts) {
    let loc = match crate::services::remote::normalize(loc) {
        Ok(l) => l,
        Err(e) => {
            app.ui.toasts.push(Toast::error(tr!("ops-bad-address")).body(e));
            return;
        }
    };
    let view = app.view_for(&loc);
    let Some((ti, pi)) = app.ws.locate(id) else { return };
    let old = app.ws.tabs[ti].panes[pi].location.clone();
    {
        // "Where was I": record the move in the tab's history graph.
        use crate::state::workspace_visits::VisitKind;
        let now = crate::services::recent::unix_now();
        let visits = &mut app.ws.tabs[ti].visits;
        visits.set_limit(app.config.workspace.history_graph_limit);
        if visits.cursor(id).is_none() {
            visits.visit(id, &old, now, VisitKind::New);
        }
        let kind = if opts.revisit || opts.restore.is_some() { VisitKind::Revisit } else { VisitKind::New };
        visits.visit(id, &loc, now, kind);
    }
    {
        let pane = &mut app.ws.tabs[ti].panes[pi];
        if opts.push_history {
            let here = pane.here();
            pane.history.push(here, &loc);
        }
        pane.location = loc.clone();
        pane.typed_location = opts.typed;
        pane.view = view;
        pane.subtree = subtree_wanted(&app.config, pane);
        pane.pending_selection.clear();
        pane.collapsed_groups.clear();
        pane.pending_cursor = opts.select.clone().or_else(|| opts.restore.as_ref().and_then(|r| r.cursor.clone()));
        pane.restore_scroll = Some(opts.restore.as_ref().map_or(0.0, |r| r.scroll));
        start_listing(pane, &mut app.services, false);
    }
    app.ui.address.editing = false;
    if let Location::Dir(d) = &loc {
        crate::services::recent::visit_folder(d);
    }
    if matches!(loc, Location::Computer) {
        app.services.places.refresh();
    }
    if opts.sync && app.ws.tabs[ti].sync_nav && app.ws.tabs[ti].shown() > 1 {
        sync_others(app, ti, pi, &old, &loc);
    }
}

/// Synchronized browsing: the other visible panes follow the same relative move (into a
/// child, up, over to a sibling…) where the resulting folder exists (probed off the UI
/// thread). `[workspace] sync_relative = false` follows single child / parent steps only.
fn sync_others(app: &mut AppCore, ti: usize, pi: usize, old: &Location, new: &Location) {
    use crate::state::workspace_sync::{SyncMove, sync_target};
    let (Location::Dir(o), Location::Dir(n)) = (old, new) else { return };
    let relative = app.config.workspace.sync_relative;
    let tab = &app.ws.tabs[ti];
    let followers: Vec<(PaneId, std::path::PathBuf)> = tab
        .panes
        .iter()
        .take(tab.shown())
        .enumerate()
        .filter(|(i, _)| *i != pi)
        .filter_map(|(_, p)| p.location.as_fs_path().map(|d| (p.id, d.to_path_buf())))
        .collect();
    for (id, dir) in followers {
        match sync_target(o, n, &dir, relative) {
            Some(SyncMove::Up { target, select }) => {
                navigate(app, id, Location::Dir(target), NavOpts { push_history: true, select, ..Default::default() });
            }
            Some(SyncMove::Probe(p)) => {
                let generation = app.ws.find_pane(id).map_or(0, |pane| pane.generation);
                app.services.lister.probe(id, generation, &p);
            }
            None => {}
        }
    }
}

pub fn go_up(app: &mut AppCore, id: PaneId) {
    let Some(pane) = app.ws.find_pane(id) else { return };
    let Some(parent) = pane.location.parent() else { return };
    let select = match &pane.location {
        Location::Dir(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()),
        Location::Archive { archive, inner } if inner.is_empty() => {
            archive.file_name().map(|n| n.to_string_lossy().into_owned())
        }
        Location::Archive { inner, .. } => inner.rsplit('/').next().map(str::to_string),
        Location::Remote(u) => soyuz_vfs::RemoteUri::parse(u).ok().and_then(|u| u.file_name().map(str::to_string)),
        _ => None,
    };
    navigate(app, id, parent, NavOpts { push_history: true, select, sync: true, ..Default::default() });
}

pub fn history_jump(app: &mut AppCore, id: PaneId, back: bool, n: usize) {
    let Some(pane) = app.ws.find_pane_mut(id) else { return };
    let here = pane.here();
    let entry = if back { pane.history.back_n(n, here) } else { pane.history.forward_n(n, here) };
    if let Some(e) = entry {
        let loc = e.location.clone();
        navigate(app, id, loc, NavOpts { restore: Some(e), ..Default::default() });
    }
}

/// Activate an entry: enter folders (respecting `open_folders_in`), launch files.
pub fn open_entry(app: &mut AppCore, id: PaneId, key: &str) {
    let Some(pane) = app.ws.find_pane(id) else { return };
    let Some(e) = pane.entry(key) else { return };
    let path = e.path.clone();
    let is_dir = e.is_dir_like();
    // Archives open as folders; entries inside archives navigate / extract-and-open.
    if crate::models::archive::open_entry(app, id, &path, is_dir) {
        return;
    }
    // Remote folders navigate; remote files are downloaded to the temp cache and opened.
    if crate::models::remote::open_entry(app, id, &path, is_dir) {
        return;
    }
    if is_dir {
        let loc = Location::Dir(path);
        if app.config.general.open_folders_in == OpenFoldersIn::NewTab {
            open_in_new_tab(app, loc, true);
        } else {
            navigate(app, id, loc, NavOpts::user());
        }
        return;
    }
    // `[open] pdf_in_viewer` / `viewers_on_enter`: PDFs and the viewers' formats open in
    // Soyuz's viewers.
    if crate::editors::open_in_viewer(app, &path) {
        return;
    }
    launch(app, &path);
}

/// Launch a file with its default application (`[open] default_apps`, else the system's)
/// on a short-lived thread (association lookup and process spawn never block the UI).
pub fn launch(app: &mut AppCore, path: &Path) {
    crate::services::recent::opened_file(path);
    let postman = app.services.mailbox.postman();
    let rule = default_app(&app.config, path);
    let choose = app.config.open.choose_when_unknown;
    let run = app.config.open.run_binaries;
    let opts = open_options(&app.config);
    let path = path.to_path_buf();
    let spawned = std::thread::Builder::new().name("soyuz-launch".into()).spawn(move || {
        if let Ok(Some(target)) = soyuz_fs::launch::shortcut_target(&path)
            && target.is_dir()
        {
            postman.send(UiMsg::OpenDir(target));
            return;
        }
        let opened = if run && soyuz_fs::launch::is_runnable_binary(&path) {
            soyuz_fs::launch::run_binary(&path)
        } else {
            open_file(&path, rule.as_ref(), &opts)
        };
        match opened {
            Ok(()) => {}
            // An unrecognized type (or one without an extension): let the user pick.
            Err(e) if choose && e.kind == soyuz_core::FsErrorKind::NoApplication => {
                postman.send(UiMsg::ChooseApp(path));
            }
            Err(e) => {
                let title = tr!("ops-open-failed", name = soyuz_core::entry::display_name(&path));
                postman.send(UiMsg::Notice(Toast::error(title).body(e.to_string())));
            }
        }
    });
    if let Err(e) = spawned {
        app.ui.toasts.push(Toast::error(tr!("ops-launcher-failed")).body(e.to_string()));
    }
}

/// The `[open] default_apps` application for `path`, if a rule names its extension.
pub fn default_app(cfg: &soyuz_core::config::Config, path: &Path) -> Option<soyuz_fs::AppInfo> {
    let name = path.file_name()?.to_str()?;
    cfg.open.app_for(name).map(crate::models::requests::open_with::rule_app)
}

/// How the system's default application is used (`[open] store_apps_via_explorer`,
/// `elevate_when_required`).
pub fn open_options(cfg: &soyuz_core::config::Config) -> soyuz_fs::launch::OpenOptions {
    soyuz_fs::launch::OpenOptions {
        store_apps_via_explorer: cfg.open.store_apps_via_explorer,
        elevate_when_required: cfg.open.elevate_when_required,
    }
}

/// Open a file with `rule` (from [`default_app`]), else the system's default application.
/// Blocks (call it off the UI thread).
pub fn open_file(
    path: &Path,
    rule: Option<&soyuz_fs::AppInfo>,
    opts: &soyuz_fs::launch::OpenOptions,
) -> soyuz_core::FsResult<()> {
    match rule {
        Some(app) => soyuz_fs::launch::open_with(path, app),
        None => soyuz_fs::launch::open_default_with(path, opts),
    }
}

/// Run a process launch (`open_with`, reveal, external terminal) on a short-lived
/// thread: resolving and spawning can block for seconds (cold disk, network paths,
/// slow association lookups). A failure comes back as an error toast titled `title`.
pub(crate) fn spawn_launch(app: &mut AppCore, title: String, f: impl FnOnce() -> Result<(), String> + Send + 'static) {
    let postman = app.services.mailbox.postman();
    let spawned = std::thread::Builder::new().name("soyuz-launch".into()).spawn(move || {
        if let Err(e) = f() {
            postman.send(UiMsg::Notice(Toast::error(title).body(e)));
        }
    });
    if let Err(e) = spawned {
        app.ui.toasts.push(Toast::error(tr!("ops-launcher-failed")).body(e.to_string()));
    }
}

/// Open the selection (Enter): one entry is activated; several files are all launched
/// and several folders open in background tabs.
pub fn open_selection(app: &mut AppCore) {
    let id = app.ws.pane().id;
    let pane = app.ws.pane();
    let sel: Vec<(String, bool, std::path::PathBuf)> =
        pane.selected_entries().iter().map(|e| (e.name.clone(), e.is_dir_like(), e.path.clone())).collect();
    match sel.len() {
        0 => {}
        1 => open_entry(app, id, &sel[0].0),
        _ => {
            let mut files = 0;
            for (_, is_dir, path) in sel {
                if is_dir {
                    open_in_new_tab(app, Location::Dir(path), false);
                } else if files < 32 {
                    files += 1;
                    if !crate::editors::open_in_viewer(app, &path) {
                        launch(app, &path);
                    }
                }
            }
        }
    }
}

pub fn open_in_new_tab(app: &mut AppCore, loc: Location, activate: bool) {
    let loc = crate::services::remote::normalize(loc.clone()).unwrap_or(loc);
    let mut pane = Pane::new(loc.clone(), app.view_for(&loc));
    start_listing(&mut pane, &mut app.services, false);
    let idx = app.ws.insertion_index();
    // A tab opened next to a grouped tab joins its group.
    let group = app.ws.insertion_group();
    let mut tab = Tab::new(pane);
    let id = tab.id;
    tab.group = group;
    app.ws.tabs.insert(idx, tab);
    if activate {
        app.ws.active = idx;
    } else if idx <= app.ws.active {
        app.ws.active += 1;
    }
    if group.is_some() {
        let active = app.ws.tabs.get(app.ws.active).map(|t| t.id);
        app.ws.normalize_groups();
        let want = if activate { Some(id) } else { active };
        app.ws.active = want.and_then(|i| app.ws.tab_index(i)).unwrap_or(app.ws.active);
    }
}

/// Make sure the active tab shows two panes; returns the other pane's id.
pub fn ensure_dual(app: &mut AppCore) -> PaneId {
    let loc = app.ws.pane().location.clone();
    let view = app.view_for(&loc);
    let tab = app.ws.tab_mut();
    if tab.panes.len() < 2 {
        let mut p = Pane::new(loc, view);
        start_listing(&mut p, &mut app.services, false);
        tab.panes.push(p);
    }
    tab.dual = true;
    let other = 1 - tab.focused.min(1);
    ensure_started(&mut tab.panes[other], &mut app.services);
    tab.panes[other].id
}

pub fn open_in_other_pane(app: &mut AppCore, loc: Location) {
    let other = ensure_dual(app);
    navigate(app, other, loc, NavOpts { push_history: true, ..Default::default() });
}

pub fn focus_pane(app: &mut AppCore, id: PaneId) {
    if let Some((ti, pi)) = app.ws.locate(id) {
        app.ws.active = ti;
        app.ws.tabs[ti].focused = pi;
        app.ui.focus = Focus::List;
    }
}

pub fn tab_session(t: &Tab) -> TabSession {
    TabSession {
        pinned: t.pinned,
        dual: t.dual,
        orientation: t.orientation,
        split: t.split,
        focused: t.focused,
        sync_nav: t.sync_nav,
        quad: t.quad,
        split2: t.split2,
        group: None,
        panes: t
            .panes
            .iter()
            .map(|p| PaneSession {
                location: p.location.display(),
                cursor: p.cursor.as_deref().map(str::to_string),
                selection: Vec::new(),
                scroll: p.scroll_y,
                view: None,
            })
            .collect(),
    }
}

pub fn close_tab(app: &mut AppCore, index: usize) {
    if app.ws.tabs.len() <= 1 || index >= app.ws.tabs.len() {
        return;
    }
    let mut tab = app.ws.tabs.remove(index);
    app.ws.closed.push(ClosedTab { index, session: tab_session(&tab) });
    if app.ws.closed.len() > Workspace::MAX_CLOSED {
        app.ws.closed.remove(0);
    }
    for p in &mut tab.panes {
        dispose_pane(p, &mut app.services);
    }
    app.ui.terminal.drop_tab(tab.id.0);
    if app.ws.active > index || app.ws.active >= app.ws.tabs.len() {
        app.ws.active = app.ws.active.saturating_sub(1);
    }
}

pub fn reopen_closed_tab(app: &mut AppCore) {
    let Some(closed) = app.ws.closed.pop() else { return };
    let mut panes = Vec::new();
    for ps in &closed.session.panes {
        if let Some(loc) = Location::parse(&ps.location) {
            let mut p = Pane::new(loc.clone(), app.view_for(&loc));
            p.pending_cursor = ps.cursor.clone();
            p.restore_scroll = Some(ps.scroll);
            start_listing(&mut p, &mut app.services, false);
            panes.push(p);
        }
    }
    if panes.is_empty() {
        return;
    }
    let mut tab = Tab::new(panes.remove(0));
    tab.panes.extend(panes);
    tab.dual = closed.session.dual && tab.panes.len() > 1;
    tab.quad = closed.session.quad && tab.panes.len() >= 4;
    tab.split2 = closed.session.split2;
    tab.focused = closed.session.focused.min(tab.panes.len() - 1);
    tab.orientation = closed.session.orientation;
    tab.split = closed.session.split;
    tab.pinned = closed.session.pinned;
    tab.sync_nav = closed.session.sync_nav;
    let idx = closed.index.min(app.ws.tabs.len());
    app.ws.tabs.insert(idx, tab);
    app.ws.active = idx;
}

pub fn duplicate_tab(app: &mut AppCore, index: usize) {
    let Some(t) = app.ws.tabs.get(index) else { return };
    let s = tab_session(t);
    let mut panes = Vec::new();
    for (src, ps) in t.panes.iter().zip(&s.panes) {
        let loc = src.location.clone();
        let mut p = Pane::new(loc, src.view.clone());
        p.pending_cursor = ps.cursor.clone();
        p.restore_scroll = Some(ps.scroll);
        p.history = src.history.clone();
        panes.push(p);
    }
    for p in &mut panes {
        start_listing(p, &mut app.services, false);
    }
    let mut tab = Tab::new(panes.remove(0));
    tab.panes.extend(panes);
    tab.dual = s.dual;
    tab.quad = s.quad;
    tab.split2 = s.split2;
    tab.group = t.group;
    tab.visits = t.visits.clone();
    tab.focused = s.focused;
    tab.orientation = s.orientation;
    tab.split = s.split;
    tab.sync_nav = s.sync_nav;
    let pinned = app.ws.tabs.iter().filter(|t| t.pinned).count();
    let idx = (index + 1).max(pinned).min(app.ws.tabs.len());
    let id = tab.id;
    app.ws.tabs.insert(idx, tab);
    app.ws.normalize_groups();
    app.ws.active = app.ws.tab_index(id).unwrap_or(idx);
}

pub fn new_tab(app: &mut AppCore) {
    let loc = Location::Dir(soyuz_fs::home());
    open_in_new_tab(app, loc, true);
}

/// Type-ahead: jump to the first matching name, or feed the live filter.
pub fn type_ahead(app: &mut AppCore, text: &str) {
    let now = Instant::now();
    let filter_mode = app.config.behaviour.type_ahead == TypeAhead::Filter;
    let pane = app.ws.pane_mut();
    if text.trim().is_empty() && !pane.type_ahead.is_active(now) {
        return;
    }
    if filter_mode {
        let f = format!("{}{text}", pane.filter);
        pane.set_filter(&f);
        app.ui.filter_focus = true;
        return;
    }
    let buf = pane.type_ahead.push(text, now).to_string();
    if let Some(pos) = pane.find_prefix(&buf) {
        pane.move_cursor(pos, false, false);
    }
}

pub fn drain_mailbox(app: &mut AppCore, host: &dyn Host) {
    let deadline = Instant::now() + Duration::from_millis(8);
    let mut handled = 0usize;
    while let Some(msg) = app.services.mailbox.try_recv() {
        // Messages for panes of another window are handled with that window swapped in.
        match msg_pane(&msg) {
            Some(p) if app.ws.find_pane(p).is_none() => {
                crate::models::windows::with_pane_window(app, p, move |app| handle_msg(app, msg));
            }
            // A folder opened from outside a pane (`soyuz open`, a shortcut) goes to the
            // focused window.
            None if matches!(msg, UiMsg::OpenDir(_)) => {
                crate::models::windows::with_focused_window(app, move |app| handle_msg(app, msg));
            }
            _ => handle_msg(app, msg),
        }
        handled += 1;
        if handled.is_multiple_of(16) && Instant::now() > deadline {
            host.redraw();
            break;
        }
    }
}

/// The pane a message is about (for routing to the window that has it).
fn msg_pane(msg: &UiMsg) -> Option<PaneId> {
    match msg {
        UiMsg::Listing { pane, .. }
        | UiMsg::Patched { pane, .. }
        | UiMsg::Resolved { pane, .. }
        | UiMsg::Probed { pane, .. } => Some(*pane),
        _ => None,
    }
}

pub fn handle_msg(app: &mut AppCore, msg: UiMsg) {
    match msg {
        UiMsg::Listing { pane, generation, chunk, done, err } => {
            chunk.iter().for_each(|e| crate::host::note_text_shown(&e.name));
            if let Some(p) = app.ws.find_pane_mut(pane)
                && p.generation == generation
            {
                pane_listing(p, &mut app.services, chunk, done, err);
                if let Some(w) = p.listing_warning.take() {
                    let title = if w.kept_old { tr!("ops-relist-failed") } else { tr!("ops-listing-incomplete") };
                    app.ui.toasts.push(Toast::warning(title).body(w.error.to_string()));
                }
                // Already gone when the pane got here (a session restored with the drive
                // unplugged): no watcher reports that, so look for the nearest ancestor.
                if done && matches!(p.status, ListingStatus::Ready) {
                    // It exists: if it goes away later, it is a folder that went missing.
                    p.typed_location = false;
                }
                if done
                    && !p.typed_location
                    && let Location::Dir(dir) = &p.location
                    && matches!(&p.status, ListingStatus::Failed(e) if e.kind == soyuz_core::FsErrorKind::NotFound)
                {
                    app.services.lister.resolve(pane, generation, dir);
                }
            }
        }
        UiMsg::Patched { pane, generation, updated, removed } => {
            if let Some(p) = app.ws.find_pane_mut(pane)
                && p.generation == generation
                && !p.is_loading()
            {
                p.on_patch(updated, &removed);
            }
        }
        UiMsg::Aux { path, result } => {
            let state = match result {
                Ok(mut entries) => {
                    soyuz_core::sort_entries(&mut entries, &soyuz_core::SortSpec::default());
                    AuxState::Ready { entries: std::sync::Arc::new(entries), at: Instant::now() }
                }
                Err(e) => AuxState::Failed(e),
            };
            app.services.aux.insert(path, state);
        }
        UiMsg::Resolved { pane, generation, location } => {
            let current = app.ws.find_pane(pane).filter(|p| p.generation == generation).map(|p| p.location.clone());
            if let Some(lost) = current {
                app.ui.toasts.push(
                    Toast::warning(tr!("ops-folder-gone"))
                        .body(tr!("ops-folder-gone-body", name = crate::state::crumbs::location_title(&lost))),
                );
                navigate(app, pane, location, NavOpts::default());
            }
        }
        UiMsg::Probed { pane, generation, location, exists } => {
            // A late answer from a slow drive must not move a pane the user has moved since.
            if exists && app.ws.find_pane(pane).is_some_and(|p| p.generation == generation) {
                navigate(app, pane, location, NavOpts { push_history: true, ..Default::default() });
            }
        }
        UiMsg::Volumes(v) => app.ui.volumes = v,
        UiMsg::CloudPlaces(c) => app.ui.cloud = c,
        UiMsg::Notice(t) => {
            app.ui.toasts.push(t);
        }
        UiMsg::InstalledApps(v) => crate::palette::apps_scanned(app, v),
        UiMsg::Launch(p) => launch(app, &p),
        UiMsg::ChooseApp(p) => app.cmds.push(Cmd::ChooseOpenWith(p)),
        UiMsg::Cmds(c) => app.cmds.extend(c),
        UiMsg::CreateFrom { pane, path, template } => {
            crate::ops::fileops::paste_image::create_from(app, pane, path, template);
        }
        UiMsg::OpenDir(p) => {
            let id = app.ws.pane().id;
            navigate(app, id, Location::Dir(p), NavOpts::user());
        }
    }
}

pub fn drain_watcher(app: &mut AppCore) {
    let poll = Duration::from_millis(app.config.behaviour.watch_poll_interval_ms);
    app.services.watcher.set_poll_interval(poll);
    if app.services.watcher.take_degraded().is_some() {
        let secs = poll.as_millis().div_ceil(1000).max(1).to_string();
        app.ui
            .toasts
            .push(Toast::info(tr!("services-watch-degraded")).body(tr!("services-watch-degraded-body", secs = secs)));
    }
    if crate::models::devices::take_volumes_stale() {
        app.services.places.refresh();
    }
    let events = app.services.watcher.drain();
    for (_, kind) in &events {
        if let WatchKind::Changed(paths) = kind {
            crate::services::timeline::note_changes(paths);
        }
    }
    if !app.config.behaviour.auto_refresh {
        return;
    }
    for (id, kind) in events {
        // Panes of other windows are found with that window swapped in.
        crate::models::windows::with_pane_window(app, id, move |app| on_watch(app, id, kind));
    }
}

fn on_watch(app: &mut AppCore, id: PaneId, kind: WatchKind) {
    let Some(pane) = app.ws.find_pane_mut(id) else { return };
    let Location::Dir(dir) = pane.location.clone() else { return };
    crate::services::git::invalidate(&dir);
    watch_pane(pane, &mut app.services, kind);
}

/// Apply one watcher event to a pane showing a directory.
pub(crate) fn watch_pane(pane: &mut Pane, services: &mut Services, kind: WatchKind) {
    let Location::Dir(dir) = pane.location.clone() else { return };
    if pane.subtree.is_some() && !matches!(kind, WatchKind::Lost) {
        // Names are paths below the folder here: nothing to patch in place, walk again
        // (after the running walk, if any).
        relist_for_job(pane, services);
        return;
    }
    match kind {
        WatchKind::Changed(paths) => {
            if pane.accepts_patches() {
                services.lister.stat(pane.id, pane.generation, &dir, paths);
            } else if pane.is_loading() || pane.refreshing {
                // The running listing may already have passed these names: re-stat them
                // once it completes instead of dropping the change.
                pane.defer_paths(paths);
            }
        }
        WatchKind::Rescan => start_listing(pane, services, true),
        WatchKind::Lost => services.lister.resolve(pane.id, pane.generation, &dir),
    }
}

/// Apply one listing message (of the pane's current generation).
pub(crate) fn pane_listing(
    pane: &mut Pane,
    services: &mut Services,
    chunk: Vec<soyuz_core::EntryInfo>,
    done: bool,
    err: Option<soyuz_core::FsError>,
) {
    if pane.on_listing(chunk, done, err) {
        run_deferred(pane, services);
    }
}

/// After a listing completed: apply the work deferred while it ran (changes reported
/// meanwhile, or a relist requested by a finished job).
fn run_deferred(pane: &mut Pane, services: &mut Services) {
    let (relist, paths) = pane.take_deferred();
    if relist {
        start_listing(pane, services, true);
    } else if !paths.is_empty()
        && let Location::Dir(dir) = &pane.location
    {
        services.lister.stat(pane.id, pane.generation, dir, paths);
    }
}

/// Manual refresh (Ctrl+R, F5 without a second pane, the breadcrumb's ↻, the context
/// menu): a full relist of the focused pane that also re-arms its directory watch (in
/// case the OS stopped reporting changes for it).
pub fn refresh(app: &mut AppCore) {
    refresh_pane(app.ws.pane_mut(), &mut app.services);
    app.services.aux.clear();
    app.services.places.refresh();
    crate::services::git::refresh_all();
}

/// [`refresh`] for one pane: full relist (contents stay visible until it completes) and
/// a fresh directory watch.
pub(crate) fn refresh_pane(pane: &mut Pane, services: &mut Services) {
    pane.deferred_paths.clear();
    pane.relist_pending = false;
    start_listing(pane, services, true);
    if pane.refreshing
        && let Location::Dir(path) = &pane.location
    {
        // A soft relist keeps the watch; a manual refresh registers it again.
        services.watcher.watch(pane.id, path);
    }
}

/// Relist every pane (in every window) that shows one of `dirs` or the parent of one of
/// `paths`: called when a Soyuz job finishes, so its result shows up even when the
/// watcher is slow, unavailable or turned off (`auto_refresh = false`).
pub fn refresh_affected(app: &mut AppCore, paths: &[std::path::PathBuf]) {
    let dirs = affected_dirs(paths);
    if dirs.is_empty() {
        return;
    }
    let keys = dir_keys(&dirs);
    let mut ids = panes_showing(&app.ws, &keys);
    for w in &app.workspaces.windows {
        ids.extend(panes_showing(&w.ws, &keys));
    }
    for id in ids {
        crate::models::windows::with_pane_window(app, id, move |app| {
            if let Some(pane) = app.ws.find_pane_mut(id) {
                relist_for_job(pane, &mut app.services);
            }
        });
    }
}

/// Started panes of `ws` that show one of the directories in `keys` ([`dir_keys`]).
pub(crate) fn panes_showing(ws: &Workspace, keys: &HashSet<String>) -> Vec<PaneId> {
    ws.tabs
        .iter()
        .flat_map(|t| t.panes.iter())
        .filter(|p| {
            p.generation > 0
                && p.location.as_fs_path().is_some_and(|d| {
                    let key = dir_key(d);
                    // A pane listing its subfolders too shows what changed anywhere below.
                    keys.contains(&key) || (p.subtree.is_some() && keys.iter().any(|k| is_below(k, &key)))
                })
        })
        .map(|p| p.id)
        .collect()
}

/// Lookup keys ([`dir_key`]) of `dirs`.
pub(crate) fn dir_keys(dirs: &[std::path::PathBuf]) -> HashSet<String> {
    dirs.iter().map(|d| dir_key(d)).collect()
}

/// Relist a directory pane after a job changed it (right after the running listing, if
/// any: restarting it would blank what is shown).
pub(crate) fn relist_for_job(pane: &mut Pane, services: &mut Services) {
    if !matches!(pane.location, Location::Dir(_)) {
        return;
    }
    if pane.is_loading() || pane.refreshing {
        pane.relist_pending = true;
    } else {
        start_listing(pane, services, true);
    }
}

/// Directories whose listing a change to `paths` can affect: each path itself (a
/// destination folder) and its parent, in first-seen order without duplicates.
///
/// Runs on the UI thread when a job finishes, and a job can touch tens of thousands of
/// paths (deleting 10 000 folders hands over each one, twice: job sources and history
/// entry), so this is linear: one key per candidate and a hash set, never a scan of what
/// was collected so far.
pub fn affected_dirs(paths: &[std::path::PathBuf]) -> Vec<std::path::PathBuf> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<std::path::PathBuf> = Vec::new();
    for p in paths {
        if p.as_os_str().is_empty() || crate::services::remote::is_remote_path(p) {
            continue;
        }
        for d in std::iter::once(p.as_path()).chain(p.parent()) {
            if !d.as_os_str().is_empty() && seen.insert(dir_key(d)) {
                out.push(d.to_path_buf());
            }
        }
    }
    out
}

/// Comparison key of a directory: no trailing separator, case-folded on Windows / macOS
/// volumes.
fn dir_key(p: &Path) -> String {
    let s = p.to_string_lossy();
    let s = s.trim_end_matches(['/', '\\']);
    if cfg!(any(windows, target_os = "macos")) { s.to_lowercase() } else { s.to_string() }
}

/// `key` ([`dir_key`]) is a directory somewhere below the directory `parent`.
fn is_below(key: &str, parent: &str) -> bool {
    key.strip_prefix(parent).is_some_and(|rest| rest.starts_with(['/', '\\']))
}

/// Same directory, ignoring a trailing separator (and case on Windows / macOS volumes).
#[cfg(test)]
fn same_dir(a: &Path, b: &Path) -> bool {
    a == b || dir_key(a) == dir_key(b)
}

fn coming_soon(app: &mut AppCore, action: &Action) {
    app.ui.toasts.push(Toast::info(tr!("ops-coming-soon", action = action.title())).body(tr!("ops-coming-soon-body")));
}

pub fn apply(app: &mut AppCore, cmd: Cmd, host: &dyn Host) {
    match cmd {
        Cmd::Action(a) => crate::actions::execute(app, a, host),
        Cmd::PaneAction(id, a) => {
            focus_pane(app, id);
            crate::actions::execute(app, a, host);
        }
        Cmd::Navigate { pane, location, select } => {
            navigate(app, pane, location, NavOpts { select, ..NavOpts::user() });
        }
        Cmd::NavigateTyped { pane, location } => {
            navigate(app, pane, location, NavOpts { typed: true, ..NavOpts::user() });
        }
        Cmd::Open { pane, key } => open_entry(app, pane, &key),
        Cmd::OpenInNewTab { location, activate } => open_in_new_tab(app, location, activate),
        Cmd::OpenInOtherPane(loc) => open_in_other_pane(app, loc),
        Cmd::OpenWith { path, app: info } => {
            let title = tr!("ops-open-with-failed", app = &info.name);
            spawn_launch(app, title, move || soyuz_fs::launch::open_with(&path, &info).map_err(|e| e.to_string()));
        }
        Cmd::RememberOpenWith { name, ext, app: info, always } => {
            crate::models::requests::open_with::remember(app, host, &name, &ext, &info, always)
        }
        Cmd::HistoryJump { pane, back, n } => history_jump(app, pane, back, n),
        Cmd::FocusPane(id) => focus_pane(app, id),
        Cmd::Monitor(pane, c) => crate::models::monitor::apply(app, pane, c, host),
        Cmd::CopyText(t) => {
            let n = t.lines().count();
            host.copy_text(t);
            app.ui.toasts.push(Toast::success(if n > 1 {
                tr!("ops-copied-paths", count = n)
            } else {
                tr!("ops-copied-to-clipboard").into()
            }));
        }
        Cmd::Toast(t) => {
            app.ui.toasts.push(t);
        }
        Cmd::ViewChanged(id) => {
            if app.config.behaviour.remember_folder_views
                && let Some(p) = app.ws.find_pane(id)
            {
                let (loc, view) = (p.location.clone(), p.view.clone());
                app.views.remember(&loc, &view);
            }
        }
        Cmd::ComingSoon(a) => coming_soon(app, &a),
        Cmd::FileOp(c) => fileops::apply(app, c, host),
        Cmd::RevealInSystem(p) => {
            spawn_launch(app, tr!("ops-reveal-failed").into(), move || {
                soyuz_fs::launch::reveal_in_system(&p).map_err(|e| e.to_string())
            });
        }
        Cmd::TerminalAt(dir) => {
            // `[terminal] external` (empty = the system's own) and its arguments.
            let t = &app.config.terminal;
            let (preferred, args) = (t.external.clone(), t.external_args.clone());
            spawn_launch(app, tr!("ops-terminal-failed").into(), move || {
                soyuz_fs::launch::open_terminal_at(&dir, Some(&preferred), &args).map_err(|e| e.to_string())
            });
        }
        Cmd::AddFavorite(path) => {
            let s = &mut app.ui.sidebar;
            if !s.favorites.iter().any(|f| f.path == path) {
                let name = soyuz_core::entry::display_name(&path);
                s.favorites.push(FavoriteEntry { name: name.clone(), path });
                s.favorites_customized = true;
                app.ui.toasts.push(Toast::success(tr!("ops-favorite-added", name = &name)));
            }
        }
        Cmd::RemoveFavorite(path) => {
            let s = &mut app.ui.sidebar;
            s.favorites.retain(|f| f.path != path);
            s.favorites_customized = true;
        }
        Cmd::AskHideSystemFolders => {
            if app.frontend_kind == crate::core::FrontendKind::Tui {
                app.frontend.push(crate::models::system_folders::ask_hide());
            } else {
                crate::models::settings::update_config(app, host, |c| c.sidebar.system_folders = false);
                app.ui.toasts.push(crate::models::system_folders::hidden_toast());
            }
        }
        Cmd::ShowSystemFolders(on) => {
            crate::models::settings::update_config(app, host, |c| c.sidebar.system_folders = on);
        }
        Cmd::Portal(c) => crate::models::portal::apply(app, host, c),
        Cmd::SidebarSection(c) => crate::models::sidebar::apply(app, host, c),
        Cmd::SetSidebarMode(m) => crate::models::tree::set_mode(app, host, m),
        Cmd::Device(c) => crate::models::devices::apply(app, host, c),
        Cmd::Batch(cmds) => {
            for c in cmds {
                apply(app, c, host);
            }
        }
        Cmd::MoveFavorite { from, to } => {
            let s = &mut app.ui.sidebar;
            if from < s.favorites.len() {
                let f = s.favorites.remove(from);
                let to = if to > from { to - 1 } else { to };
                s.favorites.insert(to.min(s.favorites.len()), f);
                s.favorites_customized = true;
            }
        }
        Cmd::SelectTab(i) => {
            if i < app.ws.tabs.len() {
                app.ws.active = i;
            }
        }
        Cmd::CloseTab(i) => close_tab(app, i),
        Cmd::CloseOtherTabs(i) => {
            let keep = app.ws.tabs.get(i).map(|t| t.id);
            let mut idx = app.ws.tabs.len();
            while idx > 0 {
                idx -= 1;
                if Some(app.ws.tabs[idx].id) != keep && !app.ws.tabs[idx].pinned {
                    close_tab(app, idx);
                }
            }
            if let Some(k) = keep {
                app.ws.active = app.ws.tabs.iter().position(|t| t.id == k).unwrap_or(0);
            }
        }
        Cmd::CloseTabsToRight(i) => {
            while app.ws.tabs.len() > i + 1 {
                let last = app.ws.tabs.len() - 1;
                close_tab(app, last);
            }
        }
        Cmd::DuplicateTab(i) => duplicate_tab(app, i),
        Cmd::PinTab(i, pinned) => app.ws.set_pinned(i, pinned),
        Cmd::MoveTab { from, to } => app.ws.move_tab(from, to),
        Cmd::NewTabAfter(i) => {
            app.ws.active = i.min(app.ws.tabs.len() - 1);
            new_tab(app);
        }
        Cmd::SetTheme(pref) => {
            host.set_theme(pref);
            app.ui.theme = pref;
        }
        Cmd::ApplyViewToAll(id) => {
            if let Some(p) = app.ws.find_pane(id) {
                let view = p.view.clone();
                let before = Box::new(app.views.snapshot());
                app.views.apply_to_all(&view);
                app.ui
                    .toasts
                    .push(Toast::success(tr!("ops-view-applied")).cmd(tr!("common-undo"), Cmd::RestoreViews(before)));
            }
        }
        Cmd::RestoreViews(before) => {
            app.views.restore(*before);
            app.ui.toasts.push(Toast::info(tr!("ops-view-restored")));
        }
        Cmd::SetSplit(f) => app.ws.tab_mut().split = f.clamp(0.15, 0.85),
        Cmd::OpenTerminalPanel(dir) => crate::models::terminal::open_at(app, host, dir),
        Cmd::Meta(m) => crate::models::properties::apply(app, m, host),
        Cmd::Tree(c) => crate::models::tree::apply(app, c),
        Cmd::System(c) => crate::models::system_tools::apply(app, c),
        Cmd::Column(c) => crate::models::context_menu::apply_column(app, c),
        Cmd::Ai(c) => crate::ai::apply_cmd(app, c, host),
        Cmd::Automation(c) => crate::automation::apply(app, c, host),
        Cmd::Quit { when_idle } => app.confirm_quit(host, when_idle),
        Cmd::ChooseOpenWith(path) => app.frontend.push(crate::models::frontend::FrontendCmd::OpenWith(path)),
        Cmd::NewWindow(loc) => {
            if app.tui_unavailable() {
                // The terminal UI has a single screen and starts no GUI windows.
            } else if app.config.workspace.new_window == soyuz_core::config::NewWindowMode::InProcess {
                crate::models::windows::open_location(app, loc);
            } else {
                window::spawn_window(app, &loc);
            }
        }
        Cmd::Workspace(c) => crate::models::workspaces::apply(app, c),

        Cmd::SubmitJob(spec) => {
            crate::models::archive::submit_job(app, *spec);
        }
        Cmd::ExtractEntries { archive, items, strip, dest } => {
            crate::models::archive::extract_entries(app, archive, items, strip, dest)
        }
        Cmd::ExtractNewFolder { archive, parent, selection } => {
            crate::models::archive::extract_new_folder(app, archive, parent, selection)
        }
        Cmd::Remote(c) => crate::models::remote::apply(app, c),
        Cmd::RunSavedSearch(i) => crate::models::search::run_saved(app, i),
        Cmd::RemoveSavedSearch(i) => crate::models::search::remove_saved(app, i),
        Cmd::Smart(c) => crate::models::smart::apply(app, c),
        Cmd::RevealPath(path) => {
            let select = path.file_name().map(|n| n.to_string_lossy().into_owned());
            if let Some(parent) = path.parent() {
                let id = app.ws.pane().id;
                navigate(app, id, Location::Dir(parent.to_path_buf()), NavOpts { select, ..NavOpts::user() });
            }
        }
    }
}
