//! Decal textures and surface-aligned marks for shots and temp entities.

use std::collections::{HashMap, VecDeque};

use bsp::Wad;
use glam::Vec3;
use sprite::{Frame, Image, Orientation, Sprite, TextureFormat};

use crate::brush_entities::BrushEntities;
use crate::game_files::GameFiles;
use crate::render_fx::{RenderMode, SortKey};
use crate::sprites::{QUAD_UVS, SpriteDraw, SpriteScene};
use crate::world_trace::{Hull, WorldTrace};

const BULLET_NAMES: [&str; 5] = ["{shot1", "{shot2", "{shot3", "{shot4", "{shot5"];
const MAX_MARKS: usize = 512;

struct Mark {
    model: usize,
    center: Vec3,
    normal: Vec3,
    entity: Option<(usize, usize)>,
}

pub struct Decals {
    models: HashMap<String, usize>,
    marks: VecDeque<Mark>,
}

impl Decals {
    pub fn load(files: &GameFiles, sprites: &mut SpriteScene) -> Self {
        let mut decals = Self {
            models: HashMap::new(),
            marks: VecDeque::new(),
        };
        let Some(bytes) = files.find("decals.wad").and_then(|p| std::fs::read(p).ok()) else {
            return decals;
        };
        let Ok(wad) = Wad::parse(&bytes) else {
            return decals;
        };
        for name in wad.texture_names() {
            let Some(Ok(texture)) = wad.texture(name) else {
                continue;
            };
            let Some(pixels) = texture.pixels else {
                continue;
            };
            let Ok(palette): Result<[[u8; 3]; 256], _> = pixels.palette.try_into() else {
                continue;
            };
            let [indices, ..] = pixels.levels;
            let [width, height] = [texture.width, texture.height];
            // GoldSrc decals use the final palette color and index as opacity.
            // A blue final entry identifies an ordinary masked color decal.
            let format = if matches!(palette, [.., [0, 0, 255]]) {
                TextureFormat::AlphaTest
            } else {
                TextureFormat::IndexAlpha
            };
            decals
                .models
                .insert(name.to_ascii_lowercase(), sprites.models.len());
            sprites.models.push(Sprite {
                orientation: Orientation::Oriented,
                format,
                bounds: [width as i32, height as i32],
                palette,
                frames: vec![Frame::Single(0)],
                images: vec![Image {
                    origin: [-(width as i32) / 2, height as i32 / 2],
                    width,
                    height,
                    pixels: indices,
                }],
            });
        }
        decals
    }

    fn push(&mut self, mark: Mark) {
        if self.marks.len() == MAX_MARKS {
            self.marks.pop_front();
        }
        self.marks.push_back(mark);
    }

    pub fn bullet(&mut self, index: usize, point: Vec3, normal: Vec3) {
        if let Some(&model) = self.models.get(BULLET_NAMES[index % BULLET_NAMES.len()]) {
            self.push(Mark {
                model,
                center: point,
                normal,
                entity: None,
            });
        }
    }

    pub fn network(
        &mut self,
        name: &str,
        origin: Vec3,
        number: i32,
        world: &WorldTrace,
        brushes: &BrushEntities,
    ) {
        let Some(&model) = self.models.get(&name.to_ascii_lowercase()) else {
            return;
        };
        let brush = brushes
            .list
            .iter()
            .find(|b| b.number as i32 == number && !b.hidden && b.angles == Vec3::ZERO);
        let (hull, offset, entity) = if number == 0 {
            (0, Vec3::ZERO, None)
        } else if let Some(brush) = brush {
            (brush.model, brush.origin, Some((brush.number, brush.model)))
        } else {
            return;
        };

        // The wire gives a point near the surface, without its normal.
        let hit = [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z]
            .into_iter()
            .map(|axis| {
                world.trace_model(
                    hull,
                    Hull::Point,
                    offset,
                    origin + axis * 5.0,
                    origin - axis * 5.0,
                )
            })
            .filter(|trace| trace.hit() && !trace.start_solid)
            .min_by(|a, b| {
                a.end
                    .distance_squared(origin)
                    .total_cmp(&b.end.distance_squared(origin))
            });
        if let Some(hit) = hit {
            self.push(Mark {
                model,
                center: hit.end - offset,
                normal: hit.normal,
                entity,
            });
        }
    }

    pub fn draws<'a>(
        &'a self,
        eye: Vec3,
        sprites: &'a SpriteScene,
        brushes: &'a BrushEntities,
    ) -> impl Iterator<Item = SpriteDraw> + 'a {
        self.marks.iter().filter_map(move |mark| {
            let mut center = mark.center + mark.normal * 0.06;
            if let Some((number, model)) = mark.entity {
                let brush = brushes.list.iter().find(|b| {
                    b.number == number && b.model == model && !b.hidden && b.angles == Vec3::ZERO
                })?;
                center += brush.origin;
            }
            if (eye - center).dot(mark.normal) <= 0.0 {
                return None;
            }
            let [width, height] = sprites.models[mark.model].bounds;
            let axis = if mark.normal.z.abs() > 0.99 {
                Vec3::Y
            } else {
                Vec3::Z
            };
            let right = axis.cross(mark.normal).normalize_or_zero();
            let up = mark.normal.cross(right);
            let (r, u) = (right * width as f32 * 0.5, up * height as f32 * 0.5);
            let mode = RenderMode::TransAlpha;
            Some(SpriteDraw {
                model: mark.model,
                image: 0,
                corners: [
                    center - r - u,
                    center - r + u,
                    center + r + u,
                    center + r - u,
                ],
                uvs: QUAD_UVS,
                colors: [[1.0; 4]; 4],
                repeat: false,
                mode,
                sort: Some(SortKey::new(eye.distance_squared(center), mode)),
            })
        })
    }
}
