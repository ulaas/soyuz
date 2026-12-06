//! Headless test of the mail and notebook readers in the terminal (`view::editor::view::doc`):
//! F4 on an `.eml` opens the viewer tab with the subject, the header lines and the body;
//! F4 on an `.ipynb` shows the code cell with its execution count and output.

use crossterm::event::KeyCode;
use soyuz_tui::app::App;
use soyuz_tui::view::editor::{BodyVm, TabKind};

use crate::common::{self, Run, Step, ctrl, key};

const EML: &str = "From: Ann <ann@example.com>\r\n\
To: bob@example.com\r\n\
Subject: Lunch plans\r\n\
Date: Sat, 20 Nov 2021 14:22:01 -0800\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Noon at the usual place?\r\n\
\r\n\
> last week was great\r\n";

const NB: &str = r##"{"nbformat": 4, "nbformat_minor": 5,
 "metadata": {"kernelspec": {"display_name": "Python 3", "language": "python", "name": "python3"}},
 "cells": [
  {"cell_type": "markdown", "metadata": {}, "source": ["# Notebook title"]},
  {"cell_type": "code", "execution_count": 7, "metadata": {}, "source": ["print(6 * 7)"],
   "outputs": [{"output_type": "stream", "name": "stdout", "text": ["42\n"]}]}
 ]}"##;

fn body(a: &App) -> Vec<String> {
    match a.view().map(|v| &v.editor.body) {
        Some(BodyVm::Lines(l)) => l.iter().map(|l| l.text()).collect(),
        _ => Vec::new(),
    }
}

fn in_viewer(a: &App) -> bool {
    a.view().is_some_and(|v| v.editor.tabs.first().is_some_and(|t| t.kind == TabKind::View))
}

#[test]
fn tui_mail_viewer_shows_headers_body_and_quotes() {
    let run = common::relaunch(module_path!(), "tui_mail_viewer_shows_headers_body_and_quotes", |data| {
        std::fs::write(data.join("lunch.eml"), EML).unwrap();
    });
    let Run::Child(data) = run else { return };
    let mut app = common::new_app(common::test_config(), &data);
    let steps = vec![
        Step::new("the listing", |a| common::labels(a) == ["lunch.eml"], key(KeyCode::Down)),
        Step::new(
            "the file under the cursor",
            |a| common::cursor(a).as_deref() == Some("lunch.eml"),
            key(KeyCode::F(4)),
        ),
        Step::new(
            "the message in a viewer tab",
            |a| {
                let l = body(a);
                in_viewer(a)
                    && l.iter().any(|r| r.contains("Lunch plans"))
                    && l.iter().any(|r| r.contains("From: Ann <ann@example.com>"))
                    && l.iter().any(|r| r.contains("Noon at the usual place?"))
                    && l.iter().any(|r| r.contains("│ last week was great"))
            },
            ctrl('q'),
        ),
    ];
    common::run_script(&mut app, steps, 120, 40);
    common::ok();
}

#[test]
fn tui_notebook_viewer_shows_cells_and_outputs() {
    let run = common::relaunch(module_path!(), "tui_notebook_viewer_shows_cells_and_outputs", |data| {
        std::fs::write(data.join("calc.ipynb"), NB).unwrap();
    });
    let Run::Child(data) = run else { return };
    let mut app = common::new_app(common::test_config(), &data);
    let steps = vec![
        Step::new("the listing", |a| common::labels(a) == ["calc.ipynb"], key(KeyCode::Down)),
        Step::new(
            "the file under the cursor",
            |a| common::cursor(a).as_deref() == Some("calc.ipynb"),
            key(KeyCode::F(4)),
        ),
        Step::new(
            "the notebook in a viewer tab",
            |a| {
                let l = body(a);
                in_viewer(a)
                    && l.iter().any(|r| r.contains("Notebook title"))
                    && l.iter().any(|r| r.contains("In [7]:"))
                    && l.iter().any(|r| r.contains("print(6 * 7)"))
                    && l.iter().any(|r| r.trim() == "42")
            },
            ctrl('q'),
        ),
    ];
    common::run_script(&mut app, steps, 120, 40);
    common::ok();
}
