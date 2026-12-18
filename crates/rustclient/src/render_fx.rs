//! How the engine draws an entity of any model type: its render mode,
//! amount, color and effect, and the opacity `CL_FxBlend` makes of them.

use std::cmp::Ordering;

use bsp::Entity;
use glam::Vec3;

use crate::c_parse::{atof, atoi, vector};

pub const FX_PULSE_SLOW: i32 = 1;
pub const FX_PULSE_FAST: i32 = 2;
pub const FX_PULSE_SLOW_WIDE: i32 = 3;
pub const FX_PULSE_FAST_WIDE: i32 = 4;
pub const FX_FADE_SLOW: i32 = 5;
pub const FX_FADE_FAST: i32 = 6;
pub const FX_SOLID_SLOW: i32 = 7;
pub const FX_SOLID_FAST: i32 = 8;
pub const FX_STROBE_SLOW: i32 = 9;
pub const FX_STROBE_FAST: i32 = 10;
pub const FX_STROBE_FASTER: i32 = 11;
pub const FX_FLICKER_SLOW: i32 = 12;
pub const FX_FLICKER_FAST: i32 = 13;
pub const FX_NO_DISSIPATION: i32 = 14;
pub const FX_DISTORT: i32 = 15;
pub const FX_HOLOGRAM: i32 = 16;
pub const FX_DEAD_PLAYER: i32 = 17;
pub const FX_EXPLODE: i32 = 18;
/// On a model, a glowing shell `renderamt` thick; on a sprite the number
/// means [`FX_CLAMP_MIN_SCALE`].
pub const FX_GLOW_SHELL: i32 = 19;
/// Sprites drawn no smaller than a set size on screen; drawn as plain
/// sprites here.
pub const FX_CLAMP_MIN_SCALE: i32 = 19;
pub const FX_LIGHT_MULTIPLIER: i32 = 21;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RenderMode {
    #[default]
    Normal,
    /// Untextured, in `render_color` at `render_amount`.
    TransColor,
    /// Alpha blended at the entity's blend, unlit.
    TransTexture,
    /// Drawn like `TransTexture` for brushes.
    Glow,
    /// Alpha tested, lit, at full opacity.
    TransAlpha,
    /// Added to the frame at the entity's blend, unlit.
    TransAdd,
}

impl RenderMode {
    pub fn from_key(value: i32) -> Self {
        match value {
            1 => RenderMode::TransColor,
            2 => RenderMode::TransTexture,
            3 => RenderMode::Glow,
            4 => RenderMode::TransAlpha,
            5 => RenderMode::TransAdd,
            _ => RenderMode::Normal,
        }
    }

    /// The order of render modes among translucent entities at one
    /// distance.
    fn rank(self) -> u8 {
        match self {
            RenderMode::TransTexture => 1,
            RenderMode::TransAdd => 2,
            RenderMode::Glow => 3,
            _ => 0,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Render {
    pub mode: RenderMode,
    pub amount: i32,
    pub color: [u8; 3],
    pub fx: i32,
}

impl Render {
    pub fn from_entity(entity: &Entity) -> Self {
        let key = |name: &str| entity.get(name).unwrap_or("");

        Render {
            mode: RenderMode::from_key(atoi(key("rendermode"))),
            amount: (atof(key("renderamt")) as i32).clamp(0, 255),
            color: vector(key("rendercolor")).map(|channel| channel as i32 as u8),
            fx: atoi(key("renderfx")),
        }
    }

    /// Opaque entities draw right after the world, unsorted.
    pub fn is_opaque(&self) -> bool {
        self.mode == RenderMode::Normal
            && matches!(
                self.fx,
                0 | FX_DEAD_PLAYER | FX_EXPLODE | FX_LIGHT_MULTIPLIER
            )
    }

    /// The engine's `CL_FxBlend`: the opacity this frame, 0..=255, of
    /// entity `number` at `origin`. Fades step once per call, as the engine
    /// steps them once per frame. `random` feeds the hologram flicker.
    pub fn blend(
        &mut self,
        number: usize,
        origin: Vec3,
        seconds: f32,
        eye: Vec3,
        forward: Vec3,
        random: u32,
    ) -> i32 {
        let offset = number as f32 * 363.0;
        let amount = self.amount;
        let wave =
            |speed: f32, size: f32| amount + (size * (seconds * speed + offset).sin()) as i32;
        let strobe = |value: f32| if (value as i32) < 0 { 0 } else { amount };

        let blend = match self.fx {
            FX_PULSE_SLOW_WIDE => wave(2.0, 64.0),
            FX_PULSE_FAST_WIDE => wave(8.0, 64.0),
            FX_PULSE_SLOW => wave(2.0, 16.0),
            FX_PULSE_FAST => wave(8.0, 16.0),
            FX_FADE_SLOW => {
                self.amount = (amount - 1).max(0);
                self.amount
            }
            FX_FADE_FAST => {
                self.amount = if amount > 3 { amount - 4 } else { 0 };
                self.amount
            }
            FX_SOLID_SLOW => {
                self.amount = (amount + 1).min(255);
                self.amount
            }
            FX_SOLID_FAST => {
                self.amount = if amount < 252 { amount + 4 } else { 255 };
                self.amount
            }
            FX_STROBE_SLOW => strobe(20.0 * (seconds * 4.0 + offset).sin()),
            FX_STROBE_FAST => strobe(20.0 * (seconds * 16.0 + offset).sin()),
            FX_STROBE_FASTER => strobe(20.0 * (seconds * 36.0 + offset).sin()),
            FX_FLICKER_SLOW => {
                strobe(20.0 * ((seconds * 2.0).sin() + (seconds * 17.0 + offset).sin()))
            }
            FX_FLICKER_FAST => {
                strobe(20.0 * ((seconds * 16.0).sin() + (seconds * 23.0 + offset).sin()))
            }
            FX_HOLOGRAM | FX_DISTORT => {
                let distance = if self.fx == FX_DISTORT {
                    1.0
                } else {
                    (origin - eye).dot(forward)
                };

                if distance <= 0.0 {
                    0
                } else {
                    self.amount = 180;
                    let faded = if distance <= 100.0 {
                        180
                    } else {
                        ((1.0 - (distance - 100.0) / 400.0) * 180.0) as i32
                    };
                    faded + (random % 64) as i32 - 32
                }
            }
            _ => amount,
        };

        blend.clamp(0, 255)
    }
}

/// Where a translucent entity goes in the far-to-near order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SortKey {
    /// Squared distance to the eye.
    pub distance: f32,
    rank: u8,
}

impl SortKey {
    pub fn new(distance: f32, mode: RenderMode) -> Self {
        SortKey {
            distance,
            rank: mode.rank(),
        }
    }

    /// Far before near; at one distance, by render mode.
    pub fn draw_order(&self, other: &SortKey) -> Ordering {
        other
            .distance
            .total_cmp(&self.distance)
            .then(self.rank.cmp(&other.rank))
    }
}

/// xorshift32: the hologram flicker and client effects only need to look
/// random.
#[derive(Debug, Clone)]
pub struct FxRandom(u32);

impl Default for FxRandom {
    fn default() -> Self {
        FxRandom(0x2545_f491)
    }
}

impl FxRandom {
    pub fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    /// `RandomFloat`: a number between `low` and `high`.
    pub fn float(&mut self, low: f32, high: f32) -> f32 {
        let t = (self.next() & 0xffff) as f32 / 65535.0;
        low + (high - low) * t
    }

    /// `RandomLong`: a whole number in `low..=high`.
    pub fn long(&mut self, low: i32, high: i32) -> i32 {
        if high <= low {
            return low;
        }
        let span = (i64::from(high) - i64::from(low) + 1) as u64;
        (i64::from(low) + (u64::from(self.next()) % span) as i64) as i32
    }
}
