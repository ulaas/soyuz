//! Developer tasks for the Soyuz workspace, run as `cargo xtask <task>` (the alias lives in
//! `.cargo/config.toml`).
//!
//! * `install`: build the release binaries and install them for the current user, by
//!   default into `~/.local/bin` (on Windows `%USERPROFILE%\.local\bin`). On Linux the
//!   desktop entry, icons and AppStream metainfo go under `~/.local/share` too, laid out
//!   like the release tarball (`scripts/package.sh`), so Soyuz shows up in the launcher.
//!   Binaries are replaced safely while Soyuz is running.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const USAGE: &str = "\
usage: cargo xtask <task> [options]

tasks:
  install    build the release binaries and install them for the current user

install options:
  --prefix <dir>            install under <dir> (binaries in <dir>/bin); default ~/.local
  --features <list>         soyuz-app cargo features (comma separated; unqualified names
                            are soyuz-app's, like scripts/package.sh)
  --no-default-features
  --skip-build              install the existing target/release binaries
  --no-desktop              Linux: binaries only, no desktop entry / icons / metainfo
  --dry-run                 print the plan without building or writing anything
";

/// The executables of a release, as cargo names them (without the platform suffix).
const BINARIES: [&str; 2] = ["soyuz", "soyuz-tui"];

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("install") => install(&InstallOpts::parse(&args[1..])?),
        None | Some("help" | "-h" | "--help") => {
            print!("{USAGE}");
            Ok(())
        }
        Some(other) => Err(format!("unknown task '{other}'\n\n{USAGE}")),
    }
}

// ---------------------------------------------------------------------------
// install
// ---------------------------------------------------------------------------

#[derive(Debug, Default, PartialEq, Eq)]
struct InstallOpts {
    prefix: Option<PathBuf>,
    features: Vec<String>,
    no_default_features: bool,
    skip_build: bool,
    desktop: bool,
    dry_run: bool,
}

impl InstallOpts {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut o = Self { desktop: true, ..Self::default() };
        let mut it = args.iter();
        while let Some(a) = it.next() {
            let (flag, inline) = match a.split_once('=') {
                Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
                _ => (a.as_str(), None),
            };
            let mut value = |name: &str| {
                inline.clone().or_else(|| it.next().cloned()).ok_or_else(|| format!("{name} needs a value"))
            };
            match flag {
                "--prefix" => o.prefix = Some(PathBuf::from(value("--prefix")?)),
                "--features" => o
                    .features
                    .extend(value("--features")?.split([',', ' ']).filter(|f| !f.is_empty()).map(qualify_feature)),
                "--no-default-features" => o.no_default_features = true,
                "--skip-build" => o.skip_build = true,
                "--no-desktop" => o.desktop = false,
                "--dry-run" => o.dry_run = true,
                "-h" | "--help" => return Err(USAGE.to_string()),
                _ => return Err(format!("unknown install option '{a}'\n\n{USAGE}")),
            }
        }
        Ok(o)
    }
}

/// `glow` → `soyuz-app/glow` (soyuz-app's features set the matching soyuz-tui ones);
/// `crate/feature` stays as it is.
fn qualify_feature(f: &str) -> String {
    if f.contains('/') { f.to_string() } else { format!("soyuz-app/{f}") }
}

/// One file to install.
#[derive(Debug)]
struct Item {
    src: PathBuf,
    dest: PathBuf,
    executable: bool,
    /// The desktop entry gets absolute `Exec=` / `TryExec=` paths.
    desktop_entry: bool,
}

fn install(o: &InstallOpts) -> Result<(), String> {
    let root = workspace_root();
    let prefix = match &o.prefix {
        Some(p) => absolute(p)?,
        None => home_dir().ok_or("no home folder (HOME / USERPROFILE unset); pass --prefix")?.join(".local"),
    };
    let bin_dir = prefix.join("bin");
    let release_dir = target_dir(&root).join("release");
    let items = plan(&root, &release_dir, &prefix, o.desktop && cfg!(target_os = "linux"));

    let mut cargo_args: Vec<String> =
        ["build", "--release", "--locked", "-p", "soyuz-app", "-p", "soyuz-tui"].map(String::from).to_vec();
    if !o.features.is_empty() {
        cargo_args.extend(["--features".to_string(), o.features.join(",")]);
    }
    if o.no_default_features {
        cargo_args.push("--no-default-features".to_string());
    }

    if o.dry_run {
        println!("version: {}", env!("CARGO_PKG_VERSION"));
        if o.skip_build {
            println!("build:   (skipped)");
        } else {
            println!("build:   cargo {}", cargo_args.join(" "));
        }
        for i in &items {
            println!("  {} <- {}", i.dest.display(), i.src.display());
        }
        println!("dry run: nothing built or written");
        return Ok(());
    }

    if !o.skip_build {
        let cargo = env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
        println!("cargo {}", cargo_args.join(" "));
        let status = Command::new(cargo)
            .args(&cargo_args)
            .current_dir(&root)
            .status()
            .map_err(|e| format!("cannot run cargo: {e}"))?;
        if !status.success() {
            return Err(format!("cargo build failed ({status})"));
        }
    }

    for i in &items {
        if !i.src.is_file() {
            return Err(format!("missing {} (build first, or drop --skip-build)", i.src.display()));
        }
    }
    for i in &items {
        install_item(i, &bin_dir).map_err(|e| format!("installing {}: {e}", i.dest.display()))?;
        println!("installed {}", i.dest.display());
    }
    println!("Soyuz {} installed in {}", env!("CARGO_PKG_VERSION"), bin_dir.display());
    if !on_path(&bin_dir) {
        println!("note: {} is not on PATH; add it to start `soyuz` from a terminal", bin_dir.display());
    }
    Ok(())
}

/// What `install` copies where.
fn plan(root: &Path, release_dir: &Path, prefix: &Path, desktop: bool) -> Vec<Item> {
    let suffix = env::consts::EXE_SUFFIX;
    let mut items: Vec<Item> = BINARIES
        .iter()
        .map(|b| Item {
            src: release_dir.join(format!("{b}{suffix}")),
            dest: prefix.join("bin").join(format!("{b}{suffix}")),
            executable: true,
            desktop_entry: false,
        })
        .collect();
    if desktop {
        let file = |src: PathBuf, dest: PathBuf| Item { src, dest, executable: false, desktop_entry: false };
        let share = prefix.join("share");
        items.push(Item {
            desktop_entry: true,
            ..file(root.join("crates/soyuz-app/assets/soyuz.desktop"), share.join("applications/soyuz.desktop"))
        });
        let metainfo = "io.github.ulaas.Soyuz.metainfo.xml";
        items.push(file(root.join("installer/linux").join(metainfo), share.join("metainfo").join(metainfo)));
        let icons = root.join("installer/linux/icons/hicolor");
        let mut sizes: Vec<PathBuf> =
            fs::read_dir(&icons).into_iter().flatten().flatten().map(|e| e.path().join("apps/soyuz.png")).collect();
        sizes.sort();
        for png in sizes.into_iter().filter(|p| p.is_file()) {
            let rel = png.strip_prefix(&icons).unwrap_or(&png).to_path_buf();
            items.push(file(png, share.join("icons/hicolor").join(rel)));
        }
    }
    items
}

fn install_item(i: &Item, bin_dir: &Path) -> io::Result<()> {
    let dir = i.dest.parent().ok_or_else(|| io::Error::other("no parent folder"))?;
    fs::create_dir_all(dir)?;
    if i.desktop_entry {
        let text = fs::read_to_string(&i.src)?;
        let exe = bin_dir.join(format!("soyuz{}", env::consts::EXE_SUFFIX));
        replace_file(&i.dest, desktop_entry_with_path(&text, &exe).as_bytes(), false)
    } else {
        replace_file(&i.dest, &fs::read(&i.src)?, i.executable)
    }
}

/// Write `dest` by way of a temporary file next to it, so a running program is never
/// overwritten in place: on unix the rename swaps the directory entry (the running
/// process keeps its file); Windows refuses to replace a running executable but lets it
/// be renamed, so the old one moves to `<name>.old` first (removed by the next install).
fn replace_file(dest: &Path, bytes: &[u8], executable: bool) -> io::Result<()> {
    let name = dest.file_name().ok_or_else(|| io::Error::other("no file name"))?.to_string_lossy().into_owned();
    let tmp = dest.with_file_name(format!(".{name}.xtask-new"));
    fs::write(&tmp, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(if executable { 0o755 } else { 0o644 }))?;
    }
    #[cfg(not(unix))]
    let _ = executable;
    let result = (|| {
        if cfg!(windows) && dest.exists() {
            let old = dest.with_file_name(format!("{name}.old"));
            // A leftover from the last install; still in use when that version runs.
            let _ = fs::remove_file(&old);
            if fs::rename(&tmp, dest).is_ok() {
                return Ok(());
            }
            fs::rename(dest, &old)?;
        }
        fs::rename(&tmp, dest)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// The desktop entry with `Exec=soyuz …` / `TryExec=soyuz` pointing at the installed
/// executable, so the launcher finds it even when the bin folder is not on its PATH.
fn desktop_entry_with_path(text: &str, exe: &Path) -> String {
    let exe = exe.to_string_lossy();
    // Desktop Entry spec: a path with reserved characters is quoted, `"`, `` ` ``, `$` and
    // `\` escaped inside the quotes.
    let quoted = if exe.chars().any(|c| " \t\"'\\><~|&;$*?#()`".contains(c)) {
        let mut q = String::from("\"");
        for c in exe.chars() {
            if matches!(c, '"' | '`' | '$' | '\\') {
                q.push('\\');
            }
            q.push(c);
        }
        q.push('"');
        q
    } else {
        exe.to_string()
    };
    let mut out = String::with_capacity(text.len() + 64);
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Exec=soyuz")
            && (rest.is_empty() || rest.starts_with(' '))
        {
            out.push_str(&format!("Exec={quoted}{rest}"));
        } else if line == "TryExec=soyuz" {
            // TryExec is not an Exec line: no quoting, just the path.
            out.push_str(&format!("TryExec={exe}"));
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

/// The workspace folder. `cargo run` (the `cargo xtask` alias) sets `CARGO_MANIFEST_DIR`
/// for the running binary too: that one is read first, because the path baked in at
/// compile time goes stale when the checkout moves and cargo does not rebuild xtask.
fn workspace_root() -> PathBuf {
    let manifest = env::var_os("CARGO_MANIFEST_DIR")
        .map(PathBuf::from)
        .filter(|p| p.join("Cargo.toml").is_file())
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    manifest.parent().map(Path::to_path_buf).unwrap_or(manifest)
}

/// `CARGO_TARGET_DIR` when set (relative to the workspace), else `<root>/target`.
fn target_dir(root: &Path) -> PathBuf {
    match env::var_os("CARGO_TARGET_DIR") {
        Some(d) if !d.is_empty() => root.join(d),
        _ => root.join("target"),
    }
}

fn home_dir() -> Option<PathBuf> {
    let vars: &[&str] = if cfg!(windows) { &["USERPROFILE", "HOME"] } else { &["HOME"] };
    vars.iter().filter_map(env::var_os).find(|v| !v.is_empty()).map(PathBuf::from)
}

fn absolute(p: &Path) -> Result<PathBuf, String> {
    std::path::absolute(p).map_err(|e| format!("{}: {e}", p.display()))
}

fn on_path(dir: &Path) -> bool {
    let same = |a: &Path| {
        let canon = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        canon(a) == canon(dir)
    };
    env::var_os("PATH").is_some_and(|p| env::split_paths(&p).any(|d| same(&d)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn parses_install_options() {
        let o = InstallOpts::parse(&args("--prefix /opt/x --features glow,soyuz-tui/foo --skip-build --no-desktop"))
            .unwrap();
        assert_eq!(o.prefix, Some(PathBuf::from("/opt/x")));
        assert_eq!(o.features, ["soyuz-app/glow", "soyuz-tui/foo"]);
        assert!(o.skip_build && !o.desktop && !o.dry_run && !o.no_default_features);

        let o = InstallOpts::parse(&args("--prefix=/p --dry-run --no-default-features")).unwrap();
        assert_eq!(o.prefix, Some(PathBuf::from("/p")));
        assert!(o.dry_run && o.no_default_features && o.desktop);

        assert!(InstallOpts::parse(&args("--prefix")).is_err());
        assert!(InstallOpts::parse(&args("--bogus")).is_err());
    }

    #[test]
    fn plan_lays_files_out_like_the_tarball() {
        let root = workspace_root();
        let items = plan(&root, Path::new("/t/release"), Path::new("/home/u/.local"), true);
        let dests: Vec<String> = items.iter().map(|i| i.dest.to_string_lossy().replace('\\', "/")).collect();
        let exe = env::consts::EXE_SUFFIX;
        assert!(dests.contains(&format!("/home/u/.local/bin/soyuz{exe}")));
        assert!(dests.contains(&format!("/home/u/.local/bin/soyuz-tui{exe}")));
        assert!(dests.contains(&"/home/u/.local/share/applications/soyuz.desktop".to_string()));
        assert!(dests.contains(&"/home/u/.local/share/icons/hicolor/48x48/apps/soyuz.png".to_string()));
        assert!(items.iter().filter(|i| !i.executable).all(|i| i.src.is_file()), "source files exist");
        assert_eq!(plan(&root, Path::new("/t"), Path::new("/p"), false).len(), BINARIES.len());
    }

    #[test]
    fn desktop_entry_points_at_the_installed_exe() {
        let text = "[Desktop Entry]\nExec=soyuz %U\nTryExec=soyuz\nExec=soyuzzz\n[Desktop Action new-window]\nExec=soyuz --new-window\n";
        let out = desktop_entry_with_path(text, Path::new("/home/u/.local/bin/soyuz"));
        assert_eq!(
            out,
            "[Desktop Entry]\nExec=/home/u/.local/bin/soyuz %U\nTryExec=/home/u/.local/bin/soyuz\nExec=soyuzzz\n\
             [Desktop Action new-window]\nExec=/home/u/.local/bin/soyuz --new-window\n"
        );
        let out = desktop_entry_with_path("Exec=soyuz %U\n", Path::new("/home/a b/bin/soyuz"));
        assert_eq!(out, "Exec=\"/home/a b/bin/soyuz\" %U\n");
    }

    #[test]
    fn replace_file_overwrites_and_leaves_no_temp() {
        let dir = env::temp_dir().join(format!("soyuz-xtask-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("soyuz-test-bin");
        replace_file(&dest, b"one", true).unwrap();
        replace_file(&dest, b"two", true).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"two");
        assert!(!dir.join(".soyuz-test-bin.xtask-new").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(fs::metadata(&dest).unwrap().permissions().mode() & 0o777, 0o755);
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
