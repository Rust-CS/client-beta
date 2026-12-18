//! Studio model entities placed by the map, spawned as the game library
//! spawns them, and posed each frame.

use std::collections::HashMap;

use bsp::Entity;
use glam::Vec3;
use studio::StudioModel;
use studio::pose::{
    AnimationState, Gait, Matrix3x4, Transition, bone_matrices, entity_matrix,
    merged_bone_matrices, player_bone_matrices,
};

use crate::c_parse::{atof, atoi, vector};
use crate::dlights::{self, ActiveLight};
use crate::frustum::Frustum;
use crate::game_files::GameFiles;
use crate::light_styles::STYLE_COUNT;
use crate::render_fx::{FX_GLOW_SHELL, FxRandom, Render, RenderMode};
use crate::world_light::{ModelLight, WorldLight};

/// The model a hostage gets when the map names none.
const DEFAULT_HOSTAGE_MODEL: &str = "models/scientist.mdl";
/// `ACT_IDLE`, the activity a hostage starts in.
const IDLE_ACTIVITY: i32 = 1;
/// How far a falling item or hostage is looked for a floor under it.
const FALL_REACH: f32 = 8192.0;

/// `CArmoury::m_ItemModels`, indexed by the `item` key.
const ARMOURY_MODELS: [&str; 19] = [
    "models/w_mp5.mdl",
    "models/w_tmp.mdl",
    "models/w_p90.mdl",
    "models/w_mac10.mdl",
    "models/w_ak47.mdl",
    "models/w_sg552.mdl",
    "models/w_m4a1.mdl",
    "models/w_aug.mdl",
    "models/w_scout.mdl",
    "models/w_g3sg1.mdl",
    "models/w_awp.mdl",
    "models/w_m3.mdl",
    "models/w_xm1014.mdl",
    "models/w_m249.mdl",
    "models/w_flashbang.mdl",
    "models/w_hegrenade.mdl",
    "models/w_kevlar.mdl",
    "models/w_assault.mdl",
    "models/w_smokegrenade.mdl",
];

/// A model on another's bones (`MOVETYPE_FOLLOW`).
#[derive(Debug, Clone, Copy)]
pub struct Worn {
    pub model: usize,
    pub skin: i32,
    pub body: i32,
}

#[derive(Clone)]
pub struct ModelEntity {
    /// Index into `StudioScene::models`.
    pub model: usize,
    pub origin: Vec3,
    pub angles: Vec3,
    pub skin: i32,
    pub body: i32,
    pub state: AnimationState,
    /// The legs of a player, which make it a player model.
    pub gait: Option<Gait>,
    /// A model carried on its bones, such as a player's weapon.
    pub carried: Option<usize>,
    /// Models that follow this one, such as hats.
    pub worn: Vec<Worn>,
    /// The sequence it is fading in from.
    pub transition: Option<Transition>,
    /// The entity number a server gave it.
    pub number: Option<usize>,
    /// How often a server restarted its animation, which a new `anim_time`
    /// does not say: a player's is new with every packet.
    pub starts: Option<u32>,
    /// The gun in the player's hands: drawn in front of the world.
    pub view_model: bool,
    /// Mirror the viewmodel on X (`cl_righthand` 1 → right hand).
    pub mirror_view: bool,
    pub render: Render,
}

/// Units a glow shell swells for each step of `renderamt`.
const SHELL_WIDTH: f32 = 0.05;

/// One model to draw this frame.
#[derive(Clone)]
pub struct StudioDraw {
    pub model: usize,
    pub skin: i32,
    pub body: i32,
    pub bones: Vec<Matrix3x4>,
    pub light: ModelLight,
    /// Drawn in front of everything, see `ModelEntity::view_model`.
    pub view_model: bool,
    /// Use the mirrored pipeline / bone flip (`cl_righthand`).
    pub mirror_view: bool,
    pub mode: RenderMode,
    /// Opacity 0..=1 from `CL_FxBlend`.
    pub blend: f32,
    /// RGB tint for `TransColor`; otherwise the light color.
    pub tint: [f32; 3],
    /// A glow shell: the model swollen by this many units, in `tint`.
    pub shell: Option<f32>,
}

/// Attachments of a visible model. The index identifies the source entity
/// across the permanent and transient arrays, including culled entries.
pub struct Attachments {
    pub studio_index: usize,
    /// The entity number a server gave it.
    pub number: Option<usize>,
    pub points: Vec<Vec3>,
}

pub struct StudioScene {
    pub models: Vec<StudioModel>,
    /// The game's `sprites/shellchrome.spr`, the skin of glow shells.
    pub shell: Option<studio::Texture>,
    pub entities: Vec<ModelEntity>,
    /// Models shown this frame only, refilled every frame.
    pub transient: Vec<ModelEntity>,
    /// Indices into `models` by path, `None` for a model that failed.
    loaded: HashMap<String, Option<usize>>,
    random: FxRandom,
    /// Of each model, how far from each bone its vertices reach.
    reach: Vec<Vec<f32>>,
}

fn shell_texture(files: &GameFiles) -> Option<studio::Texture> {
    let data = std::fs::read(files.find("sprites/shellchrome.spr")?).ok()?;
    let mut sprite = sprite::parse(&data).ok()?;
    let image = sprite.images.drain(..).next()?;
    Some(studio::Texture {
        name: "shellchrome".into(),
        flags: 0,
        width: image.width,
        height: image.height,
        pixels: image.pixels,
        palette: sprite.palette,
    })
}

impl StudioScene {
    pub fn spawn(entities: &[Entity], files: &GameFiles, world: &WorldLight) -> Self {
        let mut loader = Loader {
            files,
            loaded: HashMap::new(),
            models: Vec::new(),
        };
        let mut random = Random(0x2545_f491);

        let spawned = entities
            .iter()
            .filter_map(|entity| spawn_one(entity, &mut loader, world, &mut random))
            .collect();

        StudioScene {
            models: loader.models,
            shell: shell_texture(files),
            entities: spawned,
            transient: Vec::new(),
            loaded: loader.loaded,
            random: FxRandom::default(),
            reach: Vec::new(),
        }
    }

    /// Loads a model that no map entity placed; one that fails is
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

    /// The models to draw this frame, and the attachment points of the
    /// server's entities among them. Those outside `frustum` are not drawn
    /// but still have attachments: their muzzle flashes light the view.
    pub fn draws(
        &mut self,
        seconds: f32,
        world: &WorldLight,
        styles: &[u32; STYLE_COUNT],
        eye: Vec3,
        forward: Vec3,
        lights: &[ActiveLight],
        frustum: Option<&Frustum>,
        mut in_pvs: impl FnMut(Vec3) -> bool,
    ) -> (Vec<StudioDraw>, Vec<Attachments>) {
        for model in &self.models[self.reach.len()..] {
            self.reach.push(bone_reach(model));
        }
        let in_sight = |reach: &[f32], bones: &[Matrix3x4]| {
            frustum.is_none_or(|frustum| {
                let (mins, maxs) = posed_bounds(reach, bones);
                !frustum.hides_box(mins, maxs)
            })
        };

        let entity_count = self.entities.len();
        let total = entity_count + self.transient.len();
        let mut appearance = Vec::with_capacity(total);
        for index in 0..total {
            let random = self.random.next();
            let entity = if index < entity_count {
                &mut self.entities[index]
            } else {
                &mut self.transient[index - entity_count]
            };
            let number = entity.number.unwrap_or(index);
            let blend_byte =
                entity
                    .render
                    .blend(number, entity.origin, seconds, eye, forward, random);
            let culled = !entity.view_model && !in_pvs(entity.origin);
            let skip = culled || (entity.render.mode != RenderMode::Normal && blend_byte <= 0);
            let blend = if entity.render.mode == RenderMode::Normal {
                1.0
            } else {
                blend_byte as f32 / 255.0
            };
            let mode = entity.render.mode;
            let tint = match mode {
                RenderMode::TransColor => entity.render.color.map(|c| c as f32 / 255.0),
                _ => [1.0, 1.0, 1.0],
            };
            appearance.push((skip, blend, mode, tint));
        }

        let mut draws = Vec::with_capacity(total);
        let mut attachments = Vec::new();
        for index in 0..total {
            let (skip, blend, mode, tint) = appearance[index];
            if skip {
                continue;
            }
            let entity = if index < entity_count {
                &self.entities[index]
            } else {
                &self.transient[index - entity_count]
            };
            let model = &self.models[entity.model];
            let mut root = entity_matrix(entity.origin.to_array(), entity.angles.to_array());
            if entity.view_model && entity.mirror_view {
                // Counter-Strike's view models are built for the left
                // hand; mirroring the model's sideways axis moves them
                // into the right (`cl_righthand 1`).
                for row in &mut root {
                    row[1] = -row[1];
                }
            }
            let bones = match entity.gait {
                Some(gait) => player_bone_matrices(
                    model,
                    &entity.state,
                    gait,
                    entity.transition.as_ref(),
                    seconds,
                    &root,
                ),
                None => bone_matrices(
                    model,
                    &entity.state,
                    entity.transition.as_ref(),
                    seconds,
                    &root,
                ),
            };
            let light = || {
                let mut light = world.model_light(entity.origin, styles);
                dlights::light_model(
                    &mut light.ambient,
                    &mut light.shade,
                    &mut light.color,
                    entity.origin,
                    lights,
                );
                light
            };
            let first_draw = draws.len();
            let mut shared_light = None;
            let mut points = attachment_points(model, &bones);

            if let Some(carried) = entity.carried {
                let carried_bones = merged_bone_matrices(
                    &self.models[carried],
                    &entity.state,
                    seconds,
                    &root,
                    model,
                    &bones,
                );
                // The engine works out the attachments again for the
                // weapon, so they end up the weapon's: its muzzle.
                let carried_points = attachment_points(&self.models[carried], &carried_bones);
                if !carried_points.is_empty() {
                    points = carried_points;
                }
                if entity.view_model || in_sight(&self.reach[carried], &carried_bones) {
                    draws.push(StudioDraw {
                        model: carried,
                        skin: 0,
                        body: 0,
                        bones: carried_bones,
                        light: *shared_light.get_or_insert_with(light),
                        view_model: entity.view_model,
                        mirror_view: entity.mirror_view,
                        mode,
                        blend,
                        tint,
                        shell: None,
                    });
                }
            }
            for worn in &entity.worn {
                let worn_bones = merged_bone_matrices(
                    &self.models[worn.model],
                    &entity.state,
                    seconds,
                    &root,
                    model,
                    &bones,
                );
                if in_sight(&self.reach[worn.model], &worn_bones) {
                    draws.push(StudioDraw {
                        model: worn.model,
                        skin: worn.skin,
                        body: worn.body,
                        bones: worn_bones,
                        light: *shared_light.get_or_insert_with(light),
                        view_model: entity.view_model,
                        mirror_view: entity.mirror_view,
                        mode,
                        blend,
                        tint,
                        shell: None,
                    });
                }
            }
            if entity.view_model || in_sight(&self.reach[entity.model], &bones) {
                draws.push(StudioDraw {
                    model: entity.model,
                    skin: entity.skin,
                    body: entity.body,
                    bones,
                    light: *shared_light.get_or_insert_with(light),
                    view_model: entity.view_model,
                    mirror_view: entity.mirror_view,
                    mode,
                    blend,
                    tint,
                    shell: None,
                });
            }
            // `kRenderFxGlowShell`, as plugins mark players: what was just
            // drawn once more, swollen and glowing.
            if entity.render.fx == FX_GLOW_SHELL && self.shell.is_some() {
                let width = entity.render.amount as f32 * SHELL_WIDTH;
                let color = entity.render.color.map(|c| f32::from(c) / 255.0);
                for index in first_draw..draws.len() {
                    let shell = StudioDraw {
                        mode: RenderMode::TransAdd,
                        tint: color,
                        shell: Some(width),
                        ..draws[index].clone()
                    };
                    draws.push(shell);
                }
            }
            attachments.push(Attachments {
                studio_index: index,
                number: entity.number,
                points,
            });
        }
        (draws, attachments)
    }
}

impl StudioScene {
    /// Prints every placed model with its pose at the map's start and the
    /// light it gets.
    pub fn dump(&mut self, world: &WorldLight, styles: &[u32; STYLE_COUNT]) {
        let draws = self
            .draws(0.0, world, styles, Vec3::ZERO, Vec3::X, &[], None, |_| true)
            .0;
        for (draw, entity) in draws.iter().zip(&self.entities) {
            let model = &self.models[draw.model];
            let sequence = model
                .sequences
                .get(entity.state.sequence)
                .map_or("-", |sequence| sequence.label.as_str());

            let mut mins = Vec3::splat(f32::INFINITY);
            let mut maxs = Vec3::splat(f32::NEG_INFINITY);
            for part in &model.body_parts {
                let Some(sub_model) = part.model_for(entity.body) else {
                    continue;
                };
                for (vertex, &bone) in sub_model.vertices.iter().zip(&sub_model.vertex_bones) {
                    let m = &draw.bones[usize::from(bone)];
                    let point = Vec3::from_array(std::array::from_fn(|row| {
                        m[row][0] * vertex[0]
                            + m[row][1] * vertex[1]
                            + m[row][2] * vertex[2]
                            + m[row][3]
                    })) - entity.origin;
                    mins = mins.min(point);
                    maxs = maxs.max(point);
                }
            }

            let light = &draw.light;
            println!(
                "{} at {:.0} angles {:.0} seq {} skin {} body {}: extent {:.1}..{:.1}, light ambient {:.0} shade {:.0} color {:.2} dir {:.2}",
                model.name,
                entity.origin,
                entity.angles,
                sequence,
                entity.skin,
                entity.body,
                mins,
                maxs,
                light.ambient,
                light.shade,
                light.color,
                light.direction,
            );
        }
    }
}

/// How far from each bone the vertices it moves reach, whatever the body.
fn bone_reach(model: &StudioModel) -> Vec<f32> {
    let mut reach = vec![0.0_f32; model.bones.len()];
    for sub_model in model.body_parts.iter().flat_map(|part| &part.models) {
        for (vertex, &bone) in sub_model.vertices.iter().zip(&sub_model.vertex_bones) {
            let reach = &mut reach[usize::from(bone)];
            *reach = reach.max(Vec3::from_array(*vertex).length());
        }
    }
    reach
}

/// A box around every vertex of a posed model. Bones turn and move but do
/// not stretch, so each keeps its vertices within its reach.
fn posed_bounds(reach: &[f32], bones: &[Matrix3x4]) -> (Vec3, Vec3) {
    let mut mins = Vec3::splat(f32::INFINITY);
    let mut maxs = Vec3::splat(f32::NEG_INFINITY);
    for (bone, &reach) in bones.iter().zip(reach) {
        let at = Vec3::new(bone[0][3], bone[1][3], bone[2][3]);
        // Bones without vertices do not count.
        if reach > 0.0 {
            mins = mins.min(at - reach);
            maxs = maxs.max(at + reach);
        }
    }
    (mins, maxs)
}

struct Loader<'a> {
    files: &'a GameFiles,
    loaded: HashMap<String, Option<usize>>,
    models: Vec<StudioModel>,
}

impl Loader<'_> {
    /// Loads a model once; a model that fails is reported once and skipped.
    fn load(&mut self, path: &str) -> Option<usize> {
        let key = path
            .trim_start_matches(['/', '\\'])
            .replace('\\', "/")
            .to_ascii_lowercase();
        if let Some(index) = self.loaded.get(&key) {
            return *index;
        }

        let index = match read_model(self.files, &key) {
            Ok(model) => {
                self.models.push(model);
                Some(self.models.len() - 1)
            }
            Err(error) => {
                eprintln!("model {key}: {error}");
                None
            }
        };
        self.loaded.insert(key, index);
        index
    }
}

pub fn read_model(
    files: &GameFiles,
    path: &str,
) -> Result<StudioModel, Box<dyn std::error::Error>> {
    use std::path::PathBuf;
    use std::sync::{Mutex, OnceLock};
    use std::time::SystemTime;

    type CacheKey = (PathBuf, u64, Option<SystemTime>);
    static CACHE: OnceLock<Mutex<HashMap<CacheKey, StudioModel>>> = OnceLock::new();
    const MAX_CACHED_MODELS: usize = 512;

    let main_path = files.find(path).ok_or("file not found")?;
    let cache_key = std::fs::metadata(&main_path)
        .ok()
        .map(|meta| (main_path.clone(), meta.len(), meta.modified().ok()));

    if let Some(key) = &cache_key
        && let Ok(guard) = CACHE.get_or_init(|| Mutex::new(HashMap::new())).lock()
        && let Some(cached) = guard.get(key)
    {
        return Ok(cached.clone());
    }

    let read = |path: &str| -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let found = files.find(path).ok_or("file not found")?;
        Ok(std::fs::read(found)?)
    };
    let stem = path.strip_suffix(".mdl").unwrap_or(path);

    let data = std::fs::read(&main_path)?;
    let companions = studio::companions(&data)?;
    let textures = if companions.texture_file {
        Some(read(&format!("{stem}t.mdl"))?)
    } else {
        None
    };
    let groups = (1..=companions.sequence_groups)
        .map(|group| read(&format!("{stem}{group:02}.mdl")))
        .collect::<Result<Vec<_>, _>>()?;
    let group_slices: Vec<&[u8]> = groups.iter().map(Vec::as_slice).collect();

    let model = studio::parse(&data, textures.as_deref(), &group_slices)?;
    if let Some(key) = cache_key
        && let Ok(mut guard) = CACHE.get_or_init(|| Mutex::new(HashMap::new())).lock()
    {
        if guard.len() >= MAX_CACHED_MODELS {
            guard.clear();
        }
        guard.insert(key, model.clone());
    }
    Ok(model)
}

fn spawn_one(
    entity: &Entity,
    loader: &mut Loader,
    world: &WorldLight,
    random: &mut Random,
) -> Option<ModelEntity> {
    let key = |name: &str| entity.get(name).unwrap_or("");
    let mut origin = Vec3::from_array(vector(key("origin")));
    let angles = match entity.get("angles") {
        Some(angles) => Vec3::from_array(vector(angles)),
        None => Vec3::new(0.0, atof(key("angle")), 0.0),
    };
    let mut state = AnimationState {
        sequence: usize::try_from(atoi(key("sequence"))).unwrap_or(0),
        frame: atof(key("frame")),
        frame_rate: atof(key("framerate")),
        ..AnimationState::default()
    };
    let drop_to_floor = |origin: Vec3| {
        world
            .first_solid(origin, origin - Vec3::new(0.0, 0.0, FALL_REACH))
            .unwrap_or(origin)
    };

    let model = match entity.class_name()? {
        "cycler" => {
            let model = loader.load(entity.get("model")?)?;
            // ResetSequenceInfo plays the sequence, unless the mapper picked
            // a pose.
            state.frame_rate = if state.sequence != 0 || state.frame != 0.0 {
                0.0
            } else {
                1.0
            };
            model
        }
        "cycler_sprite" => {
            let path = entity.get("model")?;
            if !path.to_ascii_lowercase().ends_with(".mdl") {
                return None;
            }
            loader.load(path)?
        }
        "hostage_entity" => {
            let path = entity
                .get("model")
                .filter(|path| !path.is_empty())
                .unwrap_or(DEFAULT_HOSTAGE_MODEL);
            let model = loader.load(path)?;
            state.sequence =
                lookup_activity(&loader.models[model], IDLE_ACTIVITY, random).unwrap_or(0);
            state.frame = 0.0;
            state.frame_rate = 1.0;
            origin = drop_to_floor(origin);
            model
        }
        "armoury_entity" => {
            let item = usize::try_from(atoi(key("item"))).ok()?;
            let model = loader.load(ARMOURY_MODELS.get(item)?)?;
            origin = drop_to_floor(origin);
            model
        }
        _ => return None,
    };

    Some(ModelEntity {
        model,
        origin,
        angles,
        skin: atoi(key("skin")).max(0),
        body: atoi(key("body")),
        state,
        gait: None,
        carried: None,
        worn: Vec::new(),
        transition: None,
        number: None,
        starts: None,
        view_model: false,
        mirror_view: false,
        render: Render::from_entity(entity),
    })
}

/// The attachments of `model` posed by `bones`, in world space.
fn attachment_points(model: &StudioModel, bones: &[Matrix3x4]) -> Vec<Vec3> {
    model
        .attachments
        .iter()
        .filter_map(|attachment| {
            let matrix = bones.get(attachment.bone)?;
            let [x, y, z] = attachment.origin;
            Some(Vec3::from_array(
                matrix.map(|row| row[0] * x + row[1] * y + row[2] * z + row[3]),
            ))
        })
        .collect()
}

/// `LookupActivity`: a sequence of the activity, picked at random with the
/// sequences' weights.
fn lookup_activity(model: &StudioModel, activity: i32, random: &mut Random) -> Option<usize> {
    let mut total = 0;
    let mut chosen = None;

    for (index, sequence) in model.sequences.iter().enumerate() {
        if sequence.activity != activity {
            continue;
        }
        total += sequence.activity_weight;
        if total == 0 || random.below(total) < sequence.activity_weight {
            chosen = Some(index);
        }
    }

    chosen
}

/// Stands in for the game's random numbers until a server picks them.
struct Random(u32);

impl Random {
    fn below(&mut self, limit: i32) -> i32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 % limit.max(1) as u32) as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posed_bounds_hold_every_turn_of_a_bone() {
        let turned = |yaw: f32| entity_matrix([100.0, 0.0, 0.0], [0.0, yaw, 0.0]);
        let vertex = Vec3::new(3.0, 4.0, 0.0);
        for yaw in [0.0, 33.0, 90.0, 200.0] {
            let bone = turned(yaw);
            // The second bone moves nothing, so it does not count.
            let still = entity_matrix([-500.0; 3], [0.0; 3]);
            let (mins, maxs) = posed_bounds(&[vertex.length(), 0.0], &[bone, still]);

            let point = Vec3::from_array(
                bone.map(|[x, y, z, offset]| Vec3::new(x, y, z).dot(vertex) + offset),
            );
            assert!(point.cmpge(mins - 1e-3).all() && point.cmple(maxs + 1e-3).all());
            assert_eq!(mins.x, 95.0);
        }
    }
}
