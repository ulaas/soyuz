//! Headless test of the document viewer on a presentation (`view::editor::view::doc`):
//! F4 on a PPTX opens the viewer tab with a header per slide and the "Slide 1 of 3"
//! status line, `]` steps to the next slide, `S` lists the slides in the sidebar.

use std::io::{Cursor, Write};

use crossterm::event::KeyCode;
use soyuz_tui::app::App;
use soyuz_tui::view::editor::{BodyVm, TabKind};

use crate::common::{self, Run, Step, ctrl, key};

fn deck() -> Vec<u8> {
    let slide = |title: &str, body: &str| {
        format!(
            r#"<p:sld xmlns:p="p" xmlns:a="a"><p:cSld><p:spTree>
            <p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>{title}</a:t></a:r></a:p></p:txBody></p:sp>
            <p:sp><p:nvSpPr><p:nvPr><p:ph idx="1"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>{body}</a:t></a:r></a:p></p:txBody></p:sp>
            </p:spTree></p:cSld></p:sld>"#
        )
    };
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default();
    for (i, (t, b)) in [("Kickoff", "Goals"), ("Roadmap", "Milestones"), ("Wrap up", "Questions")].iter().enumerate() {
        w.start_file(format!("ppt/slides/slide{}.xml", i + 1), opts).unwrap();
        w.write_all(slide(t, b).as_bytes()).unwrap();
    }
    w.finish().unwrap().into_inner()
}

fn lines(a: &App) -> Vec<String> {
    match a.view().map(|v| &v.editor.body) {
        Some(BodyVm::Lines(l)) => l.iter().map(|l| l.text()).collect(),
        _ => Vec::new(),
    }
}

fn status(a: &App) -> String {
    lines(a).iter().rev().find(|l| !l.trim().is_empty()).cloned().unwrap_or_default()
}

#[test]
fn tui_slides_step_and_list() {
    let run = common::relaunch(module_path!(), "tui_slides_step_and_list", |data| {
        std::fs::write(data.join("deck.pptx"), deck()).unwrap();
    });
    let Run::Child(data) = run else { return };
    let mut app = common::new_app(common::test_config(), &data);
    let steps = vec![
        Step::new("the listing", |a| common::labels(a) == ["deck.pptx"], key(KeyCode::Down)),
        Step::new(
            "the file under the cursor",
            |a| common::cursor(a).as_deref() == Some("deck.pptx"),
            key(KeyCode::F(4)),
        ),
        Step::new(
            "the slides in a viewer tab",
            |a| {
                let l = lines(a);
                a.view().is_some_and(|v| v.editor.tabs.first().is_some_and(|t| t.kind == TabKind::View))
                    && l.iter().any(|r| r.contains("Slide 1") && r.contains("──"))
                    && l.iter().any(|r| r.contains("Kickoff"))
                    && l.iter().any(|r| r.contains("• Goals"))
                    && status(a).contains("Slide 1 of 3")
            },
            key(KeyCode::Char(']')),
        ),
        Step::new("the next slide", |a| status(a).contains("Slide 2 of 3"), key(KeyCode::Char('s'))),
        Step::new(
            "the slide list",
            |a| {
                let l = lines(a);
                l.first().is_some_and(|r| r.starts_with("Slides"))
                    && l.iter().any(|r| r.contains("2. Roadmap"))
                    && l.iter().any(|r| r.contains("3. Wrap up"))
            },
            ctrl('q'),
        ),
    ];
    common::run_script(&mut app, steps, 200, 40);
    common::ok();
}
