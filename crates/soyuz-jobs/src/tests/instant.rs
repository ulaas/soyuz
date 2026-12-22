//! Instant jobs and jobs that share a folder.

use std::time::Duration;

use super::*;
use crate::{CreateKind, QueueMode};

/// An engine set up like the app's default: `n` jobs at once, on one drive too.
fn parallel(n: usize) -> H {
    H::with(|c| {
        c.max_parallel = n;
        c.default_queue = QueueMode::Parallel;
    })
}

/// Starts a copy of `src` into `dst` that runs for about two seconds.
fn slow_copy(h: &H, src: &str, dst: &str) -> JobId {
    write(&h.p(src), &[1u8; 1_000_000]);
    h.engine.submit(throttled(copy_kind(&[&h.p(src)], &h.p(dst)), 500_000))
}

fn instant(h: &H, kind: JobKind) -> JobId {
    let mut spec = JobSpec::new(kind);
    spec.options.instant = true;
    h.engine.submit(spec)
}

fn rename(h: &H, a: &str, b: &str) -> JobKind {
    JobKind::Rename { pairs: vec![(h.p(a), h.p(b))] }
}

fn running(h: &H, id: JobId) -> bool {
    h.snap(id).state.is_active()
}

#[test]
fn copies_into_one_folder_on_one_drive_fill_max_parallel() {
    let h = parallel(3);
    let ids: Vec<JobId> = (0..5).map(|i| slow_copy(&h, &format!("s/f{i}"), "dst")).collect();
    let mut most = 0;
    wait_for(Duration::from_secs(30), || {
        let snaps = h.engine.snapshots();
        most = most.max(snaps.iter().filter(|s| s.state.is_active()).count());
        snaps.iter().all(|s| s.state.is_terminal()).then_some(())
    });
    assert_eq!(most, 3, "exactly max_parallel at once");
    for (i, id) in ids.into_iter().enumerate() {
        h.ok(id);
        assert_eq!(read(&h.p(&format!("dst/f{i}"))).len(), 1_000_000);
    }
}

#[test]
fn instant_jobs_skip_drive_slots_and_shared_folders() {
    // The strictest queue: one job, one per drive.
    let h = H::with(|c| c.max_parallel = 1);
    write(&h.p("dst/old"), b"x");
    write(&h.p("dst/m"), b"m");
    std::fs::create_dir_all(h.p("sub")).unwrap();
    let copy = slow_copy(&h, "src/big", "dst");
    h.wait_state(copy, |s| *s == JobState::Running);
    let queued = slow_copy(&h, "src/second", "dst");
    // All in the folder the copy writes to, or the one it reads.
    let made = instant(&h, JobKind::Create { path: h.p("dst/new"), kind: CreateKind::Dir });
    let made_src = instant(&h, JobKind::Create { path: h.p("src/new"), kind: CreateKind::Dir });
    let renamed = instant(&h, rename(&h, "dst/old", "dst/renamed"));
    let moved = instant(&h, JobKind::Move { sources: vec![h.p("dst/m")], dest_dir: h.p("sub"), rename_to: None });
    for id in [made, made_src, renamed, moved] {
        h.ok(id);
    }
    assert!(running(&h, copy), "all done while the copy still runs");
    assert_eq!(h.snap(queued).state, JobState::Queued, "instant jobs free no slot for others");
    assert!(h.p("dst/new").is_dir() && h.p("dst/renamed").exists() && h.p("sub/m").exists());
    // Undo of an instant job is instant too.
    let entry = h.engine.undoable_history_of(renamed).expect("undoable");
    h.ok(h.engine.undo(entry).expect("undo"));
    assert!(h.p("dst/old").exists() && running(&h, copy));
    h.engine.cancel_all();
}

#[test]
fn an_instant_rename_waits_for_the_job_using_the_item() {
    let h = parallel(4);
    let copy = slow_copy(&h, "src/tree/big", "other");
    h.wait_state(copy, |s| *s == JobState::Running);
    let renamed = instant(&h, rename(&h, "src/tree", "src/moved"));
    // A new folder in that same tree does not wait, for the copy or the waiting rename.
    h.ok(instant(&h, JobKind::Create { path: h.p("src/tree/new"), kind: CreateKind::Dir }));
    assert!(running(&h, copy));
    assert_eq!(h.snap(renamed).state, JobState::Queued);
    assert_eq!(h.snap(renamed).io.blocked, Some(crate::Blocked::SameFolders(Some(copy))));
    h.ok(copy);
    h.ok(renamed);
    assert!(h.p("src/moved/new").is_dir());
}

#[test]
fn a_move_to_another_drive_queues() {
    let h = parallel(1);
    h.probe.devices.lock().extend([(h.p("d1"), 11), (h.p("d2"), 22)]);
    write(&h.p("d1/f"), b"f");
    let copy = slow_copy(&h, "src/big", "dst");
    h.wait_state(copy, |s| *s == JobState::Running);
    let moved = instant(&h, JobKind::Move { sources: vec![h.p("d1/f")], dest_dir: h.p("d2"), rename_to: None });
    let blocked =
        wait_for(Duration::from_secs(5), || h.snap(moved).io.blocked.filter(|b| *b != crate::Blocked::Probing));
    assert_eq!(blocked, crate::Blocked::Parallel(1));
    h.ok(copy);
    h.ok(moved);
}

#[test]
fn steps_that_build_on_each_other_keep_their_order() {
    let h = parallel(4);
    write(&h.p("src/f"), b"f");
    // A script's plan, submitted in one go.
    let a = h.submit(JobKind::Create { path: h.p("plan"), kind: CreateKind::Dir });
    let b = h.submit(copy_kind(&[&h.p("src/f")], &h.p("plan")));
    let c = h.submit(rename(&h, "plan/f", "plan/g"));
    let d = h.submit(rename(&h, "plan", "done"));
    for id in [a, b, c, d] {
        h.ok(id);
    }
    assert_eq!(read(&h.p("done/g")), b"f");
}
