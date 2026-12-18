//! The smoke grenade's cloud, as `events/createsmoke.sc` draws it.

use glam::Vec3;

use crate::render_fx::{FxRandom, Render, RenderMode};
use crate::sprites::{SpriteEntity, SpriteScene};
use crate::world_trace::WorldTrace;

/// The big puffs a grenade throws out as it goes off.
const CLOUDS: usize = 20;
/// How far from the grenade they start, along x and y.
const SPREAD: i32 = 100;
const RAISE: f32 = 30.0;
const SCALE: f32 = 5.0;
/// The most one drifts along x and y, in units a second.
const DRIFT: i32 = 5;
/// They stand for this long, then lose so much of their 255 a second.
const FADE_AFTER: f32 = 15.0;
const FADE: f32 = 18.0;
const LIFE: f32 = 30.0;

struct Cloud {
    origin: Vec3,
    drift: Vec3,
    color: [u8; 3],
    born: f32,
}

#[derive(Default)]
pub struct Smoke {
    clouds: Vec<Cloud>,
    stepped_at: Option<f32>,
}

impl Smoke {
    /// A grenade going off at `origin`.
    pub fn explode(&mut self, origin: Vec3, time: f32, random: &mut FxRandom) {
        for index in 0..CLOUDS {
            let mut at = origin + Vec3::Z * RAISE;
            // The first stays over the grenade.
            if index > 0 {
                at.x += random.long(-SPREAD, SPREAD) as f32;
                at.y += random.long(-SPREAD, SPREAD) as f32;
            }
            self.clouds.push(Cloud {
                origin: at,
                drift: Vec3::new(
                    random.long(-DRIFT, DRIFT) as f32,
                    random.long(-DRIFT, DRIFT) as f32,
                    0.0,
                ),
                color: std::array::from_fn(|_| random.long(210, 230) as u8),
                born: time,
            });
        }
    }

    /// A new round sweeps the smoke away.
    pub fn clear(&mut self) {
        self.clouds.clear();
    }

    /// Moves the clouds on to `time` and puts them into `scene`.
    pub fn place(&mut self, time: f32, model: usize, world: &WorldTrace, scene: &mut SpriteScene) {
        let elapsed = self
            .stepped_at
            .map_or(0.0, |at| (time - at).clamp(0.0, 1.0));
        self.stepped_at = Some(time);
        // A seek back leaves none of what was not yet thrown.
        self.clouds
            .retain(|cloud| (0.0..LIFE).contains(&(time - cloud.born)));
        for cloud in &mut self.clouds {
            let next = cloud.origin + cloud.drift * elapsed;
            if world.trace(cloud.origin, next).fraction < 1.0 {
                cloud.drift = Vec3::ZERO;
            } else {
                cloud.origin = next;
            }
            let amount = opacity(time - cloud.born);
            if amount > 0 {
                scene.transient.push(SpriteEntity::network(
                    0,
                    model,
                    cloud.origin,
                    Vec3::ZERO,
                    SCALE,
                    Render {
                        mode: RenderMode::TransAlpha,
                        amount,
                        color: cloud.color,
                        fx: 0,
                    },
                    0.0,
                ));
            }
        }
    }
}

/// The `renderamt` of a cloud `age` seconds old.
fn opacity(age: f32) -> i32 {
    (255.0 - (age - FADE_AFTER).max(0.0) * FADE).max(0.0) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cloud_stands_then_fades_out() {
        assert_eq!(opacity(1.0), 255);
        assert_eq!(opacity(20.0), 165);
        assert_eq!(opacity(29.5), 0);
    }

    #[test]
    fn a_grenade_throws_its_clouds_around_it() {
        let mut smoke = Smoke::default();
        smoke.explode(Vec3::ZERO, 0.0, &mut FxRandom::default());
        assert_eq!(smoke.clouds.len(), CLOUDS);
        assert_eq!(smoke.clouds[0].origin, Vec3::Z * RAISE);
        assert!(
            smoke
                .clouds
                .iter()
                .all(|cloud| cloud.origin.x.abs() <= 100.0)
        );
    }
}
