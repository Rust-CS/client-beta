//! Draws sprite quads, one image texture each, in the blend and depth
//! state of their render mode.

use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use sprite::{Sprite, TextureFormat};

use crate::gamma::GammaTables;
use crate::hd_textures;
use crate::render_fx::RenderMode;
use crate::rgba_texture;
use crate::rgba_texture::apply_gamma;
use crate::sprites::SpriteDraw;

/// Index 255 of an alpha-tested sprite is a hole.
const TRANSPARENT_INDEX: u8 = 255;
/// Two triangles a quad.
const QUAD_VERTICES: u32 = 6;
/// Corners of a quad, in `SpriteDraw::corners` order, for each vertex.
const QUAD_CORNERS: [usize; QUAD_VERTICES as usize] = [0, 1, 2, 0, 2, 3];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SpriteVertex {
    position: [f32; 3],
    uv: [f32; 2],
    color: [f32; 4],
    light_uv: [f32; 2],
}

/// The `light_uv` of what is not lit by the map.
const UNLIT: [f32; 2] = [-1.0; 2];

/// Blend and depth state of each render mode, from Xash3D's
/// `R_DrawSpriteModel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Style {
    Opaque,
    /// Alpha blended, writing depth: color and texture modes.
    Blended,
    /// Alpha blended without writing depth.
    BlendedNoDepthWrite,
    /// Added to the frame through walls.
    Glow,
    Additive,
}

const STYLES: [Style; 5] = [
    Style::Opaque,
    Style::Blended,
    Style::BlendedNoDepthWrite,
    Style::Glow,
    Style::Additive,
];

impl Style {
    fn of(mode: RenderMode) -> Self {
        match mode {
            RenderMode::Normal => Style::Opaque,
            RenderMode::TransColor | RenderMode::TransTexture => Style::Blended,
            RenderMode::TransAlpha => Style::BlendedNoDepthWrite,
            RenderMode::Glow => Style::Glow,
            RenderMode::TransAdd => Style::Additive,
        }
    }
}

/// What quads must share to go in one draw call.
#[derive(PartialEq)]
struct State {
    style: Style,
    model: usize,
    image: usize,
    repeat: bool,
}

impl State {
    fn of(draw: &SpriteDraw) -> Self {
        State {
            style: Style::of(draw.mode),
            model: draw.model,
            image: draw.image,
            repeat: draw.repeat,
        }
    }
}

pub struct SpriteRenderer {
    pipelines: Vec<wgpu::RenderPipeline>,
    /// The world's: the view and the light on its surfaces.
    frame_bind_group: wgpu::BindGroup,
    vertices: wgpu::Buffer,
    capacity: usize,
    image_layout: wgpu::BindGroupLayout,
    /// Clamped, then repeating along v, as beams do along their length.
    samplers: [wgpu::Sampler; 2],
    texture_gamma: [u8; 256],
    /// Per model, per image: one for each of `samplers`.
    images: Vec<Vec<[wgpu::BindGroup; 2]>>,
}

impl SpriteRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
        frame_layout: &wgpu::BindGroupLayout,
        frame_bind_group: &wgpu::BindGroup,
        models: &[Sprite],
        capacity: usize,
        gamma: &GammaTables,
        samples: u32,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sprite"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("light.wgsl"), include_str!("sprite.wgsl")).into(),
            ),
        });

        let image_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sprite image"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sprite"),
            bind_group_layouts: &[Some(frame_layout), Some(&image_layout)],
            immediate_size: 0,
        });

        let capacity = capacity.max(1);
        let vertices = vertex_buffer(device, capacity);

        let sampler = |label, address_mode_v| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some(label),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            })
        };
        let samplers = [
            sampler("sprite", wgpu::AddressMode::ClampToEdge),
            sampler("beam", wgpu::AddressMode::Repeat),
        ];
        let pipelines = STYLES
            .iter()
            .map(|&style| {
                create_pipeline(
                    device,
                    &shader,
                    &layout,
                    color_format,
                    depth_format,
                    style,
                    samples,
                )
            })
            .collect();

        let mut renderer = SpriteRenderer {
            pipelines,
            frame_bind_group: frame_bind_group.clone(),
            vertices,
            capacity,
            image_layout,
            samplers,
            texture_gamma: gamma.texture,
            images: Vec::new(),
        };
        renderer.sync(device, queue, models, &[]);
        renderer
    }

    /// Uploads the images of the models it has not seen yet, and again
    /// those of the `replaced` ones.
    pub fn sync(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        models: &[Sprite],
        replaced: &[usize],
    ) {
        for &index in replaced {
            if index < self.images.len() {
                self.images[index] = self.upload(device, queue, &models[index]);
            }
        }
        for model in &models[self.images.len().min(models.len())..] {
            self.images.push(self.upload(device, queue, model));
        }
    }

    fn upload(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        model: &Sprite,
    ) -> Vec<[wgpu::BindGroup; 2]> {
        (0..model.images.len())
            .map(|image| {
                let mut size = [model.images[image].width, model.images[image].height];
                let pixels = match hd_textures::upscaled("sprite", size, &file_pixels(model, image))
                {
                    Some((pixels, larger)) => {
                        size = larger;
                        from_upscaled(model, pixels, &self.texture_gamma)
                    }
                    None => image_pixels(model, image, &self.texture_gamma),
                };
                let view = rgba_texture::upload(device, queue, "sprite", pixels, size, true);
                self.samplers.each_ref().map(|sampler| {
                    device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("sprite image"),
                        layout: &self.image_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(&view),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::Sampler(sampler),
                            },
                        ],
                    })
                })
            })
            .collect()
    }

    /// Uploads this frame's quads, making room for them first if needed.
    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, draws: &[SpriteDraw]) {
        if draws.len() > self.capacity {
            self.capacity = draws.len().next_power_of_two();
            self.vertices = vertex_buffer(device, self.capacity);
        }

        let vertices: Vec<SpriteVertex> = draws
            .iter()
            .flat_map(|draw| {
                QUAD_CORNERS.map(|corner| SpriteVertex {
                    position: draw.corners[corner].to_array(),
                    uv: draw.uvs[corner],
                    color: draw.colors[corner],
                    light_uv: draw.light_uvs.map_or(UNLIT, |uvs| uvs[corner]),
                })
            })
            .collect();
        if !vertices.is_empty() {
            queue.write_buffer(&self.vertices, 0, bytemuck::cast_slice(&vertices));
        }
    }

    /// Draws the `range` of `draws` in order, as uploaded by the last
    /// `prepare`. Neighbours with one texture and style go in one call.
    pub fn draw(&self, pass: &mut wgpu::RenderPass, draws: &[SpriteDraw], range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        pass.set_bind_group(0, &self.frame_bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));

        let mut first = range.start as u32 * QUAD_VERTICES;
        let mut style = None;
        for run in draws[range].chunk_by(|a, b| State::of(a) == State::of(b)) {
            let state = State::of(&run[0]);
            if style != Some(state.style) {
                pass.set_pipeline(&self.pipelines[state.style as usize]);
                style = Some(state.style);
            }
            pass.set_bind_group(
                1,
                &self.images[state.model][state.image][usize::from(state.repeat)],
                &[],
            );
            let end = first + run.len() as u32 * QUAD_VERTICES;
            pass.draw(first..end, 0..1);
            first = end;
        }
    }
}

/// One image as it gets upscaled: before any gamma, and for a gradient
/// sprite its alpha as grey, which is where its picture is.
pub fn file_pixels(model: &Sprite, image: usize) -> Vec<u8> {
    let mut pixels = image_pixels(model, image, &std::array::from_fn(|value| value as u8));
    if model.format == TextureFormat::IndexAlpha {
        for texel in pixels.as_chunks_mut::<4>().0 {
            *texel = [texel[3], texel[3], texel[3], 255];
        }
    }
    pixels
}

/// Makes the upscaled copy of `file_pixels` into what `image_pixels` gives.
fn from_upscaled(model: &Sprite, mut pixels: Vec<u8>, texture_gamma: &[u8; 256]) -> Vec<u8> {
    match model.format {
        TextureFormat::Normal | TextureFormat::Additive => {
            apply_gamma(&mut pixels, texture_gamma);
        }
        TextureFormat::IndexAlpha => {
            let [r, g, b] = model.palette[usize::from(TRANSPARENT_INDEX)];
            for texel in pixels.as_chunks_mut::<4>().0 {
                *texel = [r, g, b, texel[0]];
            }
        }
        TextureFormat::AlphaTest => {}
    }
    pixels
}

/// RGBA texels of one image, the palette read as the sprite's format asks.
fn image_pixels(model: &Sprite, image: usize, texture_gamma: &[u8; 256]) -> Vec<u8> {
    let last = model.palette[usize::from(TRANSPARENT_INDEX)];

    model.images[image]
        .pixels
        .iter()
        .flat_map(|&index| {
            let rgb = model.palette[usize::from(index)];
            match model.format {
                TextureFormat::Normal | TextureFormat::Additive => {
                    let [r, g, b] = rgb.map(|channel| texture_gamma[usize::from(channel)]);
                    [r, g, b, 255]
                }
                TextureFormat::IndexAlpha => [last[0], last[1], last[2], index],
                TextureFormat::AlphaTest if index == TRANSPARENT_INDEX => [0, 0, 0, 0],
                TextureFormat::AlphaTest => [rgb[0], rgb[1], rgb[2], 255],
            }
        })
        .collect()
}

fn create_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    color_format: wgpu::TextureFormat,
    depth_format: wgpu::TextureFormat,
    style: Style,
    samples: u32,
) -> wgpu::RenderPipeline {
    let additive = wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::SrcAlpha,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent::OVER,
    };
    let (blend, depth_write, depth_compare) = match style {
        Style::Opaque => (None, true, wgpu::CompareFunction::LessEqual),
        Style::Blended => (
            Some(wgpu::BlendState::ALPHA_BLENDING),
            true,
            wgpu::CompareFunction::LessEqual,
        ),
        Style::BlendedNoDepthWrite => (
            Some(wgpu::BlendState::ALPHA_BLENDING),
            false,
            wgpu::CompareFunction::LessEqual,
        ),
        Style::Glow => (Some(additive), false, wgpu::CompareFunction::Always),
        Style::Additive => (Some(additive), false, wgpu::CompareFunction::LessEqual),
    };

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("sprite"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<SpriteVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![
                    0 => Float32x3,
                    1 => Float32x2,
                    2 => Float32x4,
                    3 => Float32x2,
                ],
            })],
        },
        // Oriented sprites show from both sides.
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: depth_format,
            depth_write_enabled: Some(depth_write),
            depth_compare: Some(depth_compare),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: color_format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn vertex_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sprite vertices"),
        size: (capacity * QUAD_CORNERS.len() * size_of::<SpriteVertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sprite::{Frame, Image, Orientation};

    fn model(format: TextureFormat) -> Sprite {
        let mut palette = [[10, 20, 30]; 256];
        palette[255] = [200, 100, 50];
        Sprite {
            orientation: Orientation::Parallel,
            format,
            bounds: [2, 1],
            palette,
            frames: vec![Frame::Single(0)],
            images: vec![Image {
                origin: [0, 0],
                width: 2,
                height: 1,
                pixels: vec![7, 255],
            }],
        }
    }

    #[test]
    fn palettes_follow_the_texture_format() {
        let gamma = GammaTables::stock().texture;

        assert_eq!(
            image_pixels(&model(TextureFormat::AlphaTest), 0, &gamma),
            [10, 20, 30, 255, 0, 0, 0, 0]
        );
        assert_eq!(
            image_pixels(&model(TextureFormat::IndexAlpha), 0, &gamma),
            [200, 100, 50, 7, 200, 100, 50, 255]
        );
        let additive = image_pixels(&model(TextureFormat::Additive), 0, &gamma);
        assert_eq!(additive[..4], [gamma[10], gamma[20], gamma[30], 255]);
    }
}
