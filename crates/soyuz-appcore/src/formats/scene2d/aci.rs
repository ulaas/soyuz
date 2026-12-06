//! The AutoCAD Color Index (ACI): 255 palette colours by index.
//!
//! 1–9 are the named colours, 10–249 are 24 hues in 15° steps with five brightness levels
//! (even indices fully saturated, odd ones half), 250–255 are greys. Index 7 is the
//! foreground ([`super::INK`]): white on dark backgrounds, black on light ones.

use super::{INK, Rgba};

/// The colour of ACI `i` (0 = BYBLOCK and 256 = BYLAYER are resolved by the caller; out of
/// range indices fall back to [`INK`]).
pub fn color(i: i32) -> Rgba {
    let rgb = |v: u32| [(v >> 16) as u8, (v >> 8) as u8, v as u8, 255];
    match i {
        1 => rgb(0xFF0000),
        2 => rgb(0xFFFF00),
        3 => rgb(0x00FF00),
        4 => rgb(0x00FFFF),
        5 => rgb(0x0000FF),
        6 => rgb(0xFF00FF),
        8 => rgb(0x808080),
        9 => rgb(0xC0C0C0),
        250 => rgb(0x333333),
        251 => rgb(0x505050),
        252 => rgb(0x696969),
        253 => rgb(0x828282),
        254 => rgb(0xBEBEBE),
        255 => rgb(0xFFFFFF),
        10..=249 => {
            let hue = ((i - 10) / 10) as f64 * 15.0;
            let j = (i % 10) as usize;
            let v = [255.0, 204.0, 153.0, 127.0, 76.0][j / 2];
            let s = if j.is_multiple_of(2) { 1.0 } else { 0.5 };
            hsv(hue, s, v)
        }
        _ => INK,
    }
}

fn hsv(h: f64, s: f64, v: f64) -> Rgba {
    let c = v * s;
    let m = v - c;
    let hp = h / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let q = |f: f64| (f + m).floor().clamp(0.0, 255.0) as u8;
    [q(r), q(g), q(b), 255]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_entries() {
        assert_eq!(color(1), [255, 0, 0, 255]);
        assert_eq!(color(7), INK);
        assert_eq!(color(10), [255, 0, 0, 255]);
        assert_eq!(color(11), [255, 127, 127, 255]);
        assert_eq!(color(12), [204, 0, 0, 255]);
        assert_eq!(color(20), [255, 63, 0, 255]);
        assert_eq!(color(90), [0, 255, 0, 255]);
        assert_eq!(color(170), [0, 0, 255, 255]);
        assert_eq!(color(19), [76, 38, 38, 255]);
        assert_eq!(color(0), INK);
        assert_eq!(color(300), INK);
    }
}
