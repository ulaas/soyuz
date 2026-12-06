//! "Retry as administrator": items that fail with access denied go to the elevated helper.
//!
//! The helper is a [`FakeElevator`] that runs each [`ElevatedOp`] in-process with
//! `soyuz_fs` (or declines / crashes on request); the first, unelevated attempt fails with
//! access denied through the fault layer, so the helper's attempt succeeds.

use std::sync::atomic::{AtomicBool, Ordering};

use soyuz_core::{ByteProgress, Control, ErrorAction, FsErrorKind, OpControl};
use soyuz_elevate::{ElevatedOp, Elevator, MoveFastWire, OP_ELEVATE, OpOk, WirePath};
use soyuz_fs::fault::{FaultKind, FaultOp, FaultPlan, install};
use soyuz_fs::{AttrSet, MoveFast, RenameMode, TrashSupport};

use super::*;
use crate::ctx::FromHelper;
use crate::history::UndoStamp;
use crate::{DeleteMode, PromptResponse, QueueSettings, UndoRecord};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Run,
    Decline,
    Crash,
}

#[derive(Debug)]
struct FakeElevator {
    mode: Mutex<Mode>,
    ops: Mutex<Vec<ElevatedOp>>,
    available: AtomicBool,
}

impl FakeElevator {
    fn new(mode: Mode) -> Arc<FakeElevator> {
        Arc::new(FakeElevator { mode: Mutex::new(mode), ops: Mutex::new(Vec::new()), available: AtomicBool::new(true) })
    }

    fn count(&self) -> usize {
        self.ops.lock().len()
    }
}

impl Elevator for FakeElevator {
    fn available(&self) -> bool {
        self.available.load(Ordering::SeqCst)
    }

    fn run(&self, op: &ElevatedOp, ctl: &OpControl, progress: &mut dyn FnMut(ByteProgress)) -> FsResult<OpOk> {
        self.ops.lock().push(op.clone());
        match *self.mode.lock() {
            Mode::Run => execute(op, ctl, progress),
            Mode::Decline => Err(FsError::with_message(
                FsErrorKind::PermissionDenied,
                OP_ELEVATE,
                None,
                "Administrator rights were not granted",
            )),
            Mode::Crash => Err(FsError::with_message(FsErrorKind::Io, OP_ELEVATE, None, "the elevated helper stopped")),
        }
    }
}

/// What the real helper does, in this process.
fn execute(op: &ElevatedOp, ctl: &OpControl, progress: &mut dyn FnMut(ByteProgress)) -> FsResult<OpOk> {
    let p = WirePath::to_path;
    Ok(match op {
        ElevatedOp::CopyFile { src, dst, opts } => {
            // The copy engine's sink must be `Send`: replay its progress afterwards.
            let mut seen = Vec::new();
            let mut sink = |bp: ByteProgress| seen.push(bp);
            let r = soyuz_fs::copy_file(&p(src), &p(dst), opts, ctl, &mut sink);
            seen.into_iter().for_each(&mut *progress);
            OpOk::Copied(r?)
        }
        ElevatedOp::CreateDir { path, all: true } => soyuz_fs::create_dir_all(&p(path)).map(|_| OpOk::Unit)?,
        ElevatedOp::CreateDir { path, all: false } => soyuz_fs::create_dir(&p(path)).map(|_| OpOk::Unit)?,
        ElevatedOp::CreateFile { path, exclusive } => {
            soyuz_fs::create_file(&p(path), *exclusive).map(|_| OpOk::Unit)?
        }
        ElevatedOp::Move { from, to, opts } => match soyuz_fs::try_rename_or_crossdev(&p(from), &p(to), opts)? {
            MoveFast::Renamed => OpOk::Moved(MoveFastWire::Renamed),
            MoveFast::NeedsCopy => OpOk::Moved(MoveFastWire::NeedsCopy),
        },
        ElevatedOp::Rename { from, to, replace } => {
            let mode = if *replace { RenameMode::Replace } else { RenameMode::NoReplace };
            soyuz_fs::rename(&p(from), &p(to), mode).map(|_| OpOk::Unit)?
        }
        ElevatedOp::RenameCaseOnly { path, new_name } => {
            soyuz_fs::rename_case_only(&p(path), new_name).map(|_| OpOk::Unit)?
        }
        ElevatedOp::DeleteFile { path, opts } => soyuz_fs::delete_file(&p(path), opts).map(|_| OpOk::Unit)?,
        ElevatedOp::DeleteEmptyDir { path } => soyuz_fs::delete_empty_dir(&p(path)).map(|_| OpOk::Unit)?,
        ElevatedOp::DeleteLink { path } => soyuz_fs::delete_link(&p(path)).map(|_| OpOk::Unit)?,
        ElevatedOp::RemoveTree { path, opts } => {
            let mut first = None;
            soyuz_fs::remove_tree(&p(path), opts, ctl, &mut |_, r| match r {
                Ok(()) => Control::Continue,
                Err(e) => {
                    first.get_or_insert(e);
                    Control::Stop
                }
            })?;
            if let Some(e) = first {
                return Err(e);
            }
            OpOk::Unit
        }
        ElevatedOp::Trash { path } => OpOk::Trashed(soyuz_fs::trash::trash(&p(path))?),
        ElevatedOp::TrashRestore { item, to } => {
            OpOk::Restored(soyuz_fs::trash::restore(item, to.as_ref().map(WirePath::to_path).as_deref())?)
        }
        ElevatedOp::TrashPurge { item } => soyuz_fs::trash::purge(item).map(|_| OpOk::Unit)?,
        ElevatedOp::SetMeta { path, clear, set, times, mode } => {
            let path = p(path);
            if !clear.is_empty() {
                soyuz_fs::set_attributes(&path, &AttrSet { set: soyuz_core::Attributes::empty(), clear: *clear })?;
            }
            if let Some(t) = times {
                soyuz_fs::set_times(&path, t, false)?;
            }
            if let Some(m) = mode {
                soyuz_fs::set_mode(&path, *m)?;
            }
            if !set.is_empty() {
                soyuz_fs::set_attributes(&path, &AttrSet { set: *set, clear: soyuz_core::Attributes::empty() })?;
            }
            OpOk::Unit
        }
        ElevatedOp::Identity { path } => {
            let s = UndoStamp::try_take(&p(path))?;
            OpOk::Identity { dev: s.dev, id: s.id, size: s.size, modified_ns: s.modified_ns, created_ns: s.created_ns }
        }
    })
}

/// An engine whose access-denied items can go to `el`. `None` when this test process is
/// elevated already (the offer is never made then).
fn elevated_h(el: &Arc<FakeElevator>) -> Option<H> {
    if soyuz_fs::instance::is_elevated() {
        eprintln!("skipped: the test process is elevated, so the helper is never offered");
        return None;
    }
    let el: Arc<dyn Elevator> = el.clone();
    Some(H::with(|c| c.elevator = Some(el)))
}

fn error_prompt(h: &H, id: JobId) -> (FsError, bool) {
    match h.prompt(id) {
        JobPrompt::Error { error, elevate, .. } => (error, elevate),
        other => panic!("expected an error prompt, got {other:?}"),
    }
}

fn skip() -> PromptResponse {
    PromptResponse::Error { action: ErrorAction::Skip, apply_to_all: false }
}

fn permanent(h: &H, paths: &[PathBuf]) -> JobId {
    h.submit(JobKind::Delete { paths: paths.to_vec(), mode: DeleteMode::Permanent })
}

#[test]
fn copy_retries_as_administrator_and_undo_goes_through_the_helper() {
    let el = FakeElevator::new(Mode::Run);
    let Some(h) = elevated_h(&el) else { return };
    write(&h.p("s/a.txt"), b"hello");
    std::fs::create_dir_all(h.p("d")).unwrap();
    let g = install(FaultPlan::new(h.dir.path()).fail(FaultOp::Create, 1, FaultKind::access_denied()));
    let id = h.submit(copy_kind(&[&h.p("s/a.txt")], &h.p("d")));
    let (err, elevate) = error_prompt(&h, id);
    assert_eq!(err.kind, FsErrorKind::PermissionDenied);
    assert!(elevate, "access denied on a local copy offers the helper");
    h.engine.respond(id, PromptResponse::Elevate);
    let s = h.ok(id);
    drop(g);
    assert_eq!((s.items_ok, s.items_failed), (1, 0), "{s:?}");
    assert!(s.elevated);
    assert_eq!(std::fs::read(h.p("d/a.txt")).unwrap(), b"hello");
    assert!(matches!(el.ops.lock().as_slice(), [ElevatedOp::CopyFile { .. }]));
    let entry = &h.engine.history()[0];
    assert!(entry.elevated(), "history badge");
    assert_eq!(entry.records, vec![UndoRecord::Copied { dst: h.p("d/a.txt") }], "the same record as unelevated");
    assert!(!entry.stamps.is_empty());

    // Undo: the permanent delete of the copy is refused too; the helper does it.
    let _g = install(FaultPlan::new(h.p("d")).on_name(FaultOp::Delete, "a.txt", FaultKind::access_denied()));
    let u = h.engine.undo(entry.id).unwrap();
    match h.prompt(u) {
        JobPrompt::TrashUnsupported { .. } => {
            h.engine.respond(u, PromptResponse::TrashUnsupported { permanent: true, apply_to_all: false })
        }
        other => panic!("{other:?}"),
    }
    let (_, elevate) = error_prompt(&h, u);
    assert!(elevate, "a new job needs its own click");
    h.engine.respond(u, PromptResponse::Elevate);
    let s = h.ok(u);
    assert_eq!(s.items_failed, 0, "{s:?}");
    assert!(!h.p("d/a.txt").exists() && h.p("s/a.txt").exists());
    assert!(matches!(el.ops.lock().last(), Some(ElevatedOp::DeleteFile { .. })));
    assert!(h.engine.history()[0].undone);
}

fn two_denied_deletes(h: &H) -> (JobId, soyuz_fs::fault::FaultGuard) {
    write(&h.p("a1"), b"1");
    write(&h.p("a2"), b"2");
    let g = install(FaultPlan::new(h.dir.path()).on_name(FaultOp::Delete, "a1", FaultKind::access_denied()).on_name(
        FaultOp::Delete,
        "a2",
        FaultKind::access_denied(),
    ));
    (permanent(h, &[h.p("a1"), h.p("a2")]), g)
}

#[test]
fn scope_job_asks_once() {
    let el = FakeElevator::new(Mode::Run);
    let Some(h) = elevated_h(&el) else { return };
    assert!(h.engine.queue().elevate_per_job, "default scope: the job");
    let (id, _g) = two_denied_deletes(&h);
    assert!(error_prompt(&h, id).1);
    h.engine.respond(id, PromptResponse::Elevate);
    let s = h.ok(id);
    assert_eq!((s.items_ok, s.items_failed), (2, 0), "{s:?}");
    assert_eq!(el.count(), 2, "the second item went to the helper without asking");
    assert!(!h.p("a1").exists() && !h.p("a2").exists());
}

#[test]
fn scope_item_asks_every_time() {
    let el = FakeElevator::new(Mode::Run);
    let Some(h) = elevated_h(&el) else { return };
    h.engine.set_queue(QueueSettings { elevate_per_job: false, ..h.engine.queue() });
    let (id, _g) = two_denied_deletes(&h);
    for _ in 0..2 {
        assert!(error_prompt(&h, id).1);
        h.engine.respond(id, PromptResponse::Elevate);
        wait_for(Duration::from_secs(20), || {
            let s = h.snap(id);
            (s.state != JobState::WaitingForUser || s.pending_prompt.is_none()).then_some(())
        });
    }
    let s = h.ok(id);
    assert_eq!((s.items_ok, s.items_failed), (2, 0), "{s:?}");
    assert_eq!(el.count(), 2);
}

#[test]
fn declined_fails_the_item_and_stops_offering() {
    let el = FakeElevator::new(Mode::Decline);
    let Some(h) = elevated_h(&el) else { return };
    let (id, _g) = two_denied_deletes(&h);
    assert!(error_prompt(&h, id).1);
    h.engine.respond(id, PromptResponse::Elevate);
    let (err, elevate) = error_prompt(&h, id);
    assert_eq!(err.kind, FsErrorKind::PermissionDenied);
    assert!(!elevate, "declined once: not offered again in this job");
    h.engine.respond(id, skip());
    let s = h.ok(id);
    assert_eq!(s.items_failed, 2, "{s:?}");
    assert_eq!(s.errors[0].1.op, OP_ELEVATE, "the first item fails with the clear message: {:?}", s.errors);
    assert!(!s.elevated);
    assert_eq!(el.count(), 1);
    assert!(h.p("a1").exists() && h.p("a2").exists());
}

#[test]
fn helper_error_asks_again_without_the_offer() {
    let el = FakeElevator::new(Mode::Crash);
    let Some(h) = elevated_h(&el) else { return };
    write(&h.p("a1"), b"1");
    let _g = install(FaultPlan::new(h.dir.path()).on_name(FaultOp::Delete, "a1", FaultKind::access_denied()));
    let id = permanent(&h, &[h.p("a1")]);
    assert!(error_prompt(&h, id).1);
    h.engine.respond(id, PromptResponse::Elevate);
    let (err, elevate) = error_prompt(&h, id);
    assert_eq!(err.op, OP_ELEVATE, "the helper's error is shown");
    assert!(!elevate);
    // Retry: the item works unelevated now (the fault fired once).
    h.engine.respond(id, PromptResponse::Error { action: ErrorAction::Retry, apply_to_all: false });
    let s = h.ok(id);
    assert_eq!((s.items_ok, s.items_failed), (1, 0), "{s:?}");
    assert!(!h.p("a1").exists());
}

#[test]
fn offered_only_for_access_denied_with_a_usable_helper() {
    let el = FakeElevator::new(Mode::Run);
    let Some(h) = elevated_h(&el) else { return };
    let offered = |h: &H, kind: FaultKind| {
        write(&h.p("x"), b"1");
        let _g = install(FaultPlan::new(h.dir.path()).on_name(FaultOp::Delete, "x", kind));
        let id = permanent(h, &[h.p("x")]);
        let elevate = error_prompt(h, id).1;
        h.engine.respond(id, skip());
        h.done(id);
        elevate
    };
    assert!(!offered(&h, FaultKind::io_error()), "other error kinds");
    assert!(offered(&h, FaultKind::access_denied()));
    h.engine.set_queue(QueueSettings { offer_elevated: false, ..h.engine.queue() });
    assert!(!offered(&h, FaultKind::access_denied()), "[jobs] offer_elevated_retry = false");
    h.engine.set_queue(QueueSettings { offer_elevated: true, ..h.engine.queue() });
    el.available.store(false, Ordering::SeqCst);
    assert!(!offered(&h, FaultKind::access_denied()), "the platform cannot elevate");
    assert_eq!(el.count(), 0);
    // No elevator at all: never offered (and nothing else changes).
    let plain = H::new();
    assert!(!offered(&plain, FaultKind::access_denied()));
}

#[test]
fn rename_and_create_through_the_helper() {
    let el = FakeElevator::new(Mode::Run);
    let Some(h) = elevated_h(&el) else { return };
    write(&h.p("old"), b"1");
    let _g = install(FaultPlan::new(h.dir.path()).on_name(FaultOp::Rename, "old", FaultKind::access_denied()).fail(
        FaultOp::Create,
        1,
        FaultKind::access_denied(),
    ));
    let id = h.submit(JobKind::Rename { pairs: vec![(h.p("old"), h.p("new"))] });
    assert!(error_prompt(&h, id).1);
    h.engine.respond(id, PromptResponse::Elevate);
    h.ok(id);
    assert!(h.p("new").exists() && !h.p("old").exists());
    assert!(matches!(el.ops.lock().last(), Some(ElevatedOp::Rename { replace: false, .. })));

    let id = h.submit(JobKind::Create { path: h.p("dir"), kind: crate::CreateKind::Dir });
    assert!(error_prompt(&h, id).1);
    h.engine.respond(id, PromptResponse::Elevate);
    h.ok(id);
    assert!(h.p("dir").is_dir());
    assert!(matches!(el.ops.lock().last(), Some(ElevatedOp::CreateDir { all: false, .. })));
    assert_eq!(h.engine.history().last().unwrap().records, vec![UndoRecord::Created(h.p("dir"))]);
}

#[test]
fn trash_through_the_helper_records_its_item() {
    let el = FakeElevator::new(Mode::Run);
    let Some(h) = elevated_h(&el) else { return };
    if soyuz_fs::trash::trash_support(h.dir.path()) != TrashSupport::Native {
        return;
    }
    *h.probe.trash.lock() = TrashSupport::Native;
    write(&h.p("t.txt"), b"t");
    let _g = install(FaultPlan::new(h.dir.path()).on_name(FaultOp::Rename, "t.txt", FaultKind::access_denied()));
    let id = h.submit(JobKind::Delete { paths: vec![h.p("t.txt")], mode: DeleteMode::Trash });
    assert!(error_prompt(&h, id).1);
    h.engine.respond(id, PromptResponse::Elevate);
    h.ok(id);
    assert!(!h.p("t.txt").exists());
    let entry = &h.engine.history()[0];
    let [UndoRecord::Trashed(item)] = entry.records.as_slice() else { panic!("{:?}", entry.records) };
    assert_eq!(item.original, h.p("t.txt"));
    // Undo restores it from the trash the helper put it in.
    let u = h.engine.undo(entry.id).unwrap();
    h.ok(u);
    assert_eq!(std::fs::read(h.p("t.txt")).unwrap(), b"t");
}

#[test]
fn helper_identity_matches_the_local_stamp() {
    let h = H::new();
    write(&h.p("f"), b"abc");
    let el = FakeElevator::new(Mode::Run);
    let op = ElevatedOp::Identity { path: WirePath::from_path(&h.p("f")) };
    let ok = el.run(&op, &OpControl::default(), &mut |_| {}).unwrap();
    let via = UndoStamp { path: h.p("f"), ..UndoStamp::from_helper(ok).unwrap() };
    assert_eq!(Some(via), UndoStamp::take(&h.p("f")));
    // Only access denied falls back to the helper: a missing item is just unstamped.
    let recs = [UndoRecord::Copied { dst: h.p("gone") }, UndoRecord::Copied { dst: h.p("f") }];
    let stamps = crate::undo::stamp_records(&recs, Some(&*el));
    assert_eq!(stamps.len(), 1);
    assert_eq!(el.count(), 1);
    assert!(<() as FromHelper>::from_helper(OpOk::Unit).is_ok());
    assert!(PathBuf::from_helper(OpOk::Unit).is_err(), "a wrong answer is an error");
}

#[test]
fn summaries_without_the_flag_still_load() {
    let s: crate::JobSummary = serde_json::from_str(
        r#"{"items_ok":1,"items_skipped":0,"items_failed":0,"bytes":0,"elapsed":{"secs":0,"nanos":0},"errors":[],"notes":[]}"#,
    )
    .unwrap();
    assert!(!s.elevated);
    let json = serde_json::to_string(&s).unwrap();
    assert!(!json.contains("elevated"), "not written when false: {json}");
}
