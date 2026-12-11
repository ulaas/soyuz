//! The system's own tools on "This PC" / "Computer" (`[open] system_tools`): the menu of
//! the sidebar row and of the This PC page — on Windows the entries of the Start button's
//! right-click menu (Event Viewer, Device Manager, Disk Management, Terminal, Task
//! Manager, …) plus more administrative tools, on Linux the desktop's Settings, System
//! Monitor, Disks, Logs, …, on macOS System Settings and the Utilities — each also
//! "Run as administrator"; the Run box ([`SystemCmd::Run`], drawn by both frontends from
//! `FrontendCmd::RunDialog`); and "Shut down or sign out", which asks before ending the
//! session.
//!
//! The catalog comes from `soyuz_fs::launch::system_tools` on a worker ([`warm`]); every
//! launch runs on a worker too (`ops::spawn_launch`).

use std::sync::{Arc, Mutex};

use soyuz_core::Location;
use soyuz_core::config::{Action, Config, Keymap};
use soyuz_fs::launch::{PowerAction, RunOutcome, SystemTool, ToolGroup};

use crate::cmd::Cmd;
use crate::core::AppCore;
use crate::icon::IconId;
use crate::models::context_menu::{Entry, Item, ItemStyle, MenuIcon, Run, Submenu, SubmenuKind};
use crate::models::frontend::FrontendCmd;
use crate::state::pane::PaneId;

/// What the menus and the Run box ask for.
#[derive(Clone, Debug, PartialEq)]
pub enum SystemCmd {
    /// Start the tool with this id, elevated or not.
    Launch { id: String, elevated: bool },
    /// Open the Run box ("Run as administrator" ticked or not).
    OpenRun { elevated: bool },
    /// Run a line typed in the Run box (folders open in `pane`).
    Run { line: String, elevated: bool, pane: PaneId },
    /// Ask first when it ends the session, then [`SystemCmd::PowerNow`].
    Power(PowerAction),
    /// Carry out a confirmed power command.
    PowerNow(PowerAction),
}

/// The catalog, once a worker has read it.
#[derive(Default)]
struct Catalog {
    tools: Option<Arc<Vec<SystemTool>>>,
    loading: bool,
}

static CATALOG: Mutex<Catalog> = Mutex::new(Catalog { tools: None, loading: false });

/// Start reading the catalog on a worker (once; cheap to call every frame).
pub fn warm() {
    let Ok(mut c) = CATALOG.lock() else { return };
    if c.tools.is_some() || c.loading {
        return;
    }
    c.loading = true;
    let spawned = std::thread::Builder::new().name("soyuz-system-tools".into()).spawn(|| {
        let tools = Arc::new(soyuz_fs::launch::system_tools());
        if let Ok(mut c) = CATALOG.lock() {
            c.tools = Some(tools);
            c.loading = false;
        }
    });
    if spawned.is_err() {
        c.loading = false;
    }
}

/// The catalog when read (`None`: still reading; [`warm`] starts it).
pub fn tools() -> Option<Arc<Vec<SystemTool>>> {
    CATALOG.lock().ok().and_then(|c| c.tools.clone())
}

/// A tool's label: the system's own name, else the translated one.
pub fn label(t: &SystemTool) -> String {
    if let Some(n) = &t.name {
        return n.clone();
    }
    tool_label(t.id)
}

/// The translated label of a tool id (the id itself when there is none).
pub fn tool_label(id: &str) -> String {
    // i18n-dynamic: system-tool-
    let key = format!("system-tool-{id}");
    if crate::i18n::has(&key) { crate::i18n::t_dyn(&key).to_string() } else { id.to_string() }
}

/// The translated label of a power command.
pub fn power_label(a: PowerAction) -> &'static str {
    // i18n-dynamic: system-power-
    crate::i18n::t_dyn(&format!("system-power-{}", a.id()))
}

/// The glyph of a tool.
pub fn icon(id: &str) -> IconId {
    use IconId as I;
    match id {
        "installed-apps" | "software" => I::PuzzlePiece,
        "mobility-center" | "power-options" | "power-statistics" => I::Lightning,
        "system" | "computer-management" | "system-information" => I::DesktopTower,
        "network-connections" => I::Globe,
        "settings" | "control-panel" | "system-configuration" | "advanced-system-settings" => I::GearSix,
        "event-viewer" | "reliability-monitor" => I::Scroll,
        "device-manager" | "bluetooth" | "printers" | "sound" => I::Cube,
        "disk-management" => I::HardDrives,
        "disk-usage" => I::ChartPie,
        "disk-cleanup" => I::Broom,
        "terminal" | "terminal-admin" | "powershell" | "command-prompt" => I::TerminalWindow,
        "task-manager" | "resource-monitor" | "performance-monitor" => I::Pulse,
        "file-explorer" => I::FolderOpen,
        "services" => I::Stack,
        "task-scheduler" => I::CalendarCheck,
        "registry-editor" => I::TreeStructure,
        "firewall" => I::Fire,
        "group-policy" | "local-security-policy" | "certificates" | "passwords" => I::ShieldCheck,
        "local-users" | "users" | "directory-utility" => I::AddressBook,
        "fonts" => I::TextAa,
        "startup-apps" => I::Play,
        "script-editor" => I::Code,
        _ => I::AppWindow,
    }
}

fn row(icon: impl Into<MenuIcon>, label: impl Into<String>, chord: Option<String>, run: Option<Run>) -> Entry {
    Entry::Item(Item {
        icon: icon.into(),
        label: label.into(),
        chord,
        enabled: run.is_some(),
        style: ItemStyle::Plain,
        run,
        keep_open: false,
        tip: None,
    })
}

fn sys(c: SystemCmd) -> Option<Run> {
    Some(Run::Cmd(Cmd::System(c)))
}

fn launch_row(t: &SystemTool, elevated: bool) -> Entry {
    let icon = if elevated && !t.always_elevated { IconId::ShieldCheck } else { icon(t.id) };
    row(icon, label(t), None, sys(SystemCmd::Launch { id: t.id.to_string(), elevated }))
}

fn submenu(icon: IconId, label: &str, items: Vec<Entry>) -> Entry {
    Entry::Submenu(Submenu { kind: SubmenuKind::System, icon: MenuIcon::Id(icon), label: label.to_string(), items })
}

/// Rows of `groups`, a separator between non-empty groups.
fn grouped(tools: &[SystemTool], groups: &[ToolGroup], each: impl Fn(&SystemTool) -> Option<Entry>) -> Vec<Entry> {
    let mut out = Vec::new();
    for g in groups {
        let rows: Vec<Entry> = tools.iter().filter(|t| t.group == *g).filter_map(&each).collect();
        if rows.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(Entry::Separator);
        }
        out.extend(rows);
    }
    out
}

/// The menu of "This PC" (the sidebar row: `open` adds Open / Open in new tab first; the
/// page's background menu has none). Without `[open] system_tools` only those remain.
pub fn menu(config: &Config, keymap: &Keymap, pane: PaneId, open: bool) -> Vec<Entry> {
    use IconId as I;
    let mut out = Vec::new();
    if open {
        out.push(row(
            I::FolderOpen,
            tr!("app-ctx-open"),
            None,
            Some(Run::Cmd(Cmd::Navigate { pane, location: Location::Computer, select: None })),
        ));
        out.push(row(
            I::Browsers,
            tr!("app-ctx-open-in-new-tab"),
            None,
            Some(Run::Cmd(Cmd::OpenInNewTab { location: Location::Computer, activate: true })),
        ));
    }
    if !config.open.system_tools {
        return out;
    }
    if open {
        out.push(Entry::Separator);
    }
    warm();
    let Some(tools) = tools() else {
        out.push(row(I::Hourglass, tr!("system-tools-loading"), None, None));
        return out;
    };
    let main = [ToolGroup::Settings, ToolGroup::Admin, ToolGroup::Everyday];
    out.extend(grouped(&tools, &main, |t| Some(launch_row(t, false))));
    let more: Vec<Entry> = tools.iter().filter(|t| t.group == ToolGroup::More).map(|t| launch_row(t, false)).collect();
    let admin = grouped(&tools, &[ToolGroup::Settings, ToolGroup::Admin, ToolGroup::Everyday, ToolGroup::More], |t| {
        (t.elevate && !t.always_elevated).then(|| launch_row(t, true))
    });
    if !more.is_empty() || !admin.is_empty() {
        out.push(Entry::Separator);
    }
    if !more.is_empty() {
        out.push(submenu(I::SquaresFour, tr!("system-tools-more"), more));
    }
    if !admin.is_empty() {
        out.push(submenu(I::ShieldCheck, tr!("system-tools-run-as-admin"), admin));
    }
    out.push(Entry::Separator);
    out.push(row(
        I::Command,
        tr!("system-run"),
        crate::keys::chord_label(keymap, &Action::RunDialog),
        sys(SystemCmd::OpenRun { elevated: false }),
    ));
    if elevation_available() {
        out.push(row(I::ShieldCheck, tr!("system-run-as-admin"), None, sys(SystemCmd::OpenRun { elevated: true })));
    }
    let power: Vec<Entry> = soyuz_fs::launch::power_actions()
        .into_iter()
        .map(|a| row(power_icon(a), power_label(a), None, sys(SystemCmd::Power(a))))
        .collect();
    if !power.is_empty() {
        out.push(Entry::Separator);
        out.push(submenu(I::Power, tr!("system-power"), power));
    }
    out
}

fn power_icon(a: PowerAction) -> IconId {
    match a {
        PowerAction::Lock => IconId::LockSimple,
        PowerAction::SignOut => IconId::ArrowSquareOut,
        PowerAction::Sleep => IconId::Hourglass,
        PowerAction::Restart => IconId::ArrowClockwise,
        PowerAction::ShutDown => IconId::Power,
    }
}

/// Programs can start elevated here (UAC on Windows, `pkexec` on Linux; not macOS).
pub fn elevation_available() -> bool {
    !cfg!(target_os = "macos")
}

/// Carry out a [`SystemCmd`] (UI thread; launches run on workers).
pub fn apply(app: &mut AppCore, c: SystemCmd) {
    match c {
        SystemCmd::Launch { id, elevated } => {
            let Some(tool) = tools().and_then(|v| v.iter().find(|t| t.id == id).cloned()) else {
                warm();
                return;
            };
            if tool.opens_terminal() && !elevated {
                // The user's own terminal choice (`[terminal] external`), as "Open terminal here".
                app.cmds.push(Cmd::TerminalAt(soyuz_fs::home()));
                return;
            }
            let title = tr!("system-tool-failed", name = label(&tool));
            crate::ops::spawn_launch(app, title, move || {
                soyuz_fs::launch::launch_tool(&tool, elevated).map_err(|e| e.to_string())
            });
        }
        SystemCmd::OpenRun { elevated } => {
            let history = app.palette.memory.run.clone();
            app.frontend.push(FrontendCmd::RunDialog { elevated, history });
        }
        SystemCmd::Run { line, elevated, pane } => {
            let line = line.trim().to_string();
            if line.is_empty() {
                return;
            }
            app.palette.memory.used_run(&line);
            app.palette.dirty = true;
            let postman = app.services.mailbox.postman();
            let title = tr!("system-run-failed", line = line.as_str());
            crate::ops::spawn_launch(app, title, move || match soyuz_fs::launch::run_line(&line, elevated) {
                Ok(RunOutcome::Started) => Ok(()),
                Ok(RunOutcome::Folder(dir)) => {
                    postman.send(crate::services::mailbox::UiMsg::Cmds(vec![
                        Cmd::FocusPane(pane),
                        Cmd::Navigate { pane, location: Location::Dir(dir), select: None },
                    ]));
                    Ok(())
                }
                Err(e) => Err(e.to_string()),
            });
        }
        SystemCmd::Power(a) if a.ends_session() => {
            app.frontend.push(FrontendCmd::Confirm {
                title: power_label(a).to_string(),
                // i18n-dynamic: system-power-confirm-
                message: crate::i18n::t_dyn(&format!("system-power-confirm-{}", a.id())).to_string(),
                confirm: power_label(a).to_string(),
                on_confirm: Cmd::System(SystemCmd::PowerNow(a)),
            });
        }
        SystemCmd::Power(a) | SystemCmd::PowerNow(a) => {
            crate::ops::spawn_launch(app, tr!("system-power-failed", action = power_label(a)), move || {
                soyuz_fs::launch::power(a).map_err(|e| e.to_string())
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(v: &[Entry]) -> Vec<String> {
        v.iter()
            .map(|e| match e {
                Entry::Item(i) => i.label.clone(),
                Entry::Submenu(s) => format!("{} >", s.label),
                Entry::Separator => "-".into(),
                _ => "?".into(),
            })
            .collect()
    }

    #[test]
    fn menu_without_tools_keeps_open_only() {
        let mut cfg = Config::default();
        cfg.open.system_tools = false;
        let km = Keymap::default();
        let v = menu(&cfg, &km, PaneId(1), true);
        assert_eq!(labels(&v), [tr!("app-ctx-open"), tr!("app-ctx-open-in-new-tab")]);
        assert!(menu(&cfg, &km, PaneId(1), false).is_empty());
    }

    #[test]
    fn menu_lists_tools_run_and_power() {
        let cfg = Config::default();
        let km = Keymap::default();
        // Wait for the worker (the catalog reads a few files).
        warm();
        for _ in 0..500 {
            if tools().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let tools = tools().expect("catalog read");
        let v = menu(&cfg, &km, PaneId(1), false);
        let l = labels(&v);
        assert!(l.contains(&tr!("system-run").to_string()), "{l:?}");
        assert!(l.contains(&format!("{} >", tr!("system-power"))), "{l:?}");
        assert!(!l.windows(2).any(|w| w[0] == "-" && w[1] == "-"), "no doubled separators: {l:?}");
        assert_ne!(l.first().map(String::as_str), Some("-"));
        for t in tools.iter() {
            assert_ne!(label(t), t.id, "{} has a label", t.id);
        }
        if cfg!(windows) {
            for id in ["event-viewer", "device-manager", "disk-management", "computer-management", "task-manager"] {
                assert!(tools.iter().any(|t| t.id == id), "{id}");
            }
        }
    }

    #[test]
    fn every_known_tool_id_is_translated() {
        let ids = soyuz_fs::launch::known_tool_ids();
        for id in ids {
            assert_ne!(tool_label(id), id, "system-tool-{id} is missing");
        }
        for a in PowerAction::ALL {
            assert!(crate::i18n::has(&format!("system-power-{}", a.id())));
            if a.ends_session() {
                assert!(crate::i18n::has(&format!("system-power-confirm-{}", a.id())));
            }
        }
    }
}
