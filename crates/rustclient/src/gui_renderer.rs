use std::{collections::HashMap, path::PathBuf, sync::Arc};

use ab_glyph::{Font, FontArc, PxScale, ScaleFont, point};
use bytemuck::{Pod, Zeroable};
use gui::{
    layout::{Align, Rect},
    scheme::Color,
};
use wgpu::util::DeviceExt;

use crate::tga::Tga;

pub(crate) const ATLAS_SIZE: u32 = 2048;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Face {
    pub path: PathBuf,
    pub pixels: u16,
    pub antialias: bool,
}

pub enum Paint {
    Rect(Rect, Color),
    Image(Rect, String, Arc<Tga>),
    Text(
        Rect,
        String,
        Face,
        Color,
        Align,
        Option<Edit>,
        Option<usize>,
    ),
}

pub struct Edit {
    pub cursor: usize,
    pub selection: std::ops::Range<usize>,
    pub caret: bool,
    pub selection_color: Color,
}

pub struct Draw {
    pub clip: Rect,
    pub paint: Paint,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    position: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
}

#[derive(Clone, Copy)]
struct Glyph {
    uv: Option<Rect>,
    offset: [f32; 2],
}

struct Atlas {
    texture: wgpu::Texture,
    cursor: [u32; 2],
    row: u32,
}

impl Atlas {
    fn insert(
        &mut self,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Option<Rect> {
        if width >= ATLAS_SIZE || height >= ATLAS_SIZE || width == 0 || height == 0 {
            return None;
        }
        if self.cursor[0] + width >= ATLAS_SIZE {
            self.cursor = [0, self.cursor[1] + self.row + 1];
            self.row = 0;
        }
        let [x, y] = self.cursor;
        if y + height >= ATLAS_SIZE {
            return None;
        }
        self.cursor[0] += width + 1;
        self.row = self.row.max(height);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        Some(Rect {
            x: x as f32,
            y: y as f32,
            w: width as f32,
            h: height as f32,
        })
    }
}

pub struct GuiRenderer {
    atlas: Atlas,
    white: Rect,
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
    fonts: HashMap<PathBuf, Option<FontArc>>,
    glyphs: HashMap<(Face, ab_glyph::GlyphId), Glyph>,
    images: HashMap<String, Rect>,
    batch: Option<wgpu::Buffer>,
    scissors: Vec<([u32; 4], std::ops::Range<u32>)>,
}

impl GuiRenderer {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("GUI image and glyph atlas"),
            size: wgpu::Extent3d {
                width: ATLAS_SIZE,
                height: ATLAS_SIZE,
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
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("GUI"),
            source: wgpu::ShaderSource::Wgsl(include_str!("gui.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("GUI"), layout: None,
            vertex: wgpu::VertexState {
                module: &shader, entry_point: Some("vertex"), compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Vertex>() as u64, step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4],
                })],
            },
            primitive: Default::default(), depth_stencil: None, multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader, entry_point: Some("fragment"), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None, cache: None,
        });
        let view = texture.create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("GUI atlas"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let mut atlas = Atlas {
            texture,
            cursor: [0, 0],
            row: 0,
        };
        let white = atlas.insert(queue, 1, 1, &[255; 4]).unwrap();
        Self {
            atlas,
            white,
            pipeline,
            group,
            fonts: HashMap::new(),
            glyphs: HashMap::new(),
            images: HashMap::new(),
            batch: None,
            scissors: Vec::new(),
        }
    }

    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: [f32; 2],
        draws: &[Draw],
    ) {
        let [width, height] = size;
        let mut vertices = Vec::new();
        self.scissors.clear();
        for Draw { clip, paint } in draws {
            let x = clip.x.floor().clamp(0.0, width) as u32;
            let y = clip.y.floor().clamp(0.0, height) as u32;
            let right = (clip.x + clip.w).ceil().clamp(0.0, width) as u32;
            let bottom = (clip.y + clip.h).ceil().clamp(0.0, height) as u32;
            if right <= x || bottom <= y {
                continue;
            }
            let start = vertices.len() as u32;
            let mut quad = |rect: Rect, uv: Rect, color: Color| {
                if rect.w <= 0.0 || rect.h <= 0.0 {
                    return;
                }
                let color = color.map(|c| f32::from(c) / 255.0);
                vertices.extend(
                    [[0., 0.], [1., 0.], [1., 1.], [0., 0.], [1., 1.], [0., 1.]].map(|[u, v]| {
                        Vertex {
                            position: [
                                (rect.x + rect.w * u) * 2.0 / width - 1.0,
                                1.0 - (rect.y + rect.h * v) * 2.0 / height,
                            ],
                            uv: [
                                (uv.x + uv.w * u) / ATLAS_SIZE as f32,
                                (uv.y + uv.h * v) / ATLAS_SIZE as f32,
                            ],
                            color,
                        }
                    }),
                );
            };
            let white = Rect {
                x: self.white.x + 0.5,
                y: self.white.y + 0.5,
                w: 0.0,
                h: 0.0,
            };
            match paint {
                Paint::Rect(rect, color) => quad(*rect, white, *color),
                Paint::Image(rect, name, image) => {
                    let uv = self.images.get(name).copied().or_else(|| {
                        let uv =
                            self.atlas
                                .insert(queue, image.width, image.height, &image.rgba)?;
                        self.images.insert(name.clone(), uv);
                        Some(uv)
                    });
                    if let Some(uv) = uv {
                        quad(*rect, uv, [255; 4]);
                    }
                }
                Paint::Text(rect, text, face, color, align, edit, underline) => {
                    let Some(font) = self.fonts.entry(face.path.clone()).or_insert_with(|| {
                        FontArc::try_from_vec(std::fs::read(&face.path).ok()?).ok()
                    }) else {
                        continue;
                    };
                    let scale = PxScale::from(f32::from(face.pixels));
                    let scaled = font.as_scaled(scale);
                    let mut pen = 0.0;
                    let mut previous = None;
                    let glyphs: Vec<_> = text
                        .char_indices()
                        .map(|(index, ch)| {
                            let id = scaled.glyph_id(ch);
                            if let Some(previous) = previous {
                                pen += scaled.kern(previous, id);
                            }
                            let x = pen;
                            pen += scaled.h_advance(id);
                            previous = Some(id);
                            (index, id, x)
                        })
                        .collect();
                    let mut start_x = rect.x
                        + match align {
                            Align::Left => 0.0,
                            Align::Center => (rect.w - pen) * 0.5,
                            Align::Right => rect.w - pen,
                        };
                    let baseline =
                        (rect.y + (rect.h - scaled.height()) * 0.5 + scaled.ascent()).round();
                    let caret = edit.as_ref().and_then(|edit| {
                        let position = |index| {
                            glyphs
                                .iter()
                                .find(|(i, _, _)| *i == index)
                                .map_or(pen, |(_, _, x)| *x)
                        };
                        let cursor = position(edit.cursor);
                        start_x -= (cursor + 2.0 - rect.w).max(0.0);
                        let left = start_x + position(edit.selection.start);
                        let right = start_x + position(edit.selection.end);
                        quad(
                            Rect {
                                x: left,
                                y: rect.y + 5.0,
                                w: right - left,
                                h: rect.h - 10.0,
                            },
                            white,
                            edit.selection_color,
                        );
                        edit.caret.then(|| (start_x + cursor).round())
                    });
                    for (index, id, x) in glyphs {
                        if *underline == Some(index) {
                            let thickness = (f32::from(face.pixels) / 24.0).round().max(1.0);
                            quad(
                                Rect {
                                    x: (start_x + x + thickness).round(),
                                    y: baseline + thickness,
                                    w: (scaled.h_advance(id) - thickness * 2.0).max(1.0),
                                    h: thickness,
                                },
                                white,
                                *color,
                            );
                        }
                        let glyph = self.glyphs.entry((face.clone(), id)).or_insert_with(|| {
                            let Some(outline) = font
                                .outline_glyph(id.with_scale_and_position(scale, point(0.0, 0.0)))
                            else {
                                return Glyph {
                                    uv: None,
                                    offset: [0.0; 2],
                                };
                            };
                            let bounds = outline.px_bounds();
                            let [w, h] = [bounds.width() as u32, bounds.height() as u32];
                            let mut rgba = vec![255; (w * h * 4) as usize];
                            outline.draw(|x, y, coverage| {
                                // Gamma-ish curve keeps stems crisp without the
                                // harsh binary look of coverage>=0.5.
                                let alpha = if face.antialias {
                                    let c = coverage.clamp(0.0, 1.0);
                                    (c.powf(0.75) * (0.35 + 0.65 * c)).clamp(0.0, 1.0)
                                } else {
                                    f32::from(coverage >= 0.45)
                                };
                                rgba[((y * w + x) * 4 + 3) as usize] = (alpha * 255.0) as u8;
                            });
                            Glyph {
                                uv: self.atlas.insert(queue, w, h, &rgba),
                                offset: [bounds.min.x, bounds.min.y],
                            }
                        });
                        if let Some(uv) = glyph.uv {
                            quad(
                                Rect {
                                    x: (start_x + x).round() + glyph.offset[0],
                                    y: baseline + glyph.offset[1],
                                    w: uv.w,
                                    h: uv.h,
                                },
                                uv,
                                *color,
                            );
                        }
                    }
                    if let Some(x) = caret {
                        quad(
                            Rect {
                                x,
                                y: rect.y + 7.0,
                                w: 1.0,
                                h: rect.h - 14.0,
                            },
                            white,
                            *color,
                        );
                    }
                }
            }
            let end = vertices.len() as u32;
            if start != end {
                let scissor = [x, y, right - x, bottom - y];
                if let Some((last, range)) = self.scissors.last_mut()
                    && *last == scissor
                    && range.end == start
                {
                    range.end = end;
                } else {
                    self.scissors.push((scissor, start..end));
                }
            }
        }
        self.batch = (!vertices.is_empty()).then(|| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("GUI quads"),
                contents: bytemuck::cast_slice(&vertices),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
    }

    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        load: wgpu::LoadOp<wgpu::Color>,
    ) {
        if self.batch.is_none() && matches!(load, wgpu::LoadOp::Load) {
            return;
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("GUI"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        if let Some(batch) = &self.batch {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.group, &[]);
            pass.set_vertex_buffer(0, batch.slice(..));
            for &([x, y, w, h], ref range) in &self.scissors {
                pass.set_scissor_rect(x, y, w, h);
                pass.draw(range.clone(), 0..1);
            }
        }
    }
}
