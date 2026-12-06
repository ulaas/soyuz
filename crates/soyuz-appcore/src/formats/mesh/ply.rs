//! PLY (Stanford polygon files): ASCII, binary little- and big-endian. The `vertex`
//! element's `x y z` and the `face` element's index list (`vertex_indices` /
//! `vertex_index`, fanned) are read; other elements and properties are skipped.
//! Declared element counts are checked against the bytes left before anything is
//! allocated.

use super::build::Builder;
use crate::formats::LoadError;

const MAX_HEADER: usize = 64 << 10;
const MAX_ELEMENTS: usize = 64;
const MAX_PROPS: usize = 256;
/// Most corners in one face.
const MAX_FACE: u64 = 4096;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ty {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Ty {
    fn parse(s: &str) -> Option<Ty> {
        Some(match s {
            "char" | "int8" => Ty::I8,
            "uchar" | "uint8" => Ty::U8,
            "short" | "int16" => Ty::I16,
            "ushort" | "uint16" => Ty::U16,
            "int" | "int32" => Ty::I32,
            "uint" | "uint32" => Ty::U32,
            "float" | "float32" => Ty::F32,
            "double" | "float64" => Ty::F64,
            _ => return None,
        })
    }

    fn size(self) -> usize {
        match self {
            Ty::I8 | Ty::U8 => 1,
            Ty::I16 | Ty::U16 => 2,
            Ty::I32 | Ty::U32 | Ty::F32 => 4,
            Ty::F64 => 8,
        }
    }
}

#[derive(Clone, Debug)]
enum Prop {
    Scalar(String, Ty),
    List(String, Ty, Ty),
}

#[derive(Clone, Debug)]
struct Element {
    name: String,
    count: u64,
    props: Vec<Prop>,
}

#[derive(Clone, Copy, PartialEq)]
enum Enc {
    Ascii,
    Le,
    Be,
}

fn bad(why: &str) -> LoadError {
    LoadError::Malformed(tr!("viewer-mesh-err-ply", detail = why))
}

pub fn parse(data: &[u8], b: &mut Builder<'_>) -> Result<(), LoadError> {
    // Header.
    let end = data[..data.len().min(MAX_HEADER)]
        .windows(10)
        .position(|w| w == b"end_header")
        .ok_or_else(|| bad("end_header"))?;
    let mut body = end + 10;
    // The line break after end_header.
    if data.get(body) == Some(&b'\r') {
        body += 1;
    }
    if data.get(body) == Some(&b'\n') {
        body += 1;
    }
    let header = String::from_utf8_lossy(&data[..end]);
    let mut lines = header.lines();
    if lines.next().map(str::trim) != Some("ply") {
        return Err(bad("ply"));
    }
    let mut enc = None;
    let mut elements: Vec<Element> = Vec::new();
    for line in lines {
        let mut it = line.split_ascii_whitespace();
        match it.next() {
            Some("format") => {
                enc = Some(match it.next() {
                    Some("ascii") => Enc::Ascii,
                    Some("binary_little_endian") => Enc::Le,
                    Some("binary_big_endian") => Enc::Be,
                    _ => return Err(bad("format")),
                })
            }
            Some("element") => {
                if elements.len() >= MAX_ELEMENTS {
                    return Err(bad("element"));
                }
                let name = it.next().unwrap_or("").to_string();
                let count = it.next().and_then(|c| c.parse::<u64>().ok()).ok_or_else(|| bad("element"))?;
                elements.push(Element { name, count, props: Vec::new() });
            }
            Some("property") => {
                let el = elements.last_mut().ok_or_else(|| bad("property"))?;
                if el.props.len() >= MAX_PROPS {
                    return Err(bad("property"));
                }
                let p = match it.next() {
                    Some("list") => {
                        let c = it.next().and_then(Ty::parse).ok_or_else(|| bad("property"))?;
                        let t = it.next().and_then(Ty::parse).ok_or_else(|| bad("property"))?;
                        Prop::List(it.next().unwrap_or("").to_string(), c, t)
                    }
                    Some(t) => {
                        Prop::Scalar(it.next().unwrap_or("").to_string(), Ty::parse(t).ok_or_else(|| bad("property"))?)
                    }
                    None => return Err(bad("property")),
                };
                el.props.push(p);
            }
            _ => {}
        }
    }
    let enc = enc.ok_or_else(|| bad("format"))?;
    // Declared counts against the bytes left (before any allocation) and the caps.
    let left = (data.len() - body.min(data.len())) as u64;
    let mut need = 0u64;
    for el in &elements {
        let min = match enc {
            // At least one digit and a separator per value.
            Enc::Ascii => 2 * el.props.len() as u64,
            _ => el
                .props
                .iter()
                .map(|p| match p {
                    Prop::Scalar(_, t) => t.size() as u64,
                    Prop::List(_, c, _) => c.size() as u64,
                })
                .sum(),
        };
        need = need.saturating_add(el.count.saturating_mul(min));
        if (el.name == "vertex" || el.name == "face") && el.count > b.caps.max_entities {
            return Err(LoadError::Limit { key: "viewers.max_entities" });
        }
    }
    if need > left {
        return Err(LoadError::Malformed(tr!("viewer-mesh-err-ply-counts").into()));
    }
    let mut r = Reader { data, at: body, enc };
    for el in &elements {
        let xyz = ["x", "y", "z"].map(|n| el.props.iter().position(|p| matches!(p, Prop::Scalar(s, _) if s == n)));
        let list = el
            .props
            .iter()
            .position(|p| matches!(p, Prop::List(s, _, _) if s == "vertex_indices" || s == "vertex_index"));
        let is_vertex = el.name == "vertex" && xyz.iter().all(Option::is_some);
        let is_face = el.name == "face" && list.is_some();
        if is_vertex {
            b.reserve_vertices(el.count as usize);
        } else if is_face {
            b.reserve_tris(el.count as usize);
            b.part("", None, None);
        }
        let mut vals = [f32::NAN; 3];
        let mut idx: Vec<u32> = Vec::new();
        for _ in 0..el.count {
            b.tick()?;
            for (pi, p) in el.props.iter().enumerate() {
                match p {
                    Prop::Scalar(_, t) => {
                        let v = r.scalar(*t).ok_or_else(truncated)?;
                        if is_vertex {
                            for k in 0..3 {
                                if xyz[k] == Some(pi) {
                                    vals[k] = v as f32;
                                }
                            }
                        }
                    }
                    Prop::List(_, c, t) => {
                        let n = r.scalar(*c).ok_or_else(truncated)?;
                        if !(0.0..=MAX_FACE as f64).contains(&n) || n.fract() != 0.0 {
                            return Err(bad("list"));
                        }
                        let want = is_face && list == Some(pi);
                        idx.clear();
                        for _ in 0..n as u64 {
                            let v = r.scalar(*t).ok_or_else(truncated)?;
                            if want {
                                idx.push(if v >= 0.0 && v < u32::MAX as f64 { v as u32 } else { u32::MAX });
                            }
                        }
                        if want {
                            for k in 1..idx.len().saturating_sub(1) {
                                b.tri([idx[0], idx[k], idx[k + 1]])?;
                            }
                        }
                    }
                }
            }
            if is_vertex {
                b.vertex(vals)?;
                vals = [f32::NAN; 3];
            }
            if b.full() {
                return Ok(());
            }
        }
    }
    Ok(())
}

fn truncated() -> LoadError {
    LoadError::Malformed(tr!("viewer-mesh-err-truncated").into())
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
    enc: Enc,
}

impl Reader<'_> {
    fn scalar(&mut self, t: Ty) -> Option<f64> {
        match self.enc {
            Enc::Ascii => {
                let rest = self.data.get(self.at..)?;
                let start = rest.iter().position(|c| !c.is_ascii_whitespace())?;
                let len = rest[start..].iter().position(|c| c.is_ascii_whitespace()).unwrap_or(rest.len() - start);
                self.at += start + len;
                let tok = std::str::from_utf8(&rest[start..start + len]).ok()?;
                tok.parse::<f64>().ok().or(Some(f64::NAN))
            }
            enc => {
                let n = t.size();
                let b = self.data.get(self.at..self.at + n)?;
                self.at += n;
                let le = enc == Enc::Le;
                let mut a = [0u8; 8];
                a[..n].copy_from_slice(b);
                if !le {
                    a[..n].reverse();
                }
                Some(match t {
                    Ty::I8 => a[0] as i8 as f64,
                    Ty::U8 => a[0] as f64,
                    Ty::I16 => i16::from_le_bytes([a[0], a[1]]) as f64,
                    Ty::U16 => u16::from_le_bytes([a[0], a[1]]) as f64,
                    Ty::I32 => i32::from_le_bytes([a[0], a[1], a[2], a[3]]) as f64,
                    Ty::U32 => u32::from_le_bytes([a[0], a[1], a[2], a[3]]) as f64,
                    Ty::F32 => f32::from_le_bytes([a[0], a[1], a[2], a[3]]) as f64,
                    Ty::F64 => f64::from_le_bytes(a),
                })
            }
        }
    }
}
