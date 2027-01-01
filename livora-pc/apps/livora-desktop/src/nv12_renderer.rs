//! GPU NV12 -> RGB renderer implemented as an `egui_wgpu::CallbackTrait`.
//!
//! Uploads Y (`R8Unorm`) and UV (`Rg8Unorm`) planes directly to GPU textures
//! only when a new decoded frame generation arrives, performing BT.709 color
//! conversion in a WGSL fragment shader with zero CPU color conversion.

use eframe::egui;
use eframe::egui_wgpu::{self, wgpu};
use livora_video_types::Nv12Upload;
use std::sync::Arc;

pub mod livora_video_types {
    use std::sync::Arc;

    #[derive(Clone)]
    pub struct Nv12Upload {
        pub width: u32,
        pub height: u32,
        pub y: Arc<Vec<u8>>,
        pub uv: Arc<Vec<u8>>,
        pub generation: u64,
        /// 0 = BT.709, 1 = BT.601, 2 = BT.2020
        pub matrix_mode: u32,
        /// 0 = limited (16..235 / 16..240), 1 = full (0..255)
        pub full_range: u32,
        /// 0 = 0 deg, 1 = 90 deg CW, 2 = 180 deg, 3 = 270 deg CW
        pub rotation_steps: u32,
    }

    pub fn parse_color_params(color_standard: &str, color_range: &str) -> (u32, u32) {
        let matrix_mode = match color_standard.to_ascii_lowercase().as_str() {
            "bt601" | "bt601_pal" | "bt601_ntsc" => 1,
            "bt2020" => 2,
            _ => 0, // BT.709 default
        };
        let full_range = if color_range.eq_ignore_ascii_case("full") {
            1
        } else {
            0
        };
        (matrix_mode, full_range)
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ColorUniform {
    matrix_mode: u32,
    full_range: u32,
    rotation_steps: u32,
    _pad1: u32,
}

const NV12_WGSL: &str = r#"
struct ColorParams {
    matrix_mode: u32,    // 0 = BT.709, 1 = BT.601, 2 = BT.2020
    full_range: u32,     // 0 = limited, 1 = full
    rotation_steps: u32, // 0, 1 (90 CW), 2 (180), 3 (270 CW)
    _pad1: u32,
};

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 3.0,  1.0),
    );
    var uvs = array<vec2<f32>, 3>(
        vec2<f32>(0.0, 2.0),
        vec2<f32>(0.0, 0.0),
        vec2<f32>(2.0, 0.0),
    );
    var out: VsOut;
    out.pos = vec4<f32>(positions[idx], 0.0, 1.0);
    out.uv = uvs[idx];
    return out;
}

@group(0) @binding(0) var y_tex: texture_2d<f32>;
@group(0) @binding(1) var uv_tex: texture_2d<f32>;
@group(0) @binding(2) var tex_sampler: sampler;
@group(0) @binding(3) var<uniform> color: ColorParams;

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var uv = in.uv;
    if (color.rotation_steps == 1u) {
        uv = vec2<f32>(uv.y, 1.0 - uv.x);
    } else if (color.rotation_steps == 2u) {
        uv = vec2<f32>(1.0 - uv.x, 1.0 - uv.y);
    } else if (color.rotation_steps == 3u) {
        uv = vec2<f32>(1.0 - uv.y, uv.x);
    }
    let y_raw = textureSample(y_tex, tex_sampler, uv).r;
    let uv_raw = textureSample(uv_tex, tex_sampler, uv).rg;

    var y = y_raw;
    var u = uv_raw.r - 0.5;
    var v = uv_raw.g - 0.5;

    if (color.full_range == 0u) {
        y = (y_raw - 0.0627451) * 1.16438356;
        u = u * 1.13839286;
        v = v * 1.13839286;
    }

    var r: f32;
    var g: f32;
    var b: f32;
    if (color.matrix_mode == 1u) {
        // BT.601
        r = y + 1.40200 * v;
        g = y - 0.344136 * u - 0.714136 * v;
        b = y + 1.77200 * u;
    } else if (color.matrix_mode == 2u) {
        // BT.2020 (non-constant luminance)
        r = y + 1.47460 * v;
        g = y - 0.164553 * u - 0.571353 * v;
        b = y + 1.88140 * u;
    } else {
        // BT.709
        r = y + 1.57480 * v;
        g = y - 0.187324 * u - 0.468124 * v;
        b = y + 1.85560 * u;
    }

    return vec4<f32>(clamp(vec3<f32>(r, g, b), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
"#;

pub struct Nv12GpuState {
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    color_buf: wgpu::Buffer,
    bind_group: Option<wgpu::BindGroup>,
    y_tex: Option<wgpu::Texture>,
    uv_tex: Option<wgpu::Texture>,
    tex_width: u32,
    tex_height: u32,
    last_generation: u64,
    last_color: (u32, u32, u32),
}

impl Nv12GpuState {
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("livora_nv12_shader"),
            source: wgpu::ShaderSource::Wgsl(NV12_WGSL.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("livora_nv12_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        multisampled: false,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        multisampled: false,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("livora_nv12_pl"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("livora_nv12_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: "vs_main",
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: "fs_main",
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("livora_nv12_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        let color_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("livora_color_uniform"),
            size: std::mem::size_of::<ColorUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            pipeline,
            bind_group_layout,
            sampler,
            color_buf,
            bind_group: None,
            y_tex: None,
            uv_tex: None,
            tex_width: 0,
            tex_height: 0,
            last_generation: 0,
            last_color: (u32::MAX, u32::MAX, u32::MAX),
        }
    }

    fn ensure_textures(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        if self.tex_width == width && self.tex_height == height && self.bind_group.is_some() {
            return;
        }
        let y_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("livora_y_tex"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });

        let uv_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("livora_uv_tex"),
            size: wgpu::Extent3d {
                width: width / 2,
                height: height / 2,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rg8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });

        let y_view = y_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let uv_view = uv_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("livora_nv12_bg"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&y_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&uv_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.color_buf.as_entire_binding(),
                },
            ],
        });

        self.y_tex = Some(y_tex);
        self.uv_tex = Some(uv_tex);
        self.bind_group = Some(bind_group);
        self.tex_width = width;
        self.tex_height = height;
    }

    pub fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, frame: &Nv12Upload) {
        if frame.width == 0 || frame.height == 0 {
            return;
        }
        // Always update color/rotation uniform even on a paused or static frame
        // so pressing R rotates the preview immediately.
        let next_color = (frame.matrix_mode, frame.full_range, frame.rotation_steps);
        if next_color != self.last_color {
            let uniform = ColorUniform {
                matrix_mode: frame.matrix_mode,
                full_range: frame.full_range,
                rotation_steps: frame.rotation_steps,
                _pad1: 0,
            };
            queue.write_buffer(&self.color_buf, 0, bytemuck::bytes_of(&uniform));
            self.last_color = next_color;
        }
        if frame.generation == self.last_generation {
            return;
        }
        let expected_y = (frame.width as usize) * (frame.height as usize);
        let expected_uv = expected_y / 2;
        if frame.y.len() < expected_y || frame.uv.len() < expected_uv {
            return;
        }

        self.ensure_textures(device, frame.width, frame.height);

        if let (Some(y_tex), Some(uv_tex)) = (&self.y_tex, &self.uv_tex) {
            queue.write_texture(
                wgpu::ImageCopyTexture {
                    texture: y_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &frame.y[..expected_y],
                wgpu::ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(frame.width),
                    rows_per_image: Some(frame.height),
                },
                wgpu::Extent3d {
                    width: frame.width,
                    height: frame.height,
                    depth_or_array_layers: 1,
                },
            );

            queue.write_texture(
                wgpu::ImageCopyTexture {
                    texture: uv_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &frame.uv[..expected_uv],
                wgpu::ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(frame.width), // width/2 pixels * 2 bytes (RG8) = width
                    rows_per_image: Some(frame.height / 2),
                },
                wgpu::Extent3d {
                    width: frame.width / 2,
                    height: frame.height / 2,
                    depth_or_array_layers: 1,
                },
            );
            self.last_generation = frame.generation;
        }
    }
}

pub struct Nv12PaintCallback {
    pub upload: Option<Nv12Upload>,
}

impl egui_wgpu::CallbackTrait for Nv12PaintCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen_descriptor: &egui_wgpu::ScreenDescriptor,
        _egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(frame) = &self.upload {
            if let Some(state) = callback_resources.get_mut::<Nv12GpuState>() {
                state.upload(device, queue, frame);
            }
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &egui_wgpu::CallbackResources,
    ) {
        if let Some(state) = callback_resources.get::<Nv12GpuState>() {
            if let Some(bg) = &state.bind_group {
                render_pass.set_pipeline(&state.pipeline);
                render_pass.set_bind_group(0, bg, &[]);
                render_pass.draw(0..3, 0..1);
            }
        }
    }
}

pub fn make_paint_callback(rect: egui::Rect, upload: Option<Nv12Upload>) -> egui::PaintCallback {
    egui_wgpu::Callback::new_paint_callback(rect, Nv12PaintCallback { upload })
}

pub fn init_gpu_state(cc: &eframe::CreationContext<'_>) {
    if let Some(render_state) = &cc.wgpu_render_state {
        let gpu_state = Nv12GpuState::new(&render_state.device, render_state.target_format);
        render_state.renderer.write().callback_resources.insert(gpu_state);
    }
}

pub fn arc_upload(
    width: u32,
    height: u32,
    y: Vec<u8>,
    uv: Vec<u8>,
    generation: u64,
    matrix_mode: u32,
    full_range: u32,
    rotation_steps: u32,
) -> Nv12Upload {
    Nv12Upload {
        width,
        height,
        y: Arc::new(y),
        uv: Arc::new(uv),
        generation,
        matrix_mode,
        full_range,
        rotation_steps,
    }
}
