//! What a bullet leaves where it strikes the world: puffs of dust in the
//! color of the material, as Counter-Strike's client library makes them.

use std::collections::HashMap;

use glam::Vec3;

use crate::render_fx::{FxRandom, Render, RenderMode};
use crate::sprites::{SpriteEntity, SpriteScene};
use crate::weapon_events::Impact;

/// `CBTEXTURENAMEMAX - 1`: the part of a texture name that is compared.
const TEXTURE_NAME_LENGTH: usize = 12;
/// The wall puff sprites, one picked at random.
pub const WALL_PUFFS: [&str; 4] = [
    "sprites/wall_puff1.spr",
    "sprites/wall_puff2.spr",
    "sprites/wall_puff3.spr",
    "sprites/wall_puff4.spr",
];
const PUFF_FRAME_RATE: f32 = 35.0;
const PUFF_SPEED: f32 = 25.0;
const PUFF_SCALE: f32 = 0.5;
/// The client library moves puffs once a frame; here the frames come at
/// this fixed rate so the motion does not depend on the drawing rate.
const PUFF_TICK: f32 = 0.01;
/// From this frame on a puff slows down and rises.
const PUFF_RISE_FRAME: f32 = 7.0;
/// From this frame on the wind carries a puff.
const PUFF_WIND_FRAME: f32 = 6.0;
const PUFF_DRAG: f32 = 0.97;
const PUFF_LIFT: f32 = 0.7;
const PUFF_MAX_RISE: f32 = 70.0;
const WIND_GAIN: f32 = 0.075;
const WIND_MAX: f32 = 5.0;
/// A wind stronger than this may drop and turn.
const WIND_GUST: f32 = 3.0;

/// The kinds of `sound/materials.txt`, by its letter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Material {
    Concrete,
    Metal,
    Dirt,
    Vent,
    Grate,
    Tile,
    Slosh,
    Wood,
    Computer,
    Glass,
    Flesh,
    Snow,
    Grass,
}

impl Material {
    fn from_letter(letter: char) -> Option<Self> {
        Some(match letter.to_ascii_uppercase() {
            'C' => Material::Concrete,
            'M' => Material::Metal,
            'D' => Material::Dirt,
            'V' => Material::Vent,
            'G' => Material::Grate,
            'T' => Material::Tile,
            'S' => Material::Slosh,
            'W' => Material::Wood,
            'P' => Material::Computer,
            'Y' => Material::Glass,
            'F' => Material::Flesh,
            'N' => Material::Snow,
            'X' => Material::Grass,
            _ => return None,
        })
    }
}

/// `sound/materials.txt`: the material of textures by name.
#[derive(Debug, Default)]
pub struct Materials(HashMap<String, Material>);

impl Materials {
    /// Reads lines of a letter and a texture name; `//` starts a comment.
    pub fn parse(text: &str) -> Self {
        let mut materials = HashMap::new();
        for line in text.lines() {
            let line = line.split("//").next().unwrap_or("").trim();
            let mut words = line.split_whitespace();
            let (Some(letter), Some(name)) = (words.next(), words.next()) else {
                continue;
            };
            let mut letters = letter.chars();
            let (Some(letter), None) = (letters.next(), letters.next()) else {
                continue;
            };
            if let Some(material) = Material::from_letter(letter) {
                materials.insert(key(name), material);
            }
        }
        Materials(materials)
    }

    /// `PM_FindTextureType`: the material of a texture, concrete when the
    /// file does not name it. Animation and decal marks in front of the
    /// name do not count.
    pub fn of(&self, texture: &str) -> Material {
        let mut name = texture;
        if name.starts_with(['-', '+']) {
            name = name.get(2..).unwrap_or("");
        }
        if name.starts_with(['{', '!', '~', ' ']) {
            name = &name[1..];
        }
        self.0
            .get(&key(name))
            .copied()
            .unwrap_or(Material::Concrete)
    }
}

fn key(name: &str) -> String {
    name.chars()
        .take(TEXTURE_NAME_LENGTH)
        .collect::<String>()
        .to_ascii_lowercase()
}

/// A puff of dust thrown off a wall.
#[derive(Debug, Clone, PartialEq)]
struct Puff {
    model: usize,
    origin: Vec3,
    velocity: Vec3,
    frame: f32,
    frame_max: f32,
    /// Frames a second, and the size.
    rate: f32,
    scale: f32,
    amount: i32,
    color: [u8; 3],
    /// The wind's strength and direction along x and y.
    wind: [f32; 2],
    wind_sign: [f32; 2],
}

#[derive(Default)]
pub struct Impacts {
    puffs: Vec<Puff>,
    /// `max_smokepuffs`.
    puff_limit: Option<usize>,
    random: FxRandom,
    /// Time not yet stepped, less than one tick.
    pending: f32,
    stepped_at: Option<f32>,
}

impl Impacts {
    /// `EV_HLDM_DecalGunshot`'s puff for a bullet that struck `impact`.
    /// `puffs` are the loaded wall puff sprites. Returns the material
    /// struck, or `None` when the bullet left no mark, as in the sky.
    pub fn set_puff_limit(&mut self, limit: usize) {
        self.puff_limit = Some(limit);
    }

    pub fn strike(
        &mut self,
        impact: &Impact,
        materials: &Materials,
        puffs: &[usize],
        sprites: &SpriteScene,
    ) -> Option<Material> {
        let texture = impact.texture.as_deref()?;
        // Bullets vanish into the sky.
        if texture.starts_with("sky") {
            return None;
        }
        let material = materials.of(texture);
        if puffs.is_empty() {
            return Some(material);
        }
        let color = match material {
            Material::Concrete => [65; 3],
            Material::Wood => [75, 42, 15],
            _ => [40; 3],
        };

        let pick = self.random.long(0, puffs.len() as i32 - 1) as usize;
        let model = puffs[pick];
        let frame_max = sprites.models[model].frames.len().saturating_sub(1) as f32;
        let wind_sign = [self.sign(), self.sign()];
        if let Some(limit) = self.puff_limit {
            if limit == 0 {
                return Some(material);
            }
            let excess = (self.puffs.len() + 1).saturating_sub(limit);
            self.puffs.drain(..excess.min(self.puffs.len()));
        }
        self.puffs.push(Puff {
            model,
            origin: impact.point,
            velocity: impact.normal * PUFF_SPEED,
            frame: 0.0,
            frame_max,
            rate: PUFF_FRAME_RATE,
            scale: PUFF_SCALE,
            amount: self.random.long(100, 180),
            color,
            wind: [0.0; 2],
            wind_sign,
        });
        Some(material)
    }

    /// One of the puffs a smoke grenade lets out each second, on the same
    /// wind. `puffs` are the `black_smoke` sprites.
    pub fn grenade_smoke(
        &mut self,
        origin: Vec3,
        velocity: Vec3,
        puffs: &[usize],
        sprites: &SpriteScene,
    ) {
        if puffs.is_empty() || self.puff_limit == Some(0) {
            return;
        }
        let model = puffs[self.random.long(0, puffs.len() as i32 - 1) as usize];
        let grey = self.random.long(155, 175) as u8;
        let wind_sign = [self.sign(), self.sign()];
        if let Some(limit) = self.puff_limit {
            let excess = (self.puffs.len() + 1).saturating_sub(limit);
            self.puffs.drain(..excess.min(self.puffs.len()));
        }
        self.puffs.push(Puff {
            model,
            origin,
            velocity,
            frame: 0.0,
            frame_max: sprites.models[model].frames.len().saturating_sub(1) as f32,
            rate: 25.0,
            scale: 1.0,
            amount: self.random.long(100, 180),
            color: [grey; 3],
            wind: [0.0; 2],
            wind_sign,
        });
    }

    /// Moves the puffs on to `time` and puts them into `scene`.
    pub fn place(&mut self, time: f32, scene: &mut SpriteScene) {
        let elapsed = self.stepped_at.map_or(0.0, |at| (time - at).max(0.0));
        self.stepped_at = Some(time);
        // A jump in time, such as a seek, plays out at most a second.
        self.pending = (self.pending + elapsed).min(1.0);
        while self.pending >= PUFF_TICK {
            self.pending -= PUFF_TICK;
            let mut random = std::mem::take(&mut self.random);
            self.puffs.retain_mut(|puff| puff.tick(&mut random));
            self.random = random;
        }

        for puff in &self.puffs {
            scene.transient.push(SpriteEntity::network(
                0,
                puff.model,
                puff.origin,
                Vec3::ZERO,
                puff.scale,
                Render {
                    mode: RenderMode::TransAdd,
                    amount: puff.amount,
                    color: puff.color,
                    fx: 0,
                },
                puff.frame,
            ));
        }
    }

    fn sign(&mut self) -> f32 {
        if self.random.long(0, 1) == 0 {
            -1.0
        } else {
            1.0
        }
    }
}

impl Puff {
    /// One frame of the puff; false once it has played its frames.
    fn tick(&mut self, random: &mut FxRandom) -> bool {
        self.origin += self.velocity * PUFF_TICK;
        self.frame += self.rate * PUFF_TICK;
        if self.frame >= self.frame_max {
            return false;
        }

        // `EV_WallPuff_Wind`.
        if self.frame > PUFF_RISE_FRAME {
            self.velocity.x *= PUFF_DRAG;
            self.velocity.y *= PUFF_DRAG;
            self.velocity.z = (self.velocity.z * PUFF_DRAG + PUFF_LIFT).min(PUFF_MAX_RISE);
        }
        if self.frame > PUFF_WIND_FRAME {
            for axis in 0..2 {
                self.wind[axis] = (self.wind[axis] + WIND_GAIN).min(WIND_MAX);
                self.origin[axis] += self.wind[axis] * self.wind_sign[axis] * PUFF_TICK;
                if self.wind[axis] > WIND_GUST && random.long(0, 10) == 0 {
                    self.wind[axis] = 0.0;
                    self.wind_sign[axis] = -self.wind_sign[axis];
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn materials_match_twelve_letters_without_marks() {
        let materials = Materials::parse(
            "// comment\nM metal_plate_long_name\nW crate // box\nbad line here\n",
        );
        assert_eq!(materials.of("METAL_PLATE_LXX"), Material::Metal);
        assert_eq!(materials.of("{crate"), Material::Wood);
        assert_eq!(materials.of("+0crate"), Material::Wood);
        assert_eq!(materials.of("sandwall"), Material::Concrete);
    }
}
