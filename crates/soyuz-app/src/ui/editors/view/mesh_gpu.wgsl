// The 3D viewer's mesh pipeline (owned by the mesh agent; `mesh_gpu.rs`).
// Wave 0: a minimal lit-surface shader the agent replaces (barycentric wireframe, MSAA
// resolve, up-axis and clip planes come with the real pipeline).

struct Camera {
    view_proj: mat4x4<f32>,
    light_dir: vec4<f32>,
    base_color: vec4<f32>,
};

@group(0) @binding(0) var<uniform> camera: Camera;

struct VsIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
};

@vertex
fn vs_main(v: VsIn) -> VsOut {
    var o: VsOut;
    o.clip = camera.view_proj * vec4<f32>(v.position, 1.0);
    o.normal = v.normal;
    return o;
}

@fragment
fn fs_main(i: VsOut) -> @location(0) vec4<f32> {
    let n = normalize(i.normal);
    let lambert = abs(dot(n, normalize(camera.light_dir.xyz)));
    let shade = 0.25 + 0.75 * lambert;
    return vec4<f32>(camera.base_color.rgb * shade, camera.base_color.a);
}
