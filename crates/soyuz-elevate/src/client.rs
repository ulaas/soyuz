//! The app side: one [`Client`] per process, shared by every job.
//!
//! Lifecycle: Idle → Starting → Ready, back to Idle when the helper goes away. The first
//! request starts the helper (the OS prompt); requests arriving meanwhile wait for that
//! same start. A failed or declined start fails every request that waited for it and is
//! never retried on its own: a new start (a new prompt) only comes with a new request,
//! i.e. a new click. One thread per helper launches it and then demultiplexes its
//! replies (on Linux the thread that spawned the helper must outlive it: the helper's
//! parent-death signal follows that thread). After `idle` with nothing in flight the
//! client says bye; a crashed helper fails its in-flight requests with `op: "elevate"`.

use std::collections::HashMap;
use std::ffi::OsString;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use soyuz_core::{ByteProgress, FsError, FsErrorKind, FsResult, OpControl};
use soyuz_fs::elevate::{HelperProcess, IpcStream, Launch};

use crate::proto::{FromHelper, PROTO, ToHelper};
use crate::wire::{read_frame, write_frame};
use crate::{ClientConfig, ElevatedOp, Elevator, OP_ELEVATE, OpOk};

/// How long a start may wait for the OS prompt and the helper's hello.
const START_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// How often waiting threads look at their job's control.
const POLL: Duration = Duration::from_millis(100);
/// After a cancel, how long to wait for the helper's answer before giving up on it.
/// After a separate launcher exits successfully (Windows: the prompt was approved and the
/// helper exists), how long its hello may take. A helper that fails its attach checks
/// can't signal the app (the app's copy of the pipe's client end keeps it open), so
/// without this the start would wait the whole [`START_TIMEOUT`].
const HELLO_AFTER_LAUNCH: Duration = Duration::from_secs(30);

const CANCEL_GRACE: Duration = Duration::from_secs(15);

/// "Administrator rights were not granted" (the prompt was declined or dismissed).
pub fn not_granted(detail: Option<&str>) -> FsError {
    let msg = match detail {
        Some(d) => format!("Administrator rights were not granted: {d}"),
        None => "Administrator rights were not granted".to_string(),
    };
    FsError::with_message(FsErrorKind::PermissionDenied, OP_ELEVATE, None, msg)
}

/// A failure of the channel or the helper process.
pub fn transport(msg: impl Into<String>) -> FsError {
    FsError::with_message(FsErrorKind::Io, OP_ELEVATE, None, msg)
}

enum Reply {
    Progress(ByteProgress),
    Done(Result<OpOk, FsError>),
}

struct Conn {
    writer: Mutex<IpcStream>,
    /// For breaking the channel from any thread.
    breaker: IpcStream,
    pending: Mutex<HashMap<u64, mpsc::Sender<Reply>>>,
    last_activity: Mutex<Instant>,
    closing: AtomicBool,
    ended: AtomicBool,
    helper_pid: u32,
}

impl Conn {
    fn send(&self, msg: &ToHelper) -> std::io::Result<()> {
        let mut w = self.writer.lock().map_err(|_| std::io::Error::other("poisoned"))?;
        write_frame(&mut *w, msg)
    }
    fn touch(&self) {
        if let Ok(mut t) = self.last_activity.lock() {
            *t = Instant::now();
        }
    }
    fn idle_for(&self) -> Duration {
        self.last_activity.lock().map(|t| t.elapsed()).unwrap_or_default()
    }
    fn in_flight(&self) -> usize {
        self.pending.lock().map(|p| p.len()).unwrap_or(0)
    }
    /// Say bye and break the channel a little later (breaking it at once could drop the
    /// bye on Windows) unless the helper hung up first.
    fn close(self: &Arc<Self>) {
        if self.closing.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = self.send(&ToHelper::Bye);
        let me = self.clone();
        let _ = std::thread::Builder::new().name("soyuz-elevate-close".into()).spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !me.ended.load(Ordering::SeqCst) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(50));
            }
            me.breaker.shutdown();
        });
    }
}

enum Phase {
    Idle,
    Starting { generation: u64 },
    Ready(Arc<Conn>),
}

struct St {
    phase: Phase,
    generation: u64,
    /// The outcome of a failed start, for the requests that waited on it.
    failed: Option<(u64, FsError)>,
    /// Starts at or below this generation are to be abandoned (shutdown).
    cancelled_upto: u64,
}

struct Shared {
    cfg: Mutex<ClientConfig>,
    launch: Launch,
    st: Mutex<St>,
    cv: Condvar,
    next_id: AtomicU64,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, St> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The app side: one per process, shared by every job.
pub struct Client {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client").field("launch", &self.shared.launch).field("running", &self.is_running()).finish()
    }
}

impl Client {
    pub fn new(cfg: ClientConfig) -> Arc<Client> {
        Client::with_launch(cfg, Launch::Elevated)
    }

    /// A client whose helper is a plain child (`soyuz-elevate-test-helper`), for tests.
    #[doc(hidden)]
    pub fn new_for_tests(cfg: ClientConfig) -> Arc<Client> {
        Client::with_launch(cfg, Launch::PlainForTests)
    }

    fn with_launch(cfg: ClientConfig, launch: Launch) -> Arc<Client> {
        Arc::new(Client {
            shared: Arc::new(Shared {
                cfg: Mutex::new(cfg),
                launch,
                st: Mutex::new(St { phase: Phase::Idle, generation: 0, failed: None, cancelled_upto: 0 }),
                cv: Condvar::new(),
                next_id: AtomicU64::new(1),
            }),
        })
    }

    pub fn set_idle(&self, idle: Duration) {
        if let Ok(mut c) = self.shared.cfg.lock() {
            c.idle = idle;
        }
    }

    /// Stop the helper now (app exit). A later request starts a new one.
    pub fn shutdown(&self) {
        let mut st = self.shared.lock();
        st.cancelled_upto = st.generation;
        if let Phase::Ready(c) = std::mem::replace(&mut st.phase, Phase::Idle) {
            c.close();
        }
        self.shared.cv.notify_all();
    }

    /// A helper is connected.
    pub fn is_running(&self) -> bool {
        matches!(self.shared.lock().phase, Phase::Ready(_))
    }

    /// Process id of the connected helper.
    #[doc(hidden)]
    pub fn helper_pid(&self) -> Option<u32> {
        match &self.shared.lock().phase {
            Phase::Ready(c) => Some(c.helper_pid),
            _ => None,
        }
    }

    /// A connected helper, starting one if needed (waits for the prompt).
    fn ready(&self, ctl: &OpControl) -> FsResult<Arc<Conn>> {
        let sh = &self.shared;
        let mut st = sh.lock();
        let mut waiting_for: Option<u64> = None;
        loop {
            match &st.phase {
                Phase::Ready(c) if !c.closing.load(Ordering::SeqCst) => return Ok(c.clone()),
                Phase::Ready(_) => st.phase = Phase::Idle,
                Phase::Starting { generation } => waiting_for = Some(*generation),
                Phase::Idle => {
                    if let (Some(g), Some((fg, e))) = (waiting_for, &st.failed)
                        && g == *fg
                    {
                        return Err(e.clone());
                    }
                    if waiting_for.is_some() {
                        // The start we waited for was abandoned (shutdown): no new prompt.
                        return Err(transport("the elevated helper was stopped"));
                    }
                    st.generation += 1;
                    let generation = st.generation;
                    st.phase = Phase::Starting { generation };
                    waiting_for = Some(generation);
                    let shared = sh.clone();
                    let spawned = std::thread::Builder::new()
                        .name("soyuz-elevate".into())
                        .spawn(move || launch_and_serve(&shared, generation));
                    if let Err(e) = spawned {
                        st.phase = Phase::Idle;
                        return Err(transport(format!("cannot start a thread: {e}")));
                    }
                }
            }
            if ctl.is_cancelled() {
                return Err(FsError::interrupted(OP_ELEVATE));
            }
            st = sh.cv.wait_timeout(st, POLL).map(|(g, _)| g).unwrap_or_else(|e| e.into_inner().0);
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Elevator for Client {
    fn available(&self) -> bool {
        match self.shared.launch {
            Launch::Elevated => soyuz_fs::elevate::available() && !soyuz_fs::instance::is_elevated(),
            Launch::PlainForTests => true,
        }
    }

    fn run(&self, op: &ElevatedOp, ctl: &OpControl, progress: &mut dyn FnMut(ByteProgress)) -> FsResult<OpOk> {
        // A request the helper would refuse never costs a prompt.
        crate::validate::validate(op)?;
        if !self.available() {
            return Err(FsError::with_message(
                FsErrorKind::Unsupported,
                OP_ELEVATE,
                None,
                "elevation is not available here",
            ));
        }
        let id = self.shared.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        // Register under the state lock: the idle check takes it too, so a bye can never
        // race a new request.
        let conn = loop {
            let conn = self.ready(ctl)?;
            let st = self.shared.lock();
            if matches!(&st.phase, Phase::Ready(c) if Arc::ptr_eq(c, &conn)) && !conn.closing.load(Ordering::SeqCst) {
                if let Ok(mut p) = conn.pending.lock() {
                    p.insert(id, tx.clone());
                }
                conn.touch();
                break conn;
            }
        };
        drop(tx);
        let forget = |conn: &Conn| {
            if let Ok(mut p) = conn.pending.lock() {
                p.remove(&id);
            }
            conn.touch();
        };
        if let Err(e) = conn.send(&ToHelper::Run { id, op: op.clone() }) {
            forget(&conn);
            return Err(transport(format!("cannot reach the elevated helper: {e}")));
        }
        let mut paused = false;
        let mut cancelled_at: Option<Instant> = None;
        loop {
            match rx.recv_timeout(POLL) {
                Ok(Reply::Progress(b)) => progress(b),
                Ok(Reply::Done(r)) => {
                    forget(&conn);
                    return r;
                }
                Err(RecvTimeoutError::Disconnected) => {
                    forget(&conn);
                    return Err(transport("the elevated helper stopped"));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            // Looked at after every reply too: progress can arrive faster than `POLL`.
            if ctl.is_cancelled() {
                match cancelled_at {
                    None => {
                        cancelled_at = Some(Instant::now());
                        let _ = conn.send(&ToHelper::Cancel { id });
                    }
                    Some(t) if t.elapsed() > CANCEL_GRACE => {
                        forget(&conn);
                        return Err(FsError::interrupted(OP_ELEVATE));
                    }
                    Some(_) => {}
                }
            } else if ctl.is_paused() != paused {
                paused = !paused;
                let _ = conn.send(&if paused { ToHelper::Pause { id } } else { ToHelper::Resume { id } });
            }
        }
    }
}

/// A fresh 128-bit nonce as 32 hex digits.
fn new_nonce() -> FsResult<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| transport(format!("no random numbers: {e}")))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Why a launcher that exited before the hello did.
fn exit_error(launch: Launch, launcher_is_helper: bool, code: i32) -> FsError {
    match launch {
        Launch::Elevated if !launcher_is_helper => {
            if code == 1 {
                not_granted(None)
            } else {
                transport(format!("the elevation launcher failed (exit code {code})"))
            }
        }
        Launch::Elevated => match code {
            126 => not_granted(None),
            127 => not_granted(Some("not authorized, or no polkit authentication agent is running")),
            _ => transport(format!("the elevated helper stopped before it was ready (exit code {code})")),
        },
        Launch::PlainForTests => transport(format!("the helper exited before it was ready (exit code {code})")),
    }
}

/// The launch thread: start the helper, wait for its hello, then read its replies until
/// the channel closes.
fn launch_and_serve(sh: &Arc<Shared>, generation: u64) {
    match start(sh, generation) {
        Ok((conn, reader, proc)) => serve(sh, conn, reader, proc),
        Err(e) => {
            let mut st = sh.lock();
            if matches!(st.phase, Phase::Starting { generation: g } if g == generation) {
                st.phase = Phase::Idle;
            }
            st.failed = Some((generation, e));
            sh.cv.notify_all();
        }
    }
}

type Started = (Arc<Conn>, IpcStream, HelperProcess);

fn start(sh: &Arc<Shared>, generation: u64) -> FsResult<Started> {
    let (exe, idle) = {
        let c = sh.cfg.lock().map_err(|_| transport("poisoned"))?;
        (c.exe.clone(), c.idle)
    };
    let nonce = new_nonce()?;
    let args: Vec<OsString> =
        vec![crate::server::HELPER_FLAG.into(), "--idle".into(), idle.as_secs().max(1).to_string().into()];
    let (stream, mut proc) = soyuz_fs::elevate::spawn_helper(&exe, &args, &nonce, sh.launch)?;
    let mut hello_reader = stream.try_clone().map_err(|e| transport(e.to_string()))?;
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new().name("soyuz-elevate-hello".into()).spawn(move || {
        let _ = tx.send(read_frame::<_, FromHelper>(&mut hello_reader));
    });
    let deadline = Instant::now() + START_TIMEOUT;
    let mut exit_code: Option<i32> = None;
    let mut launched_at: Option<Instant> = None;
    let fail = |proc: HelperProcess, stream: &IpcStream, e: FsError| {
        stream.shutdown();
        proc.abandon();
        Err(e)
    };
    let hello = loop {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(r) => break r,
            Err(RecvTimeoutError::Disconnected) => break Ok(None),
            Err(RecvTimeoutError::Timeout) => {}
        }
        if sh.lock().cancelled_upto >= generation {
            return fail(proc, &stream, transport("the elevated helper was stopped"));
        }
        if Instant::now() > deadline {
            return fail(proc, &stream, not_granted(Some("no answer to the prompt")));
        }
        if launched_at.is_some_and(|at| at.elapsed() > HELLO_AFTER_LAUNCH) {
            return fail(proc, &stream, transport("the elevated helper started but did not answer"));
        }
        if exit_code.is_none()
            && let Some(code) = proc.launcher_exit()
        {
            exit_code = Some(code);
            launched_at = Some(Instant::now());
            if code != 0 || proc.launcher_is_helper() {
                let e = exit_error(sh.launch, proc.launcher_is_helper(), code);
                return fail(proc, &stream, e);
            }
        }
    };
    let (pid, same_user, elevated) = match hello {
        Ok(Some(FromHelper::Hello { proto, pid, nonce: n, same_user, elevated, version })) => {
            if proto != PROTO {
                return fail(proc, &stream, transport(format!("the helper speaks protocol {proto} ({version})")));
            }
            if n != nonce {
                return fail(proc, &stream, transport("the helper answered for another launch"));
            }
            (pid, same_user, elevated)
        }
        Ok(None) => {
            let e = match proc.launcher_exit().or(exit_code) {
                Some(code) if code != 0 => exit_error(sh.launch, proc.launcher_is_helper(), code),
                _ => transport("the elevated helper stopped before it was ready"),
            };
            return fail(proc, &stream, e);
        }
        Ok(Some(_)) | Err(_) => return fail(proc, &stream, transport("the elevated helper sent no proper hello")),
    };
    if let Err(e) = proc.finish_handshake(pid, sh.launch) {
        return fail(proc, &stream, e);
    }
    if sh.launch == Launch::Elevated && !elevated {
        log::warn!("soyuz-elevate: the helper started without administrator rights");
    }
    log::info!("soyuz-elevate: helper {pid} ready (same user: {same_user})");
    let writer = stream.try_clone().map_err(|e| transport(e.to_string()))?;
    let breaker = stream.try_clone().map_err(|e| transport(e.to_string()))?;
    let conn = Arc::new(Conn {
        writer: Mutex::new(writer),
        breaker,
        pending: Mutex::new(HashMap::new()),
        last_activity: Mutex::new(Instant::now()),
        closing: AtomicBool::new(false),
        ended: AtomicBool::new(false),
        helper_pid: pid,
    });
    if conn.send(&ToHelper::Welcome).is_err() {
        return fail(proc, &stream, transport("the elevated helper went away"));
    }
    {
        let mut st = sh.lock();
        let current = matches!(st.phase, Phase::Starting { generation: g } if g == generation);
        if !current || st.cancelled_upto >= generation {
            drop(st);
            conn.close();
            return Err(transport("the elevated helper was stopped"));
        }
        st.phase = Phase::Ready(conn.clone());
        sh.cv.notify_all();
    }
    Ok((conn, stream, proc))
}

fn serve(sh: &Arc<Shared>, conn: Arc<Conn>, mut reader: IpcStream, proc: HelperProcess) {
    // Idle watcher: bye after `idle` with nothing in flight.
    {
        let sh = sh.clone();
        let conn = conn.clone();
        let _ = std::thread::Builder::new().name("soyuz-elevate-idle".into()).spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(100));
                if conn.closing.load(Ordering::SeqCst) || conn.ended.load(Ordering::SeqCst) {
                    return;
                }
                let idle = sh.cfg.lock().map(|c| c.idle).unwrap_or(Duration::from_secs(60));
                let mut st = sh.lock();
                if !matches!(&st.phase, Phase::Ready(c) if Arc::ptr_eq(c, &conn)) {
                    return;
                }
                if conn.in_flight() == 0 && conn.idle_for() >= idle {
                    st.phase = Phase::Idle;
                    conn.close();
                    return;
                }
            }
        });
    }
    loop {
        match read_frame::<_, FromHelper>(&mut reader) {
            Ok(Some(FromHelper::Progress { id, delta, done, total })) => {
                if let Some(tx) = conn.pending.lock().ok().and_then(|p| p.get(&id).cloned()) {
                    let _ = tx.send(Reply::Progress(ByteProgress { done, total, delta }));
                }
            }
            Ok(Some(FromHelper::Done { id, result })) => {
                if let Some(tx) = conn.pending.lock().ok().and_then(|mut p| p.remove(&id)) {
                    let _ = tx.send(Reply::Done(result));
                }
                conn.touch();
            }
            Ok(Some(FromHelper::Log { level, msg })) => {
                let level = match level {
                    1 => log::Level::Error,
                    2 => log::Level::Warn,
                    3 => log::Level::Info,
                    _ => log::Level::Debug,
                };
                let msg: String = msg.chars().filter(|c| !c.is_control()).take(2000).collect();
                log::log!(level, "elevated helper: {msg}");
            }
            Ok(Some(FromHelper::Hello { .. })) => {
                log::warn!("soyuz-elevate: a second hello; closing the channel");
                break;
            }
            Ok(None) => break,
            Err(e) => {
                log::warn!("soyuz-elevate: bad frame from the helper: {e}");
                break;
            }
        }
    }
    conn.ended.store(true, Ordering::SeqCst);
    conn.closing.store(true, Ordering::SeqCst);
    conn.breaker.shutdown();
    // In-flight requests see their channel close: "the elevated helper stopped".
    if let Ok(mut p) = conn.pending.lock() {
        p.clear();
    }
    let mut st = sh.lock();
    if matches!(&st.phase, Phase::Ready(c) if Arc::ptr_eq(c, &conn)) {
        st.phase = Phase::Idle;
    }
    sh.cv.notify_all();
    drop(st);
    drop(proc);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonces_are_fresh_and_well_formed() {
        let a = new_nonce().unwrap();
        let b = new_nonce().unwrap();
        assert!(soyuz_fs::elevate::valid_nonce(&a), "{a}");
        assert_ne!(a, b);
    }

    #[test]
    fn exit_codes_map_to_clear_errors() {
        let e = exit_error(Launch::Elevated, false, 1);
        assert_eq!(e.kind, FsErrorKind::PermissionDenied);
        assert_eq!(e.op, OP_ELEVATE);
        assert_eq!(e.message, "Administrator rights were not granted");
        assert_eq!(exit_error(Launch::Elevated, true, 126).message, "Administrator rights were not granted");
        let e = exit_error(Launch::Elevated, true, 127);
        assert!(e.message.contains("polkit authentication agent"), "{}", e.message);
        assert_eq!(exit_error(Launch::Elevated, true, 3).kind, FsErrorKind::Io);
    }

    #[test]
    fn bogus_requests_never_start_a_helper() {
        let c = Client::new_for_tests(ClientConfig {
            exe: std::path::PathBuf::from("does-not-exist"),
            idle: Duration::from_secs(60),
        });
        let op = ElevatedOp::Identity { path: crate::WirePath::Utf8("relative".into()) };
        let e = c.run(&op, &OpControl::new(), &mut |_| {}).unwrap_err();
        assert_eq!(e.op, OP_ELEVATE);
        assert!(!c.is_running());
    }
}
