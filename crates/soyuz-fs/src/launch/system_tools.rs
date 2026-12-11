//! The operating system's own administration tools, for the "This PC" / "Computer" menu
//! (`soyuz_appcore::models::system_tools`), the Run box ([`run_line`]) and the power
//! commands ([`power`]).
//!
//! * Windows: the entries of the Start button's right-click menu (Event Viewer, Device
//!   Manager, Disk Management, Computer Management, Terminal, Task Manager, …) and more
//!   administrative tools (Services, Registry Editor, Task Scheduler, …). Programs start
//!   through `CreateProcessW`; management consoles (`.msc`) through `mmc.exe`; Settings pages
//!   (`ms-settings:`) through `explorer.exe` (its own process, as for Store apps). A
//!   program whose manifest asks for administrator rights starts through the UAC prompt.
//! * Linux / BSD: the desktop entries of the usual tools of GNOME, KDE, Xfce, MATE,
//!   Cinnamon, LXQt and the stand-alone ones (Settings, System Monitor, Disks, Logs, …):
//!   the first installed entry of each kind is listed, under its own name.
//! * macOS: System Settings and the Utilities folder (Activity Monitor, Disk Utility,
//!   Console, Terminal, …), opened through LaunchServices.
//!
//! "Run as administrator" goes through [`super::run_elevated`] (UAC / `pkexec`); macOS has
//! none. Listing reads the disk ([`system_tools`]); launching spawns processes: call both
//! off the UI thread.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use soyuz_core::{FsError, FsErrorKind, FsResult};

/// Where a tool sits in the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ToolGroup {
    /// Apps and settings pages (Installed apps, Settings, System, Power options, …).
    Settings,
    /// Administrative consoles (Event Viewer, Device Manager, Disk Management, …).
    Admin,
    /// Terminals, Task Manager, the file manager.
    Everyday,
    /// The rest: a "More tools" submenu.
    More,
}

/// How a tool starts (private: callers only pass the tool's id back).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
enum How {
    /// A program with a raw (already quoted) argument string.
    Program { exe: PathBuf, args: String },
    /// Windows: a URI handed to `explorer.exe` (`ms-settings:` pages).
    Explorer(String),
    /// Linux / BSD: a desktop entry by id.
    Desktop(String),
    /// macOS: an `.app` bundle.
    Bundle(PathBuf),
    /// The external terminal (`[terminal] external`, else the platform's own).
    Terminal,
}

/// One tool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemTool {
    /// Stable id (`event-viewer`, `disks`, …): the frontends' label key is
    /// `system-tool-<id>`.
    pub id: &'static str,
    pub group: ToolGroup,
    /// The name the system gives it (a desktop entry's localized `Name=`); `None` = use the
    /// translated label of the id.
    pub name: Option<String>,
    /// "Run as administrator" makes sense for it.
    pub elevate: bool,
    /// It always runs elevated (Windows' "Terminal (Admin)").
    pub always_elevated: bool,
    how: How,
}

impl SystemTool {
    fn new(id: &'static str, group: ToolGroup, how: How) -> SystemTool {
        let elevate = !matches!(how, How::Explorer(_) | How::Bundle(_));
        SystemTool { id, group, name: None, elevate, always_elevated: false, how }
    }

    fn no_elevate(mut self) -> SystemTool {
        self.elevate = false;
        self
    }

    /// It is the external terminal (the caller may start the user's own choice instead).
    pub fn opens_terminal(&self) -> bool {
        matches!(self.how, How::Terminal)
    }

    fn admin(mut self) -> SystemTool {
        self.always_elevated = true;
        self
    }
}

/// The tools installed on this system, in menu order within each [`ToolGroup`]. Reads the
/// disk (which programs exist, the desktop entries): call it off the UI thread.
pub fn system_tools() -> Vec<SystemTool> {
    #[cfg(windows)]
    {
        windows_tools(&windows_dirs(), |p| p.is_file())
    }
    #[cfg(target_os = "macos")]
    {
        macos_tools(|p| p.is_dir())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        linux_tools()
    }
}

/// Every tool id any platform's catalog can list (for translation checks).
pub fn known_tool_ids() -> Vec<&'static str> {
    let d = WinDirs { windows: PathBuf::new(), system32: PathBuf::new(), aliases: None };
    let mut v: Vec<&'static str> = windows_tools(&d, |_| true).iter().map(|t| t.id).collect();
    v.extend(LINUX_TOOLS.iter().map(|(id, _, _)| *id));
    v.extend(macos_tools(|_| true).iter().map(|t| t.id));
    v.push("terminal");
    v.sort_unstable();
    v.dedup();
    v
}

/// Start `tool`, elevated when asked (or when it always is). `Unsupported` for elevation
/// where there is none (macOS).
pub fn launch_tool(tool: &SystemTool, elevated: bool) -> FsResult<()> {
    let elevated = elevated || tool.always_elevated;
    let here = Path::new(tool.id);
    match &tool.how {
        How::Program { exe, args } => start_program(exe, args, elevated, here),
        How::Explorer(uri) => start_program(Path::new("explorer.exe"), uri, false, here),
        How::Terminal => {
            if elevated {
                return Err(crate::err::unsupported("launch", here, "the terminal does not start elevated here"));
            }
            super::open_terminal_at(&crate::path::home(), None, &[])
        }
        How::Bundle(app) => {
            if elevated {
                return Err(crate::err::unsupported("launch", app, "macOS has no way to start an app elevated"));
            }
            super::open_default(app)
        }
        How::Desktop(id) => launch_desktop(id, elevated, here),
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn launch_desktop(id: &str, elevated: bool, here: &Path) -> FsResult<()> {
    let index = super::linux::app_index();
    let Some(entry) = index.get(id) else {
        return Err(FsError::with_message(
            FsErrorKind::NotFound,
            "launch",
            Some(here),
            "the tool is no longer installed",
        ));
    };
    if !elevated {
        return super::linux::launch_entry(entry, &[], "launch", &entry.file);
    }
    let Some(exe) = entry.entry.program().and_then(|p| super::linux::desktop::which(&p)) else {
        return Err(FsError::with_message(
            FsErrorKind::NotFound,
            "launch",
            Some(here),
            "the tool's program was not found",
        ));
    };
    super::run_elevated(&exe, &[])
}

#[cfg(any(windows, target_os = "macos"))]
fn launch_desktop(_id: &str, _elevated: bool, here: &Path) -> FsResult<()> {
    Err(crate::err::unsupported("launch", here, "desktop entries exist only on Linux / BSD"))
}

/// Start `exe` with the raw argument string `args`: elevated through UAC / `pkexec`, or
/// directly (Windows: a program that needs administrator rights falls back to the UAC
/// prompt, as Explorer would).
fn start_program(exe: &Path, args: &str, elevated: bool, here: &Path) -> FsResult<()> {
    #[cfg(windows)]
    {
        const ERROR_ELEVATION_REQUIRED: i32 = 740;
        if elevated {
            return super::run_elevated_raw(exe, args, None);
        }
        match super::windows::spawn_raw(exe, args, None, "launch", here) {
            Err(e) if e.code == Some(ERROR_ELEVATION_REQUIRED) => super::run_elevated_raw(exe, args, None),
            r => r,
        }
    }
    #[cfg(not(windows))]
    {
        let words = split_words(args);
        if elevated {
            return super::run_elevated(exe, &words);
        }
        let mut c = std::process::Command::new(exe);
        c.args(&words).current_dir(crate::path::home());
        super::spawn_detached(c, "launch", here)
    }
}

// ---- Windows -----------------------------------------------------------------------------

/// `%SystemRoot%` and its `System32`.
#[derive(Clone, Debug)]
#[cfg_attr(not(windows), allow(dead_code))]
struct WinDirs {
    windows: PathBuf,
    system32: PathBuf,
    /// `%LOCALAPPDATA%\Microsoft\WindowsApps` (app execution aliases: `wt.exe`).
    aliases: Option<PathBuf>,
}

#[cfg(windows)]
fn windows_dirs() -> WinDirs {
    let windows = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("windir"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let system32 = windows.join("System32");
    let aliases = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join(r"Microsoft\WindowsApps"));
    WinDirs { windows, system32, aliases }
}

/// The Windows catalog, `exists` deciding which optional tools are installed (pure: tests
/// pass a fake).
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_tools(d: &WinDirs, exists: impl Fn(&Path) -> bool) -> Vec<SystemTool> {
    use ToolGroup::*;
    let sys = |exe: &str, args: &str| How::Program { exe: d.system32.join(exe), args: args.to_string() };
    let mmc = |msc: &str| How::Program { exe: d.system32.join("mmc.exe"), args: msc.to_string() };
    let settings = |page: &str| How::Explorer(format!("ms-settings:{page}"));
    let terminal = d
        .aliases
        .as_ref()
        .map(|a| a.join("wt.exe"))
        .filter(|wt| exists(wt))
        .map(|wt| How::Program { exe: wt, args: String::new() })
        .unwrap_or_else(|| sys(r"WindowsPowerShell\v1.0\powershell.exe", ""));
    let mut v = vec![
        // The Start button's menu, in its order.
        SystemTool::new("installed-apps", Settings, settings("appsfeatures")),
        SystemTool::new("mobility-center", Settings, sys("mblctr.exe", "")),
        SystemTool::new("power-options", Settings, settings("powersleep")),
        SystemTool::new("system", Settings, settings("about")),
        SystemTool::new("network-connections", Settings, settings("network")),
        SystemTool::new("settings", Settings, settings("")),
        SystemTool::new("event-viewer", Admin, mmc("eventvwr.msc")),
        SystemTool::new("device-manager", Admin, mmc("devmgmt.msc")),
        SystemTool::new("disk-management", Admin, mmc("diskmgmt.msc")),
        SystemTool::new("computer-management", Admin, mmc("compmgmt.msc")),
        SystemTool::new("terminal", Everyday, terminal.clone()),
        SystemTool::new("terminal-admin", Everyday, terminal).admin(),
        SystemTool::new("task-manager", Everyday, sys("taskmgr.exe", "")),
        SystemTool::new(
            "file-explorer",
            Everyday,
            How::Program { exe: d.windows.join("explorer.exe"), args: String::new() },
        )
        .no_elevate(),
        // More administrative tools.
        SystemTool::new("services", More, mmc("services.msc")),
        SystemTool::new("task-scheduler", More, mmc("taskschd.msc")),
        SystemTool::new(
            "registry-editor",
            More,
            How::Program { exe: d.windows.join("regedit.exe"), args: String::new() },
        ),
        SystemTool::new("system-information", More, sys("msinfo32.exe", "")),
        SystemTool::new("resource-monitor", More, sys("resmon.exe", "")),
        SystemTool::new("performance-monitor", More, mmc("perfmon.msc")),
        SystemTool::new("reliability-monitor", More, sys("perfmon.exe", "/rel")),
        SystemTool::new("system-configuration", More, sys("msconfig.exe", "")),
        SystemTool::new("advanced-system-settings", More, sys("SystemPropertiesAdvanced.exe", "")),
        SystemTool::new("disk-cleanup", More, sys("cleanmgr.exe", "")),
        SystemTool::new("firewall", More, mmc("wf.msc")),
        SystemTool::new("group-policy", More, mmc("gpedit.msc")),
        SystemTool::new("local-security-policy", More, mmc("secpol.msc")),
        SystemTool::new("local-users", More, mmc("lusrmgr.msc")),
        SystemTool::new("certificates", More, mmc("certmgr.msc")),
        SystemTool::new("control-panel", More, sys("control.exe", "")),
        SystemTool::new("command-prompt", More, sys("cmd.exe", "")),
        SystemTool::new("powershell", More, sys(r"WindowsPowerShell\v1.0\powershell.exe", "")),
    ];
    // Leave out what this edition / machine lacks (Home has no gpedit / secpol / lusrmgr;
    // desktops have no Mobility Center).
    v.retain(|t| match &t.how {
        How::Program { exe, args } if exe.file_name().is_some_and(|n| n.eq_ignore_ascii_case("mmc.exe")) => {
            exists(&d.system32.join(args))
        }
        How::Program { exe, .. } => exists(exe),
        _ => true,
    });
    v
}

// ---- Linux / BSD -------------------------------------------------------------------------

/// Each kind of tool and the desktop entries that provide it, best first.
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
const LINUX_TOOLS: &[(&str, ToolGroup, &[&str])] = &[
    (
        "settings",
        ToolGroup::Settings,
        &[
            "org.gnome.Settings",
            "gnome-control-center",
            "systemsettings",
            "org.kde.systemsettings",
            "xfce-settings-manager",
            "cinnamon-settings",
            "matecc",
            "mate-control-center",
            "lxqt-config",
            "budgie-control-center",
            "io.elementary.settings",
        ],
    ),
    (
        "software",
        ToolGroup::Settings,
        &["org.gnome.Software", "org.kde.discover", "io.elementary.appcenter", "mintinstall"],
    ),
    (
        "network-connections",
        ToolGroup::Settings,
        &["nm-connection-editor", "org.kde.plasma.networkmanagement", "connman-gtk"],
    ),
    ("bluetooth", ToolGroup::Settings, &["blueman-manager", "org.kde.bluedevilwizard", "overskride"]),
    (
        "sound",
        ToolGroup::Settings,
        &["org.pulseaudio.pavucontrol", "pavucontrol", "pavucontrol-qt", "com.saivert.pwvucontrol"],
    ),
    ("printers", ToolGroup::Settings, &["system-config-printer", "org.kde.kde-add-printer"]),
    (
        "event-viewer",
        ToolGroup::Admin,
        &["org.gnome.Logs", "gnome-logs", "org.kde.kjournaldbrowser", "org.kde.ksystemlog", "mate-system-log"],
    ),
    (
        "disk-management",
        ToolGroup::Admin,
        &["org.gnome.DiskUtility", "gnome-disk-utility", "org.kde.partitionmanager", "gparted", "kde-partitionmanager"],
    ),
    (
        "disk-usage",
        ToolGroup::Admin,
        &["org.gnome.baobab", "baobab", "org.kde.filelight", "qdirstat", "mate-disk-usage-analyzer"],
    ),
    (
        "system-information",
        ToolGroup::Admin,
        &[
            "org.kde.kinfocenter",
            "hardinfo2",
            "hardinfo",
            "io.github.hakandundar34coding.system-monitoring-center",
            "cpu-x",
        ],
    ),
    ("firewall", ToolGroup::Admin, &["firewall-config", "gufw"]),
    ("users", ToolGroup::Admin, &["org.kde.kuserfeedback-console", "mate-user-admin", "system-config-users"]),
    (
        "task-manager",
        ToolGroup::Everyday,
        &[
            "io.missioncenter.MissionCenter",
            "org.gnome.SystemMonitor",
            "gnome-system-monitor",
            "gnome-system-monitor-kde",
            "org.kde.plasma-systemmonitor",
            "org.kde.ksysguard",
            "net.nokyan.Resources",
            "xfce4-taskmanager",
            "mate-system-monitor",
            "lxqt-taskmanager",
            "lxtask",
        ],
    ),
    (
        "power-statistics",
        ToolGroup::More,
        &["org.gnome.PowerStats", "gnome-power-statistics", "xfce4-power-manager-settings"],
    ),
    ("fonts", ToolGroup::More, &["org.gnome.font-viewer", "gnome-font-viewer", "org.kde.kfontview"]),
    (
        "passwords",
        ToolGroup::More,
        &["org.gnome.seahorse.Application", "seahorse", "org.kde.kwalletmanager5", "org.kde.kwalletmanager"],
    ),
    ("startup-apps", ToolGroup::More, &["gnome-session-properties", "xfce4-session-settings", "lxqt-config-session"]),
];

#[cfg(not(any(windows, target_os = "macos")))]
fn linux_tools() -> Vec<SystemTool> {
    let index = super::linux::app_index();
    let desktops = super::linux::desktop::current_desktops();
    let mut v: Vec<SystemTool> = LINUX_TOOLS
        .iter()
        .filter_map(|(id, group, candidates)| {
            let entry = candidates.iter().find_map(|c| {
                let id = format!("{c}.desktop");
                index.get(&id).filter(|a| a.entry.launchable() && a.entry.shown_in(&desktops) && !a.entry.hidden)
            })?;
            let mut t = SystemTool::new(id, *group, How::Desktop(entry.id.clone()));
            t.name = Some(entry.entry.name.clone()).filter(|n| !n.is_empty());
            Some(t)
        })
        .collect();
    let task = v.iter().position(|t| t.group == ToolGroup::Everyday).unwrap_or(v.len());
    v.insert(task, SystemTool::new("terminal", ToolGroup::Everyday, How::Terminal).no_elevate());
    v
}

// ---- macOS -------------------------------------------------------------------------------

/// The macOS catalog, `exists` deciding which bundles are installed.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn macos_tools(exists: impl Fn(&Path) -> bool) -> Vec<SystemTool> {
    use ToolGroup::*;
    let list: &[(&str, ToolGroup, &[&str])] = &[
        (
            "settings",
            Settings,
            &["/System/Applications/System Settings.app", "/System/Applications/System Preferences.app"],
        ),
        ("software", Settings, &["/System/Applications/App Store.app", "/Applications/App Store.app"]),
        ("event-viewer", Admin, &["/System/Applications/Utilities/Console.app"]),
        ("disk-management", Admin, &["/System/Applications/Utilities/Disk Utility.app"]),
        ("system-information", Admin, &["/System/Applications/Utilities/System Information.app"]),
        ("task-manager", Everyday, &["/System/Applications/Utilities/Activity Monitor.app"]),
        ("terminal", Everyday, &["/System/Applications/Utilities/Terminal.app"]),
        (
            "passwords",
            More,
            &["/System/Applications/Utilities/Keychain Access.app", "/System/Applications/Passwords.app"],
        ),
        ("directory-utility", More, &["/System/Library/CoreServices/Applications/Directory Utility.app"]),
        ("script-editor", More, &["/System/Applications/Utilities/Script Editor.app"]),
        ("fonts", More, &["/System/Applications/Font Book.app"]),
    ];
    list.iter()
        .filter_map(|(id, group, paths)| {
            let p = paths.iter().map(PathBuf::from).find(|p| exists(p))?;
            Some(SystemTool::new(id, *group, How::Bundle(p)))
        })
        .collect()
}

// ---- Run… --------------------------------------------------------------------------------

/// What [`run_line`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunOutcome {
    /// A program, document or address was started / opened.
    Started,
    /// The line named a folder: the caller shows it.
    Folder(PathBuf),
}

/// Run a line typed in a Run box, as the system's own would: a folder (shown by the
/// caller), a document or program by path, an address (`https:`, `mailto:`, Windows
/// `ms-settings:`), or a program name with arguments.
///
/// * Windows: the name is looked up in `App Paths` (as `winword`, `chrome`), then
///   `System32`, the Windows folder and `PATH` with `PATHEXT`; management consoles
///   (`.msc`) start in `mmc.exe`, Control Panel items (`.cpl`) in `control.exe`, batch files
///   in `cmd.exe`, other documents with their default app. `%VAR%` is expanded.
/// * Linux / BSD and macOS: `~` and `$VAR` are expanded; a line with shell syntax (pipes,
///   redirections, `;`, `&&`) runs in `sh -c`, else the program is looked up on `PATH`
///   (Linux also matches desktop entries by id or name, macOS `.app` bundles by name).
///
/// `elevated`: through UAC / `pkexec` (`Unsupported` on macOS). Reads the disk and spawns:
/// call it off the UI thread.
pub fn run_line(line: &str, elevated: bool) -> FsResult<RunOutcome> {
    let line = line.trim();
    let here = Path::new(line);
    if line.is_empty() {
        return Err(FsError::with_message(
            FsErrorKind::InvalidName,
            "run",
            None,
            "type a program, folder, document or address",
        ));
    }
    let expanded = crate::path::expand_env(line);
    let unquoted = unquote(&expanded);
    if is_address(unquoted) {
        #[cfg(windows)]
        if unquoted.to_ascii_lowercase().starts_with("ms-settings:") {
            return start_program(Path::new("explorer.exe"), unquoted, false, here).map(|()| RunOutcome::Started);
        }
        return super::open_url(unquoted).map(|()| RunOutcome::Started);
    }
    // The whole line is a path (spaces need no quotes then).
    let whole = Path::new(unquoted);
    if looks_like_path(unquoted) {
        if whole.is_dir() {
            return Ok(RunOutcome::Folder(whole.to_path_buf()));
        }
        if whole.is_file() {
            return run_file(whole, "", elevated, here).map(|()| RunOutcome::Started);
        }
    }
    run_command(&expanded, elevated, here).map(|()| RunOutcome::Started)
}

/// `"text"` → `text`.
fn unquote(s: &str) -> &str {
    s.strip_prefix('"').and_then(|r| r.strip_suffix('"')).filter(|r| !r.contains('"')).unwrap_or(s)
}

/// `scheme:rest` with a scheme of two or more letters (a drive letter is not one), or
/// `www.` as the browsers' shorthand.
fn is_address(s: &str) -> bool {
    if s.contains(char::is_whitespace) {
        return false;
    }
    let Some((scheme, rest)) = s.split_once(':') else { return false };
    scheme.len() >= 2
        && !rest.is_empty()
        && scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Absolute, home-relative or with a separator: worth checking on disk as one path.
fn looks_like_path(s: &str) -> bool {
    Path::new(s).is_absolute() || s.contains('/') || (cfg!(windows) && s.contains('\\'))
}

/// Run / open a file found on disk, with the raw argument string `args`.
fn run_file(file: &Path, args: &str, elevated: bool, here: &Path) -> FsResult<()> {
    #[cfg(windows)]
    {
        let ext = file.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let d = windows_dirs();
        let quoted = super::windows_quote_arg(&file.to_string_lossy());
        let join = |a: &str| if args.is_empty() { a.to_string() } else { format!("{a} {args}") };
        match ext.as_str() {
            "exe" | "com" => start_program(file, args, elevated, here),
            "msc" => start_program(&d.system32.join("mmc.exe"), &join(&quoted), elevated, here),
            "cpl" => start_program(&d.system32.join("control.exe"), &join(&quoted), elevated, here),
            "bat" | "cmd" => {
                let comspec =
                    std::env::var_os("ComSpec").map(PathBuf::from).unwrap_or_else(|| d.system32.join("cmd.exe"));
                start_program(&comspec, &format!("/c \"{}\"", join(&quoted)), elevated, here)
            }
            _ if elevated => Err(crate::err::unsupported("run", file, "only programs run as administrator")),
            _ => super::open_default(file),
        }
    }
    #[cfg(not(windows))]
    {
        let runnable = {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(file).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        };
        if runnable {
            return start_program(file, args, elevated, here);
        }
        if elevated {
            return Err(crate::err::unsupported("run", file, "only programs run as administrator"));
        }
        super::open_default(file)
    }
}

/// A program name (or path) followed by arguments.
#[cfg(windows)]
fn run_command(line: &str, elevated: bool, here: &Path) -> FsResult<()> {
    let (prog, args) = super::windows::split_command(line);
    let prog = unquote(&prog).to_string();
    match find_program_windows(&prog) {
        Some(file) => run_file(&file, &args, elevated, here),
        None => Err(not_found(&prog)),
    }
}

#[cfg(not(windows))]
fn run_command(line: &str, elevated: bool, here: &Path) -> FsResult<()> {
    if has_shell_syntax(line) {
        let sh = Path::new("/bin/sh");
        if elevated {
            return super::run_elevated(sh, &["-c".to_string(), line.to_string()]);
        }
        let mut c = std::process::Command::new(sh);
        c.arg("-c").arg(line).current_dir(crate::path::home());
        return super::spawn_detached(c, "run", here);
    }
    let words = split_words(line);
    let Some((prog, args)) = words.split_first() else { return Err(not_found(line)) };
    let joined = args.iter().map(|a| quote_word(a)).collect::<Vec<_>>().join(" ");
    if let Some(exe) = find_program_unix(prog) {
        return start_program(&exe, &joined, elevated, here);
    }
    if args.is_empty() && !elevated {
        #[cfg(target_os = "macos")]
        if let Some(app) = find_bundle(prog) {
            return super::open_default(&app);
        }
        #[cfg(not(target_os = "macos"))]
        if let Some(entry) = find_desktop_entry(prog) {
            return launch_desktop(&entry, false, here);
        }
    }
    Err(not_found(prog))
}

fn not_found(prog: &str) -> FsError {
    FsError::with_message(
        FsErrorKind::NotFound,
        "run",
        Some(Path::new(prog)),
        format!("cannot find \u{201c}{prog}\u{201d}: check the name and try again"),
    )
}

/// Resolve a program the way the Run box does: a path as given (trying `PATHEXT`), else
/// `App Paths`, `System32`, the Windows folder, then `PATH`.
#[cfg(windows)]
fn find_program_windows(prog: &str) -> Option<PathBuf> {
    use crate::sys::windows::registry::{self as wr, Hive};
    let exts: Vec<String> = std::env::var("PATHEXT")
        .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
        .split(';')
        .filter(|e| !e.is_empty())
        .map(str::to_ascii_lowercase)
        .chain([".msc".to_string(), ".cpl".to_string()])
        .collect();
    let has_ext = Path::new(prog).extension().is_some();
    let try_in = |base: &Path| -> Option<PathBuf> {
        if has_ext && base.is_file() {
            return Some(base.to_path_buf());
        }
        exts.iter().map(|e| PathBuf::from(format!("{}{e}", base.display()))).find(|p| p.is_file())
    };
    if looks_like_path(prog) {
        return try_in(Path::new(prog));
    }
    let key = |name: &str| format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{name}");
    let names = if has_ext { vec![prog.to_string()] } else { vec![format!("{prog}.exe"), prog.to_string()] };
    for name in &names {
        for hive in [Hive::CurrentUser, Hive::LocalMachine] {
            if let Some(p) = wr::get_string(hive, &key(name), None) {
                let p = PathBuf::from(unquote(p.trim()));
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    let d = windows_dirs();
    let mut dirs = vec![d.system32.clone(), d.windows.clone()];
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    dirs.iter().find_map(|dir| try_in(&dir.join(prog)))
}

#[cfg(not(windows))]
fn find_program_unix(prog: &str) -> Option<PathBuf> {
    let p = Path::new(prog);
    if prog.contains('/') {
        return p.is_file().then(|| p.to_path_buf());
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(prog)).find(|c| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(c).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

/// A desktop entry by id (`firefox`, `org.gnome.Nautilus`) or by name (case ignored).
#[cfg(not(any(windows, target_os = "macos")))]
fn find_desktop_entry(word: &str) -> Option<String> {
    let index = super::linux::app_index();
    let id = format!("{word}.desktop");
    if index.get(&id).is_some_and(|a| a.entry.launchable()) {
        return Some(id);
    }
    index
        .entries
        .iter()
        .find(|a| a.entry.launchable() && !a.entry.no_display && a.entry.name.eq_ignore_ascii_case(word))
        .map(|a| a.id.clone())
}

/// An `.app` bundle by name in the Applications folders.
#[cfg(target_os = "macos")]
fn find_bundle(word: &str) -> Option<PathBuf> {
    let name = if word.to_ascii_lowercase().ends_with(".app") { word.to_string() } else { format!("{word}.app") };
    let home = crate::path::home().join("Applications");
    [
        Path::new("/Applications"),
        Path::new("/System/Applications"),
        Path::new("/System/Applications/Utilities"),
        home.as_path(),
    ]
    .iter()
    .map(|d| d.join(&name))
    .find(|p| p.is_dir())
}

/// Pipes, redirections, command lists, substitutions or globs: run through `sh -c`.
#[cfg_attr(windows, allow(dead_code))]
fn has_shell_syntax(line: &str) -> bool {
    let mut quote = None;
    let mut escaped = false;
    for c in line.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match (quote, c) {
            (_, '\\') if quote != Some('\'') => escaped = true,
            (None, '\'' | '"') => quote = Some(c),
            (Some(q), _) if c == q => quote = None,
            (None, '|' | '&' | ';' | '<' | '>' | '`' | '*' | '?' | '(' | ')') => return true,
            (None | Some('"'), '$') => return true,
            _ => {}
        }
    }
    false
}

/// Split a command line into words as a POSIX shell would (quotes and backslashes; no
/// expansion).
#[cfg_attr(windows, allow(dead_code))]
fn split_words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut chars = line.chars();
    let mut quote: Option<char> = None;
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some('\''), '\'') | (Some('"'), '"') => quote = None,
            (Some('\''), _) => cur.push(c),
            (Some(_), '\\') => match chars.next() {
                Some(n @ ('"' | '\\' | '$' | '`')) => cur.push(n),
                Some(n) => {
                    cur.push('\\');
                    cur.push(n);
                }
                None => cur.push('\\'),
            },
            (Some(_), _) => cur.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                in_word = true;
            }
            (None, '\\') => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
                in_word = true;
            }
            (None, c) if c.is_whitespace() => {
                if in_word {
                    out.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            (None, _) => {
                cur.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        out.push(cur);
    }
    out
}

/// A word quoted for [`split_words`] (single quotes when it needs any).
#[cfg_attr(windows, allow(dead_code))]
fn quote_word(w: &str) -> String {
    if !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:,+@%".contains(c)) {
        return w.to_string();
    }
    format!("'{}'", w.replace('\'', r"'\''"))
}

// ---- Power -------------------------------------------------------------------------------

/// Session and power commands ("Shut down or sign out").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PowerAction {
    Lock,
    SignOut,
    Sleep,
    Restart,
    ShutDown,
}

impl PowerAction {
    pub const ALL: [PowerAction; 5] =
        [PowerAction::Lock, PowerAction::SignOut, PowerAction::Sleep, PowerAction::Restart, PowerAction::ShutDown];

    /// Lock and sleep keep the session: no confirmation needed.
    pub fn ends_session(self) -> bool {
        matches!(self, PowerAction::SignOut | PowerAction::Restart | PowerAction::ShutDown)
    }

    /// Stable id (`lock`, `sign-out`, …).
    pub fn id(self) -> &'static str {
        match self {
            PowerAction::Lock => "lock",
            PowerAction::SignOut => "sign-out",
            PowerAction::Sleep => "sleep",
            PowerAction::Restart => "restart",
            PowerAction::ShutDown => "shut-down",
        }
    }
}

/// The power commands this system offers.
pub fn power_actions() -> Vec<PowerAction> {
    if cfg!(any(windows, target_os = "macos")) {
        return PowerAction::ALL.to_vec();
    }
    // Signing out needs the session id (`loginctl terminate-session`).
    PowerAction::ALL
        .into_iter()
        .filter(|a| *a != PowerAction::SignOut || std::env::var_os("XDG_SESSION_ID").is_some())
        .collect()
}

/// Carry out `action` now (the caller confirmed it). Windows: user32 / powrprof for lock,
/// sign out and sleep, `shutdown.exe` for restart and shut down; Linux / BSD: `loginctl` /
/// `systemctl` (logind); macOS: `pmset` and the login window's events.
pub fn power(action: PowerAction) -> FsResult<()> {
    let here = Path::new(action.id());
    #[cfg(windows)]
    {
        let d = windows_dirs();
        let shutdown =
            |args: &str| super::windows::spawn_raw(&d.system32.join("shutdown.exe"), args, None, "power", here);
        match action {
            PowerAction::Lock => crate::sys::windows::power::lock().map_err(crate::err::map("power", here)),
            PowerAction::SignOut => crate::sys::windows::power::sign_out().map_err(crate::err::map("power", here)),
            PowerAction::Sleep => crate::sys::windows::power::sleep().map_err(crate::err::map("power", here)),
            PowerAction::Restart => shutdown("/r /t 0"),
            PowerAction::ShutDown => shutdown("/s /t 0"),
        }
    }
    #[cfg(target_os = "macos")]
    {
        let (exe, args): (&str, Vec<&str>) = match action {
            PowerAction::Lock => ("/usr/bin/pmset", vec!["displaysleepnow"]),
            PowerAction::Sleep => ("/usr/bin/pmset", vec!["sleepnow"]),
            PowerAction::SignOut => {
                ("/usr/bin/osascript", vec!["-e", "tell application \"loginwindow\" to «event aevtrlgo»"])
            }
            PowerAction::Restart => {
                ("/usr/bin/osascript", vec!["-e", "tell application \"loginwindow\" to «event aevtrrst»"])
            }
            PowerAction::ShutDown => {
                ("/usr/bin/osascript", vec!["-e", "tell application \"loginwindow\" to «event aevtrsdn»"])
            }
        };
        let mut c = std::process::Command::new(exe);
        c.args(args);
        super::spawn_detached(c, "power", here)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let session = std::env::var("XDG_SESSION_ID").unwrap_or_default();
        let (exe, args): (&str, Vec<&str>) = match action {
            PowerAction::Lock => ("loginctl", vec!["lock-session"]),
            PowerAction::SignOut if session.is_empty() => {
                return Err(crate::err::unsupported("power", here, "no login session id (XDG_SESSION_ID)"));
            }
            PowerAction::SignOut => ("loginctl", vec!["terminate-session", session.as_str()]),
            PowerAction::Sleep => ("systemctl", vec!["suspend"]),
            PowerAction::Restart => ("systemctl", vec!["reboot"]),
            PowerAction::ShutDown => ("systemctl", vec!["poweroff"]),
        };
        let mut c = std::process::Command::new(exe);
        c.args(args);
        super::spawn_detached(c, "power", here)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs() -> WinDirs {
        WinDirs {
            windows: PathBuf::from(r"C:\Windows"),
            system32: PathBuf::from(r"C:\Windows\System32"),
            aliases: Some(PathBuf::from(r"C:\Users\u\AppData\Local\Microsoft\WindowsApps")),
        }
    }

    #[test]
    fn windows_catalog_follows_what_is_installed() {
        let all = windows_tools(&dirs(), |_| true);
        let ids: Vec<&str> = all.iter().map(|t| t.id).collect();
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), ids.len(), "ids are unique");
        assert!(ids.contains(&"group-policy") && ids.contains(&"mobility-center"));
        let term = all.iter().find(|t| t.id == "terminal").unwrap();
        assert!(matches!(&term.how, How::Program { exe, .. } if exe.to_string_lossy().ends_with("wt.exe")));
        assert!(all.iter().find(|t| t.id == "terminal-admin").unwrap().always_elevated);
        // Settings pages never elevate; consoles do.
        assert!(!all.iter().find(|t| t.id == "settings").unwrap().elevate);
        assert!(all.iter().find(|t| t.id == "disk-management").unwrap().elevate);

        // Windows Home on a desktop: no gpedit / secpol / lusrmgr / Mobility Center / wt.
        let missing = ["gpedit.msc", "secpol.msc", "lusrmgr.msc", "mblctr.exe", "wt.exe"];
        let home = windows_tools(&dirs(), |p| {
            let p = p.to_string_lossy().to_ascii_lowercase();
            !missing.iter().any(|m| p.ends_with(m))
        });
        let ids: Vec<&str> = home.iter().map(|t| t.id).collect();
        for gone in ["group-policy", "local-security-policy", "local-users", "mobility-center"] {
            assert!(!ids.contains(&gone), "{gone}");
        }
        let term = home.iter().find(|t| t.id == "terminal").unwrap();
        assert!(matches!(&term.how, How::Program { exe, .. } if exe.to_string_lossy().ends_with("powershell.exe")));
    }

    #[test]
    fn macos_catalog_picks_the_installed_bundle() {
        let v = macos_tools(|p| !p.ends_with("System Settings.app"));
        let s = v.iter().find(|t| t.id == "settings").unwrap();
        assert_eq!(s.how, How::Bundle(PathBuf::from("/System/Applications/System Preferences.app")));
        assert!(v.iter().all(|t| !t.elevate));
    }

    #[test]
    fn linux_catalog_ids_are_unique() {
        let mut ids: Vec<&str> = LINUX_TOOLS.iter().map(|(id, _, _)| *id).collect();
        let n = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), n);
    }

    #[test]
    fn addresses_are_told_from_paths() {
        assert!(is_address("https://example.com"));
        assert!(is_address("ms-settings:about"));
        assert!(is_address("mailto:a@b.c"));
        assert!(!is_address(r"C:\Windows"));
        assert!(!is_address("C:"));
        assert!(!is_address("notepad"));
        assert!(!is_address("cmd /k echo a:b"));
        assert!(!is_address("1x:y"));
    }

    #[test]
    fn quotes_around_a_whole_path_come_off() {
        assert_eq!(unquote(r#""C:\Program Files""#), r"C:\Program Files");
        assert_eq!(unquote(r#""a" "b""#), r#""a" "b""#);
        assert_eq!(unquote("plain"), "plain");
    }

    #[test]
    fn words_split_like_a_shell() {
        assert_eq!(split_words(r#"gedit "a b.txt" 'c d' e\ f"#), ["gedit", "a b.txt", "c d", "e f"]);
        assert_eq!(split_words(r#"x "a\"b" '' "#), ["x", "a\"b", ""]);
        assert!(split_words("   ").is_empty());
        for w in ["plain", "a b", "it's", ""] {
            assert_eq!(split_words(&quote_word(w)), [w]);
        }
    }

    #[test]
    fn shell_syntax_is_spotted_outside_quotes() {
        assert!(has_shell_syntax("ls | less"));
        assert!(has_shell_syntax("echo $HOME"));
        assert!(has_shell_syntax("a && b"));
        assert!(!has_shell_syntax("gedit 'a|b'"));
        assert!(!has_shell_syntax("gedit notes.txt"));
        assert!(!has_shell_syntax(r"echo a\|b"));
    }

    #[test]
    fn empty_line_is_refused() {
        assert_eq!(run_line("   ", false).unwrap_err().kind, FsErrorKind::InvalidName);
    }

    #[test]
    fn a_folder_comes_back_to_the_caller() {
        let dir = tempfile::tempdir().unwrap();
        let line = format!("\"{}\"", dir.path().display());
        assert_eq!(run_line(&line, false).unwrap(), RunOutcome::Folder(dir.path().to_path_buf()));
    }

    #[test]
    fn unknown_programs_say_so() {
        let e = run_line("soyuz-no-such-program-xyz --flag", false).unwrap_err();
        assert_eq!(e.kind, FsErrorKind::NotFound);
        assert!(e.message.contains("soyuz-no-such-program-xyz"), "{}", e.message);
    }

    #[test]
    fn power_commands_on_offer() {
        let v = power_actions();
        assert!(v.contains(&PowerAction::Lock) && v.contains(&PowerAction::ShutDown));
        assert!(PowerAction::Restart.ends_session() && !PowerAction::Lock.ends_session());
    }
}
