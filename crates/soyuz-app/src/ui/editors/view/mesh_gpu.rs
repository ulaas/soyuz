//! The 3D viewer's GPU path (owned by the mesh agent, `docs/VIEWERS-CONTRACT.md`): an
//! `egui_wgpu` paint callback that renders a mesh into the view's own colour + Depth32
//! target (MSAA from `[viewers.mesh_view] msaa`, clamped to what the device supports,
//! resolved into a texture) in `prepare`, and composites that texture into egui's pass
//! in `paint`. The shader (`mesh_gpu.wgsl`) lights flat faces and draws the wireframe
//! from barycentrics.
//!
//! * The model goes to the GPU once: [`mesh_bytes`] builds the vertex bytes (16 bytes per
//!   corner, non-indexed, in chunks of at most [`CHUNK_TRIS`] triangles) on a worker
//!   thread, and the first [`paint`] that has them uploads them into buffers cached by
//!   the model's id. Buffers of models not drawn for [`IDLE_MESH`] are freed, and so are
//!   the targets of views not drawn for [`IDLE_VIEW`].
//! * Like `ui::preview::video_gpu`: [`init`] registers [`Resources`] in egui-wgpu's
//!   callback resources at start-up (wgpu renderer only); [`available`] is `false`
//!   otherwise (glow renderer, tests) and the CPU rasterizer draws instead.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use eframe::egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::wgpu;

use crate::formats::mesh::{Geometry, MeshModel};

/// The WGSL source of the mesh pipeline.
pub const SHADER: &str = include_str!("mesh_gpu.wgsl");

/// Bytes per vertex: position (3 × f32) and colour (RGBA8).
pub const VERTEX_BYTES: usize = 16;
/// Triangles per vertex buffer (48 MiB).
pub const CHUNK_TRIS: usize = 1 << 20;
/// Size of the shader's `Uniforms` block.
pub const UNIFORM_BYTES: usize = 176;
const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
pub const IDLE_VIEW: Duration = Duration::from_secs(5);
pub const IDLE_MESH: Duration = Duration::from_secs(15);

/// What [`init`] found: the target format and the device's limits.
#[derive(Clone, Copy, Debug)]
pub struct GpuInfo {
    pub target_format: wgpu::TextureFormat,
    pub max_texture_side: u32,
    /// Largest MSAA sample count the offscreen colour and depth formats support (1 when
    /// none).
    pub max_samples: u32,
}

static INFO: OnceLock<GpuInfo> = OnceLock::new();

/// Register the pipeline with the wgpu renderer (once, at start-up). Nothing happens
/// with another renderer.
pub fn init(cc: &eframe::CreationContext<'_>) {
    let Some(rs) = cc.wgpu_render_state.as_ref() else { return };
    let color = rs.adapter.get_texture_format_features(COLOR_FORMAT).flags;
    let depth = rs.adapter.get_texture_format_features(DEPTH_FORMAT).flags;
    let max_samples = [8, 4, 2]
        .into_iter()
        .find(|n| color.sample_count_supported(*n) && depth.sample_count_supported(*n))
        .unwrap_or(1);
    let res = Resources::new(&rs.device, rs.target_format);
    rs.renderer.write().callback_resources.insert(res);
    let _ = INFO.set(GpuInfo {
        target_format: rs.target_format,
        max_texture_side: rs.device.limits().max_texture_dimension_2d,
        max_samples,
    });
}

/// The GPU path can draw (wgpu renderer, [`init`] ran).
pub fn available() -> bool {
    INFO.get().is_some()
}

/// What [`init`] found (`None` without the GPU path).
pub fn info() -> Option<GpuInfo> {
    INFO.get().copied()
}

// ---- vertex bytes (built on a worker) ---------------------------------------------------

/// A model's vertex data, ready to upload.
pub struct MeshBytes {
    pub id: u64,
    /// `(bytes, vertices)` per chunk.
    pub chunks: Vec<(Vec<u8>, u32)>,
}

enum Slot {
    Building,
    Ready(Arc<MeshBytes>),
}

/// Built vertex data by model id, with the last time a frame asked for it.
static BUILT: Mutex<Option<HashMap<u64, (Slot, Instant)>>> = Mutex::new(None);

/// Encode the triangles of `g` (non-indexed corners, part colours).
pub fn encode(id: u64, g: &Geometry) -> MeshBytes {
    let colors: Vec<[u8; 4]> = g
        .colors
        .iter()
        .map(|c| [c[0], c[1], c[2]].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8))
        .map(|c| [c[0], c[1], c[2], 255])
        .collect();
    let mut chunks = Vec::new();
    for (tris, parts) in g.tris.chunks(CHUNK_TRIS).zip(g.tri_part.chunks(CHUNK_TRIS)) {
        let mut out = Vec::with_capacity(tris.len() * 3 * VERTEX_BYTES);
        for (t, &p) in tris.iter().zip(parts) {
            let c = colors.get(p as usize).copied().unwrap_or([200, 204, 214, 255]);
            for &i in t {
                let v = g.positions.get(i as usize).copied().unwrap_or([0.0; 3]);
                for x in v {
                    out.extend_from_slice(&x.to_le_bytes());
                }
                out.extend_from_slice(&c);
            }
        }
        chunks.push((out, (tris.len() * 3) as u32));
    }
    MeshBytes { id, chunks }
}

/// The vertex data of `m`, building it on a worker the first time (`None` until it is
/// ready; `ctx` repaints then).
pub fn mesh_bytes(m: &MeshModel, ctx: &egui::Context) -> Option<Arc<MeshBytes>> {
    let now = Instant::now();
    let mut guard = BUILT.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    map.retain(|k, (_, used)| *k == m.id || now.duration_since(*used) < IDLE_MESH);
    match map.get_mut(&m.id) {
        Some((Slot::Ready(b), used)) => {
            *used = now;
            Some(b.clone())
        }
        Some((Slot::Building, used)) => {
            *used = now;
            None
        }
        None => {
            map.insert(m.id, (Slot::Building, now));
            let (id, g, ctx) = (m.id, m.geometry.clone(), ctx.clone());
            let spawned = std::thread::Builder::new().name("soyuz-mesh-upload".into()).spawn(move || {
                let bytes = Arc::new(encode(id, &g));
                let mut guard = BUILT.lock().unwrap_or_else(|e| e.into_inner());
                if let Some((slot, _)) = guard.get_or_insert_with(HashMap::new).get_mut(&id) {
                    *slot = Slot::Ready(bytes);
                }
                ctx.request_repaint();
            });
            if spawned.is_err() {
                map.remove(&m.id);
            }
            None
        }
    }
}

// ---- the callback -------------------------------------------------------------------

/// The shader's `Uniforms` block (layout in `mesh_gpu.wgsl`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Uniforms {
    pub view: [[f32; 4]; 4],
    pub proj: [[f32; 4]; 4],
    pub tint: [f32; 3],
    pub wire: [f32; 3],
    /// 0 shaded, 1 wireframe, 2 both.
    pub mode: u32,
    /// Line width in pixels.
    pub line_px: f32,
}

impl Uniforms {
    pub fn bytes(&self) -> [u8; UNIFORM_BYTES] {
        let mut out = [0u8; UNIFORM_BYTES];
        let mut at = 0;
        let mut put = |v: f32| {
            out[at..at + 4].copy_from_slice(&v.to_le_bytes());
            at += 4;
        };
        for m in [&self.view, &self.proj] {
            for col in m {
                for v in col {
                    put(*v);
                }
            }
        }
        for v in [self.tint, self.wire] {
            put(v[0]);
            put(v[1]);
            put(v[2]);
            put(1.0);
        }
        put(self.mode as f32);
        put(self.line_px);
        put(0.0);
        put(0.0);
        out
    }
}

/// Draw `mesh` into `rect` for view `view` (`size_px`: the rect in physical pixels).
pub fn paint(
    painter: &egui::Painter,
    rect: egui::Rect,
    view: u64,
    mesh: Arc<MeshBytes>,
    size_px: [u32; 2],
    samples: u32,
    uniforms: Uniforms,
) {
    let max = info().map(|i| i.max_texture_side).unwrap_or(2048).max(1);
    let size = [size_px[0].clamp(1, max), size_px[1].clamp(1, max)];
    let samples = info().map(|i| samples.min(i.max_samples)).unwrap_or(1).max(1);
    painter.add(egui_wgpu::Callback::new_paint_callback(
        rect,
        MeshCallback { view, mesh, size, samples, uniforms: uniforms.bytes() },
    ));
}

/// The paint callback of one view.
pub struct MeshCallback {
    pub view: u64,
    pub mesh: Arc<MeshBytes>,
    pub size: [u32; 2],
    pub samples: u32,
    pub uniforms: [u8; UNIFORM_BYTES],
}

impl CallbackTrait for MeshCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(r) = resources.get_mut::<Resources>() else { return Vec::new() };
        let now = Instant::now();
        r.views.retain(|k, v| *k == self.view || now.duration_since(v.used) < IDLE_VIEW);
        r.meshes.retain(|k, m| *k == self.mesh.id || now.duration_since(m.used) < IDLE_MESH);
        if let std::collections::hash_map::Entry::Vacant(slot) = r.meshes.entry(self.mesh.id) {
            let buffers = self
                .mesh
                .chunks
                .iter()
                .map(|(bytes, n)| {
                    let b = device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("soyuz_mesh_vertices"),
                        size: bytes.len().max(VERTEX_BYTES) as u64,
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    queue.write_buffer(&b, 0, bytes);
                    (b, *n)
                })
                .collect();
            slot.insert(GpuMesh { buffers, used: now });
        }
        if r.views.get(&self.view).is_none_or(|t| t.size != self.size || t.samples != self.samples) {
            let t = ViewTargets::new(device, r, self.size, self.samples);
            r.views.insert(self.view, t);
        }
        r.pipeline(device, self.samples);
        let (Some(t), Some(mesh), Some(pipe)) =
            (r.views.get_mut(&self.view), r.meshes.get_mut(&self.mesh.id), r.pipes.get(&self.samples))
        else {
            return Vec::new();
        };
        t.used = now;
        mesh.used = now;
        queue.write_buffer(&t.uniform, 0, &self.uniforms);
        let (view, resolve) = match &t.msaa {
            Some(ms) => (ms, Some(&t.resolve)),
            None => (&t.resolve, None),
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("soyuz_mesh"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: resolve,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &t.depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, &t.bind, &[]);
        for (b, n) in &mesh.buffers {
            pass.set_vertex_buffer(0, b.slice(..));
            pass.draw(0..*n, 0..1);
        }
        drop(pass);
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let Some(r) = resources.get::<Resources>() else { return };
        let Some(t) = r.views.get(&self.view) else { return };
        pass.set_pipeline(&r.blit);
        pass.set_bind_group(0, &t.blit_bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

// ---- resources ------------------------------------------------------------------------

/// The pipelines plus every view's targets and every model's buffers (egui-wgpu's
/// callback resources).
pub struct Resources {
    module: wgpu::ShaderModule,
    mesh_layout: wgpu::BindGroupLayout,
    mesh_pipeline_layout: wgpu::PipelineLayout,
    /// Mesh pipelines by sample count.
    pipes: HashMap<u32, wgpu::RenderPipeline>,
    blit_layout: wgpu::BindGroupLayout,
    blit: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    /// Per-view targets, keyed by the view's id.
    pub views: HashMap<u64, ViewTargets>,
    meshes: HashMap<u64, GpuMesh>,
}

struct GpuMesh {
    buffers: Vec<(wgpu::Buffer, u32)>,
    used: Instant,
}

/// One view's GPU state: the MSAA colour target (when sampled), the resolved picture,
/// the depth target, the uniform buffer and both bind groups.
pub struct ViewTargets {
    size: [u32; 2],
    samples: u32,
    msaa: Option<wgpu::TextureView>,
    resolve: wgpu::TextureView,
    depth: wgpu::TextureView,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
    blit_bind: wgpu::BindGroup,
    used: Instant,
}

fn target(
    device: &wgpu::Device,
    size: [u32; 2],
    samples: u32,
    format: wgpu::TextureFormat,
    sampled: bool,
) -> wgpu::TextureView {
    let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
    if sampled {
        usage |= wgpu::TextureUsages::TEXTURE_BINDING;
    }
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("soyuz_mesh_target"),
            size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

impl ViewTargets {
    fn new(device: &wgpu::Device, r: &Resources, size: [u32; 2], samples: u32) -> ViewTargets {
        let msaa = (samples > 1).then(|| target(device, size, samples, COLOR_FORMAT, false));
        let resolve = target(device, size, 1, COLOR_FORMAT, true);
        let depth = target(device, size, samples, DEPTH_FORMAT, false);
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("soyuz_mesh_uniforms"),
            size: UNIFORM_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("soyuz_mesh"),
            layout: &r.mesh_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }],
        });
        let blit_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("soyuz_mesh_blit"),
            layout: &r.blit_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&resolve) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&r.sampler) },
            ],
        });
        ViewTargets { size, samples, msaa, resolve, depth, uniform, bind, blit_bind, used: Instant::now() }
    }
}

impl Resources {
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Resources {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("soyuz_mesh"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let mesh_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("soyuz_mesh"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(UNIFORM_BYTES as u64),
                },
                count: None,
            }],
        });
        let mesh_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("soyuz_mesh"),
            bind_group_layouts: &[Some(&mesh_layout)],
            immediate_size: 0,
        });
        let blit_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("soyuz_mesh_blit"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let blit_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("soyuz_mesh_blit"),
            bind_group_layouts: &[Some(&blit_layout)],
            immediate_size: 0,
        });
        let blit = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("soyuz_mesh_blit"),
            layout: Some(&blit_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_blit"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(if target_format.is_srgb() { "fs_blit_linear" } else { "fs_blit" }),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("soyuz_mesh_blit"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Resources {
            module,
            mesh_layout,
            mesh_pipeline_layout,
            pipes: HashMap::new(),
            blit_layout,
            blit,
            sampler,
            views: HashMap::new(),
            meshes: HashMap::new(),
        }
    }

    /// The mesh pipeline for `samples` (made on first use).
    fn pipeline(&mut self, device: &wgpu::Device, samples: u32) {
        if self.pipes.contains_key(&samples) {
            return;
        }
        let p = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("soyuz_mesh"),
            layout: Some(&self.mesh_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &self.module,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: VERTEX_BYTES as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &[
                        wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
                        wgpu::VertexAttribute { format: wgpu::VertexFormat::Unorm8x4, offset: 12, shader_location: 1 },
                    ],
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
            fragment: Some(wgpu::FragmentState {
                module: &self.module,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        self.pipes.insert(samples, p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_is_valid_wgsl() {
        let module = wgpu::naga::front::wgsl::parse_str(SHADER).expect("parses");
        wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("validates");
        for e in ["vs_main", "fs_main", "vs_blit", "fs_blit", "fs_blit_linear"] {
            assert!(module.entry_points.iter().any(|p| p.name == e), "{e}");
        }
        // No GPU in unit tests: the CPU path draws.
        assert!(!available());
    }

    #[test]
    fn vertex_bytes_and_uniform_layout() {
        let g = Geometry {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            tris: vec![[0, 1, 2], [2, 1, 0]],
            tri_part: vec![0, 0],
            colors: vec![[1.0, 0.0, 0.5]],
        };
        let b = encode(7, &g);
        assert_eq!(b.chunks.len(), 1);
        assert_eq!(b.chunks[0].1, 6);
        assert_eq!(b.chunks[0].0.len(), 6 * VERTEX_BYTES);
        assert_eq!(&b.chunks[0].0[12..16], &[255, 0, 128, 255]);
        assert_eq!(f32::from_le_bytes(b.chunks[0].0[16..20].try_into().unwrap()), 1.0);
        let u = Uniforms {
            view: [[1.0, 2.0, 3.0, 4.0]; 4],
            proj: [[5.0; 4]; 4],
            tint: [0.5; 3],
            wire: [0.25; 3],
            mode: 2,
            line_px: 1.5,
        };
        let bytes = u.bytes();
        let f = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((f(4), f(64), f(128), f(144), f(156), f(160), f(164)), (2.0, 5.0, 0.5, 0.25, 1.0, 2.0, 1.5));
    }

    /// Poll a future to completion (wgpu's native futures are ready at once).
    fn block_on<F: std::future::Future>(f: F) -> F::Output {
        let mut f = std::pin::pin!(f);
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        loop {
            if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) {
                return v;
            }
            std::thread::yield_now();
        }
    }

    /// The pipelines build on a real device (skipped without a GPU adapter).
    #[test]
    fn pipelines_build_on_a_device() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let Ok(adapter) = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else { return };
        let Ok((device, _queue)) = block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())) else { return };
        let mut r = Resources::new(&device, wgpu::TextureFormat::Bgra8Unorm);
        r.pipeline(&device, 1);
        r.pipeline(&device, 4);
        let t = ViewTargets::new(&device, &r, [64, 48], 4);
        assert!(t.msaa.is_some());
    }
}
