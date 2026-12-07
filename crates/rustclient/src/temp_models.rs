//! Temp entities that are studio models, such as shells: made as the
//! engine's `R_TempModel` makes them and moved as the client library's
//! `HUD_TempEntUpdate` moves them, falling, spinning and bouncing off the
//! world until they come to rest or their life ends.

use glam::Vec3;
use studio::pose::AnimationState;

use crate::render_fx::FxRandom;
use crate::studio_models::{ModelEntity, StudioScene};
use crate::world_trace::WorldTrace;

/// How long a shell lies around.
const SHELL_LIFE: f32 = 2.5;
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
const BOUNCE_NULL: i32 = 0;
const BOUNCE_SHELL: i32 = 1;
const BOUNCE_SHOTSHELL: i32 = 2;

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
    die: f32,
}

#[derive(Default)]
pub struct TempModels {
    models: Vec<TempModel>,
    random: FxRandom,
    /// The time of the last step.
    stepped_at: Option<f32>,
}

impl TempModels {
    /// `R_TempModel` with `TE_BOUNCE_SHELL`: a shell thrown at `velocity`.
    pub fn shell(&mut self, model: usize, origin: Vec3, velocity: Vec3, yaw: f32, time: f32) {
        self.spawn(model, origin, velocity, yaw, SHELL_LIFE, BOUNCE_SHELL, time);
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
        self.models.push(TempModel {
            model,
            origin,
            velocity,
            angles: Vec3::new(0.0, yaw, 0.0),
            spin,
            moving: true,
            gravity_scale,
            die: time + life.max(0.0),
        });
    }

    fn random_spin(&mut self) -> Vec3 {
        Vec3::new(
            self.random.long(-512, 511) as f32,
            self.random.long(-255, 255) as f32,
            self.random.long(-255, 255) as f32,
        )
    }

    /// Moves everything on to `time` in the world, with `gravity` in
    /// units a second squared.
    pub fn step(&mut self, time: f32, gravity: f32, world: &WorldTrace) {
        let elapsed = self.stepped_at.map_or(0.0, |at| time - at);
        self.stepped_at = Some(time);
        self.models.retain(|model| model.die > time);
        if elapsed <= 0.0 {
            return;
        }
        let frame_time = elapsed.min(MAX_STEP);
        for model in &mut self.models {
            model.step(frame_time, gravity, world);
        }
    }

    /// Puts the models into the studio scene for this frame.
    pub fn place(&self, scene: &mut StudioScene) {
        for model in &self.models {
            scene.transient.push(ModelEntity {
                model: model.model,
                origin: model.origin,
                angles: model.angles,
                skin: 0,
                body: 0,
                state: AnimationState::default(),
                gait: None,
                carried: None,
                transition: None,
                number: None,
                view_model: false,
                render: Default::default(),
            });
        }
    }
}

impl TempModel {
    fn step(&mut self, frame_time: f32, gravity: f32, world: &WorldTrace) {
        if !self.moving {
            return;
        }
        let previous = self.origin;
        self.origin += self.velocity * frame_time;
        self.angles += self.spin * frame_time;

        let fall = -frame_time * gravity * self.gravity_scale;
        let trace = world.trace(previous, self.origin);
        if trace.hit() {
            self.origin = previous + self.velocity * (trace.fraction * frame_time);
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
        }

        if self.moving {
            self.velocity.z += fall;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
