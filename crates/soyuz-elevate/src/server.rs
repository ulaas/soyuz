//! The helper process: `soyuz --elevated-helper --parent <pid> --nonce <hex> [--ipc-handle
//! <hex>] [--idle <secs>]`. It attaches to the app's channel (every check of
//! `soyuz_fs::elevate`), says hello, then runs requests until the app says bye, the channel
//! closes, the app process exits or it sits idle far longer than the app's own idle limit.
//! It never opens a window and writes no files: its log lines go back to the app.

use std::collections::HashMap;
use std::ffi::OsString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use soyuz_core::{FsError, FsErrorKind, OpControl};
use soyuz_fs::elevate::{IpcStream, Launch, ParentLink};

use crate::exec::{Policy, execute_with};
use crate::proto::{FromHelper, MAX_IN_FLIGHT, PROTO, ToHelper};
use crate::wire::{read_frame, write_frame};

/// The first argument that makes `soyuz` the helper.
pub const HELPER_FLAG: &str = "--elevated-helper";

/// Exit codes of the helper.
pub const EXIT_OK: i32 = 0;
pub const EXIT_ARGS: i32 = 2;
/// The channel or the parent failed a check (or there is no such parent).
pub const EXIT_ATTACH: i32 = 3;
/// A malformed or out-of-order frame.
pub const EXIT_PROTOCOL: i32 = 5;

/// Idle limit when the app gave none, and its clamp.
const DEFAULT_IDLE: Duration = Duration::from_secs(60);
const IDLE_RANGE: std::ops::RangeInclusive<u64> = 10..=1800;

/// The parsed command line.
#[derive(Debug, PartialEq, Eq)]
pub struct HelperArgs {
    pub parent: u32,
    pub ipc_handle: Option<u64>,
    pub nonce: String,
    pub idle: Duration,
}

/// Parse the arguments after [`HELPER_FLAG`]: each flag once, nothing unknown.
pub fn parse_args(args: &[OsString]) -> Result<HelperArgs, String> {
    let mut parent = None;
    let mut handle = None;
    let mut nonce = None;
    let mut idle = None;
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let flag = flag.to_str().ok_or("non-Unicode argument")?;
        let value = it.next().and_then(|v| v.to_str()).ok_or_else(|| format!("{flag} needs a value"))?;
        let dup = || format!("{flag} given twice");
        match flag {
            "--parent" => {
                let v = value.parse::<u32>().map_err(|_| "bad --parent")?;
                if parent.replace(v).is_some() {
                    return Err(dup());
                }
            }
            "--ipc-handle" => {
                let v = u64::from_str_radix(value, 16).map_err(|_| "bad --ipc-handle")?;
                if handle.replace(v).is_some() {
                    return Err(dup());
                }
            }
            "--nonce" => {
                if !soyuz_fs::elevate::valid_nonce(value) {
                    return Err("bad --nonce".into());
                }
                if nonce.replace(value.to_string()).is_some() {
                    return Err(dup());
                }
            }
            "--idle" => {
                let v = value.parse::<u64>().map_err(|_| "bad --idle")?;
                if idle.replace(Duration::from_secs(v.clamp(*IDLE_RANGE.start(), *IDLE_RANGE.end()))).is_some() {
                    return Err(dup());
                }
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let parent = parent.ok_or("--parent is required")?;
    let nonce = nonce.ok_or("--nonce is required")?;
    if cfg!(windows) && handle.is_none() {
        return Err("--ipc-handle is required".into());
    }
    Ok(HelperArgs { parent, ipc_handle: handle, nonce, idle: idle.unwrap_or(DEFAULT_IDLE) })
}

/// First line of `main`: when started as `--elevated-helper`, run the helper (strict
/// checks, elevated launch only) and return its exit code; otherwise `None`.
pub fn helper_main() -> Option<i32> {
    main_as(Launch::Elevated)
}

/// The test helper binary's entry (`soyuz-elevate-test-helper`): the same helper with
/// [`Launch::PlainForTests`] checks. `soyuz` itself never calls this.
#[doc(hidden)]
pub fn helper_main_test() -> Option<i32> {
    main_as(Launch::PlainForTests)
}

fn main_as(launch: Launch) -> Option<i32> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.first().and_then(|a| a.to_str()) != Some(HELPER_FLAG) {
        return None;
    }
    Some(match parse_args(&args[1..]) {
        Ok(a) => serve(&a, launch),
        Err(_) => EXIT_ARGS,
    })
}

type Writer = Arc<Mutex<IpcStream>>;

fn send(w: &Writer, msg: &FromHelper) -> bool {
    match w.lock() {
        Ok(mut s) => write_frame(&mut *s, msg).is_ok(),
        Err(_) => false,
    }
}

/// Forwards log records to the app (warnings and up; the helper writes no files).
struct Forward(Writer);

impl log::Log for Forward {
    fn enabled(&self, m: &log::Metadata<'_>) -> bool {
        m.level() <= log::Level::Warn
    }
    fn log(&self, r: &log::Record<'_>) {
        if self.enabled(r.metadata()) {
            let mut msg = format!("{}: {}", r.target(), r.args());
            msg.truncate(4000);
            let _ = send(&self.0, &FromHelper::Log { level: r.level() as u8, msg });
        }
    }
    fn flush(&self) {}
}

struct State {
    ops: Mutex<HashMap<u64, Arc<OpControl>>>,
    last_activity: Mutex<Instant>,
    stop: AtomicBool,
}

impl State {
    fn touch(&self) {
        if let Ok(mut t) = self.last_activity.lock() {
            *t = Instant::now();
        }
    }
    fn cancel_all(&self) {
        if let Ok(ops) = self.ops.lock() {
            for c in ops.values() {
                c.cancel();
            }
        }
    }
    fn in_flight(&self) -> usize {
        self.ops.lock().map(|o| o.len()).unwrap_or(0)
    }
}

/// Attach, say hello and serve. Returns the exit code.
pub fn serve(args: &HelperArgs, launch: Launch) -> i32 {
    let Ok((stream, link)) = soyuz_fs::elevate::attach_to_parent(args.parent, args.ipc_handle, &args.nonce, launch)
    else {
        return EXIT_ATTACH;
    };
    let Ok(writer_end) = stream.try_clone() else { return EXIT_ATTACH };
    let writer: Writer = Arc::new(Mutex::new(writer_end));
    if log::set_logger(Box::leak(Box::new(Forward(writer.clone())))).is_ok() {
        log::set_max_level(log::LevelFilter::Warn);
    }
    run_loop(stream, writer, &link, args, launch)
}

fn run_loop(mut reader: IpcStream, writer: Writer, link: &ParentLink, args: &HelperArgs, _launch: Launch) -> i32 {
    let hello = FromHelper::Hello {
        proto: PROTO,
        version: env!("CARGO_PKG_VERSION").to_string(),
        pid: std::process::id(),
        elevated: soyuz_fs::instance::is_elevated(),
        same_user: link.same_user,
        nonce: args.nonce.clone(),
    };
    if !send(&writer, &hello) {
        return EXIT_ATTACH;
    }
    let state = Arc::new(State {
        ops: Mutex::new(HashMap::new()),
        last_activity: Mutex::new(Instant::now()),
        stop: AtomicBool::new(false),
    });
    let policy = Policy { allow_trash: cfg!(windows) && link.same_user };

    std::thread::scope(|s| {
        // Watchdog: the parent's exit, or a backstop far past the app's idle limit.
        let backstop = args.idle * 2 + Duration::from_secs(30);
        let wd_state = state.clone();
        let wd_reader = reader.try_clone();
        s.spawn(move || {
            let Ok(r) = wd_reader else { return };
            while !wd_state.stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(200));
                let idle = wd_state.in_flight() == 0
                    && wd_state.last_activity.lock().map(|t| t.elapsed() > backstop).unwrap_or(true);
                if !soyuz_fs::elevate::parent_alive(link) || idle {
                    wd_state.cancel_all();
                    r.shutdown();
                    return;
                }
            }
        });

        let code = match read_frame::<_, ToHelper>(&mut reader) {
            Ok(Some(ToHelper::Welcome)) => serve_requests(s, &mut reader, &writer, &state, policy),
            Ok(None) => EXIT_OK,
            _ => EXIT_PROTOCOL,
        };
        // Cancel what still runs (the copy engine removes its temp files) and let the
        // workers finish inside the scope.
        state.cancel_all();
        state.stop.store(true, Ordering::SeqCst);
        code
    })
}

fn serve_requests<'s>(
    s: &'s std::thread::Scope<'s, '_>,
    reader: &mut IpcStream,
    writer: &'s Writer,
    state: &'s Arc<State>,
    policy: Policy,
) -> i32 {
    loop {
        let msg = match read_frame::<_, ToHelper>(reader) {
            Ok(Some(m)) => m,
            Ok(None) => return EXIT_OK,
            Err(_) => return EXIT_PROTOCOL,
        };
        state.touch();
        match msg {
            ToHelper::Run { id, op } => {
                let ctl = OpControl::new();
                let refused = {
                    let Ok(mut ops) = state.ops.lock() else { return EXIT_PROTOCOL };
                    if ops.contains_key(&id) {
                        Some("a request with this id is running")
                    } else if ops.len() >= MAX_IN_FLIGHT {
                        Some("too many requests at once")
                    } else {
                        ops.insert(id, ctl.clone());
                        None
                    }
                };
                if let Some(why) = refused {
                    let e = FsError::with_message(FsErrorKind::Io, crate::OP_ELEVATE, None, why);
                    send(writer, &FromHelper::Done { id, result: Err(e) });
                    continue;
                }
                s.spawn(move || {
                    let mut progress = |b: soyuz_core::ByteProgress| {
                        send(writer, &FromHelper::Progress { id, delta: b.delta, done: b.done, total: b.total });
                    };
                    let result = execute_with(&op, policy, &ctl, &mut progress);
                    if let Ok(mut ops) = state.ops.lock() {
                        ops.remove(&id);
                    }
                    state.touch();
                    send(writer, &FromHelper::Done { id, result });
                });
            }
            ToHelper::Cancel { id } | ToHelper::Pause { id } | ToHelper::Resume { id } => {
                let ctl = state.ops.lock().ok().and_then(|o| o.get(&id).cloned());
                if let Some(c) = ctl {
                    match msg {
                        ToHelper::Cancel { .. } => c.cancel(),
                        ToHelper::Pause { .. } => c.pause(),
                        _ => c.resume(),
                    }
                }
            }
            ToHelper::Bye => return EXIT_OK,
            ToHelper::Welcome => return EXIT_PROTOCOL,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    const N: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn argument_parsing_is_strict() {
        let base = ["--parent", "42", "--nonce", N, "--ipc-handle", "1a4"];
        let a = parse_args(&os(&base)).unwrap();
        assert_eq!(a.parent, 42);
        assert_eq!(a.ipc_handle, Some(0x1a4));
        assert_eq!(a.idle, DEFAULT_IDLE);
        let with_idle = [&base[..], &["--idle", "5"]].concat();
        assert_eq!(parse_args(&os(&with_idle)).unwrap().idle, Duration::from_secs(10), "clamped");
        for bad in [
            &["--parent", "42"][..],
            &["--parent", "x", "--nonce", N, "--ipc-handle", "1"],
            &["--parent", "42", "--nonce", "short", "--ipc-handle", "1"],
            &["--parent", "42", "--parent", "43", "--nonce", N, "--ipc-handle", "1"],
            &["--parent", "42", "--nonce", N, "--ipc-handle", "1", "--test-mode", "1"],
            &["--parent", "42", "--nonce", N, "--ipc-handle"],
            &["--parent", "42", "--nonce", N, "--ipc-handle", "zz"],
        ] {
            assert!(parse_args(&os(bad)).is_err(), "{bad:?}");
        }
        if cfg!(windows) {
            assert!(parse_args(&os(&["--parent", "42", "--nonce", N])).is_err(), "Windows needs the handle");
        }
    }
}
