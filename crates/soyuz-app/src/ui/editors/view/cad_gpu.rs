//! The CAD viewer's GPU path (owned by the CAD agent): the drawing's tessellated mesh is
//! uploaded once to a vertex buffer and drawn by an `egui_wgpu` paint callback, moved and
//! scaled by a uniform ([`Xform`]) while the view pans and zooms, so a 200 000-entity
//! drawing costs no CPU per frame until the mesh is rebuilt (`cad::paint`). The pipeline
//! is created on first use from the target format the 3D viewer's start-up hook recorded
//! (`mesh_gpu::info`); without it (glow renderer, tests) [`available`] is `false` and the
//! painter moves a copy of the mesh on the CPU instead.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::wgpu;
use egui::Pos2;
use egui::epaint::Mesh;

/// The WGSL source of the pipeline.
pub const SHADER: &str = include_str!("cad_gpu.wgsl");
/// Size of the shader's uniform block.
const UNIFORM_BYTES: u64 = 32;
/// Bytes per vertex (egui's `Vertex`: position, uv, colour).
const VERTEX_BYTES: u64 = 20;
/// A view's buffers are freed when it has not been drawn for this long.
const IDLE: Duration = Duration::from_secs(5);

/// The GPU path can draw (wgpu renderer).
pub fn available() -> bool {
    super::mesh_gpu::info().is_some()
}

/// From the mesh's build-time positions to now: `p' = base + (p - origin) * k` (points).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Xform {
    pub base: Pos2,
    pub origin: Pos2,
    pub k: f32,
}

/// Draw `mesh` (positions in points, as tessellated) moved by `x`, clipped to `rect`.
pub fn paint(painter: &egui::Painter, rect: egui::Rect, view: u64, mesh: Arc<Mesh>, x: Xform) {
    painter.add(egui_wgpu::Callback::new_paint_callback(rect, CadCallback { view, mesh, x }));
}

struct CadCallback {
    view: u64,
    mesh: Arc<Mesh>,
    x: Xform,
}

struct Pipe {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    srgb: bool,
}

struct ViewBufs {
    /// The mesh uploaded (kept, so a new mesh never shares its address).
    mesh: Arc<Mesh>,
    vbuf: Option<wgpu::Buffer>,
    ibuf: Option<wgpu::Buffer>,
    count: u32,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
    used: Instant,
}

struct Resources {
    pipe: Pipe,
    views: HashMap<u64, ViewBufs>,
}

impl Pipe {
    fn new(device: &wgpu::Device, target: wgpu::TextureFormat) -> Pipe {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("soyuz_cad"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("soyuz_cad"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(UNIFORM_BYTES),
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("soyuz_cad"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let attributes = [
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 0, shader_location: 0 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Unorm8x4, offset: 16, shader_location: 1 },
        ];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("soyuz_cad"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: VERTEX_BYTES,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attributes,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        Pipe { pipeline, layout, srgb: target.is_srgb() }
    }
}

/// The vertex bytes of `m` (position and colour; uv is unused).
fn vertex_bytes(m: &Mesh) -> Vec<u8> {
    let mut out = Vec::with_capacity(m.vertices.len() * VERTEX_BYTES as usize);
    for v in &m.vertices {
        out.extend_from_slice(&v.pos.x.to_le_bytes());
        out.extend_from_slice(&v.pos.y.to_le_bytes());
        out.extend_from_slice(&[0; 8]);
        out.extend_from_slice(&v.color.to_array());
    }
    out
}

fn index_bytes(m: &Mesh) -> Vec<u8> {
    m.indices.iter().flat_map(|i| i.to_le_bytes()).collect()
}

fn buffer(device: &wgpu::Device, queue: &wgpu::Queue, data: &[u8], usage: wgpu::BufferUsages) -> Option<wgpu::Buffer> {
    if data.is_empty() {
        return None;
    }
    let b = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("soyuz_cad"),
        size: data.len() as u64,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&b, 0, data);
    Some(b)
}

impl CallbackTrait for CadCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(info) = super::mesh_gpu::info() else { return Vec::new() };
        if resources.get::<Resources>().is_none() {
            resources.insert(Resources { pipe: Pipe::new(device, info.target_format), views: HashMap::new() });
        }
        let Some(r) = resources.get_mut::<Resources>() else { return Vec::new() };
        let now = Instant::now();
        r.views.retain(|k, v| *k == self.view || now.duration_since(v.used) < IDLE);
        let stale = r.views.get(&self.view).is_none_or(|v| !Arc::ptr_eq(&v.mesh, &self.mesh));
        if stale {
            let uniform = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("soyuz_cad_uniform"),
                size: UNIFORM_BYTES,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("soyuz_cad"),
                layout: &r.pipe.layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }],
            });
            let vb = buffer(device, queue, &vertex_bytes(&self.mesh), wgpu::BufferUsages::VERTEX);
            let ib = buffer(device, queue, &index_bytes(&self.mesh), wgpu::BufferUsages::INDEX);
            let count = u32::try_from(self.mesh.indices.len()).unwrap_or(0);
            r.views.insert(
                self.view,
                ViewBufs { mesh: self.mesh.clone(), vbuf: vb, ibuf: ib, count, uniform, bind, used: now },
            );
        }
        let Some(v) = r.views.get_mut(&self.view) else { return Vec::new() };
        v.used = now;
        let ppp = screen.pixels_per_point.max(0.1);
        let vals = [
            self.x.base.x,
            self.x.base.y,
            self.x.origin.x,
            self.x.origin.y,
            self.x.k,
            if r.pipe.srgb { 1.0 } else { 0.0 },
            screen.size_in_pixels[0] as f32 / ppp,
            screen.size_in_pixels[1] as f32 / ppp,
        ];
        let bytes: Vec<u8> = vals.iter().flat_map(|f| f.to_le_bytes()).collect();
        queue.write_buffer(&v.uniform, 0, &bytes);
        Vec::new()
    }

    fn paint(
        &self,
        info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let Some(r) = resources.get::<Resources>() else { return };
        let Some(v) = r.views.get(&self.view) else { return };
        let (Some(vb), Some(ib)) = (&v.vbuf, &v.ibuf) else { return };
        if v.count == 0 {
            return;
        }
        // The whole screen as the viewport (positions are screen points); egui's scissor
        // keeps the drawing inside the canvas.
        let [w, h] = info.screen_size_px;
        pass.set_viewport(0.0, 0.0, w as f32, h as f32, 0.0, 1.0);
        pass.set_pipeline(&r.pipe.pipeline);
        pass.set_bind_group(0, &v.bind, &[]);
        pass.set_vertex_buffer(0, vb.slice(..));
        pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..v.count, 0, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_entry_points_and_vertex_layout() {
        assert!(SHADER.contains("fn vs_main") && SHADER.contains("fn fs_main"));
        let mut m = Mesh::default();
        m.colored_vertex(egui::pos2(1.0, 2.0), egui::Color32::from_rgb(1, 2, 3));
        let b = vertex_bytes(&m);
        assert_eq!(b.len() as u64, VERTEX_BYTES);
        assert_eq!(&b[16..20], &[1, 2, 3, 255]);
        assert!(!available(), "no GPU in unit tests");
    }
}
