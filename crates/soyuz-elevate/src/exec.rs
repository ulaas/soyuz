//! The in-process executor: what the helper does with one validated request, through the
//! same `soyuz_fs` calls the unelevated job would have made. Also used directly (no IPC)
//! by the jobs engine's tests.

use std::path::Path;

use soyuz_core::{ByteProgress, Control, EntryKind, FsError, FsErrorKind, FsResult, OpControl};
use soyuz_fs::{AttrSet, RenameMode};

use crate::validate::{Role, check_path, refused, validate};
use crate::{ElevatedOp, MoveFastWire, OpOk, WirePath};

/// What this process may do beyond the plain file operations.
#[derive(Clone, Copy, Debug)]
pub struct Policy {
    /// Recycle bin work (trash, restore, purge): Windows only, and only when the helper
    /// runs as the app's own account (its bin is `$Recycle.Bin\<SID>` of that account).
    pub allow_trash: bool,
}

impl Policy {
    /// Running inside the app itself (tests, the jobs engine's fake elevator).
    pub fn in_process() -> Policy {
        Policy { allow_trash: cfg!(windows) }
    }
}

/// Validate and run `op` here, honouring `ctl` and reporting bytes through `progress`.
pub fn execute(op: &ElevatedOp, ctl: &OpControl, progress: &mut dyn FnMut(ByteProgress)) -> FsResult<OpOk> {
    execute_with(op, Policy::in_process(), ctl, progress)
}

/// [`execute`] under an explicit [`Policy`] (the helper's depends on who approved it).
pub fn execute_with(
    op: &ElevatedOp,
    policy: Policy,
    ctl: &OpControl,
    progress: &mut dyn FnMut(ByteProgress),
) -> FsResult<OpOk> {
    validate(op)?;
    ctl.checkpoint()?;
    use ElevatedOp as O;
    let p = |w: &WirePath, role: Role| check_path(w, role);
    match op {
        O::CopyFile { src, dst, opts } => {
            let (src, dst) = (p(src, Role::Read)?, p(dst, Role::Write)?);
            let s = soyuz_fs::stat(&src, false)?;
            if matches!(s.kind, EntryKind::Symlink { .. } | EntryKind::Junction) && !opts.follow_symlinks {
                return Err(refused("links are not copied elevated"));
            }
            copy_with_progress(&src, &dst, opts, ctl, progress).map(OpOk::Copied)
        }
        O::CreateDir { path, all } => {
            let path = p(path, Role::Write)?;
            if *all { soyuz_fs::create_dir_all(&path) } else { soyuz_fs::create_dir(&path) }.map(|()| OpOk::Unit)
        }
        O::CreateFile { path, exclusive } => {
            soyuz_fs::create_file(&p(path, Role::Write)?, *exclusive).map(|()| OpOk::Unit)
        }
        O::Move { from, to, opts } => {
            let (from, to) = (p(from, Role::Destroy)?, p(to, Role::Write)?);
            refuse_mount_point(&from)?;
            let fast = soyuz_fs::try_rename_or_crossdev(&from, &to, opts)?;
            Ok(OpOk::Moved(match fast {
                soyuz_fs::MoveFast::Renamed => MoveFastWire::Renamed,
                soyuz_fs::MoveFast::NeedsCopy => MoveFastWire::NeedsCopy,
            }))
        }
        O::Rename { from, to, replace } => {
            let (from, to) = (p(from, Role::Destroy)?, p(to, Role::Write)?);
            refuse_mount_point(&from)?;
            let mode = if *replace { RenameMode::Replace } else { RenameMode::NoReplace };
            soyuz_fs::rename(&from, &to, mode).map(|()| OpOk::Unit)
        }
        O::RenameCaseOnly { path, new_name } => {
            let path = p(path, Role::Destroy)?;
            refuse_mount_point(&path)?;
            let old = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            if old != new_name.to_lowercase() {
                return Err(refused("not a change of letter case"));
            }
            soyuz_fs::rename_case_only(&path, new_name).map(|()| OpOk::Unit)
        }
        O::DeleteFile { path, opts } => {
            let path = p(path, Role::Destroy)?;
            refuse_mount_point(&path)?;
            soyuz_fs::delete_file(&path, opts).map(|()| OpOk::Unit)
        }
        O::DeleteEmptyDir { path } => {
            let path = p(path, Role::Destroy)?;
            refuse_mount_point(&path)?;
            soyuz_fs::delete_empty_dir(&path).map(|()| OpOk::Unit)
        }
        O::DeleteLink { path } => {
            let path = p(path, Role::Destroy)?;
            refuse_mount_point(&path)?;
            soyuz_fs::delete_link(&path).map(|()| OpOk::Unit)
        }
        O::RemoveTree { path, opts } => {
            let path = p(path, Role::Destroy)?;
            refuse_mount_point(&path)?;
            let mut first: Option<FsError> = None;
            // Never follows links (soyuz_fs::remove_tree removes a link, not its target).
            soyuz_fs::remove_tree(&path, opts, ctl, &mut |_, r| {
                if let Err(e) = r
                    && first.is_none()
                {
                    first = Some(e);
                }
                Control::Continue
            })?;
            ctl.checkpoint()?;
            match first {
                Some(e) => Err(e),
                None => Ok(OpOk::Unit),
            }
        }
        O::Trash { path } => {
            trash_allowed(policy)?;
            let path = p(path, Role::Destroy)?;
            refuse_mount_point(&path)?;
            soyuz_fs::trash::trash(&path).map(OpOk::Trashed)
        }
        O::TrashRestore { item, to } => {
            trash_allowed(policy)?;
            let to = to.as_ref().map(|t| p(t, Role::Write)).transpose()?;
            soyuz_fs::trash::restore(item, to.as_deref()).map(OpOk::Restored)
        }
        O::TrashPurge { item } => {
            trash_allowed(policy)?;
            soyuz_fs::trash::purge(item).map(|()| OpOk::Unit)
        }
        O::SetMeta { path, clear, set, times, mode } => {
            let path = p(path, Role::Destroy)?;
            refuse_mount_point(&path)?;
            let attrs = AttrSet { set: *set, clear: *clear };
            soyuz_fs::set_attributes(&path, &attrs)?;
            if let Some(t) = times {
                soyuz_fs::set_times(&path, t, false)?;
            }
            if let Some(m) = mode {
                soyuz_fs::set_mode(&path, *m)?;
            }
            Ok(OpOk::Unit)
        }
        O::Identity { path } => identity(&p(path, Role::Read)?),
    }
}

fn trash_allowed(policy: Policy) -> FsResult<()> {
    if policy.allow_trash {
        Ok(())
    } else {
        Err(FsError::with_message(
            FsErrorKind::Unsupported,
            crate::OP_ELEVATE,
            None,
            "the recycle bin cannot be used with administrator rights here",
        ))
    }
}

/// Refuse a mount point / volume root as the object of a destructive operation.
fn refuse_mount_point(path: &Path) -> FsResult<()> {
    let norm = |p: &Path| {
        let s = soyuz_fs::strip_verbatim(&soyuz_fs::normalize(p)).to_string_lossy().into_owned();
        let s = s.trim_end_matches(['\\', '/']).to_string();
        if cfg!(windows) { s.to_lowercase() } else { s }
    };
    match soyuz_fs::volume_root(path) {
        Ok(root) if norm(&root) == norm(path) => Err(refused("a volume root or mount point")),
        Ok(_) => Ok(()),
        Err(e) if e.kind == FsErrorKind::NotFound => Ok(()),
        Err(e) => Err(refused(format_args!("cannot check the volume ({})", e.message))),
    }
}

/// The identity the jobs engine's undo stamp compares (`UndoStamp`): links not followed.
fn identity(path: &Path) -> FsResult<OpOk> {
    let ident = soyuz_fs::file_identity(path, false)?;
    let e = soyuz_fs::stat(path, false)?;
    let dir = matches!(e.kind, EntryKind::Dir);
    let to_ns = |t: Option<std::time::SystemTime>| {
        t.and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).and_then(|d| u64::try_from(d.as_nanos()).ok())
    };
    Ok(OpOk::Identity {
        dev: ident.dev,
        id: format!("{:x}", ident.id),
        size: (!dir).then_some(e.size),
        modified_ns: if dir { None } else { to_ns(e.modified) },
        created_ns: if cfg!(windows) { None } else { to_ns(e.created) },
    })
}

/// `copy_file` on a scoped worker so its `Send` progress sink can feed the caller's
/// (non-`Send`) callback on this thread.
fn copy_with_progress(
    src: &Path,
    dst: &Path,
    opts: &soyuz_fs::CopyOptions,
    ctl: &OpControl,
    progress: &mut dyn FnMut(ByteProgress),
) -> FsResult<soyuz_fs::CopyOutcome> {
    let (tx, rx) = std::sync::mpsc::channel::<ByteProgress>();
    std::thread::scope(|s| {
        let worker = std::thread::Builder::new()
            .name("soyuz-elevate-copy".into())
            .spawn_scoped(s, move || {
                let mut sink = move |b: ByteProgress| {
                    let _ = tx.send(b);
                };
                soyuz_fs::copy_file(src, dst, opts, ctl, &mut sink)
            })
            .map_err(|e| FsError::from_io(crate::OP_ELEVATE, Some(src), &e))?;
        for b in rx {
            progress(b);
        }
        worker
            .join()
            .unwrap_or_else(|_| Err(FsError::with_message(FsErrorKind::Io, "copy", Some(src), "copy panicked")))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wp(p: &Path) -> WirePath {
        WirePath::from_path(p)
    }

    #[test]
    fn copy_reports_progress_and_create_rename_delete_work() {
        let d = tempfile::tempdir().unwrap();
        let ctl = OpControl::new();
        let a = d.path().join("a.bin");
        std::fs::write(&a, vec![7u8; 300_000]).unwrap();
        let b = d.path().join("b.bin");
        let mut seen = 0u64;
        let op = ElevatedOp::CopyFile { src: wp(&a), dst: wp(&b), opts: Default::default() };
        let r = execute(&op, &ctl, &mut |p| seen = p.done).unwrap();
        assert!(matches!(r, OpOk::Copied(soyuz_fs::CopyOutcome::Copied { bytes: 300_000, .. })), "{r:?}");
        assert_eq!(seen, 300_000);
        assert_eq!(std::fs::read(&b).unwrap().len(), 300_000);

        let sub = d.path().join("x").join("y");
        execute(&ElevatedOp::CreateDir { path: wp(&sub), all: true }, &ctl, &mut |_| {}).unwrap();
        assert!(sub.is_dir());
        let f = sub.join("f.txt");
        execute(&ElevatedOp::CreateFile { path: wp(&f), exclusive: true }, &ctl, &mut |_| {}).unwrap();
        assert!(execute(&ElevatedOp::CreateFile { path: wp(&f), exclusive: true }, &ctl, &mut |_| {}).is_err());
        let g = sub.join("g.txt");
        execute(&ElevatedOp::Rename { from: wp(&f), to: wp(&g), replace: false }, &ctl, &mut |_| {}).unwrap();
        assert!(g.exists() && !f.exists());
        match execute(&ElevatedOp::Identity { path: wp(&g) }, &ctl, &mut |_| {}).unwrap() {
            OpOk::Identity { size: Some(0), .. } => {}
            other => panic!("{other:?}"),
        }
        execute(&ElevatedOp::RemoveTree { path: wp(&d.path().join("x")), opts: Default::default() }, &ctl, &mut |_| {})
            .unwrap();
        assert!(!d.path().join("x").exists());
    }

    #[test]
    fn links_are_not_copied_and_case_renames_stay_case_only() {
        let d = tempfile::tempdir().unwrap();
        let ctl = OpControl::new();
        let a = d.path().join("a.txt");
        std::fs::write(&a, b"x").unwrap();
        let bad = ElevatedOp::RenameCaseOnly { path: wp(&a), new_name: "other.txt".into() };
        assert!(execute(&bad, &ctl, &mut |_| {}).is_err());
        let link = d.path().join("l");
        if soyuz_fs::symlink(&a, &link, soyuz_fs::LinkKind::File).is_ok() {
            let op = ElevatedOp::CopyFile { src: wp(&link), dst: wp(&d.path().join("c")), opts: Default::default() };
            assert!(execute(&op, &ctl, &mut |_| {}).is_err());
            assert!(!d.path().join("c").exists());
        }
    }

    #[test]
    fn cancelled_requests_do_nothing() {
        let d = tempfile::tempdir().unwrap();
        let ctl = OpControl::new();
        ctl.cancel();
        let p = d.path().join("n");
        let e = execute(&ElevatedOp::CreateDir { path: wp(&p), all: false }, &ctl, &mut |_| {}).unwrap_err();
        assert!(e.is_cancel());
        assert!(!p.exists());
    }

    #[test]
    fn trash_needs_the_policy() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("a");
        std::fs::write(&a, b"x").unwrap();
        let e = execute_with(
            &ElevatedOp::Trash { path: wp(&a) },
            Policy { allow_trash: false },
            &OpControl::new(),
            &mut |_| {},
        )
        .unwrap_err();
        assert_eq!(e.kind, FsErrorKind::Unsupported);
        assert!(a.exists());
    }

    #[test]
    fn a_volume_root_is_refused() {
        let root = soyuz_fs::volume_root(&std::env::temp_dir()).unwrap();
        assert!(refuse_mount_point(&root).is_err());
        assert!(refuse_mount_point(&std::env::temp_dir().join("soyuz-not-there")).is_ok());
    }
}
