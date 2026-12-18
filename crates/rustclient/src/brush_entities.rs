//! Entities drawn with a model of the map (`"model" "*N"`), in the state the
//! game library leaves them in right after spawning. Class behaviour follows
//! ReGameDLL; how the engine draws them follows Xash3D's renderer.

use bsp::{Entity, Model};
use glam::{Mat4, Vec3, Vec4};

use crate::c_parse::{atof, atoi, vector};
use crate::render_fx::{FxRandom, Render, RenderMode, SortKey};

/// `button_target` starts pressed, showing its alternate frames.
const SF_BUTTON_TARGET_ON: u32 = 1;
const SF_DOOR_START_OPEN: u32 = 1 << 0;
const SF_DOOR_ROTATE_BACKWARDS: u32 = 1 << 1;
const SF_DOOR_ROTATE_Z: u32 = 1 << 6;
const SF_DOOR_ROTATE_X: u32 = 1 << 7;
const SF_WALL_TOGGLE_START_OFF: u32 = 1 << 0;
const SF_PUSH_BREAKABLE: u32 = 1 << 7;
const SF_TRACKTRAIN_NOPITCH: u32 = 1 << 0;

/// Translucent entities sort by squared distance to the eye, except
/// alpha-tested brushes, which sort as if this far and so go first.
const ALPHA_TESTED_SORT_DISTANCE: f32 = 1_000_000_000.0;

#[derive(Debug, Clone, PartialEq)]
pub struct BrushEntity {
    /// Position in the entity lump, the world being 0. Pulsing effects use
    /// it to fall out of step with each other.
    pub number: usize,
    /// Index into the Models lump.
    pub model: usize,
    pub classname: String,
    pub friction: f32,
    pub collision_origin: Vec3,
    pub push_velocity: Vec3,
    pub origin: Vec3,
    pub angles: Vec3,
    /// The middle of the model's bounds, in model space.
    pub center: Vec3,
    /// Model-space AABB (for PVS / fat visibility).
    pub local_mins: Vec3,
    pub local_maxs: Vec3,
    pub render: Render,
    /// Amplitude of the waves on its liquid surfaces.
    pub wave_height: f32,
    /// Not 0 switches its textures to their alternate frames.
    pub frame: f32,
    /// Left out of the frame: a server did not send it this packet.
    pub hidden: bool,
    /// Sent with `EF_NODRAW`: in the way but not seen.
    pub nodraw: bool,
    /// Players collide with it.
    pub solid: bool,
}

impl BrushEntity {
    /// Model space to world space, as Xash3D's `Matrix4x4_CreateFromEntity`
    /// builds it: positive pitch tilts the model's front down.
    pub fn transform(&self) -> Mat4 {
        let [pitch, yaw, roll] = self.angles.to_array().map(f32::to_radians);
        let (sp, cp) = pitch.sin_cos();
        let (sy, cy) = yaw.sin_cos();
        let (sr, cr) = roll.sin_cos();

        Mat4::from_cols(
            Vec4::new(cp * cy, cp * sy, -sp, 0.0),
            Vec4::new(sr * sp * cy - cr * sy, sr * sp * sy + cr * cy, sr * cp, 0.0),
            Vec4::new(cr * sp * cy + sr * sy, cr * sp * sy - sr * cy, cr * cp, 0.0),
            self.origin.extend(1.0),
        )
    }

    /// Opaque entities draw right after the world, unsorted.
    pub fn is_opaque(&self) -> bool {
        self.render.is_opaque()
    }

    /// World-space AABB of the placed brush (corners of the local box).
    pub fn world_aabb(&self) -> (Vec3, Vec3) {
        let corners = [
            Vec3::new(self.local_mins.x, self.local_mins.y, self.local_mins.z),
            Vec3::new(self.local_mins.x, self.local_mins.y, self.local_maxs.z),
            Vec3::new(self.local_mins.x, self.local_maxs.y, self.local_mins.z),
            Vec3::new(self.local_mins.x, self.local_maxs.y, self.local_maxs.z),
            Vec3::new(self.local_maxs.x, self.local_mins.y, self.local_mins.z),
            Vec3::new(self.local_maxs.x, self.local_mins.y, self.local_maxs.z),
            Vec3::new(self.local_maxs.x, self.local_maxs.y, self.local_mins.z),
            Vec3::new(self.local_maxs.x, self.local_maxs.y, self.local_maxs.z),
        ];
        let transform = self.transform();
        let mut mins = Vec3::splat(f32::INFINITY);
        let mut maxs = Vec3::splat(f32::NEG_INFINITY);
        for corner in corners {
            let world = transform.transform_point3(corner);
            mins = mins.min(world);
            maxs = maxs.max(world);
        }
        (mins, maxs)
    }

    /// Conveyor speed in texels a second, as the game encodes it in the
    /// render color: red holds the sign, green and blue a 12.4 fixed point.
    pub fn conveyor_speed(&self) -> f32 {
        let [sign, high, low] = self.render.color;
        let speed = f32::from(u16::from(high) << 8 | u16::from(low)) / 16.0;

        if sign != 0 { -speed } else { speed }
    }
}

/// One entity to draw this frame and the opacity to draw it at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Visible {
    pub entity: usize,
    pub blend: f32,
    /// Set for translucent entities.
    pub sort: Option<SortKey>,
}

pub struct BrushEntities {
    pub list: Vec<BrushEntity>,
    random: FxRandom,
}

impl BrushEntities {
    pub fn spawn(entities: &[Entity], models: &[Model]) -> Self {
        let list = entities
            .iter()
            .enumerate()
            .skip(1)
            .filter_map(|(number, entity)| spawn_one(number, entity, entities, models))
            .collect();

        BrushEntities {
            list,
            random: FxRandom::default(),
        }
    }

    /// One hidden entity for each brush model but the world, for a server
    /// to place: entity `n` holds model `n + 1`.
    pub fn for_network(entities: &[Entity], models: &[Model]) -> Self {
        let placed = Self::spawn(entities, models);
        let list = models
            .iter()
            .enumerate()
            .skip(1)
            .map(|(model_index, model)| {
                let source = placed
                    .list
                    .iter()
                    .find(|entity| entity.model == model_index);
                let origin = source.map_or(Vec3::ZERO, |entity| entity.origin);
                BrushEntity {
                    number: model_index,
                    model: model_index,
                    classname: source
                        .map(|entity| entity.classname.clone())
                        .unwrap_or_default(),
                    friction: source.map_or(1.0, |entity| entity.friction),
                    origin,
                    collision_origin: origin,
                    push_velocity: Vec3::ZERO,
                    angles: Vec3::ZERO,
                    center: (Vec3::from_array(model.mins) + Vec3::from_array(model.maxs)) * 0.5,
                    local_mins: Vec3::from_array(model.mins),
                    local_maxs: Vec3::from_array(model.maxs),
                    render: Render::default(),
                    wave_height: 0.0,
                    frame: 0.0,
                    hidden: true,
                    nodraw: false,
                    solid: false,
                }
            })
            .collect();

        BrushEntities {
            list,
            random: FxRandom::default(),
        }
    }

    /// The entities to draw this frame, in draw order: opaque ones in entity
    /// order, then translucent ones from far to near. Fading effects step
    /// once per call, as the engine steps them once per frame.
    pub fn visible(&mut self, seconds: f32, eye: Vec3, forward: Vec3) -> Vec<Visible> {
        let mut opaque = Vec::new();
        let mut translucent: Vec<Visible> = Vec::new();

        for index in 0..self.list.len() {
            if self.list[index].hidden || self.list[index].nodraw {
                continue;
            }
            let blend = self.fx_blend(index, seconds, eye, forward);
            let entity = &self.list[index];

            if entity.render.mode != RenderMode::Normal && blend <= 0 {
                continue;
            }

            if entity.is_opaque() {
                opaque.push(Visible {
                    entity: index,
                    blend: 1.0,
                    sort: None,
                });
            } else {
                // Normal entities with a render effect sort with the
                // translucent ones but still draw solid.
                let blend = if entity.render.mode == RenderMode::Normal {
                    1.0
                } else {
                    blend as f32 / 255.0
                };
                translucent.push(Visible {
                    entity: index,
                    blend,
                    sort: Some(SortKey::new(sort_distance(entity, eye), entity.render.mode)),
                });
            }
        }

        translucent.sort_by(|a, b| a.sort.unwrap().draw_order(&b.sort.unwrap()));

        opaque.extend(translucent);
        opaque
    }
    fn fx_blend(&mut self, index: usize, seconds: f32, eye: Vec3, forward: Vec3) -> i32 {
        let random = self.random.next();
        let entity = &mut self.list[index];
        entity
            .render
            .blend(entity.number, entity.origin, seconds, eye, forward, random)
    }
}

fn sort_distance(entity: &BrushEntity, eye: Vec3) -> f32 {
    if entity.render.mode == RenderMode::TransAlpha {
        return ALPHA_TESTED_SORT_DISTANCE;
    }

    (eye - (entity.origin + entity.center)).length_squared()
}

/// How a class places its model when it spawns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placement {
    Keep,
    ZeroAngles,
    ZeroYaw,
    Door,
    RotatingDoor,
    Plat,
    Pushable,
    Train,
    TrackTrain,
}

/// `None` for classes the game hides, removes, or does not know.
fn placement(class_name: &str) -> Option<Placement> {
    let placement = match class_name {
        "func_wall" | "func_wall_toggle" | "func_illusionary" | "func_conveyor" | "func_button"
        | "func_ladder" | "momentary_door" => Placement::ZeroAngles,
        "func_door" | "func_water" => Placement::Door,
        "func_door_rotating" => Placement::RotatingDoor,
        "func_breakable" => Placement::ZeroYaw,
        "func_pushable" => Placement::Pushable,
        "func_plat" | "func_platrot" => Placement::Plat,
        "func_train" => Placement::Train,
        "func_tracktrain" => Placement::TrackTrain,
        "func_rot_button"
        | "momentary_rot_button"
        | "func_rotating"
        | "func_pendulum"
        | "button_target"
        | "func_guntarget"
        | "func_recharge"
        | "func_healthcharger"
        | "func_friction"
        | "func_vehicle"
        | "func_trackchange"
        | "func_trackautochange"
        | "func_tank"
        | "func_tanklaser"
        | "func_tankrocket"
        | "func_tankmortar" => Placement::Keep,
        // Triggers and zones set EF_NODRAW, ladders spawn fully transparent,
        // control volumes remove themselves, and an unknown class never
        // spawns at all.
        _ => return None,
    };

    Some(placement)
}

fn spawn_one(
    number: usize,
    entity: &Entity,
    entities: &[Entity],
    models: &[Model],
) -> Option<BrushEntity> {
    let model_index = entity
        .get("model")?
        .strip_prefix('*')?
        .parse::<usize>()
        .ok()?;
    if model_index == 0 {
        return None;
    }
    let model = models.get(model_index)?;
    let class_name = entity.class_name()?;
    let placement = placement(class_name)?;

    let flags = atoi(entity.get("spawnflags").unwrap_or("")) as u32;
    if class_name == "func_wall_toggle" && flags & SF_WALL_TOGGLE_START_OFF != 0 {
        return None;
    }

    let key = |name: &str| entity.get(name).unwrap_or("");
    let mins = Vec3::from_array(model.mins);
    let maxs = Vec3::from_array(model.maxs);
    // The engine widens model bounds by a unit on every side.
    let size = maxs - mins + Vec3::splat(2.0);

    let mut origin = Vec3::from_array(vector(key("origin")));
    let mut angles = match entity.get("angles") {
        Some(angles) => Vec3::from_array(vector(angles)),
        None => Vec3::new(0.0, atof(key("angle")), 0.0),
    };

    match placement {
        Placement::Keep => {}
        Placement::ZeroAngles => angles = Vec3::ZERO,
        Placement::ZeroYaw => angles.y = 0.0,
        Placement::Pushable => {
            if flags & SF_PUSH_BREAKABLE != 0 {
                angles.y = 0.0;
            }
        }
        Placement::Door => {
            let direction = move_direction(angles);
            angles = Vec3::ZERO;

            if flags & SF_DOOR_START_OPEN != 0 {
                let travel =
                    (direction * (size - Vec3::splat(2.0))).abs().element_sum() - atof(key("lip"));
                origin += direction * travel;
            }
        }
        Placement::RotatingDoor => {
            if flags & SF_DOOR_START_OPEN != 0 {
                let mut axis = if flags & SF_DOOR_ROTATE_Z != 0 {
                    Vec3::Z
                } else if flags & SF_DOOR_ROTATE_X != 0 {
                    Vec3::X
                } else {
                    Vec3::Y
                };
                if flags & SF_DOOR_ROTATE_BACKWARDS != 0 {
                    axis = -axis;
                }
                angles += axis * atof(key("distance"));
            }
        }
        Placement::Plat => {
            angles = Vec3::ZERO;

            // A plat nothing triggers starts at the bottom.
            if key("targetname").is_empty() {
                let height = atof(key("height"));
                origin.z -= if height != 0.0 { height } else { size.z - 8.0 };
            }
        }
        Placement::Train => {
            if let Some(corner) = find_target(entities, key("target")) {
                origin = Vec3::from_array(vector(corner.get("origin").unwrap_or("")))
                    - (mins + maxs) * 0.5;
            }
        }
        Placement::TrackTrain => {
            let path = find_target(entities, key("target"))
                .filter(|path| path.class_name() == Some("path_track"));
            if let Some(path) = path {
                let height = Vec3::Z * atof(key("height"));
                let position = Vec3::from_array(vector(path.get("origin").unwrap_or(""))) + height;
                // The game looks ahead along the track by the train's
                // length; on a straight segment that points at the next
                // path, which is as far as this follows it.
                let ahead = find_target(entities, path.get("target").unwrap_or(""))
                    .map_or(position, |next| {
                        Vec3::from_array(vector(next.get("origin").unwrap_or(""))) + height
                    });

                angles = vector_to_angles(ahead - position);
                angles.y += 180.0;
                if flags & SF_TRACKTRAIN_NOPITCH != 0 {
                    angles.x = 0.0;
                }
                origin = position;
            }
        }
    }

    let mut render = Render::from_entity(entity);
    if class_name == "func_conveyor" {
        render.color = conveyor_color(atof(key("speed")));
    }

    let is_door = matches!(placement, Placement::Door | Placement::RotatingDoor);
    let wave_height = if is_door {
        atof(key("WaveHeight")) / 8.0
    } else {
        0.0
    };

    Some(BrushEntity {
        number,
        model: model_index,
        classname: class_name.to_owned(),
        friction: entity
            .get("modifier")
            .map_or(1.0, |modifier| atof(modifier) * 0.01),
        collision_origin: origin,
        push_velocity: Vec3::ZERO,
        origin,
        angles,
        center: (mins + maxs) * 0.5,
        local_mins: mins,
        local_maxs: maxs,
        render,
        wave_height,
        frame: if class_name == "button_target" && flags & SF_BUTTON_TARGET_ON != 0 {
            1.0
        } else {
            atof(key("frame"))
        },
        hidden: matches!(class_name, "func_ladder" | "func_friction"),
        nodraw: false,
        // Illusions only show, and water is a volume to swim in.
        solid: !matches!(
            class_name,
            "func_illusionary" | "func_water" | "func_ladder" | "func_friction"
        ),
    })
}

/// The first entity with this `targetname`, as `FIND_ENTITY_BY_TARGETNAME`
/// returns it.
fn find_target<'a>(entities: &'a [Entity], name: &str) -> Option<&'a Entity> {
    if name.is_empty() {
        return None;
    }

    entities
        .iter()
        .find(|entity| entity.get("targetname") == Some(name))
}

/// The game's `SetMovedir`: two magic yaws mean straight up and down,
/// anything else the forward vector of the angles.
fn move_direction(angles: Vec3) -> Vec3 {
    if angles == Vec3::new(0.0, -1.0, 0.0) {
        return Vec3::Z;
    }
    if angles == Vec3::new(0.0, -2.0, 0.0) {
        return -Vec3::Z;
    }

    let (sp, cp) = angles.x.to_radians().sin_cos();
    let (sy, cy) = angles.y.to_radians().sin_cos();
    Vec3::new(cp * cy, cp * sy, -sp)
}

/// The engine's `VectorAngles`: pitch up is positive, both angles in
/// 0..360.
fn vector_to_angles(direction: Vec3) -> Vec3 {
    let (pitch, yaw) = if direction.x == 0.0 && direction.y == 0.0 {
        (if direction.z > 0.0 { 90.0 } else { 270.0 }, 0.0)
    } else {
        let yaw = direction.y.atan2(direction.x).to_degrees();
        let pitch = direction
            .z
            .atan2(direction.truncate().length())
            .to_degrees();
        (pitch, yaw)
    };

    let wrap = |angle: f32| if angle < 0.0 { angle + 360.0 } else { angle };
    Vec3::new(wrap(pitch), wrap(yaw), 0.0)
}

/// `CFuncConveyor::UpdateSpeed`: the speed packed into the render color.
fn conveyor_color(speed: f32) -> [u8; 3] {
    let speed = if speed == 0.0 { 100.0 } else { speed };
    let code = (speed.abs() * 16.0) as i32;

    [u8::from(speed < 0.0), (code >> 8) as u8, code as u8]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_fx::FX_FADE_FAST;

    fn entity(pairs: &[(&str, &str)]) -> Entity {
        Entity {
            pairs: pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        }
    }

    fn models() -> Vec<Model> {
        let model = Model {
            mins: [0.0, 0.0, 0.0],
            maxs: [64.0, 8.0, 96.0],
            origin: [0.0; 3],
            head_nodes: [0; 4],
            vis_leafs: 0,
            first_face: 0,
            face_count: 0,
        };
        vec![model, model]
    }

    fn spawn(pairs: &[(&str, &str)]) -> Vec<BrushEntity> {
        let entities = [entity(&[("classname", "worldspawn")]), entity(pairs)];
        BrushEntities::spawn(&entities, &models()).list
    }

    #[test]
    fn hidden_and_unknown_classes_do_not_spawn() {
        for class_name in ["trigger_multiple", "func_buyzone", "func_nothing"] {
            assert!(spawn(&[("classname", class_name), ("model", "*1")]).is_empty());
        }
        assert!(
            spawn(&[
                ("classname", "func_wall_toggle"),
                ("model", "*1"),
                ("spawnflags", "1")
            ])
            .is_empty()
        );
        assert!(spawn(&[("classname", "func_wall"), ("model", "*2")]).is_empty());
    }

    #[test]
    fn walls_lose_their_angles_and_read_render_keys() {
        let spawned = spawn(&[
            ("classname", "func_wall"),
            ("model", "*1"),
            ("angles", "10 20 30"),
            ("rendermode", "2"),
            ("renderamt", "100"),
            ("rendercolor", "1 2 3"),
        ]);

        assert_eq!(spawned[0].angles, Vec3::ZERO);
        assert_eq!(spawned[0].render.mode, RenderMode::TransTexture);
        assert_eq!(spawned[0].render.amount, 100);
        assert_eq!(spawned[0].render.color, [1, 2, 3]);
        assert_eq!(spawned[0].center, Vec3::new(32.0, 4.0, 48.0));
    }

    #[test]
    fn breakables_keep_pitch_and_roll() {
        let spawned = spawn(&[
            ("classname", "func_breakable"),
            ("model", "*1"),
            ("angles", "10 20 30"),
        ]);

        assert_eq!(spawned[0].angles, Vec3::new(10.0, 0.0, 30.0));
    }

    #[test]
    fn open_doors_spawn_moved_by_their_size_less_lip() {
        let spawned = spawn(&[
            ("classname", "func_door"),
            ("model", "*1"),
            ("angle", "-1"),
            ("lip", "16"),
            ("spawnflags", "1"),
            ("WaveHeight", "4"),
        ]);

        assert_eq!(spawned[0].origin, Vec3::new(0.0, 0.0, 80.0));
        assert_eq!(spawned[0].angles, Vec3::ZERO);
        assert_eq!(spawned[0].wave_height, 0.5);
    }

    #[test]
    fn open_rotating_doors_turn_by_their_distance() {
        let spawned = spawn(&[
            ("classname", "func_door_rotating"),
            ("model", "*1"),
            ("angles", "0 90 0"),
            ("distance", "45"),
            ("spawnflags", "3"),
        ]);

        assert_eq!(spawned[0].angles, Vec3::new(0.0, 45.0, 0.0));
    }

    #[test]
    fn plats_without_a_name_start_at_the_bottom() {
        let spawned = spawn(&[("classname", "func_plat"), ("model", "*1")]);

        assert_eq!(spawned[0].origin, Vec3::new(0.0, 0.0, -90.0));
    }

    #[test]
    fn trains_start_centered_on_their_first_corner() {
        let entities = [
            entity(&[("classname", "worldspawn")]),
            entity(&[
                ("classname", "func_train"),
                ("model", "*1"),
                ("target", "c1"),
            ]),
            entity(&[
                ("classname", "path_corner"),
                ("targetname", "c1"),
                ("origin", "100 0 0"),
            ]),
        ];

        let spawned = BrushEntities::spawn(&entities, &models()).list;

        assert_eq!(spawned[0].origin, Vec3::new(68.0, -4.0, -48.0));
    }

    #[test]
    fn conveyors_pack_their_speed_into_the_color() {
        let spawned = spawn(&[
            ("classname", "func_conveyor"),
            ("model", "*1"),
            ("speed", "-150"),
        ]);

        assert_eq!(spawned[0].render.color, [1, 9, 96]);
        assert_eq!(spawned[0].conveyor_speed(), -150.0);
    }

    #[test]
    fn transform_turns_yaw_left_and_pitch_down() {
        let mut spawned = spawn(&[("classname", "func_rotating"), ("model", "*1")]);
        spawned[0].angles = Vec3::new(0.0, 90.0, 0.0);
        spawned[0].origin = Vec3::new(1.0, 2.0, 3.0);

        let moved = spawned[0].transform().transform_point3(Vec3::X);
        assert!((moved - Vec3::new(1.0, 3.0, 3.0)).length() < 1e-5);

        spawned[0].angles = Vec3::new(90.0, 0.0, 0.0);
        let moved = spawned[0].transform().transform_point3(Vec3::X);
        assert!((moved - Vec3::new(1.0, 2.0, 2.0)).length() < 1e-5);
    }

    #[test]
    fn invisible_entities_are_skipped_and_the_rest_sorted_far_to_near() {
        let mut entities = BrushEntities::spawn(&[], &[]);
        let base = spawn(&[("classname", "func_wall"), ("model", "*1")]).remove(0);
        let with = |origin: Vec3, mode: RenderMode, amount: i32| BrushEntity {
            origin,
            render: Render {
                mode,
                amount,
                ..base.render.clone()
            },
            ..base.clone()
        };
        entities.list = vec![
            with(Vec3::X * 100.0, RenderMode::TransTexture, 100),
            with(Vec3::ZERO, RenderMode::Normal, 0),
            with(Vec3::X * 500.0, RenderMode::TransTexture, 200),
            with(Vec3::X * 50.0, RenderMode::TransAdd, 0),
            with(Vec3::X * 10.0, RenderMode::TransAlpha, 255),
        ];

        let visible = entities.visible(0.0, Vec3::ZERO, Vec3::X);
        let order: Vec<usize> = visible.iter().map(|visible| visible.entity).collect();

        assert_eq!(order, [1, 4, 2, 0]);
        assert_eq!(visible[3].blend, 100.0 / 255.0);
    }

    #[test]
    fn fades_step_once_per_frame() {
        let mut entities = BrushEntities::spawn(&[], &[]);
        let mut faded = spawn(&[("classname", "func_wall"), ("model", "*1")]).remove(0);
        faded.render.mode = RenderMode::TransTexture;
        faded.render.amount = 5;
        faded.render.fx = FX_FADE_FAST;
        entities.list = vec![faded];

        assert_eq!(
            entities.visible(0.0, Vec3::ZERO, Vec3::X)[0].blend,
            1.0 / 255.0
        );
        assert!(entities.visible(0.0, Vec3::ZERO, Vec3::X).is_empty());
    }
}
