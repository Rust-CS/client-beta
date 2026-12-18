//! Sprite entities placed by the map, spawned and animated as the game
//! library does it, and turned into quads each frame the way Xash3D's
//! `R_DrawSpriteModel` places them.

use std::collections::HashMap;

use bsp::Entity;
use glam::{Mat4, Vec3};
use sprite::{Orientation, Sprite};

use crate::c_parse::{atof, atoi, vector};
use crate::game_files::GameFiles;
use crate::render_fx::{FX_NO_DISSIPATION, FxRandom, Render, RenderMode, SortKey};
use crate::world_light::WorldLight;

/// `SF_SPRITE_STARTON`: a named `env_sprite` without it starts hidden.
const SF_SPRITE_START_ON: u32 = 1 << 0;
/// `SF_SPRITE_ONCE`: plays its frames once, then hides.
const SF_SPRITE_ONCE: u32 = 1 << 1;
/// The game animates sprites in its think function, every 0.1 seconds.
const THINK_INTERVAL: f32 = 0.1;
/// A glow fades with distance by this over the squared distance.
const GLARE_FALLOFF: f32 = 19000.0;
/// A glow grows by one size for each this many units away.
const GLOW_SCALE_DISTANCE: f32 = 200.0;
/// A glow whose origin sits more than this behind a wall is hidden.
const GLOW_OCCLUSION: f32 = 8.0;
/// cos(1°): a parallel upright sprite seen from straight above or below
/// is not drawn.
const UPRIGHT_LIMIT: f32 = 0.999_848;
/// Oriented sprites move this far back along their forward vector so they
/// do not fight with the wall they decorate.
const ORIENTED_OFFSET: f32 = 0.01;

/// Texture coordinates of a whole image, in `SpriteDraw::corners` order.
pub const QUAD_UVS: [[f32; 2]; 4] = [[0.0, 1.0], [0.0, 0.0], [1.0, 0.0], [1.0, 1.0]];

/// How the game library moves a sprite's frame on.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Animation {
    Still,
    /// `CSprite::Animate`: wraps once the frame passes the last, or hides
    /// for good when `once`.
    Sprite {
        frame_rate: f32,
        once: bool,
    },
    /// `CGlow` and `CCyclerSprite`: wraps on every step.
    Cycle {
        frame_rate: f32,
    },
    /// The frame a server sent.
    Network {
        frame: f32,
    },
}

pub struct SpriteEntity {
    number: usize,
    /// Index into `SpriteScene::models`.
    model: usize,
    origin: Vec3,
    angles: Vec3,
    scale: f32,
    render: Render,
    animation: Animation,
}

/// Where the camera is and which way it looks, for placing sprites.
pub struct View {
    pub eye: Vec3,
    pub forward: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub view_projection: Mat4,
}

/// One sprite quad to draw this frame.
#[derive(Debug, Clone, PartialEq)]
pub struct SpriteDraw {
    pub model: usize,
    /// Index into the model's images.
    pub image: usize,
    /// Bottom left, top left, top right, bottom right.
    pub corners: [Vec3; 4],
    /// Texture coordinates of the corners.
    pub uvs: [[f32; 2]; 4],
    /// The render color and the blend at each corner.
    pub colors: [[f32; 4]; 4],
    /// Where the corners are in the lightmap, for marks on a lit surface.
    pub light_uvs: Option<[[f32; 2]; 4]>,
    /// Set when the texture repeats along v, as on beams.
    pub repeat: bool,
    pub mode: RenderMode,
    /// Set when it sorts with the translucent entities.
    pub sort: Option<SortKey>,
}

/// A quad the client library places itself, shown this frame only.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Card {
    pub model: usize,
    pub frame: usize,
    pub shape: CardShape,
    pub center: Vec3,
    /// Half the width and half the height.
    pub half: (f32, f32),
    pub color: [f32; 4],
    pub mode: RenderMode,
}

/// How a card turns.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CardShape {
    /// Faces the camera, rolled by so many radians.
    Facing(f32),
    /// Stretched along a direction, turned about it to the camera.
    Streak(Vec3),
    /// Lies level.
    Flat,
}

impl Card {
    fn draw(&self, model: &Sprite, view: &View) -> SpriteDraw {
        let (right, up) = match self.shape {
            CardShape::Facing(roll) => {
                let (sin, cos) = roll.sin_cos();
                (
                    view.right * cos + view.up * sin,
                    view.right * -sin + view.up * cos,
                )
            }
            CardShape::Streak(along) => {
                let up = -along.normalize_or_zero();
                let right = up.cross(view.eye - self.center).normalize_or_zero();
                (right, up)
            }
            CardShape::Flat => (Vec3::X, Vec3::Y),
        };
        let (right, up) = (right * self.half.0, up * self.half.1);
        SpriteDraw {
            model: self.model,
            image: model.image(self.frame.min(model.frames.len() - 1) as i32, 0.0),
            corners: [
                self.center - right - up,
                self.center - right + up,
                self.center + right + up,
                self.center + right - up,
            ],
            uvs: QUAD_UVS,
            colors: [self.color; 4],
            light_uvs: None,
            repeat: false,
            mode: self.mode,
            sort: Some(SortKey::new(
                (view.eye - self.center).length_squared(),
                self.mode,
            )),
        }
    }
}

pub struct SpriteScene {
    pub models: Vec<Sprite>,
    pub entities: Vec<SpriteEntity>,
    /// Effects shown this frame only, refilled every frame.
    pub transient: Vec<SpriteEntity>,
    /// Cleared with `transient`.
    pub cards: Vec<Card>,
    random: FxRandom,
    /// Indices into `models` by path, `None` for a sprite that failed.
    loaded: HashMap<String, Option<usize>>,
    /// Models with other images than the renderer has uploaded.
    replaced: Vec<usize>,
}

impl SpriteScene {
    #[cfg(test)]
    pub fn empty() -> Self {
        SpriteScene {
            models: Vec::new(),
            entities: Vec::new(),
            transient: Vec::new(),
            cards: Vec::new(),
            random: FxRandom::default(),
            loaded: HashMap::new(),
            replaced: Vec::new(),
        }
    }

    /// Shows `sprite` wherever model `index` is drawn.
    pub fn replace(&mut self, index: usize, sprite: Sprite) {
        self.models[index] = sprite;
        self.replaced.push(index);
    }

    pub fn take_replaced(&mut self) -> Vec<usize> {
        std::mem::take(&mut self.replaced)
    }

    pub fn spawn(entities: &[Entity], files: &GameFiles) -> Self {
        let mut loader = Loader {
            files,
            loaded: HashMap::new(),
            models: Vec::new(),
        };

        let spawned = entities
            .iter()
            .enumerate()
            .filter_map(|(number, entity)| spawn_one(number, entity, &mut loader))
            .collect();

        SpriteScene {
            models: loader.models,
            entities: spawned,
            transient: Vec::new(),
            cards: Vec::new(),
            random: FxRandom::default(),
            loaded: loader.loaded,
            replaced: Vec::new(),
        }
    }

    /// Loads a sprite that no map entity placed; one that fails is
    /// reported once and skipped.
    pub fn load(&mut self, files: &GameFiles, path: &str) -> Option<usize> {
        let mut loader = Loader {
            files,
            loaded: std::mem::take(&mut self.loaded),
            models: std::mem::take(&mut self.models),
        };
        let index = loader.load(path);
        self.loaded = loader.loaded;
        self.models = loader.models;
        index
    }

    /// The quads to draw this frame: the solid ones first, in entity order,
    /// then those that sort with translucent entities, unsorted.
    pub fn draws(&mut self, seconds: f32, view: &View, world: &WorldLight) -> Vec<SpriteDraw> {
        let mut solid = Vec::new();
        let mut translucent = Vec::new();

        for entity in self.entities.iter_mut().chain(&mut self.transient) {
            let random = self.random.next();
            let model = &self.models[entity.model];
            let Some(frame) = entity.frame(seconds, model) else {
                continue;
            };

            let mut blend = 1.0;
            if entity.render.mode != RenderMode::Normal {
                let fx = entity.render.blend(
                    entity.number,
                    entity.origin,
                    seconds,
                    view.eye,
                    view.forward,
                    random,
                );
                if fx <= 0 {
                    continue;
                }
                blend = fx as f32 / 255.0;
            }

            let Some(draw) = entity.place(model, frame, seconds, blend, view, world) else {
                continue;
            };
            if entity.render.is_opaque() {
                solid.push(draw);
            } else {
                translucent.push(SpriteDraw {
                    sort: Some(SortKey::new(
                        (view.eye - entity.origin).length_squared(),
                        entity.render.mode,
                    )),
                    ..draw
                });
            }
        }

        let models = &self.models;
        translucent.extend(
            self.cards
                .iter()
                .map(|card| card.draw(&models[card.model], view)),
        );

        solid.extend(translucent);
        solid
    }
}

impl SpriteEntity {
    /// A sprite entity as a server sends it, showing `frame`.
    pub fn network(
        number: usize,
        model: usize,
        origin: Vec3,
        angles: Vec3,
        scale: f32,
        render: Render,
        frame: f32,
    ) -> Self {
        SpriteEntity {
            number,
            model,
            origin,
            angles,
            scale,
            render,
            animation: Animation::Network { frame },
        }
    }

    /// The `frame` the game library has set by `seconds`, or `None` once
    /// a play-once sprite has hidden itself. The game steps it each think;
    /// summing the steps gives the same value up to rounding.
    fn frame(&self, seconds: f32, model: &Sprite) -> Option<f32> {
        let max_frame = (model.frames.len() - 1) as f32;
        let thinks = (seconds / THINK_INTERVAL).floor();

        match self.animation {
            Animation::Still => Some(0.0),
            Animation::Network { frame } => Some(frame),
            Animation::Sprite { frame_rate, once } => {
                let frame = frame_rate * THINK_INTERVAL * thinks;
                if frame <= max_frame {
                    Some(frame)
                } else if once {
                    None
                } else if max_frame > 0.0 {
                    Some(frame % max_frame)
                } else {
                    Some(frame)
                }
            }
            Animation::Cycle { frame_rate } => {
                let frame = frame_rate * THINK_INTERVAL * thinks;
                Some(if max_frame > 0.0 {
                    frame % max_frame
                } else {
                    frame
                })
            }
        }
    }

    /// The quad of this sprite as the camera sees it, or `None` when the
    /// engine skips it.
    fn place(
        &self,
        model: &Sprite,
        frame: f32,
        seconds: f32,
        mut blend: f32,
        view: &View,
        world: &WorldLight,
    ) -> Option<SpriteDraw> {
        let mut origin = self.origin;
        let mut scale = self.scale;

        if self.render.mode == RenderMode::Glow {
            let clip = view.view_projection * origin.extend(1.0);
            if clip.w <= 0.0 || clip.x.abs() > clip.w || clip.y.abs() > clip.w {
                return None;
            }

            let distance = (origin - view.eye).length();
            if let Some(hit) = world.first_solid(view.eye, origin)
                && (origin - hit).length() > GLOW_OCCLUSION
            {
                return None;
            }
            if self.render.fx != FX_NO_DISSIPATION {
                blend *= (GLARE_FALLOFF / (distance * distance)).clamp(0.05, 1.0);
                scale *= distance / GLOW_SCALE_DISTANCE;
            }
            if blend <= 0.01 {
                return None;
            }
        }

        let mut orientation = model.orientation;
        if orientation == Orientation::Parallel && self.angles.z != 0.0 {
            orientation = Orientation::ParallelOriented;
        }
        let (right, up) = match orientation {
            Orientation::Oriented => {
                let (forward, right, up) = angle_vectors(self.angles);
                origin -= forward * ORIENTED_OFFSET;
                (right, up)
            }
            Orientation::FacingUpright => {
                let right = Vec3::new(origin.y - view.eye.y, -(origin.x - view.eye.x), 0.0);
                (right.normalize_or_zero(), Vec3::Z)
            }
            Orientation::ParallelUpright => {
                if view.forward.z.abs() > UPRIGHT_LIMIT {
                    return None;
                }
                let right = Vec3::new(view.forward.y, -view.forward.x, 0.0);
                (right.normalize_or_zero(), Vec3::Z)
            }
            Orientation::ParallelOriented => {
                let (sin, cos) = self.angles.z.to_radians().sin_cos();
                (
                    view.right * cos + view.up * sin,
                    view.right * -sin + view.up * cos,
                )
            }
            Orientation::Parallel => (view.right, view.up),
        };

        let image = model.image(frame as i32, seconds);
        let bounds = &model.images[image];
        let corner = |vertical: f32, horizontal: f32| {
            origin + up * (vertical * scale) + right * (horizontal * scale)
        };
        let corners = [
            corner(bounds.down(), bounds.left()),
            corner(bounds.up(), bounds.left()),
            corner(bounds.up(), bounds.right()),
            corner(bounds.down(), bounds.right()),
        ];

        // Mappers leave the color at 0 0 0 to mean none.
        let [red, green, blue] = if self.render.color == [0, 0, 0] {
            [1.0; 3]
        } else {
            self.render.color.map(|channel| f32::from(channel) / 255.0)
        };

        Some(SpriteDraw {
            model: self.model,
            image,
            corners,
            uvs: QUAD_UVS,
            colors: [[red, green, blue, blend]; 4],
            light_uvs: None,
            repeat: false,
            mode: self.render.mode,
            sort: None,
        })
    }
}

/// `AngleVectors`: forward, right and up of pitch, yaw and roll in
/// degrees.
pub fn angle_vectors(angles: Vec3) -> (Vec3, Vec3, Vec3) {
    let [pitch, yaw, roll] = angles.to_array().map(f32::to_radians);
    let (sp, cp) = pitch.sin_cos();
    let (sy, cy) = yaw.sin_cos();
    let (sr, cr) = roll.sin_cos();

    (
        Vec3::new(cp * cy, cp * sy, -sp),
        Vec3::new(-sr * sp * cy + cr * sy, -sr * sp * sy - cr * cy, -sr * cp),
        Vec3::new(cr * sp * cy + sr * sy, cr * sp * sy - sr * cy, cr * cp),
    )
}

struct Loader<'a> {
    files: &'a GameFiles,
    loaded: HashMap<String, Option<usize>>,
    models: Vec<Sprite>,
}

impl Loader<'_> {
    /// Loads a sprite once; one that fails is reported once and skipped.
    fn load(&mut self, path: &str) -> Option<usize> {
        let key = path
            .trim_start_matches(['/', '\\'])
            .replace('\\', "/")
            .to_ascii_lowercase();
        if let Some(index) = self.loaded.get(&key) {
            return *index;
        }

        let read = || -> Result<Sprite, Box<dyn std::error::Error>> {
            use std::path::PathBuf;
            use std::sync::{Mutex, OnceLock};
            use std::time::SystemTime;

            type CacheKey = (PathBuf, u64, Option<SystemTime>);
            static CACHE: OnceLock<Mutex<HashMap<CacheKey, Sprite>>> = OnceLock::new();
            const MAX_CACHED_SPRITES: usize = 1024;

            let found = self.files.find(&key).ok_or("file not found")?;
            let cache_key = std::fs::metadata(&found)
                .ok()
                .map(|meta| (found.clone(), meta.len(), meta.modified().ok()));
            if let Some(ck) = &cache_key
                && let Ok(guard) = CACHE.get_or_init(|| Mutex::new(HashMap::new())).lock()
                && let Some(cached) = guard.get(ck)
            {
                return Ok(cached.clone());
            }
            let parsed = sprite::parse(&std::fs::read(found)?)?;
            if let Some(ck) = cache_key
                && let Ok(mut guard) = CACHE.get_or_init(|| Mutex::new(HashMap::new())).lock()
            {
                if guard.len() >= MAX_CACHED_SPRITES {
                    guard.clear();
                }
                guard.insert(ck, parsed.clone());
            }
            Ok(parsed)
        };
        let index = match read() {
            Ok(model) => {
                self.models.push(model);
                Some(self.models.len() - 1)
            }
            Err(error) => {
                eprintln!("sprite {key}: {error}");
                None
            }
        };
        self.loaded.insert(key, index);
        index
    }
}

fn spawn_one(number: usize, entity: &Entity, loader: &mut Loader) -> Option<SpriteEntity> {
    let key = |name: &str| entity.get(name).unwrap_or("");
    let class_name = entity.class_name()?;
    if !matches!(class_name, "env_sprite" | "env_glow" | "cycler_sprite") {
        return None;
    }
    let path = entity.get("model")?;
    if !path.to_ascii_lowercase().ends_with(".spr") {
        return None;
    }

    let flags = atoi(key("spawnflags")) as u32;
    if class_name == "env_sprite"
        && !key("targetname").is_empty()
        && flags & SF_SPRITE_START_ON == 0
    {
        return None;
    }

    let model = loader.load(path)?;
    let max_frame = (loader.models[model].frames.len() - 1) as f32;
    let frame_rate = atof(key("framerate"));

    let mut angles = match entity.get("angles") {
        Some(angles) => Vec3::from_array(vector(angles)),
        None => Vec3::new(0.0, atof(key("angle")), 0.0),
    };
    let animation = match class_name {
        "env_sprite" => {
            // Worldcraft sets only the yaw; the sprite wants it as roll.
            if angles.y != 0.0 && angles.z == 0.0 {
                angles.z = angles.y;
                angles.y = 0.0;
            }
            let once = flags & SF_SPRITE_ONCE != 0;
            if (frame_rate != 0.0 && max_frame > 1.0) || once {
                Animation::Sprite { frame_rate, once }
            } else {
                Animation::Still
            }
        }
        _ if max_frame > 1.0 && frame_rate != 0.0 => Animation::Cycle { frame_rate },
        _ => Animation::Still,
    };

    let scale = atof(key("scale"));

    Some(SpriteEntity {
        number,
        model,
        origin: Vec3::from_array(vector(key("origin"))),
        angles,
        scale: if scale > 0.0 { scale } else { 1.0 },
        render: Render::from_entity(entity),
        animation,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sprite::{Frame, Image, TextureFormat};

    fn model(frames: usize) -> Sprite {
        Sprite {
            orientation: Orientation::Parallel,
            format: TextureFormat::Additive,
            bounds: [8, 8],
            palette: [[0; 3]; 256],
            frames: (0..frames).map(Frame::Single).collect(),
            images: (0..frames)
                .map(|_| Image {
                    origin: [-4, 4],
                    width: 8,
                    height: 8,
                    pixels: vec![0; 64],
                })
                .collect(),
        }
    }

    fn entity(animation: Animation) -> SpriteEntity {
        SpriteEntity {
            number: 1,
            model: 0,
            origin: Vec3::ZERO,
            angles: Vec3::ZERO,
            scale: 1.0,
            render: Render {
                mode: RenderMode::TransAdd,
                amount: 255,
                color: [0, 0, 0],
                fx: 0,
            },
            animation,
        }
    }

    #[test]
    fn sprites_wrap_past_the_last_frame_and_play_once_hides() {
        let model = model(5);
        let looping = entity(Animation::Sprite {
            frame_rate: 10.0,
            once: false,
        });
        let once = entity(Animation::Sprite {
            frame_rate: 10.0,
            once: true,
        });

        assert_eq!(looping.frame(0.35, &model), Some(3.0));
        assert_eq!(looping.frame(0.4, &model), Some(4.0));
        assert_eq!(looping.frame(0.5, &model), Some(1.0));
        assert_eq!(once.frame(0.45, &model), Some(4.0));
        assert_eq!(once.frame(0.5, &model), None);
    }

    #[test]
    fn glows_wrap_on_every_step() {
        let model = model(5);
        let glow = entity(Animation::Cycle { frame_rate: 10.0 });

        assert_eq!(glow.frame(0.4, &model), Some(0.0));
        assert_eq!(glow.frame(0.75, &model), Some(3.0));
    }

    #[test]
    fn parallel_sprites_face_the_view_plane() {
        let model = model(1);
        let sprite = SpriteEntity {
            origin: Vec3::new(100.0, 0.0, 0.0),
            scale: 2.0,
            ..entity(Animation::Still)
        };
        let view = View {
            eye: Vec3::ZERO,
            forward: Vec3::X,
            right: Vec3::NEG_Y,
            up: Vec3::Z,
            view_projection: Mat4::IDENTITY,
        };
        let world = WorldLight::empty();

        let draw = sprite.place(&model, 0.0, 0.0, 1.0, &view, &world).unwrap();

        assert_eq!(draw.corners[0], Vec3::new(100.0, 8.0, -8.0));
        assert_eq!(draw.corners[2], Vec3::new(100.0, -8.0, 8.0));
        assert_eq!(draw.colors, [[1.0, 1.0, 1.0, 1.0]; 4]);
    }
}
