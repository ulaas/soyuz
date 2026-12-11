//! Launching files and applications. All spawning goes through `std::process::Command`
//! (kernel32 `CreateProcessW` under the hood on Windows; `CommandExt::raw_arg` /
//! `creation_flags` where needed). No shell execution APIs are used in this process.
//!
//! * Windows: registry association chain → `CreateProcessW` (also for `.url` schemes);
//!   Store apps start through their app execution alias. A Store / `DelegateExecute`
//!   (COM-only) default is handed to `explorer.exe` (its own process; [`OpenOptions`]),
//!   else to the first registered program; unresolvable shortcuts fail with an error.
//! * Linux/BSD: no `xdg-open` / `gio`: shared-mime-info type detection, `mimeapps.list`
//!   and `.desktop` resolution, then the entry is launched directly (D-Bus activation,
//!   `Exec=`, terminal wrapping); the OpenURI portal inside Flatpak / Snap;
//!   `org.freedesktop.FileManager1` for "show in folder" (see `linux`).
//! * macOS: LaunchServices (`LSOpenFromURLSpec`, `LSCopyApplicationURLsForURL`) and
//!   `NSWorkspace` for Finder reveal; no `open` process (see `macos`).

mod installed;
pub(crate) mod linux;
pub(crate) mod lnk;
mod macos;
mod store_apps;
mod system_tools;
mod terminals;
mod windows;

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use soyuz_core::{FsError, FsResult};

use crate::err;

pub use installed::{InstalledApp, installed_apps, launch_app};
pub use system_tools::{
    PowerAction, RunOutcome, SystemTool, ToolGroup, known_tool_ids, launch_tool, power, power_actions, run_line,
    system_tools,
};
pub use terminals::{DIR_PLACEHOLDER, ExternalTerminal, expand_args, external_terminals};

/// An application that can open a file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppInfo {
    pub id: String,
    pub name: String,
    pub exec: PathBuf,
    /// May contain `"%1"` (replaced by the file path; appended when absent). On Windows the
    /// entries are raw command-line fragments (registry commands keep their own quoting).
    pub args: Vec<String>,
    pub icon: Option<PathBuf>,
    /// `false` for UWP / DelegateExecute associations.
    pub launchable: bool,
}

/// How [`open_default_with`] opens a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenOptions {
    /// Windows: a file whose default app is a Store (UWP / COM-only) app that cannot be
    /// started directly is handed to `explorer.exe`, which opens it in that app; off = the
    /// first registered program that can be started. Ignored elsewhere.
    pub store_apps_via_explorer: bool,
    /// Windows: a program whose manifest asks for administrator rights starts through the
    /// UAC prompt (as [`run_elevated`]) instead of failing with "requires elevation".
    /// Ignored elsewhere.
    pub elevate_when_required: bool,
}

impl Default for OpenOptions {
    fn default() -> Self {
        OpenOptions { store_apps_via_explorer: true, elevate_when_required: true }
    }
}

/// Open with the default application.
pub fn open_default(path: &Path) -> FsResult<()> {
    open_default_with(path, &OpenOptions::default())
}

/// [`open_default`] with explicit [`OpenOptions`].
pub fn open_default_with(path: &Path, opts: &OpenOptions) -> FsResult<()> {
    #[cfg(windows)]
    {
        windows::open_default(path, opts)
    }
    #[cfg(not(windows))]
    let _ = opts;
    #[cfg(target_os = "macos")]
    {
        macos::open_default(path)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        linux::open_default(path)
    }
}

/// Whether `path` is a native program to run instead of a document to open: on Linux /
/// BSD an executable ELF binary or AppImage (scripts and shared libraries are not).
/// Reads the file's header, so call it off the UI thread. Always `false` on Windows and
/// macOS, where programs already start through [`open_default`].
pub fn is_runnable_binary(path: &Path) -> bool {
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        linux::is_runnable_binary(path)
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

/// Run a program found by [`is_runnable_binary`] as a detached process, in its own folder.
pub fn run_binary(path: &Path) -> FsResult<()> {
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        linux::run_binary(path)
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        Err(FsError::with_message(
            soyuz_core::FsErrorKind::Unsupported,
            "run",
            Some(path),
            "programs start through open_default on this platform",
        ))
    }
}

/// Open a URL (`https:`, `mailto:`, `file:` …) with the application registered for its
/// scheme. Linux / BSD: `x-scheme-handler/<scheme>` (the OpenURI portal when sandboxed);
/// macOS: LaunchServices; Windows: `file:` URLs open the file with its default app, other
/// schemes start the program registered for them (the user's choice, then `HKCR\<scheme>`).
pub fn open_url(url: &str) -> FsResult<()> {
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        linux::open_url(url)
    }
    #[cfg(target_os = "macos")]
    {
        macos::open_url(url)
    }
    #[cfg(windows)]
    {
        match url.strip_prefix("file:///") {
            Some(rest) => open_default(&linux::uri::path_from_bytes(linux::uri::percent_decode(rest))),
            None => windows::open_url(url, Path::new(url)),
        }
    }
}

/// Open several files with one application (one process when the application takes
/// several files, else one per file).
pub fn open_with_many(paths: &[PathBuf], app: &AppInfo) -> FsResult<()> {
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        linux::open_with_many(paths, app)
    }
    #[cfg(target_os = "macos")]
    {
        macos::open_with_many(paths, app)
    }
    #[cfg(windows)]
    {
        paths.iter().try_for_each(|p| open_with(p, app))
    }
}

/// The application [`open_default`] would use for `path` (Linux / BSD / macOS; `None` on
/// Windows or when nothing is associated).
pub fn default_app_for(path: &Path) -> Option<AppInfo> {
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        linux::default_app_for(path)
    }
    #[cfg(target_os = "macos")]
    {
        macos::default_app_for(path)
    }
    #[cfg(windows)]
    {
        let _ = path;
        None
    }
}

/// The MIME type of `path` from the shared-mime-info database (names, then content
/// sniffing; directories are `inode/directory`). Linux / BSD only; `None` elsewhere.
pub fn mime_type(path: &Path) -> Option<String> {
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        linux::mime_of(path)
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        let _ = path;
        None
    }
}

/// The file of a freedesktop icon-theme icon (`org.gnome.TextEditor`, `folder`, or an
/// absolute path) at `size` logical px and `scale`, from the user's icon theme, its
/// parents, `hicolor` and `pixmaps`. PNG, SVG or XPM; Linux / BSD only.
pub fn icon_path(name: &str, size: u32, scale: u32) -> Option<PathBuf> {
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        linux::icon_path(name, size, scale)
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        let _ = (name, size, scale);
        None
    }
}

/// The theme icon file for a MIME type (`text/x-csrc` → `text-x-csrc`, its generic
/// icon, …). Linux / BSD only.
pub fn mime_icon_path(mime: &str, size: u32, scale: u32) -> Option<PathBuf> {
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        linux::mime_icon_path(mime, size, scale)
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        let _ = (mime, size, scale);
        None
    }
}

/// Whether a desktop file manager (other than this process) answers
/// `org.freedesktop.FileManager1` on the session bus, i.e. whether [`reveal_in_system`]
/// can select the item. Linux only; blocks for at most a few seconds (background thread).
pub fn system_file_manager_available() -> bool {
    #[cfg(target_os = "linux")]
    {
        linux::file_manager1_available()
    }
    #[cfg(not(target_os = "linux"))]
    {
        cfg!(any(windows, target_os = "macos"))
    }
}

/// The local path of a `file://` URI (percent-decoded, non-UTF-8 safe; scheme matched
/// case-insensitively); `None` for other schemes / remote hosts. Windows: `file:///C:/x`
/// → `C:\x` and `file://host/share/x` → `\\host\share\x`. For command-line arguments received through a desktop
/// entry's `%U` (`soyuz.desktop` uses `Exec=soyuz %U`).
pub fn path_from_file_uri(uri: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        linux::uri::uri_to_windows_path(uri).map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        linux::uri::uri_to_path(uri)
    }
}

/// The `file://` URI of a local path (percent-encoded).
pub fn file_uri(path: &Path) -> String {
    linux::uri::file_uri(path)
}

/// An activation token (Wayland `xdg_activation_v1` / X11 startup id) to hand to the next
/// application launched from here, so it may take focus. Single use; Linux / BSD only.
pub fn set_activation_token(token: Option<String>) {
    #[cfg(not(any(windows, target_os = "macos")))]
    linux::set_activation_token(token);
    #[cfg(any(windows, target_os = "macos"))]
    let _ = token;
}

/// Open `path` with a specific application (from [`apps_for`] or user-defined).
pub fn open_with(path: &Path, app: &AppInfo) -> FsResult<()> {
    #[cfg(windows)]
    {
        windows::open_with(path, app)
    }
    #[cfg(target_os = "macos")]
    {
        macos::open_with_many(&[path.to_path_buf()], app)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        linux::open_with_many(&[path.to_path_buf()], app)
    }
}

/// Spawn `app.exec` with `app.args`, substituting the file for `%1 %L %f %F %u %U`
/// (appended when no placeholder occurs).
#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn open_with_generic(path: &Path, app: &AppInfo) -> FsResult<()> {
    crate::list::stat(path, true).map_err(|e| FsError { op: "open_with".into(), ..e })?;
    let mut cmd = Command::new(&app.exec);
    let p = path.to_string_lossy();
    let mut substituted = false;
    for a in &app.args {
        if let Some(r) = substitute_placeholders(a, &p) {
            substituted = true;
            cmd.arg(r);
        } else {
            cmd.arg(a);
        }
    }
    if !substituted {
        cmd.arg(path);
    }
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        cmd.current_dir(dir);
    }
    spawn_detached(cmd, "open_with", path)
}

/// `arg` with every `%1 %L %f %F %u %U` replaced by `path` in a single pass (a path that
/// itself contains e.g. `%U` is inserted verbatim, never substituted again); `None` when
/// `arg` has no placeholder.
#[cfg_attr(windows, allow(dead_code))]
fn substitute_placeholders(arg: &str, path: &str) -> Option<String> {
    let mut out = String::with_capacity(arg.len() + path.len());
    let mut found = false;
    let mut rest = arg;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.chars().next() {
            Some('1' | 'L' | 'f' | 'F' | 'u' | 'U') => {
                out.push_str(path);
                found = true;
                rest = &after[1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    found.then_some(out)
}

/// Applications registered for `path`'s type (default first). macOS: every LaunchServices
/// role, `exec` is the `.app` bundle.
pub fn apps_for(path: &Path) -> Vec<AppInfo> {
    #[cfg(windows)]
    {
        windows::apps_for(path)
    }
    #[cfg(target_os = "macos")]
    {
        macos::apps_for(path)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        linux::apps_for(path)
    }
}

/// Spawn and reap in the background so no zombie is left behind on unix. On unix the
/// child gets its own process group (no signals from our terminal / group reach it) and
/// no stdin.
pub(crate) fn spawn_detached(mut cmd: Command, op: &'static str, path: &Path) -> FsResult<()> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0).stdin(std::process::Stdio::null());
    }
    match cmd.spawn() {
        Ok(mut child) => std::thread::Builder::new()
            .name("soyuz-reap".into())
            .spawn(move || {
                let _ = child.wait();
            })
            .map(drop)
            .map_err(err::map(op, path)),
        Err(e) => {
            let mut fe = err::io(op, path, e);
            if fe.kind == soyuz_core::FsErrorKind::NotFound {
                fe.message = format!("program not found: {}", cmd.get_program().to_string_lossy());
            }
            Err(fe)
        }
    }
}

/// Open an external terminal in `dir`: `preferred` (`[terminal] external`: an executable
/// name / path, may carry arguments on Linux; empty or `auto` = the system's own) with
/// `args` (`[terminal] external_args`, `{dir}` = the folder; empty = the terminal's own
/// working-directory flag when it is a known one, else it is started in the folder).
/// * Windows: `preferred` alone (its failure is reported); automatic: Windows Terminal,
///   then PowerShell 7, Windows PowerShell, Command Prompt.
/// * Linux / BSD: `preferred`, `xdg-terminal-exec`, `$TERMINAL`, then the known emulators
///   (ptyxis, kgx, gnome-terminal, konsole, …) with their working-directory flag.
/// * macOS: `preferred` as an app bundle (path or name) or program, else Terminal.app, via
///   LaunchServices.
pub fn open_terminal_at(dir: &Path, preferred: Option<&str>, args: &[String]) -> FsResult<()> {
    let dir_plain = crate::path::strip_verbatim(dir);
    let dir = dir_plain.as_path();
    let preferred = preferred.map(str::trim).filter(|p| !p.is_empty() && !p.eq_ignore_ascii_case("auto"));
    // The user's own arguments: that program with exactly those, on every OS.
    if let Some(program) = preferred
        && !args.is_empty()
    {
        let expanded = expand_args(args, dir);
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let mut argv: Vec<std::ffi::OsString> = program.split_whitespace().map(Into::into).collect();
            argv.extend(expanded.into_iter().map(Into::into));
            return linux::spawn_terminal(&argv, dir);
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        {
            let mut c = Command::new(program);
            c.args(expanded).current_dir(dir);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                c.creation_flags(CREATE_NEW_CONSOLE);
            }
            return spawn_detached(c, "open_terminal", dir);
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::open_terminal_at(dir, preferred)
    }
    #[cfg(target_os = "macos")]
    {
        macos::open_terminal_at(dir, preferred)
    }
    #[cfg(not(unix))]
    {
        let mut candidates: Vec<Command> = Vec::new();
        #[cfg(windows)]
        if let Some(p) = preferred {
            use std::os::windows::process::CommandExt;
            // The chosen terminal, with its own working-directory flag when it has one. A
            // console program (pwsh, cmd) gets a window of its own.
            let mut c = Command::new(p);
            c.args(expand_args(terminals::windows_dir_args(p).unwrap_or_default(), dir));
            c.current_dir(dir).creation_flags(CREATE_NEW_CONSOLE);
            return spawn_detached(c, "open_terminal", dir);
        }
        #[cfg(not(windows))]
        if let Some(p) = preferred {
            let mut c = Command::new(p);
            c.current_dir(dir);
            candidates.push(c);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let mut wt = Command::new("wt.exe");
            wt.arg("-d").arg(dir).current_dir(dir);
            candidates.push(wt);
            for exe in ["pwsh.exe", "powershell.exe", "cmd.exe"] {
                let mut c = Command::new(exe);
                c.current_dir(dir).creation_flags(CREATE_NEW_CONSOLE);
                candidates.push(c);
            }
        }
        let mut last_err = None;
        for cmd in candidates {
            match spawn_detached(cmd, "open_terminal", dir) {
                Ok(()) => return Ok(()),
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap_or_else(|| FsError::unsupported("open_terminal", Some(dir))))
    }
}

/// A console program started with this flag gets a console window of its own.
#[cfg(windows)]
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

/// Quote `s` as a PowerShell single-quoted string literal. PowerShell treats the
/// typographic quotes `‘ ’ ‚ ‛` exactly like `'`, so every one of them is doubled too;
/// nothing else is special inside single quotes (no `$`, backtick or subexpression).
pub fn powershell_quote(s: &str) -> String {
    let mut q = String::with_capacity(s.len() + 2);
    q.push('\'');
    for c in s.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            q.push(c);
        }
        q.push(c);
    }
    q.push('\'');
    q
}

/// Encode a script for `powershell.exe -EncodedCommand` (base64 of UTF-16LE). This keeps
/// the script away from both the CRT and PowerShell's own command-line parsing.
pub fn powershell_encoded_command(script: &str) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Quote one argument for a Windows command line as the MSVC CRT /
/// `CommandLineToArgvW` parse it (backslashes before a `"` are doubled).
pub fn windows_quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\u{b}', '"']) {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// `path` ready to sit right before a closing `"`: its trailing backslashes are doubled. As
/// written, a volume root would read as `D:` plus an escaped quote that swallows the next
/// arguments.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn windows_before_quote(path: &str) -> String {
    let trailing = path.len() - path.trim_end_matches('\\').len();
    format!("{path}{}", "\\".repeat(trailing))
}

/// `path` as an `explorer.exe` argument. It splits on commas outside quotes, so paths stay
/// quoted; a volume root has no quotes to get wrong when it has no spaces either.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn explorer_path_arg(path: &str) -> String {
    if path.ends_with('\\') { windows_quote_arg(path) } else { format!("\"{path}\"") }
}

/// The arguments of `cmd.exe` running the script `path`. `%` in the name would expand as a
/// variable (`50%OFF%.bat`): `%%cd:~,%` is the form that comes out as a plain `%`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn batch_command_line(path: &str) -> String {
    format!("/e:ON /v:OFF /d /c \"\"{}\"\"", path.replace('%', "%%cd:~,%"))
}

/// The `Start-Process -Verb RunAs` script for [`run_elevated`]. `-ArgumentList` gets one
/// pre-quoted command-line string (Start-Process joins list items with bare spaces, which
/// would split arguments containing spaces).
#[cfg_attr(not(windows), allow(dead_code))]
fn elevate_script(exe: &str, args: &[String]) -> String {
    let line: Vec<String> = args.iter().map(|a| windows_quote_arg(a)).collect();
    elevate_script_raw(exe, &line.join(" "), None)
}

/// [`elevate_script`] with an already quoted command-line string (registry commands,
/// shortcut arguments) and the working folder of the elevated process.
#[cfg_attr(not(windows), allow(dead_code))]
fn elevate_script_raw(exe: &str, raw_args: &str, cwd: Option<&str>) -> String {
    let mut script = format!("Start-Process -Verb RunAs -FilePath {}", powershell_quote(exe));
    if !raw_args.is_empty() {
        script.push_str(&format!(" -ArgumentList {}", powershell_quote(raw_args)));
    }
    if let Some(dir) = cwd {
        script.push_str(&format!(" -WorkingDirectory {}", powershell_quote(dir)));
    }
    script
}

/// Run `exe` elevated (UAC prompt via an external `powershell Start-Process -Verb RunAs`
/// on Windows, `pkexec` on Linux). `Unsupported` on macOS: there is no supported
/// non-deprecated way to start an elevated process without a privileged helper tool
/// (`AuthorizationExecuteWithPrivileges` is deprecated); use `sudo` in a terminal.
pub fn run_elevated(exe: &Path, args: &[String]) -> FsResult<()> {
    #[cfg(windows)]
    {
        let script = elevate_script(&crate::path::strip_verbatim(exe).to_string_lossy(), args);
        spawn_elevate_script(&script, exe)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let argv = linux::elevate_argv(exe, args, |k| std::env::var_os(k));
        let mut c = Command::new(&argv[0]);
        c.args(&argv[1..]);
        spawn_detached(c, "run_elevated", exe)
    }
    #[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
    {
        let _ = args;
        Err(err::unsupported("run_elevated", exe, "elevation is not supported on this platform"))
    }
}

/// [`run_elevated`] with a raw (already quoted) argument string, in `cwd`: the fallback
/// for programs whose manifest asks for administrator rights (`CreateProcessW` fails with
/// `ERROR_ELEVATION_REQUIRED`; `[open] elevate_when_required`).
#[cfg(windows)]
pub(crate) fn run_elevated_raw(exe: &Path, raw_args: &str, cwd: Option<&Path>) -> FsResult<()> {
    let cwd = cwd.filter(|d| d.is_dir()).map(|d| crate::path::strip_verbatim(d).to_string_lossy().into_owned());
    let script = elevate_script_raw(&crate::path::strip_verbatim(exe).to_string_lossy(), raw_args, cwd.as_deref());
    spawn_elevate_script(&script, exe)
}

/// [`run_elevated`] as a waitable child: the returned process is the launcher, which exits
/// 0 once the elevated program started and 1 when the prompt was declined (or the start
/// failed). Windows only (the elevated helper of [`crate::elevate`]); `Unsupported` elsewhere.
pub fn spawn_elevated_child(exe: &Path, args: &[String]) -> FsResult<std::process::Child> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let script = elevated_child_script(&crate::path::strip_verbatim(exe).to_string_lossy(), args);
        let mut c = Command::new("powershell.exe");
        c.args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-EncodedCommand"])
            .arg(powershell_encoded_command(&script))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        c.spawn().map_err(err::map("run_elevated", exe))
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        Err(err::unsupported("run_elevated", exe, "a waitable elevated launcher exists only on Windows"))
    }
}

/// The script of [`spawn_elevated_child`]: `Start-Process -Verb RunAs …`, exit code 1 when
/// it failed (a declined prompt is an error of `Start-Process`).
#[cfg_attr(not(windows), allow(dead_code))]
fn elevated_child_script(exe: &str, args: &[String]) -> String {
    format!("{}; if (-not $?) {{ exit 1 }}", elevate_script(exe, args))
}

#[cfg(windows)]
fn spawn_elevate_script(script: &str, exe: &Path) -> FsResult<()> {
    let mut c = Command::new("powershell.exe");
    c.args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-EncodedCommand"])
        .arg(powershell_encoded_command(script));
    spawn_detached(c, "run_elevated", exe)
}

/// `explorer.exe /select,`; macOS: `NSWorkspace activateFileViewerSelectingURLs`; Linux / BSD: `org.freedesktop.FileManager1`
/// `ShowItems`, else the parent folder with the default folder handler (never Soyuz).
pub fn reveal_in_system(path: &Path) -> FsResult<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("explorer.exe");
        let p = crate::path::strip_verbatim(&crate::path::normalize(path));
        c.raw_arg(format!("/select,{}", explorer_path_arg(&p.to_string_lossy())));
        spawn_detached(c, "reveal", path)
    }
    #[cfg(target_os = "macos")]
    {
        macos::reveal(path)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        linux::reveal(path)
    }
}

/// Target of a Windows `.lnk` (MS-SHLLINK parser, any OS) / `.desktop` `Exec=` or `URL=`
/// (unix); a Finder alias (macOS, bookmark data); other files → `None`.
pub fn shortcut_target(path: &Path) -> FsResult<Option<PathBuf>> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "lnk" => match lnk::resolve(path) {
            Ok((target, _)) => Ok(target),
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => Ok(None),
            Err(e) => Err(err::io("shortcut_target", path, e)),
        },
        "desktop" if cfg!(unix) => linux::desktop_target(path).map_err(err::map("shortcut_target", path)),
        #[cfg(target_os = "macos")]
        _ => Ok(macos::alias_target(path)),
        #[cfg(not(target_os = "macos"))]
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevated_child_script_fails_when_start_process_fails() {
        let s = elevated_child_script(r"C:\Soyuz\soyuz.exe", &["--elevated-helper".into(), "--parent".into()]);
        assert!(s.starts_with("Start-Process -Verb RunAs -FilePath 'C:\\Soyuz\\soyuz.exe'"), "{s}");
        assert!(s.contains("-ArgumentList '--elevated-helper --parent'"), "{s}");
        assert!(s.ends_with("; if (-not $?) { exit 1 }"), "{s}");
    }

    #[test]
    fn trailing_backslashes_survive_a_closing_quote() {
        assert_eq!(windows_before_quote(r"C:\a b"), r"C:\a b");
        assert_eq!(windows_before_quote(r"D:\"), r"D:\\");
        assert_eq!(explorer_path_arg(r"C:\a,b.txt"), r#""C:\a,b.txt""#);
        assert_eq!(explorer_path_arg(r"D:\"), r"D:\");
    }

    #[test]
    fn percent_signs_in_a_script_name_are_escaped() {
        assert_eq!(batch_command_line(r"C:\x\a.bat"), r#"/e:ON /v:OFF /d /c ""C:\x\a.bat"""#);
        assert_eq!(batch_command_line(r"C:\50%OFF%.bat"), r#"/e:ON /v:OFF /d /c ""C:\50%%cd:~,%OFF%%cd:~,%.bat"""#);
    }

    /// `cmd.exe` really runs a script whose name holds a variable, instead of expanding it.
    #[cfg(windows)]
    #[test]
    fn a_batch_file_with_percent_signs_runs() {
        use std::os::windows::process::CommandExt;
        let d = tempfile::tempdir().unwrap();
        let script = d.path().join("50%PATH%x.bat");
        std::fs::write(&script, "@echo ran> \"%~dp0marker.txt\"\r\n").unwrap();
        let status = Command::new("cmd.exe").raw_arg(batch_command_line(&script.to_string_lossy())).status().unwrap();
        assert!(status.success(), "{status:?}");
        assert!(d.path().join("marker.txt").exists(), "the script did not run");
    }

    #[test]
    fn placeholders_are_substituted_in_one_pass() {
        let sub = |a: &str, p: &str| substitute_placeholders(a, p);
        assert_eq!(sub("%f", "/t/100%Ugly.txt").as_deref(), Some("/t/100%Ugly.txt"));
        assert_eq!(sub("--file=%U", "C:\\a%L%f%1.txt").as_deref(), Some("--file=C:\\a%L%f%1.txt"));
        assert_eq!(sub("%1 and %L", "x").as_deref(), Some("x and x"));
        assert_eq!(sub("100%", "x"), None);
        assert_eq!(sub("--no-placeholder %d", "x"), None);
        assert_eq!(sub("50%%f", "x").as_deref(), Some("50%x"));
    }

    #[test]
    fn powershell_quoting_covers_typographic_quotes() {
        assert_eq!(powershell_quote("a b"), "'a b'");
        assert_eq!(powershell_quote("it's"), "'it''s'");
        assert_eq!(powershell_quote("it’s"), "'it’’s'");
        assert_eq!(powershell_quote("‘x‛‚"), "'‘‘x‛‛‚‚'");
        assert_eq!(powershell_quote("$(calc) `n"), "'$(calc) `n'");
        assert_eq!(powershell_quote(""), "''");
    }

    #[test]
    fn encoded_command_is_utf16le_base64() {
        assert_eq!(powershell_encoded_command("dir"), "ZABpAHIA");
        assert_eq!(powershell_encoded_command(""), "");
        assert_eq!(powershell_encoded_command("a"), "YQA=");
    }

    #[test]
    fn windows_arg_quoting() {
        assert_eq!(windows_quote_arg("plain"), "plain");
        assert_eq!(windows_quote_arg(""), "\"\"");
        assert_eq!(windows_quote_arg("a b"), "\"a b\"");
        assert_eq!(windows_quote_arg(r"C:\a b\"), r#""C:\a b\\""#);
        assert_eq!(windows_quote_arg(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(windows_quote_arg(r#"a\"b c"#), r#""a\\\"b c""#);
    }

    #[test]
    fn elevate_script_quotes_hostile_names() {
        let s = elevate_script(r"C:\it’s; calc ‘.exe", &["a b".into(), "x’;calc;’".into()]);
        assert_eq!(
            s,
            "Start-Process -Verb RunAs -FilePath 'C:\\it’’s; calc ‘‘.exe' -ArgumentList '\"a b\" x’’;calc;’’'"
        );
    }

    #[test]
    fn elevate_script_keeps_raw_arguments_and_folder() {
        let s = elevate_script_raw(r"C:\Tools\setup.exe", r#"/S "C:\it’s here""#, Some(r"C:\Tools"));
        assert_eq!(
            s,
            r#"Start-Process -Verb RunAs -FilePath 'C:\Tools\setup.exe' -ArgumentList '/S "C:\it’’s here"' -WorkingDirectory 'C:\Tools'"#
        );
        assert_eq!(elevate_script_raw("a.exe", "", None), "Start-Process -Verb RunAs -FilePath 'a.exe'");
    }

    #[test]
    fn shortcut_targets() {
        let d = tempfile::tempdir().unwrap();
        let l = d.path().join("app.lnk");
        std::fs::write(&l, lnk::tests::sample_lnk(r"C:\Tools\app.exe", "")).unwrap();
        assert_eq!(shortcut_target(&l).unwrap(), Some(PathBuf::from(r"C:\Tools\app.exe")));
        let junk = d.path().join("junk.lnk");
        std::fs::write(&junk, b"garbage").unwrap();
        assert_eq!(shortcut_target(&junk).unwrap(), None);
        assert_eq!(shortcut_target(&d.path().join("plain.txt")).unwrap(), None);
        assert!(shortcut_target(&d.path().join("missing.lnk")).is_err());
    }

    #[test]
    fn open_missing_file_fails_cleanly() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("missing.txt");
        assert_eq!(open_default(&p).unwrap_err().kind, soyuz_core::FsErrorKind::NotFound);
        let app = AppInfo {
            id: "x".into(),
            name: "x".into(),
            exec: PathBuf::from("definitely-not-a-program-soyuz"),
            args: vec![],
            icon: None,
            launchable: true,
        };
        std::fs::write(&p, b"x").unwrap();
        assert!(open_with(&p, &app).is_err());
    }
}
