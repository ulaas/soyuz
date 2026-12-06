//! Headless test of the SQLite viewer in the terminal (`view::editor::view::grid` over
//! `formats::grid::sqlite`): F4 on a database (by its magic, a `.db` name) opens its first
//! table with the column names as the header; Ctrl+End reaches the last row (read as a
//! later page in the background); `]` walks to the view and the Schema sheet. The file and
//! its folder are left untouched.

use crossterm::event::{KeyCode, KeyModifiers};
use soyuz_tui::app::App;
use soyuz_tui::view::editor::BodyVm;

use crate::common::{self, Run, Step, ctrl, key, key_mods};

/// The table's text, one string per line.
fn lines(a: &App) -> Vec<String> {
    match a.view().map(|v| &v.editor.body) {
        Some(BodyVm::Grid(g)) => g.lines.iter().map(|l| l.iter().map(|(s, _)| s.as_str()).collect()).collect(),
        _ => Vec::new(),
    }
}

fn first(a: &App) -> String {
    lines(a).into_iter().next().unwrap_or_default()
}

fn listing(dir: &std::path::Path) -> Vec<(String, u64)> {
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

#[test]
fn tui_sqlite_tables_pages_and_schema() {
    let run = common::relaunch(module_path!(), "tui_sqlite_tables_pages_and_schema", |data| {
        let c = rusqlite::Connection::open(data.join("shop.db")).unwrap();
        let mut sql = String::from(
            "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT, price REAL, photo BLOB);
             CREATE VIEW cheap AS SELECT name FROM items WHERE price < 3; BEGIN;",
        );
        for i in 0..3000 {
            sql.push_str(&format!("INSERT INTO items VALUES ({i}, 'Item {i}', {}.5, NULL);", i % 7));
        }
        sql.push_str("COMMIT;");
        c.execute_batch(&sql).unwrap();
    });
    let Run::Child(data) = run else { return };
    let before = listing(&data);
    let mut config = common::test_config();
    config.viewers.sqlite_view.max_rows_per_page = 500;
    let mut app = common::new_app(config, &data);
    let steps = vec![
        Step::new("the listing", |a| common::labels(a) == ["shop.db"], key(KeyCode::Down)),
        Step::new(
            "the database under the cursor",
            |a| common::cursor(a).as_deref() == Some("shop.db"),
            key(KeyCode::F(4)),
        ),
        Step::new(
            "the first table, column names as the header",
            |a| {
                let l = lines(a);
                first(a).starts_with("id · 1")
                    && l.iter().any(|s| s.contains("id") && s.contains("name") && s.contains("price"))
                    && l.iter().any(|s| s.contains("Item 0"))
                    && l.iter().any(|s| s.contains("NULL"))
                    && l.iter().any(|s| s.contains("[items]"))
            },
            key_mods(KeyCode::End, KeyModifiers::CONTROL),
        ),
        Step::new(
            "Ctrl+End: the last row, read as a later page",
            |a| first(a).contains("· 3000") && lines(a).iter().any(|s| s.contains("Item 2999")),
            key(KeyCode::Char(']')),
        ),
        Step::new(
            "]: the view",
            |a| lines(a).iter().any(|s| s.contains("[cheap]")) && lines(a).iter().any(|s| s.contains("Item 0")),
            key(KeyCode::Char(']')),
        ),
        Step::new("]: the schema", |a| lines(a).iter().any(|s| s.contains("CREATE TABLE items")), ctrl('q')),
    ];
    common::run_script(&mut app, steps, 120, 30);
    drop(app);
    assert_eq!(listing(&data), before, "the database and its folder are untouched");
    common::ok();
}
