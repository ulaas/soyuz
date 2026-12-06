//! Headless test of the CAD viewer in the terminal (`view::editor::view::cad`): F4 on a
//! DXF opens a viewer tab whose body is the drawing on a Braille canvas, the layer list
//! (layers off in the file unticked) and the facts.

use crossterm::event::KeyCode;
use soyuz_tui::app::App;
use soyuz_tui::view::editor::BodyVm;

use crate::common::{self, Run, Step, ctrl, key};

const PLAN: &str = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1027\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n\
0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n0\nLAYER\n2\nWalls\n70\n0\n62\n7\n0\nLAYER\n2\nFurniture\n70\n0\n62\n-3\n0\nENDTAB\n0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n8\nWalls\n90\n4\n70\n1\n10\n0\n20\n0\n10\n4000\n20\n0\n10\n4000\n20\n3000\n10\n0\n20\n3000\n\
0\nCIRCLE\n8\nFurniture\n10\n2000\n20\n1500\n40\n500\n0\nENDSEC\n0\nEOF\n";

fn body(a: &App) -> Vec<String> {
    match a.view().map(|v| &v.editor.body) {
        Some(BodyVm::Message(l)) => l.clone(),
        _ => Vec::new(),
    }
}

#[test]
fn tui_cad_viewer_draws_braille_and_layers() {
    let run = common::relaunch(module_path!(), "tui_cad_viewer_draws_braille_and_layers", |data| {
        std::fs::write(data.join("plan.dxf"), PLAN).unwrap();
    });
    let Run::Child(data) = run else { return };
    let mut app = common::new_app(common::test_config(), &data);
    let steps = vec![
        Step::new("the listing", |a| common::labels(a) == ["plan.dxf"], key(KeyCode::Down)),
        Step::new(
            "the file under the cursor",
            |a| common::cursor(a).as_deref() == Some("plan.dxf"),
            key(KeyCode::F(4)),
        ),
        Step::new(
            "the drawing, its layers and facts",
            |a| {
                let b = body(a);
                b.iter().any(|l| l.chars().any(|c| ('\u{2801}'..='\u{28FF}').contains(&c)))
                    && b.iter().any(|l| l.contains("■ Walls (1)"))
                    && b.iter().any(|l| l.contains("□ Furniture (1)"))
                    && b.iter().any(|l| l.contains("AutoCAD 2013"))
                    && b.iter().any(|l| l.contains("4000 × 3000 mm"))
            },
            ctrl('q'),
        ),
    ];
    common::run_script(&mut app, steps, 100, 40);
    common::ok();
}
