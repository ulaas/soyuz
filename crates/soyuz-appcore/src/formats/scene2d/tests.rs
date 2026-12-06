//! DXF / DWG loader tests on drawings built in code.

use std::collections::HashSet;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::reader::BINARY_SENTINEL;
use super::*;

/// An ASCII DXF builder: `g(code, value)` appends a group.
#[derive(Default)]
pub(super) struct Dxf {
    out: String,
}

impl Dxf {
    pub fn g(&mut self, code: i32, v: impl std::fmt::Display) -> &mut Self {
        self.out.push_str(&format!("{code:>3}\n{v}\n"));
        self
    }

    pub fn section(&mut self, name: &str) -> &mut Self {
        self.g(0, "SECTION").g(2, name)
    }

    pub fn endsec(&mut self) -> &mut Self {
        self.g(0, "ENDSEC")
    }

    pub fn layer(&mut self, name: &str, color: i32, flags: i32) -> &mut Self {
        self.g(0, "LAYER").g(2, name).g(70, flags).g(62, color)
    }

    pub fn line(&mut self, layer: &str, a: [f64; 2], b: [f64; 2]) -> &mut Self {
        self.g(0, "LINE").g(8, layer).g(10, a[0]).g(20, a[1]).g(11, b[0]).g(21, b[1])
    }

    pub fn finish(&mut self) -> String {
        self.g(0, "EOF");
        std::mem::take(&mut self.out)
    }
}

fn load_str(s: &str) -> Scene2D {
    load_caps(s.as_bytes(), &Caps::default()).unwrap()
}

fn load_caps(b: &[u8], caps: &Caps) -> Result<Scene2D, LoadError> {
    load(Format::Dxf, Input::Bytes(b), caps, &LoadCtl::default())
}

/// Just an ENTITIES section around `f`'s groups.
fn entities(f: impl FnOnce(&mut Dxf)) -> Scene2D {
    let mut d = Dxf::default();
    d.section("ENTITIES");
    f(&mut d);
    d.endsec();
    load_str(&d.finish())
}

fn polyline(e: &Entity) -> &[[f64; 2]] {
    match &e.shape {
        Shape::Polyline { points, .. } => points,
        s => panic!("not a polyline: {s:?}"),
    }
}

fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
}

#[test]
fn lines_header_and_facts() {
    let mut d = Dxf::default();
    d.section("HEADER").g(9, "$ACADVER").g(1, "AC1032").g(9, "$INSUNITS").g(70, 4).endsec();
    d.section("ENTITIES").line("0", [0.0, 0.0], [100.0, 50.0]).endsec();
    let s = load_str(&d.finish());
    assert_eq!(s.entities.len(), 1);
    assert_eq!(s.bounds, Some([[0.0, 0.0], [100.0, 50.0]]));
    assert_eq!(s.units, "mm");
    let facts: Vec<String> = s.facts.iter().map(|(k, v)| format!("{k}={v}")).collect();
    assert!(facts.iter().any(|f| f.contains("AutoCAD 2018 (AC1032)")), "{facts:?}");
    assert!(facts.iter().any(|f| f.ends_with("=100 × 50 mm")), "{facts:?}");
    assert_eq!(s.entities[0].color, INK);
}

#[test]
fn bulge_becomes_an_arc() {
    // A 10 × 0 slot: two straight edges and two half circles (bulge 1).
    let s = entities(|d| {
        d.g(0, "LWPOLYLINE").g(8, "0").g(90, 2).g(70, 1);
        d.g(10, 0.0).g(20, 0.0).g(42, 1.0);
        d.g(10, 10.0).g(20, 0.0).g(42, 1.0);
    });
    let pts = polyline(&s.entities[0]);
    assert!(pts.len() > 20, "the bulges are tessellated");
    // Every point lies on one of the two circles of radius 5 around (5, 0).
    for p in pts {
        assert!(((p[0] - 5.0).hypot(p[1]) - 5.0).abs() < 1e-9, "{p:?}");
    }
    // The first bulge (counter-clockwise from (0,0) to (10,0)) passes (5, -5), the second (5, 5).
    assert!(pts.iter().any(|p| near(*p, [5.0, -5.0])));
    assert!(pts.iter().any(|p| near(*p, [5.0, 5.0])));
    let [lo, hi] = s.bounds.unwrap();
    assert!(near(lo, [0.0, -5.0]) && near(hi, [10.0, 5.0]));
}

#[test]
fn arcs_circles_and_ellipses() {
    let s = entities(|d| {
        d.g(0, "CIRCLE").g(10, 1.0).g(20, 2.0).g(40, 3.0);
        d.g(0, "ARC").g(10, 0.0).g(20, 0.0).g(40, 1.0).g(50, 0.0).g(51, 90.0);
        d.g(0, "ELLIPSE").g(10, 0.0).g(20, 0.0).g(11, 4.0).g(21, 0.0).g(40, 0.5).g(41, 0.0).g(42, TAU);
    });
    assert_eq!(s.entities[0].shape, Shape::Arc { center: [1.0, 2.0], radius: 3.0, start: 0.0, sweep: TAU });
    match s.entities[1].shape {
        Shape::Arc { sweep, .. } => assert!((sweep - FRAC_PI_2).abs() < 1e-12),
        ref o => panic!("{o:?}"),
    }
    let e = polyline(&s.entities[2]);
    let (mx, my) = e.iter().fold((0.0f64, 0.0f64), |a, p| (a.0.max(p[0].abs()), a.1.max(p[1].abs())));
    assert!((mx - 4.0).abs() < 1e-9 && (my - 2.0).abs() < 1e-3, "{mx} {my}");
}

#[test]
fn spline_is_tessellated_with_de_boor() {
    // A clamped cubic Bézier (one span) from (0,0) to (3,0) with control points above.
    let s = entities(|d| {
        d.g(0, "SPLINE").g(8, "0").g(70, 8).g(71, 3).g(72, 8).g(73, 4);
        for k in [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0] {
            d.g(40, k);
        }
        for p in [[0.0, 0.0], [1.0, 2.0], [2.0, 2.0], [3.0, 0.0]] {
            d.g(10, p[0]).g(20, p[1]);
        }
    });
    let pts = polyline(&s.entities[0]);
    assert!(pts.len() >= 16);
    assert!(near(pts[0], [0.0, 0.0]) && near(*pts.last().unwrap(), [3.0, 0.0]));
    // B(0.5) = (1.5, 1.5).
    assert!(near(pts[pts.len() / 2], [1.5, 1.5]), "{:?}", pts[pts.len() / 2]);

    // Broken knots: the fit points are used instead.
    let s = entities(|d| {
        d.g(0, "SPLINE").g(71, 3).g(40, 0.0).g(10, 0.0).g(20, 0.0);
        for p in [[0.0, 0.0], [5.0, 5.0], [10.0, 0.0]] {
            d.g(11, p[0]).g(21, p[1]);
        }
    });
    let pts = polyline(&s.entities[0]);
    assert!(near(pts[0], [0.0, 0.0]) && near(*pts.last().unwrap(), [10.0, 0.0]));
    assert!(pts.iter().any(|p| near(*p, [5.0, 5.0])));
}

/// A block "B" (a 1 × 1 square from its base (1, 1)) and an INSERT of it.
fn with_block(insert: impl FnOnce(&mut Dxf)) -> Scene2D {
    let mut d = Dxf::default();
    d.section("BLOCKS").g(0, "BLOCK").g(2, "B").g(70, 0).g(10, 1.0).g(20, 1.0);
    d.g(0, "LWPOLYLINE").g(8, "0").g(70, 1);
    for p in [[1.0, 1.0], [2.0, 1.0], [2.0, 2.0], [1.0, 2.0]] {
        d.g(10, p[0]).g(20, p[1]);
    }
    d.g(0, "ENDBLK").endsec();
    d.section("ENTITIES");
    insert(&mut d);
    d.endsec();
    load_str(&d.finish())
}

#[test]
fn insert_with_rotation_scale_and_array() {
    // Scaled ×2, rotated 90°, at (10, 0): the base corner lands on (10, 0), the opposite
    // corner on (10 - 2, 2).
    let s = with_block(|d| {
        d.g(0, "INSERT").g(8, "0").g(2, "B").g(10, 10.0).g(20, 0.0).g(41, 2.0).g(42, 2.0).g(50, 90.0);
    });
    let pts = polyline(&s.entities[0]);
    assert!(near(pts[0], [10.0, 0.0]), "{pts:?}");
    assert!(near(pts[2], [8.0, 2.0]), "{pts:?}");

    // A 3 × 2 array (columns 5 apart, rows 4 apart), not rotated.
    let s = with_block(|d| {
        d.g(0, "INSERT").g(2, "B").g(10, 0.0).g(20, 0.0).g(70, 3).g(71, 2).g(44, 5.0).g(45, 4.0);
    });
    assert_eq!(s.entities.len(), 6);
    let corners: Vec<[f64; 2]> = s.entities.iter().map(|e| polyline(e)[0]).collect();
    for (r, c) in [(0, 0), (0, 2), (1, 1)] {
        assert!(corners.iter().any(|p| near(*p, [5.0 * c as f64, 4.0 * r as f64])), "{corners:?}");
    }

    // A mirrored OCS (extrusion 0,0,-1): x flips.
    let s = with_block(|d| {
        d.g(0, "INSERT").g(2, "B").g(10, 3.0).g(20, 0.0).g(230, -1.0);
    });
    let pts = polyline(&s.entities[0]);
    assert!(near(pts[0], [-3.0, 0.0]) && near(pts[1], [-4.0, 0.0]), "{pts:?}");
}

#[test]
fn byblock_and_bylayer_colours() {
    let mut d = Dxf::default();
    d.section("TABLES").g(0, "TABLE").g(2, "LAYER").layer("Red", 1, 0).g(0, "ENDTAB").endsec();
    d.section("BLOCKS").g(0, "BLOCK").g(2, "C").g(10, 0.0).g(20, 0.0);
    d.g(0, "LINE").g(8, "0").g(62, 0).g(10, 0.0).g(20, 0.0).g(11, 1.0).g(21, 0.0); // BYBLOCK
    d.g(0, "LINE").g(8, "0").g(10, 0.0).g(20, 0.0).g(11, 1.0).g(21, 1.0); // BYLAYER on 0 → the insert's layer
    d.g(0, "LINE").g(8, "0").g(420, 0x123456).g(10, 0.0).g(20, 0.0).g(11, 0.0).g(21, 1.0);
    d.g(0, "ENDBLK").endsec();
    d.section("ENTITIES").g(0, "INSERT").g(8, "Red").g(62, 3).g(2, "C").g(10, 0.0).g(20, 0.0).endsec();
    let s = load_str(&d.finish());
    let red = s.layers.iter().position(|l| l.name == "Red").unwrap() as u32;
    assert_eq!(s.entities[0].color, [0, 255, 0, 255], "BYBLOCK takes the insert's green");
    assert_eq!(s.entities[1].color, [255, 0, 0, 255], "BYLAYER on layer 0 takes the insert's layer");
    assert_eq!(s.entities[1].layer, red);
    assert_eq!(s.entities[2].color, [0x12, 0x34, 0x56, 255]);
}

#[test]
fn recursive_blocks_are_stopped() {
    let mut d = Dxf::default();
    d.section("BLOCKS");
    // A inserts B, B inserts A (and draws a line), C inserts itself.
    d.g(0, "BLOCK").g(2, "A").g(10, 0.0).g(20, 0.0).g(0, "INSERT").g(2, "B").g(10, 1.0).g(20, 0.0).g(0, "ENDBLK");
    d.g(0, "BLOCK").g(2, "B").g(10, 0.0).g(20, 0.0);
    d.line("0", [0.0, 0.0], [1.0, 1.0]);
    d.g(0, "INSERT").g(2, "A").g(10, 0.0).g(20, 0.0).g(0, "ENDBLK");
    d.g(0, "BLOCK").g(2, "C").g(10, 0.0).g(20, 0.0).g(0, "INSERT").g(2, "C").g(10, 0.0).g(20, 0.0).g(0, "ENDBLK");
    d.endsec();
    d.section("ENTITIES");
    d.g(0, "INSERT").g(2, "A").g(10, 0.0).g(20, 0.0);
    d.g(0, "INSERT").g(2, "C").g(10, 0.0).g(20, 0.0);
    d.g(0, "INSERT").g(2, "MISSING").g(10, 0.0).g(20, 0.0);
    d.endsec();
    let s = load_str(&d.finish());
    assert_eq!(s.entities.len(), 1, "B's line, once");
    let w = s.warnings.join("\n");
    assert!(w.contains("contain themselves") || w.contains("contains itself"), "{w}");
    assert!(w.contains("missing block"), "{w}");
}

#[test]
fn deep_nesting_is_capped() {
    let mut d = Dxf::default();
    d.section("BLOCKS");
    for i in 0..30 {
        d.g(0, "BLOCK").g(2, format!("L{i}")).g(10, 0.0).g(20, 0.0);
        d.line("0", [i as f64, 0.0], [i as f64, 1.0]);
        d.g(0, "INSERT").g(2, format!("L{}", i + 1)).g(10, 0.0).g(20, 0.0).g(0, "ENDBLK");
    }
    d.endsec().section("ENTITIES").g(0, "INSERT").g(2, "L0").g(10, 0.0).g(20, 0.0).endsec();
    let s = load_str(&d.finish());
    assert_eq!(s.entities.len(), 16, "levels 1..=16");
    assert!(s.warnings.iter().any(|w| w.contains("16")), "{:?}", s.warnings);
}

#[test]
fn entity_budget() {
    // The file's own entities over the cap: refused.
    let mut d = Dxf::default();
    d.section("ENTITIES");
    for i in 0..50 {
        d.line("0", [i as f64, 0.0], [i as f64, 1.0]);
    }
    d.endsec();
    let text = d.finish();
    let caps = Caps { max_entities: 20, ..Caps::default() };
    assert_eq!(load_caps(text.as_bytes(), &caps), Err(LoadError::Limit { key: "viewers.max_entities" }));

    // A small file whose array expands past the cap: truncated with a warning.
    let caps = Caps { max_entities: 100, ..Caps::default() };
    let s = {
        let mut d = Dxf::default();
        d.section("BLOCKS")
            .g(0, "BLOCK")
            .g(2, "P")
            .g(10, 0.0)
            .g(20, 0.0)
            .line("0", [0.0, 0.0], [1.0, 0.0])
            .g(0, "ENDBLK")
            .endsec();
        d.section("ENTITIES")
            .g(0, "INSERT")
            .g(2, "P")
            .g(10, 0.0)
            .g(20, 0.0)
            .g(70, 1000)
            .g(71, 1000)
            .g(44, 2.0)
            .g(45, 2.0)
            .endsec();
        load_caps(d.finish().as_bytes(), &caps).unwrap()
    };
    assert_eq!(s.entities.len(), 100);
    assert!(s.warnings.iter().any(|w| w.contains("max_entities")), "{:?}", s.warnings);

    // An empty block in a 65535 × 65535 array finishes quickly.
    let t = std::time::Instant::now();
    let mut d = Dxf::default();
    d.section("BLOCKS").g(0, "BLOCK").g(2, "E").g(10, 0.0).g(20, 0.0).g(0, "ENDBLK").endsec();
    d.section("ENTITIES").line("0", [0.0, 0.0], [1.0, 1.0]);
    d.g(0, "INSERT").g(2, "E").g(10, 0.0).g(20, 0.0).g(70, 65535).g(71, 65535).endsec();
    let s = load_caps(d.finish().as_bytes(), &Caps { max_entities: 10_000, ..Caps::default() }).unwrap();
    assert_eq!(s.entities.len(), 1);
    assert!(t.elapsed().as_secs() < 5);
}

#[test]
fn hidden_and_frozen_layers_are_not_shown() {
    let mut d = Dxf::default();
    d.section("TABLES").g(0, "TABLE").g(2, "LAYER");
    d.layer("On", 2, 0).layer("Off", -2, 0).layer("Frozen", 3, 1);
    d.g(0, "ENDTAB").endsec();
    d.section("ENTITIES");
    d.line("On", [0.0, 0.0], [1.0, 0.0]).line("Off", [0.0, 1.0], [1.0, 1.0]).line("Frozen", [0.0, 2.0], [1.0, 2.0]);
    // Paper space and invisible entities are skipped outright.
    d.line("On", [5.0, 5.0], [6.0, 6.0]).g(67, 1);
    d.line("On", [7.0, 7.0], [8.0, 8.0]).g(60, 1);
    d.endsec();
    let s = load_str(&d.finish());
    let by = |n: &str| s.layers.iter().find(|l| l.name == n).unwrap();
    assert!(by("On").visible && !by("Off").visible && !by("Frozen").visible && by("Frozen").frozen);
    assert_eq!(by("Off").color, aci::color(2), "an off layer keeps its colour");
    let none = HashSet::new();
    let shown: Vec<_> = s.shown_entities(&none).collect();
    assert_eq!(shown.len(), 1);
    assert_eq!(s.entities.len(), 3);
    // The view can switch them back on.
    let off = s.layers.iter().position(|l| l.name == "Off").unwrap() as u32;
    let toggled: HashSet<u32> = [off].into();
    assert_eq!(s.shown_entities(&toggled).count(), 2);
    assert!(s.warnings.iter().any(|w| w.contains('2')), "{:?}", s.warnings);
}

/// A binary DXF (2-byte group codes, R13+).
fn binary(groups: &[(i16, BinVal)]) -> Vec<u8> {
    let mut b = BINARY_SENTINEL.to_vec();
    for (code, v) in groups {
        b.extend_from_slice(&code.to_le_bytes());
        match v {
            BinVal::S(s) => {
                b.extend_from_slice(s.as_bytes());
                b.push(0);
            }
            BinVal::F(f) => b.extend_from_slice(&f.to_le_bytes()),
            BinVal::I(i) => b.extend_from_slice(&i.to_le_bytes()),
        }
    }
    b
}

enum BinVal {
    S(&'static str),
    F(f64),
    I(i16),
}

#[test]
fn binary_dxf() {
    use BinVal::*;
    let data = binary(&[
        (0, S("SECTION")),
        (2, S("HEADER")),
        (9, S("$ACADVER")),
        (1, S("AC1015")),
        (0, S("ENDSEC")),
        (0, S("SECTION")),
        (2, S("ENTITIES")),
        (0, S("LINE")),
        (8, S("0")),
        (62, I(5)),
        (10, F(1.0)),
        (20, F(2.0)),
        (30, F(0.0)),
        (11, F(4.0)),
        (21, F(6.0)),
        (31, F(0.0)),
        (0, S("ENDSEC")),
        (0, S("EOF")),
    ]);
    assert_eq!(crate::formats::route("x.dxf", &data), Some(Format::Dxf));
    let s = load_caps(&data, &Caps::default()).unwrap();
    assert_eq!(polyline(&s.entities[0]), &[[1.0, 2.0], [4.0, 6.0]]);
    assert_eq!(s.entities[0].color, [0, 0, 255, 255]);
    assert!(s.facts.iter().any(|(_, v)| v.contains("Binary") || v.contains("İkili")), "{:?}", s.facts);
    // Every prefix fails or loads calmly.
    for n in 0..data.len() {
        let _ = load_caps(&data[..n], &Caps::default());
    }
}

#[test]
fn texts_mtext_and_codepage() {
    let mut d = Dxf::default();
    d.section("HEADER").g(9, "$ACADVER").g(1, "AC1015").g(9, "$DWGCODEPAGE").g(3, "ANSI_1254").endsec();
    d.section("ENTITIES");
    d.g(0, "TEXT").g(10, 1.0).g(20, 2.0).g(40, 2.5).g(50, 90.0).g(1, "%%c50 %%d %%p1 100%%%");
    d.g(0, "TEXT").g(10, 0.0).g(20, 0.0).g(11, 5.0).g(21, 5.0).g(40, 1.0).g(72, 1).g(73, 2).g(1, "mid");
    d.g(0, "MTEXT")
        .g(10, 0.0)
        .g(20, 0.0)
        .g(40, 1.0)
        .g(71, 5)
        .g(3, "{\\fArial|b1;Bold}\\Pline ")
        .g(1, "\\S1^2; \\U+00C7ok");
    d.endsec();
    let mut bytes = d.finish().into_bytes();
    // A Windows-1254 "ş" (0xFE) in a fourth text.
    let at = bytes.windows(6).rposition(|w| w == b"ENDSEC").unwrap() - 4;
    let extra = b"  0\nTEXT\n 10\n0\n 20\n0\n 40\n1\n  1\nka\xFEe\n";
    bytes.splice(at..at, extra.iter().copied());
    let s = load_caps(&bytes, &Caps::default()).unwrap();
    let texts: Vec<_> = s
        .entities
        .iter()
        .filter_map(|e| match &e.shape {
            Shape::Text { text, h, v, rotation, at, height } => Some((text.clone(), *h, *v, *rotation, *at, *height)),
            _ => None,
        })
        .collect();
    assert_eq!(texts[0].0, "\u{2300}50 ° ±1 100%");
    assert!((texts[0].3 - FRAC_PI_2).abs() < 1e-12 && texts[0].5 == 2.5);
    assert_eq!((texts[1].1, texts[1].2, texts[1].4), (HAlign::Center, VAlign::Middle, [5.0, 5.0]));
    assert_eq!(texts[2].0, "Bold\nline 1/2 Çok");
    assert_eq!((texts[2].1, texts[2].2), (HAlign::Center, VAlign::Middle));
    assert_eq!(texts[3].0, "kaşe");
}

#[test]
fn hatches_solids_points_faces_and_leaders() {
    let s = entities(|d| {
        // A solid hatch: a polyline path (square 0..4) and an edge path (circle hole r = 1).
        d.g(0, "HATCH").g(8, "0").g(10, 0.0).g(20, 0.0).g(2, "SOLID").g(70, 1).g(71, 0).g(91, 2);
        d.g(92, 2).g(72, 0).g(73, 1).g(93, 4);
        for p in [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]] {
            d.g(10, p[0]).g(20, p[1]);
        }
        d.g(97, 0);
        d.g(92, 1).g(93, 1).g(72, 2).g(10, 2.0).g(20, 2.0).g(40, 1.0).g(50, 0.0).g(51, 360.0).g(73, 1).g(97, 0);
        d.g(75, 0).g(76, 1).g(98, 0);
        // A pattern hatch: outline only.
        d.g(0, "HATCH").g(2, "ANSI31").g(70, 0).g(91, 1).g(92, 1).g(93, 2);
        d.g(72, 1).g(10, 0.0).g(20, 10.0).g(11, 2.0).g(21, 10.0);
        d.g(72, 2).g(10, 1.0).g(20, 10.0).g(40, 1.0).g(50, 0.0).g(51, 180.0).g(73, 1);
        d.g(97, 0).g(75, 0).g(76, 1).g(52, 0.0).g(41, 1.0).g(77, 0).g(78, 0).g(98, 0);
        d.g(0, "SOLID").g(10, 0.0).g(20, 0.0).g(11, 1.0).g(21, 0.0).g(12, 0.0).g(22, 1.0).g(13, 1.0).g(23, 1.0);
        d.g(0, "POINT").g(10, 7.0).g(20, 7.0);
        d.g(0, "3DFACE")
            .g(10, 0.0)
            .g(20, 0.0)
            .g(11, 1.0)
            .g(21, 0.0)
            .g(12, 1.0)
            .g(22, 1.0)
            .g(13, 0.0)
            .g(23, 1.0)
            .g(70, 0);
        d.g(0, "LEADER").g(71, 1).g(76, 2).g(10, 0.0).g(20, 0.0).g(10, 10.0).g(20, 0.0);
        d.g(0, "WIPEOUT").g(10, 0.0);
    });
    let area = |t: &[[f64; 2]]| -> f64 {
        t.as_chunks::<3>()
            .0
            .iter()
            .map(|c| {
                ((c[1][0] - c[0][0]) * (c[2][1] - c[0][1]) - (c[2][0] - c[0][0]) * (c[1][1] - c[0][1])).abs() / 2.0
            })
            .sum()
    };
    match &s.entities[0].shape {
        Shape::Fill { loops, tris, hatch } => {
            assert!(*hatch && loops.len() == 2);
            let a = area(tris);
            assert!((a - (16.0 - PI)).abs() < 0.05, "{a}");
        }
        o => panic!("{o:?}"),
    }
    match &s.entities[1].shape {
        Shape::Fill { loops, tris, .. } => {
            assert!(tris.is_empty());
            // The line, then a half circle above (1, 10) back to the start.
            assert!(loops[0].iter().any(|p| near(*p, [1.0, 11.0])), "{loops:?}");
        }
        o => panic!("{o:?}"),
    }
    match &s.entities[2].shape {
        Shape::Fill { tris, hatch: false, .. } => {
            assert!((area(tris) - 1.0).abs() < 1e-9, "the bow-tie order is 1, 2, 4, 3")
        }
        o => panic!("{o:?}"),
    }
    assert_eq!(s.entities[3].shape, Shape::Point { at: [7.0, 7.0] });
    assert!(matches!(s.entities[4].shape, Shape::Polyline { closed: true, .. }));
    assert!(matches!(s.entities[5].shape, Shape::Fill { hatch: false, .. }), "the leader's arrowhead");
    assert!(matches!(s.entities[6].shape, Shape::Polyline { .. }));
    assert!(s.warnings.iter().any(|w| w.contains("WIPEOUT")), "{:?}", s.warnings);
}

#[test]
fn dimension_draws_its_block_and_polyline_vertices() {
    let mut d = Dxf::default();
    d.section("BLOCKS").g(0, "BLOCK").g(2, "*D1").g(70, 1).g(10, 0.0).g(20, 0.0);
    d.line("0", [0.0, 0.0], [10.0, 0.0]);
    d.g(0, "TEXT").g(10, 5.0).g(20, 1.0).g(40, 1.0).g(1, "10");
    d.g(0, "ENDBLK").endsec();
    d.section("ENTITIES").g(0, "DIMENSION").g(8, "0").g(2, "*D1").g(10, 0.0).g(20, 0.0);
    d.g(0, "POLYLINE").g(8, "0").g(66, 1).g(70, 1);
    for (p, b) in [([0.0, 0.0], 0.0), ([2.0, 0.0], 0.0), ([2.0, 2.0], 1.0)] {
        d.g(0, "VERTEX").g(8, "0").g(10, p[0]).g(20, p[1]).g(42, b);
    }
    d.g(0, "SEQEND").endsec();
    let s = load_str(&d.finish());
    assert_eq!(s.entities.len(), 3);
    assert!(matches!(&s.entities[1].shape, Shape::Text { text, .. } if text == "10"));
    let pts = polyline(&s.entities[2]);
    assert!(pts.len() > 4, "the closing bulge is an arc: {pts:?}");
    assert!(matches!(s.entities[2].shape, Shape::Polyline { closed: true, .. }));
}

#[test]
fn dwg_version_detection() {
    let mut head = b"AC1032\0\0\0\0\0\x1f\x00\x00\x00\x00\x00\x00\x00\x1e\x00".to_vec();
    head.resize(64, 0);
    let s = load(Format::Dwg, Input::Bytes(&head), &Caps::default(), &LoadCtl::default()).unwrap();
    assert!(s.bounds.is_none() && s.entities.is_empty());
    assert!(s.facts.iter().any(|(_, v)| v == "AutoCAD 2018 (AC1032)"), "{:?}", s.facts);
    assert!(s.facts.iter().any(|(_, v)| v == "30"), "{:?}", s.facts);
    let s = dwg_facts(b"AC1009xx").unwrap();
    assert!(s.facts[0].1.starts_with("AutoCAD R11 / R12"));
    assert!(dwg_facts(b"PK\x03\x04").is_err());
    assert!(dwg_facts(b"AC").is_err());
}

#[test]
fn garbage_never_panics() {
    let mut d = Dxf::default();
    d.section("ENTITIES");
    d.g(0, "LWPOLYLINE").g(90, 999_999_999).g(42, "nan").g(10, "1e308").g(20, "-1e308").g(10, 1.0).g(20, 1.0);
    d.g(0, "SPLINE").g(71, 99).g(72, 1_000_000).g(40, "inf");
    d.g(0, "INSERT").g(2, "").g(41, "1e300").g(70, 1e9);
    d.g(0, "HATCH").g(91, 1_000_000).g(92, 0).g(93, 1_000_000).g(72, 9);
    d.g(0, "ARC").g(40, -1.0).g(50, "x").g(51, f64::MAX);
    d.g(0, "MTEXT").g(1, "\\S\\A1;{{{\\U+D800\\M+1");
    d.endsec();
    let text = d.finish();
    let _ = load_caps(text.as_bytes(), &Caps::default());
    for n in (0..text.len()).step_by(7) {
        let _ = load_caps(&text.as_bytes()[..n], &Caps::default());
    }
    assert!(matches!(load_caps(b"hello world, not a drawing", &Caps::default()), Err(LoadError::Malformed(_))));
    assert!(matches!(load_caps(b"", &Caps::default()), Err(LoadError::Malformed(_))));
    let mut seed = 0x2545F4914F6CDD1Du64;
    for _ in 0..200 {
        let mut buf = text.as_bytes().to_vec();
        for _ in 0..8 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let i = (seed as usize) % buf.len();
            buf[i] = (seed >> 32) as u8;
        }
        let _ = load_caps(&buf, &Caps::default());
    }
}

#[test]
fn spatial_index_finds_what_it_must() {
    let mut d = Dxf::default();
    d.section("ENTITIES");
    for i in 0..400 {
        let (x, y) = ((i % 20) as f64 * 10.0, (i / 20) as f64 * 10.0);
        d.line("0", [x, y], [x + 1.0, y + 1.0]);
    }
    d.line("0", [-5.0, -5.0], [300.0, 300.0]);
    d.endsec();
    let s = load_str(&d.finish());
    let q = s.index.query([45.0, 45.0, 68.0, 68.0]);
    // Lines starting at 50 and 60 in both axes, and the long diagonal.
    assert_eq!(q.len(), 5, "{q:?}");
    assert!(q.contains(&400));
    let all = s.index.query([-1e9, -1e9, 1e9, 1e9]);
    assert_eq!(all.len(), 401);
}
