// The CAD viewer's GPU path (`cad_gpu.rs`): the drawing's tessellated egui mesh, kept in a
// vertex buffer, moved and scaled by a uniform while the view pans and zooms.

struct U {
    // p' = base + (p - origin) * k, in points.
    base: vec2<f32>,
    origin: vec2<f32>,
    k: f32,
    // 1: the target is sRGB (write linear values).
    srgb: f32,
    // The screen in points.
    screen: vec2<f32>,
};

@group(0) @binding(0) var<uniform> u: U;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_main(@location(0) p: vec2<f32>, @location(1) c: vec4<f32>) -> VOut {
    let s = u.base + (p - u.origin) * u.k;
    var o: VOut;
    o.pos = vec4<f32>(2.0 * s.x / u.screen.x - 1.0, 1.0 - 2.0 * s.y / u.screen.y, 0.0, 1.0);
    o.color = c;
    return o;
}

fn linear(c: vec3<f32>) -> vec3<f32> {
    let lower = c / 12.92;
    let higher = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(higher, lower, c < vec3<f32>(0.04045));
}

@fragment
fn fs_main(i: VOut) -> @location(0) vec4<f32> {
    // Colours are premultiplied, gamma-encoded (egui's `Color32`).
    if (u.srgb > 0.5) {
        let a = i.color.a;
        if (a <= 0.0) {
            return vec4<f32>(0.0);
        }
        return vec4<f32>(linear(i.color.rgb / a) * a, a);
    }
    return i.color;
}
