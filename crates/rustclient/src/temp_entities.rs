//! Temp entities: short-lived effects a server asks for with
//! `svc_temp_entity`, made as the engine's `cl_tent.c` makes them and
//! aged as the client library's `HUD_TempEntUpdate` ages them. The sprite kinds live here; each frame they go into the
//! sprite scene as plain sprite entities.

use glam::Vec3;
use protocol::temp_entity::{TempEntity, kind};

use crate::render_fx::{FX_CLAMP_MIN_SCALE, FX_NO_DISSIPATION, FxRandom, Render, RenderMode};
use crate::sprites::{SpriteEntity, SpriteScene};

/// `TE_EXPLFLAG_NOADDITIVE`: the explosion sprite is drawn solid.
const EXPLOSION_NO_ADDITIVE: i32 = 1 << 0;
/// `TE_EXPLFLAG_DRAWALPHA`: the explosion sprite is alpha tested.
const EXPLOSION_DRAW_ALPHA: i32 = 1 << 4;
/// `TE_EXPLFLAG_ROTATE`: the explosion sprite gets a random roll.
const EXPLOSION_ROTATE: i32 = 1 << 5;
/// The frame rate of a sprite whose message gives none.
const DEFAULT_FRAME_RATE: f32 = 10.0;
/// A fading temp entity loses this much of its opacity a second once its
/// life is over.
const FADE_SPEED: f32 = 0.5;
/// Explosion sprites start this far above the point and rise.
const EXPLOSION_LIFT: f32 = 10.0;
const EXPLOSION_RISE: f32 = 8.0;
/// Puffs of smoke start this far above the point and rise.
const SMOKE_LIFT: f32 = 20.0;
const SMOKE_RISE: f32 = 30.0;
/// Cap on live temp sprites (≥2× GoldSrc 500); oldest are dropped on overflow.
const MAX_TEMP_SPRITES: usize = 1000;

/// The render amount of explosion sprites that are not solid.
const EXPLOSION_AMOUNT: i32 = 180;
/// A blood spray plays its frames in a quarter of a second.
const BLOOD_SPRAY_TIME: f32 = 0.25;
const BLOOD_AMOUNT: i32 = 250;

/// The 256 colors of `gfx/palette.lmp`, which color indices in messages
/// refer to.
pub type Palette = [[u8; 3]; 256];

/// One sprite a temp entity shows.
#[derive(Debug, Clone, PartialEq)]
struct TempSprite {
    model: usize,
    origin: Vec3,
    velocity: Vec3,
    acceleration: Vec3,
    roll: f32,
    scale: f32,
    render: Render,
    /// Frames a second when it animates, `None` to stay on frame 0.
    frame_rate: Option<f32>,
    frame_max: usize,
    born: f32,
    /// When its life ends: it goes then, or starts to fade.
    die: f32,
    fades: bool,
}

#[derive(Default)]
pub struct TempEntities {
    sprites: Vec<TempSprite>,
    random: FxRandom,
}

impl TempEntities {
    /// Starts the effect of `te`, received at `time`. `sprite` turns a
    /// model index of the server into a loaded sprite.
    pub fn spawn(
        &mut self,
        te: &TempEntity,
        time: f32,
        sprite_model: impl Fn(i32) -> Option<usize>,
        scene: &SpriteScene,
        palette: &Palette,
    ) {
        let origin = Vec3::from_array(te.origin);
        let end = Vec3::from_array(te.end);

        // Multi-sprite sprays / trails / fields push themselves and return.
        if self.spawn_multi(te, origin, end, time, &sprite_model, scene) {
            return;
        }

        let Some(model) = sprite_model(te.model) else {
            return;
        };
        // The engine's `frameMax`: an animation ends as it reaches the
        // last frame.
        let frame_max = scene.models[model].frames.len().saturating_sub(1);
        let animated = |frame_rate: f32| {
            let frame_rate = if frame_rate > 0.0 {
                frame_rate
            } else {
                DEFAULT_FRAME_RATE
            };
            TempSprite {
                model,
                origin,
                velocity: Vec3::ZERO,
                acceleration: Vec3::ZERO,
                roll: 0.0,
                scale: 1.0,
                render: Render::default(),
                frame_rate: Some(frame_rate),
                frame_max,
                born: time,
                die: time + frame_max as f32 / frame_rate,
                fades: false,
            }
        };

        let sprite = match te.kind {
            kind::EXPLOSION => {
                let mut sprite = animated(te.frame_rate);
                sprite.origin.z += EXPLOSION_LIFT;
                sprite.velocity.z = EXPLOSION_RISE;
                sprite.scale = te.scale;
                let (mode, amount) = if te.flags & EXPLOSION_NO_ADDITIVE != 0 {
                    (RenderMode::Normal, 255)
                } else if te.flags & EXPLOSION_DRAW_ALPHA != 0 {
                    (RenderMode::TransAlpha, EXPLOSION_AMOUNT)
                } else {
                    (RenderMode::TransAdd, EXPLOSION_AMOUNT)
                };
                sprite.render = Render {
                    mode,
                    amount,
                    ..Render::default()
                };
                if te.flags & EXPLOSION_ROTATE != 0 {
                    sprite.roll = self.range(0, 360) as f32;
                }
                sprite
            }
            kind::SMOKE => {
                let mut sprite = animated(te.frame_rate);
                sprite.origin.z += SMOKE_LIFT;
                sprite.velocity.z = SMOKE_RISE;
                sprite.scale = te.scale;
                let gray = self.range(20, 35) as u8;
                sprite.render = Render {
                    mode: RenderMode::TransAlpha,
                    amount: 255,
                    color: [gray; 3],
                    fx: 0,
                };
                sprite
            }
            kind::SPRITE => {
                let mut sprite = animated(DEFAULT_FRAME_RATE);
                // `R_TempSprite` with no life lives a second past its frames.
                sprite.die = time + frame_max as f32 * 0.1 + 1.0;
                sprite.scale = te.scale;
                sprite.render = Render {
                    mode: RenderMode::TransAdd,
                    amount: (te.brightness * 255.0) as i32,
                    ..Render::default()
                };
                sprite
            }
            kind::GLOW_SPRITE => {
                let mut sprite = animated(DEFAULT_FRAME_RATE);
                sprite.frame_rate = None;
                sprite.die = time + te.life;
                sprite.fades = true;
                sprite.scale = te.scale;
                sprite.render = Render {
                    mode: RenderMode::Glow,
                    amount: (te.brightness * 255.0) as i32,
                    fx: FX_NO_DISSIPATION,
                    ..Render::default()
                };
                sprite
            }
            kind::BLOOD_SPRITE => {
                let mut sprite = animated(frame_max as f32 / BLOOD_SPRAY_TIME);
                sprite.origin.z += self.uniform(2.0, 4.0);
                let size = te.scale;
                sprite.scale = self.uniform(size / 25.0, size / 35.0);
                sprite.roll = self.range(0, 360) as f32;
                let color = (usize::from(te.color[0]) + self.range(1, 3) as usize).min(255);
                sprite.render = Render {
                    mode: RenderMode::TransTexture,
                    amount: BLOOD_AMOUNT,
                    color: palette[color],
                    fx: FX_CLAMP_MIN_SCALE,
                };
                if let Some(model) = sprite_model(te.secondary_model) {
                    let count = (size as u32 / 4).clamp(1, 12);
                    for _ in 0..count {
                        let velocity = Vec3::new(
                            self.uniform(-55.0, 55.0),
                            self.uniform(-55.0, 55.0),
                            self.uniform(25.0, 100.0),
                        );
                        self.push_sprite(TempSprite {
                            model,
                            velocity,
                            acceleration: Vec3::NEG_Z * 400.0,
                            scale: sprite.scale * 0.4,
                            frame_rate: None,
                            die: time + 0.45,
                            ..sprite.clone()
                        });
                    }
                }
                if frame_max == 0 {
                    sprite.frame_rate = None;
                    sprite.die = time + BLOOD_SPRAY_TIME;
                }
                sprite
            }
            _ => return,
        };
        self.push_sprite(sprite);
    }

    /// `R_Sprite_Trail` / `R_Spray` / `R_Bubbles` / `R_FireField`: true when
    /// `te` was a multi-sprite kind (handled or skipped).
    fn spawn_multi(
        &mut self,
        te: &TempEntity,
        origin: Vec3,
        end: Vec3,
        time: f32,
        sprite_model: &impl Fn(i32) -> Option<usize>,
        scene: &SpriteScene,
    ) -> bool {
        let Some(model) = sprite_model(te.model) else {
            return matches!(
                te.kind,
                kind::SPRITE_TRAIL
                    | kind::SPRAY
                    | kind::SPRITE_SPRAY
                    | kind::BUBBLES
                    | kind::BUBBLE_TRAIL
                    | kind::FIRE_FIELD
            );
        };
        let frame_max = scene.models[model].frames.len().saturating_sub(1);
        match te.kind {
            kind::SPRITE_TRAIL => {
                let delta = end - origin;
                let dir = delta.normalize_or_zero();
                let amp = te.random / 256.0;
                let count = te.count.max(1) as u32;
                for i in 0..count {
                    let pos = if count == 1 {
                        origin
                    } else {
                        origin + delta * (i as f32 / (count - 1) as f32)
                    };
                    let scatter = Vec3::new(
                        self.uniform(-127.0, 128.0),
                        self.uniform(-127.0, 128.0),
                        self.uniform(-127.0, 128.0),
                    ) * amp;
                    let die = time + te.life + self.uniform(0.0, 4.0);
                    self.push_sprite(TempSprite {
                        model,
                        origin: pos,
                        velocity: dir * te.speed + scatter,
                        acceleration: Vec3::NEG_Z * 200.0,
                        roll: 0.0,
                        scale: te.scale,
                        render: Render {
                            mode: RenderMode::Glow,
                            amount: 255,
                            fx: FX_NO_DISSIPATION,
                            ..Render::default()
                        },
                        frame_rate: None,
                        frame_max,
                        born: time,
                        die,
                        fades: true,
                    });
                }
                true
            }
            kind::SPRAY | kind::SPRITE_SPRAY => {
                let noise = te.random / 100.0;
                let znoise = (noise * 1.5).min(1.0);
                let direction = end.normalize_or_zero();
                let sprite_spray = te.kind == kind::SPRITE_SPRAY;
                for _ in 0..te.count.max(0) as u32 {
                    let scatter = Vec3::new(
                        self.uniform(-noise, noise),
                        self.uniform(-noise, noise),
                        self.uniform(0.0, znoise),
                    );
                    let speed = self.uniform(te.speed * 0.8, te.speed * 1.2);
                    let (die, frame_rate, fades, mode) = if sprite_spray {
                        (time + 0.35, Some(0.5), true, RenderMode::TransAlpha)
                    } else if frame_max > 1 {
                        (
                            time + frame_max as f32 * 0.1,
                            Some(DEFAULT_FRAME_RATE),
                            false,
                            RenderMode::from_key(te.flags),
                        )
                    } else {
                        (time + 0.35, None, false, RenderMode::from_key(te.flags))
                    };
                    self.push_sprite(TempSprite {
                        model,
                        origin,
                        velocity: (direction + scatter) * speed,
                        acceleration: Vec3::NEG_Z * 200.0,
                        roll: 0.0,
                        scale: 1.0,
                        render: Render {
                            mode,
                            amount: 255,
                            fx: FX_NO_DISSIPATION,
                            ..Render::default()
                        },
                        frame_rate,
                        frame_max,
                        born: time,
                        die,
                        fades,
                    });
                }
                true
            }
            kind::BUBBLES | kind::BUBBLE_TRAIL => {
                let height = te.scale;
                for _ in 0..te.count.max(0) as u32 {
                    let pos = if te.kind == kind::BUBBLES {
                        Vec3::new(
                            self.uniform(origin.x.min(end.x), origin.x.max(end.x)),
                            self.uniform(origin.y.min(end.y), origin.y.max(end.y)),
                            self.uniform(origin.z.min(end.z), origin.z.max(end.z)),
                        )
                    } else {
                        origin.lerp(end, self.uniform(0.0, 1.0))
                    };
                    let angle = self.uniform(-std::f32::consts::PI, std::f32::consts::PI);
                    let zspeed = self.uniform(80.0, 140.0);
                    let life = ((height - (pos.z - origin.z)) / zspeed - 0.1).max(0.1);
                    let scale = 1.0 / self.uniform(2.0, 5.0);
                    self.push_sprite(TempSprite {
                        model,
                        origin: pos,
                        velocity: Vec3::new(te.speed * angle.cos(), te.speed * angle.sin(), zspeed),
                        acceleration: Vec3::ZERO,
                        roll: 0.0,
                        scale,
                        render: Render {
                            mode: RenderMode::TransAlpha,
                            amount: 255,
                            ..Render::default()
                        },
                        frame_rate: None,
                        frame_max,
                        born: time,
                        die: time + life,
                        fades: false,
                    });
                }
                true
            }
            kind::FIRE_FIELD => {
                let radius = te.scale;
                let planar = te.flags & 16 != 0;
                let all_float = te.flags & 1 != 0;
                let some_float = te.flags & 2 != 0;
                for _ in 0..te.count.max(0) as u32 {
                    let pos = Vec3::new(
                        origin.x + self.uniform(-radius, radius),
                        origin.y + self.uniform(-radius, radius),
                        if planar {
                            origin.z
                        } else {
                            origin.z + self.uniform(-radius, radius)
                        },
                    );
                    let life = (te.life + self.uniform(-0.25, 0.5)).max(0.1);
                    let (mode, amount, fx) = if te.flags & 8 != 0 {
                        (RenderMode::TransAlpha, 128, FX_NO_DISSIPATION)
                    } else if te.flags & 32 != 0 {
                        (RenderMode::TransAdd, 180, 0)
                    } else {
                        (RenderMode::Normal, 255, FX_NO_DISSIPATION)
                    };
                    let rise = if all_float || (some_float && self.range(0, 1) == 0) {
                        self.uniform(10.0, 30.0)
                    } else {
                        0.0
                    };
                    let frame_rate = if frame_max > 1 {
                        if te.flags & 4 != 0 {
                            Some(15.0)
                        } else {
                            Some((frame_max as f32 / life).max(0.1))
                        }
                    } else {
                        None
                    };
                    self.push_sprite(TempSprite {
                        model,
                        origin: pos,
                        velocity: Vec3::new(0.0, 0.0, rise),
                        acceleration: Vec3::ZERO,
                        roll: 0.0,
                        scale: 1.0,
                        render: Render {
                            mode,
                            amount,
                            fx,
                            ..Render::default()
                        },
                        frame_rate,
                        frame_max,
                        born: time,
                        die: time + life,
                        fades: false,
                    });
                }
                true
            }
            _ => false,
        }
    }

    fn push_sprite(&mut self, sprite: TempSprite) {
        if self.sprites.len() >= MAX_TEMP_SPRITES {
            self.sprites.remove(0);
        }
        self.sprites.push(sprite);
    }

    /// Drops what has run out by `time` and puts the rest into `scene`.
    pub fn place(&mut self, time: f32, scene: &mut SpriteScene) {
        self.sprites.retain(|sprite| sprite.shown(time).is_some());
        for sprite in &self.sprites {
            let Some((frame, amount)) = sprite.shown(time) else {
                continue;
            };
            let age = (time - sprite.born).max(0.0);
            scene.entities.push(SpriteEntity::network(
                0,
                sprite.model,
                sprite.origin + sprite.velocity * age + sprite.acceleration * (0.5 * age * age),
                Vec3::new(0.0, 0.0, sprite.roll),
                sprite.scale,
                Render {
                    amount,
                    ..sprite.render.clone()
                },
                frame,
            ));
        }
    }

    /// A whole number in `low..=high`.
    fn range(&mut self, low: u32, high: u32) -> u32 {
        low + self.random.next() % (high - low + 1)
    }

    /// A number between `a` and `b`, either way round.
    fn uniform(&mut self, a: f32, b: f32) -> f32 {
        let t = (self.random.next() & 0xffff) as f32 / 65535.0;
        a + (b - a) * t
    }
}

impl TempSprite {
    /// The frame and render amount at `time`, or `None` once it is gone.
    fn shown(&self, time: f32) -> Option<(f32, i32)> {
        let age = (time - self.born).max(0.0);
        let frame = match self.frame_rate {
            Some(frame_rate) => {
                let frame = age * frame_rate;
                // An animated sprite plays its frames once.
                if frame >= self.frame_max as f32 {
                    return None;
                }
                frame
            }
            None => 0.0,
        };

        let left = self.die - time;
        if left >= 0.0 {
            return Some((frame, self.render.amount));
        }
        if !self.fades {
            return None;
        }
        let amount = (self.render.amount as f32 * (1.0 + left * FADE_SPEED)) as i32;
        (amount > 0).then_some((frame, amount))
    }
}

/// The palette of `gfx/palette.lmp`, or gray steps if it cannot be read.
pub fn read_palette(data: Option<Vec<u8>>) -> Palette {
    let mut palette = [[0; 3]; 256];
    for (index, color) in palette.iter_mut().enumerate() {
        *color = [index as u8; 3];
    }
    if let Some(data) = data
        && data.len() >= 768
    {
        for (color, rgb) in palette.iter_mut().zip(data.as_chunks::<3>().0) {
            *color = *rgb;
        }
    }
    palette
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sprite(frame_rate: Option<f32>, fades: bool) -> TempSprite {
        TempSprite {
            model: 0,
            origin: Vec3::ZERO,
            velocity: Vec3::ZERO,
            acceleration: Vec3::ZERO,
            roll: 0.0,
            scale: 1.0,
            render: Render {
                amount: 200,
                ..Render::default()
            },
            frame_rate,
            frame_max: 5,
            born: 10.0,
            die: 10.5,
            fades,
        }
    }

    #[test]
    fn animated_sprites_play_once() {
        let sprite = sprite(Some(10.0), false);
        assert_eq!(sprite.shown(10.25), Some((2.5, 200)));
        assert_eq!(sprite.shown(10.51), None);
    }

    #[test]
    fn fading_sprites_fade_after_their_life() {
        let sprite = sprite(None, true);
        assert_eq!(sprite.shown(10.4), Some((0.0, 200)));
        assert_eq!(sprite.shown(11.5), Some((0.0, 100)));
        assert_eq!(sprite.shown(12.5), None);
    }

    #[test]
    fn palettes_read_three_bytes_a_color() {
        let mut data = vec![0; 768];
        data[247 * 3] = 100;
        assert_eq!(read_palette(Some(data))[247], [100, 0, 0]);
        assert_eq!(read_palette(None)[7], [7, 7, 7]);
    }
}
