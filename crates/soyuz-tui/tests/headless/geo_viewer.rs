//! Headless test of the map viewer in the terminal (`view::editor::view::cad`, GPX): F4 on
//! a GPX hike opens a viewer tab with the track on a Braille canvas, its elevation profile
//! as a block sparkline and the track statistics.

use crossterm::event::KeyCode;
use soyuz_tui::app::App;
use soyuz_tui::view::editor::BodyVm;

use crate::common::{self, Run, Step, ctrl, key};

/// A ten-point climb and descent, one fix a minute.
fn hike() -> String {
    let mut s = String::from(
        "<?xml version=\"1.0\"?>\n<gpx version=\"1.1\" creator=\"test\"><trk><name>Ridge</name><trkseg>\n",
    );
    for i in 0..10i32 {
        let ele = 100 + 50 * (5 - (i - 5).abs());
        s.push_str(&format!(
            "<trkpt lat=\"{:.4}\" lon=\"{:.4}\"><ele>{ele}</ele><time>2024-05-01T08:{i:02}:00Z</time></trkpt>\n",
            41.0 + i as f64 * 0.001,
            29.0 + (i % 3) as f64 * 0.001
        ));
    }
    s.push_str("</trkseg></trk></gpx>\n");
    s
}

fn body(a: &App) -> Vec<String> {
    match a.view().map(|v| &v.editor.body) {
        Some(BodyVm::Message(l)) => l.clone(),
        _ => Vec::new(),
    }
}

#[test]
fn tui_geo_viewer_draws_track_profile_and_stats() {
    let run = common::relaunch(module_path!(), "tui_geo_viewer_draws_track_profile_and_stats", |data| {
        std::fs::write(data.join("hike.gpx"), hike()).unwrap();
    });
    let Run::Child(data) = run else { return };
    let mut app = common::new_app(common::test_config(), &data);
    let steps = vec![
        Step::new("the listing", |a| common::labels(a) == ["hike.gpx"], key(KeyCode::Down)),
        Step::new(
            "the file under the cursor",
            |a| common::cursor(a).as_deref() == Some("hike.gpx"),
            key(KeyCode::F(4)),
        ),
        Step::new(
            "the track, its profile and stats",
            |a| {
                let b = body(a);
                b.iter().any(|l| l.chars().any(|c| ('\u{2801}'..='\u{28FF}').contains(&c)))
                    && b.iter().any(|l| l.contains("Ridge") && l.contains("100 m") && l.contains("350 m"))
                    && b.iter().any(|l| l.contains('█') && l.contains('▁'))
                    && b.iter().any(|l| l.starts_with("Elevation gain: 250 m"))
                    && b.iter().any(|l| l.starts_with("Duration: 9:00"))
                    && b.iter().any(|l| l.starts_with("Tracks: 1"))
            },
            ctrl('q'),
        ),
    ];
    common::run_script(&mut app, steps, 100, 40);
    common::ok();
}
