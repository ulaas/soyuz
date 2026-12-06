//! The real helper protocol end to end, with `soyuz-elevate-test-helper` as a plain child
//! (`Launch::PlainForTests`: no elevation, no image check; the pid, handle / peer
//! credential, nonce and protocol checks are the real ones). Never shows an OS prompt.

#![cfg(any(windows, target_os = "linux"))]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use soyuz_core::{FsErrorKind, OpControl};
use soyuz_elevate::{Client, ClientConfig, ElevatedOp, Elevator, OP_ELEVATE, OpOk, WirePath};
use soyuz_fs::elevate::process_alive;

const EXE: &str = env!("CARGO_BIN_EXE_soyuz-elevate-test-helper");

fn client(idle: Duration) -> Arc<Client> {
    Client::new_for_tests(ClientConfig { exe: PathBuf::from(EXE), idle })
}

fn wp(p: &Path) -> WirePath {
    WirePath::from_path(p)
}

fn run(c: &Client, op: ElevatedOp) -> soyuz_core::FsResult<OpOk> {
    c.run(&op, &OpControl::new(), &mut |_| {})
}

fn wait_until(limit: Duration, mut f: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    f()
}

#[test]
fn copy_create_rename_and_remove_tree_through_the_helper() {
    let d = tempfile::tempdir().unwrap();
    let c = client(Duration::from_secs(60));
    assert!(c.available());
    let tree = d.path().join("tree");
    run(&c, ElevatedOp::CreateDir { path: wp(&tree.join("a").join("b")), all: true }).unwrap();
    assert!(tree.join("a").join("b").is_dir());
    let pid = c.helper_pid().expect("the helper is running");
    assert_ne!(pid, std::process::id());

    let f = tree.join("a").join("f.txt");
    run(&c, ElevatedOp::CreateFile { path: wp(&f), exclusive: true }).unwrap();
    let e = run(&c, ElevatedOp::CreateFile { path: wp(&f), exclusive: true }).unwrap_err();
    assert_eq!(e.kind, FsErrorKind::AlreadyExists, "the helper's own error comes back: {e}");

    let src = d.path().join("data.bin");
    std::fs::write(&src, vec![3u8; 1_000_000]).unwrap();
    let dst = tree.join("copy.bin");
    let mut last = 0;
    let r = c
        .run(
            &ElevatedOp::CopyFile { src: wp(&src), dst: wp(&dst), opts: Default::default() },
            &OpControl::new(),
            &mut |p| last = p.done,
        )
        .unwrap();
    assert!(matches!(r, OpOk::Copied(soyuz_fs::CopyOutcome::Copied { bytes: 1_000_000, .. })), "{r:?}");
    assert_eq!(last, 1_000_000, "progress reached the caller");
    assert_eq!(std::fs::read(&dst).unwrap().len(), 1_000_000);

    let g = tree.join("a").join("g.txt");
    run(&c, ElevatedOp::Rename { from: wp(&f), to: wp(&g), replace: false }).unwrap();
    assert!(g.exists() && !f.exists());
    let OpOk::Identity { size, .. } = run(&c, ElevatedOp::Identity { path: wp(&g) }).unwrap() else {
        panic!("identity")
    };
    assert_eq!(size, Some(0));

    run(&c, ElevatedOp::RemoveTree { path: wp(&tree), opts: Default::default() }).unwrap();
    assert!(!tree.exists());
    assert_eq!(c.helper_pid(), Some(pid), "one helper served everything");
}

#[test]
fn concurrent_requests_share_one_helper() {
    let d = tempfile::tempdir().unwrap();
    let c = client(Duration::from_secs(60));
    std::thread::scope(|s| {
        for i in 0..4 {
            let c = &c;
            let p = d.path().join(format!("dir{i}"));
            s.spawn(move || run(c, ElevatedOp::CreateDir { path: wp(&p), all: false }).unwrap());
        }
    });
    for i in 0..4 {
        assert!(d.path().join(format!("dir{i}")).is_dir());
    }
}

#[test]
fn refused_requests_fail_without_touching_the_disk() {
    let c = client(Duration::from_secs(60));
    let root = if cfg!(windows) { r"C:\" } else { "/" };
    let e =
        run(&c, ElevatedOp::RemoveTree { path: WirePath::Utf8(root.into()), opts: Default::default() }).unwrap_err();
    assert_eq!(e.op, OP_ELEVATE);
    assert!(e.message.contains("refused"), "{e}");
}

#[test]
fn cancel_during_a_big_copy() {
    let d = tempfile::tempdir().unwrap();
    let c = client(Duration::from_secs(60));
    let src = d.path().join("big.bin");
    std::fs::write(&src, vec![1u8; 8 * 1024 * 1024]).unwrap();
    let dst = d.path().join("out.bin");
    let opts = soyuz_fs::CopyOptions {
        throttle_bps: Some(2 * 1024 * 1024),
        chunk: 256 * 1024,
        reflink: soyuz_fs::Reflink::Never,
        ..Default::default()
    };
    let ctl = OpControl::new();
    let started = Instant::now();
    let r = std::thread::scope(|s| {
        let ctl2 = ctl.clone();
        s.spawn(move || {
            std::thread::sleep(Duration::from_millis(700));
            ctl2.cancel();
        });
        c.run(&ElevatedOp::CopyFile { src: wp(&src), dst: wp(&dst), opts }, &ctl, &mut |_| {})
    });
    let e = r.unwrap_err();
    assert!(e.is_cancel(), "{e}");
    assert!(started.elapsed() < Duration::from_secs(3), "cancelled promptly: {:?}", started.elapsed());
    assert!(!dst.exists(), "no partial destination");
    let leftovers: Vec<_> = std::fs::read_dir(d.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(leftovers.len(), 1, "temp file cleaned up: {leftovers:?}");
}

#[test]
fn idle_helper_exits_and_a_new_request_restarts_it() {
    let d = tempfile::tempdir().unwrap();
    let c = client(Duration::from_millis(300));
    run(&c, ElevatedOp::CreateDir { path: wp(&d.path().join("one")), all: false }).unwrap();
    let first = c.helper_pid().unwrap();
    assert!(wait_until(Duration::from_secs(5), || !c.is_running()), "idle bye");
    assert!(wait_until(Duration::from_secs(5), || !process_alive(first)), "the idle helper exited");
    run(&c, ElevatedOp::CreateDir { path: wp(&d.path().join("two")), all: false }).unwrap();
    let second = c.helper_pid().unwrap();
    assert_ne!(first, second);
    assert!(d.path().join("two").is_dir());
}

#[test]
fn dropping_the_client_stops_the_helper() {
    let d = tempfile::tempdir().unwrap();
    let c = client(Duration::from_secs(60));
    run(&c, ElevatedOp::CreateDir { path: wp(&d.path().join("x")), all: false }).unwrap();
    let pid = c.helper_pid().unwrap();
    assert!(process_alive(pid));
    drop(c);
    assert!(wait_until(Duration::from_secs(2), || !process_alive(pid)), "the helper exits within 2 s");
}

#[test]
fn a_bogus_parent_exits_with_code_3() {
    let nonce = "0123456789abcdef0123456789abcdef";
    // Not our parent (Linux) / no such pipe handle (Windows).
    let out = Command::new(EXE)
        .args(["--elevated-helper", "--parent", "4", "--nonce", nonce, "--ipc-handle", "4"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
    let out = Command::new(EXE)
        .args(["--elevated-helper", "--parent", &std::process::id().to_string(), "--nonce", nonce, "--ipc-handle", "4"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3), "our pid but no channel for this nonce");
    let out = Command::new(EXE).args(["--elevated-helper", "--parent", "x"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2), "bad arguments");
    let out = Command::new(EXE).output().unwrap();
    assert_eq!(out.status.code(), Some(2), "not started as a helper");
}

#[test]
fn a_helper_that_dies_fails_the_request_and_is_not_restarted() {
    let d = tempfile::tempdir().unwrap();
    let c = client(Duration::from_secs(60));
    run(&c, ElevatedOp::CreateDir { path: wp(&d.path().join("x")), all: false }).unwrap();
    let pid = c.helper_pid().unwrap();
    // A slow copy in flight, then the helper is killed.
    let src = d.path().join("big.bin");
    std::fs::write(&src, vec![1u8; 4 * 1024 * 1024]).unwrap();
    let opts = soyuz_fs::CopyOptions { throttle_bps: Some(1024 * 1024), chunk: 128 * 1024, ..Default::default() };
    let r = std::thread::scope(|s| {
        s.spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            kill(pid);
        });
        c.run(
            &ElevatedOp::CopyFile { src: wp(&src), dst: wp(&d.path().join("out.bin")), opts },
            &OpControl::new(),
            &mut |_| {},
        )
    });
    let e = r.unwrap_err();
    assert_eq!(e.op, OP_ELEVATE, "{e}");
    assert!(wait_until(Duration::from_secs(5), || !c.is_running()));
}

fn kill(pid: u32) {
    #[cfg(windows)]
    let st = Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).output();
    #[cfg(unix)]
    let st = Command::new("kill").args(["-9", &pid.to_string()]).output();
    assert!(st.unwrap().status.success());
}

#[test]
fn pause_holds_the_copy_and_resume_finishes_it() {
    let d = tempfile::tempdir().unwrap();
    let c = client(Duration::from_secs(60));
    let src = d.path().join("big.bin");
    std::fs::write(&src, vec![1u8; 4 * 1024 * 1024]).unwrap();
    let dst = d.path().join("out.bin");
    let opts = soyuz_fs::CopyOptions { throttle_bps: Some(4 * 1024 * 1024), chunk: 128 * 1024, ..Default::default() };
    let ctl = OpControl::new();
    let done = std::sync::atomic::AtomicU64::new(0);
    let r = std::thread::scope(|s| {
        let (ctl2, done) = (ctl.clone(), &done);
        s.spawn(move || {
            assert!(wait_until(Duration::from_secs(10), || done.load(std::sync::atomic::Ordering::SeqCst) > 0));
            ctl2.pause();
            std::thread::sleep(Duration::from_millis(400));
            let held = done.load(std::sync::atomic::Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(600));
            assert_eq!(done.load(std::sync::atomic::Ordering::SeqCst), held, "no progress while paused");
            assert!(held < 4 * 1024 * 1024);
            ctl2.resume();
        });
        c.run(&ElevatedOp::CopyFile { src: wp(&src), dst: wp(&dst), opts }, &ctl, &mut |p| {
            done.store(p.done, std::sync::atomic::Ordering::SeqCst)
        })
    });
    assert!(matches!(r.unwrap(), OpOk::Copied(_)));
    assert_eq!(std::fs::read(&dst).unwrap().len(), 4 * 1024 * 1024);
}
