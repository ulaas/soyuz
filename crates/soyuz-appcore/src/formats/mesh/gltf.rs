//! glTF 2.0 (`.gltf` JSON with embedded `data:` buffers or side-car files next to it,
//! `.glb`): the default scene's node tree (at most `[viewers] max_depth` deep), triangle
//! primitives with their world transform, one part per mesh and material (base colour).
//! Side-car buffers are read only from plain relative names next to the file, within
//! the file cap.

use std::path::{Component, Path};

use base64::Engine as _;

use super::build::Builder;
use crate::formats::{Caps, LoadError};

fn mat_mul(a: &[[f32; 4]; 4], b: &[[f32; 4]; 4]) -> [[f32; 4]; 4] {
    super::camera::mul(a, b)
}

fn transform(m: &[[f32; 4]; 4], p: [f32; 3]) -> [f32; 3] {
    let o = super::camera::apply(m, p);
    let w = if o[3].abs() < 1e-8 { 1.0 } else { o[3] };
    [o[0] / w, o[1] / w, o[2] / w]
}

pub fn parse(data: &[u8], dir: Option<&Path>, caps: &Caps, b: &mut Builder<'_>) -> Result<(), LoadError> {
    let g = gltf::Gltf::from_slice(data).map_err(|e| {
        let why: String = e.to_string().chars().take(160).collect();
        LoadError::Malformed(tr!("viewer-mesh-err-gltf", detail = why))
    })?;
    let cap = caps.max_file_bytes;
    let mut total = 0u64;
    let mut buffers: Vec<Vec<u8>> = Vec::new();
    for buf in g.buffers() {
        let bytes = match buf.source() {
            gltf::buffer::Source::Bin => g.blob.clone().unwrap_or_default(),
            gltf::buffer::Source::Uri(uri) => {
                if let Some(rest) = uri.strip_prefix("data:") {
                    let payload = rest.split_once(";base64,").map(|(_, d)| d).unwrap_or("");
                    if (payload.len() as u64 / 4) * 3 > cap {
                        Vec::new()
                    } else {
                        base64::engine::general_purpose::STANDARD.decode(payload).unwrap_or_default()
                    }
                } else if let Some(d) = dir {
                    side_car(d, uri, cap.saturating_sub(total))
                } else {
                    Vec::new()
                }
            }
        };
        total = total.saturating_add(bytes.len() as u64);
        buffers.push(bytes);
    }
    let ident = super::camera::IDENTITY;
    let mut stack: Vec<(gltf::Node<'_>, [[f32; 4]; 4], u32)> = Vec::new();
    match g.default_scene().or_else(|| g.scenes().next()) {
        Some(scene) => stack.extend(scene.nodes().map(|n| (n, ident, 0))),
        None => stack.extend(g.nodes().map(|n| (n, ident, 0))),
    }
    let mut visited = 0u64;
    let mut deep = false;
    while let Some((node, parent, depth)) = stack.pop() {
        b.tick()?;
        visited += 1;
        if visited > caps.max_entities {
            b.truncated = true;
            break;
        }
        let world = mat_mul(&parent, &node.transform().matrix());
        if let Some(mesh) = node.mesh() {
            let mesh_name = mesh.name().or(node.name()).unwrap_or("").to_string();
            for prim in mesh.primitives() {
                if prim.mode() != gltf::mesh::Mode::Triangles {
                    continue;
                }
                let reader = prim.reader(|bf| buffers.get(bf.index()).map(Vec::as_slice));
                let Some(pos) = reader.read_positions() else { continue };
                let mat = prim.material();
                let c = mat.pbr_metallic_roughness().base_color_factor();
                b.part(&mesh_name, mat.name(), Some([c[0], c[1], c[2]]));
                let base = b.positions.len() as u32;
                for p in pos {
                    if b.vertex(transform(&world, p))?.is_none() {
                        break;
                    }
                }
                let count = b.positions.len() as u32 - base;
                match reader.read_indices() {
                    Some(idx) => {
                        let mut it = idx.into_u32();
                        while let (Some(i0), Some(i1), Some(i2)) = (it.next(), it.next(), it.next()) {
                            if [i0, i1, i2].iter().all(|&i| i < count) {
                                b.tri([base + i0, base + i1, base + i2])?;
                            } else {
                                b.bad_index += 1;
                            }
                            if b.full() {
                                return Ok(());
                            }
                        }
                    }
                    None => {
                        for t in 0..count / 3 {
                            b.tri([base + t * 3, base + t * 3 + 1, base + t * 3 + 2])?;
                            if b.full() {
                                return Ok(());
                            }
                        }
                    }
                }
                if b.full() {
                    return Ok(());
                }
            }
        }
        if depth < caps.max_depth {
            stack.extend(node.children().map(|c| (c, world, depth + 1)));
        } else if node.children().next().is_some() && !deep {
            deep = true;
            b.warnings.push(tr!("viewer-mesh-warn-depth", depth = caps.max_depth));
        }
    }
    Ok(())
}

/// A buffer file next to the `.gltf` (no absolute paths, no `..`), within `cap` bytes.
fn side_car(dir: &Path, uri: &str, cap: u64) -> Vec<u8> {
    let uri = uri.replace("%20", " ");
    let rel = Path::new(&uri);
    if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return Vec::new();
    }
    let p = dir.join(rel);
    match std::fs::metadata(&p) {
        Ok(md) if md.is_file() && md.len() <= cap => std::fs::read(&p).unwrap_or_default(),
        _ => Vec::new(),
    }
}
