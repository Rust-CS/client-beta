//! Particles: specks of dust and streaking sparks, made as the engine's
//! `R_BulletImpactParticles`, `R_SparkStreaks` and `R_StreakSplash` make
//! them, falling with gravity and drawn as small quads facing the view.

use std::collections::VecDeque;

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
    // `tracerred/green/blue` at `traceralpha` 0.5.
    [102, 102, 51],
    [255, 167, 17],
];
/// `tracerlength`: a streak trails this share of a tenth of a second of
/// its motion.
const TRACER_LENGTH: f32 = 0.8;
const TRACER_WIDTH: f32 = 0.8;
/// Cap on live particles (≥2× GoldSrc 4096); oldest are dropped on overflow.
const MAX_PARTICLES: usize = 8192;
/// Beyond this distance a bullet hit raises the fewest specks.
const IMPACT_DISTANCE: f32 = 1000.0;
/// Flakes of snow a second.
const SNOW_RATE: f32 = 150.0 / 0.7;
/// The stock flake: how long it falls and how long it lies where it landed.
/// Its size and brightness are set by eye against the stock client, faint and
/// reached in a third of a second.
const SNOW_LIFE: f32 = 3.0;
const SNOW_REST: f32 = 0.5;
const SNOW_ALPHA: f32 = 0.65;
const SNOW_FADE_IN: f32 = 0.3;
/// The wind's largest speed along each axis.
const WIND: f32 = 80.0;
/// The longest time between frames that weather makes up for.
const MAX_WEATHER_STEP: f32 = 0.1;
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
    /// An impact spark: the share of its velocity the streak reaches
    /// ahead, fading as it dies.
    spark: Option<f32>,
    flake: Option<Flake>,
    /// Keeps its velocity: gravity leaves it alone.
    weightless: bool,
}

/// A snowflake: it glows faintly, sways and comes to rest where it lands.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Flake {
    born: f32,
    lands: f32,
    /// Half the width of its quad.
    half: f32,
    sways: bool,
    phase: f32,
}

pub struct Particles {
    particles: VecDeque<Particle>,
    random: FxRandom,
    stepped_at: Option<f32>,
    /// When it last rained or snowed, and the share of a drop still due.
    weather_at: Option<f32>,
    weather_due: f32,
    /// `cl_weather`: how much of the stock rain and snow falls, 0 to 3.
    pub weather_amount: f32,
    /// Where the weather last fell around, to lead a moving player.
    weather_eye: Vec3,
    wind: Vec3,
    wind_until: f32,
}

impl Default for Particles {
    fn default() -> Self {
        Self {
            particles: VecDeque::with_capacity(MAX_PARTICLES.min(1024)),
            random: FxRandom::default(),
            stepped_at: None,
            weather_at: None,
            weather_due: 0.0,
            weather_amount: 1.0,
            weather_eye: Vec3::ZERO,
            wind: Vec3::ZERO,
            wind_until: f32::MIN,
        }
    }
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
            self.push(Particle {
                origin: point,
                velocity,
                color: palette[shade],
                die: time + SPECK_LIFE,
                tracer: false,
                spark: None,
                flake: None,
                weightless: false,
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
            self.push(Particle {
                origin: point,
                velocity,
                color: TRACER_COLORS[5],
                die: time + life,
                tracer: true,
                spark: Some(0.5),
                flake: None,
                weightless: false,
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
            // One number for all three axes.
            let scatter = Vec3::splat(self.random.float(low, high));
            let life = self.random.float(0.1, 0.5);
            self.push(Particle {
                origin: point,
                velocity: base + scatter,
                color: TRACER_COLORS[color.min(TRACER_COLORS.len() - 1)],
                die: time + life,
                tracer: true,
                spark: Some(1.0),
                flake: None,
                weightless: false,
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
            let velocity = (direction + scatter) * self.random.float(speed * 0.25, speed);
            let die = time + self.random.float(0.2, 0.65);
            self.push(Particle {
                origin: point,
                velocity,
                color,
                die,
                tracer: false,
                spark: None,
                flake: None,
                weightless: false,
            });
        }
    }

    /// `R_TracerEffect`: a streak from `start` toward `end`.
    pub fn tracer(&mut self, start: Vec3, end: Vec3, time: f32) {
        let dir = end - start;
        let len = dir.length();
        if len < 1e-3 {
            return;
        }
        let dir = dir / len;
        let speed = 6000.0_f32.max(3.0);
        let offset = self.random.float(-10.0, 9.0);
        self.push(Particle {
            origin: start + dir * offset,
            velocity: dir * speed,
            color: TRACER_COLORS[4],
            die: time + (len / speed).max(0.05),
            tracer: true,
            spark: None,
            flake: None,
            weightless: false,
        });
    }

    /// `R_UserTracerParticle`: a streak with an explicit velocity and life.
    pub fn user_tracer(
        &mut self,
        origin: Vec3,
        velocity: Vec3,
        life: f32,
        color: usize,
        time: f32,
    ) {
        self.push(Particle {
            origin,
            velocity,
            color: TRACER_COLORS[color.min(TRACER_COLORS.len() - 1)],
            die: time + life.max(0.05),
            tracer: true,
            spark: None,
            flake: None,
            weightless: false,
        });
    }

    /// `TE_GUNSHOT` / `R_RunParticleEffect`: a small puff of specks.
    pub fn gunshot(&mut self, point: Vec3, palette: &Palette, time: f32) {
        for _ in 0..20 {
            let velocity = Vec3::new(
                self.random.float(-1.0, 1.0),
                self.random.float(-1.0, 1.0),
                self.random.float(-1.0, 1.0),
            ) * self.random.float(50.0, 100.0);
            self.push(Particle {
                origin: point,
                velocity,
                color: palette[0],
                die: time + SPECK_LIFE,
                tracer: false,
                spark: None,
                flake: None,
                weightless: false,
            });
        }
        self.spark_streaks(point, 3, -100.0, 100.0, time);
    }

    /// `TE_SPARKS` / `R_SparkShower`: a burst of orange streaks.
    pub fn sparks(&mut self, point: Vec3, time: f32) {
        self.spark_streaks(point, 8, -300.0, 300.0, time);
    }

    /// CS `ReceiveW` snow (`2`) around the view; rain is `rain::Rain`.
    /// `land` takes a flake's start and velocity, and says after how many
    /// seconds it meets the world, or `None` where there is no sky above.
    pub fn weather(
        &mut self,
        eye: Vec3,
        kind: u8,
        time: f32,
        land: impl Fn(Vec3, Vec3) -> Option<f32>,
    ) {
        let elapsed = self
            .weather_at
            .replace(time)
            .map_or(0.0, |at| (time - at).clamp(0.0, MAX_WEATHER_STEP));
        let rate = if kind == 2 { SNOW_RATE } else { 0.0 };
        // As far ahead as the player moves in a second.
        let moved = eye - std::mem::replace(&mut self.weather_eye, eye);
        let lead = if elapsed > 0.0 && moved.length() < 100.0 {
            (moved / elapsed).clamp_length_max(1000.0)
        } else {
            Vec3::ZERO
        };
        self.weather_due += rate * self.weather_amount * elapsed;
        let count = self.weather_due as u32;
        self.weather_due -= count as f32;
        if kind == 2 {
            if time >= self.wind_until {
                self.wind = Vec3::new(
                    self.random.float(-WIND, WIND),
                    self.random.float(-WIND, WIND),
                    0.0,
                );
                self.wind_until = time + self.random.float(15.0, 30.0);
            }
            for _ in 0..count {
                let origin = eye
                    + lead
                    + Vec3::new(
                        self.random.float(-300.0, 300.0),
                        self.random.float(-300.0, 300.0),
                        36.0 + self.random.float(100.0, 300.0),
                    );
                let mut velocity = Vec3::new(
                    self.wind.x / self.random.float(1.0, 2.0),
                    self.wind.y / self.random.float(1.0, 2.0),
                    self.random.float(-200.0, -100.0),
                );
                match self.random.long(0, 9) {
                    0 => {
                        velocity.x *= 0.5;
                        velocity.y *= 0.5;
                    }
                    1 => velocity.z = -65.0,
                    2 => velocity.z = -75.0,
                    _ => {}
                }
                let flake = Flake {
                    born: time,
                    lands: 0.0,
                    half: self.random.float(1.5, 1.9),
                    sways: self.random.long(0, 1) == 1,
                    phase: self.random.float(0.0, std::f32::consts::TAU),
                };
                let Some(fall) = land(origin, velocity) else {
                    continue;
                };
                let lands = time + fall.min(SNOW_LIFE);
                let die = if fall < SNOW_LIFE {
                    lands + SNOW_REST
                } else {
                    lands
                };
                self.push(Particle {
                    origin,
                    velocity,
                    color: [190, 190, 200],
                    die,
                    tracer: false,
                    spark: None,
                    flake: Some(Flake { lands, ..flake }),
                    weightless: false,
                });
            }
        }
    }

    /// `R_ParticleBurst`: colored specks flying out from `origin`.
    pub fn particle_burst(
        &mut self,
        origin: Vec3,
        size: f32,
        color: usize,
        life: f32,
        palette: &Palette,
        time: f32,
    ) {
        let life = life.max(0.1);
        let shade = color.min(255);
        for _ in 0..64 {
            let dest = origin
                + Vec3::new(
                    self.random.float(-size, size),
                    self.random.float(-size, size),
                    self.random.float(-size, size),
                );
            let dir = dest - origin;
            let dist = dir.length();
            let velocity = if dist > 1e-3 {
                dir * (1.0 / life)
            } else {
                Vec3::ZERO
            };
            let tint = (shade + self.random.long(0, 10) as usize).min(255);
            let die = time + life + self.random.float(-0.5, 0.5);
            self.push(Particle {
                origin,
                velocity,
                color: palette[tint],
                die,
                tracer: false,
                spark: None,
                flake: None,
                weightless: false,
            });
        }
    }

    /// `R_LavaSplash`: a rising column of warm-colored specks.
    pub fn lava_splash(&mut self, org: Vec3, palette: &Palette, time: f32) {
        for i in (-8..8).step_by(2) {
            for j in (-8..8).step_by(2) {
                let dir = Vec3::new(
                    j as f32 * 8.0 + self.random.float(0.0, 7.0),
                    i as f32 * 8.0 + self.random.float(0.0, 7.0),
                    256.0,
                );
                let origin = org + Vec3::new(dir.x, dir.y, self.random.float(0.0, 63.0));
                let velocity = dir.normalize_or_zero() * self.random.float(50.0, 113.0);
                let color = palette[self.random.long(224, 231) as usize];
                let die = time + self.random.float(2.0, 2.62);
                self.push(Particle {
                    origin,
                    velocity,
                    color,
                    die,
                    tracer: false,
                    spark: None,
                    flake: None,
                    weightless: false,
                });
            }
        }
    }

    /// `R_TeleportSplash`: a cloud of light-colored specks around `org`.
    pub fn teleport_splash(&mut self, org: Vec3, palette: &Palette, time: f32) {
        for i in (-16..16).step_by(8) {
            for j in (-16..16).step_by(8) {
                for k in (-24..32).step_by(8) {
                    let dir = Vec3::new(j as f32 * 8.0, i as f32 * 8.0, k as f32 * 8.0);
                    let origin = org
                        + Vec3::new(
                            i as f32 + self.random.float(0.0, 3.0),
                            j as f32 + self.random.float(0.0, 3.0),
                            k as f32 + self.random.float(0.0, 3.0),
                        );
                    let velocity = dir.normalize_or_zero() * self.random.float(50.0, 113.0);
                    let color = palette[self.random.long(7, 14) as usize];
                    let die = time + self.random.float(0.2, 0.34);
                    self.push(Particle {
                        origin,
                        velocity,
                        color,
                        die,
                        tracer: false,
                        spark: None,
                        flake: None,
                        weightless: false,
                    });
                }
            }
        }
    }

    /// `R_BlobExplosion` / `TE_TAREXPLOSION`.
    pub fn tar_explosion(&mut self, org: Vec3, palette: &Palette, time: f32) {
        for i in 0..128 {
            let color = if i & 1 == 0 {
                self.random.long(66, 71)
            } else {
                self.random.long(150, 155)
            } as usize;
            let origin = org
                + Vec3::new(
                    self.random.float(-16.0, 16.0),
                    self.random.float(-16.0, 16.0),
                    self.random.float(-16.0, 16.0),
                );
            let velocity = Vec3::new(
                self.random.float(-256.0, 256.0),
                self.random.float(-256.0, 256.0),
                self.random.float(-256.0, 256.0),
            );
            let die = time + self.random.float(1.0, 1.4);
            self.push(Particle {
                origin,
                velocity,
                color: palette[color],
                die,
                tracer: false,
                spark: None,
                flake: None,
                weightless: false,
            });
        }
    }

    /// `R_ParticleExplosion2` / `TE_EXPLOSION2`.
    pub fn explosion2(
        &mut self,
        org: Vec3,
        color_start: u8,
        color_length: i32,
        palette: &Palette,
        time: f32,
    ) {
        let length = color_length.max(1) as usize;
        for i in 0..128 {
            let color = (usize::from(color_start) + i % length).min(255);
            let origin = org
                + Vec3::new(
                    self.random.float(-16.0, 16.0),
                    self.random.float(-16.0, 16.0),
                    self.random.float(-16.0, 16.0),
                );
            let velocity = Vec3::new(
                self.random.float(-256.0, 256.0),
                self.random.float(-256.0, 256.0),
                self.random.float(-256.0, 256.0),
            );
            self.push(Particle {
                origin,
                velocity,
                color: palette[color],
                die: time + 0.3,
                tracer: false,
                spark: None,
                flake: None,
                weightless: false,
            });
        }
    }

    /// `R_Implosion`: tracers converging on `end`.
    pub fn implosion(&mut self, end: Vec3, radius: f32, count: i32, life: f32, time: f32) {
        let life = life.max(0.1);
        let dist = radius / 100.0;
        let factor = -1.0 / life;
        for _ in 0..count.clamp(0, 128) {
            let temp = Vec3::new(
                dist * self.random.float(-100.0, 100.0),
                dist * self.random.float(-100.0, 100.0),
                dist * self.random.float(0.0, 100.0),
            );
            self.push(Particle {
                origin: end + temp,
                velocity: temp * factor,
                color: TRACER_COLORS[4],
                die: time + life,
                tracer: true,
                spark: None,
                flake: None,
                weightless: false,
            });
        }
    }

    /// Best-effort `TE_MULTI_GUNSHOT`: one gunshot puff per pellet.
    pub fn multi_gunshot(
        &mut self,
        origin: Vec3,
        dir: Vec3,
        noise: Vec3,
        count: i32,
        palette: &Palette,
        time: f32,
    ) {
        let forward = dir.normalize_or_zero();
        let right = if forward.cross(Vec3::Z).length_squared() > 1e-6 {
            forward.cross(Vec3::Z).normalize()
        } else {
            forward.cross(Vec3::X).normalize_or_zero()
        };
        let up = right.cross(forward);
        for _ in 0..count.clamp(0, 32) {
            let (x, y) = loop {
                let x = self.random.float(-0.5, 0.5) + self.random.float(-0.5, 0.5);
                let y = self.random.float(-0.5, 0.5) + self.random.float(-0.5, 0.5);
                if x * x + y * y <= 1.0 {
                    break (x, y);
                }
            };
            let shot = (forward + right * (noise.x * x) + up * (noise.y * y)).normalize_or_zero();
            let point = origin + shot * self.random.float(32.0, 128.0);
            self.gunshot(point, palette, time);
        }
    }

    /// A still speck that stays for `life` seconds.
    fn dot(&mut self, origin: Vec3, color: [u8; 3], die: f32) {
        self.push(Particle {
            origin,
            velocity: Vec3::ZERO,
            color,
            die,
            tracer: false,
            spark: None,
            flake: None,
            weightless: true,
        });
    }

    /// `R_ParticleLine` / `R_ShowLine`: specks `gap` units apart.
    pub fn line(&mut self, start: Vec3, end: Vec3, gap: f32, color: [u8; 3], die: f32) {
        let length = (end - start).length();
        let step = (end - start).normalize_or_zero() * gap;
        for index in 0..=(length / gap) as u32 {
            self.dot(start + step * index as f32, color, die);
        }
    }

    /// `R_ParticleBox`: the twelve edges of a box.
    pub fn outline(&mut self, a: Vec3, b: Vec3, color: [u8; 3], die: f32) {
        let corner = |bits: u32| {
            Vec3::new(
                if bits & 1 == 0 { a.x } else { b.x },
                if bits & 2 == 0 { a.y } else { b.y },
                if bits & 4 == 0 { a.z } else { b.z },
            )
        };
        for from in 0..8 {
            for axis in [1, 2, 4] {
                if from & axis == 0 {
                    self.line(corner(from), corner(from | axis), 2.0, color, die);
                }
            }
        }
    }

    /// `R_LargeFunnel`: a grid of specks rushing into `point`, or out of it.
    pub fn funnel(&mut self, point: Vec3, reverse: bool, color: [u8; 3], time: f32) {
        for x in -8..8 {
            for y in -8..8 {
                let far = point
                    + Vec3::new(
                        x as f32 * 32.0,
                        y as f32 * 32.0,
                        self.random.float(100.0, 800.0),
                    );
                let (origin, to) = if reverse { (point, far) } else { (far, point) };
                let distance = (to - origin).length();
                let speed = (far.z / 8.0).max(64.0) + self.random.float(64.0, 128.0);
                self.push(Particle {
                    origin,
                    velocity: (to - origin).normalize_or_zero() * speed,
                    color,
                    die: time + distance / speed,
                    tracer: false,
                    spark: None,
                    flake: None,
                    weightless: true,
                });
            }
        }
    }

    fn push(&mut self, particle: Particle) {
        if self.particles.len() >= MAX_PARTICLES {
            self.particles.pop_front();
        }
        self.particles.push_back(particle);
    }

    /// Moves everything on to `time`, falling with `gravity`; a flake that
    /// drifts where `open` says no weather reaches, under a roof or into a
    /// wall, is gone.
    pub fn step(&mut self, time: f32, gravity: f32, open: impl Fn(Vec3) -> bool) {
        let elapsed = self
            .stepped_at
            .map_or(0.0, |at| (time - at).clamp(0.0, 0.1));
        self.stepped_at = Some(time);
        self.particles.retain(|particle| particle.die > time);
        for particle in &mut self.particles {
            if let Some(flake) = &mut particle.flake {
                if time < flake.lands {
                    let mut next = particle.origin + particle.velocity * elapsed;
                    if flake.sways {
                        next.x += (time * 5.0 + flake.phase).sin() * 60.0 * elapsed;
                    }
                    if open(next) {
                        particle.origin = next;
                    } else {
                        particle.die = time;
                    }
                }
                continue;
            }
            particle.origin += particle.velocity * elapsed;
            // `pt_grav`.
            if particle.weightless {
                continue;
            }
            particle.velocity.z -= gravity * elapsed;
            if particle.spark.is_some() {
                let drag = 1.0 - elapsed * 0.9;
                particle.velocity.x *= drag;
                particle.velocity.y *= drag;
            }
        }
    }

    /// The triangles of every particle seen from `eye` with `right` and
    /// `up` the view's axes.
    pub fn vertices(&self, eye: Vec3, forward: Vec3, right: Vec3, up: Vec3) -> Vec<ParticleVertex> {
        let now = self.stepped_at.unwrap_or(0.0);
        let mut vertices = Vec::with_capacity(self.particles.len() * 6);
        for particle in &self.particles {
            let color = particle.color.map(|channel| f32::from(channel) / 255.0);
            let left = (particle.die - now).max(0.0);
            let (corners, uvs, alpha, additive) = if particle.tracer {
                let (tail, head, width, alpha) = match particle.spark {
                    Some(reach) => {
                        let ahead = particle.velocity * (reach * left.min(0.1));
                        let alpha = (left * 2.0).min(1.0);
                        (particle.origin, particle.origin + ahead, 0.5, alpha)
                    }
                    // A streak from where it was a moment ago to where it is.
                    None => {
                        let behind = particle.velocity * (TRACER_LENGTH * 0.1);
                        (particle.origin - behind, particle.origin, TRACER_WIDTH, 1.0)
                    }
                };
                let side = (head - tail).cross(head - eye).normalize_or_zero() * width;
                (
                    [tail - side, tail + side, head + side, head - side],
                    // Soft across, solid along.
                    [[-1.0, 0.0], [1.0, 0.0], [1.0, 0.0], [-1.0, 0.0]],
                    alpha,
                    1.0,
                )
            } else if let Some(flake) = particle.flake {
                let (r, u) = (right * flake.half, up * flake.half);
                let shown = ((now - flake.born) / SNOW_FADE_IN).clamp(0.0, 1.0);
                (
                    [
                        particle.origin - r - u,
                        particle.origin + r - u,
                        particle.origin + r + u,
                        particle.origin - r + u,
                    ],
                    [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]],
                    SNOW_ALPHA * shown,
                    // Added, and soft all the way as `snowflake.spr` is.
                    2.0,
                )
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
                (
                    [
                        particle.origin - r - u,
                        particle.origin + r - u,
                        particle.origin + r + u,
                        particle.origin - r + u,
                    ],
                    [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]],
                    (left * 16.0).min(1.0),
                    0.0,
                )
            };
            for corner in [0, 1, 2, 0, 2, 3] {
                vertices.push(ParticleVertex {
                    position: corners[corner].to_array(),
                    color: [color[0], color[1], color[2], alpha],
                    uv: uvs[corner],
                    additive,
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
    /// From the middle of the dot, one at its rim.
    uv: [f32; 2],
    additive: f32,
}

const SHADER: &str = "
struct Frame { view_projection: mat4x4<f32> }
@group(0) @binding(0) var<uniform> frame: Frame;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) additive: f32,
}

@vertex
fn vs_main(
    @location(0) position: vec3<f32>,
    @location(1) color: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) additive: f32,
) -> Out {
    var out: Out;
    out.position = frame.view_projection * vec4<f32>(position, 1.0);
    out.color = color;
    out.uv = uv;
    out.additive = additive;
    return out;
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    // A round dot with a soft rim; premultiplied, so zero alpha adds.
    let core = select(0.5, 0.0, in.additive > 1.5);
    let alpha = in.color.a * (1.0 - smoothstep(core, 1.0, length(in.uv)));
    return vec4<f32>(in.color.rgb * alpha, alpha * (1.0 - min(in.additive, 1.0)));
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
        samples: u32,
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
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4, 2 => Float32x2, 3 => Float32],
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
            multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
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

        near.step(0.0, 800.0, |_| true);
        near.step(0.6, 800.0, |_| true);
        assert!(near.particles.is_empty());
    }

    /// Sky everywhere and no floor in reach.
    fn open(_: Vec3, _: Vec3) -> Option<f32> {
        Some(SNOW_LIFE)
    }

    #[test]
    fn no_snow_falls_under_a_roof_and_landed_flakes_lie_still() {
        let mut snow = Particles::default();
        snow.weather(Vec3::ZERO, 2, 0.0, |_, _| None);
        snow.weather(Vec3::ZERO, 2, 0.1, |_, _| None);
        assert!(snow.particles.is_empty());
        snow.weather(Vec3::ZERO, 2, 0.2, |_, _| Some(0.05));
        snow.step(0.2, 800.0, |_| true);
        snow.step(0.3, 800.0, |_| true);
        let lying: Vec<_> = snow.particles.iter().map(|flake| flake.origin).collect();
        snow.step(0.4, 800.0, |_| true);
        assert!(!lying.is_empty());
        assert_eq!(
            lying,
            snow.particles
                .iter()
                .map(|flake| flake.origin)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn only_snow_is_made_here() {
        let mut snow = Particles::default();
        snow.weather(Vec3::new(0.0, 0.0, 64.0), 2, 0.0, open);
        snow.weather(Vec3::new(0.0, 0.0, 64.0), 2, 0.05, open);
        assert_eq!(snow.particles.len(), 10);
        assert!(
            snow.particles
                .iter()
                .all(|p| !p.tracer && p.velocity.z < 0.0)
        );

        for kind in [0, 1] {
            let mut other = Particles::default();
            other.weather(Vec3::ZERO, kind, 0.0, open);
            other.weather(Vec3::ZERO, kind, 0.05, open);
            assert!(other.particles.is_empty());
        }
    }

    #[test]
    fn a_box_outline_stays_put_until_it_is_over() {
        let mut particles = Particles::default();
        particles.outline(Vec3::ZERO, Vec3::splat(4.0), [255, 0, 0], 2.0);
        // Twelve edges of three specks each.
        assert_eq!(particles.particles.len(), 36);
        particles.step(0.0, 800.0, |_| true);
        particles.step(1.0, 800.0, |_| true);
        assert!(particles.particles.iter().all(|p| p.velocity == Vec3::ZERO));
        particles.step(2.5, 800.0, |_| true);
        assert!(particles.particles.is_empty());
    }
}
