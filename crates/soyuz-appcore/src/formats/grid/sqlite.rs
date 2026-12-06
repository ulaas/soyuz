//! SQLite databases in the grid (format `Sqlite`; agent Q, `docs/VIEWERS-CONTRACT.md`).
//!
//! Every table and view is a sheet ([`SheetKind::Table`] / [`SheetKind::View`]), sorted by
//! name, and a last "Schema" sheet lists the database's `CREATE` statements. A sheet holds
//! one *page* of rows (`[viewers.sqlite_view] max_rows_per_page`, fewer when the table is
//! wide: one page stays under `[viewers] max_cells`) read with `LIMIT` / `OFFSET`; its
//! [`SheetData::rows`] is the whole table's row count, so the painters scroll the whole
//! table and [`GridSource::want_rows`] reads the page around the rows in view.
//!
//! The database is untrusted and must never change:
//! * a file is opened through a URI with `mode=ro&immutable=1` and
//!   `SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_URI | SQLITE_OPEN_NO_MUTEX`: no locks, no
//!   `-journal` / `-wal` / `-shm` files are created next to it (tested). The price of
//!   `immutable`: changes still sitting in a `-wal` file are not seen (a warning says so);
//! * bytes (archive entries, the preview's capped read) are copied into SQLite's memory
//!   ([`Connection::deserialize_read_exact`], read-only); a WAL-mode header is switched to
//!   rollback in the copy so the in-memory database opens;
//! * `PRAGMA query_only`, `trusted_schema=OFF`, the defensive flag, triggers off, a busy
//!   timeout of 0 and an authorizer that allows only reads (`SELECT`, column reads, the
//!   functions SQLite ships minus `load_extension`, the few pragmas used here). Extension
//!   loading is never enabled (SQLite's default; the authorizer refuses it too);
//! * every statement runs under a progress handler that stops it when the tab closes
//!   (cancel flags), at `[viewers] parse_timeout_secs` or past a VM work budget;
//! * names (tables, views, columns) are quoted as identifiers (`"…"`, inner quotes
//!   doubled), never pasted into SQL; texts are cut at [`TEXT_CHARS`], BLOBs shown as
//!   `<blob N bytes>` plus a hex prefix.
//!
//! Files on disk are read in place, so `[viewers] max_file_mib` does not apply to them
//! (only the pages in view are read); bytes are capped by it as usual.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::config::DbConfig;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};

use super::{
    Cell, ColumnHead, GridModel, GridSource, MAX_ROWS, SheetBuilder, SheetData, SheetInfo, SheetKind, SheetStatus,
    lock, tidy_message,
};
use crate::formats::{Caps, Format, Input, LoadCtl, LoadError, SQLITE_MAGIC};
use crate::services::guard;

/// Most characters of a text cell kept (the painters show one line).
pub const TEXT_CHARS: usize = 2000;
/// Bytes of a BLOB shown in hex.
const BLOB_PREFIX: usize = 16;
/// Characters of a `CREATE` statement kept on the Schema sheet.
const SQL_CHARS: usize = 20_000;
/// Rows of `sqlite_master` read (the rest is left out with a warning).
const MAX_SCHEMA_ROWS: usize = 100_000;
/// Tables and views listed as sheets.
const MAX_SHEETS: usize = 10_000;
/// Characters of a sheet name shown (the full name is used in SQL).
const NAME_CHARS: usize = 200;
/// The progress handler runs every this many VM instructions…
const PROGRESS_OPS: i32 = 10_000;
/// …and stops a statement after this many calls (about 3·10⁹ instructions).
const OP_BUDGET_CALLS: u64 = 300_000;
/// How often the row loops call [`LoadCtl::check`].
const CHECK_ROWS: u32 = 256;

/// Where the database comes from.
enum Src {
    Path(PathBuf),
    Bytes(Arc<[u8]>),
}

/// The database: a file reopened for every read (an open handle would keep the file from
/// being renamed or deleted while the tab is open), or bytes deserialized once and kept.
struct Db {
    src: Src,
    mem: Mutex<Option<Connection>>,
}

impl Db {
    /// Run `f` on a hardened read-only connection.
    fn with<R>(&self, f: impl FnOnce(&mut Connection) -> Result<R, LoadError>) -> Result<R, LoadError> {
        match &self.src {
            Src::Path(p) => {
                let mut c = open_path(p)?;
                f(&mut c)
            }
            Src::Bytes(b) => {
                let mut g = lock(&self.mem);
                if g.is_none() {
                    *g = Some(open_bytes(b)?);
                }
                match g.as_mut() {
                    Some(c) => {
                        let r = f(c);
                        let _ = c.progress_handler(0, None::<fn() -> bool>);
                        r
                    }
                    None => Err(LoadError::Malformed(String::new())),
                }
            }
        }
    }
}

/// When a statement must stop: a cancel flag, the deadline or the work budget.
#[derive(Clone)]
struct Stop {
    cancel: Vec<Arc<AtomicBool>>,
    deadline: Instant,
    calls: Arc<AtomicU64>,
}

impl Stop {
    fn new(caps: &Caps, cancel: Vec<Arc<AtomicBool>>) -> Stop {
        Stop { cancel, deadline: Instant::now() + caps.parse_timeout, calls: Arc::new(AtomicU64::new(0)) }
    }

    /// The same flags with an earlier deadline (a step that may give up, like counting).
    fn sooner(&self, within: Duration) -> Stop {
        Stop {
            deadline: self.deadline.min(Instant::now() + within),
            calls: Arc::new(AtomicU64::new(0)),
            ..self.clone()
        }
    }

    fn cancelled(&self) -> bool {
        self.cancel.iter().any(|f| f.load(Ordering::Relaxed))
    }

    fn hit(&self) -> bool {
        self.cancelled()
            || self.calls.fetch_add(1, Ordering::Relaxed) >= OP_BUDGET_CALLS
            || Instant::now() >= self.deadline
    }

    fn tripped(&self) -> bool {
        self.cancelled() || self.calls.load(Ordering::Relaxed) >= OP_BUDGET_CALLS || Instant::now() >= self.deadline
    }

    /// Stop the next statements on `c` when this stop says so.
    fn arm(&self, c: &mut Connection) {
        let s = self.clone();
        let _ = c.progress_handler(PROGRESS_OPS, Some(move || s.hit()));
    }

    /// A SQLite error as a [`LoadError`]: a stop we asked for, else the message (tidied:
    /// it may quote names from the file).
    fn err(&self, e: &rusqlite::Error) -> LoadError {
        if self.cancelled() {
            LoadError::Cancelled
        } else if self.tripped() {
            LoadError::TimedOut
        } else {
            LoadError::Malformed(tidy_message(&e.to_string()))
        }
    }
}

// ---- opening ---------------------------------------------------------------------------

/// `p` as an SQLite URI that opens it read-only and immutable.
fn uri(p: &Path) -> String {
    let s = p.to_string_lossy();
    // Windows verbatim paths: `\\?\C:\x` → `C:\x`, `\\?\UNC\srv\share` → `\\srv\share`.
    let s = match s.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => s.strip_prefix(r"\\?\").unwrap_or(&s).to_string(),
    };
    let s = if cfg!(windows) { s.replace('\\', "/") } else { s };
    let mut out = String::from("file:");
    if s.starts_with('/') {
        // `/home/x` → `file:///home/x`; `//srv/share/x` → `file:////srv/share/x`.
        out.push_str("//");
    } else {
        // `C:/x` → `file:///C:/x` (SQLite drops the slash before a drive letter).
        out.push_str("///");
    }
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/:".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out.push_str("?mode=ro&immutable=1");
    out
}

fn open_err(e: &rusqlite::Error) -> LoadError {
    LoadError::Malformed(tidy_message(&e.to_string()))
}

fn open_path(p: &Path) -> Result<Connection, LoadError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let mut c = Connection::open_with_flags(uri(p), flags).map_err(|e| open_err(&e))?;
    harden(&mut c)?;
    Ok(c)
}

fn open_bytes(b: &[u8]) -> Result<Connection, LoadError> {
    if b.len() < 100 {
        return Err(LoadError::Malformed(tr!("viewer-grid-sqlite-not-db").to_string()));
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let mut c = Connection::open_in_memory_with_flags(flags).map_err(|e| open_err(&e))?;
    // The copy of a WAL database must say "rollback journal" to open in memory.
    let mut head = [0u8; 100];
    head.copy_from_slice(&b[..100]);
    for v in &mut head[18..20] {
        if *v == 2 {
            *v = 1;
        }
    }
    let reader = (&head[..]).chain(&b[100..]);
    c.deserialize_read_exact(rusqlite::MAIN_DB, reader, b.len(), true).map_err(|e| open_err(&e))?;
    harden(&mut c)?;
    Ok(c)
}

/// The pragmas a read here uses (the authorizer allows these and nothing else).
const READ_PRAGMAS: &[&str] = &[
    "page_size",
    "page_count",
    "encoding",
    "user_version",
    "application_id",
    "freelist_count",
    "table_xinfo",
    "table_info",
];

/// Only reads: no writes, attaches, schema changes, transactions or extension loading.
fn authorize(ctx: AuthContext<'_>) -> Authorization {
    match ctx.action {
        AuthAction::Select | AuthAction::Read { .. } | AuthAction::Recursive => Authorization::Allow,
        AuthAction::Function { function_name } if !function_name.eq_ignore_ascii_case("load_extension") => {
            Authorization::Allow
        }
        AuthAction::Pragma { pragma_name, pragma_value }
            if READ_PRAGMAS.iter().any(|p| p.eq_ignore_ascii_case(pragma_name))
                && (pragma_value.is_none() || pragma_name.to_ascii_lowercase().starts_with("table_")) =>
        {
            Authorization::Allow
        }
        _ => Authorization::Deny,
    }
}

fn harden(c: &mut Connection) -> Result<(), LoadError> {
    let e = |e: rusqlite::Error| open_err(&e);
    c.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true).map_err(e)?;
    c.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false).map_err(e)?;
    c.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false).map_err(e)?;
    c.busy_timeout(Duration::ZERO).map_err(e)?;
    c.execute_batch("PRAGMA query_only = ON; PRAGMA trusted_schema = OFF;").map_err(e)?;
    c.authorizer(Some(authorize)).map_err(e)?;
    Ok(())
}

// ---- values ----------------------------------------------------------------------------

/// `name` quoted as an SQL identifier.
pub fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Text of a value (lossy; cut at `max` characters with `…`; at most `4 × max` bytes are
/// decoded, whatever the value's size).
fn text_of(v: ValueRef<'_>, max: usize) -> String {
    match v {
        ValueRef::Null => String::new(),
        ValueRef::Integer(i) => i.to_string(),
        ValueRef::Real(f) => f.to_string(),
        ValueRef::Text(b) | ValueRef::Blob(b) => cut(b, max),
    }
}

fn cut(b: &[u8], max: usize) -> String {
    let head = &b[..b.len().min(max.saturating_mul(4))];
    let s = String::from_utf8_lossy(head);
    let mut out: String = s.chars().take(max).collect();
    if out.len() < s.len() || head.len() < b.len() {
        out.push('…');
    }
    out
}

/// A database value as a grid cell.
pub fn cell_of(v: ValueRef<'_>) -> Cell {
    match v {
        ValueRef::Null => Cell::Null,
        // Exact digits (an f64 would round past 2^53); still a number for sums.
        ValueRef::Integer(i) => Cell::Formatted(i as f64, i.to_string()),
        ValueRef::Real(f) => Cell::Number(f),
        ValueRef::Text(b) => Cell::Text(cut(b, TEXT_CHARS)),
        ValueRef::Blob(b) => Cell::Blob(blob_text(b)),
    }
}

/// `<blob 1234 bytes> 89 50 4E 47 0D 0A 1A 0A …`.
fn blob_text(b: &[u8]) -> String {
    let mut s = tr!("viewer-grid-sqlite-blob", bytes = b.len().to_string()).to_string();
    for x in b.iter().take(BLOB_PREFIX) {
        s.push_str(&format!(" {x:02X}"));
    }
    if b.len() > BLOB_PREFIX {
        s.push_str(" …");
    }
    s
}

/// Whitespace runs as single spaces (a `CREATE` statement on one line).
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A name for display: no control characters, at most [`NAME_CHARS`].
fn shown_name(s: &str) -> String {
    let mut out: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(NAME_CHARS).collect();
    if s.chars().count() > NAME_CHARS {
        out.push('…');
    }
    out
}

// ---- reading ---------------------------------------------------------------------------

/// One row of `sqlite_master`.
#[derive(Clone, Debug)]
struct SchemaRow {
    kind: String,
    name: String,
    table: String,
    sql: String,
}

/// What [`load`] learns at open.
struct Overview {
    schema: Vec<SchemaRow>,
    more_schema: bool,
    pragmas: Vec<(&'static str, String)>,
}

fn overview(c: &mut Connection, stop: &Stop, ctl: &LoadCtl<'_>) -> Result<Overview, LoadError> {
    stop.arm(c);
    let mut st = c.prepare("SELECT type, name, tbl_name, sql FROM sqlite_master").map_err(|e| stop.err(&e))?;
    let mut rows = st.query([]).map_err(|e| stop.err(&e))?;
    let (mut schema, mut more_schema) = (Vec::new(), false);
    while let Some(r) = rows.next().map_err(|e| stop.err(&e))? {
        if schema.len() % CHECK_ROWS as usize == 0 {
            ctl.check()?;
        }
        if schema.len() >= MAX_SCHEMA_ROWS {
            more_schema = true;
            break;
        }
        let get = |i: usize, max: usize| r.get_ref(i).map(|v| text_of(v, max)).unwrap_or_default();
        schema.push(SchemaRow {
            kind: get(0, 32),
            name: get(1, 1 << 16),
            table: get(2, 1 << 16),
            sql: get(3, SQL_CHARS),
        });
    }
    drop(rows);
    drop(st);
    let mut pragmas = Vec::new();
    for p in ["page_size", "page_count", "encoding", "user_version", "application_id", "freelist_count"] {
        ctl.check()?;
        let v = c.query_row(&format!("PRAGMA {p}"), [], |r| r.get_ref(0).map(|v| text_of(v, 64)));
        if let Ok(v) = v {
            pragmas.push((p, v));
        }
    }
    Ok(Overview { schema, more_schema, pragmas })
}

/// A page of rows as read.
struct Page {
    data: SheetData,
    /// `Some(n)` when the rows were counted this time (`n == None`: counting gave up).
    total: Option<Option<u32>>,
}

/// Read rows `start..start + limit` of `name` (a table or view).
fn read_page(
    c: &mut Connection,
    name: &str,
    start: u32,
    total: Option<Option<u32>>,
    caps: &Caps,
    stop: &Stop,
    ctl: Option<&LoadCtl<'_>>,
) -> Result<Page, LoadError> {
    let q = quote(name);
    // Declared types, by column name (best effort: a broken view has none).
    stop.arm(c);
    let mut types: Vec<(String, String)> = Vec::new();
    if let Ok(mut st) = c.prepare("SELECT name, type FROM pragma_table_xinfo(?1)")
        && let Ok(mut rows) = st.query([name])
    {
        while let Ok(Some(r)) = rows.next() {
            let n = r.get_ref(0).map(|v| text_of(v, 1 << 16)).unwrap_or_default();
            let t = r.get_ref(1).map(|v| text_of(v, 64)).unwrap_or_default();
            types.push((n, t));
            if types.len() > 70_000 {
                break;
            }
        }
    }
    // The row count, once, with a quarter of the time (a slow view stays uncounted).
    let counted = match total {
        Some(_) => None,
        None => {
            let s = stop.sooner(caps.parse_timeout / 4);
            s.arm(c);
            let n = c.query_row(&format!("SELECT count(*) FROM {q}"), [], |r| r.get::<_, i64>(0));
            if stop.cancelled() {
                return Err(LoadError::Cancelled);
            }
            Some(n.ok().map(|n| u32::try_from(n.max(0)).unwrap_or(u32::MAX)))
        }
    };
    let known = counted.or(total).flatten();
    stop.arm(c);
    let mut st = c.prepare(&format!("SELECT * FROM {q} LIMIT ?1 OFFSET ?2")).map_err(|e| stop.err(&e))?;
    let names: Vec<String> = st.column_names().map(str::to_string).collect();
    let ncols = names.len().max(1) as u64;
    let limit = (u64::from(caps.sqlite_page_rows.max(1)).min(caps.max_cells / ncols)).max(1);
    let mut rows = st.query(rusqlite::params![limit as i64, i64::from(start)]).map_err(|e| stop.err(&e))?;
    let mut b = SheetBuilder::new(caps.max_cells);
    let mut n: u32 = 0;
    while let Some(r) = rows.next().map_err(|e| stop.err(&e))? {
        if n.is_multiple_of(CHECK_ROWS)
            && let Some(ctl) = ctl
        {
            ctl.check()?;
        }
        let row = start.saturating_add(n);
        if row >= MAX_ROWS {
            break;
        }
        for col in 0..names.len() {
            let cell = r.get_ref(col).map(cell_of).unwrap_or(Cell::Null);
            b.push(row, col as u32, cell);
        }
        n += 1;
    }
    let mut d = b.finish();
    d.header = false;
    d.label_col = false;
    d.cols = names.len() as u32;
    let end = start.saturating_add(n);
    d.window = Some((start, end));
    let full = u64::from(n) == limit;
    d.rows = match known {
        Some(t) => t.max(end),
        // Uncounted: one more row while pages keep coming full, so scrolling reads on.
        None => end.saturating_add(u32::from(full)),
    };
    if d.rows > MAX_ROWS {
        d.rows = MAX_ROWS;
        d.truncated = true;
    }
    d.columns = names
        .into_iter()
        .map(|n| {
            let decl = types.iter().find(|(c, _)| *c == n).map(|(_, t)| t.clone()).unwrap_or_default();
            ColumnHead { name: shown_name(&n), decl: shown_name(&decl) }
        })
        .collect();
    Ok(Page { data: d, total: counted })
}

/// The Schema sheet: type, name, table and `CREATE` statement of every schema object.
fn schema_sheet(rows: &[SchemaRow], caps: &Caps) -> SheetData {
    let mut b = SheetBuilder::new(caps.max_cells);
    for (i, s) in rows.iter().enumerate() {
        let r = i as u32;
        let sql = if s.sql.is_empty() { Cell::Null } else { Cell::Text(one_line(&s.sql)) };
        for (c, cell) in [Cell::Text(s.kind.clone()), Cell::Text(s.name.clone()), Cell::Text(s.table.clone()), sql]
            .into_iter()
            .enumerate()
        {
            if !b.push(r, c as u32, cell) {
                break;
            }
        }
    }
    let mut d = b.finish();
    d.header = false;
    d.label_col = false;
    d.cols = 4;
    d.rows = rows.len().min(MAX_ROWS as usize) as u32;
    let head = |k: &str| ColumnHead { name: k.to_string(), decl: String::new() };
    d.columns = vec![
        head(tr!("viewer-grid-sqlite-col-type")),
        head(tr!("viewer-grid-sqlite-col-name")),
        head(tr!("viewer-grid-sqlite-col-table")),
        head(tr!("viewer-grid-sqlite-col-sql")),
    ];
    d
}

// ---- the source ------------------------------------------------------------------------

/// A sheet's table / view (`None`: the Schema sheet).
struct SqlSheet {
    name: Option<String>,
}

#[derive(Default)]
struct Slot {
    data: Option<Arc<SheetData>>,
    /// `None`: not counted yet; `Some(None)`: counting gave up.
    total: Option<Option<u32>>,
    /// The page start being read.
    loading: Option<u32>,
    /// The sheet could not be read at all.
    failed: Option<String>,
    /// A later page that failed (not retried).
    bad_start: Option<u32>,
}

struct SqliteSource {
    infos: Vec<SheetInfo>,
    sheets: Arc<Vec<SqlSheet>>,
    slots: Arc<Vec<Mutex<Slot>>>,
    db: Arc<Db>,
    caps: Caps,
    closed: Arc<AtomicBool>,
}

impl Drop for SqliteSource {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Relaxed);
    }
}

fn store(slots: &[Mutex<Slot>], sheet: usize, start: u32, r: Result<Page, LoadError>) {
    let Some(slot) = slots.get(sheet) else { return };
    let mut s = lock(slot);
    s.loading = None;
    match r {
        Ok(p) => {
            if let Some(t) = p.total {
                s.total = Some(t);
            }
            s.data = Some(Arc::new(p.data));
            s.failed = None;
            s.bad_start = None;
        }
        Err(e) if s.data.is_none() => s.failed = Some(e.to_string()),
        Err(_) => s.bad_start = Some(start),
    }
}

impl SqliteSource {
    /// Read the page at `start` of sheet `sheet` in the background (one read at a time).
    fn start(&self, sheet: usize, start: u32) {
        let Some(slot) = self.slots.get(sheet) else { return };
        let Some(name) = self.sheets.get(sheet).and_then(|s| s.name.clone()) else { return };
        let total = {
            let mut s = lock(slot);
            if s.loading.is_some() {
                return;
            }
            s.loading = Some(start);
            s.total
        };
        let (db, slots, caps, closed) = (self.db.clone(), self.slots.clone(), self.caps.clone(), self.closed.clone());
        let spawned = std::thread::Builder::new().name("soyuz-sqlite-page".into()).spawn(move || {
            let abandon = Arc::new(AtomicBool::new(false));
            let (flag, gone) = (abandon.clone(), closed.clone());
            let stale = || closed.load(Ordering::Relaxed);
            let c = caps.clone();
            let r = guard::run_guarded("soyuz-sqlite-page-read", caps.parse_timeout, &stale, move || {
                let stop = Stop::new(&c, vec![flag, gone]);
                db.with(|conn| read_page(conn, &name, start, total, &c, &stop, None))
            });
            if r.is_err() {
                abandon.store(true, Ordering::Relaxed);
            }
            store(&slots, sheet, start, r.map_err(LoadError::from).and_then(|x| x));
        });
        if let Err(e) = spawned {
            store(&self.slots, sheet, start, Err(LoadError::Io(e.to_string())));
        }
    }

    /// Read page 0 of `sheet` on this thread (the first sheet at open).
    fn load_now(&self, sheet: usize, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<(), LoadError> {
        let Some(slot) = self.slots.get(sheet) else { return Ok(()) };
        let Some(name) = self.sheets.get(sheet).and_then(|s| s.name.clone()) else { return Ok(()) };
        {
            let mut s = lock(slot);
            if let Some(f) = &s.failed {
                return Err(LoadError::Malformed(f.clone()));
            }
            if s.data.is_some() || s.loading.is_some() {
                return Ok(());
            }
            s.loading = Some(0);
        }
        let stop = Stop::new(caps, vec![self.closed.clone()]);
        let r = self.db.with(|c| read_page(c, &name, 0, None, caps, &stop, Some(ctl)));
        let out = r.as_ref().map(|_| ()).map_err(Clone::clone);
        store(&self.slots, sheet, 0, r);
        out
    }
}

impl GridSource for SqliteSource {
    fn sheets(&self) -> &[SheetInfo] {
        &self.infos
    }

    fn cell(&self, sheet: usize, row: u32, col: u32) -> Option<Cell> {
        self.data(sheet)?.get(row, col).cloned()
    }

    fn load_sheet(&self, sheet: usize, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<(), LoadError> {
        self.load_now(sheet, caps, ctl)
    }

    fn status(&self, sheet: usize) -> SheetStatus {
        let Some(slot) = self.slots.get(sheet) else { return SheetStatus::Failed(String::new()) };
        let s = lock(slot);
        match (&s.failed, &s.data, s.loading) {
            (Some(f), _, _) => SheetStatus::Failed(f.clone()),
            (None, Some(_), _) => SheetStatus::Ready,
            (None, None, Some(_)) => SheetStatus::Loading,
            (None, None, None) => SheetStatus::Pending,
        }
    }

    fn data(&self, sheet: usize) -> Option<Arc<SheetData>> {
        lock(self.slots.get(sheet)?).data.clone()
    }

    fn request(&self, sheet: usize) {
        let pending = self.slots.get(sheet).is_some_and(|s| {
            let s = lock(s);
            s.data.is_none() && s.loading.is_none() && s.failed.is_none()
        });
        if pending {
            self.start(sheet, 0);
        }
    }

    fn want_rows(&self, sheet: usize, first: u32, last: u32) {
        let Some(slot) = self.slots.get(sheet) else { return };
        let start = {
            let s = lock(slot);
            if s.loading.is_some() || s.failed.is_some() {
                return;
            }
            let Some(d) = &s.data else { return };
            let Some((w0, w1)) = d.window else { return };
            let last = last.min(d.rows.saturating_sub(1));
            let first = first.min(last);
            let size = w1.saturating_sub(w0).max(1);
            let covered = first >= w0 && first < w1 && (last < w1 || last - first >= size);
            if covered || (w0 == w1 && first >= w0) {
                return;
            }
            let start = first.saturating_sub(size / 4);
            if s.bad_start == Some(start) {
                return;
            }
            start
        };
        self.start(sheet, start);
    }

    fn busy(&self, sheet: usize) -> bool {
        self.slots.get(sheet).is_some_and(|s| lock(s).loading.is_some())
    }
}

// ---- load ------------------------------------------------------------------------------

/// The first 100 bytes of the file (its header).
fn file_head(p: &Path) -> Result<Vec<u8>, LoadError> {
    let f = std::fs::File::open(p).map_err(|e| LoadError::Io(e.to_string()))?;
    let mut head = Vec::with_capacity(100);
    f.take(100).read_to_end(&mut head).map_err(|e| LoadError::Io(e.to_string()))?;
    Ok(head)
}

/// Open a database: list its tables and views, read the first one's first page.
pub fn load(input: Input<'_>, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<GridModel, LoadError> {
    let (src, head) = match input {
        Input::Path(p) => (Src::Path(p.to_path_buf()), file_head(p)?),
        Input::Bytes(_) => {
            let b = input.read_capped(caps.max_file_bytes)?;
            let head = b[..b.len().min(100)].to_vec();
            (Src::Bytes(Arc::from(&*b)), head)
        }
    };
    if head.len() < 100 || !head.starts_with(SQLITE_MAGIC) {
        return Err(LoadError::Malformed(tr!("viewer-grid-sqlite-not-db").to_string()));
    }
    let wal_path = match &src {
        Src::Path(p) => Some(PathBuf::from(format!("{}-wal", p.display()))),
        Src::Bytes(_) => None,
    };
    let db = Arc::new(Db { src, mem: Mutex::new(None) });
    let closed = Arc::new(AtomicBool::new(false));
    let stop = Stop::new(caps, vec![closed.clone()]);
    let ov = db.with(|c| overview(c, &stop, ctl))?;
    ctl.check()?;

    // Sheets: tables, then views (each by name), then the schema.
    let is_system = |n: &str| n.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("sqlite_"));
    let mut objs: Vec<(SheetKind, &str)> = ov
        .schema
        .iter()
        .filter_map(|s| match s.kind.as_str() {
            "table" if caps.sqlite_system_tables || !is_system(&s.name) => Some((SheetKind::Table, s.name.as_str())),
            "view" => Some((SheetKind::View, s.name.as_str())),
            _ => None,
        })
        .collect();
    objs.sort_by(|a, b| {
        (a.0 != SheetKind::Table, a.1.to_lowercase()).cmp(&(b.0 != SheetKind::Table, b.1.to_lowercase()))
    });
    let mut warnings = Vec::new();
    if objs.len() > MAX_SHEETS || ov.more_schema {
        objs.truncate(MAX_SHEETS);
        warnings.push(tr!("viewer-grid-sqlite-many-objects").to_string());
    }
    let mut infos = Vec::new();
    let mut sheets = Vec::new();
    for (kind, name) in &objs {
        infos.push(SheetInfo { name: shown_name(name), rows: 0, cols: 0, hidden: false, kind: *kind });
        sheets.push(SqlSheet { name: Some(name.to_string()) });
    }
    let schema = schema_sheet(&ov.schema, caps);
    infos.push(SheetInfo {
        name: tr!("viewer-grid-sqlite-schema").to_string(),
        rows: schema.rows,
        cols: schema.cols,
        hidden: false,
        kind: SheetKind::Schema,
    });
    sheets.push(SqlSheet { name: None });
    let slots: Vec<Mutex<Slot>> = sheets.iter().map(|_| Mutex::new(Slot::default())).collect();
    if let Some(last) = slots.last() {
        lock(last).data = Some(Arc::new(schema));
    }

    // Facts.
    // SQLite's own tables (sqlite_sequence, sqlite_stat1) are counted only when listed.
    let count = |k: &str| {
        let own = |s: &&SchemaRow| k != "table" || caps.sqlite_system_tables || !is_system(&s.name);
        ov.schema.iter().filter(|s| s.kind == k).filter(own).count().to_string()
    };
    let mut facts = vec![
        (tr!("viewer-grid-sqlite-fact-tables").to_string(), count("table")),
        (tr!("viewer-grid-sqlite-fact-views").to_string(), count("view")),
        (tr!("viewer-grid-sqlite-fact-indexes").to_string(), count("index")),
        (tr!("viewer-grid-sqlite-fact-triggers").to_string(), count("trigger")),
    ];
    let pragma = |k: &str| ov.pragmas.iter().find(|(p, _)| *p == k).map(|(_, v)| v.clone());
    for (key, label) in [
        ("page_size", tr!("viewer-grid-sqlite-fact-page-size")),
        ("page_count", tr!("viewer-grid-sqlite-fact-pages")),
        ("freelist_count", tr!("viewer-grid-sqlite-fact-free-pages")),
        ("encoding", tr!("viewer-grid-fact-encoding")),
        ("user_version", tr!("viewer-grid-sqlite-fact-user-version")),
    ] {
        if let Some(v) = pragma(key) {
            facts.push((label.to_string(), v));
        }
    }
    if let Some(id) = pragma("application_id").and_then(|v| v.parse::<i64>().ok()).filter(|v| *v != 0) {
        facts.push((tr!("viewer-grid-sqlite-fact-app-id").to_string(), format!("0x{:08X}", id as u32)));
    }
    let wal = head[18] == 2 || head[19] == 2;
    facts.push((
        tr!("viewer-grid-sqlite-fact-journal").to_string(),
        if wal { tr!("viewer-grid-sqlite-journal-wal") } else { tr!("viewer-grid-sqlite-journal-rollback") }
            .to_string(),
    ));
    let version = u32::from_be_bytes([head[96], head[97], head[98], head[99]]);
    if (3_000_000..4_000_000).contains(&version) {
        let v = format!("{}.{}.{}", version / 1_000_000, version / 1000 % 1000, version % 1000);
        facts.push((tr!("viewer-grid-sqlite-fact-written-by").to_string(), v));
    }
    if wal && wal_path.and_then(|p| std::fs::metadata(p).ok()).is_some_and(|m| m.len() > 0) {
        warnings.push(tr!("viewer-grid-sqlite-wal-pending").to_string());
    }

    let first_sheet = 0;
    let src = SqliteSource { infos, sheets: Arc::new(sheets), slots: Arc::new(slots), db, caps: caps.clone(), closed };
    // The first table's first page now (a failure shows on that sheet, not as the file's).
    match src.load_now(first_sheet, caps, ctl) {
        Err(LoadError::Cancelled) => return Err(LoadError::Cancelled),
        Err(LoadError::TimedOut) => return Err(LoadError::TimedOut),
        _ => {}
    }
    Ok(GridModel { format: Format::Sqlite, source: Box::new(src), facts, warnings, first_sheet })
}

#[cfg(test)]
#[path = "sqlite_tests.rs"]
mod tests;
