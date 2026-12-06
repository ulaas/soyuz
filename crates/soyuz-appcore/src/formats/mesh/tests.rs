use std::io::Write as _;

use base64::Engine as _;

use super::*;
use crate::services::preview_gfx as gfx;

fn caps() -> Caps {
    Caps::default()
}

fn load_b(f: Format, data: &[u8]) -> Result<MeshModel, LoadError> {
    load(f, Input::Bytes(data), &caps(), &LoadCtl::default())
}

/// The unit cube's corners and its 12 outward-facing triangles.
pub(super) const CUBE_V: [[f32; 3]; 8] = [
    [0.0, 0.0, 0.0],
    [1.0, 0.0, 0.0],
    [1.0, 1.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, 0.0, 1.0],
    [1.0, 0.0, 1.0],
    [1.0, 1.0, 1.0],
    [0.0, 1.0, 1.0],
];
pub(super) const CUBE_F: [[u32; 3]; 12] = [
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

fn cube_tris() -> Vec<[[f32; 3]; 3]> {
    CUBE_F.iter().map(|t| t.map(|i| CUBE_V[i as usize])).collect()
}

pub(super) fn binary_stl(tris: &[[[f32; 3]; 3]]) -> Vec<u8> {
    let mut b = vec![0u8; 80];
    b.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    for t in tris {
        b.extend_from_slice(&[0u8; 12]);
        for v in t {
            for c in v {
                b.extend_from_slice(&c.to_le_bytes());
            }
        }
        b.extend_from_slice(&[0, 0]);
    }
    b
}

fn ascii_stl(tris: &[[[f32; 3]; 3]]) -> String {
    let mut s = String::from("solid cube\n");
    for t in tris {
        s.push_str(" facet normal 0 0 0\n  outer loop\n");
        for v in t {
            s.push_str(&format!("   vertex {} {} {}\n", v[0], v[1], v[2]));
        }
        s.push_str("  endloop\n endfacet\n");
    }
    s.push_str("endsolid cube\n");
    s
}

fn obj_text(faces: &[[u32; 3]]) -> String {
    let mut s = String::from("mtllib cube.mtl\no Cube\nusemtl Red\n");
    for v in CUBE_V {
        s.push_str(&format!("v {} {} {}\n", v[0], v[1], v[2]));
    }
    for f in faces {
        s.push_str(&format!("f {}/1/1 {}/1/1 {}/1/1\n", f[0] + 1, f[1] + 1, f[2] + 1));
    }
    s
}

fn off_text() -> String {
    let mut s = String::from("OFF\n# a cube\n8 12 0\n");
    for v in CUBE_V {
        s.push_str(&format!("{} {} {}\n", v[0], v[1], v[2]));
    }
    for f in CUBE_F {
        s.push_str(&format!("3 {} {} {}\n", f[0], f[1], f[2]));
    }
    s
}

fn ply(enc: &str, big_endian: bool) -> Vec<u8> {
    let mut s = format!(
        "ply\nformat {enc} 1.0\ncomment cube\nelement vertex 8\nproperty float x\nproperty float y\nproperty float z\nelement face 12\nproperty list uchar int vertex_indices\nend_header\n"
    )
    .into_bytes();
    if enc == "ascii" {
        for v in CUBE_V {
            s.extend_from_slice(format!("{} {} {}\n", v[0], v[1], v[2]).as_bytes());
        }
        for f in CUBE_F {
            s.extend_from_slice(format!("3 {} {} {}\n", f[0], f[1], f[2]).as_bytes());
        }
        return s;
    }
    for v in CUBE_V {
        for c in v {
            s.extend_from_slice(&if big_endian { c.to_be_bytes() } else { c.to_le_bytes() });
        }
    }
    for f in CUBE_F {
        s.push(3);
        for i in f {
            let i = i as i32;
            s.extend_from_slice(&if big_endian { i.to_be_bytes() } else { i.to_le_bytes() });
        }
    }
    s
}

pub(super) fn three_mf(unit: &str) -> Vec<u8> {
    let mut xml = format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<model unit="{unit}" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
<resources>
<basematerials id="1"><base name="Blue" displaycolor="#0000FFFF"/></basematerials>
<object id="2" name="Cube" type="model" pid="1" pindex="0"><mesh><vertices>"##
    );
    for v in CUBE_V {
        xml.push_str(&format!(r#"<vertex x="{}" y="{}" z="{}"/>"#, v[0] * 10.0, v[1] * 10.0, v[2] * 10.0));
    }
    xml.push_str("</vertices><triangles>");
    for f in CUBE_F {
        xml.push_str(&format!(r#"<triangle v1="{}" v2="{}" v3="{}"/>"#, f[0], f[1], f[2]));
    }
    xml.push_str(r#"</triangles></mesh></object>
<object id="3" name="Pair"><components><component objectid="2"/><component objectid="2" transform="1 0 0 0 1 0 0 0 1 20 0 0"/></components></object>
</resources><build><item objectid="3"/></build></model>"#);
    let rels = r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default();
    w.start_file("_rels/.rels", o).unwrap();
    w.write_all(rels.as_bytes()).unwrap();
    w.start_file("3D/3dmodel.model", o).unwrap();
    w.write_all(xml.as_bytes()).unwrap();
    w.finish().unwrap().into_inner()
}

fn assert_unit_cube(m: &MeshModel, what: &str) {
    let s = &m.stats;
    assert_eq!(s.triangles, 12, "{what}");
    assert_eq!(s.vertices, 8, "{what}");
    assert!((s.volume - 1.0).abs() < 1e-9, "{what}: volume {}", s.volume);
    assert!((s.area - 6.0).abs() < 1e-9, "{what}: area {}", s.area);
    assert!(s.watertight, "{what}");
    assert_eq!((s.boundary_edges, s.non_manifold_edges, s.degenerate), (0, 0, 0), "{what}");
    assert_eq!(s.extent, [1.0; 3], "{what}");
}

#[test]
fn unit_cube_in_every_format() {
    assert_unit_cube(&load_b(Format::Stl, &binary_stl(&cube_tris())).unwrap(), "binary STL");
    assert_unit_cube(&load_b(Format::Stl, ascii_stl(&cube_tris()).as_bytes()).unwrap(), "ASCII STL");
    assert_unit_cube(&load_b(Format::Obj, obj_text(&CUBE_F).as_bytes()).unwrap(), "OBJ");
    assert_unit_cube(&load_b(Format::Off, off_text().as_bytes()).unwrap(), "OFF");
    assert_unit_cube(&load_b(Format::Ply, &ply("ascii", false)).unwrap(), "PLY ASCII");
    assert_unit_cube(&load_b(Format::Ply, &ply("binary_little_endian", false)).unwrap(), "PLY LE");
    assert_unit_cube(&load_b(Format::Ply, &ply("binary_big_endian", true)).unwrap(), "PLY BE");
}

#[test]
fn three_mf_components_units_and_colours() {
    let m = load_b(Format::ThreeMf, &three_mf("millimeter")).unwrap();
    let s = &m.stats;
    assert_eq!(s.triangles, 24, "two instances");
    assert_eq!(s.unit, Some("mm"));
    assert!((s.volume - 2000.0).abs() < 1e-6, "{}", s.volume);
    assert!(s.watertight);
    assert_eq!(s.extent, [30.0, 10.0, 10.0]);
    assert_eq!(m.parts.len(), 1);
    assert_eq!(m.parts[0].name, "Cube");
    assert_eq!(m.parts[0].material.as_deref(), Some("Blue"));
    assert_eq!(m.parts[0].color, [0.0, 0.0, 1.0]);
    assert!(m.facts.iter().any(|(_, v)| v.contains("mm³")), "{:?}", m.facts);
    let inch = load_b(Format::ThreeMf, &three_mf("inch")).unwrap();
    assert_eq!(inch.stats.unit, Some("in"));
    assert!(load_b(Format::ThreeMf, b"PK\x03\x04 nope").is_err());
}

#[test]
fn open_box_has_boundary_edges() {
    // The cube without its top (two triangles): four boundary edges.
    let open: Vec<[u32; 3]> = CUBE_F.iter().copied().filter(|t| !(t[0] == 4 && (t[1] == 5 || t[1] == 6))).collect();
    assert_eq!(open.len(), 10);
    let m = load_b(Format::Obj, obj_text(&open).as_bytes()).unwrap();
    assert!(!m.stats.watertight);
    assert_eq!(m.stats.boundary_edges, 4);
    assert_eq!(m.stats.non_manifold_edges, 0);
    // A fin on an edge: three triangles share it.
    let mut fin = CUBE_F.to_vec();
    fin.push([0, 1, 6]);
    let m = load_b(Format::Obj, obj_text(&fin).as_bytes()).unwrap();
    assert!(m.stats.non_manifold_edges >= 1);
    // A degenerate triangle is counted, not drawn into the edge check.
    let mut deg = CUBE_F.to_vec();
    deg.push([0, 0, 1]);
    let m = load_b(Format::Obj, obj_text(&deg).as_bytes()).unwrap();
    assert_eq!(m.stats.degenerate, 1);
    assert!(m.stats.watertight);
}

#[test]
fn ply_claiming_a_billion_vertices_fails_fast() {
    let head = b"ply\nformat binary_little_endian 1.0\nelement vertex 1000000000\nproperty float x\nproperty float y\nproperty float z\nend_header\n\0\0\0\0";
    let t = std::time::Instant::now();
    // Over `max_entities`.
    assert_eq!(load_b(Format::Ply, head).unwrap_err(), LoadError::Limit { key: "viewers.max_entities" });
    // With the cap out of the way: more than the bytes left.
    let open = Caps { max_entities: u64::MAX, ..Caps::default() };
    let e = load(Format::Ply, Input::Bytes(head), &open, &LoadCtl::default()).unwrap_err();
    assert!(matches!(e, LoadError::Malformed(_)), "{e:?}");
    assert!(t.elapsed() < std::time::Duration::from_secs(1));
    // Same for OFF.
    let off = b"OFF\n1000000000 1 0\n0 0 0\n";
    assert!(load(Format::Off, Input::Bytes(off), &open, &LoadCtl::default()).is_err());
}

#[test]
fn truncated_binary_stl_loads_what_it_has() {
    let mut b = binary_stl(&cube_tris());
    b.truncate(84 + 50 * 7 + 20);
    let m = load_b(Format::Stl, &b).unwrap();
    assert_eq!(m.stats.triangles, 7);
    assert!(!m.stats.watertight);
    assert!(!m.warnings.is_empty());
    // A header alone: no triangles.
    assert!(load_b(Format::Stl, &b[..84]).is_err());
    assert!(load_b(Format::Stl, &[1, 2, 3]).is_err());
}

#[test]
fn nan_and_bad_indices_are_dropped() {
    let mut tris = cube_tris();
    tris.push([[f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
    tris.push([[f32::INFINITY, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
    let m = load_b(Format::Stl, &binary_stl(&tris)).unwrap();
    assert_unit_cube(&m, "STL with NaN");
    assert!(m.warnings.iter().any(|w| w.contains('2')), "{:?}", m.warnings);
    let mut s = obj_text(&CUBE_F);
    s.push_str("v nan 0 0\nf 1 2 9\nf 1 2 99\n");
    let m = load_b(Format::Obj, s.as_bytes()).unwrap();
    assert_unit_cube(&m, "OBJ with NaN");
    assert_eq!(m.warnings.len(), 2, "{:?}", m.warnings);
}

#[test]
fn entity_cap_truncates_with_a_warning() {
    let few = Caps { max_entities: 30, ..Caps::default() };
    let m = load(Format::Stl, Input::Bytes(&binary_stl(&cube_tris())), &few, &LoadCtl::default()).unwrap();
    assert_eq!(m.stats.triangles, 10);
    assert!(!m.warnings.is_empty());
    let gone = || true;
    let ctl = LoadCtl::new(&gone);
    assert_eq!(
        load(Format::Stl, Input::Bytes(&binary_stl(&cube_tris())), &caps(), &ctl).unwrap_err(),
        LoadError::Cancelled
    );
}

#[test]
fn obj_reads_materials_next_to_the_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("cube.mtl"), "newmtl Red\nKd 1 0 0\n").unwrap();
    let p = dir.path().join("cube.obj");
    std::fs::write(&p, obj_text(&CUBE_F)).unwrap();
    let m = load(Format::Obj, Input::Path(&p), &caps(), &LoadCtl::default()).unwrap();
    assert_eq!(m.parts.len(), 1);
    assert_eq!(m.parts[0].name, "Cube");
    assert_eq!(m.parts[0].color, [1.0, 0.0, 0.0]);
    // Escaping names are ignored.
    let mut colors = std::collections::HashMap::new();
    obj::parse_mtl(b"newmtl a\nKd 0 1 0\n", &mut colors);
    assert_eq!(colors["a"], [0.0, 1.0, 0.0]);
}

#[test]
fn legacy_parse_and_display_copy() {
    let m = parse(&binary_stl(&cube_tris()), "stl", None, 1 << 20).unwrap();
    assert_eq!((m.total_tris, m.tris.len()), (12, 12));
    assert_eq!(m.extent, [1.0, 1.0, 1.0]);
    let r = m.positions.iter().map(|p| (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt()).fold(0f32, f32::max);
    assert!((r - 1.0).abs() < 1e-4, "normalized to the unit sphere");
    // A binary STL whose header starts with "solid" is still binary.
    let mut b = binary_stl(&cube_tris());
    b[..5].copy_from_slice(b"solid");
    assert_eq!(parse(&b, "stl", None, 1 << 20).unwrap().total_tris, 12);
    assert!(parse(b"solid x\nendsolid", "stl", None, 1 << 20).is_err());
    let m = parse(b"o a\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1/1 2/2 3/3 4/4\nf -4 -3 -2\n", "obj", None, 1 << 20)
        .unwrap();
    assert_eq!(m.total_tris, 3);
    // Decimation.
    let big: Vec<[[f32; 3]; 3]> = (0..DISPLAY_TRIS + 500)
        .map(|i| {
            let x = i as f32;
            [[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 1.0]]
        })
        .collect();
    let m = parse(&binary_stl(&big), "stl", None, u64::MAX).unwrap();
    assert_eq!(m.total_tris, DISPLAY_TRIS + 500);
    assert!(m.tris.len() <= DISPLAY_TRIS);
    let cube = parse(&binary_stl(&cube_tris()), "stl", None, 1 << 20).unwrap();
    let mut mesh = gfx::TriList::default();
    project(&cube, View::default(), [100.0, 100.0], 50.0, [1.0; 3], &mut mesh);
    assert_eq!(mesh.0.len(), 12);
    let inside = |v: f32| (30.0..=170.0).contains(&v);
    assert!(mesh.0.iter().flat_map(|(pts, _)| pts).all(|p| inside(p[0]) && inside(p[1])));
}

#[test]
fn gltf_with_embedded_buffer() {
    let mut buf = Vec::new();
    for v in [[0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
        for c in v {
            buf.extend_from_slice(&c.to_le_bytes());
        }
    }
    let b64 = base64::engine::general_purpose::STANDARD.encode(&buf);
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],
        "nodes":[{{"mesh":0,"translation":[5,0,0]}}],
        "meshes":[{{"name":"Tri","primitives":[{{"attributes":{{"POSITION":0}},"material":0}}]}}],
        "materials":[{{"name":"Red","pbrMetallicRoughness":{{"baseColorFactor":[1,0,0,1]}}}}],
        "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}}],
        "bufferViews":[{{"buffer":0,"byteLength":36}}],
        "buffers":[{{"byteLength":36,"uri":"data:application/octet-stream;base64,{b64}"}}]}}"#
    );
    let m = load_b(Format::Gltf, json.as_bytes()).unwrap();
    assert_eq!(m.stats.triangles, 1);
    assert_eq!(m.parts[0].color, [1.0, 0.0, 0.0]);
    assert_eq!(m.parts[0].name, "Tri");
    assert_eq!(m.stats.min, [5.0, 0.0, 0.0]);
    assert_eq!(m.stats.boundary_edges, 3);
    assert!(load_b(Format::Glb, b"glTF\x02\0\0\0junk").is_err());
}

#[test]
fn raster_draws_the_cube_in_every_mode() {
    let m = load_b(Format::Stl, &binary_stl(&cube_tris())).unwrap();
    for d in [MeshDisplay::Shaded, MeshDisplay::Wireframe, MeshDisplay::Both] {
        let pic =
            raster::render(&m, &camera::Camera::default(), &raster::RasterOpts { display: d, ..Default::default() });
        assert_eq!(pic.rgba.len(), 256 * 256 * 4);
        let opaque = pic.rgba.chunks(4).filter(|p| p[3] > 0).count();
        assert!(opaque > 1000, "{d:?}: {opaque}");
        // The corners stay empty (the cube is centred).
        assert_eq!(pic.rgba[3], 0);
    }
    let lines = raster::ascii(&m, &camera::Camera::default(), MeshDisplay::Shaded, 40, 16);
    assert_eq!(lines.len(), 16);
    assert!(lines.iter().all(|l| l.chars().count() == 40));
    assert!(lines.iter().any(|l| l.trim().len() > 10));
}

use soyuz_core::config::MeshDisplay;

#[test]
fn mangled_files_never_panic() {
    let fixtures: Vec<(Format, Vec<u8>)> = vec![
        (Format::Stl, binary_stl(&cube_tris())),
        (Format::Stl, ascii_stl(&cube_tris()).into_bytes()),
        (Format::Obj, obj_text(&CUBE_F).into_bytes()),
        (Format::Off, off_text().into_bytes()),
        (Format::Ply, ply("ascii", false)),
        (Format::Ply, ply("binary_little_endian", false)),
        (Format::Ply, ply("binary_big_endian", true)),
        (Format::ThreeMf, three_mf("millimeter")),
    ];
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for (f, data) in &fixtures {
        for cut in (0..data.len()).step_by((data.len() / 40).max(1)) {
            let _ = load_b(*f, &data[..cut]);
        }
        for _ in 0..150 {
            let mut d = data.clone();
            for _ in 0..1 + rnd() % 6 {
                let i = (rnd() as usize) % d.len();
                d[i] = rnd() as u8;
            }
            let _ = load_b(*f, &d);
        }
    }
}
