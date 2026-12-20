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
    assert!(!m.tris.is_empty());
    // A dense surface stays closed: a 300 x 300 grid of quads (180 000 triangles) becomes
    // a coarser grid that still covers the whole square, not every n-th triangle of it.
    let n = 300;
    let at = |x: usize, y: usize| [x as f32, y as f32, 0.0];
    let sheet: Vec<[[f32; 3]; 3]> = (0..n * n)
        .flat_map(|i| {
            let (x, y) = (i % n, i / n);
            [[at(x, y), at(x + 1, y), at(x + 1, y + 1)], [at(x, y), at(x + 1, y + 1), at(x, y + 1)]]
        })
        .collect();
    let m = parse(&binary_stl(&sheet), "stl", None, u64::MAX).unwrap();
    assert!(m.tris.len() <= DISPLAY_TRIS && m.tris.len() > DISPLAY_TRIS / 4, "{}", m.tris.len());
    let area: f32 = m
        .tris
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| m.positions[i as usize]);
            let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
            let x = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            0.5 * (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt()
        })
        .sum();
    // The square's side is sqrt(2) in unit-sphere units: its area is 2.
    assert!((1.8..=2.05).contains(&area), "the display copy covers the surface: {area}");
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
        (Format::Fbx, fbx_binary(7400, false, 1)),
        (Format::Fbx, fbx_binary(7500, true, 2)),
        (Format::Fbx, fbx_ascii_7()),
        (Format::Fbx, fbx_ascii_6()),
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

// ---- FBX ------------------------------------------------------------------------------

/// The unit cube's six faces as outward-facing quads.
const CUBE_Q: [[i32; 4]; 6] = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]];

fn cube_coords() -> Vec<f64> {
    CUBE_V.iter().flatten().map(|&c| f64::from(c)).collect()
}

/// FBX polygons: the last corner of each is stored as its complement.
fn cube_polygons() -> Vec<i32> {
    CUBE_Q.iter().flat_map(|q| [q[0], q[1], q[2], !q[3]]).collect()
}

fn list<T: ToString>(v: &[T]) -> String {
    v.iter().map(T::to_string).collect::<Vec<_>>().join(",")
}

/// A value of a binary FBX record; arrays are zlib-packed when the flag is set.
enum V<'a> {
    I(i32),
    L(i64),
    D(f64),
    S(&'a str),
    Ds(&'a [f64], bool),
    Is(&'a [i32], bool),
}

fn fbx_array(out: &mut Vec<u8>, kind: u8, len: usize, raw: Vec<u8>, pack: bool) {
    let data = if pack {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&raw).unwrap();
        z.finish().unwrap()
    } else {
        raw
    };
    out.push(kind);
    out.extend_from_slice(&(len as u32).to_le_bytes());
    out.extend_from_slice(&u32::from(pack).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&data);
}

/// One binary node record (offsets are absolute, so it is written in place).
fn fbx_node(out: &mut Vec<u8>, wide: bool, name: &str, vals: &[V<'_>], kids: &dyn Fn(&mut Vec<u8>)) {
    let w = if wide { 8 } else { 4 };
    let start = out.len();
    out.resize(start + 3 * w, 0);
    out.push(name.len() as u8);
    out.extend_from_slice(name.as_bytes());
    let props_at = out.len();
    for v in vals {
        match v {
            V::I(i) => {
                out.push(b'I');
                out.extend_from_slice(&i.to_le_bytes());
            }
            V::L(i) => {
                out.push(b'L');
                out.extend_from_slice(&i.to_le_bytes());
            }
            V::D(d) => {
                out.push(b'D');
                out.extend_from_slice(&d.to_le_bytes());
            }
            V::S(s) => {
                out.push(b'S');
                out.extend_from_slice(&(s.len() as u32).to_le_bytes());
                out.extend_from_slice(s.as_bytes());
            }
            V::Ds(a, pack) => fbx_array(out, b'd', a.len(), a.iter().flat_map(|d| d.to_le_bytes()).collect(), *pack),
            V::Is(a, pack) => fbx_array(out, b'i', a.len(), a.iter().flat_map(|i| i.to_le_bytes()).collect(), *pack),
        }
    }
    let props_len = out.len() - props_at;
    let before = out.len();
    kids(out);
    if out.len() > before {
        out.resize(out.len() + 3 * w + 1, 0);
    }
    let end = out.len();
    for (k, v) in [end, vals.len(), props_len].into_iter().enumerate() {
        let at = start + k * w;
        if wide {
            out[at..at + 8].copy_from_slice(&(v as u64).to_le_bytes());
        } else {
            out[at..at + 4].copy_from_slice(&(v as u32).to_le_bytes());
        }
    }
}

/// A binary FBX: the unit cube (quads, two materials by polygon) used by the model
/// `Box` (moved 5 along X, scaled 2) under the model `Root` (moved 10 along Y); the unit
/// is metres.
pub(super) fn fbx_binary(version: u32, pack: bool, up_axis: i32) -> Vec<u8> {
    let wide = version >= 7500;
    let mut out = b"Kaydara FBX Binary  \0\x1a\0".to_vec();
    out.extend_from_slice(&version.to_le_bytes());
    let leaf = |out: &mut Vec<u8>, name: &str, vals: &[V<'_>]| fbx_node(out, wide, name, vals, &|_| {});
    let vec3 = |out: &mut Vec<u8>, name: &str, v: [f64; 3]| {
        leaf(out, "P", &[V::S(name), V::S(name), V::S(""), V::S("A"), V::D(v[0]), V::D(v[1]), V::D(v[2])]);
    };
    fbx_node(&mut out, wide, "FBXHeaderExtension", &[], &|out| {
        leaf(out, "Creator", &[V::S("soyuz tests")]);
    });
    fbx_node(&mut out, wide, "GlobalSettings", &[], &|out| {
        fbx_node(out, wide, "Properties70", &[], &|out| {
            leaf(out, "P", &[V::S("UpAxis"), V::S("int"), V::S("Integer"), V::S(""), V::I(up_axis)]);
            leaf(out, "P", &[V::S("UnitScaleFactor"), V::S("double"), V::S("Number"), V::S(""), V::D(100.0)]);
        });
    });
    fbx_node(&mut out, wide, "Objects", &[], &|out| {
        fbx_node(out, wide, "Geometry", &[V::L(10), V::S("Cube\0\x01Geometry"), V::S("Mesh")], &|out| {
            leaf(out, "Vertices", &[V::Ds(&cube_coords(), pack)]);
            leaf(out, "PolygonVertexIndex", &[V::Is(&cube_polygons(), pack)]);
            fbx_node(out, wide, "LayerElementNormal", &[V::I(0)], &|out| {
                leaf(out, "Normals", &[V::Ds(&[0.0, 0.0, 1.0], pack)]);
            });
            fbx_node(out, wide, "LayerElementMaterial", &[V::I(0)], &|out| {
                leaf(out, "MappingInformationType", &[V::S("ByPolygon")]);
                leaf(out, "Materials", &[V::Is(&[0, 0, 1, 1, 1, 1], pack)]);
            });
        });
        fbx_node(out, wide, "Model", &[V::L(20), V::S("Box\0\x01Model"), V::S("Mesh")], &|out| {
            fbx_node(out, wide, "Properties70", &[], &|out| {
                vec3(out, "Lcl Translation", [5.0, 0.0, 0.0]);
                vec3(out, "Lcl Scaling", [2.0, 2.0, 2.0]);
                leaf(out, "P", &[V::S("Visibility"), V::S("Visibility"), V::S(""), V::S("A"), V::D(1.0)]);
            });
        });
        fbx_node(out, wide, "Model", &[V::L(21), V::S("Root\0\x01Model"), V::S("Null")], &|out| {
            fbx_node(out, wide, "Properties70", &[], &|out| vec3(out, "Lcl Translation", [0.0, 10.0, 0.0]));
        });
        for (id, name, color) in
            [(30, "Red\0\x01Material", [1.0, 0.0, 0.0]), (31, "Blue\0\x01Material", [0.0, 0.0, 1.0])]
        {
            fbx_node(out, wide, "Material", &[V::L(id), V::S(name), V::S("")], &|out| {
                fbx_node(out, wide, "Properties70", &[], &|out| vec3(out, "DiffuseColor", color));
            });
        }
    });
    fbx_node(&mut out, wide, "Connections", &[], &|out| {
        for (child, parent) in [(10, 20), (20, 21), (21, 0), (30, 20), (31, 20)] {
            leaf(out, "C", &[V::S("OO"), V::L(child), V::L(parent)]);
        }
    });
    out.resize(out.len() + if wide { 25 } else { 13 }, 0);
    out
}

/// A 7.x text file: the unit cube used by a model moved 5 along X.
fn fbx_ascii_7() -> Vec<u8> {
    format!(
        r#"; FBX 7.3.0 project file
FBXHeaderExtension:  {{
	FBXVersion: 7300
	Creator: "soyuz {{tests}}"
}}
GlobalSettings:  {{
	Properties70:  {{
		P: "UpAxis", "int", "Integer", "",1
	}}
}}
Objects:  {{
	Geometry: 10, "Geometry::Cube", "Mesh" {{
		Vertices: *24 {{
			a: {verts}
		}}
		PolygonVertexIndex: *24 {{
			a: {index}
		}}
		LayerElementNormal: 0 {{
			Normals: *3 {{
				a: 0,0,1
			}}
		}}
	}}
	Model: 20, "Model::Box", "Mesh" {{
		Version: 232
		Properties70:  {{
			P: "Lcl Translation", "Lcl Translation", "", "A",5,0,0
		}}
		Shading: T
		Culling: "CullingOff"
	}}
}}
Connections:  {{
	;Geometry::Cube, Model::Box
	C: "OO",10,20
	C: "OO",20,0
}}
"#,
        verts = list(&cube_coords()),
        index = list(&cube_polygons()),
    )
    .into_bytes()
}

/// A 6.x text file: the mesh sits in its model (turned 90° around Z, moved 3 along Z),
/// objects are tied by name, and value lists go on with a leading comma.
fn fbx_ascii_6() -> Vec<u8> {
    let coords = cube_coords();
    format!(
        r#"; FBX 6.1.0 project file
Objects:  {{
	Model: "Model::Cube", "Mesh" {{
		Version: 232
		Properties60:  {{
			Property: "QuaternionInterpolate", "bool", "",0
			Property: "Lcl Translation", "Lcl Translation", "A+",0,0,3
			Property: "Lcl Rotation", "Lcl Rotation", "A+",0,0,90
		}}
		Vertices: {head}
		,{tail}
		PolygonVertexIndex: {index}
	}}
	Material: "Material::Mat", "" {{
		Properties60:  {{
			Property: "DiffuseColor", "ColorRGB", "",0,1,0
		}}
	}}
	GlobalSettings:  {{
		Properties60:  {{
			Property: "UpAxis", "int", "",1
		}}
	}}
}}
Connections:  {{
	Connect: "OO", "Model::Cube", "Model::Scene"
	Connect: "OO", "Material::Mat", "Model::Cube"
}}
"#,
        head = list(&coords[..12]),
        tail = list(&coords[12..]),
        index = list(&cube_polygons()),
    )
    .into_bytes()
}

fn near(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
}

#[test]
fn fbx_binary_transforms_materials_and_units() {
    for (version, pack) in [(7400, false), (7400, true), (7500, true), (7700, false)] {
        let m = load_b(Format::Fbx, &fbx_binary(version, pack, 1)).unwrap();
        let s = &m.stats;
        let what = format!("FBX {version} packed {pack}");
        assert_eq!((s.triangles, s.vertices), (12, 8), "{what}");
        assert!(s.watertight, "{what}");
        assert!((s.volume - 8.0).abs() < 1e-9, "{what}: volume {}", s.volume);
        assert_eq!(s.min, [5.0, 10.0, 0.0], "{what}");
        assert_eq!(s.extent, [2.0; 3], "{what}");
        assert_eq!(s.unit, Some("m"), "{what}");
        assert!(m.warnings.is_empty(), "{what}: {:?}", m.warnings);
        let parts: Vec<_> =
            m.parts.iter().map(|p| (p.name.as_str(), p.material.as_deref(), p.color, p.triangles)).collect();
        assert_eq!(
            parts,
            [("Box", Some("Red"), [1.0, 0.0, 0.0], 4), ("Box", Some("Blue"), [0.0, 0.0, 1.0], 8)],
            "{what}"
        );
    }
    // A Z-up file is turned so that Y points up: (x, y, z) → (x, z, −y).
    let z_up = load_b(Format::Fbx, &fbx_binary(7400, true, 2)).unwrap();
    assert_eq!(z_up.stats.min, [5.0, 0.0, -12.0]);
    assert_eq!(z_up.stats.extent, [2.0; 3]);
    assert!(fixed_y_up(Format::Fbx));
}

#[test]
fn fbx_ascii_7_and_6() {
    let m = load_b(Format::Fbx, &fbx_ascii_7()).unwrap();
    assert_unit_cube(&m, "FBX ASCII 7");
    assert_eq!(m.stats.min, [5.0, 0.0, 0.0]);
    assert_eq!(m.stats.unit, Some("cm"));
    assert_eq!(m.parts.len(), 1);
    assert_eq!((m.parts[0].name.as_str(), m.parts[0].material.as_deref()), ("Box", None));

    let m = load_b(Format::Fbx, &fbx_ascii_6()).unwrap();
    assert_eq!((m.stats.triangles, m.stats.vertices), (12, 8));
    assert!(m.stats.watertight);
    assert!((m.stats.volume - 1.0).abs() < 1e-6, "{}", m.stats.volume);
    assert!(near(m.stats.min, [-1.0, 0.0, 3.0]), "{:?}", m.stats.min);
    assert!(near(m.stats.max, [0.0, 1.0, 4.0]), "{:?}", m.stats.max);
    assert_eq!(m.parts.len(), 1);
    assert_eq!((m.parts[0].name.as_str(), m.parts[0].material.as_deref()), ("Cube", Some("Mat")));
    assert_eq!(m.parts[0].color, [0.0, 1.0, 0.0]);
}

#[test]
fn fbx_damaged_files() {
    assert!(matches!(load_b(Format::Fbx, b"just some text\n"), Err(LoadError::Malformed(_))));
    assert!(load_b(Format::Fbx, b"Kaydara FBX Binary  \0\x1a\0").is_err());
    // Cut inside the connections: the meshes still show, as they are.
    let full = fbx_binary(7400, false, 1);
    let at = full.windows(11).position(|w| w == b"Connections").unwrap();
    let m = load_b(Format::Fbx, &full[..at + 20]).unwrap();
    assert_unit_cube(&m, "FBX without connections");
    assert!(!m.warnings.is_empty());
    // An array that claims a billion values in a few packed bytes is not inflated.
    let mut bomb = b"Kaydara FBX Binary  \0\x1a\0".to_vec();
    bomb.extend_from_slice(&7400u32.to_le_bytes());
    fbx_node(&mut bomb, false, "Objects", &[], &|out| {
        fbx_node(out, false, "Geometry", &[V::L(1)], &|out| {
            let at = out.len();
            fbx_node(out, false, "Vertices", &[V::Ds(&[0.0; 64], true)], &|_| {});
            // The array's length field follows the record header, the name and the type.
            let len = at + 13 + "Vertices".len() + 1;
            out[len..len + 4].copy_from_slice(&1_000_000_000u32.to_le_bytes());
            fbx_node(out, false, "PolygonVertexIndex", &[V::Is(&[0, 1, !2], false)], &|_| {});
        });
    });
    let t = std::time::Instant::now();
    assert!(load_b(Format::Fbx, &bomb).is_err());
    assert!(t.elapsed() < std::time::Duration::from_secs(1));
    // Models that are each other's parent end at the depth cap.
    let text = r#"Objects: {
	Geometry: 1, "Geometry::G", "Mesh" {
		Vertices: *9 { a: 0,0,0,1,0,0,0,1,0 }
		PolygonVertexIndex: *3 { a: 0,1,-3 }
	}
	Model: 2, "Model::A", "Mesh" { }
	Model: 3, "Model::B", "Null" { }
}
Connections: {
	C: "OO",1,2
	C: "OO",2,3
	C: "OO",3,2
}
"#;
    let m = load_b(Format::Fbx, text.as_bytes()).unwrap();
    assert_eq!(m.stats.triangles, 1);
    assert_eq!(m.warnings.len(), 1, "{:?}", m.warnings);
}
