//! Headless tests of step T2.6: the sidebar. Each test runs in its own sandbox:
//! `crate::common::relaunch(module_path!(), "<test name>", |data| ...)`.
//!
//! `FocusSidebar` is F12, the terminal UI's own default (`soyuz_tui::overlay::tui_defaults`).

use std::path::{Path, PathBuf};

use crossterm::event::KeyCode;
use soyuz_appcore::core::Focus;
use soyuz_appcore::state::session::FavoriteEntry;
use soyuz_core::config::{Config, KeyContext, SidebarMode, SidebarSection};
use soyuz_tui::app::App;
use soyuz_tui::layout::HitTarget;
use soyuz_tui::view::sidebar::{DragMark, LineKind};

use crate::common::{self, Run, Step, at, ctrl, key};

fn config() -> Config {
    let mut c = common::test_config();
    c.layout.sidebar = true;
    c
}

/// Label of the sidebar's cursor row in the last frame.
fn sidebar_cursor(app: &App) -> Option<String> {
    app.view()?.sidebar.lines.iter().find(|l| l.cursor).map(|l| l.label.clone())
}

fn sidebar_has(app: &App, label: &str) -> bool {
    app.view().is_some_and(|v| v.sidebar.lines.iter().any(|l| l.label == label))
}

#[test]
fn sidebar_places_navigate_the_pane() {
    let run = common::relaunch(module_path!(), "sidebar_places_navigate_the_pane", |data| {
        std::fs::create_dir_all(data.join("first")).unwrap();
        std::fs::create_dir_all(data.join("target")).unwrap();
        std::fs::write(data.join("target").join("inside.txt"), b"i").unwrap();
    });
    if let Run::Child(data) = run {
        places(data);
    }
}

fn places(data: PathBuf) {
    let mut c = config();
    c.sidebar.sections = vec![SidebarSection::Favorites, SidebarSection::Trash];
    let mut app = common::new_app(c, &data);
    // Only folders of the sandbox, never the user's own.
    app.core.ui.sidebar.favorites = vec![
        FavoriteEntry { name: "First".into(), path: data.join("first") },
        FavoriteEntry { name: "Target".into(), path: data.join("target") },
    ];
    app.core.ui.sidebar.favorites_customized = true;
    let target = data.join("target");
    let d = data.clone();
    let steps = vec![
        Step::new(
            "the sidebar next to the listing",
            move |a| at(a, &d) && sidebar_has(a, "Target") && sidebar_has(a, "Favorites"),
            key(KeyCode::F(12)),
        ),
        Step::new(
            "the sidebar focused on the first place",
            |a| a.key_context() == KeyContext::Sidebar && sidebar_cursor(a).as_deref() == Some("First"),
            key(KeyCode::Down),
        ),
        Step::new("the cursor on Target", |a| sidebar_cursor(a).as_deref() == Some("Target"), key(KeyCode::Enter)),
        Step::new(
            // Like the GUI's click (`FocusPane`), the keyboard goes to the list.
            "the pane in the target folder, the list focused",
            move |a| {
                at(a, &target)
                    && common::labels(a) == ["inside.txt"]
                    && a.core.ui.focus == Focus::List
                    && a.view().is_some_and(|v| v.sidebar.lines.iter().any(|l| l.label == "Target" && l.active))
            },
            key(KeyCode::F(12)),
        ),
        Step::new(
            "back in the sidebar on the current place",
            |a| a.key_context() == KeyContext::Sidebar && sidebar_cursor(a).as_deref() == Some("Target"),
            key(KeyCode::Home),
        ),
        Step::new(
            "the cursor on the header",
            |a| sidebar_cursor(a).as_deref() == Some("Favorites"),
            key(KeyCode::Enter),
        ),
        Step::new(
            "the section collapsed",
            |a| !sidebar_has(a, "Target") && !a.core.ui.sidebar.is_open(SidebarSection::Favorites),
            key(KeyCode::Right),
        ),
        Step::new("the section open again", |a| sidebar_has(a, "Target"), key(KeyCode::Esc)),
        Step::new(
            "the list focused again",
            |a| a.key_context() == KeyContext::FileList && sidebar_cursor(a).is_none(),
            ctrl('q'),
        ),
    ];
    let (terminal, _) = common::run_script(&mut app, steps, 100, 24);
    let screen = common::screen(&terminal);
    assert!(screen.contains("v Favorites") && screen.contains("  Target"), "{screen}");
    // Every sidebar row was a click target, left of the pane.
    let rows: Vec<_> = app.hits().iter().filter(|(_, t)| matches!(t, HitTarget::SidebarRow(_))).collect();
    assert!(rows.len() >= 3, "{rows:?}");
    assert!(rows.iter().all(|(r, _)| r.x == 0 && r.width == app.regions().sidebar.width));
    assert!(app.regions().panes[0].rect.x > app.regions().sidebar.width);
    common::ok();
}

/// Sidebar row `label` is drawn at row `y` and is the click target there.
fn sidebar_row_at(app: &App, y: u16, label: &str) -> bool {
    let Some(v) = app.view() else { return false };
    let r = app.regions().sidebar;
    let Some(line) = v.sidebar.lines.get(usize::from(y.saturating_sub(r.y))) else { return false };
    line.label == label && app.hits().at(r.x + 2, y) == Some(HitTarget::SidebarRow(line.index))
}

fn click(column: u16, row: u16) -> crossterm::event::Event {
    use crossterm::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    })
}

fn release(column: u16, row: u16) -> crossterm::event::Event {
    use crossterm::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    Event::Mouse(MouseEvent { kind: MouseEventKind::Up(MouseButton::Left), column, row, modifiers: KeyModifiers::NONE })
}

/// Clicks (T2.9 through `input::sidebar::click`): a place opens in the pane, a header
/// collapses its section.
#[test]
fn sidebar_clicks_open_places_and_toggle_headers() {
    let run = common::relaunch(module_path!(), "sidebar_clicks_open_places_and_toggle_headers", |data| {
        std::fs::create_dir_all(data.join("first")).unwrap();
        std::fs::create_dir_all(data.join("target")).unwrap();
        std::fs::write(data.join("target").join("inside.txt"), b"i").unwrap();
    });
    if let Run::Child(data) = run {
        clicks(data);
    }
}

fn clicks(data: PathBuf) {
    let mut c = config();
    c.sidebar.sections = vec![SidebarSection::Favorites, SidebarSection::Trash];
    let mut app = common::new_app(c, &data);
    app.core.ui.sidebar.favorites = vec![
        FavoriteEntry { name: "First".into(), path: data.join("first") },
        FavoriteEntry { name: "Target".into(), path: data.join("target") },
    ];
    app.core.ui.sidebar.favorites_customized = true;
    let target = data.join("target");
    let d = data.clone();
    // Row 0 is the location line; the sidebar starts below it.
    let steps = vec![
        Step::new("Target in the sidebar", move |a| at(a, &d) && sidebar_row_at(a, 3, "Target"), click(2, 3)),
        Step::new(
            "the pane in the target folder",
            move |a| at(a, &target) && common::labels(a) == ["inside.txt"] && sidebar_row_at(a, 1, "Favorites"),
            click(2, 1),
        ),
        // A header folds on the release (a press may start a drag of the section).
        Step::new(
            "the cursor on the held header, the section still open",
            |a| sidebar_cursor(a).as_deref() == Some("Favorites") && sidebar_has(a, "Target"),
            release(2, 1),
        ),
        Step::new(
            "the section collapsed",
            |a| !sidebar_has(a, "Target") && !a.core.ui.sidebar.is_open(SidebarSection::Favorites),
            ctrl('q'),
        ),
    ];
    common::run_script(&mut app, steps, 100, 24);
    common::ok();
}

#[test]
fn sidebar_tree_expands_and_opens() {
    let run = common::relaunch(module_path!(), "sidebar_tree_expands_and_opens", |data| {
        std::fs::create_dir_all(data.join("sub").join("inner")).unwrap();
        std::fs::write(data.join("sub").join("inner").join("deep.txt"), b"d").unwrap();
    });
    if let Run::Child(data) = run {
        tree(data);
    }
}

/// The tree row of `path` in the last frame: (depth, expanded).
fn tree_row(app: &App, path: &Path) -> Option<(usize, bool)> {
    let rows = app.core.ui.tree.rows();
    let r = rows.iter().find(|r| r.key.path == path)?;
    Some((r.depth, r.expanded))
}

fn tree(data: PathBuf) {
    let mut c = config();
    c.sidebar.mode = SidebarMode::Tree;
    // The tree walks down from the drive by listed names; CI's TEMP is an 8.3 path
    // (C:\Users\RUNNER~1\…) whose short segment no listing contains.
    let data = soyuz_fs::path::strip_verbatim(&data.canonicalize().expect("canonical data folder"));
    let sub = data.join("sub");
    let mut app = common::new_app(c, &sub);
    let inner = sub.join("inner");
    let (s1, s2, s3) = (sub.clone(), sub.clone(), sub.clone());
    let (i1, i2) = (inner.clone(), inner.clone());
    let steps = vec![
        // The tree follows the pane down to `sub` (listing its parents on the way).
        Step::new(
            "the tree revealing the pane's folder",
            move |a| {
                at(a, &s1)
                    && a.core.ui.tree.selected.as_ref().is_some_and(|k| k.path == s1)
                    && tree_row(a, &s1).is_some_and(|(_, open)| !open)
            },
            key(KeyCode::F(12)),
        ),
        Step::new(
            "the cursor on sub",
            |a| a.key_context() == KeyContext::Sidebar && sidebar_cursor(a).as_deref() == Some("sub"),
            key(KeyCode::Right),
        ),
        Step::new(
            "sub expanded with inner below it",
            move |a| {
                let (Some((d, open)), Some((di, _))) = (tree_row(a, &s2), tree_row(a, &i1)) else { return false };
                open && di == d + 1
            },
            key(KeyCode::Down),
        ),
        // The view scrolls with the cursor.
        Step::new(
            "the cursor on inner",
            |a| {
                a.view().is_some_and(|v| {
                    v.sidebar
                        .lines
                        .iter()
                        .any(|l| l.cursor && l.label == "inner" && matches!(l.kind, LineKind::Folder { .. }))
                })
            },
            key(KeyCode::Enter),
        ),
        Step::new(
            "the pane in inner",
            move |a| at(a, &i2) && common::labels(a) == ["deep.txt"] && a.core.ui.focus == Focus::Sidebar,
            key(KeyCode::Left),
        ),
        // Left on a collapsed folder goes to its parent.
        Step::new("the cursor back on sub", |a| sidebar_cursor(a).as_deref() == Some("sub"), key(KeyCode::Left)),
        Step::new(
            "sub collapsed",
            move |a| tree_row(a, &s3).is_some_and(|(_, open)| !open) && !a.core.ui.tree.model.is_expanded(&s3),
            ctrl('q'),
        ),
    ];
    common::run_script(&mut app, steps, 100, 24);
    common::ok();
}

// ---- Phase T5: the menus of saved searches (W2-locations) ----

/// A saved search of `searches.toml` (made in the sandbox) is listed; Shift+F10 on it →
/// Remove takes it out of the sidebar and the file.
#[test]
fn saved_search_menu_removes_it() {
    let run = common::relaunch(module_path!(), "saved_search_menu_removes_it", |_| {});
    if let Run::Child(data) = run {
        saved_search(data);
    }
}

fn saved_search(data: PathBuf) {
    use crossterm::event::KeyModifiers;
    use soyuz_appcore::tr;

    use super::menu::{drive, menu_open, pick};
    let mut c = config();
    c.sidebar.sections = Vec::new();
    let mut app = super::menu::app(c, &data);
    app.core.ui.search.form.text = "notes".into();
    app.core.ui.search.saving = Some("Mine".into());
    soyuz_appcore::models::search::finish_save(&mut app.core, true);
    let file = soyuz_core::config::config_dir().join("searches.toml");
    assert!(std::fs::read_to_string(&file).unwrap().contains("Mine"));
    let mut stage = 0;
    drive(&mut app, |a| match stage {
        0 if sidebar_has(a, "Mine") => {
            stage = 1;
            Some(key(KeyCode::F(12)))
        }
        1 if a.key_context() == KeyContext::Sidebar && sidebar_cursor(a).as_deref() == Some("Mine") => {
            stage = 2;
            Some(common::key_mods(KeyCode::F(10), KeyModifiers::SHIFT))
        }
        2 if menu_open(a) => {
            let e = pick(a, tr!("views-search-remove"));
            if e.as_ref().is_some_and(|e| *e == key(KeyCode::Enter)) {
                stage = 3;
            }
            e
        }
        3 if !sidebar_has(a, "Mine") && a.core.ui.search.names().is_empty() => {
            stage = 4;
            Some(ctrl('q'))
        }
        _ => None,
    });
    assert_eq!(stage, 4);
    assert!(!std::fs::read_to_string(&file).unwrap_or_default().contains("Mine"));
    common::ok();
}

#[test]
fn sidebar_sections_reorder_from_their_headers() {
    let run = common::relaunch(module_path!(), "sidebar_sections_reorder_from_their_headers", |data| {
        std::fs::create_dir_all(data.join("first")).unwrap();
    });
    if let Run::Child(data) = run {
        reorder_sections(data);
    }
}

/// The sidebar's `[sidebar] sections` in the running app.
fn sections(a: &App) -> Vec<SidebarSection> {
    a.core.config.sidebar.sections.clone()
}

/// Where the sidebar header `label` is drawn (a point of its click target).
fn header_at(a: &App, label: &str) -> Option<(u16, u16)> {
    let v = a.view()?;
    let line = v.sidebar.lines.iter().find(|l| l.label == label && matches!(l.kind, LineKind::Header { .. }))?;
    let (r, _) = a.hits().iter().find(|(_, t)| *t == HitTarget::SidebarRow(line.index))?;
    Some((r.x + 2, r.y))
}

fn header_open(a: &App, label: &str) -> Option<bool> {
    a.view()?.sidebar.lines.iter().find_map(|l| match l.kind {
        LineKind::Header { open } if l.label == label => Some(open),
        _ => None,
    })
}

fn mouse(kind: crossterm::event::MouseEventKind, (column, row): (u16, u16)) -> crossterm::event::Event {
    use crossterm::event::{Event, KeyModifiers, MouseEvent};
    Event::Mouse(MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE })
}

/// Shift+Down on a header moves its section (the cursor follows); the header menu moves it
/// to the top; a mouse drag of a header onto another section takes that one's place; a
/// click on a header without a drag still folds it.
fn reorder_sections(data: PathBuf) {
    use SidebarSection as S;
    use crossterm::event::{KeyModifiers, MouseButton, MouseEventKind as K};
    use soyuz_appcore::tr;
    let mut c = config();
    c.tui.mouse = true;
    c.sidebar.sections = vec![S::Favorites, S::Trash, S::Tags];
    let mut app = super::menu::app(c, &data);
    app.core.ui.sidebar.favorites = vec![FavoriteEntry { name: "First".into(), path: data.join("first") }];
    app.core.ui.sidebar.favorites_customized = true;
    let other = tr!("app-sidebar-other");
    let tags = tr!("tools-tags-section");
    let mut phase = 0;
    super::menu::drive(&mut app, |a| {
        let step = match phase {
            0 if sidebar_has(a, "First") => Some(key(KeyCode::F(12))),
            // On First; Up to the Favorites header.
            1 if sidebar_cursor(a).as_deref() == Some("First") => Some(key(KeyCode::Up)),
            2 if sidebar_cursor(a).as_deref() == Some("Favorites") => {
                Some(common::key_mods(KeyCode::Down, KeyModifiers::SHIFT))
            }
            3 if sections(a) == [S::Trash, S::Favorites, S::Tags]
                && sidebar_cursor(a).as_deref() == Some("Favorites") =>
            {
                Some(common::key_mods(KeyCode::F(10), KeyModifiers::SHIFT))
            }
            4 => {
                let want = tr!("app-sidebar-section-top");
                let e = super::menu::pick(a, want)?;
                assert!(super::menu::menu_labels(a).iter().any(|l| l == tr!("app-sidebar-section-hide")));
                if e != key(KeyCode::Enter) {
                    return Some(e);
                }
                Some(e)
            }
            // Drag Tags onto Favorites: it takes Favorites' place.
            5 if sections(a) == [S::Favorites, S::Trash, S::Tags] && !super::menu::menu_open(a) => {
                Some(mouse(K::Down(MouseButton::Left), header_at(a, tags)?))
            }
            6 => Some(mouse(K::Drag(MouseButton::Left), header_at(a, other)?)),
            7 => Some(mouse(K::Drag(MouseButton::Left), header_at(a, "Favorites")?)),
            8 if a.view().is_some_and(|v| {
                v.sidebar.lines.iter().any(|l| l.label == "Favorites" && l.drag == DragMark::Target)
            }) =>
            {
                Some(mouse(K::Up(MouseButton::Left), header_at(a, "Favorites")?))
            }
            // A click without a drag folds the header (on release).
            9 if sections(a) == [S::Tags, S::Favorites, S::Trash] && header_open(a, other) == Some(true) => {
                Some(mouse(K::Down(MouseButton::Left), header_at(a, other)?))
            }
            10 => Some(mouse(K::Up(MouseButton::Left), header_at(a, other)?)),
            11 if header_open(a, other) == Some(false) && sections(a) == [S::Tags, S::Favorites, S::Trash] => {
                Some(ctrl('q'))
            }
            _ => None,
        };
        // The menu pick sends Down until its row is highlighted: stay in phase 4 until Enter.
        if step.is_some() && (phase != 4 || step == Some(key(KeyCode::Enter))) {
            phase += 1;
        }
        step
    });
    common::ok();
}
