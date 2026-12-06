use std::path::Path;
use std::time::{Duration, Instant};

use rusqlite::Connection;

use super::*;
use crate::formats::{self, OwnedInput, ViewModel};

fn caps() -> Caps {
    Caps::default()
}

fn make(dir: &Path, name: &str, sql: &str) -> PathBuf {
    let p = dir.join(name);
    let c = Connection::open(&p).unwrap();
    c.execute_batch(sql).unwrap();
    drop(c);
    p
}

fn listing(dir: &Path) -> Vec<(String, u64)> {
    let mut v: Vec<(String, u64)> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (e.file_name().to_string_lossy().into_owned(), e.metadata().unwrap().len())
        })
        .collect();
    v.sort();
    v
}

fn open(p: &Path) -> GridModel {
    load(Input::Path(p), &caps(), &LoadCtl::default()).unwrap()
}

/// Wait for a background page of `sheet` to land.
fn settle(m: &GridModel, sheet: usize) {
    let t = Instant::now();
    while (m.source.busy(sheet) || m.source.status(sheet) == SheetStatus::Loading)
        && t.elapsed() < Duration::from_secs(20)
    {
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn fact<'a>(m: &'a GridModel, label: &str) -> Option<&'a str> {
    m.facts.iter().find(|(k, _)| k == label).map(|(_, v)| v.as_str())
}

const SHOP: &str = "
    CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL, price REAL, photo BLOB, note);
    INSERT INTO items VALUES (1, 'Apple', 1.25, x'89504E470D0A1A0A0000000D49484452AABB', NULL);
    INSERT INTO items VALUES (2, 'Pear', 2.5, NULL, 'ripe');
    INSERT INTO items VALUES (9223372036854775807, 'Big', NULL, x'', 'max');
    CREATE TABLE orders (id INTEGER PRIMARY KEY AUTOINCREMENT, item INTEGER REFERENCES items(id), qty INTEGER);
    INSERT INTO orders (item, qty) VALUES (1, 3), (2, 7);
    CREATE INDEX orders_item ON orders(item);
    CREATE VIEW cheap AS SELECT name, price FROM items WHERE price < 2;
    CREATE TRIGGER t_orders AFTER INSERT ON orders BEGIN UPDATE items SET note = 'sold' WHERE id = NEW.item; END;
    PRAGMA user_version = 7;
    PRAGMA application_id = 1234;
";

#[test]
fn tables_views_schema_and_facts() {
    let dir = tempfile::tempdir().unwrap();
    let p = make(dir.path(), "shop.db", SHOP);
    let before = listing(dir.path());
    let m = open(&p);
    let names: Vec<(String, SheetKind)> = m.source.sheets().iter().map(|s| (s.name.clone(), s.kind)).collect();
    let want = [
        ("items".to_string(), SheetKind::Table),
        ("orders".to_string(), SheetKind::Table),
        ("cheap".to_string(), SheetKind::View),
        (tr!("viewer-grid-sqlite-schema").to_string(), SheetKind::Schema),
    ];
    assert_eq!(names, want);
    assert_eq!(m.first_sheet, 0);
    assert_eq!(fact(&m, tr!("viewer-grid-sqlite-fact-tables")), Some("2"));
    assert_eq!(fact(&m, tr!("viewer-grid-sqlite-fact-views")), Some("1"));
    assert_eq!(fact(&m, tr!("viewer-grid-sqlite-fact-indexes")), Some("1"));
    assert_eq!(fact(&m, tr!("viewer-grid-sqlite-fact-triggers")), Some("1"));
    assert_eq!(fact(&m, tr!("viewer-grid-sqlite-fact-user-version")), Some("7"));
    assert_eq!(fact(&m, tr!("viewer-grid-sqlite-fact-app-id")), Some("0x000004D2"));
    assert_eq!(fact(&m, tr!("viewer-grid-fact-encoding")), Some("UTF-8"));
    assert!(fact(&m, tr!("viewer-grid-sqlite-fact-page-size")).is_some());
    assert!(fact(&m, tr!("viewer-grid-sqlite-fact-written-by")).is_some_and(|v| v.starts_with("3.")));

    // The first table is read at open.
    let d = m.source.data(0).expect("first page read at open");
    assert_eq!((d.rows, d.cols), (3, 5));
    let heads: Vec<(&str, &str)> = d.columns.iter().map(|c| (c.name.as_str(), c.decl.as_str())).collect();
    assert_eq!(heads, [("id", "INTEGER"), ("name", "TEXT"), ("price", "REAL"), ("photo", "BLOB"), ("note", "")]);
    assert!(!d.header, "column names are in the header, not in row 0");
    assert_eq!(d.get(0, 1), Some(&Cell::Text("Apple".into())));
    assert_eq!(d.get(0, 2), Some(&Cell::Number(1.25)));
    assert_eq!(d.get(0, 4), Some(&Cell::Null));
    assert_eq!(d.get(2, 0).map(|c| c.display().into_owned()).as_deref(), Some("9223372036854775807"));
    let blob = d.get(0, 3).unwrap().display().into_owned();
    assert!(blob.contains("18") && blob.contains("89 50 4E 47") && blob.ends_with('…'), "{blob}");
    assert!(d.get(2, 3).unwrap().display().contains('0'), "empty blob");

    // A view and the schema.
    m.source.request(2);
    settle(&m, 2);
    let v = m.source.data(2).expect("view read");
    assert_eq!((v.rows, v.cols), (1, 2));
    assert_eq!(v.get(0, 0), Some(&Cell::Text("Apple".into())));
    let s = m.source.data(3).expect("schema at once");
    assert_eq!(s.cols, 4);
    assert!(s.entries().iter().any(|e| e.cell.display().starts_with("CREATE TRIGGER t_orders AFTER INSERT")));
    assert!(s.entries().iter().any(|e| e.cell == Cell::Text("index".into())));

    // sqlite_sequence (AUTOINCREMENT) only with show_system_tables.
    assert!(!m.source.sheets().iter().any(|s| s.name == "sqlite_sequence"));
    let all = Caps { sqlite_system_tables: true, ..caps() };
    let m2 = load(Input::Path(&p), &all, &LoadCtl::default()).unwrap();
    assert!(m2.source.sheets().iter().any(|s| s.name == "sqlite_sequence"));
    drop((m, m2));
    assert_eq!(listing(dir.path()), before, "nothing written or created next to the database");
}

#[test]
fn pages_follow_the_rows_in_view() {
    let dir = tempfile::tempdir().unwrap();
    let mut sql = String::from("CREATE TABLE n (i INTEGER, sq INTEGER); BEGIN;");
    for i in 0..5000 {
        sql.push_str(&format!("INSERT INTO n VALUES ({i}, {});", i * i));
    }
    sql.push_str("COMMIT;");
    let p = make(dir.path(), "n.sqlite", &sql);
    let caps = Caps { sqlite_page_rows: 100, ..caps() };
    let m = load(Input::Path(&p), &caps, &LoadCtl::default()).unwrap();
    let d = m.source.data(0).unwrap();
    assert_eq!(d.rows, 5000, "the whole table scrolls");
    assert_eq!(d.window, Some((0, 100)));
    assert_eq!(d.get(150, 0), None, "not read yet");
    // Rows in view inside the page: nothing to read.
    m.source.want_rows(0, 10, 40);
    assert!(!m.source.busy(0));
    m.source.want_rows(0, 3000, 3030);
    settle(&m, 0);
    let d = m.source.data(0).unwrap();
    let (w0, w1) = d.window.unwrap();
    assert!(w0 <= 3000 && w1 > 3030, "{w0}..{w1}");
    assert_eq!(d.get(3000, 1).map(|c| c.display().into_owned()).as_deref(), Some("9000000"));
    assert_eq!(d.rows, 5000);
    // A wide table: one page stays under max_cells.
    let mut cols: Vec<String> = (0..200).map(|i| format!("c{i}")).collect();
    let create = format!("CREATE TABLE w ({});", cols.join(","));
    cols.iter_mut().for_each(|c| *c = "1".into());
    let mut sql = create;
    for _ in 0..300 {
        sql.push_str(&format!("INSERT INTO w VALUES ({});", cols.join(",")));
    }
    let p = make(dir.path(), "w.db", &sql);
    let caps = Caps { sqlite_page_rows: 100_000, max_cells: 10_000, ..Caps::default() };
    let m = load(Input::Path(&p), &caps, &LoadCtl::default()).unwrap();
    let d = m.source.data(0).unwrap();
    assert_eq!(d.window, Some((0, 50)));
    assert_eq!(d.rows, 300);
    assert!(d.cell_count() as u64 <= 10_000);
}

#[test]
fn hostile_names_and_values() {
    let dir = tempfile::tempdir().unwrap();
    let long = "x".repeat(5000);
    let sql = format!(
        r#"
        CREATE TABLE "we""ird]'name" ("co""l" TEXT, "br]ack" INT, `tick` INT);
        INSERT INTO "we""ird]'name" VALUES ('a', 1, 2);
        CREATE TABLE "{long}" (v);
        INSERT INTO "{long}" VALUES (zeroblob(100000));
        CREATE TABLE "line
break" (v);
        INSERT INTO "line
break" VALUES ('{big}');
        CREATE TABLE "a; DROP TABLE x; --" (v);
        INSERT INTO "a; DROP TABLE x; --" VALUES (1);
        CREATE TABLE "ééééé şğ" (v);
        CREATE TABLE gone (v);
        CREATE VIEW broken AS SELECT v FROM gone;
        DROP TABLE gone;
        CREATE VIEW uses_fn AS SELECT random() AS r;
        "#,
        big = "é".repeat(100_000),
    );
    let p = make(dir.path(), "evil.db", &sql);
    let before = listing(dir.path());
    let m = open(&p);
    let n = m.source.sheets().len();
    for i in 0..n {
        let _ = m.source.load_sheet(i, &caps(), &LoadCtl::default());
        let _ = m.source.status(i);
    }
    let find = |pred: &dyn Fn(&str) -> bool| m.source.sheets().iter().position(|s| pred(&s.name)).unwrap();
    let weird = find(&|s| s.starts_with("we\"ird"));
    let d = m.source.data(weird).expect("quoted identifiers read");
    let heads: Vec<&str> = d.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(heads, ["co\"l", "br]ack", "tick"]);
    assert_eq!(d.get(0, 0), Some(&Cell::Text("a".into())));
    let long_i = find(&|s| s.starts_with("xxx"));
    assert!(m.source.sheets()[long_i].name.chars().count() <= NAME_CHARS + 1, "shown name is cut");
    let d = m.source.data(long_i).expect("the full name is used in SQL");
    assert!(d.get(0, 0).unwrap().display().contains("100000"));
    let lb = find(&|s| s.starts_with("line"));
    assert!(!m.source.sheets()[lb].name.contains('\n'));
    let d = m.source.data(lb).unwrap();
    let t = d.get(0, 0).unwrap().display().into_owned();
    assert_eq!(t.chars().count(), TEXT_CHARS + 1, "cut with …");
    let inj = find(&|s| s.starts_with("a; DROP"));
    assert!(m.source.data(inj).is_some());
    let broken = find(&|s| s == "broken");
    assert!(matches!(m.source.status(broken), SheetStatus::Failed(_)), "{:?}", m.source.status(broken));
    // A view calling a function: trusted_schema=OFF refuses it, or it reads; never a panic.
    let _ = m.source.status(find(&|s| s == "uses_fn"));
    drop(m);
    assert_eq!(listing(dir.path()), before);
}

#[test]
fn read_only_by_construction() {
    let dir = tempfile::tempdir().unwrap();
    let p = make(dir.path(), "ro.db", SHOP);
    let before = listing(dir.path());
    let c = open_path(&p).unwrap();
    assert!(c.execute("DELETE FROM items", []).is_err());
    assert!(c.execute("CREATE TABLE x (a)", []).is_err());
    assert!(c.execute_batch("ATTACH DATABASE 'other.db' AS o").is_err());
    assert!(c.query_row("SELECT load_extension('nope')", [], |r| r.get::<_, String>(0)).is_err());
    assert!(c.execute_batch("PRAGMA journal_mode = WAL").is_err());
    assert!(c.execute_batch("VACUUM").is_err());
    assert_eq!(c.query_row("SELECT count(*) FROM items", [], |r| r.get::<_, i64>(0)).unwrap(), 3);
    drop(c);
    assert_eq!(listing(dir.path()), before);
    assert!(!dir.path().join("other.db").exists());
}

#[test]
fn wal_databases_on_disk_and_in_memory() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("wal.db");
    {
        let c = Connection::open(&p).unwrap();
        c.execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE t (a); INSERT INTO t VALUES (1), (2);").unwrap();
    }
    assert!(!dir.path().join("wal.db-wal").exists(), "checkpointed on close");
    let before = listing(dir.path());
    let m = open(&p);
    assert_eq!(fact(&m, tr!("viewer-grid-sqlite-fact-journal")), Some(&*tr!("viewer-grid-sqlite-journal-wal")));
    assert_eq!(m.source.data(0).unwrap().rows, 2);
    assert!(m.warnings.is_empty());
    drop(m);
    assert_eq!(listing(dir.path()), before, "no -wal / -shm created");
    // The same bytes (an archive entry, the preview): deserialized read-only.
    let bytes = std::fs::read(&p).unwrap();
    let m = load(Input::Bytes(&bytes), &caps(), &LoadCtl::default()).unwrap();
    assert_eq!(m.source.data(0).unwrap().rows, 2);
    // A pending -wal next to the file: warned about.
    std::fs::write(dir.path().join("wal.db-wal"), b"junk").unwrap();
    let m = open(&p);
    assert_eq!(m.warnings, [tr!("viewer-grid-sqlite-wal-pending").to_string()]);
}

#[test]
fn bytes_and_guarded_load() {
    let dir = tempfile::tempdir().unwrap();
    let p = make(dir.path(), "shop.db", SHOP);
    let bytes: Arc<[u8]> = std::fs::read(&p).unwrap().into();
    let m = formats::load_guarded(Format::Sqlite, OwnedInput::Bytes(bytes.clone()), &caps(), &|| false).unwrap();
    let ViewModel::Grid(g) = m else { panic!("grid") };
    assert_eq!(g.format, Format::Sqlite);
    assert_eq!(g.source.data(0).unwrap().rows, 3);
    // Pages of a bytes model reuse the deserialized copy.
    g.source.request(2);
    settle(&g, 2);
    assert!(g.source.data(2).is_some());
    // Over the byte cap: refused before copying.
    let small = Caps { max_file_bytes: 100, ..caps() };
    assert!(matches!(load(Input::Bytes(&bytes), &small, &LoadCtl::default()), Err(LoadError::TooLarge { .. })));
    // Cancelled at once.
    let gone = || true;
    assert_eq!(load(Input::Path(&p), &caps(), &LoadCtl::new(&gone)).err(), Some(LoadError::Cancelled));
}

#[test]
fn corrupt_files_never_panic() {
    let dir = tempfile::tempdir().unwrap();
    let p = make(dir.path(), "good.db", SHOP);
    let good = std::fs::read(&p).unwrap();
    let mut cases: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"SQLite format 3\0".to_vec(),
        SQLITE_MAGIC.iter().copied().chain(std::iter::repeat_n(0xFF, 4000)).collect(),
        good[..good.len() / 2].to_vec(),
        good[..100].to_vec(),
        b"not a database at all, just text".to_vec(),
    ];
    // Flip bytes through the file (page headers, cell pointers, the schema).
    let mut seed = 0x2545_F491_u32;
    for _ in 0..40 {
        let mut b = good.clone();
        for _ in 0..24 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let at = 100 + (seed as usize) % (b.len() - 100);
            b[at] = (seed >> 8) as u8;
        }
        cases.push(b);
    }
    // A header claiming a giant page size and page count.
    let mut b = good.clone();
    b[16] = 0;
    b[17] = 1;
    b[28..32].copy_from_slice(&u32::MAX.to_be_bytes());
    cases.push(b);
    for (i, bytes) in cases.iter().enumerate() {
        let caps = Caps { parse_timeout: Duration::from_secs(5), ..caps() };
        if let Ok(m) = load(Input::Bytes(bytes), &caps, &LoadCtl::default()) {
            for s in 0..m.source.sheets().len() {
                let _ = m.source.load_sheet(s, &caps, &LoadCtl::default());
                let _ = m.source.data(s);
            }
        }
        let f = dir.path().join(format!("bad{i}.db"));
        std::fs::write(&f, bytes).unwrap();
        if let Ok(m) = load(Input::Path(&f), &caps, &LoadCtl::default()) {
            m.source.request(m.source.sheets().len().saturating_sub(2));
            settle(&m, m.source.sheets().len().saturating_sub(2));
        }
    }
    assert!(matches!(load(Input::Bytes(b"hello"), &caps(), &LoadCtl::default()), Err(LoadError::Malformed(_))));
}

#[test]
fn values_and_names() {
    assert_eq!(quote("a\"b"), "\"a\"\"b\"");
    assert_eq!(cell_of(ValueRef::Integer(i64::MIN)).display(), "-9223372036854775808");
    assert!(cell_of(ValueRef::Integer(3)).is_numeric());
    assert!(cell_of(ValueRef::Null).is_placeholder());
    assert_eq!(cell_of(ValueRef::Text(b"\xFFok")).display(), "\u{FFFD}ok");
    let b = cell_of(ValueRef::Blob(&[1, 2, 3]));
    assert!(b.display().ends_with("01 02 03"), "{}", b.display());
    assert_eq!(one_line("CREATE TABLE t (\n  a INT,\n\tb\n)"), "CREATE TABLE t ( a INT, b )");
    assert_eq!(shown_name("a\nb"), "a b");
}

#[test]
fn uris() {
    if cfg!(windows) {
        assert_eq!(
            uri(Path::new(r"C:\Data\my db#1?.sqlite")),
            "file:///C:/Data/my%20db%231%3F.sqlite?mode=ro&immutable=1"
        );
        assert_eq!(uri(Path::new(r"\\?\C:\x\a.db")), "file:///C:/x/a.db?mode=ro&immutable=1");
        assert_eq!(uri(Path::new(r"\\srv\share\a.db")), "file:////srv/share/a.db?mode=ro&immutable=1");
        assert_eq!(uri(Path::new(r"\\?\UNC\srv\share\a.db")), "file:////srv/share/a.db?mode=ro&immutable=1");
    } else {
        assert_eq!(uri(Path::new("/home/u/a b%.db")), "file:///home/u/a%20b%25.db?mode=ro&immutable=1");
    }
    // Names with URI characters open (the file is found, not a query string).
    let dir = tempfile::tempdir().unwrap();
    let p = make(dir.path(), "odd #name 100% ü.db", "CREATE TABLE t (a); INSERT INTO t VALUES (1);");
    assert_eq!(open(&p).source.data(0).unwrap().rows, 1);
}
