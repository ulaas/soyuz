// The 3D viewer's mesh pipeline (`mesh_gpu.rs`).
//
// Pass 1 (`vs_main` / `fs_main`) draws the model into the view's own colour + Depth32
// target (MSAA, resolved): one non-indexed triangle list, so the corner number
// (`vertex_index % 3`) gives barycentrics for the wireframe; flat normals come from the
// view-space position's screen derivatives, lit like the CPU rasterizer
// (`formats::mesh::camera::shade`). Output is premultiplied, gamma-space RGBA on a
// transparent background.
// Pass 2 (`vs_blit` / `fs_blit`) composites the resolved picture into egui's pass.

struct Uniforms {
    view: mat4x4<f32>,
    proj: mat4x4<f32>,
    tint: vec4<f32>,
    wire: vec4<f32>,
    // x: mode (0 shaded, 1 wireframe, 2 both), y: line width (px).
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;

const LIGHT = vec3<f32>(0.3196, 0.5022, 0.8037);

struct VsIn {
    @builtin(vertex_index) index: u32,
    @location(0) position: vec3<f32>,
    @location(1) color: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) vpos: vec3<f32>,
    @location(1) color: vec3<f32>,
    @location(2) bary: vec3<f32>,
};

@vertex
fn vs_main(v: VsIn) -> VsOut {
    var o: VsOut;
    let vp = u.view * vec4<f32>(v.position, 1.0);
    o.clip = u.proj * vp;
    o.vpos = vp.xyz;
    o.color = v.color.rgb;
    let k = v.index % 3u;
    o.bary = vec3<f32>(f32(k == 0u), f32(k == 1u), f32(k == 2u));
    return o;
}

@fragment
fn fs_main(i: VsOut) -> @location(0) vec4<f32> {
    // Derivatives first (uniform control flow).
    let c = cross(dpdx(i.vpos), dpdy(i.vpos));
    let fw = max(fwidth(i.bary), vec3<f32>(1e-6));
    let n = c / max(length(c), 1e-20);
    let shade = 0.18 + 0.67 * abs(dot(n, LIGHT)) + 0.15 * abs(n.z);
    let lit = clamp(i.color * u.tint.rgb * shade, vec3<f32>(0.0), vec3<f32>(1.0));
    let base = pow(lit, vec3<f32>(1.0 / 1.6));
    let d = i.bary / fw;
    let dist = min(d.x, min(d.y, d.z));
    let line = clamp(u.params.y - dist + 0.5, 0.0, 1.0);
    let mode = u.params.x;
    if mode < 0.5 {
        return vec4<f32>(base, 1.0);
    }
    if mode < 1.5 {
        if line <= 0.004 {
            discard;
        }
        return vec4<f32>(u.wire.rgb * line, line);
    }
    return vec4<f32>(mix(base, u.wire.rgb, line * 0.85), 1.0);
}

@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var picture_sampler: sampler;

struct BlitOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// One triangle covering the viewport (egui-wgpu sets it to the callback's rect).
@vertex
fn vs_blit(@builtin(vertex_index) i: u32) -> BlitOut {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    var o: BlitOut;
    o.pos = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    o.uv = vec2<f32>(x, y);
    return o;
}

@fragment
fn fs_blit(i: BlitOut) -> @location(0) vec4<f32> {
    return textureSample(picture, picture_sampler, i.uv);
}

// For an sRGB target: the picture is gamma-space, so decode it.
@fragment
fn fs_blit_linear(i: BlitOut) -> @location(0) vec4<f32> {
    let c = textureSample(picture, picture_sampler, i.uv);
    let a = max(c.a, 1e-6);
    return vec4<f32>(pow(c.rgb / a, vec3<f32>(2.2)) * c.a, c.a);
}
