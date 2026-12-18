use std::error::Error;
use std::ops::Range;
use std::sync::Arc;

use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;
use winit::window::Window;

use crate::animation::TextureAnimations;
use crate::app::{MapState, Scene};
use crate::brush_entities::{BrushEntity, Visible};
use crate::dlights::ActiveLight;
use crate::gamma::{GammaTables, LIGHT_TABLE_SIZE};
use crate::gui_renderer::{Draw, GuiRenderer};
use crate::hud::{HudRect, HudRenderer};
use crate::light_styles::STYLE_COUNT;
use crate::lightmaps::LightmapAtlas;
use crate::mesh::{Batch, FaceBucket, FaceDraw, Part, Vertex};
use crate::particles::{ParticleRenderer, ParticleVertex};
use crate::perf::{self, Counter, Stage};
use crate::pvs::Pvs;
use crate::render_fx::RenderMode;
use crate::sky::SkyBox;
use crate::sprite_renderer::SpriteRenderer;
use crate::sprites::{SpriteDraw, SpriteScene};
use crate::studio_models::{StudioDraw, StudioScene};
use crate::studio_renderer::StudioRenderer;

/// Matches `MAX_DLIGHTS`: world additive lights in `world.wgsl`.
const MAX_WORLD_DLIGHTS: usize = 64;

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
// GoldSrc puts palette colors on screen as they are and multiplies them
// without converting from sRGB, so neither textures nor the surface are sRGB.
const TEXTURE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const ANISOTROPY: u16 = 16;
/// Samples a pixel with `gl_msaa`; four is what every adapter offers.
const MSAA_SAMPLES: u32 = 4;
/// Seen only outside the map, where GoldSrc would show leftovers of the
/// previous frame.
const CLEAR_COLOR: wgpu::Color = wgpu::Color::BLACK;
/// `{` textures on the world and on solid entities; the engine itself only
/// alpha tests kRenderTransAlpha entities, at 0.25.
const WORLD_ALPHA_THRESHOLD: f32 = 0.5;
const TRANS_ALPHA_THRESHOLD: f32 = 0.25;

/// The draw state of a batch: blending, depth writes and fragment shader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Style {
    Opaque,
    Masked,
    /// Untextured, alpha blended, writes depth.
    Color,
    Blend,
    Add,
}

const STYLES: [Style; 5] = [
    Style::Opaque,
    Style::Masked,
    Style::Color,
    Style::Blend,
    Style::Add,
];

/// Where frames go.
pub enum Output {
    Window {
        window: Arc<Window>,
        vsync: bool,
    },
    /// A texture nobody sees, for checking rendering without a window.
    Offscreen {
        width: u32,
        height: u32,
    },
}

pub(crate) enum Target {
    Surface(wgpu::Surface<'static>),
    Offscreen(wgpu::Texture),
}

pub struct Renderer {
    studio: StudioRenderer,
    sprites: SpriteRenderer,
    hud: HudRenderer,
    gui: Option<GuiRenderer>,
    /// Where to save the next frame shown.
    capture: Option<std::path::PathBuf>,
    particles: ParticleRenderer,
    target: Target,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    depth_view: wgpu::TextureView,
    samples: u32,
    /// What the scene is drawn into and resolved from; none without MSAA.
    msaa_view: Option<wgpu::TextureView>,
    /// Indexed by `Style` order, culling back faces.
    pipelines: Vec<wgpu::RenderPipeline>,
    /// The same without culling, for liquids of entities, which the engine
    /// draws from both sides.
    two_sided_pipelines: Vec<wgpu::RenderPipeline>,
    frame_buffer: wgpu::Buffer,
    dlight_buffer: wgpu::Buffer,
    frame_bind_group: wgpu::BindGroup,
    entity_buffer: wgpu::Buffer,
    entity_bind_group: wgpu::BindGroup,
    /// Bytes between entity uniforms, the device's offset alignment.
    entity_stride: usize,
    texture_bind_groups_linear: Vec<wgpu::BindGroup>,
    texture_bind_groups_nearest: Vec<wgpu::BindGroup>,
    texture_filter: bool,
    gamma_params: (f32, f32),
    masked_textures: Vec<bool>,
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    /// CPU mirror of `index_buffer` for PVS compaction.
    index_buffer_cpu: Vec<u32>,
    /// Part 0 is the world, part `n + 1` entity `n`.
    parts: Vec<Part>,
    /// World faces for leaf PVS draws (same index buffer as `parts[0]`).
    world_faces: Vec<FaceDraw>,
    /// Compacted PVS index buffer (rebuilt when the view leaf changes).
    pvs_index_buffer: Option<wgpu::Buffer>,
    pvs_built_leaf: Option<usize>,
    /// (texture, index_range, bucket) into `pvs_index_buffer`.
    pvs_draws: Vec<(usize, Range<u32>, FaceBucket)>,
    animations: TextureAnimations,
    sky: Option<SkyDraw>,
    lightmap: LightmapBake,
}

struct SkyDraw {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    indices: Range<u32>,
}

/// The per-frame uniform, laid out as `Frame` in the shader.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct FrameUniform {
    view_projection: [f32; 16],
    camera: [f32; 4],
    /// Seconds in x, active world dlight count in y, fog density in z, fog start in w.
    clock: [f32; 4],
    /// RGB fog + unused w.
    fog_color: [f32; 4],
}

/// One world dlight, laid out as `DLight` in `world.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct GpuDLight {
    origin: [f32; 3],
    radius: f32,
    color: [f32; 3],
    _pad: f32,
}

/// Inputs of the lightmap build, laid out as `Bake` in lightmap.wgsl.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BakeUniform {
    values: [u32; STYLE_COUNT],
    /// The light gamma scale, in x.
    scale: [u32; 4],
    table: [u32; LIGHT_TABLE_SIZE],
}

/// Builds the lightmap the world is drawn with whenever the style values
/// change, as the engine rebuilds its lightmaps.
struct LightmapBake {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    buffer: wgpu::Buffer,
    target: wgpu::TextureView,
    uniform: BakeUniform,
    /// The values the target was last built with.
    built_with: Option<[u32; STYLE_COUNT]>,
}

/// How one entity draws, laid out as `Entity` in the shader.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct EntityUniform {
    transform: [f32; 16],
    color: [f32; 4],
    /// Wave height, conveyor speed, 1 to apply lightmaps, alpha threshold.
    params: [f32; 4],
}

/// One entry of the frame's draw list.
struct EntityDraw {
    part: usize,
    mode: RenderMode,
    /// The entity's `frame` is not 0: its textures show their alternate
    /// frames.
    alternate: bool,
}

/// What the camera sees this frame.
pub struct FrameInput<'a> {
    pub view_projection: Mat4,
    pub eye: Vec3,
    pub right: Vec3,
    pub seconds: f32,
    /// Style values in 256ths, see `LightStyles::values`.
    pub light_styles: [u32; STYLE_COUNT],
    pub entities: &'a [BrushEntity],
    pub visible: &'a [Visible],
    pub studio: &'a [StudioDraw],
    /// In the order they draw in: the solid ones, then the stretches that
    /// `translucent` names.
    pub sprites: &'a [SpriteDraw],
    /// Translucent brush entities and sprites, far to near.
    pub translucent: &'a [Translucent],
    /// Drawn after the translucent things, unsorted.
    pub particles: &'a [ParticleVertex],
    /// Drawn over everything.
    pub hud: &'a [HudRect],
    /// Optional packed `sprites/hud.txt` atlas for textured HUD rects + revision.
    pub hud_atlas: Option<(&'a [u8], [u32; 2], u64)>,
    /// Optional spectator overview BMP layer (`overviews/<map>.bmp`) + generation.
    pub overview_atlas: Option<(&'a [u8], [u32; 2], u64)>,
    /// Optional packed Steam player avatar atlas + generation.
    pub avatar_atlas: Option<(&'a [u8], [u32; 2], u64)>,
    /// Additive world lights (`cl_dlights`), capped at `MAX_DLIGHTS`.
    pub dlights: &'a [ActiveLight],
    /// Linear fog: (rgb, density). Density 0 disables.
    pub fog: ([f32; 3], f32),
    /// Leaf / face PVS for world culling (`R_MarkLeaves`).
    pub pvs: &'a Pvs,
}

/// A translucent thing to draw, in the order they all sort in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Translucent {
    /// Index into `FrameInput::visible`.
    Brush(usize),
    /// A stretch of `FrameInput::sprites`.
    Sprites(Range<usize>),
}

/// What `vid_renderer` offers: `wgpu` picks for itself.
#[cfg(windows)]
pub const BACKEND_CHOICES: &[&str] = &["wgpu", "vulkan", "dx12", "opengl"];
#[cfg(not(windows))]
pub const BACKEND_CHOICES: &[&str] = &["wgpu", "vulkan", "opengl"];

static PREFERRED_BACKEND: std::sync::OnceLock<wgpu::Backends> = std::sync::OnceLock::new();

/// Takes `vid_renderer`; it holds for the outputs opened after.
pub fn prefer_backend(name: &str) {
    let backends = match name {
        "vulkan" => wgpu::Backends::VULKAN,
        "dx12" => wgpu::Backends::DX12,
        "opengl" => wgpu::Backends::GL,
        _ => return,
    };
    let _ = PREFERRED_BACKEND.set(backends);
}

static ACTIVE_BACKEND: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

pub fn active_backend_name() -> &'static str {
    ACTIVE_BACKEND.get().copied().unwrap_or("Vulkan")
}

fn backend_label(backend: wgpu::Backend) -> &'static str {
    match backend {
        wgpu::Backend::Vulkan => "Vulkan",
        wgpu::Backend::Gl => "OpenGL",
        wgpu::Backend::Dx12 => "DirectX 12",
        wgpu::Backend::Metal => "Metal",
        wgpu::Backend::BrowserWebGpu => "WebGPU",
        _ => "wgpu",
    }
}

pub(crate) struct GpuOutput {
    pub target: Target,
    pub config: wgpu::SurfaceConfiguration,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

async fn open_adapter(
    output: &Output,
    backends: Option<wgpu::Backends>,
) -> Result<(Option<wgpu::Surface<'static>>, wgpu::Adapter), Box<dyn Error>> {
    let (instance, surface) = match output {
        Output::Window { window, .. } => {
            let display = Box::new(window.clone());
            let mut descriptor =
                wgpu::InstanceDescriptor::new_with_display_handle_from_env(display);
            descriptor.backends = backends.unwrap_or(descriptor.backends);
            let instance = wgpu::Instance::new(descriptor);
            let surface = instance.create_surface(window.clone())?;
            (instance, Some(surface))
        }
        Output::Offscreen { .. } => {
            let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
            descriptor.backends = backends.unwrap_or(descriptor.backends);
            (wgpu::Instance::new(descriptor), None)
        }
    };
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: surface.as_ref(),
            ..Default::default()
        })
        .await?;
    Ok((surface, adapter))
}

pub(crate) async fn open_output(
    output: Output,
) -> Result<
    (
        Target,
        wgpu::SurfaceConfiguration,
        wgpu::Device,
        wgpu::Queue,
    ),
    Box<dyn Error>,
> {
    // The chosen API first; whatever works when it has no adapter here.
    let mut choices = vec![None];
    if let Some(&backends) = PREFERRED_BACKEND.get() {
        choices.insert(0, Some(backends));
    }
    let mut found = None;
    let mut failure: Option<Box<dyn Error>> = None;
    for choice in choices {
        match open_adapter(&output, choice).await {
            Ok(opened) => {
                found = Some(opened);
                break;
            }
            Err(error) => failure = Some(error),
        }
    }
    let Some((surface, adapter)) = found else {
        return Err(failure.unwrap_or_else(|| "no graphics adapter".into()));
    };
    let info = adapter.get_info();
    let _ = ACTIVE_BACKEND.set(backend_label(info.backend));
    println!("gpu: {} ({:?})", info.name, info.backend);

    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("rustclient"),
            // Ask for what this adapter actually offers: old GL/DX11 GPUs (e.g. Intel HD 4000)
            // report 0 compute workgroups, and the wgpu defaults would fail validation.
            required_limits: adapter.limits(),
            ..Default::default()
        })
        .await?;

    let (target, config) = match (output, surface) {
        (Output::Window { window, vsync }, Some(surface)) => {
            let size = window.inner_size();
            let mut config = surface
                .get_default_config(&adapter, size.width.max(1), size.height.max(1))
                .ok_or("the GPU cannot present to this window")?;
            // Lets `snapshot` read the frame back.
            config.usage |=
                surface.get_capabilities(&adapter).usages & wgpu::TextureUsages::COPY_SRC;
            if let Some(linear) = surface
                .get_capabilities(&adapter)
                .formats
                .into_iter()
                .find(|format| !format.has_srgb_suffix())
            {
                config.format = linear;
            }
            config.present_mode = if vsync {
                wgpu::PresentMode::AutoVsync
            } else {
                wgpu::PresentMode::AutoNoVsync
            };
            // One queued frame instead of the default two: less input lag.
            config.desired_maximum_frame_latency = 1;
            surface.configure(&device, &config);
            (Target::Surface(surface), config)
        }
        (Output::Window { .. }, None) => unreachable!("a window always gets a surface"),
        (Output::Offscreen { width, height }, _) => {
            let config = wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format: TEXTURE_FORMAT,
                width: width.max(1),
                height: height.max(1),
                present_mode: wgpu::PresentMode::Fifo,
                desired_maximum_frame_latency: 1,
                alpha_mode: wgpu::CompositeAlphaMode::Opaque,
                color_space: wgpu::SurfaceColorSpace::Auto,
                view_formats: Vec::new(),
            };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("offscreen"),
                size: wgpu::Extent3d {
                    width: config.width,
                    height: config.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: config.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            (Target::Offscreen(texture), config)
        }
    };
    Ok((target, config, device, queue))
}

pub(crate) fn read_offscreen(
    target: &Target,
    config: &wgpu::SurfaceConfiguration,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> Result<(Vec<u8>, [u32; 2]), Box<dyn Error>> {
    let Target::Offscreen(texture) = target else {
        return Err("the frames go to a window".into());
    };
    read_texture(texture, config, device, queue)
}

fn read_texture(
    texture: &wgpu::Texture,
    config: &wgpu::SurfaceConfiguration,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> Result<(Vec<u8>, [u32; 2]), Box<dyn Error>> {
    let [width, height] = [config.width, config.height];
    let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: u64::from(row * height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(height),
            },
        },
        texture.size(),
    );
    queue.submit([encoder.finish()]);

    buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::wait_indefinitely())?;
    let mapped = buffer.slice(..).get_mapped_range()?;
    let pixels = mapped
        .chunks_exact(row as usize)
        .flat_map(|line| &line[..(width * 4) as usize])
        .copied()
        .collect();

    Ok((pixels, [width, height]))
}

/// A 24-bit bitmap of four-byte texels, rows from the top.
fn bmp(pixels: &[u8], width: u32, height: u32, bgr: bool) -> Vec<u8> {
    let row = (width * 3).next_multiple_of(4);
    let size = 54 + row * height;
    let mut out = Vec::with_capacity(size as usize);
    out.extend_from_slice(b"BM");
    for value in [size, 0, 54, 40, width, height] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&[1, 0, 24, 0]);
    out.resize(54, 0);
    for line in pixels.chunks_exact(width as usize * 4).rev() {
        for texel in line.as_chunks::<4>().0 {
            let [a, b, c, _] = *texel;
            out.extend_from_slice(&if bgr { [a, b, c] } else { [c, b, a] });
        }
        out.resize(out.len() + (row - width * 3) as usize, 0);
    }
    out
}

pub(crate) fn acquire(
    target: &Target,
    device: &wgpu::Device,
    config: &wgpu::SurfaceConfiguration,
) -> Result<Option<wgpu::SurfaceTexture>, ()> {
    let frame = match target {
        Target::Surface(surface) => match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => Some(frame),
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                surface.configure(device, config);
                Some(frame)
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                surface.configure(device, config);
                return Err(());
            }
            wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded
            | wgpu::CurrentSurfaceTexture::Validation => return Err(()),
        },
        Target::Offscreen(_) => None,
    };
    Ok(frame)
}

impl Renderer {
    pub async fn new(
        output: Output,
        scene: &Scene,
        map: &MapState,
    ) -> Result<Self, Box<dyn Error>> {
        let (target, config, device, queue) = open_output(output).await?;
        Self::from_gpu(
            GpuOutput {
                target,
                config,
                device,
                queue,
            },
            scene,
            map,
        )
    }

    pub(crate) fn from_gpu(
        gpu: GpuOutput,
        scene: &Scene,
        map: &MapState,
    ) -> Result<Self, Box<dyn Error>> {
        let Scene {
            mesh,
            images,
            lightmaps,
            sky,
            gamma,
        } = scene;

        let GpuOutput {
            target,
            config,
            device,
            queue,
        } = gpu;

        let samples = if map.settings.borrow().get("gl_msaa") == "1" {
            MSAA_SAMPLES
        } else {
            1
        };
        let depth_view = create_depth_view(&device, &config, samples);
        let msaa_view = create_msaa_view(&device, &config, samples);

        let frame_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame"),
            size: size_of::<FrameUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let dlight_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("world dlights"),
            size: (size_of::<GpuDLight>() * MAX_WORLD_DLIGHTS) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                texture_layout_entry(1),
                sampler_layout_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let lightmap = create_lightmap_bake(&device, &queue, lightmaps, gamma);
        let lightmap_view = &lightmap.target;
        let lightmap_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("lightmaps"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let frame_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame"),
            layout: &frame_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: frame_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(lightmap_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&lightmap_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: dlight_buffer.as_entire_binding(),
                },
            ],
        });

        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("texture"),
            entries: &[texture_layout_entry(0), sampler_layout_entry(1)],
        });

        let texture_filter = map.settings.borrow().get("gl_texture_filter") != "0";
        let sampler_linear = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("world linear"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: ANISOTROPY,
            ..Default::default()
        });
        let sampler_nearest = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("world nearest"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            anisotropy_clamp: 1,
            ..Default::default()
        });

        let mut texture_bind_groups_linear = Vec::with_capacity(images.len());
        let mut texture_bind_groups_nearest = Vec::with_capacity(images.len());
        for image in images {
            let (scale, levels): (u32, Vec<&[u8]>) = match &image.upscaled {
                Some(larger) => (
                    larger.scale,
                    larger.levels.iter().map(Vec::as_slice).collect(),
                ),
                None => (1, image.levels.iter().map(Vec::as_slice).collect()),
            };
            let view = upload_levels(
                &device,
                &queue,
                &image.name,
                [image.width * scale, image.height * scale],
                &levels,
            );
            for (groups, sampler) in [
                (&mut texture_bind_groups_linear, &sampler_linear),
                (&mut texture_bind_groups_nearest, &sampler_nearest),
            ] {
                groups.push(device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(&image.name),
                    layout: &texture_layout,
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
                }));
            }
        }

        let entity_stride = (size_of::<EntityUniform>() as u32)
            .next_multiple_of(device.limits().min_uniform_buffer_offset_alignment)
            as usize;
        let entity_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("entities"),
            size: (entity_stride * mesh.parts.len().max(1)) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let entity_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("entity"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(size_of::<EntityUniform>() as u64),
                },
                count: None,
            }],
        });
        let entity_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("entity"),
            layout: &entity_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &entity_buffer,
                    offset: 0,
                    size: wgpu::BufferSize::new(size_of::<EntityUniform>() as u64),
                }),
            }],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("world"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("light.wgsl"), include_str!("world.wgsl")).into(),
            ),
        });
        let world_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("world"),
            bind_group_layouts: &[
                Some(&frame_layout),
                Some(&texture_layout),
                Some(&entity_layout),
            ],
            immediate_size: 0,
        });
        let pipeline_set = |cull_mode| {
            STYLES
                .iter()
                .map(|&style| {
                    create_pipeline(
                        &device,
                        &shader,
                        &world_layout,
                        config.format,
                        PipelineSpec::for_style(style, cull_mode),
                        samples,
                    )
                })
                .collect::<Vec<_>>()
        };
        let pipelines = pipeline_set(Some(wgpu::Face::Back));
        let two_sided_pipelines = pipeline_set(None);

        let sky = sky.as_ref().map(|sky_box| {
            let sky_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("sky"),
                entries: &[array_texture_layout_entry(0), sampler_layout_entry(1)],
            });
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("sky"),
                bind_group_layouts: &[Some(&frame_layout), Some(&sky_layout)],
                immediate_size: 0,
            });

            SkyDraw {
                pipeline: create_pipeline(
                    &device,
                    &shader,
                    &layout,
                    config.format,
                    PipelineSpec {
                        entries: ["vs_sky", "fs_sky"],
                        ..PipelineSpec::for_style(Style::Opaque, Some(wgpu::Face::Back))
                    },
                    samples,
                ),
                bind_group: create_sky_bind_group(&device, &queue, &sky_layout, sky_box),
                indices: mesh.parts[0].sky.clone(),
            }
        });

        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("world vertices"),
            contents: bytemuck::cast_slice(&mesh.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("world indices"),
            contents: bytemuck::cast_slice(&mesh.indices),
            usage: wgpu::BufferUsages::INDEX,
        });

        let studio = StudioRenderer::new(
            &device,
            &queue,
            config.format,
            DEPTH_FORMAT,
            &map.studio.models,
            map.studio.entities.len(),
            gamma,
            map.studio.shell.as_ref(),
            samples,
        );
        let sprites = SpriteRenderer::new(
            &device,
            &queue,
            config.format,
            DEPTH_FORMAT,
            &frame_layout,
            &frame_bind_group,
            &map.sprites.models,
            map.sprites.entities.len(),
            gamma,
            samples,
        );

        let hud = HudRenderer::new(&device, config.format, DEPTH_FORMAT, samples);
        let particles = ParticleRenderer::new(&device, config.format, DEPTH_FORMAT, samples);

        Ok(Renderer {
            studio,
            sprites,
            hud,
            gui: None,
            capture: None,
            particles,
            target,
            device,
            queue,
            config,
            depth_view,
            samples,
            msaa_view,
            pipelines,
            two_sided_pipelines,
            frame_buffer,
            dlight_buffer,
            frame_bind_group,
            entity_buffer,
            entity_bind_group,
            entity_stride,
            texture_bind_groups_linear,
            texture_bind_groups_nearest,
            texture_filter,
            gamma_params: {
                let s = map.settings.borrow();
                (s.number("gamma"), s.number("brightness"))
            },
            masked_textures: images.iter().map(|image| image.masked).collect(),
            vertex_buffer,
            index_buffer,
            index_buffer_cpu: mesh.indices.clone(),
            parts: mesh.parts.clone(),
            world_faces: mesh.world_faces.clone(),
            pvs_index_buffer: None,
            pvs_built_leaf: None,
            pvs_draws: Vec::new(),
            animations: TextureAnimations::new(images.iter().map(|image| image.name.as_str())),
            sky,
            lightmap,
        })
    }

    pub fn aspect(&self) -> f32 {
        self.config.width as f32 / self.config.height as f32
    }

    /// The target's size in pixels.
    pub fn size(&self) -> [f32; 2] {
        [self.config.width as f32, self.config.height as f32]
    }

    pub fn set_vsync(&mut self, enabled: bool) {
        set_vsync(&self.target, &self.device, &mut self.config, enabled);
    }

    pub fn set_texture_filter(&mut self, linear: bool) {
        self.texture_filter = linear;
    }

    pub fn set_gamma(&mut self, gamma: f32, brightness: f32) {
        if (self.gamma_params.0 - gamma).abs() < 1e-4
            && (self.gamma_params.1 - brightness).abs() < 1e-4
        {
            return;
        }
        self.gamma_params = (gamma, brightness);
        let tables = GammaTables::adjusted(gamma, brightness);
        self.lightmap.uniform.scale = [tables.light_scale, 0, 0, 0];
        self.lightmap.uniform.table = tables.light.map(u32::from);
        self.lightmap.built_with = None;
        self.studio.set_gamma(&self.queue, &tables);
    }

    fn texture_bind_groups(&self) -> &[wgpu::BindGroup] {
        if self.texture_filter {
            &self.texture_bind_groups_linear
        } else {
            &self.texture_bind_groups_nearest
        }
    }

    pub(crate) fn into_gpu(self) -> GpuOutput {
        GpuOutput {
            target: self.target,
            config: self.config,
            device: self.device,
            queue: self.queue,
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }

        self.config.width = width;
        self.config.height = height;
        if let Target::Surface(surface) = &self.target {
            surface.configure(&self.device, &self.config);
        }
        self.depth_view = create_depth_view(&self.device, &self.config, self.samples);
        self.msaa_view = create_msaa_view(&self.device, &self.config, self.samples);
    }

    pub fn prepare_gui(&mut self, paints: &[Draw]) {
        let size = self.size();
        if paints.is_empty() && self.gui.is_none() {
            return;
        }
        self.gui
            .get_or_insert_with(|| GuiRenderer::new(&self.device, &self.queue, self.config.format))
            .prepare(&self.device, &self.queue, size, paints);
    }

    /// Uploads what joined the map's models and sprites since it was loaded,
    /// such as the logo a player just sent.
    pub fn sync_models(&mut self, studio: &StudioScene, sprites: &mut SpriteScene) {
        self.studio.sync(&self.device, &self.queue, &studio.models);
        let replaced = sprites.take_replaced();
        self.sprites
            .sync(&self.device, &self.queue, &sprites.models, &replaced);
    }

    /// Draws `input` and over it, inside `rect`, another view of the world
    /// without a HUD.
    pub fn render_views(&mut self, input: &FrameInput, inset: Option<(&FrameInput, [f32; 4])>) {
        let Ok(frame) = acquire(&self.target, &self.device, &self.config) else {
            return;
        };

        let draws = self.upload_scene(input);

        let timer = perf::stage(Stage::HudUpload);
        perf::count(Counter::HudRects, input.hud.len());
        if let Some((rgba, atlas_size, revision)) = input.hud_atlas {
            self.hud
                .set_atlas(&self.device, &self.queue, rgba, atlas_size, revision);
        }
        if let Some((rgba, atlas_size, revision)) = input.overview_atlas {
            self.hud
                .set_overview(&self.device, &self.queue, rgba, atlas_size, revision);
        }
        if let Some((rgba, atlas_size, revision)) = input.avatar_atlas {
            self.hud
                .set_avatars(&self.device, &self.queue, rgba, atlas_size, revision);
        }
        self.hud
            .prepare(&self.device, &self.queue, self.size(), input.hud);
        drop(timer);

        let view = match (&frame, &self.target) {
            (Some(frame), _) => frame.texture.create_view(&Default::default()),
            (None, Target::Offscreen(texture)) => texture.create_view(&Default::default()),
            (None, Target::Surface(_)) => return,
        };
        let timer = perf::stage(Stage::Record);
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });

        self.bake_lightmap(&mut encoder, input.light_styles);
        self.rebuild_pvs_draws(input.pvs);

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("world"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: self.msaa_view.as_ref().unwrap_or(&view),
                    depth_slice: None,
                    resolve_target: self.msaa_view.as_ref().map(|_| &view),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(CLEAR_COLOR),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            let size = [self.config.width as f32, self.config.height as f32];
            self.draw_scene(&mut pass, input, &draws, [0.0, 0.0, size[0], size[1]]);
            self.hud.draw(&mut pass);
        }

        if let Some(gui) = &self.gui {
            gui.draw(&mut encoder, &view, wgpu::LoadOp::Load);
        }
        let commands = encoder.finish();
        drop(timer);
        let _timer = perf::stage(Stage::Submit);
        self.queue.submit([commands]);
        // A second submission, so that its uploads replace the first's only
        // once that is on its way.
        if let Some((inset, rect)) = inset {
            self.render_inset(&view, inset, rect);
        }
        if let Some(frame) = frame {
            if let Some(path) = self.capture.take()
                && let Err(error) = self.save_bmp(&frame.texture, &path)
            {
                eprintln!("snapshot: {}: {error}", path.display());
            }
            self.queue.present(frame);
        }
    }

    /// Puts what `input` shows into the GPU's buffers.
    fn upload_scene(&mut self, input: &FrameInput) -> Vec<EntityDraw> {
        let _timer = perf::stage(Stage::SceneUpload);
        let mut gpu_lights = [GpuDLight {
            origin: [0.0; 3],
            radius: 0.0,
            color: [0.0; 3],
            _pad: 0.0,
        }; MAX_WORLD_DLIGHTS];
        let light_count = input.dlights.len().min(MAX_WORLD_DLIGHTS);
        for (slot, light) in gpu_lights
            .iter_mut()
            .zip(input.dlights.iter().take(light_count))
        {
            *slot = GpuDLight {
                origin: light.origin.to_array(),
                radius: light.radius,
                color: [
                    light.color[0] as f32 / 255.0,
                    light.color[1] as f32 / 255.0,
                    light.color[2] as f32 / 255.0,
                ],
                _pad: 0.0,
            };
        }
        self.queue
            .write_buffer(&self.dlight_buffer, 0, bytemuck::bytes_of(&gpu_lights));

        let (fog_rgb, fog_density) = input.fog;
        let uniform = FrameUniform {
            view_projection: input.view_projection.to_cols_array(),
            camera: input.eye.extend(1.0).to_array(),
            clock: [input.seconds, light_count as f32, fog_density, 0.0],
            fog_color: [fog_rgb[0], fog_rgb[1], fog_rgb[2], 0.0],
        };
        self.queue
            .write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&uniform));

        let draws = self.upload_entities(input);
        self.studio.prepare(
            &self.device,
            &self.queue,
            input.view_projection,
            input.eye,
            input.right,
            input.studio,
        );
        self.sprites
            .prepare(&self.device, &self.queue, input.sprites);
        self.particles.prepare(
            &self.device,
            &self.queue,
            input.view_projection,
            input.particles,
        );
        draws
    }

    /// Records the world as `input` shows it into `pass`, whose viewport is
    /// `rect`.
    fn draw_scene(
        &self,
        pass: &mut wgpu::RenderPass,
        input: &FrameInput,
        draws: &[EntityDraw],
        rect: [f32; 4],
    ) {
        pass.set_bind_group(0, &self.frame_bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint32);

        self.draw_world(pass, input.seconds, input.pvs);

        // Solid entities, brush and studio alike, go before the
        // translucent ones, which come sorted far to near.
        let solid_end = 1 + input
            .visible
            .iter()
            .take_while(|visible| input.entities[visible.entity].is_opaque())
            .count();
        for (slot, draw) in draws.iter().enumerate().take(solid_end).skip(1) {
            self.draw_entity(pass, slot, draw, input.seconds);
        }

        self.studio.draw(pass, input.studio, rect);
        pass.set_viewport(rect[0], rect[1], rect[2], rect[3], 0.0, 1.0);

        let solid_sprites = input
            .sprites
            .iter()
            .take_while(|sprite| sprite.sort.is_none())
            .count();
        self.sprites.draw(pass, input.sprites, 0..solid_sprites);

        let mut world_bound = false;
        for item in input.translucent {
            match item {
                &Translucent::Brush(visible) => {
                    if !world_bound {
                        pass.set_bind_group(0, &self.frame_bind_group, &[]);
                        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
                        pass.set_index_buffer(
                            self.index_buffer.slice(..),
                            wgpu::IndexFormat::Uint32,
                        );
                        world_bound = true;
                    }
                    // Slot 0 holds the world.
                    let slot = visible + 1;
                    self.draw_entity(pass, slot, &draws[slot], input.seconds);
                }
                Translucent::Sprites(run) => {
                    self.sprites.draw(pass, input.sprites, run.clone());
                    world_bound = false;
                }
            }
        }
        self.particles.draw(pass);
    }

    fn render_inset(&mut self, view: &wgpu::TextureView, input: &FrameInput, rect: [f32; 4]) {
        // The whole of the rectangle must be on the target.
        let size = [self.config.width as f32, self.config.height as f32];
        if rect[0] < 0.0
            || rect[1] < 0.0
            || rect[2] < 1.0
            || rect[3] < 1.0
            || rect[0] + rect[2] > size[0]
            || rect[1] + rect[3] > size[1]
        {
            return;
        }
        let draws = self.upload_scene(input);
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("inset"),
            });
        self.rebuild_pvs_draws(input.pvs);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("inset"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: self.msaa_view.as_ref().unwrap_or(view),
                    depth_slice: None,
                    resolve_target: self.msaa_view.as_ref().map(|_| view),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_viewport(rect[0], rect[1], rect[2], rect[3], 0.0, 1.0);
            pass.set_scissor_rect(
                rect[0] as u32,
                rect[1] as u32,
                rect[2] as u32,
                rect[3] as u32,
            );
            self.draw_scene(&mut pass, input, &draws, rect);
        }
        self.queue.submit([encoder.finish()]);
    }

    /// Saves the next frame shown to the window as a BMP.
    pub fn capture(&mut self, path: std::path::PathBuf) {
        self.capture = Some(path);
    }

    fn save_bmp(
        &self,
        texture: &wgpu::Texture,
        path: &std::path::Path,
    ) -> Result<(), Box<dyn Error>> {
        if !self.config.usage.contains(wgpu::TextureUsages::COPY_SRC) {
            return Err("this GPU cannot read the window back".into());
        }
        let (pixels, [width, height]) =
            read_texture(texture, &self.config, &self.device, &self.queue)?;
        let bgr = matches!(
            self.config.format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        );
        std::fs::write(path, bmp(&pixels, width, height, bgr))?;
        Ok(())
    }

    /// The RGBA texels of the offscreen target, row by row from the top.
    pub fn read_offscreen(&self) -> Result<(Vec<u8>, [u32; 2]), Box<dyn Error>> {
        read_offscreen(&self.target, &self.config, &self.device, &self.queue)
    }

    /// Waits until the GPU has finished every submitted frame.
    pub fn finish(&self) -> Result<(), Box<dyn Error>> {
        self.device.poll(wgpu::PollType::wait_indefinitely())?;
        Ok(())
    }

    fn bake_lightmap(&mut self, encoder: &mut wgpu::CommandEncoder, values: [u32; STYLE_COUNT]) {
        let bake = &mut self.lightmap;
        if bake.built_with == Some(values) {
            return;
        }

        perf::count(Counter::LightmapBakes, 1);
        bake.uniform.values = values;
        self.queue
            .write_buffer(&bake.buffer, 0, bytemuck::bytes_of(&bake.uniform));

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("lightmap"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &bake.target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&bake.pipeline);
        pass.set_bind_group(0, &bake.bind_group, &[]);
        pass.draw(0..3, 0..1);

        bake.built_with = Some(values);
    }

    /// Writes the world's uniform to slot 0 and each visible entity's to
    /// the next slots, and returns the draw list in the same order.
    fn upload_entities(&self, input: &FrameInput) -> Vec<EntityDraw> {
        let mut bytes = vec![0; self.entity_stride * (input.visible.len() + 1)];
        let mut draws = Vec::with_capacity(input.visible.len() + 1);

        let world = EntityUniform {
            transform: Mat4::IDENTITY.to_cols_array(),
            color: [1.0; 4],
            params: [0.0, 0.0, 1.0, WORLD_ALPHA_THRESHOLD],
        };
        bytes[..size_of::<EntityUniform>()].copy_from_slice(bytemuck::bytes_of(&world));
        draws.push(EntityDraw {
            part: 0,
            mode: RenderMode::Normal,
            alternate: false,
        });

        for visible in input.visible {
            let entity = &input.entities[visible.entity];
            let part = visible.entity + 1;
            let uniform = entity_uniform(entity, visible.blend, !self.parts[part].water.is_empty());

            let at = self.entity_stride * draws.len();
            bytes[at..at + size_of::<EntityUniform>()]
                .copy_from_slice(bytemuck::bytes_of(&uniform));
            draws.push(EntityDraw {
                part,
                mode: entity.render.mode,
                alternate: entity.frame != 0.0,
            });
        }

        self.queue.write_buffer(&self.entity_buffer, 0, &bytes);
        draws
    }

    /// Rebuild compacted world indices for the current PVS leaf (once per leaf).
    fn rebuild_pvs_draws(&mut self, pvs: &Pvs) {
        if pvs.shows_all_faces() || self.world_faces.is_empty() {
            self.pvs_built_leaf = None;
            self.pvs_draws.clear();
            return;
        }
        let leaf = pvs.view_leaf();
        if self.pvs_built_leaf == Some(leaf) {
            return;
        }
        self.pvs_built_leaf = Some(leaf);
        self.pvs_draws.clear();

        // Group visible faces by (bucket, texture) so one draw covers many faces.
        use std::collections::BTreeMap;
        let mut groups: BTreeMap<(u8, usize), Vec<u32>> = BTreeMap::new();
        let mut sky = false;
        for face in &self.world_faces {
            if !pvs.face_visible(face.face as usize) {
                continue;
            }
            if matches!(face.bucket, FaceBucket::Sky) {
                sky = true;
                continue;
            }
            let start = face.indices.start as usize;
            let end = face.indices.end as usize;
            let Some(slice) = self.index_buffer_cpu.get(start..end) else {
                continue;
            };
            let key = (
                match face.bucket {
                    FaceBucket::Opaque => 0u8,
                    FaceBucket::Water => 1,
                    FaceBucket::Sky => 2,
                },
                face.texture,
            );
            groups.entry(key).or_default().extend_from_slice(slice);
        }
        if sky {
            self.pvs_draws.push((0, 0..0, FaceBucket::Sky));
        }

        let mut packed = Vec::new();
        for ((bucket_id, texture), indices) in groups {
            let bucket = match bucket_id {
                1 => FaceBucket::Water,
                _ => FaceBucket::Opaque,
            };
            let start = packed.len() as u32;
            packed.extend_from_slice(&indices);
            let range = start..packed.len() as u32;
            self.pvs_draws.push((texture, range, bucket));
        }
        if packed.is_empty() {
            self.pvs_index_buffer = None;
            return;
        }
        self.pvs_index_buffer = Some(self.device.create_buffer_init(
            &wgpu::util::BufferInitDescriptor {
                label: Some("pvs world indices"),
                contents: bytemuck::cast_slice(&packed),
                usage: wgpu::BufferUsages::INDEX,
            },
        ));
    }

    /// The world draws solid surfaces first, so the sky and alpha-tested
    /// surfaces lose their hidden fragments to the depth test early.
    fn draw_world(&self, pass: &mut wgpu::RenderPass, seconds: f32, pvs: &Pvs) {
        let world = &self.parts[0];
        pass.set_bind_group(2, &self.entity_bind_group, &[0]);

        if pvs.shows_all_faces() || self.world_faces.is_empty() || self.pvs_draws.is_empty() {
            let (masked, opaque): (Vec<&Batch>, Vec<&Batch>) = world
                .batches
                .iter()
                .partition(|batch| self.masked_textures[batch.texture]);

            pass.set_pipeline(&self.pipelines[Style::Opaque as usize]);
            self.draw_batches(pass, opaque, seconds, false);
            self.draw_batches(pass, &world.water, seconds, false);

            if let Some(sky) = &self.sky {
                pass.set_pipeline(&sky.pipeline);
                pass.set_bind_group(1, &sky.bind_group, &[]);
                pass.draw_indexed(sky.indices.clone(), 0, 0..1);
            }

            pass.set_pipeline(&self.pipelines[Style::Masked as usize]);
            self.draw_batches(pass, masked, seconds, false);
            return;
        }

        let Some(pvs_indices) = &self.pvs_index_buffer else {
            return;
        };
        pass.set_index_buffer(pvs_indices.slice(..), wgpu::IndexFormat::Uint32);

        pass.set_pipeline(&self.pipelines[Style::Opaque as usize]);
        for (texture, range, bucket) in &self.pvs_draws {
            if !matches!(bucket, FaceBucket::Opaque) || self.masked_textures[*texture] {
                continue;
            }
            let frame = self.animations.frame(*texture, seconds, false);
            pass.set_bind_group(1, &self.texture_bind_groups()[frame], &[]);
            pass.draw_indexed(range.clone(), 0, 0..1);
        }
        for (texture, range, bucket) in &self.pvs_draws {
            if !matches!(bucket, FaceBucket::Water) {
                continue;
            }
            let frame = self.animations.frame(*texture, seconds, false);
            pass.set_bind_group(1, &self.texture_bind_groups()[frame], &[]);
            pass.draw_indexed(range.clone(), 0, 0..1);
        }
        if self
            .pvs_draws
            .iter()
            .any(|(_, _, b)| matches!(b, FaceBucket::Sky))
            && let Some(sky) = &self.sky
        {
            pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            pass.set_pipeline(&sky.pipeline);
            pass.set_bind_group(1, &sky.bind_group, &[]);
            pass.draw_indexed(sky.indices.clone(), 0, 0..1);
            pass.set_index_buffer(pvs_indices.slice(..), wgpu::IndexFormat::Uint32);
        }
        pass.set_pipeline(&self.pipelines[Style::Masked as usize]);
        for (texture, range, bucket) in &self.pvs_draws {
            if !matches!(bucket, FaceBucket::Opaque) || !self.masked_textures[*texture] {
                continue;
            }
            let frame = self.animations.frame(*texture, seconds, false);
            pass.set_bind_group(1, &self.texture_bind_groups()[frame], &[]);
            pass.draw_indexed(range.clone(), 0, 0..1);
        }
        pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
    }

    /// Entities never show the sky box: the engine skips their sky faces.
    fn draw_entity(
        &self,
        pass: &mut wgpu::RenderPass,
        slot: usize,
        draw: &EntityDraw,
        seconds: f32,
    ) {
        let part = &self.parts[draw.part];
        let offset = (slot * self.entity_stride) as u32;
        pass.set_bind_group(2, &self.entity_bind_group, &[offset]);

        let style_of = |batch: &Batch| match draw.mode {
            RenderMode::Normal if self.masked_textures[batch.texture] => Style::Masked,
            RenderMode::Normal => Style::Opaque,
            RenderMode::TransAlpha => Style::Masked,
            RenderMode::TransColor => Style::Color,
            RenderMode::TransTexture | RenderMode::Glow => Style::Blend,
            RenderMode::TransAdd => Style::Add,
        };

        for batch in &part.batches {
            pass.set_pipeline(&self.pipelines[style_of(batch) as usize]);
            self.draw_batches(pass, [batch], seconds, draw.alternate);
        }
        for batch in &part.water {
            pass.set_pipeline(&self.two_sided_pipelines[style_of(batch) as usize]);
            self.draw_batches(pass, [batch], seconds, draw.alternate);
        }
    }

    fn draw_batches<'b>(
        &self,
        pass: &mut wgpu::RenderPass,
        batches: impl IntoIterator<Item = &'b Batch>,
        seconds: f32,
        alternate: bool,
    ) {
        for batch in batches {
            let texture = self.animations.frame(batch.texture, seconds, alternate);
            pass.set_bind_group(1, &self.texture_bind_groups()[texture], &[]);
            pass.draw_indexed(batch.indices.clone(), 0, 0..1);
        }
    }
}

/// Uploads the raw samples and per-texel styles, and sets up the pass that
/// turns them into the lightmap the world samples.
fn create_lightmap_bake(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    atlas: &LightmapAtlas,
    gamma: &GammaTables,
) -> LightmapBake {
    let size = [atlas.width, atlas.height];
    let layers: Vec<&[u8]> = atlas.layers.iter().map(Vec::as_slice).collect();
    let samples = upload_layers(device, queue, "lightmap samples", size, &layers);

    let styles = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("lightmap styles"),
            size: wgpu::Extent3d {
                width: atlas.width,
                height: atlas.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        bytemuck::cast_slice(&atlas.texel_styles),
    );
    let styles = styles.create_view(&Default::default());

    let target = device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("lightmap"),
            size: wgpu::Extent3d {
                width: atlas.width,
                height: atlas.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TEXTURE_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&Default::default());

    let uniform = BakeUniform {
        values: [0; STYLE_COUNT],
        scale: [gamma.light_scale, 0, 0, 0],
        table: gamma.light.map(u32::from),
    };
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("lightmap bake"),
        size: size_of::<BakeUniform>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("lightmap bake"),
        entries: &[
            array_texture_layout_entry(0),
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Uint,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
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
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("lightmap bake"),
        layout: &layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&samples),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&styles),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: buffer.as_entire_binding(),
            },
        ],
    });

    let shader = device.create_shader_module(wgpu::include_wgsl!("lightmap.wgsl"));
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("lightmap bake"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("lightmap bake"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_bake"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_bake"),
            compilation_options: Default::default(),
            targets: &[Some(TEXTURE_FORMAT.into())],
        }),
        multiview_mask: None,
        cache: None,
    });

    LightmapBake {
        pipeline,
        bind_group,
        buffer,
        target,
        uniform,
        built_with: None,
    }
}

/// The engine's `R_SetRenderMode` and `R_HasLightmap` for one brush
/// entity, as uniform values.
fn entity_uniform(entity: &BrushEntity, blend: f32, is_liquid: bool) -> EntityUniform {
    let [red, green, blue] = entity
        .render
        .color
        .map(|channel| f32::from(channel) / 255.0);
    let (color, lightmaps, threshold) = match entity.render.mode {
        RenderMode::Normal => ([1.0; 4], true, WORLD_ALPHA_THRESHOLD),
        RenderMode::TransAlpha => ([1.0; 4], true, TRANS_ALPHA_THRESHOLD),
        // Uses the raw amount, not the blend of render effects.
        RenderMode::TransColor => (
            [red, green, blue, entity.render.amount as f32 / 255.0],
            false,
            0.0,
        ),
        RenderMode::TransTexture => ([1.0, 1.0, 1.0, blend], is_liquid, 0.0),
        RenderMode::Glow => ([1.0, 1.0, 1.0, blend], false, 0.0),
        RenderMode::TransAdd => ([blend, blend, blend, 1.0], false, 0.0),
    };

    EntityUniform {
        transform: entity.transform().to_cols_array(),
        color,
        params: [
            entity.wave_height,
            entity.conveyor_speed(),
            if lightmaps { 1.0 } else { 0.0 },
            threshold,
        ],
    }
}

/// The six sky sides as layers of one array texture, in `SkyBox` order.
fn create_sky_bind_group(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sky: &SkyBox,
) -> wgpu::BindGroup {
    let layers: Vec<&[u8]> = sky.layers.iter().map(Vec::as_slice).collect();
    let view = upload_layers(device, queue, &sky.name, [sky.size, sky.size], &layers);
    // Clamped, so the edges of neighbouring sides meet without a seam.
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("sky"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });

    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sky"),
        layout,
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
    })
}

/// Uploads equally sized RGBA images as the layers of one array texture.
fn upload_layers(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    [width, height]: [u32; 2],
    layers: &[&[u8]],
) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: layers.len() as u32,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TEXTURE_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2Array),
    });

    for (layer, pixels) in layers.iter().enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: layer as u32,
                },
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }

    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

fn create_msaa_view(
    device: &wgpu::Device,
    config: &wgpu::SurfaceConfiguration,
    samples: u32,
) -> Option<wgpu::TextureView> {
    (samples > 1).then(|| {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("multisampled colour"),
                size: wgpu::Extent3d {
                    width: config.width,
                    height: config.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format: config.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default())
    })
}

fn create_depth_view(
    device: &wgpu::Device,
    config: &wgpu::SurfaceConfiguration,
    samples: u32,
) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("depth"),
        size: wgpu::Extent3d {
            width: config.width,
            height: config.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });

    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

fn texture_layout_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn array_texture_layout_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    let mut entry = texture_layout_entry(binding);
    entry.ty = wgpu::BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Float { filterable: true },
        view_dimension: wgpu::TextureViewDimension::D2Array,
        multisampled: false,
    };
    entry
}

fn sampler_layout_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

/// Uploads an RGBA texture with the given mip levels, largest first. GoldSrc
/// textures carry their own four levels instead of having them generated.
fn upload_levels(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    [width, height]: [u32; 2],
    levels: &[&[u8]],
) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: levels.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TEXTURE_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });

    for (level, pixels) in levels.iter().enumerate() {
        let width = width >> level;
        let height = height >> level;

        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }

    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// Fixed-function state of one world pipeline.
struct PipelineSpec {
    entries: [&'static str; 2],
    blend: Option<wgpu::BlendState>,
    depth_write: bool,
    cull_mode: Option<wgpu::Face>,
}

impl PipelineSpec {
    fn for_style(style: Style, cull_mode: Option<wgpu::Face>) -> Self {
        let additive = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let (fragment, blend, depth_write) = match style {
            Style::Opaque => ("fs_main", None, true),
            Style::Masked => ("fs_masked", None, true),
            Style::Color => ("fs_color", Some(wgpu::BlendState::ALPHA_BLENDING), true),
            Style::Blend => ("fs_main", Some(wgpu::BlendState::ALPHA_BLENDING), false),
            Style::Add => (
                "fs_main",
                Some(wgpu::BlendState {
                    color: additive,
                    alpha: additive,
                }),
                false,
            ),
        };

        PipelineSpec {
            entries: ["vs_main", fragment],
            blend,
            depth_write,
            cull_mode,
        }
    }
}

fn create_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    color_format: wgpu::TextureFormat,
    spec: PipelineSpec,
    samples: u32,
) -> wgpu::RenderPipeline {
    let [vertex_entry, fragment_entry] = spec.entries;

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(fragment_entry),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(vertex_entry),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![
                    0 => Float32x3,
                    1 => Float32x2,
                    2 => Float32x2,
                    3 => Uint32,
                    4 => Float32,
                ],
            })],
        },
        primitive: wgpu::PrimitiveState {
            // BSP faces run clockwise seen from their visible side.
            front_face: wgpu::FrontFace::Cw,
            cull_mode: spec.cull_mode,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(spec.depth_write),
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
            entry_point: Some(fragment_entry),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: color_format,
                blend: spec.blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

pub fn set_vsync(
    target: &Target,
    device: &wgpu::Device,
    config: &mut wgpu::SurfaceConfiguration,
    enabled: bool,
) {
    let mode = if enabled {
        wgpu::PresentMode::AutoVsync
    } else {
        wgpu::PresentMode::AutoNoVsync
    };
    if let Target::Surface(surface) = target
        && config.present_mode != mode
    {
        config.present_mode = mode;
        surface.configure(device, config);
    }
}
