//! The Mesh family in the terminal: the model drawn by the core's CPU rasterizer
//! (`formats::mesh::raster::ascii`, shaded characters, two samples per cell) above its
//! statistics, parts count and warnings. The viewer keys turn it (`]` / `[`), zoom
//! (`+` / `-`), fit (`F`), reset (`0`) and switch shaded / wireframe / both (`W`); `S`
//! hides the statistics. Owned by the Mesh family agent (docs/VIEWERS-CONTRACT.md).

use soyuz_appcore::editors::view::mesh::MeshView;
use soyuz_appcore::formats::Format;
use soyuz_appcore::formats::mesh::MeshModel;
use soyuz_appcore::formats::mesh::camera::Camera;
use soyuz_appcore::tr;
use soyuz_core::config::MeshDisplay;

/// Size of the drawing in cells.
const COLS: u16 = 64;
const ROWS: u16 = 22;

/// The lines of a parsed model from the default view (the preview panel's text).
pub fn lines(m: &MeshModel) -> Vec<String> {
    let cam = Camera { z_up: !soyuz_appcore::formats::mesh::fixed_y_up(m.format), ..Camera::default() };
    render(m, &cam, MeshDisplay::Shaded, true)
}

/// The viewer tab: the model through the tab's camera.
pub fn lines_view(m: &MeshModel, v: &MeshView) -> Vec<String> {
    render(m, &v.camera(Some(m)), v.display, v.sidebar)
}

fn render(m: &MeshModel, cam: &Camera, display: MeshDisplay, stats: bool) -> Vec<String> {
    let safe = crate::dialog::safe;
    let mut out =
        vec![format!("{} · {}", m.format.label(), tr!("viewer-mesh-part-tris", count = m.stats.triangles as u64))];
    out.extend(soyuz_appcore::formats::mesh::raster::ascii(m, cam, display, COLS, ROWS));
    if stats {
        out.push(String::new());
        out.extend(m.stats_lines().iter().map(|(k, v)| format!("{}: {}", safe(k), safe(v))));
        if let Some(u) = m.stats.unit {
            out.push(format!("{}: {u}", tr!("viewer-mesh-stat-unit")));
        }
        out.extend(m.warnings.iter().map(|w| format!("! {}", safe(w))));
    }
    out
}

/// The "<format> viewer coming" placeholder.
pub fn coming(f: Format) -> Vec<String> {
    vec![tr!("viewer-mesh-coming", format = f.label()).to_string()]
}

#[cfg(test)]
mod tests {
    use soyuz_appcore::editors::view::ViewCfg;
    use soyuz_appcore::formats::{Caps, Input, LoadCtl};

    use super::*;

    #[test]
    fn draws_a_cube_with_its_statistics() {
        let mut stl = String::from("solid c\n");
        let v = [[0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0], [0, 0, 1], [1, 0, 1], [1, 1, 1], [0, 1, 1]];
        let f = [
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        for t in f {
            stl.push_str("facet normal 0 0 0\nouter loop\n");
            for i in t {
                let p = v[i];
                stl.push_str(&format!("vertex {} {} {}\n", p[0], p[1], p[2]));
            }
            stl.push_str("endloop\nendfacet\n");
        }
        stl.push_str("endsolid c\n");
        let m = soyuz_appcore::formats::mesh::load(
            Format::Stl,
            Input::Bytes(stl.as_bytes()),
            &Caps::default(),
            &LoadCtl::default(),
        )
        .unwrap();
        let mut view = MeshView::new(&ViewCfg::default());
        let l = lines_view(&m, &view);
        assert_eq!(l.len(), 1 + ROWS as usize + 1 + m.stats_lines().len());
        assert!(l[1..=ROWS as usize].iter().all(|r| r.chars().count() == COLS as usize));
        assert!(l[1..=ROWS as usize].iter().any(|r| r.contains('@') || r.contains('%') || r.contains('#')));
        view.sidebar = false;
        assert_eq!(lines_view(&m, &view).len(), 1 + ROWS as usize);
        assert!(!lines(&m).is_empty());
    }
}
