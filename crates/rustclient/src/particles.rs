//! Particles: specks of dust and streaking sparks, made as the engine's
//! `R_BulletImpactParticles`, `R_SparkStreaks` and `R_StreakSplash` make
//! them, falling with gravity and drawn as small quads facing the view.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

use crate::render_fx::FxRandom;
use crate::temp_entities::Palette;

/// `gTracerColors`: the colors of streaks by index. Index 4 is the
/// default tracer color of `tracerred`, `tracergreen` and `tracerblue`.
const TRACER_COLORS: [[u8; 3]; 6] = [
    [255, 255, 255],
    [255, 0, 0],
    [0, 255, 0],
    [0, 0, 255],
    [204, 204, 102],
    [255, 167, 17],
];
/// `tracerlength`: a streak trails this share of a tenth of a second of
/// its motion.
const TRACER_LENGTH: f32 = 0.8;
const TRACER_WIDTH: f32 = 0.8;
/// Beyond this distance a bullet hit raises the fewest specks.
const IMPACT_DISTANCE: f32 = 1000.0;
/// The life of a speck of dust.
const SPECK_LIFE: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Particle {
    origin: Vec3,
    velocity: Vec3,
    color: [u8; 3],
    die: f32,
    /// Drawn as a streak along its motion instead of a speck.
    tracer: bool,
}

#[derive(Default)]
pub struct Particles {
    particles: Vec<Particle>,
    random: FxRandom,
    stepped_at: Option<f32>,
}

impl Particles {
    /// `R_BulletImpactParticles`: two sparks and a puff of specks, more
    /// of them the closer the hit is to `eye`.
    pub fn bullet_impact(&mut self, point: Vec3, eye: Vec3, palette: &Palette, time: f32) {
        let distance = (point - eye).length().min(IMPACT_DISTANCE);
        let quantity = (((IMPACT_DISTANCE - distance) / 100.0) as i32).max(1);
        let color = 3 - (30 * quantity) / 100;
        self.spark_streaks(point, 2, -200.0, 200.0, time);
        for _ in 0..quantity * 4 {
            let velocity = Vec3::new(
                self.random.float(-1.0, 1.0),
                self.random.float(-1.0, 1.0),
                self.random.float(-1.0, 1.0),
            ) * self.random.float(50.0, 100.0);
            let shade = (3 - color).clamp(0, 255) as usize;
            self.particles.push(Particle {
                origin: point,
                velocity,
                color: palette[shade],
                die: time + SPECK_LIFE,
                tracer: false,
            });
        }
    }

    /// `R_SparkStreaks`: `count` orange streaks flying any way.
    pub fn spark_streaks(&mut self, point: Vec3, count: u32, low: f32, high: f32, time: f32) {
        for _ in 0..count {
            let velocity = Vec3::new(
                self.random.float(low, high),
                self.random.float(low, high),
                self.random.float(low, high),
            );
            let life = self.random.float(0.1, 0.5);
            self.particles.push(Particle {
                origin: point,
                velocity,
                color: TRACER_COLORS[5],
                die: time + life,
                tracer: true,
            });
        }
    }

    /// `R_StreakSplash`: `count` streaks thrown along `direction` at
    /// `speed`, each scattered by up to `low..high` on every axis.
    #[allow(clippy::too_many_arguments)]
    pub fn streak_splash(
        &mut self,
        point: Vec3,
        direction: Vec3,
        color: usize,
        count: i32,
        speed: f32,
        low: f32,
        high: f32,
        time: f32,
    ) {
        let base = direction * speed;
        for _ in 0..count {
            let scatter = Vec3::new(
                self.random.float(low, high),
                self.random.float(low, high),
                self.random.float(low, high),
            );
            let life = self.random.float(0.1, 0.5);
            self.particles.push(Particle {
                origin: point,
                velocity: base + scatter,
                color: TRACER_COLORS[color.min(TRACER_COLORS.len() - 1)],
                die: time + life,
                tracer: true,
            });
        }
    }

    pub fn blood(&mut self, point: Vec3, direction: Vec3, amount: i32, color: [u8; 3], time: f32) {
        let speed = amount as f32 * 2.0;
        for _ in 0..amount.clamp(0, 96) {
            let scatter = Vec3::new(
                self.random.float(-0.3, 0.3),
                self.random.float(-0.3, 0.3),
                self.random.float(-0.2, 0.4),
            );
            self.particles.push(Particle {
                origin: point,
                velocity: (direction + scatter) * self.random.float(speed * 0.25, speed),
                color,
                die: time + self.random.float(0.2, 0.65),
                tracer: false,
            });
        }
    }

    /// Moves everything on to `time`, falling with `gravity`.
    pub fn step(&mut self, time: f32, gravity: f32) {
        let elapsed = self
            .stepped_at
            .map_or(0.0, |at| (time - at).clamp(0.0, 0.1));
        self.stepped_at = Some(time);
        self.particles.retain(|particle| particle.die > time);
        for particle in &mut self.particles {
            particle.origin += particle.velocity * elapsed;
            // `pt_grav`.
            particle.velocity.z -= gravity * elapsed;
        }
    }

    /// The triangles of every particle seen from `eye` with `right` and
    /// `up` the view's axes.
    pub fn vertices(&self, eye: Vec3, forward: Vec3, right: Vec3, up: Vec3) -> Vec<ParticleVertex> {
        let mut vertices = Vec::with_capacity(self.particles.len() * 6);
        for particle in &self.particles {
            let color = particle.color.map(|channel| f32::from(channel) / 255.0);
            let color = [color[0], color[1], color[2], 1.0];
            let corners = if particle.tracer {
                // A streak from where it was a moment ago to where it is.
                let tail = particle.origin - particle.velocity * (TRACER_LENGTH * 0.1);
                let along = particle.origin - tail;
                let side = along.cross(particle.origin - eye).normalize_or_zero() * TRACER_WIDTH;
                [
                    tail - side,
                    tail + side,
                    particle.origin + side,
                    particle.origin - side,
                ]
            } else {
                // The engine grows specks with distance so they stay
                // visible.
                let depth = (particle.origin - eye).dot(forward);
                let scale = if depth < 20.0 {
                    1.0
                } else {
                    1.0 + depth * 0.004
                };
                let half = 0.75 * scale;
                let (r, u) = (right * half, up * half);
                [
                    particle.origin - r - u,
                    particle.origin + r - u,
                    particle.origin + r + u,
                    particle.origin - r + u,
                ]
            };
            for corner in [0, 1, 2, 0, 2, 3] {
                vertices.push(ParticleVertex {
                    position: corners[corner].to_array(),
                    color,
                });
            }
        }
        vertices
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct ParticleVertex {
    position: [f32; 3],
    color: [f32; 4],
}

const SHADER: &str = "
struct Frame { view_projection: mat4x4<f32> }
@group(0) @binding(0) var<uniform> frame: Frame;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
}

@vertex
fn vs_main(@location(0) position: vec3<f32>, @location(1) color: vec4<f32>) -> Out {
    var out: Out;
    out.position = frame.view_projection * vec4<f32>(position, 1.0);
    out.color = color;
    return out;
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    return in.color;
}
";

pub struct ParticleRenderer {
    pipeline: wgpu::RenderPipeline,
    frame_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    vertices: Option<wgpu::Buffer>,
    vertex_count: u32,
}

impl ParticleRenderer {
    pub fn new(
        device: &wgpu::Device,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("particles"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let frame_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("particle frame"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("particles"),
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
            label: Some("particles"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: frame_buffer.as_entire_binding(),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("particles"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("particles"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<ParticleVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4],
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_format,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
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
        ParticleRenderer {
            pipeline,
            frame_buffer,
            bind_group,
            vertices: None,
            vertex_count: 0,
        }
    }

    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view_projection: Mat4,
        vertices: &[ParticleVertex],
    ) {
        queue.write_buffer(
            &self.frame_buffer,
            0,
            bytemuck::cast_slice(&view_projection.to_cols_array()),
        );
        self.vertex_count = vertices.len() as u32;
        self.vertices = (!vertices.is_empty()).then(|| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("particles"),
                contents: bytemuck::cast_slice(vertices),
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
    use crate::temp_entities::read_palette;

    #[test]
    fn near_hits_raise_more_specks_and_all_fade() {
        let palette = read_palette(None);
        let mut near = Particles::default();
        near.bullet_impact(Vec3::ZERO, Vec3::new(50.0, 0.0, 0.0), &palette, 0.0);
        let mut far = Particles::default();
        far.bullet_impact(Vec3::ZERO, Vec3::new(5000.0, 0.0, 0.0), &palette, 0.0);
        assert!(near.particles.len() > far.particles.len());
        assert_eq!(far.particles.len(), 2 + 4);

        near.step(0.0, 800.0);
        near.step(0.6, 800.0);
        assert!(near.particles.is_empty());
    }
}
