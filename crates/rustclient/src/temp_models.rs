//! Temp entities that are studio models, such as shells: made as the
//! engine's `R_TempModel` makes them and moved as the client library's
//! `HUD_TempEntUpdate` moves them, falling, spinning and bouncing off the
//! world until they come to rest or their life ends.

use glam::Vec3;
use studio::pose::AnimationState;

use crate::render_fx::{FxRandom, Render, RenderMode};
use crate::studio_models::{ModelEntity, StudioScene};
use crate::world_trace::WorldTrace;

/// Cap on live temp models (≥2× GoldSrc); oldest are dropped on overflow.
const MAX_TEMP_MODELS: usize = 1000;
/// How long a shell lies around.
const SHELL_LIFE: f32 = 2.5;
/// How long a resting shell takes to fade out.
const REST_FADE: f32 = 0.75;
/// The longest step a frame takes, so a pause or a jump in time does not
/// throw shells through walls.
const MAX_STEP: f32 = 0.1;
/// A floor is a surface whose normal points up at least this much.
const FLOOR_NORMAL: f32 = 0.9;
/// Bouncing temp entities keep this share of their speed when they fall.
const GRAVITY_DAMP: f32 = 0.5;
/// Each bounce takes this much off their spin.
const SPIN_DAMP: f32 = 0.9;

/// `TE_BOUNCE_*` sound types from the engine's `const.h`.
pub const BOUNCE_NULL: i32 = 0;
pub const BOUNCE_SHELL: i32 = 1;
pub const BOUNCE_SHOTSHELL: i32 = 2;

/// The most pieces one breakage throws, and the face one stands for.
const MAX_SHARDS: usize = 100;
const SHARD_AREA: f32 = 144.0;

/// What `TE_BREAKMODEL` says.
pub struct Shatter {
    pub center: Vec3,
    pub size: Vec3,
    pub velocity: Vec3,
    /// How far each piece's speed strays from `velocity`.
    pub random: f32,
    pub count: usize,
    pub life: f32,
    pub glass: bool,
}

/// A bounce that should play a hit sound.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShellBounce {
    pub origin: Vec3,
    pub bounce: i32,
    pub speed: f32,
}

#[derive(Debug, Clone, PartialEq)]
struct TempModel {
    model: usize,
    origin: Vec3,
    velocity: Vec3,
    angles: Vec3,
    /// Degrees a second about each axis while it spins.
    spin: Vec3,
    /// Falls, spins and bounces off the world until it comes to rest.
    moving: bool,
    /// 1.0 normally; 0.5 with `FTENT_SLOWGRAVITY` (shotshells).
    gravity_scale: f32,
    bounce: i32,
    /// The submodel shown, for models that hold several pieces.
    body: i32,
    /// Its opacity while it moves.
    opacity: i32,
    /// How many times this shell has already hit something.
    hits: u32,
    die: f32,
}

/// A projectile has no gravity; its flight is worked out as it starts.
const WEIGHTLESS: f32 = 0.0;

#[derive(Default)]
pub struct TempModels {
    models: Vec<TempModel>,
    random: FxRandom,
    /// The time of the last step.
    stepped_at: Option<f32>,
    /// `max_shells`: how many ejected cases may lie about.
    shell_limit: Option<usize>,
}

impl TempModels {
    pub fn set_shell_limit(&mut self, limit: usize) {
        self.shell_limit = Some(limit);
    }

    /// `R_TempModel` with `TE_BOUNCE_SHELL`: a shell thrown at `velocity`.
    pub fn shell(&mut self, model: usize, origin: Vec3, velocity: Vec3, yaw: f32, time: f32) {
        self.spawn(model, origin, velocity, yaw, SHELL_LIFE, BOUNCE_SHELL, time);
    }

    /// Shotgun shell: slower gravity and shotshell bounce sounds.
    pub fn shotshell(&mut self, model: usize, origin: Vec3, velocity: Vec3, yaw: f32, time: f32) {
        self.spawn(
            model,
            origin,
            velocity,
            yaw,
            SHELL_LIFE,
            BOUNCE_SHOTSHELL,
            time,
        );
    }

    /// `R_TempModel`: a studio tempent with the bounce type the server sent.
    pub fn spawn(
        &mut self,
        model: usize,
        origin: Vec3,
        velocity: Vec3,
        yaw: f32,
        life: f32,
        bounce: i32,
        time: f32,
    ) {
        let (spin, gravity_scale) = match bounce {
            BOUNCE_SHELL => (self.random_spin(), 1.0),
            BOUNCE_SHOTSHELL => (self.random_spin(), 0.5),
            _ => (Vec3::ZERO, 1.0),
        };
        let shell = |bounce| matches!(bounce, BOUNCE_SHELL | BOUNCE_SHOTSHELL);
        if shell(bounce)
            && let Some(limit) = self.shell_limit
        {
            if limit == 0 {
                return;
            }
            let lying = self
                .models
                .iter()
                .filter(|model| shell(model.bounce))
                .count();
            if lying >= limit
                && let Some(oldest) = self.models.iter().position(|model| shell(model.bounce))
            {
                self.models.remove(oldest);
            }
        }
        if self.models.len() >= MAX_TEMP_MODELS {
            self.models.remove(0);
        }
        self.models.push(TempModel {
            model,
            origin,
            velocity,
            angles: Vec3::new(0.0, yaw, 0.0),
            spin,
            moving: true,
            gravity_scale,
            bounce,
            body: 0,
            opacity: 255,
            hits: 0,
            die: time + life.max(0.0),
        });
    }

    /// `R_BreakModel`: what `TE_BREAKMODEL` scatters as something breaks,
    /// in a box of `size` around `center`. `pieces` counts the submodels.
    pub fn shatter(&mut self, shatter: &Shatter, model: usize, pieces: usize, time: f32) {
        let size = shatter.size;
        let count = match shatter.count {
            0 => {
                let area = size.x * size.y + size.y * size.z + size.z * size.x;
                (area / (3.0 * SHARD_AREA)) as usize
            }
            count => count,
        }
        .min(MAX_SHARDS);
        for _ in 0..count {
            let place = Vec3::new(
                self.spread(size.x * 0.5),
                self.spread(size.y * 0.5),
                self.spread(size.z * 0.5),
            );
            let velocity = shatter.velocity
                + Vec3::new(
                    self.spread(shatter.random),
                    self.spread(shatter.random),
                    self.spread(shatter.random).abs(),
                );
            let life = shatter.life + self.random.long(0, 100) as f32 * 0.01;
            let yaw = self.random.long(0, 359) as f32;
            self.spawn(
                model,
                shatter.center + place,
                velocity,
                yaw,
                life,
                BOUNCE_NULL,
                time,
            );
            let body = self.random.long(0, pieces.max(1) as i32 - 1);
            let spin = self.random_spin();
            if let Some(shard) = self.models.last_mut() {
                shard.body = body;
                shard.spin = spin;
                shard.gravity_scale = 0.5;
                shard.opacity = if shatter.glass { 128 } else { 255 };
            }
        }
    }

    /// A number in `-limit..=limit`.
    fn spread(&mut self, limit: f32) -> f32 {
        self.random.long(-1000, 1000) as f32 * 0.001 * limit
    }

    fn random_spin(&mut self) -> Vec3 {
        Vec3::new(
            self.random.long(-512, 511) as f32,
            self.random.long(-255, 255) as f32,
            self.random.long(-255, 255) as f32,
        )
    }

    /// Moves everything on to `time` in the world, with `gravity` in
    /// units a second squared. Bounce hits are collected for the caller
    /// to play sounds.
    pub fn step(
        &mut self,
        time: f32,
        gravity: f32,
        world: &WorldTrace,
        bounces: &mut Vec<ShellBounce>,
    ) {
        let elapsed = self.stepped_at.map_or(0.0, |at| time - at);
        self.stepped_at = Some(time);
        self.models.retain(|model| model.die > time);
        if elapsed <= 0.0 {
            return;
        }
        let frame_time = elapsed.min(MAX_STEP);
        for model in &mut self.models {
            if let Some(bounce) = model.step(frame_time, time, gravity, world) {
                bounces.push(bounce);
            }
        }
    }

    /// `R_TempSphereModel`: `count` pieces thrown every way from a point.
    #[allow(clippy::too_many_arguments)]
    pub fn sphere(
        &mut self,
        model: usize,
        origin: Vec3,
        speed: f32,
        life: f32,
        count: usize,
        bodies: usize,
        time: f32,
    ) {
        for _ in 0..count.min(MAX_SHARDS) {
            let direction =
                Vec3::new(self.spread(1.0), self.spread(1.0), self.spread(1.0)).normalize_or_zero();
            self.spawn(
                model,
                origin,
                direction * speed,
                0.0,
                life,
                BOUNCE_NULL,
                time,
            );
            let spin = self.random_spin();
            let body = self.random.long(0, bodies.saturating_sub(1) as i32);
            if let Some(piece) = self.models.last_mut() {
                piece.spin = spin;
                piece.body = body;
            }
        }
    }

    /// `R_Projectile`: flies straight along `velocity`, nose first, and is
    /// gone after `life`, which ends where it hits something.
    pub fn projectile(&mut self, model: usize, origin: Vec3, velocity: Vec3, life: f32, time: f32) {
        let yaw = velocity.y.atan2(velocity.x).to_degrees();
        self.spawn(model, origin, velocity, yaw, life, BOUNCE_NULL, time);
        if let Some(flying) = self.models.last_mut() {
            flying.angles.x = velocity.z.atan2(velocity.truncate().length()).to_degrees();
            flying.gravity_scale = WEIGHTLESS;
        }
    }

    /// Puts the models into the studio scene for this frame.
    pub fn place(&self, time: f32, scene: &mut StudioScene) {
        for model in &self.models {
            let left = model.die - time;
            let amount = if model.moving {
                model.opacity
            } else {
                ((left.clamp(0.0, REST_FADE) / REST_FADE) * model.opacity as f32) as i32
            };
            scene.transient.push(ModelEntity {
                model: model.model,
                origin: model.origin,
                angles: model.angles,
                skin: 0,
                body: model.body,
                state: AnimationState::default(),
                gait: None,
                carried: None,
                worn: Vec::new(),
                transition: None,
                number: None,
                starts: None,
                view_model: false,
                mirror_view: false,
                render: Render {
                    mode: RenderMode::TransTexture,
                    amount,
                    ..Render::default()
                },
            });
        }
    }
}

impl TempModel {
    fn step(
        &mut self,
        frame_time: f32,
        time: f32,
        gravity: f32,
        world: &WorldTrace,
    ) -> Option<ShellBounce> {
        if !self.moving {
            return None;
        }
        let previous = self.origin;
        self.origin += self.velocity * frame_time;
        self.angles += self.spin * frame_time;

        let fall = -frame_time * gravity * self.gravity_scale;
        let trace = world.trace(previous, self.origin);
        let mut bounce = None;
        if trace.hit() {
            self.origin = previous + self.velocity * (trace.fraction * frame_time);
            let speed = self.velocity.z.abs();
            let mut damp = GRAVITY_DAMP;
            // Landing slowly on a floor ends the motion.
            if trace.normal.z > FLOOR_NORMAL
                && self.velocity.z <= 0.0
                && self.velocity.z >= fall * 3.0
            {
                damp = 0.0;
                self.moving = false;
                self.angles.x = 0.0;
                self.angles.z = 0.0;
                self.die = self.die.min(time + REST_FADE);
            }
            if damp != 0.0 {
                let into = self.velocity.dot(trace.normal);
                self.velocity -= trace.normal * (into * 2.0);
                self.angles.y = -self.angles.y;
            }
            if damp != 1.0 {
                self.velocity *= damp;
                self.angles *= SPIN_DAMP;
            }
            if self.bounce != BOUNCE_NULL {
                // First bounce always; then about one in three, matching
                // `CL_TempEntPlaySound` for shell casings.
                let play = self.hits == 0 || (speed >= 200.0 && self.hits % 3 == 0);
                self.hits += 1;
                if play {
                    bounce = Some(ShellBounce {
                        origin: self.origin,
                        bounce: self.bounce,
                        speed,
                    });
                }
            }
        }

        if self.moving {
            self.velocity.z += fall;
        }
        bounce
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_breakage_throws_its_pieces() {
        let mut models = TempModels::default();
        let shatter = Shatter {
            center: Vec3::ZERO,
            size: Vec3::splat(48.0),
            velocity: Vec3::ZERO,
            random: 100.0,
            count: 0,
            life: 2.0,
            glass: true,
        };
        models.shatter(&shatter, 0, 4, 0.0);
        assert_eq!(models.models.len(), 16);
        assert!(
            models
                .models
                .iter()
                .all(|shard| (0..4).contains(&shard.body))
        );
        assert!(models.models.iter().all(|shard| shard.opacity == 128));
    }

    #[test]
    fn bounce_types_set_spin_and_gravity() {
        let mut models = TempModels::default();
        models.spawn(0, Vec3::ZERO, Vec3::Y, 45.0, 1.0, BOUNCE_NULL, 0.0);
        models.spawn(0, Vec3::ZERO, Vec3::Y, 45.0, 1.0, BOUNCE_SHELL, 0.0);
        models.spawn(0, Vec3::ZERO, Vec3::Y, 45.0, 1.0, BOUNCE_SHOTSHELL, 0.0);

        assert_eq!(models.models[0].spin, Vec3::ZERO);
        assert_eq!(models.models[0].gravity_scale, 1.0);
        assert_ne!(models.models[1].spin, Vec3::ZERO);
        assert_eq!(models.models[1].gravity_scale, 1.0);
        assert_ne!(models.models[2].spin, Vec3::ZERO);
        assert_eq!(models.models[2].gravity_scale, 0.5);
        assert_eq!(models.models[0].die, 1.0);
    }

    #[test]
    fn no_more_cases_lie_about_than_max_shells() {
        let mut models = TempModels::default();
        models.set_shell_limit(2);
        for time in 0..5 {
            models.shell(0, Vec3::ZERO, Vec3::ZERO, 0.0, time as f32);
        }
        assert_eq!(models.models.len(), 2);
        assert_eq!(models.models[0].die, 3.0 + SHELL_LIFE);
        models.set_shell_limit(0);
        models.shell(0, Vec3::ZERO, Vec3::ZERO, 0.0, 6.0);
        assert_eq!(models.models.len(), 2);
    }

    #[test]
    fn a_projectile_flies_nose_first_without_falling() {
        let mut models = TempModels::default();
        models.projectile(0, Vec3::ZERO, Vec3::new(0.0, 100.0, 100.0), 1.0, 0.0);
        let flying = &models.models[0];
        assert_eq!(flying.gravity_scale, WEIGHTLESS);
        assert_eq!((flying.angles.x, flying.angles.y), (45.0, 90.0));
        models.sphere(0, Vec3::ZERO, 300.0, 1.0, 5, 3, 0.0);
        assert_eq!(models.models.len(), 6);
        assert!(models.models[1..].iter().all(|piece| piece.body < 3));
    }
}
