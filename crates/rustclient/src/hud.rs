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
    /// Sample the player avatar atlas instead of the HUD atlas.
    pub avatar: bool,
    /// Add the colour to the view, as `SPR_DrawAdditive` does.
    pub additive: bool,
    /// Clip to the circle inside the rectangle; with `overview`, the corner
    /// texture coordinates, clockwise from the top left, so the map turns.
    pub disc: Option<[[f32; 2]; 4]>,
}

impl HudRect {
    /// A filled circle.
    pub fn circle([x, y]: [f32; 2], radius: f32, color: [f32; 4]) -> Self {
        let mut rect = Self::solid([x - radius, y - radius], [x + radius, y + radius], color);
        rect.disc = Some([[0.0; 2]; 4]);
        rect
    }

    pub fn solid(min: [f32; 2], max: [f32; 2], color: [f32; 4]) -> Self {
        Self {
            min,
            max,
            color,
            uv: None,
            overview: false,
            avatar: false,
            additive: false,
            disc: None,
        }
    }

    pub fn overview_image(min: [f32; 2], max: [f32; 2], uv: [f32; 4], color: [f32; 4]) -> Self {
        Self {
            min,
            max,
            color,
            uv: Some(uv),
            overview: true,
            avatar: false,
            additive: false,
            disc: None,
        }
    }

    pub fn avatar_image(min: [f32; 2], max: [f32; 2], uv: [f32; 4], color: [f32; 4]) -> Self {
        Self {
            min,
            max,
            color,
            uv: Some(uv),
            overview: false,
            avatar: true,
            additive: false,
            disc: None,
        }
    }
}

/// Stock HUD amber (`255 160 0`) with classic `MIN_ALPHA` (~100/255) feel.
#[cfg(test)]
const HUD_COLOR: [f32; 4] = [1.0, 160.0 / 255.0, 0.0, 100.0 / 255.0];

#[derive(Clone, Copy, PartialEq)]
pub struct CrosshairStyle {
    pub scale: f32,
    pub length: f32,
    pub gap: f32,
    pub thickness: f32,
    pub color: [f32; 4],
    pub shadow: bool,
    pub outline: f32,
    pub t_shape: bool,
    pub dot: bool,
    pub arms: bool,
}

pub fn crosshair(size: [f32; 2], weapon_gap: f32, style: CrosshairStyle) -> Vec<HudRect> {
    let length = (style.length * style.scale).floor().max(1.0);
    let min_gap = (style.gap.min(0.0) * style.scale).floor();
    let gap = ((style.gap + (weapon_gap - 6.0)) * style.scale)
        .floor()
        .max(min_gap);
    let thickness = style.thickness.round().max(1.0);
    let [x, y] = size.map(|axis| (axis * 0.5).floor() - (thickness * 0.5).floor());
    let mut shapes = Vec::with_capacity(5);
    if style.arms {
        shapes.push(([x - gap - length, y], [x - gap, y + thickness]));
        shapes.push((
            [x + gap + thickness, y],
            [x + gap + thickness + length, y + thickness],
        ));
        if !style.t_shape {
            shapes.push(([x, y - gap - length], [x + thickness, y - gap]));
        }
        shapes.push((
            [x, y + gap + thickness],
            [x + thickness, y + gap + thickness + length],
        ));
    }
    if style.dot {
        shapes.push(([x, y], [x + thickness, y + thickness]));
    }

    let mut rects = Vec::with_capacity(shapes.len() * if style.shadow { 2 } else { 1 });
    if style.shadow {
        rects.extend(shapes.iter().map(|&(min, max)| {
            HudRect::solid(
                min.map(|v| v + 1.0),
                max.map(|v| v + 1.0),
                [0.0, 0.0, 0.0, style.color[3]],
            )
        }));
    }
    let outline = style.outline.round();
    if outline > 0.0 {
        let color = [0.0, 0.0, 0.0, style.color[3]];
        for &([left, top], [right, bottom]) in &shapes {
            rects.extend([
                HudRect::solid(
                    [left - outline, top - outline],
                    [right + outline, top],
                    color,
                ),
                HudRect::solid(
                    [left - outline, bottom],
                    [right + outline, bottom + outline],
                    color,
                ),
                HudRect::solid([left - outline, top], [left, bottom], color),
                HudRect::solid([right, top], [right + outline, bottom], color),
            ]);
        }
    }
    rects.extend(
        shapes
            .into_iter()
            .map(|(min, max)| HudRect::solid(min, max, style.color)),
    );
    rects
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
        #[cfg(windows)]
        {
            let windir = std::env::var_os("WINDIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
            let fonts = windir.join("Fonts");
            for file in ["tahoma.ttf", "verdana.ttf", "segoeui.ttf", "arial.ttf"] {
                if let Ok(bytes) = std::fs::read(fonts.join(file))
                    && let Ok(font) = FontArc::try_from_vec(bytes)
                {
                    return Some(font);
                }
            }
            return None;
        }
        #[cfg(not(windows))]
        {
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
        }
    })
    .as_ref()
}

/// Bold sans-serif font matching NextClient / CS 1.6 `EngineFont` (Verdana Bold).
fn chat_font() -> Option<&'static FontArc> {
    static FONT: OnceLock<Option<FontArc>> = OnceLock::new();
    FONT.get_or_init(|| {
        #[cfg(windows)]
        {
            let windir = std::env::var_os("WINDIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
            let fonts = windir.join("Fonts");
            for file in [
                "verdanab.ttf",
                "tahomabd.ttf",
                "segoeuib.ttf",
                "arialbd.ttf",
            ] {
                if let Ok(bytes) = std::fs::read(fonts.join(file))
                    && let Ok(font) = FontArc::try_from_vec(bytes)
                {
                    return Some(font);
                }
            }
            return hud_font().cloned();
        }
        #[cfg(not(windows))]
        {
            if let Ok(output) = std::process::Command::new("fc-match")
                .args(["-f", "%{file}", "Verdana:weight=bold"])
                .output()
                && let Ok(path) = std::str::from_utf8(&output.stdout)
            {
                let path = path.trim();
                if !path.is_empty()
                    && let Ok(bytes) = std::fs::read(path)
                    && let Ok(font) = FontArc::try_from_vec(bytes)
                {
                    return Some(font);
                }
            }
            const CANDIDATES: &[&str] = &[
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
                "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
                "/usr/share/fonts/dejavu/DejaVuSans-Bold.ttf",
            ];
            for path in CANDIDATES {
                if let Ok(bytes) = std::fs::read(path)
                    && let Ok(font) = FontArc::try_from_vec(bytes)
                {
                    return Some(font);
                }
            }
            hud_font().cloned()
        }
    })
    .as_ref()
}

/// Pixel height of `EngineFont` in `TrackerScheme.res` for the given screen height.
pub fn chat_font_height(screen_height: f32) -> f32 {
    // Measured against stock CS 1.6 at 1080p (~23px chat line pitch); scales smoothly.
    (screen_height / 48.0).round().max(12.0)
}

/// Font height for server menus and `HudText`/DHUD messages, which stock CS 1.6
/// draws larger than chat (~26px at windowed FHD).
pub fn message_font_height(screen_height: f32) -> f32 {
    (screen_height / 39.0).round().max(13.0)
}

/// Draws NextClient / CS 1.6 `EngineFont` chat text with a 1px drop shadow.
/// Returns the horizontal advance in pixels so multi-color segments can chain.
pub fn chat_text(
    rects: &mut Vec<HudRect>,
    value: &str,
    [x, y]: [f32; 2],
    px: f32,
    color: [f32; 4],
) -> f32 {
    let Some(font) = chat_font() else {
        return 0.0;
    };
    let scaled = font.as_scaled(PxScale::from(px));
    let baseline = (y + scaled.ascent()).round();
    let start_x = x.round();
    let mut pen = start_x;
    let mut previous = None;
    let shadow = [0.0, 0.0, 0.0, color[3] * 0.85];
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
                let c = coverage.clamp(0.0, 1.0);
                let alpha = c.powf(0.5).clamp(0.0, 1.0);
                if alpha < 0.08 {
                    return;
                }
                let px_x = origin_x + gx as f32;
                let px_y = origin_y + gy as f32;
                let mut sh = shadow;
                sh[3] *= alpha;
                rects.push(HudRect::solid(
                    [px_x + 1.0, px_y + 1.0],
                    [px_x + 2.0, px_y + 2.0],
                    sh,
                ));
                let mut pixel = color;
                pixel[3] *= alpha;
                rects.push(HudRect::solid(
                    [px_x, px_y],
                    [px_x + 1.0, px_y + 1.0],
                    pixel,
                ));
            });
        }
        pen += advance;
    }
    pen - start_x
}

/// Width in pixels of `value` as `chat_text` draws it at `px`.
pub fn chat_text_width(value: &str, px: f32) -> f32 {
    let Some(font) = chat_font() else {
        return 0.0;
    };
    let scaled = font.as_scaled(PxScale::from(px));
    let mut width = 0.0;
    let mut previous = None;
    for ch in value.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(prev) = previous {
            width += scaled.kern(prev, id);
        }
        previous = Some(id);
        width += scaled.h_advance(id);
    }
    width
}

/// Width in pixels of `value` as `text` draws it at `scale`.
pub fn text_width(value: &str, scale: f32) -> f32 {
    let Some(font) = hud_font() else {
        return 0.0;
    };
    let scaled = font.as_scaled(PxScale::from((scale * 11.0).round().max(10.0)));
    value
        .chars()
        .map(|ch| scaled.h_advance(scaled.glyph_id(ch)))
        .sum()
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
    additive: f32,
    /// From the middle of a disc, one at its rim; zero outside discs.
    local: [f32; 2],
}

const SHADER: &str = "
struct Screen { size: vec4<f32> }
@group(0) @binding(0) var<uniform> screen: Screen;
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var atlas_sampler: sampler;
@group(0) @binding(3) var overview: texture_2d<f32>;
@group(0) @binding(4) var avatars: texture_2d<f32>;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) textured: f32,
    @location(3) additive: f32,
    @location(4) local: vec2<f32>,
}

@vertex
fn vs_main(
    @location(0) position: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) textured: f32,
    @location(4) additive: f32,
    @location(5) local: vec2<f32>,
) -> Out {
    var out: Out;
    let ndc = position / screen.size.xy * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = uv;
    out.color = color;
    out.textured = textured;
    out.additive = additive;
    out.local = local;
    return out;
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    var color = in.color;
    if (in.textured > 2.5) {
        color *= textureSample(avatars, atlas_sampler, in.uv);
    } else if (in.textured > 1.5) {
        color *= textureSample(overview, atlas_sampler, in.uv);
    } else if (in.textured > 0.5) {
        color *= textureSample(atlas, atlas_sampler, in.uv);
    }
    // A soft pixel at the rim of a disc; nothing past the map's edges.
    let distance = length(in.local);
    color.a *= 1.0 - smoothstep(1.0 - fwidth(distance), 1.0, distance);
    if (in.textured > 1.5 && in.textured < 2.5 && any(in.uv != clamp(in.uv, vec2<f32>(0.0), vec2<f32>(1.0)))) {
        color.a = 0.0;
    }
    // Premultiplied: zero alpha leaves the view in place and adds to it.
    return vec4<f32>(color.rgb * color.a, color.a * (1.0 - in.additive));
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
    avatar_texture: wgpu::Texture,
    avatar_size: [u32; 2],
    avatar_gen: u64,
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
        let avatar_texture = stub("hud avatars");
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
                tex_entry(4),
            ],
        });
        let bind_group = make_hud_bind_group(
            device,
            &bind_layout,
            &screen_buffer,
            &atlas_texture,
            &overview_texture,
            &avatar_texture,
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
                        3 => Float32,
                        4 => Float32,
                        5 => Float32x2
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
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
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
            avatar_texture,
            avatar_size: [1, 1],
            avatar_gen: 0,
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

    /// Uploads the packed player avatar atlas when `revision` changes.
    pub fn set_avatars(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rgba: &[u8],
        size: [u32; 2],
        revision: u64,
    ) {
        if self.avatar_gen == revision && self.avatar_size == size {
            return;
        }
        if !upload_rgba(
            device,
            queue,
            &mut self.avatar_texture,
            &mut self.avatar_size,
            "hud avatars",
            rgba,
            size,
        ) {
            return;
        }
        self.avatar_gen = revision;
        self.rebuild_bind_group(device);
    }

    fn rebuild_bind_group(&mut self, device: &wgpu::Device) {
        self.bind_group = make_hud_bind_group(
            device,
            &self.bind_layout,
            &self.screen_buffer,
            &self.atlas_texture,
            &self.overview_texture,
            &self.avatar_texture,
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
                        let flag = if rect.avatar {
                            3.0
                        } else if rect.overview {
                            2.0
                        } else {
                            1.0
                        };
                        (
                            [[u0, v0], [u1, v0], [u1, v1], [u0, v0], [u1, v1], [u0, v1]],
                            flag,
                        )
                    }
                    None => ([[0.0; 2]; 6], 0.0),
                };
                let (uvs, locals) = match rect.disc {
                    Some(corners) => {
                        let uvs = if rect.overview {
                            [0, 1, 2, 0, 2, 3].map(|i: usize| corners[i])
                        } else {
                            uvs
                        };
                        let rim = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
                        (uvs, [0, 1, 2, 0, 2, 3].map(|i: usize| rim[i]))
                    }
                    None => (uvs, [[0.0; 2]; 6]),
                };
                [[x0, y0], [x1, y0], [x1, y1], [x0, y0], [x1, y1], [x0, y1]]
                    .into_iter()
                    .zip(uvs)
                    .zip(locals)
                    .map(move |((position, uv), local)| HudVertex {
                        local,
                        position,
                        uv,
                        color: rect.color,
                        textured,
                        additive: f32::from(u8::from(rect.additive)),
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
    avatars: &wgpu::Texture,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    let atlas_view = atlas.create_view(&Default::default());
    let overview_view = overview.create_view(&Default::default());
    let avatars_view = avatars.create_view(&Default::default());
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
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(&avatars_view),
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
    fn detailed_crosshair_draws_t_shape_with_dot_and_shadow() {
        let mut style = crate::settings::Settings::default().crosshair_style(1024.0);
        style.thickness = 3.0;
        style.length = 12.0;
        style.t_shape = true;
        style.dot = true;
        style.shadow = true;
        let rects = crosshair([100.0, 100.0], 6.0, style);
        assert_eq!(rects.len(), 8);
        assert!(rects[..4].iter().all(|rect| rect.color[..3] == [0.0; 3]));
        assert!(rects[4..].iter().all(|rect| rect.min[1] >= 49.0));
        assert_eq!(rects[4].max[0] - rects[4].min[0], 12.0);
        assert_eq!(rects[7].min, [49.0, 49.0]);
        assert_eq!(rects[7].max, [52.0, 52.0]);

        style.arms = false;
        style.shadow = false;
        assert_eq!(
            crosshair([100.0, 100.0], 6.0, style).as_slice(),
            &rects[7..]
        );
    }

    #[test]
    fn crosshair_outline_keeps_the_fill_clear_and_negative_gap_moves_arms_inward() {
        let mut style = crate::settings::Settings::default().crosshair_style(1024.0);
        style.outline = 2.0;
        style.gap = -2.0;
        let rects = crosshair([100.0, 100.0], 6.0, style);
        assert_eq!(rects.len(), 20);
        assert_eq!(rects[16].max[0], 52.0);
        assert_eq!(rects[16].color, style.color);
        for strip in &rects[..4] {
            let arm = rects[16];
            assert!(
                strip.max[0] <= arm.min[0]
                    || strip.min[0] >= arm.max[0]
                    || strip.max[1] <= arm.min[1]
                    || strip.min[1] >= arm.max[1]
            );
        }
    }

    #[test]
    fn numbers_light_their_segments() {
        // 8 lights all seven, 1 two.
        assert_eq!(number(8, 100.0, 0.0, 20.0, HUD_COLOR).len(), 7);
        assert_eq!(number(1, 100.0, 0.0, 20.0, HUD_COLOR).len(), 2);
        assert_eq!(number(18, 100.0, 0.0, 20.0, HUD_COLOR).len(), 9);
    }
}
