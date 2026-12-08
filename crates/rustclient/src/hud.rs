//! The heads-up display: flat rectangles over the view, in pixels from
//! the top left. The crosshair and the numbers are made of them.

use std::sync::OnceLock;

use ab_glyph::{Font, FontArc, PxScale, ScaleFont, point};
use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

/// A filled rectangle in pixels, blended over the view.
/// When `uv` is set, the rect samples the HUD sprite atlas (classic
/// `sprites/hud.txt` chrome); otherwise it is a solid colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HudRect {
    pub min: [f32; 2],
    pub max: [f32; 2],
    pub color: [f32; 4],
    /// Atlas UV `[u0, v0, u1, v1]`, or `None` for a solid fill.
    pub uv: Option<[f32; 4]>,
    /// Sample the spectator overview texture instead of the HUD atlas.
    pub overview: bool,
}

impl HudRect {
    pub fn solid(min: [f32; 2], max: [f32; 2], color: [f32; 4]) -> Self {
        Self {
            min,
            max,
            color,
            uv: None,
            overview: false,
        }
    }

    pub fn overview_image(min: [f32; 2], max: [f32; 2], uv: [f32; 4], color: [f32; 4]) -> Self {
        Self {
            min,
            max,
            color,
            uv: Some(uv),
            overview: true,
        }
    }
}

/// Stock HUD amber (`255 160 0`) with classic `MIN_ALPHA` (~100/255) feel.
pub const HUD_COLOR: [f32; 4] = [1.0, 160.0 / 255.0, 0.0, 100.0 / 255.0];
/// Full-bright HUD amber for tints that already bake alpha.
pub const HUD_COLOR_FULL: [f32; 4] = [1.0, 160.0 / 255.0, 0.0, 1.0];

/// The four lines of the crosshair around the screen's middle, `gap`
/// pixels apart, as `cl_crosshair_size` auto draws them.
pub fn crosshair(size: [f32; 2], gap: f32, (factor, color): (f32, [f32; 4])) -> Vec<HudRect> {
    let [cx, cy] = [(size[0] * 0.5).floor(), (size[1] * 0.5).floor()];
    // The HUD is laid out for 640x480 and grows in whole steps.
    let scale = (size[1] / 480.0).round().max(1.0);
    let length = (6.0 * scale * factor).round();
    let thick = scale;
    let gap = (gap * scale * factor).round();
    let line = |min: [f32; 2], max: [f32; 2]| HudRect::solid(min, max, color);
    vec![
        line([cx - gap - length, cy], [cx - gap, cy + thick]),
        line(
            [cx + thick + gap, cy],
            [cx + thick + gap + length, cy + thick],
        ),
        line([cx, cy - gap - length], [cx + thick, cy - gap]),
        line(
            [cx, cy + thick + gap],
            [cx + thick, cy + thick + gap + length],
        ),
    ]
}

/// The segments of each digit, a..g clockwise from the top, then the
/// middle.
const DIGITS: [u8; 10] = [
    0b011_1111, 0b000_0110, 0b101_1011, 0b100_1111, 0b110_0110, 0b110_1101, 0b111_1101, 0b000_0111,
    0b111_1111, 0b110_1111,
];

/// `value` in seven-segment digits `height` pixels tall, its right edge
/// at `right` and its top at `top`.
pub fn number(value: u32, right: f32, top: f32, height: f32, color: [f32; 4]) -> Vec<HudRect> {
    let width = height * 0.55;
    let thick = (height * 0.12).max(2.0);
    let advance = width + thick * 1.5;
    let text = value.to_string();
    let mut rects = Vec::new();
    for (index, digit) in text.bytes().rev().enumerate() {
        let segments = DIGITS[usize::from(digit - b'0')];
        let x = right - (index as f32 + 1.0) * advance;
        let half = height * 0.5;
        let bars = [
            ([x, top], [x + width, top + thick]),
            ([x + width - thick, top], [x + width, top + half]),
            ([x + width - thick, top + half], [x + width, top + height]),
            ([x, top + height - thick], [x + width, top + height]),
            ([x, top + half], [x + thick, top + height]),
            ([x, top], [x + thick, top + half]),
            (
                [x, top + half - thick * 0.5],
                [x + width, top + half + thick * 0.5],
            ),
        ];
        for (bit, (min, max)) in bars.into_iter().enumerate() {
            if segments & (1 << bit) != 0 {
                rects.push(HudRect::solid(min, max, color));
            }
        }
    }
    rects
}

fn hud_font() -> Option<&'static FontArc> {
    static FONT: OnceLock<Option<FontArc>> = OnceLock::new();
    FONT.get_or_init(|| {
        const CANDIDATES: &[&str] = &[
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/dejavu/DejaVuSans.ttf",
        ];
        for path in CANDIDATES {
            if let Ok(bytes) = std::fs::read(path)
                && let Ok(font) = FontArc::try_from_vec(bytes)
            {
                return Some(font);
            }
        }
        // Fontconfig lookup used by the menu stack.
        let output = std::process::Command::new("fc-match")
            .args(["-f", "%{file}", "DejaVu Sans:weight=regular"])
            .output()
            .ok()?;
        let path = std::str::from_utf8(&output.stdout).ok()?.trim();
        (!path.is_empty())
            .then(|| std::fs::read(path).ok())
            .flatten()
            .and_then(|bytes| FontArc::try_from_vec(bytes).ok())
    })
    .as_ref()
}

/// Draws crisp antialiased text (including Cyrillic) via DejaVu Sans.
/// `scale` is the HUD pixel scale (≈ height/420); glyph size tracks it.
pub fn text(rects: &mut Vec<HudRect>, value: &str, [x, y]: [f32; 2], scale: f32, color: [f32; 4]) {
    let Some(font) = hud_font() else {
        return;
    };
    let px = (scale * 11.0).round().max(10.0);
    let scaled = font.as_scaled(PxScale::from(px));
    let baseline = (y + scaled.ascent()).round();
    let mut pen = x.round();
    let mut previous = None;
    for ch in value.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(previous) = previous {
            pen += scaled.kern(previous, id);
        }
        previous = Some(id);
        let advance = scaled.h_advance(id);
        if let Some(outline) =
            font.outline_glyph(id.with_scale_and_position(PxScale::from(px), point(0.0, 0.0)))
        {
            let bounds = outline.px_bounds();
            let origin_x = (pen + bounds.min.x).round();
            let origin_y = (baseline + bounds.min.y).round();
            outline.draw(|gx, gy, coverage| {
                let alpha = {
                    let c = coverage.clamp(0.0, 1.0);
                    (c.powf(0.7) * (0.25 + 0.75 * c)).clamp(0.0, 1.0)
                };
                if alpha < 0.08 {
                    return;
                }
                let mut pixel = color;
                pixel[3] *= alpha;
                let px = origin_x + gx as f32;
                let py = origin_y + gy as f32;
                rects.push(HudRect::solid([px, py], [px + 1.0, py + 1.0], pixel));
            });
        }
        pen += advance;
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct HudVertex {
    position: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
    /// 0 = solid colour, 1 = sample the HUD sprite atlas.
    textured: f32,
}

const SHADER: &str = "
struct Screen { size: vec4<f32> }
@group(0) @binding(0) var<uniform> screen: Screen;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var atlas_sampler: sampler;
@group(0) @binding(3) var overview: texture_2d<f32>;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) textured: f32,
}

@vertex
fn vs_main(
    @location(0) position: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) textured: f32,
) -> Out {
    var out: Out;
    let ndc = position / screen.size.xy * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = uv;
    out.color = color;
    out.textured = textured;
    return out;
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    if (in.textured > 1.5) {
        let texel = textureSample(overview, atlas_sampler, in.uv);
        return vec4<f32>(in.color.rgb * texel.rgb, in.color.a * texel.a);
    }
    if (in.textured > 0.5) {
        let texel = textureSample(atlas, atlas_sampler, in.uv);
        return vec4<f32>(in.color.rgb * texel.rgb, in.color.a * texel.a);
    }
    return in.color;
}
";

pub struct HudRenderer {
    pipeline: wgpu::RenderPipeline,
    bind_layout: wgpu::BindGroupLayout,
    screen_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    atlas_texture: wgpu::Texture,
    atlas_size: [u32; 2],
    overview_texture: wgpu::Texture,
    overview_size: [u32; 2],
    overview_gen: u64,
    atlas_sampler: wgpu::Sampler,
    vertices: Option<wgpu::Buffer>,
    vertex_count: u32,
}

impl HudRenderer {
    pub fn new(
        device: &wgpu::Device,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("hud"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let screen_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hud screen"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let stub = |label| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let atlas_texture = stub("hud atlas");
        let overview_texture = stub("hud overview");
        let atlas_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("hud atlas"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hud"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                tex_entry(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                tex_entry(3),
            ],
        });
        let bind_group = make_hud_bind_group(
            device,
            &bind_layout,
            &screen_buffer,
            &atlas_texture,
            &overview_texture,
            &atlas_sampler,
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hud"),
            bind_group_layouts: &[Some(&bind_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("hud"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<HudVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x2,
                        1 => Float32x2,
                        2 => Float32x4,
                        3 => Float32
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_format,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        HudRenderer {
            pipeline,
            bind_layout,
            screen_buffer,
            bind_group,
            atlas_texture,
            atlas_size: [1, 1],
            overview_texture,
            overview_size: [1, 1],
            overview_gen: 0,
            atlas_sampler,
            vertices: None,
            vertex_count: 0,
        }
    }

    /// Uploads the packed `sprites/hud.txt` atlas used by textured HUD rects.
    pub fn set_atlas(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rgba: &[u8],
        size: [u32; 2],
    ) {
        if !upload_rgba(
            device,
            queue,
            &mut self.atlas_texture,
            &mut self.atlas_size,
            "hud atlas",
            rgba,
            size,
        ) {
            return;
        }
        self.rebuild_bind_group(device);
    }

    /// Uploads the spectator overview BMP layer when `revision` changes.
    pub fn set_overview(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rgba: &[u8],
        size: [u32; 2],
        revision: u64,
    ) {
        if self.overview_gen == revision && self.overview_size == size {
            return;
        }
        if !upload_rgba(
            device,
            queue,
            &mut self.overview_texture,
            &mut self.overview_size,
            "hud overview",
            rgba,
            size,
        ) {
            return;
        }
        self.overview_gen = revision;
        self.rebuild_bind_group(device);
    }

    fn rebuild_bind_group(&mut self, device: &wgpu::Device) {
        self.bind_group = make_hud_bind_group(
            device,
            &self.bind_layout,
            &self.screen_buffer,
            &self.atlas_texture,
            &self.overview_texture,
            &self.atlas_sampler,
        );
    }

    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: [f32; 2],
        rects: &[HudRect],
    ) {
        queue.write_buffer(
            &self.screen_buffer,
            0,
            bytemuck::cast_slice(&[size[0], size[1], 0.0, 0.0]),
        );
        let vertices: Vec<HudVertex> = rects
            .iter()
            .flat_map(|rect| {
                let [x0, y0] = rect.min;
                let [x1, y1] = rect.max;
                let (uvs, textured) = match rect.uv {
                    Some([u0, v0, u1, v1]) => {
                        let flag = if rect.overview { 2.0 } else { 1.0 };
                        (
                            [[u0, v0], [u1, v0], [u1, v1], [u0, v0], [u1, v1], [u0, v1]],
                            flag,
                        )
                    }
                    None => ([[0.0; 2]; 6], 0.0),
                };
                [[x0, y0], [x1, y0], [x1, y1], [x0, y0], [x1, y1], [x0, y1]]
                    .into_iter()
                    .zip(uvs)
                    .map(move |(position, uv)| HudVertex {
                        position,
                        uv,
                        color: rect.color,
                        textured,
                    })
            })
            .collect();
        self.vertex_count = vertices.len() as u32;
        self.vertices = (!vertices.is_empty()).then(|| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("hud"),
                contents: bytemuck::cast_slice(&vertices),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass) {
        let Some(vertices) = &self.vertices else {
            return;
        };
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, vertices.slice(..));
        pass.draw(0..self.vertex_count, 0..1);
    }
}

fn make_hud_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    screen: &wgpu::Buffer,
    atlas: &wgpu::Texture,
    overview: &wgpu::Texture,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    let atlas_view = atlas.create_view(&Default::default());
    let overview_view = overview.create_view(&Default::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("hud"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: screen.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&atlas_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(&overview_view),
            },
        ],
    })
}

fn upload_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &mut wgpu::Texture,
    stored: &mut [u32; 2],
    label: &str,
    rgba: &[u8],
    size: [u32; 2],
) -> bool {
    if size[0] == 0 || size[1] == 0 || rgba.len() < (size[0] * size[1] * 4) as usize {
        return false;
    }
    if *stored != size {
        *texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        *stored = size;
    }
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size[0] * 4),
            rows_per_image: Some(size[1]),
        },
        wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_light_their_segments() {
        // 8 lights all seven, 1 two.
        assert_eq!(number(8, 100.0, 0.0, 20.0, HUD_COLOR).len(), 7);
        assert_eq!(number(1, 100.0, 0.0, 20.0, HUD_COLOR).len(), 2);
        assert_eq!(number(18, 100.0, 0.0, 20.0, HUD_COLOR).len(), 9);
    }
}
