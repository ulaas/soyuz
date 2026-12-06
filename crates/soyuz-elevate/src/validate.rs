//! Request validation: every [`ElevatedOp`] is checked here before the helper touches
//! anything. Requests are untrusted (the app could be driven by something else), so the
//! rules are narrow and fail closed.
//!
//! Paths (both platforms): absolute, no `.` / `..` components, no empty component, no
//! NUL, a length cap, and only the native [`WirePath`] form.
//!
//! * Windows: only `X:\…` and `\\?\X:\…`. Refused: UNC (`\\server\share`, `\\?\UNC\`),
//!   device paths (`\\.\`, `\??\`, `\\?\GLOBALROOT`, `\\?\Volume{…}`), drive-relative
//!   `X:foo`, rooted `\foo`, a `:` inside a name (alternate data streams), the characters
//!   `<>"|?*` and controls, names ending in a dot or a space, and DOS device names (`CON`,
//!   `PRN`, `AUX`, `NUL`, `COM0`–`COM9`, `LPT0`–`LPT9`, also with superscript digits,
//!   `CONIN$`, `CONOUT$`; with any extension).
//! * Linux / unix: refused under `/proc`, `/sys` and `/dev`.
//!
//! Roots: destructive and writing roles refuse a volume / filesystem root (lexically
//! here; mount points are refused again by [`crate::exec`], which can look at the disk).
//! Never: link creation (copies refuse links unless following them; duplicates by hard
//! link are refused), set-uid / set-gid modes, or a recycle bin other than this user's.

use std::path::PathBuf;

use soyuz_core::{FsError, FsErrorKind, FsResult};
use soyuz_fs::TrashItem;
use soyuz_fs::copy::Duplicates;

use crate::{ElevatedOp, OP_ELEVATE, WirePath};

/// Longest accepted path, in UTF-16 units (Windows) or bytes (unix).
pub const MAX_PATH_LEN: usize = 32_000;

/// How an operation uses a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Only read (copy source, identity): roots are fine.
    Read,
    /// Created or written (destinations): never a root.
    Write,
    /// Removed, moved away or changed (sources of moves, deletes, metadata): never a root.
    Destroy,
}

/// A refused request.
pub fn refused(why: impl std::fmt::Display) -> FsError {
    FsError::with_message(
        FsErrorKind::InvalidName,
        OP_ELEVATE,
        None,
        format!("the elevated helper refused the request: {why}"),
    )
}

/// What the lexical check learned about a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    pub is_root: bool,
}

fn is_sep(c: u16, verbatim: bool) -> bool {
    c == u16::from(b'\\') || (!verbatim && c == u16::from(b'/'))
}

/// Windows rules over UTF-16 units (compiled on every OS so the tables run everywhere).
pub fn check_windows(units: &[u16]) -> Result<Shape, &'static str> {
    if units.is_empty() {
        return Err("empty path");
    }
    if units.len() > MAX_PATH_LEN {
        return Err("path too long");
    }
    if units.contains(&0) {
        return Err("NUL in path");
    }
    let bs = u16::from(b'\\');
    let verbatim_prefix = [bs, bs, u16::from(b'?'), bs];
    let (verbatim, rest) = if units.starts_with(&verbatim_prefix) { (true, &units[4..]) } else { (false, units) };
    if !verbatim && units.len() >= 2 && is_sep(units[0], false) && is_sep(units[1], false) {
        return Err("UNC and device paths are not allowed");
    }
    let is_letter = |c: u16| (u16::from(b'a')..=u16::from(b'z')).contains(&(c | 0x20));
    if rest.len() < 3 || !is_letter(rest[0]) || rest[1] != u16::from(b':') || !is_sep(rest[2], verbatim) {
        return Err("only absolute drive paths (X:\\...) are allowed");
    }
    let segs: Vec<&[u16]> = rest[3..].split(|&c| is_sep(c, verbatim)).collect();
    let n = segs.len();
    let mut named = 0;
    for (i, seg) in segs.iter().enumerate() {
        if seg.is_empty() {
            // `X:\` itself and one trailing separator are fine.
            if i + 1 == n {
                continue;
            }
            return Err("empty path component");
        }
        check_windows_name(seg)?;
        named += 1;
    }
    Ok(Shape { is_root: named == 0 })
}

/// One Windows name (a path component).
pub fn check_windows_name(seg: &[u16]) -> Result<(), &'static str> {
    if seg.is_empty() {
        return Err("empty name");
    }
    let dot = u16::from(b'.');
    if seg == [dot] || seg == [dot, dot] {
        return Err("'.' and '..' are not allowed");
    }
    for &c in seg {
        if c == u16::from(b':') {
            return Err("':' in a name (alternate data streams) is not allowed");
        }
        if c < 32 || "<>\"|?*/\\".encode_utf16().any(|b| b == c) {
            return Err("a name holds a character Windows does not allow");
        }
    }
    let last = seg[seg.len() - 1];
    if last == dot || last == u16::from(b' ') {
        return Err("a name ends in a dot or a space");
    }
    if is_dos_device(seg) {
        return Err("DOS device names are not allowed");
    }
    Ok(())
}

/// `CON`, `nul.txt`, `COM¹`, `LPT1 .log`, `CONIN$` …
fn is_dos_device(seg: &[u16]) -> bool {
    let s = String::from_utf16_lossy(seg);
    let stem = s.split('.').next().unwrap_or("").trim_end_matches(' ').to_uppercase();
    match stem.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" => true,
        _ => {
            let mut chars = stem.chars();
            let head: String = chars.by_ref().take(3).collect();
            let tail: Vec<char> = chars.collect();
            (head == "COM" || head == "LPT")
                && tail.len() == 1
                && (tail[0].is_ascii_digit() || matches!(tail[0], '\u{b9}' | '\u{b2}' | '\u{b3}'))
        }
    }
}

/// Unix rules over bytes (compiled on every OS so the tables run everywhere).
pub fn check_unix(bytes: &[u8]) -> Result<Shape, &'static str> {
    if bytes.is_empty() {
        return Err("empty path");
    }
    if bytes.len() > 4096 {
        return Err("path too long");
    }
    if bytes.contains(&0) {
        return Err("NUL in path");
    }
    if bytes[0] != b'/' {
        return Err("only absolute paths are allowed");
    }
    let segs: Vec<&[u8]> = bytes[1..].split(|&b| b == b'/').collect();
    let n = segs.len();
    let mut named = 0;
    for (i, seg) in segs.iter().enumerate() {
        if seg.is_empty() {
            if i + 1 == n {
                continue;
            }
            return Err("empty path component");
        }
        check_unix_name(seg)?;
        if i == 0 && matches!(*seg, b"proc" | b"sys" | b"dev") {
            return Err("/proc, /sys and /dev are not allowed");
        }
        named += 1;
    }
    Ok(Shape { is_root: named == 0 })
}

/// One unix name (a path component).
pub fn check_unix_name(seg: &[u8]) -> Result<(), &'static str> {
    if seg.is_empty() {
        return Err("empty name");
    }
    if seg == b"." || seg == b".." {
        return Err("'.' and '..' are not allowed");
    }
    if seg.contains(&b'/') || seg.contains(&0) {
        return Err("a name holds '/' or NUL");
    }
    Ok(())
}

/// The native path of `p` and its shape; the wrong platform's form is refused.
pub fn native(p: &WirePath) -> FsResult<(PathBuf, Shape)> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        let units: Vec<u16> = match p {
            WirePath::Utf8(s) => s.encode_utf16().collect(),
            WirePath::Wide(w) => w.clone(),
            WirePath::Bytes(_) => return Err(refused("a unix byte path on Windows")),
        };
        let shape = check_windows(&units).map_err(refused)?;
        Ok((PathBuf::from(std::ffi::OsString::from_wide(&units)), shape))
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::ffi::OsStrExt;
        let bytes: &[u8] = match p {
            WirePath::Utf8(s) => s.as_bytes(),
            WirePath::Bytes(b) => b,
            WirePath::Wide(_) => return Err(refused("a Windows UTF-16 path on unix")),
        };
        let shape = check_unix(bytes).map_err(refused)?;
        Ok((PathBuf::from(std::ffi::OsStr::from_bytes(bytes)), shape))
    }
}

/// [`native`] plus the role's root rule.
pub fn check_path(p: &WirePath, role: Role) -> FsResult<PathBuf> {
    let (path, shape) = native(p)?;
    if shape.is_root && role != Role::Read {
        return Err(refused("a volume or filesystem root"));
    }
    Ok(path)
}

fn check_name(name: &str) -> FsResult<()> {
    let r = if cfg!(windows) {
        check_windows_name(&name.encode_utf16().collect::<Vec<u16>>())
    } else {
        check_unix_name(name.as_bytes())
    };
    r.map_err(refused)
}

/// A recycle bin item: its id is a single `$R…` name and its bin is this user's
/// `X:\$Recycle.Bin\<SID>` (Windows). Elsewhere the helper does no trash work, so every item is refused.
pub fn check_trash_item(item: &TrashItem) -> FsResult<()> {
    let id = item.id.as_str();
    check_name(id)?;
    if cfg!(windows) && (!id.starts_with("$R") || id.len() < 3) {
        return Err(refused("not a recycle bin item"));
    }
    let root = check_path(&WirePath::from_path(&item.trash_root), Role::Write)?;
    if !item.original.as_os_str().is_empty() {
        check_path(&WirePath::from_path(&item.original), Role::Write)?;
    }
    #[cfg(windows)]
    {
        let sid = soyuz_fs::elevate::user_sid().ok_or_else(|| refused("this user's SID is unknown"))?;
        let plain = soyuz_fs::strip_verbatim(&root);
        let names: Vec<String> = plain
            .components()
            .filter_map(|c| match c {
                std::path::Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect();
        let ok =
            names.len() == 2 && names[0].eq_ignore_ascii_case("$Recycle.Bin") && names[1].eq_ignore_ascii_case(&sid);
        if !ok {
            return Err(refused("not this user's recycle bin"));
        }
    }
    #[cfg(not(windows))]
    {
        // The helper does no trash work off Windows (`exec::Policy::allow_trash`), and an
        // item here could name any folder as its bin: refuse it before it reaches the disk.
        let _ = root;
        Err(refused("the helper does no trash work on this system"))
    }
    #[cfg(windows)]
    Ok(())
}

/// Check every field of `op` (lexical; [`crate::exec`] adds the checks that need the disk).
pub fn validate(op: &ElevatedOp) -> FsResult<()> {
    use ElevatedOp as O;
    match op {
        O::CopyFile { src, dst, opts } => {
            check_path(src, Role::Read)?;
            check_path(dst, Role::Write)?;
            if opts.duplicates != Duplicates::Copy {
                return Err(refused("copies by link or clone are not done elevated"));
            }
        }
        O::CreateDir { path, .. } | O::CreateFile { path, .. } => {
            check_path(path, Role::Write)?;
        }
        O::Move { from, to, .. } | O::Rename { from, to, .. } => {
            check_path(from, Role::Destroy)?;
            check_path(to, Role::Write)?;
        }
        O::RenameCaseOnly { path, new_name } => {
            check_path(path, Role::Destroy)?;
            check_name(new_name)?;
        }
        O::DeleteFile { path, .. }
        | O::DeleteEmptyDir { path }
        | O::DeleteLink { path }
        | O::RemoveTree { path, .. }
        | O::Trash { path } => {
            check_path(path, Role::Destroy)?;
        }
        O::TrashRestore { item, to } => {
            check_trash_item(item)?;
            if let Some(to) = to {
                check_path(to, Role::Write)?;
            }
        }
        O::TrashPurge { item } => check_trash_item(item)?,
        O::SetMeta { path, mode, .. } => {
            check_path(path, Role::Destroy)?;
            if let Some(m) = mode {
                if *m > 0o7777 {
                    return Err(refused("not a permission mode"));
                }
                if *m & 0o6000 != 0 {
                    return Err(refused("set-user-id and set-group-id modes are not set elevated"));
                }
            }
        }
        O::Identity { path } => {
            check_path(path, Role::Read)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn windows_table() {
        let ok: &[(&str, bool)] = &[
            (r"C:\", true),
            (r"c:\Users\me\file.txt", false),
            (r"C:\a\", false),
            (r"C:/a/b", false),
            (r"\\?\C:\a\b", false),
            (r"\\?\D:\", true),
            (r"C:\a\CONSOLE.txt", false),
            (r"C:\a\COM10", false),
            (r"C:\a\.hidden", false),
            (r"C:\a\b..c", false),
            (r"C:\a\con-fig", false),
        ];
        for (p, root) in ok {
            assert_eq!(check_windows(&w(p)), Ok(Shape { is_root: *root }), "{p}");
        }
        let bad = [
            r"\\.\PhysicalDrive0",
            r"\\.\C:",
            r"\\?\GLOBALROOT\Device\HarddiskVolume1\x",
            r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\x",
            r"\\?\UNC\server\share\x",
            r"\\server\share\x",
            r"//server/share/x",
            r"\??\C:\x",
            r"\Windows",
            r"C:foo",
            r"C:",
            r"relative\path",
            r"C:\a\..\b",
            r"C:\a\.\b",
            r"C:\..",
            r"C:\x\CON.txt",
            r"C:\x\con",
            r"C:\x\NUL.tar.gz",
            r"C:\x\nul .txt",
            r"C:\x\COM1",
            r"C:\x\lpt9.log",
            "C:\\x\\COM\u{b9}",
            "C:\\x\\LPT\u{b3}.txt",
            r"C:\x\CONIN$",
            r"C:\x\a:stream",
            r"C:\x\a.txt:Zone.Identifier:$DATA",
            r"C:\x\trailing.",
            r"C:\x\trailing ",
            r"C:\x\a*b",
            r"C:\x\a?b",
            r"C:\x\a|b",
            r"C:\x\a<b",
            r#"C:\x\a"b"#,
            "C:\\x\\a\u{1}b",
            r"C:\x\\y",
            r"\\?\C:\a/b",
            r"\\?\C:\a\\b",
            "",
        ];
        for p in bad {
            assert!(check_windows(&w(p)).is_err(), "{p:?} must be refused");
        }
        assert!(check_windows(&[u16::from(b'C'), u16::from(b':'), u16::from(b'\\'), 0, u16::from(b'a')]).is_err());
        let long: Vec<u16> = w(r"C:\").into_iter().chain(std::iter::repeat_n(u16::from(b'a'), MAX_PATH_LEN)).collect();
        assert!(check_windows(&long).is_err());
        // A lone surrogate is a legal NTFS name.
        let mut lone = w(r"C:\x\");
        lone.push(0xd800);
        assert_eq!(check_windows(&lone), Ok(Shape { is_root: false }));
    }

    #[test]
    fn unix_table() {
        for (p, root) in [("/", true), ("/home/me/a.txt", false), ("/home/me/", false), ("/procx/a", false)] {
            assert_eq!(check_unix(p.as_bytes()), Ok(Shape { is_root: root }), "{p}");
        }
        assert_eq!(check_unix(b"/home/\xff\xfe"), Ok(Shape { is_root: false }));
        let bad: [&[u8]; 14] = [
            b"/proc/1/mem",
            b"/proc",
            b"/sys/kernel",
            b"/dev/sda",
            b"/dev",
            b"relative/path",
            b"",
            b"/home/../etc",
            b"/home/./x",
            b"/..",
            b"//etc",
            b"/home//x",
            b"/home/a\0b",
            b"~/x",
        ];
        for p in bad {
            assert!(check_unix(p).is_err(), "{:?} must be refused", String::from_utf8_lossy(p));
        }
        let long = [b"/".as_slice(), &[b'a'; 4096]].concat();
        assert!(check_unix(&long).is_err());
    }

    fn native_path(s: &str) -> WirePath {
        WirePath::Utf8(s.into())
    }

    fn root() -> &'static str {
        if cfg!(windows) { r"C:\" } else { "/" }
    }

    fn some_path() -> &'static str {
        if cfg!(windows) { r"C:\Users\x\a.txt" } else { "/home/x/a.txt" }
    }

    #[test]
    fn roots_are_refused_for_destructive_roles() {
        use ElevatedOp as O;
        let r = native_path(root());
        let p = native_path(some_path());
        let opts = soyuz_fs::DeleteOptions::default();
        for op in [
            O::RemoveTree { path: r.clone(), opts: opts.clone() },
            O::DeleteEmptyDir { path: r.clone() },
            O::DeleteFile { path: r.clone(), opts },
            O::Trash { path: r.clone() },
            O::Move { from: r.clone(), to: p.clone(), opts: Default::default() },
            O::Rename { from: p.clone(), to: r.clone(), replace: true },
            O::SetMeta { path: r.clone(), clear: Default::default(), set: Default::default(), times: None, mode: None },
            O::CreateDir { path: r.clone(), all: true },
            O::CopyFile { src: p.clone(), dst: r.clone(), opts: Default::default() },
        ] {
            assert!(validate(&op).is_err(), "{op:?}");
        }
        assert!(validate(&O::Identity { path: r }).is_ok());
        assert!(validate(&O::CreateFile { path: p, exclusive: true }).is_ok());
    }

    #[test]
    fn link_copies_and_setuid_are_refused() {
        use ElevatedOp as O;
        let p = native_path(some_path());
        let q = native_path(&format!("{}2", some_path()));
        let opts = soyuz_fs::CopyOptions { duplicates: Duplicates::Link, ..Default::default() };
        assert!(validate(&O::CopyFile { src: p.clone(), dst: q.clone(), opts }).is_err());
        assert!(validate(&O::CopyFile { src: p.clone(), dst: q, opts: Default::default() }).is_ok());
        let meta = |mode| O::SetMeta {
            path: p.clone(),
            clear: Default::default(),
            set: Default::default(),
            times: None,
            mode: Some(mode),
        };
        assert!(validate(&meta(0o644)).is_ok());
        assert!(validate(&meta(0o4755)).is_err());
        assert!(validate(&meta(0o2755)).is_err());
        assert!(validate(&meta(0o17777)).is_err());
    }

    #[test]
    fn case_only_names_are_single_components() {
        use ElevatedOp as O;
        let p = native_path(some_path());
        for bad in ["", ".", "..", "a/b", "a\0b"] {
            assert!(validate(&O::RenameCaseOnly { path: p.clone(), new_name: bad.into() }).is_err(), "{bad:?}");
        }
        assert!(validate(&O::RenameCaseOnly { path: p, new_name: "A.TXT".into() }).is_ok());
    }

    #[test]
    fn wrong_platform_forms_are_refused() {
        let other = if cfg!(windows) { WirePath::Bytes(b"/home/x".to_vec()) } else { WirePath::Wide(w("/home/x")) };
        assert!(check_path(&other, Role::Read).is_err());
    }

    #[test]
    fn trash_items_must_live_in_this_users_bin() {
        let item = |root: &str, id: &str| TrashItem {
            id: id.into(),
            original: PathBuf::from(some_path()),
            deleted_at: std::time::SystemTime::UNIX_EPOCH,
            size: 0,
            kind: soyuz_core::EntryKind::File,
            trash_root: PathBuf::from(root),
        };
        let sys = if cfg!(windows) { r"C:\Windows" } else { "/etc" };
        assert!(check_trash_item(&item(sys, "$RSystem32")).is_err());
        assert!(check_trash_item(&item(sys, r"..\x")).is_err());
        #[cfg(not(windows))]
        assert!(check_trash_item(&item("/home/u/.local/share/Trash", "a.txt")).is_err(), "no trash work here");
        #[cfg(windows)]
        {
            let sid = soyuz_fs::elevate::user_sid().unwrap();
            let bin = format!(r"C:\$Recycle.Bin\{sid}");
            assert!(check_trash_item(&item(&bin, "$RABC123.txt")).is_ok());
            assert!(check_trash_item(&item(&bin, "System32")).is_err(), "not a $R name");
            assert!(check_trash_item(&item(r"C:\$Recycle.Bin\S-1-5-18", "$RABC")).is_err(), "another SID");
            assert!(check_trash_item(&item(&format!(r"C:\x\$Recycle.Bin\{sid}"), "$RABC")).is_err());
        }
    }
}
