//! Draws studio models: one static vertex buffer per model in bind pose,
//! posed on the GPU from per-frame bone matrices.

use std::ops::Range;

use glam::{Mat4, Vec3};
use studio::{MAX_BONES, StudioModel, Texture, texture_flags};
use wgpu::util::DeviceExt;

use crate::gamma::GammaTables;
use crate::hd_textures;
use crate::render_fx::RenderMode;
use crate::rgba_texture;
use crate::rgba_texture::apply_gamma;
use crate::studio_models::StudioDraw;

/// The engine's `lambert` cvar: how far round the back of a model the
/// directional light still darkens it.
const LAMBERT: f32 = 1.5;
const BONE_ROWS: usize = 3;
/// Palette index that masked textures leave transparent.
const TRANSPARENT_INDEX: u8 = 255;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct StudioVertex {
    position: [f32; 3],
    normal: [f32; 3],
    /// Texel coordinates; the shader divides them by the size of the skin
    /// bound, as the engine does.
    texel: [f32; 2],
    /// The bone of the vertex, then the bone of its normal.
    bones: [u32; 2],
    flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct FrameUniform {
    view_projection: [f32; 16],
    view_origin: [f32; 4],
    view_right: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct InstanceUniform {
    light_direction: [f32; 4],
    light_color: [f32; 4],
    light: [f32; 4],
    bone_base: [u32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MeshStyle {
    Opaque,
    Masked,
    Additive,
    /// Entity `TransTexture` / `Glow` / `TransColor`: alpha blend.
    Blended,
}

impl MeshStyle {
    fn of(flags: u32) -> Self {
        if flags & texture_flags::ADDITIVE != 0 {
            MeshStyle::Additive
        } else if flags & texture_flags::MASKED != 0 {
            MeshStyle::Masked
        } else {
            MeshStyle::Opaque
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DrawPass {
    Solid,
    Blended,
    Additive,
}

const DRAW_PASSES: usize = 3;

impl MeshStyle {
    fn pass(self) -> DrawPass {
        match self {
            MeshStyle::Opaque | MeshStyle::Masked => DrawPass::Solid,
            MeshStyle::Blended => DrawPass::Blended,
            MeshStyle::Additive => DrawPass::Additive,
        }
    }
}

struct MeshRange {
    skin_ref: usize,
    vertices: Range<u32>,
}

struct PartBuffers {
    /// See `studio::BodyPart::base`.
    base: i32,
    /// `[model][mesh]`.
    models: Vec<Vec<MeshRange>>,
}

impl PartBuffers {
    fn model_for(&self, body: i32) -> Option<&[MeshRange]> {
        let count = self.models.len() as i32;
        let index = if count == 0 || self.base == 0 {
            0
        } else {
            usize::try_from(body / self.base % count).ok()?
        };
        self.models.get(index).map(Vec::as_slice)
    }
}

struct ModelBuffers {
    vertices: wgpu::Buffer,
    parts: Vec<PartBuffers>,
    skins: Vec<Vec<usize>>,
    textures: Vec<wgpu::BindGroup>,
    styles: Vec<MeshStyle>,
}

impl ModelBuffers {
    /// The texture a mesh shows in `skin`; out-of-range skins fall back to
    /// the first family, as the engine does.
    fn skin_texture(&self, skin: i32, skin_ref: usize) -> Option<usize> {
        let family = usize::try_from(skin)
            .ok()
            .filter(|&family| family < self.skins.len())
            .unwrap_or(0);
        let texture = *self.skins.get(family)?.get(skin_ref)?;
        (texture < self.textures.len()).then_some(texture)
    }
}

/// `gldepthmax` of the view model: the share of the depth range it uses.
const VIEW_MODEL_DEPTH: f32 = 0.3;

pub struct StudioRenderer {
    /// By mesh style, then the same for mirrored view models.
    pipelines: [wgpu::RenderPipeline; 4],
    mirrored_pipelines: [wgpu::RenderPipeline; 4],
    frame_buffer: wgpu::Buffer,
    gamma_buffer: wgpu::Buffer,
    frame_layout: wgpu::BindGroupLayout,
    instance_layout: wgpu::BindGroupLayout,
    instance_stride: u64,
    slots: Slots,
    texture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    texture_gamma: [u8; 256],
    models: Vec<ModelBuffers>,
    /// The skin of glow shells.
    shell: Option<wgpu::BindGroup>,
    /// What `prepare` uploads, kept for its memory.
    bones: Vec<[[f32; 4]; BONE_ROWS]>,
    instances: Vec<u8>,
}

/// Room for the poses and lights of `capacity` draws a frame.
struct Slots {
    capacity: usize,
    bone_buffer: wgpu::Buffer,
    frame_bind_group: wgpu::BindGroup,
    instance_buffer: wgpu::Buffer,
    instance_bind_group: wgpu::BindGroup,
}

impl Slots {
    fn new(
        device: &wgpu::Device,
        frame_buffer: &wgpu::Buffer,
        gamma_buffer: &wgpu::Buffer,
        frame_layout: &wgpu::BindGroupLayout,
        instance_layout: &wgpu::BindGroupLayout,
        instance_stride: u64,
        capacity: usize,
    ) -> Self {
        let bone_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("studio bones"),
            size: (capacity * MAX_BONES * BONE_ROWS * size_of::<[f32; 4]>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("studio instances"),
            size: instance_stride * capacity as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let frame_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("studio frame"),
            layout: frame_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: frame_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: gamma_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: bone_buffer.as_entire_binding(),
                },
            ],
        });
        let instance_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("studio instance"),
            layout: instance_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &instance_buffer,
                    offset: 0,
                    size: wgpu::BufferSize::new(size_of::<InstanceUniform>() as u64),
                }),
            }],
        });

        Slots {
            capacity,
            bone_buffer,
            frame_bind_group,
            instance_buffer,
            instance_bind_group,
        }
    }
}

impl StudioRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
        models: &[StudioModel],
        capacity: usize,
        gamma: &GammaTables,
        shell: Option<&Texture>,
        samples: u32,
    ) -> Self {
        let capacity = capacity.max(1);
        let frame_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("studio frame"),
            size: size_of::<FrameUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let gamma_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("studio light gamma"),
            contents: bytemuck::cast_slice(&gamma.light.map(u32::from)),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        let alignment = u64::from(device.limits().min_uniform_buffer_offset_alignment);
        let instance_stride = (size_of::<InstanceUniform>() as u64).div_ceil(alignment) * alignment;

        let storage_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("studio frame"),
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
                storage_entry(1),
                storage_entry(2),
            ],
        });

        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("studio skin"),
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
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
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

        let instance_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("studio instance"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(size_of::<InstanceUniform>() as u64),
                },
                count: None,
            }],
        });

        let shader = device.create_shader_module(wgpu::include_wgsl!("studio.wgsl"));
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("studio"),
            bind_group_layouts: &[
                Some(&frame_layout),
                Some(&texture_layout),
                Some(&instance_layout),
            ],
            immediate_size: 0,
        });
        let pipeline = |style, mirrored| {
            create_pipeline(
                device,
                &shader,
                &layout,
                color_format,
                depth_format,
                style,
                mirrored,
                samples,
            )
        };
        let pipelines = [
            pipeline(MeshStyle::Opaque, false),
            pipeline(MeshStyle::Masked, false),
            pipeline(MeshStyle::Additive, false),
            pipeline(MeshStyle::Blended, false),
        ];
        let mirrored_pipelines = [
            pipeline(MeshStyle::Opaque, true),
            pipeline(MeshStyle::Masked, true),
            pipeline(MeshStyle::Additive, true),
            pipeline(MeshStyle::Blended, true),
        ];

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("studio"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let slots = Slots::new(
            device,
            &frame_buffer,
            &gamma_buffer,
            &frame_layout,
            &instance_layout,
            instance_stride,
            capacity,
        );

        let mut renderer = StudioRenderer {
            pipelines,
            mirrored_pipelines,
            frame_buffer,
            gamma_buffer,
            frame_layout,
            instance_layout,
            instance_stride,
            slots,
            texture_layout,
            sampler,
            texture_gamma: gamma.texture,
            models: Vec::new(),
            shell: None,
            bones: Vec::new(),
            instances: Vec::new(),
        };
        renderer.shell = shell.map(|texture| renderer.skin_group(device, queue, texture));
        renderer.sync(device, queue, models);
        renderer
    }

    fn skin_group(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        texture: &Texture,
    ) -> wgpu::BindGroup {
        skin_group(
            device,
            queue,
            texture,
            &self.texture_layout,
            &self.sampler,
            &self.texture_gamma,
        )
    }

    /// Uploads the models it has not seen yet: some load during play.
    pub fn sync(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, models: &[StudioModel]) {
        for model in &models[self.models.len().min(models.len())..] {
            self.models.push(upload_model(
                device,
                queue,
                model,
                &self.texture_layout,
                &self.sampler,
                &self.texture_gamma,
            ));
        }
    }

    pub fn set_gamma(&self, queue: &wgpu::Queue, gamma: &GammaTables) {
        queue.write_buffer(
            &self.gamma_buffer,
            0,
            bytemuck::cast_slice(&gamma.light.map(u32::from)),
        );
    }

    /// Uploads this frame's poses and lights, making room for them first
    /// if needed.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view_projection: Mat4,
        eye: Vec3,
        right: Vec3,
        draws: &[StudioDraw],
    ) {
        if draws.len() > self.slots.capacity {
            self.slots = Slots::new(
                device,
                &self.frame_buffer,
                &self.gamma_buffer,
                &self.frame_layout,
                &self.instance_layout,
                self.instance_stride,
                draws.len().next_power_of_two(),
            );
        }
        let frame = FrameUniform {
            view_projection: view_projection.to_cols_array(),
            view_origin: eye.extend(1.0).to_array(),
            view_right: right.extend(0.0).to_array(),
        };
        queue.write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&frame));

        self.bones.clear();
        self.instances.clear();
        self.instances
            .resize(self.instance_stride as usize * draws.len(), 0);
        for (draw, instance) in draws.iter().zip(
            self.instances
                .chunks_exact_mut(self.instance_stride as usize),
        ) {
            let bone_base = self.bones.len();
            self.bones.extend(draw.bones.iter().take(MAX_BONES));

            let light = &draw.light;
            let (light_color, ambient, shade) = match draw.mode {
                // Unlit, in its own color.
                _ if draw.shell.is_some() => {
                    ([draw.tint[0], draw.tint[1], draw.tint[2], 1.0], 255.0, 0.0)
                }
                // TransAdd replaces lit values with the blend, as
                // R_StudioDrawPoints does.
                RenderMode::TransAdd => ([draw.blend, draw.blend, draw.blend, 1.0], 255.0, 0.0),
                RenderMode::TransColor => (
                    [draw.tint[0], draw.tint[1], draw.tint[2], draw.blend],
                    light.ambient,
                    light.shade,
                ),
                RenderMode::TransTexture | RenderMode::Glow => (
                    [light.color.x, light.color.y, light.color.z, draw.blend],
                    light.ambient,
                    light.shade,
                ),
                RenderMode::Normal | RenderMode::TransAlpha => (
                    [light.color.x, light.color.y, light.color.z, 1.0],
                    light.ambient,
                    light.shade,
                ),
            };
            let uniform = InstanceUniform {
                light_direction: light.direction.extend(0.0).to_array(),
                light_color,
                light: [ambient, shade, LAMBERT, 0.0],
                bone_base: [bone_base as u32, draw.shell.map_or(0, f32::to_bits), 0, 0],
            };
            instance[..size_of::<InstanceUniform>()].copy_from_slice(bytemuck::bytes_of(&uniform));
        }
        if !draws.is_empty() {
            queue.write_buffer(
                &self.slots.bone_buffer,
                0,
                bytemuck::cast_slice(&self.bones),
            );
            queue.write_buffer(&self.slots.instance_buffer, 0, &self.instances);
        }
    }

    /// Draws what `prepare` uploaded into a target of `size` pixels: solid
    /// meshes, then blended entity modes, then additive ones over
    /// everything solid.
    /// `rect` is the viewport: left, top, width and height.
    pub fn draw(&self, pass: &mut wgpu::RenderPass, draws: &[StudioDraw], rect: [f32; 4]) {
        struct Item<'a> {
            slot: usize,
            style: MeshStyle,
            texture: &'a wgpu::BindGroup,
            vertices: Range<u32>,
        }

        let mut passes = [const { Vec::new() }; DRAW_PASSES];
        for (slot, draw) in draws.iter().enumerate() {
            let buffers = &self.models[draw.model];
            for mesh in buffers
                .parts
                .iter()
                .filter_map(|part| part.model_for(draw.body))
                .flatten()
            {
                let Some(texture) = buffers.skin_texture(draw.skin, mesh.skin_ref) else {
                    continue;
                };
                let style = entity_style(draw.mode, buffers.styles[texture]);
                let texture = match (draw.shell, &self.shell) {
                    (Some(_), Some(shell)) => shell,
                    _ => &buffers.textures[texture],
                };
                passes[style.pass() as usize].push(Item {
                    slot,
                    style,
                    texture,
                    vertices: mesh.vertices.clone(),
                });
            }
        }

        pass.set_bind_group(0, &self.slots.frame_bind_group, &[]);
        let mut bound_slot = None;
        let mut bound_pipeline = None;
        for item in passes.iter().flatten() {
            let draw = &draws[item.slot];
            if bound_slot != Some(item.slot) {
                bound_slot = Some(item.slot);
                // The engine squeezes the view model into the front of the
                // depth range so it never sinks into walls.
                let depth_end = if draw.view_model {
                    VIEW_MODEL_DEPTH
                } else {
                    1.0
                };
                pass.set_viewport(rect[0], rect[1], rect[2], rect[3], 0.0, depth_end);
                let offset = (item.slot as u64 * self.instance_stride) as u32;
                pass.set_bind_group(2, &self.slots.instance_bind_group, &[offset]);
                pass.set_vertex_buffer(0, self.models[draw.model].vertices.slice(..));
            }
            let mirrored = draw.view_model && draw.mirror_view;
            if bound_pipeline != Some((mirrored, item.style)) {
                bound_pipeline = Some((mirrored, item.style));
                let pipelines = if mirrored {
                    &self.mirrored_pipelines
                } else {
                    &self.pipelines
                };
                pass.set_pipeline(&pipelines[item.style as usize]);
            }
            pass.set_bind_group(1, item.texture, &[]);
            pass.draw(item.vertices.clone(), 0..1);
        }
    }
}

/// Entity rendermode overrides the mesh's own style the way
/// `GL_StudioSetRenderMode` does.
fn entity_style(mode: RenderMode, mesh: MeshStyle) -> MeshStyle {
    match mode {
        RenderMode::TransAdd => MeshStyle::Additive,
        RenderMode::TransTexture | RenderMode::Glow | RenderMode::TransColor => MeshStyle::Blended,
        RenderMode::Normal | RenderMode::TransAlpha => mesh,
    }
}

fn upload_model(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    model: &StudioModel,
    texture_layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    texture_gamma: &[u8; 256],
) -> ModelBuffers {
    let mut vertices = Vec::new();
    // Lighting flags come from the default skin.
    let parts = model
        .body_parts
        .iter()
        .map(|part| PartBuffers {
            base: part.base,
            models: part
                .models
                .iter()
                .map(|sub_model| {
                    sub_model
                        .meshes
                        .iter()
                        .map(|mesh| {
                            let texture = model.texture(0, mesh.skin_ref);
                            let flags = texture.map_or(0, |texture| texture.flags);

                            let start = vertices.len() as u32;
                            vertices.extend(mesh.triangles.iter().map(|corner| StudioVertex {
                                position: sub_model.vertices[usize::from(corner.vertex)],
                                normal: sub_model.normals[usize::from(corner.normal)],
                                texel: [f32::from(corner.s), f32::from(corner.t)],
                                bones: [
                                    u32::from(sub_model.vertex_bones[usize::from(corner.vertex)]),
                                    u32::from(sub_model.normal_bones[usize::from(corner.normal)]),
                                ],
                                flags,
                            }));

                            MeshRange {
                                skin_ref: mesh.skin_ref,
                                vertices: start..vertices.len() as u32,
                            }
                        })
                        .collect()
                })
                .collect(),
        })
        .collect();

    let vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(&model.name),
        contents: if vertices.is_empty() {
            &[0; size_of::<StudioVertex>()]
        } else {
            bytemuck::cast_slice(&vertices)
        },
        usage: wgpu::BufferUsages::VERTEX,
    });

    let textures = model
        .textures
        .iter()
        .map(|texture| {
            skin_group(
                device,
                queue,
                texture,
                texture_layout,
                sampler,
                texture_gamma,
            )
        })
        .collect();

    ModelBuffers {
        vertices,
        parts,
        skins: model.skins.clone(),
        textures,
        styles: model
            .textures
            .iter()
            .map(|texture| MeshStyle::of(texture.flags))
            .collect(),
    }
}

fn skin_group(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &Texture,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    texture_gamma: &[u8; 256],
) -> wgpu::BindGroup {
    let view = upload_texture(device, queue, texture, texture_gamma);
    // Texture coordinates count the file's texels, however large the upload.
    let size = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("studio skin size"),
        contents: bytemuck::cast_slice(&[
            texture.width.max(1) as f32,
            texture.height.max(1) as f32,
            0.0,
            0.0,
        ]),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(&texture.name),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: size.as_entire_binding(),
            },
        ],
    })
}

/// RGBA pixels of a skin: masked skins keep their palette and lose index
/// 255, the others go through the texture gamma table.
pub fn skin_pixels(texture: &Texture, texture_gamma: &[u8; 256]) -> Vec<u8> {
    let masked = texture.flags & texture_flags::MASKED != 0;

    texture
        .pixels
        .iter()
        .flat_map(|&index| {
            if masked && index == TRANSPARENT_INDEX {
                return [0, 0, 0, 0];
            }
            let rgb = texture.palette[usize::from(index)];
            let [r, g, b] = if masked {
                rgb
            } else {
                rgb.map(|channel| texture_gamma[usize::from(channel)])
            };
            [r, g, b, 255]
        })
        .collect()
}

fn upload_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &Texture,
    texture_gamma: &[u8; 256],
) -> wgpu::TextureView {
    let mut size = [texture.width.max(1), texture.height.max(1)];
    let pixels = match hd_textures::upscaled(&texture.name, size, &file_pixels(texture)) {
        Some((mut pixels, larger)) => {
            if texture.flags & texture_flags::MASKED == 0 {
                apply_gamma(&mut pixels, texture_gamma);
            }
            size = larger;
            pixels
        }
        None => skin_pixels(texture, texture_gamma),
    };
    rgba_texture::upload(
        device,
        queue,
        &texture.name,
        pixels,
        size,
        texture.flags & texture_flags::NO_MIPS == 0,
    )
}

/// A skin before any gamma: what gets upscaled.
pub fn file_pixels(texture: &Texture) -> Vec<u8> {
    skin_pixels(texture, &std::array::from_fn(|value| value as u8))
}

fn create_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    color_format: wgpu::TextureFormat,
    depth_format: wgpu::TextureFormat,
    style: MeshStyle,
    mirrored: bool,
    samples: u32,
) -> wgpu::RenderPipeline {
    let (fragment, blend, depth_write) = match style {
        MeshStyle::Opaque => ("fs_main", None, true),
        MeshStyle::Masked => ("fs_masked", None, true),
        MeshStyle::Additive => (
            "fs_main",
            Some(wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent::OVER,
            }),
            false,
        ),
        MeshStyle::Blended => (
            "fs_main",
            Some(wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::SrcAlpha,
                    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent::OVER,
            }),
            true,
        ),
    };

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("studio"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<StudioVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![
                    0 => Float32x3,
                    1 => Float32x3,
                    2 => Float32x2,
                    3 => Uint32x2,
                    4 => Uint32,
                ],
            })],
        },
        primitive: wgpu::PrimitiveState {
            // The engine culls studio triangles the same way as the world's.
            // Mirroring turns the triangles' winding around.
            front_face: if mirrored {
                wgpu::FrontFace::Ccw
            } else {
                wgpu::FrontFace::Cw
            },
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: depth_format,
            depth_write_enabled: Some(depth_write),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fragment),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masked_skins_drop_index_255() {
        let mut palette = [[10, 20, 30]; 256];
        palette[255] = [0, 0, 255];
        let texture = Texture {
            name: "fence".into(),
            flags: texture_flags::MASKED,
            width: 2,
            height: 1,
            pixels: vec![0, 255],
            palette,
        };

        let pixels = skin_pixels(&texture, &GammaTables::stock().texture);

        assert_eq!(pixels, [10, 20, 30, 255, 0, 0, 0, 0]);
    }
}
