//! Rain: drops of `rain.spr` slanting with the wind, the splashes and
//! ripples where they land and the spray that drifts along the ground.
//! They fall only where there is open sky.

use glam::Vec3;

use crate::game_files::GameFiles;
use crate::render_fx::{FxRandom, RenderMode};
use crate::sprites::{Card, CardShape, SpriteScene};
use crate::world_trace::WorldTrace;

/// Drops tried a second at `cl_weather` 1; those under a roof never fall.
const RATE: f32 = 500.0;
/// The longest time between frames that the rain makes up for.
const MAX_STEP: f32 = 0.1;
/// Half the side of the square around the player that it rains in.
const AREA: f32 = 400.0;
/// The longest a drop is seen falling.
const DROP_LIFE: f32 = 1.0;
/// Half the width and half the length of a drop.
const DROP_HALF: (f32, f32) = (1.0, 40.0);
const DROP_ALPHA: f32 = 0.55;
const SPLASH_LIFE: f32 = 0.3;
const SPLASH_ALPHA: f32 = 0.6;
const RIPPLE_LIFE: f32 = 1.0;
const RIPPLE_ALPHA: f32 = 0.6;
/// Every this many drops one raises a puff of spray under it.
const DROPS_PER_PUFF: u32 = 15;
const PUFF_LIFE: f32 = 6.0;
const PUFF_FADE_IN: f32 = 1.0;
const PUFF_FADE_OUT: f32 = 3.0;
const PUFF_ALPHA: f32 = 0.2;
/// The wind's largest speed along each axis, and how fast it swings to a
/// new direction, in units a second each second.
const WIND: f32 = 80.0;
const WIND_TURN: f32 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Drop { velocity: Vec3, lands: Option<Land> },
    Splash { frame_rate: f32 },
    Ripple,
    Puff { velocity: Vec3, spin: f32 },
}

/// What a drop meets at the end of its fall.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Land {
    Ground,
    Water,
}

#[derive(Debug, Clone, Copy)]
struct Item {
    kind: Kind,
    origin: Vec3,
    born: f32,
    die: f32,
    /// Half the width of a splash, ripple or puff.
    half: f32,
}

#[derive(Default, Clone, Copy)]
struct Models {
    drop: Option<usize>,
    splash: Option<usize>,
    ripple: Option<usize>,
    puff: Option<usize>,
}

#[derive(Default)]
pub struct Rain {
    models: Models,
    items: Vec<Item>,
    random: FxRandom,
    spawned_at: Option<f32>,
    stepped_at: Option<f32>,
    due: f32,
    drops: u32,
    wind: Vec3,
    wind_target: Vec3,
    wind_until: f32,
    eye: Vec3,
}

impl Rain {
    pub fn load(files: &GameFiles, sprites: &mut SpriteScene) -> Self {
        Rain {
            models: Models {
                drop: sprites.load(files, "sprites/effects/rain.spr"),
                splash: sprites.load(files, "sprites/wsplash3.spr"),
                ripple: sprites.load(files, "sprites/effects/ripple.spr"),
                puff: sprites.load(files, "sprites/gas_puff_01.spr"),
            },
            ..Rain::default()
        }
    }

    /// Lets the drops of the time since the last call start around `eye`.
    /// `fall` takes a drop's start and velocity, and says after how many
    /// seconds it meets the world, or `None` where there is no sky above.
    pub fn spawn(
        &mut self,
        eye: Vec3,
        time: f32,
        amount: f32,
        world: &WorldTrace,
        fall: impl Fn(Vec3, Vec3) -> Option<f32>,
    ) {
        let elapsed = self
            .spawned_at
            .replace(time)
            .map_or(0.0, |at| (time - at).clamp(0.0, MAX_STEP));
        // As far ahead as the player moves in half a second.
        let moved = eye - std::mem::replace(&mut self.eye, eye);
        let lead = if elapsed > 0.0 && moved.length() < 100.0 {
            (moved / elapsed * 0.5).clamp_length_max(500.0)
        } else {
            Vec3::ZERO
        };
        self.turn_wind(time, elapsed);
        self.due += RATE * amount.clamp(0.0, 3.0) * elapsed;
        let count = self.due as u32;
        self.due -= count as f32;
        for _ in 0..count {
            let origin = eye
                + lead
                + Vec3::new(
                    self.random.float(-AREA, AREA),
                    self.random.float(-AREA, AREA),
                    8.0 + self.random.float(100.0, 300.0),
                );
            let gust = self.random.float(1.0, 2.0);
            let velocity = Vec3::new(
                self.wind.x * gust,
                self.wind.y * gust,
                -self.random.float(500.0, 1800.0),
            );
            let Some(seconds) = fall(origin, velocity) else {
                continue;
            };
            let end = origin + velocity * seconds;
            let (seconds, lands) = if seconds > DROP_LIFE {
                (DROP_LIFE, None)
            } else if world.point_contents(end + Vec3::Z) == bsp::contents::WATER {
                (seconds * surface(world, origin, end), Some(Land::Water))
            } else {
                (seconds, Some(Land::Ground))
            };
            self.items.push(Item {
                kind: Kind::Drop { velocity, lands },
                origin,
                born: time,
                die: time + seconds,
                half: 0.0,
            });
            self.drops += 1;
            if self.drops >= DROPS_PER_PUFF {
                self.drops = 0;
                self.puff(origin, time, world);
            }
        }
    }

    /// A puff of spray on the ground below `from`.
    fn puff(&mut self, from: Vec3, time: f32, world: &WorldTrace) {
        let ground = world.trace(from, from - Vec3::Z * 1024.0);
        if ground.fraction >= 1.0 || ground.start_solid {
            return;
        }
        let half = self.random.float(25.0, 37.5);
        let mut velocity = self.wind / self.random.float(1.0, 2.0);
        if self.random.long(0, 9) == 0 {
            velocity *= 0.5;
        }
        let spin = self.random.float(-1.0, 1.0);
        self.items.push(Item {
            kind: Kind::Puff { velocity, spin },
            origin: ground.end + Vec3::Z * half * 0.5,
            born: time,
            die: time + PUFF_LIFE,
            half,
        });
    }

    fn turn_wind(&mut self, time: f32, elapsed: f32) {
        if time >= self.wind_until {
            self.wind_target = Vec3::new(
                self.random.float(-WIND, WIND),
                self.random.float(-WIND, WIND),
                0.0,
            );
            // The first wind blows at once.
            if self.wind_until == 0.0 {
                self.wind = self.wind_target;
            }
            self.wind_until = time + self.random.float(15.0, 30.0);
        }
        self.wind += (self.wind_target - self.wind).clamp_length_max(WIND_TURN * elapsed);
    }

    /// Moves everything on to `time`, turning landed drops into splashes and
    /// ripples.
    pub fn step(&mut self, time: f32) {
        let elapsed = self
            .stepped_at
            .replace(time)
            .map_or(0.0, |at| (time - at).clamp(0.0, MAX_STEP));
        let mut landed = Vec::new();
        self.items.retain_mut(|item| {
            let alive = item.die > time;
            match item.kind {
                Kind::Drop { velocity, lands } => {
                    if alive {
                        return true;
                    }
                    // Where it was at the end, however long the frame.
                    if let Some(land) = lands {
                        let end = item.origin + velocity * (item.die - item.born);
                        landed.push((land, end));
                    }
                }
                Kind::Puff { velocity, .. } => item.origin += velocity * elapsed,
                Kind::Splash { .. } | Kind::Ripple => {}
            }
            alive
        });
        for (land, origin) in landed {
            let (kind, life, half, lift) = match land {
                Land::Ground => {
                    let frame_rate = self.random.float(30.0, 45.0);
                    let half = self.random.float(10.0, 12.5);
                    (Kind::Splash { frame_rate }, SPLASH_LIFE, half, half * 0.5)
                }
                Land::Water => (Kind::Ripple, RIPPLE_LIFE, 7.5, 0.5),
            };
            self.items.push(Item {
                kind,
                origin: origin + Vec3::Z * lift,
                born: time,
                die: time + life,
                half,
            });
        }
    }

    /// Puts this frame's rain into the sprite scene. A drop's place is
    /// worked out from its age.
    pub fn place(&self, time: f32, sprites: &mut SpriteScene) {
        for item in &self.items {
            let age = (time - item.born).max(0.0);
            let left = (item.die - time).max(0.0);
            let life = item.die - item.born;
            let (model, shape, center, half, frame, alpha, mode, color) = match item.kind {
                Kind::Drop { velocity, .. } => (
                    self.models.drop,
                    CardShape::Streak(velocity),
                    item.origin + velocity * age,
                    DROP_HALF,
                    0.0,
                    DROP_ALPHA,
                    RenderMode::TransTexture,
                    [1.0; 3],
                ),
                Kind::Splash { frame_rate } => (
                    self.models.splash,
                    CardShape::Facing(0.0),
                    item.origin,
                    (item.half, item.half),
                    age * frame_rate,
                    SPLASH_ALPHA,
                    RenderMode::TransAdd,
                    [1.0; 3],
                ),
                Kind::Ripple => {
                    let grown = item.half * (1.0 + 2.0 * age / life);
                    (
                        self.models.ripple,
                        CardShape::Flat,
                        item.origin,
                        (grown, grown),
                        age / life * 15.0,
                        RIPPLE_ALPHA * (left / life),
                        RenderMode::TransAdd,
                        [1.0; 3],
                    )
                }
                Kind::Puff { spin, .. } => {
                    let grown = item.half * (1.0 + 0.4 * age / life);
                    let shown = (age / PUFF_FADE_IN)
                        .min(left / PUFF_FADE_OUT)
                        .clamp(0.0, 1.0);
                    (
                        self.models.puff,
                        CardShape::Facing(spin * age),
                        item.origin,
                        (grown, grown),
                        0.0,
                        PUFF_ALPHA * shown,
                        RenderMode::TransTexture,
                        [0.5; 3],
                    )
                }
            };
            let Some(model) = model else {
                continue;
            };
            sprites.cards.push(Card {
                model,
                frame: frame as usize,
                shape,
                center,
                half,
                color: [color[0], color[1], color[2], alpha],
                mode,
            });
        }
    }
}

/// The share of the way from `above` to `below`, a point under water, at
/// which the water begins.
fn surface(world: &WorldTrace, above: Vec3, below: Vec3) -> f32 {
    let (mut dry, mut wet) = (0.0, 1.0);
    for _ in 0..10 {
        let middle = (dry + wet) * 0.5;
        if world.point_contents(above.lerp(below, middle)) == bsp::contents::WATER {
            wet = middle;
        } else {
            dry = middle;
        }
    }
    dry
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_trace::tests::{floor, pool};

    #[test]
    fn it_rains_alike_at_any_frame_rate_and_not_under_a_roof() {
        let world = floor();
        let drops = |fps: u32| {
            let mut rain = Rain::default();
            for frame in 0..=fps {
                let time = frame as f32 / fps as f32;
                rain.spawn(Vec3::ZERO, time, 1.0, &world, |_, _| Some(2.0));
            }
            rain.items
                .iter()
                .filter(|item| matches!(item.kind, Kind::Drop { .. }))
                .count() as i32
        };
        assert!((drops(30) - drops(240)).abs() <= 1);

        let mut roofed = Rain::default();
        roofed.spawn(Vec3::ZERO, 0.0, 1.0, &world, |_, _| None);
        roofed.spawn(Vec3::ZERO, 0.1, 1.0, &world, |_, _| None);
        assert!(roofed.items.is_empty());
    }

    #[test]
    fn a_landed_drop_splashes_and_one_into_water_leaves_a_ripple() {
        let fall = |world: &WorldTrace| {
            let mut rain = Rain::default();
            let fall = |_: Vec3, _: Vec3| Some(0.3);
            rain.spawn(Vec3::ZERO, 0.0, 1.0, world, fall);
            rain.spawn(Vec3::ZERO, 0.01, 1.0, world, fall);
            rain.step(0.02);
            rain.step(0.5);
            rain.items
        };
        let ground = fall(&floor());
        assert!(
            ground
                .iter()
                .any(|item| matches!(item.kind, Kind::Splash { .. }))
        );
        // Water from 0 down: a drop's end is under it.
        let water = fall(&pool(100.0));
        assert!(water.iter().any(|item| item.kind == Kind::Ripple));
    }
}
