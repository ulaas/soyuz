//! Headless tests of the spreadsheet / CSV viewer's table (`view::editor::view::grid`):
//! F4 opens a CSV as a table with its header row frozen; the arrows move the cell cursor
//! (Shift extends the selection), Ctrl+C copies the selection as TSV, Ctrl+F finds a cell,
//! Ctrl+G goes to a reference.

use crossterm::event::{KeyCode, KeyModifiers};
use soyuz_tui::app::App;
use soyuz_tui::view::editor::{BodyVm, TabKind};

use crate::common::{self, Run, Step, ctrl, key, key_mods, type_text};

/// The table's text, one string per line.
fn lines(a: &App) -> Vec<String> {
    match a.view().map(|v| &v.editor.body) {
        Some(BodyVm::Grid(g)) => g.lines.iter().map(|l| l.iter().map(|(s, _)| s.as_str()).collect()).collect(),
        _ => Vec::new(),
    }
}

/// The formula line starts with `rf` (the cursor's cell).
fn at(rf: &'static str) -> impl Fn(&App) -> bool {
    move |a| lines(a).first().is_some_and(|l| l.split_whitespace().next() == Some(rf))
}

#[test]
fn tui_grid_table_moves_finds_and_copies() {
    let run = common::relaunch(module_path!(), "tui_grid_table_moves_finds_and_copies", |data| {
        let mut csv = String::from("city;population;share\n");
        for i in 0..80 {
            csv.push_str(&format!("Town {i};{};0.{i:02}\n", 1000 + i * 37));
        }
        std::fs::write(data.join("towns.csv"), csv).unwrap();
    });
    let Run::Child(data) = run else { return };
    let mut app = common::new_app(common::test_config(), &data);
    let name = "towns.csv";
    let mut steps = vec![
        Step::new("the listing", move |a| common::labels(a) == [name], key(KeyCode::Down)),
        Step::new("the file under the cursor", move |a| common::cursor(a).as_deref() == Some(name), key(KeyCode::F(4))),
        Step::new(
            "a table in a viewer tab",
            |a| {
                let l = lines(a);
                a.view()
                    .is_some_and(|v| v.editor.focused && v.editor.tabs.first().is_some_and(|t| t.kind == TabKind::View))
                    && l.iter().any(|s| s.contains("city") && s.contains("population"))
                    && l.iter().any(|s| s.contains("Town 0"))
                    && at("A1")(a)
            },
            key(KeyCode::Down),
        ),
        Step::new("Down: A2", at("A2"), key_mods(KeyCode::Right, KeyModifiers::SHIFT)),
        Step::new("Shift+Right extends", at("B2"), key_mods(KeyCode::Down, KeyModifiers::SHIFT)),
        Step::new("Shift+Down extends", at("B3"), ctrl('c')),
        Step::new(
            "copied the selection as TSV",
            |a| a.host.last_copy().is_some_and(|t| t == "Town 0\t1000\r\nTown 1\t1037"),
            key_mods(KeyCode::End, KeyModifiers::CONTROL),
        ),
        Step::new(
            "Ctrl+End: the last cell, the header row still shown",
            |a| {
                at("C81")(a)
                    && lines(a).iter().any(|s| s.contains("city"))
                    && lines(a).iter().any(|s| s.contains("Town 79"))
            },
            ctrl('f'),
        ),
        Step::new("the find bar", |a| lines(a).iter().any(|s| s.starts_with("Find")), key(KeyCode::Char('T'))),
    ];
    type_text(&mut steps, "own 42");
    steps.push(Step::new("found as typed", at("A44"), key(KeyCode::Esc)));
    steps.push(Step::new("the bar closed", |a| !lines(a).iter().any(|s| s.starts_with("Find")), ctrl('g')));
    steps.push(Step::new(
        "the go-to bar",
        |a| lines(a).iter().any(|s| s.starts_with("Go to")),
        key(KeyCode::Char('B')),
    ));
    type_text(&mut steps, "7");
    steps.push(Step::new("typed", |_| true, key(KeyCode::Enter)));
    steps.push(Step::new("went to B7", at("B7"), ctrl('q')));
    common::run_script(&mut app, steps, 100, 24);
    common::ok();
}
