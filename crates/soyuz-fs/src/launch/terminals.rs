//! The external terminal programs installed on this machine (Settings → Terminal →
//! External terminal), and how each one is told which folder to open.
//!
//! Windows knows its terminals from a table ([`WINDOWS`]: program, where it installs, its
//! working-directory arguments); Linux / BSD from the emulator table in `linux`; macOS from
//! the usual app bundles. A program that is in no table is simply started in the folder.

use std::path::{Path, PathBuf};

/// A terminal program found on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalTerminal {
    /// Shown name (`Windows Terminal`, `WezTerm`).
    pub label: String,
    /// The `[terminal] external` value that selects it: the bare program name when it is
    /// on `PATH`, else its full path (macOS: the app name).
    pub program: String,
    /// Where it was found.
    pub path: PathBuf,
}

/// `{dir}` in an argument stands for the folder to open.
pub const DIR_PLACEHOLDER: &str = "{dir}";

/// `args` with every `{dir}` replaced by `dir`.
pub fn expand_args(args: &[impl AsRef<str>], dir: &Path) -> Vec<String> {
    let dir = dir.to_string_lossy();
    args.iter().map(|a| a.as_ref().replace(DIR_PLACEHOLDER, &dir)).collect()
}

/// A Windows terminal: its name, the program name that selects it, where it installs
/// (relative to the program-files folders) and its working-directory arguments (empty:
/// it opens in the folder it is started in).
#[cfg_attr(not(windows), allow(dead_code))]
struct WinTerm {
    label: &'static str,
    program: &'static str,
    installs: &'static [&'static str],
    args: &'static [&'static str],
}

#[cfg_attr(not(windows), allow(dead_code))]
const WINDOWS: &[WinTerm] = &[
    WinTerm { label: "Windows Terminal", program: "wt", installs: &[], args: &["-d", DIR_PLACEHOLDER] },
    WinTerm { label: "Beacon", program: "beacon", installs: &[r"Beacon\beacon.exe"], args: &[] },
    WinTerm {
        label: "WezTerm",
        program: "wezterm-gui",
        installs: &[r"WezTerm\wezterm-gui.exe"],
        args: &["start", "--cwd", DIR_PLACEHOLDER],
    },
    WinTerm {
        label: "Alacritty",
        program: "alacritty",
        installs: &[r"Alacritty\alacritty.exe"],
        args: &["--working-directory", DIR_PLACEHOLDER],
    },
    WinTerm { label: "Git Bash", program: "git-bash", installs: &[r"Git\git-bash.exe"], args: &["--cd={dir}"] },
    WinTerm {
        label: "ConEmu",
        program: "ConEmu64",
        installs: &[r"ConEmu\ConEmu64.exe"],
        args: &["-Dir", DIR_PLACEHOLDER],
    },
    WinTerm { label: "PowerShell 7", program: "pwsh", installs: &[r"PowerShell\7\pwsh.exe"], args: &[] },
    WinTerm { label: "Windows PowerShell", program: "powershell", installs: &[], args: &[] },
    WinTerm { label: "Command Prompt", program: "cmd", installs: &[], args: &[] },
];

/// Where Windows programs are looked for (injectable for tests).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) struct WinEnv<'a> {
    pub is_file: &'a dyn Fn(&Path) -> bool,
    /// `PATH`, plus the app execution aliases folder (`wt.exe`).
    pub path_dirs: Vec<PathBuf>,
    /// `%ProgramFiles%`, `%ProgramFiles(x86)%`, `%LOCALAPPDATA%\Programs`.
    pub program_files: Vec<PathBuf>,
}

/// The terminals of [`WINDOWS`] that are installed, in table order.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn windows_terminals(env: &WinEnv<'_>) -> Vec<ExternalTerminal> {
    let mut out = Vec::new();
    for t in WINDOWS {
        let exe = format!("{}.exe", t.program);
        let on_path = env.path_dirs.iter().map(|d| d.join(&exe)).find(|p| (env.is_file)(p));
        let installed = || {
            env.program_files.iter().flat_map(|d| t.installs.iter().map(move |i| d.join(i))).find(|p| (env.is_file)(p))
        };
        if let Some(path) = on_path {
            out.push(ExternalTerminal { label: t.label.into(), program: t.program.into(), path });
        } else if let Some(path) = installed() {
            out.push(ExternalTerminal { label: t.label.into(), program: path.display().to_string(), path });
        }
    }
    out
}

/// The working-directory arguments of the Windows terminal `program` (a name or path,
/// with or without `.exe`, any letter case); `None` for a program that is in no table.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn windows_dir_args(program: &str) -> Option<&'static [&'static str]> {
    // Split by hand: a Windows path must also be understood when the tests run elsewhere.
    let file = program.trim().rsplit(['\\', '/']).next().unwrap_or_default().to_ascii_lowercase();
    let stem = file.strip_suffix(".exe").unwrap_or(&file);
    // `wezterm.exe` is WezTerm's console launcher: same arguments as the GUI program.
    let stem = if stem == "wezterm" { "wezterm-gui" } else { stem };
    WINDOWS.iter().find(|t| t.program.eq_ignore_ascii_case(stem)).map(|t| t.args)
}

/// The terminal programs installed on this machine, best known first. Reads the disk
/// (inside Flatpak: asks the host): call it off the UI thread.
pub fn external_terminals() -> Vec<ExternalTerminal> {
    #[cfg(windows)]
    {
        let var = |n: &str| std::env::var_os(n).map(PathBuf::from);
        let mut path_dirs: Vec<PathBuf> =
            std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
        let mut program_files: Vec<PathBuf> =
            ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"].iter().filter_map(|n| var(n)).collect();
        if let Some(local) = var("LOCALAPPDATA") {
            path_dirs.push(local.join(r"Microsoft\WindowsApps"));
            program_files.push(local.join("Programs"));
        }
        if let Some(root) = var("SystemRoot") {
            path_dirs.push(root.join("System32"));
            path_dirs.push(root.join(r"System32\WindowsPowerShell\v1.0"));
        }
        program_files.dedup();
        windows_terminals(&WinEnv { is_file: &|p| p.is_file(), path_dirs, program_files })
    }
    #[cfg(target_os = "macos")]
    {
        ["Terminal", "iTerm", "Ghostty", "WezTerm", "kitty", "Alacritty", "Warp", "Beacon"]
            .iter()
            .filter_map(|name| {
                super::macos::find_app(name).map(|path| ExternalTerminal {
                    label: (*name).into(),
                    program: (*name).into(),
                    path,
                })
            })
            .collect()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        super::linux::installed_terminals()
            .into_iter()
            .map(|(name, path)| ExternalTerminal { label: linux_label(&name), program: name, path })
            .collect()
    }
    #[cfg(not(any(windows, unix)))]
    {
        Vec::new()
    }
}

/// The shown name of a Linux terminal emulator by program name.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
fn linux_label(name: &str) -> String {
    match name {
        "ptyxis" => "Ptyxis",
        "kgx" => "GNOME Console",
        "gnome-terminal" => "GNOME Terminal",
        "konsole" => "Konsole",
        "xfce4-terminal" => "Xfce Terminal",
        "alacritty" => "Alacritty",
        "ghostty" => "Ghostty",
        "wezterm" => "WezTerm",
        "beacon" => "Beacon",
        "xterm" => "XTerm",
        other => other,
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dir_placeholder_is_replaced_everywhere() {
        let dir = Path::new("/home/u/My Files");
        assert_eq!(
            expand_args(&["--cwd", "{dir}", "--title={dir}!", "-x"], dir),
            ["--cwd", "/home/u/My Files", "--title=/home/u/My Files!", "-x"]
        );
        assert!(expand_args(&[] as &[&str], dir).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn windows_terminals_prefer_path_and_fall_back_to_install_folders() {
        let files = [
            PathBuf::from(r"C:\bin\wt.exe"),
            PathBuf::from(r"C:\bin\beacon.exe"),
            PathBuf::from(r"C:\Program Files\WezTerm\wezterm-gui.exe"),
            PathBuf::from(r"C:\bin\cmd.exe"),
        ];
        let is_file = |p: &Path| files.iter().any(|f| f == p);
        let env = WinEnv {
            is_file: &is_file,
            path_dirs: vec![PathBuf::from(r"C:\bin")],
            program_files: vec![PathBuf::from(r"C:\Program Files")],
        };
        let found = windows_terminals(&env);
        let got: Vec<(&str, &str)> = found.iter().map(|t| (t.label.as_str(), t.program.as_str())).collect();
        assert_eq!(
            got,
            [
                ("Windows Terminal", "wt"),
                ("Beacon", "beacon"),
                ("WezTerm", r"C:\Program Files\WezTerm\wezterm-gui.exe"),
                ("Command Prompt", "cmd"),
            ]
        );
    }

    #[test]
    fn windows_dir_args_by_program_name_or_path() {
        assert_eq!(windows_dir_args("wt"), Some(&["-d", "{dir}"][..]));
        assert_eq!(windows_dir_args("WT.EXE"), Some(&["-d", "{dir}"][..]));
        assert_eq!(
            windows_dir_args(r"C:\Program Files\WezTerm\wezterm-gui.exe"),
            Some(&["start", "--cwd", "{dir}"][..])
        );
        assert_eq!(windows_dir_args("wezterm"), Some(&["start", "--cwd", "{dir}"][..]));
        assert_eq!(windows_dir_args("beacon"), Some(&[][..]), "known, started in the folder");
        assert_eq!(windows_dir_args(r"D:\tools\myterm.exe"), None);
        assert_eq!(windows_dir_args(""), None);
    }
}
