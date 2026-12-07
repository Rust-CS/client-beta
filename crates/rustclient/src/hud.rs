//! The heads-up display: flat rectangles over the view, in pixels from
//! the top left. The crosshair and the numbers are made of them.

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

/// A filled rectangle in pixels, blended over the view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HudRect {
    pub min: [f32; 2],
    pub max: [f32; 2],
    pub color: [f32; 4],
}

/// Counter-Strike's stock crosshair green and the HUD's amber.
pub const CROSSHAIR_COLOR: [f32; 4] = [0.2, 1.0, 0.2, 0.9];
pub const HUD_COLOR: [f32; 4] = [1.0, 0.63, 0.0, 0.85];

/// The four lines of the crosshair around the screen's middle, `gap`
/// pixels apart, as `cl_crosshair_size` auto draws them.
pub fn crosshair(size: [f32; 2], gap: f32) -> Vec<HudRect> {
    let [cx, cy] = [(size[0] * 0.5).floor(), (size[1] * 0.5).floor()];
    // The HUD is laid out for 640x480 and grows in whole steps.
    let scale = (size[1] / 480.0).round().max(1.0);
    let length = 6.0 * scale;
    let thick = scale;
    let gap = gap * scale;
    let line = |min: [f32; 2], max: [f32; 2]| HudRect {
        min,
        max,
        color: CROSSHAIR_COLOR,
    };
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
                rects.push(HudRect { min, max, color });
            }
        }
    }
    rects
}

/// Draws a compact, ASCII 5x7 bitmap font. Lowercase uses the same glyphs.
pub fn text(rects: &mut Vec<HudRect>, value: &str, [x, y]: [f32; 2], scale: f32, color: [f32; 4]) {
    for (column, letter) in value.chars().enumerate() {
        let glyph = match letter.to_ascii_uppercase() {
            'A' => [0x0e, 0x11, 0x11, 0x1f, 0x11, 0x11, 0x11],
            'B' => [0x1e, 0x11, 0x11, 0x1e, 0x11, 0x11, 0x1e],
            'C' => [0x0f, 0x10, 0x10, 0x10, 0x10, 0x10, 0x0f],
            'D' => [0x1e, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1e],
            'E' => [0x1f, 0x10, 0x10, 0x1e, 0x10, 0x10, 0x1f],
            'F' => [0x1f, 0x10, 0x10, 0x1e, 0x10, 0x10, 0x10],
            'G' => [0x0f, 0x10, 0x10, 0x17, 0x11, 0x11, 0x0f],
            'H' => [0x11, 0x11, 0x11, 0x1f, 0x11, 0x11, 0x11],
            'I' => [0x0e, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0e],
            'J' => [0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0c],
            'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
            'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1f],
            'M' => [0x11, 0x1b, 0x15, 0x15, 0x11, 0x11, 0x11],
            'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
            'O' => [0x0e, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0e],
            'P' => [0x1e, 0x11, 0x11, 0x1e, 0x10, 0x10, 0x10],
            'Q' => [0x0e, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0d],
            'R' => [0x1e, 0x11, 0x11, 0x1e, 0x14, 0x12, 0x11],
            'S' => [0x0f, 0x10, 0x10, 0x0e, 0x01, 0x01, 0x1e],
            'T' => [0x1f, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
            'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0e],
            'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0a, 0x04],
            'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1b, 0x11],
            'X' => [0x11, 0x11, 0x0a, 0x04, 0x0a, 0x11, 0x11],
            'Y' => [0x11, 0x11, 0x0a, 0x04, 0x04, 0x04, 0x04],
            'Z' => [0x1f, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1f],
            '0' => [0x0e, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0e],
            '1' => [0x04, 0x0c, 0x04, 0x04, 0x04, 0x04, 0x0e],
            '2' => [0x0e, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1f],
            '3' => [0x1e, 0x01, 0x01, 0x0e, 0x01, 0x01, 0x1e],
            '4' => [0x02, 0x06, 0x0a, 0x12, 0x1f, 0x02, 0x02],
            '5' => [0x1f, 0x10, 0x10, 0x1e, 0x01, 0x01, 0x1e],
            '6' => [0x0e, 0x10, 0x10, 0x1e, 0x11, 0x11, 0x0e],
            '7' => [0x1f, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
            '8' => [0x0e, 0x11, 0x11, 0x0e, 0x11, 0x11, 0x0e],
            '9' => [0x0e, 0x11, 0x11, 0x0f, 0x01, 0x01, 0x0e],
            ' ' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
            '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x0c],
            ',' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x08],
            ':' => [0x00, 0x0c, 0x0c, 0x00, 0x0c, 0x0c, 0x00],
            ';' => [0x00, 0x0c, 0x0c, 0x00, 0x0c, 0x08, 0x00],
            '-' => [0x00, 0x00, 0x00, 0x1f, 0x00, 0x00, 0x00],
            '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1f],
            '/' => [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10],
            '\\' => [0x10, 0x10, 0x08, 0x04, 0x02, 0x01, 0x01],
            '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
            '?' => [0x0e, 0x11, 0x01, 0x02, 0x04, 0x00, 0x04],
            '#' => [0x0a, 0x0a, 0x1f, 0x0a, 0x1f, 0x0a, 0x0a],
            '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
            ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
            '[' => [0x0e, 0x08, 0x08, 0x08, 0x08, 0x08, 0x0e],
            ']' => [0x0e, 0x02, 0x02, 0x02, 0x02, 0x02, 0x0e],
            '<' => [0x01, 0x02, 0x04, 0x08, 0x04, 0x02, 0x01],
            '>' => [0x10, 0x08, 0x04, 0x02, 0x04, 0x08, 0x10],
            '+' => [0x00, 0x04, 0x04, 0x1f, 0x04, 0x04, 0x00],
            '=' => [0x00, 0x00, 0x1f, 0x00, 0x1f, 0x00, 0x00],
            '*' => [0x00, 0x15, 0x0e, 0x1f, 0x0e, 0x15, 0x00],
            '"' => [0x0a, 0x0a, 0x00, 0x00, 0x00, 0x00, 0x00],
            '\'' => [0x04, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00],
            '%' => [0x19, 0x19, 0x02, 0x04, 0x08, 0x13, 0x13],
            '&' => [0x0c, 0x12, 0x14, 0x0c, 0x15, 0x12, 0x0d],
            '@' => [0x0e, 0x11, 0x17, 0x17, 0x17, 0x10, 0x0f],
            '$' => [0x04, 0x0f, 0x14, 0x0e, 0x05, 0x1e, 0x04],
            '|' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
            '~' => [0x00, 0x00, 0x09, 0x16, 0x00, 0x00, 0x00],
            _ => [0x0e, 0x11, 0x01, 0x02, 0x04, 0x00, 0x04],
        };
        for (row, bits) in glyph.into_iter().enumerate() {
            for pixel in 0..5 {
                if bits & (16 >> pixel) != 0 {
                    let px = x + (column * 6 + pixel) as f32 * scale;
                    let py = y + row as f32 * scale;
                    rects.push(HudRect {
                        min: [px, py],
                        max: [px + scale, py + scale],
                        color,
                    });
                }
            }
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct HudVertex {
    position: [f32; 2],
    color: [f32; 4],
}

const SHADER: &str = "
struct Screen { size: vec4<f32> }
@group(0) @binding(0) var<uniform> screen: Screen;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
}

@vertex
fn vs_main(@location(0) position: vec2<f32>, @location(1) color: vec4<f32>) -> Out {
    var out: Out;
    let ndc = position / screen.size.xy * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.color = color;
    return out;
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    return in.color;
}
";

pub struct HudRenderer {
    pipeline: wgpu::RenderPipeline,
    screen_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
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
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hud"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hud"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: screen_buffer.as_entire_binding(),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hud"),
            bind_group_layouts: &[Some(&layout)],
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
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4],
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
            screen_buffer,
            bind_group,
            vertices: None,
            vertex_count: 0,
        }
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
                [[x0, y0], [x1, y0], [x1, y1], [x0, y0], [x1, y1], [x0, y1]].map(|position| {
                    HudVertex {
                        position,
                        color: rect.color,
                    }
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
