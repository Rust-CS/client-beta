use std::collections::HashMap;
use std::error::Error;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::Vec3;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalPosition;
use winit::event::{DeviceEvent, DeviceId, ElementState, KeyEvent, MouseScrollDelta, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::brush_entities::BrushEntities;
use crate::camera::Camera;
use crate::demo_player::DemoPlayer;
use crate::effects::Effects;
use crate::gamma::GammaTables;
use crate::hud::{HUD_COLOR, HudRect, crosshair, number};
use crate::light_styles::LightStyles;
use crate::lightmaps::LightmapAtlas;
use crate::live::{Input as LiveInput, Live, button, player_is_playable};
use crate::live_hud::say_command;
use crate::mesh::Mesh;
use crate::player_move::{MoveInput, MoveVars, Player, Solids};
use crate::renderer::{FrameInput, Output, Renderer, Translucent};
use crate::settings::{Client, Effect, mouse_key};
use crate::sky::SkyBox;
use crate::sprites::{SpriteScene, View};
use crate::studio_models::ModelEntity;
use crate::studio_models::StudioScene;
use crate::textures::Image;
use crate::weapons::{Shooter, WeaponInput, Weapons};
use crate::world_light::WorldLight;
use crate::world_trace::WorldTrace;
use studio::pose::AnimationState;

/// Stock mouse yaw and pitch per count, multiplied by sensitivity.
const MOUSE_DEGREES_PER_COUNT: f32 = 0.022;
/// Units per second, the stock `sv_maxspeed`.
const FLY_SPEED: f32 = 320.0;
const FAST_MULTIPLIER: f32 = 3.0;
/// `sv_gravity` on a map with no server.
const DEFAULT_GRAVITY: f32 = 800.0;
/// Steps are heard above this speed, every `STEP_INTERVAL` seconds.
const STEP_SPEED: f32 = 150.0;
const STEP_INTERVAL: f32 = 0.3;
const STEP_VOLUME: f32 = 0.5;
/// From a standing player's origin down to the feet.
const STANDING_HALF_HEIGHT: f32 = 36.0;

fn movement_sound(effects: &mut Effects, player: &Player) {
    let sound = if player.jumped {
        (
            if player.origin.x.to_bits() & 1 == 0 {
                "player/pl_jump1.wav"
            } else {
                "player/pl_jump2.wav"
            },
            0.6,
        )
    } else if player.landed >= 580.0 {
        ("player/pl_fallpain3.wav", 1.0)
    } else if player.landed >= 200.0 {
        ("player/pl_jumpland2.wav", 0.55)
    } else {
        return;
    };
    effects.play(sound.0, 0, 4, None, sound.1, 0.0, 100);
}

/// What the renderer uploads once the window exists. Dropped after the
/// upload, so the CPU copies do not stay in memory.
pub struct Scene {
    pub mesh: Mesh,
    pub images: Vec<Image>,
    pub lightmaps: LightmapAtlas,
    pub sky: Option<SkyBox>,
    pub gamma: GammaTables,
}

#[derive(Default)]
pub struct ViewMotion {
    cycle: f32,
    bob: f32,
    last_time: Option<f32>,
    last_forward: Option<Vec3>,
}

impl ViewMotion {
    fn update(&mut self, time: f32, camera: &Camera, player: &Player) -> Vec3 {
        let dt = self
            .last_time
            .replace(time)
            .map_or(0.0, |last| (time - last).clamp(0.0, 0.1));
        let forward = camera.forward();
        let previous = self.last_forward.get_or_insert(forward);
        let difference = forward - *previous;
        *previous = (*previous + difference * (dt * 5.0 * difference.length().max(1.0)).min(1.0))
            .normalize_or_zero();
        if player.on_ground {
            // cl_bobcycle 0.8, cl_bobup 0.5, cl_bob 0.01
            self.cycle = (self.cycle + dt) % 0.8;
            let phase = self.cycle / 0.8 * std::f32::consts::TAU;
            self.bob = (player.velocity.truncate().length() * 0.01 * (0.3 + 0.7 * phase.sin()))
                .clamp(-7.0, 4.0);
        }
        forward * (0.4 * self.bob) + Vec3::Z * (self.bob - 1.0) - difference * 5.0
    }
}

/// What the map holds besides its static geometry.
pub struct MapState {
    pub settings: Client,
    pub light_styles: LightStyles,
    pub entities: BrushEntities,
    pub studio: StudioScene,
    pub sprites: SpriteScene,
    pub world_light: WorldLight,
    pub world_trace: WorldTrace,
    pub effects: Effects,
    /// The local player's guns, when walking a map.
    pub weapons: Option<Weapons>,
    /// The gun in the hands this frame.
    pub view_model: Option<ModelEntity>,
    /// The demo playing, which places the entities and the camera.
    pub demo: Option<DemoPlayer>,
    pub live: Option<Live>,
    pub live_player: LivePlayer,
    pub view_motion: ViewMotion,
}

/// The last authoritative player state received from the server.
#[derive(Default)]
pub struct LivePlayer {
    data_serial: u64,
    origin: Vec3,
    eye_offset: Vec3,
    health: i32,
    playable: bool,
    velocity: Vec3,
    punch: Vec3,
    prediction: std::collections::BTreeMap<u32, Player>,
    authoritative: Option<Player>,
    max_error: f32,
    max_error_ack: u32,
    samples: usize,
    jump_held: bool,
    last_sound_command: u32,
    /// Previous viewmodel sequence for a short blend into the new pose.
    view_blend: Option<ViewBlend>,
}

/// Hands fading from one weapon sequence into another.
#[derive(Clone, Copy)]
struct ViewBlend {
    sequence: usize,
    started: f32,
    /// Sequence left behind, its frame, and when the change happened.
    previous: Option<(usize, f32, f32)>,
}

fn live_view_transition(
    blend: &mut Option<ViewBlend>,
    model: Option<usize>,
    studio: &StudioScene,
    sequence: usize,
    anim_time: f32,
    time: f32,
) -> Option<studio::pose::Transition> {
    const BLEND: f32 = 0.2;
    let Some(model) = model else {
        *blend = None;
        return None;
    };
    let studio_model = studio.models.get(model)?;
    match blend {
        Some(state) if state.sequence != sequence => {
            let previous_sequence = state.sequence;
            let previous_started = state.started;
            let frame = studio::pose::sequence_frame(
                studio_model,
                &AnimationState {
                    sequence: previous_sequence,
                    anim_time: previous_started,
                    frame_rate: 1.0,
                    ..AnimationState::default()
                },
                anim_time.max(time),
            );
            *state = ViewBlend {
                sequence,
                started: anim_time,
                previous: Some((previous_sequence, frame, time)),
            };
        }
        Some(state) => {
            state.started = anim_time;
        }
        None => {
            *blend = Some(ViewBlend {
                sequence,
                started: anim_time,
                previous: None,
            });
        }
    }
    blend.as_ref().and_then(|state| {
        let (sequence, frame, started) = state.previous?;
        let weight = 1.0 - (time - started) / BLEND;
        (weight > 0.0).then_some(studio::pose::Transition {
            sequence,
            frame,
            blending: [0; 2],
            weight,
        })
    })
}

impl MapState {
    /// Runs the local player's gun up to `time` and fires what it shoots.
    /// Returns the view kick to add to the view.
    pub fn update_weapons(
        &mut self,
        time: f32,
        frame_time: f32,
        input: WeaponInput,
        shooter: &Shooter,
        eyes: Vec3,
    ) -> Vec3 {
        let Some(weapons) = &mut self.weapons else {
            return Vec3::ZERO;
        };
        if let Some(event) = weapons.update(time, frame_time, input, shooter) {
            match event {
                crate::weapons::WeaponEvent::Fire { script, args } => {
                    self.effects.fire(
                        script,
                        &args,
                        true,
                        &self.world_trace,
                        &[],
                        time,
                        &self.sprites,
                    );
                }
                crate::weapons::WeaponEvent::Sound { name, hit_check } => {
                    let hit = hit_check && {
                        let forward = crate::sprites::angle_vectors(shooter.angles).0;
                        self.world_trace.trace(eyes, eyes + forward * 48.0).fraction < 1.0
                    };
                    let name = if hit {
                        crate::effects::knife_hitwall_sound()
                    } else {
                        name
                    };
                    self.effects.play(
                        name,
                        crate::weapons::LOCAL_PLAYER,
                        crate::sound::channel::WEAPON,
                        None,
                        1.0,
                        crate::sound::ATTENUATION_NORMAL,
                        100,
                    );
                }
            }
        }
        let punch = weapons.punch();
        self.view_model = weapons.view_model(eyes, shooter.angles + punch, time, &self.studio);
        punch
    }

    fn update_live(
        &mut self,
        seconds: f32,
        camera: &mut Camera,
        movement: MoveInput,
        buttons: u16,
    ) -> Result<f32, Box<dyn Error>> {
        let Some(live) = &mut self.live else {
            return Ok(self.update(seconds, camera));
        };
        let demo = self.demo.as_mut().expect("live session has a scene source");
        let speed = if movement.walk { 400.0 * 0.52 } else { 400.0 };
        let forward = movement.forward * speed;
        let side = movement.side * speed;
        live.poll(
            demo,
            seconds,
            LiveInput {
                angles: Vec3::new(camera.pitch, camera.yaw, 0.0),
                forward,
                side,
                buttons,
            },
        )?;
        if let Some(angles) = live.angle.take() {
            camera.pitch = angles.x;
            camera.yaw = angles.y;
        }
        let (sequence, body, anim_time) = live.weapon_anim;
        let weapon_sequence = usize::from(sequence);
        let state = &mut self.live_player;
        let solids = Self::movement_solids(&self.world_trace, &self.entities);
        let server = &demo.client().move_vars;
        let vars = MoveVars {
            gravity: server.gravity,
            friction: server.friction,
            edge_friction: server.edge_friction,
            water_friction: server.water_friction,
            stop_speed: server.stop_speed,
            accelerate: server.accelerate,
            air_accelerate: server.air_accelerate,
            max_velocity: server.max_velocity,
            step_size: server.step_size,
        };
        for (ack, data) in live.snapshots.drain(..) {
            if !player_is_playable(&data) {
                state.authoritative = None;
                state.prediction.clear();
            } else {
                let predicted = state.prediction.remove(&ack);
                if let Some(predicted) = &predicted {
                    let error = predicted
                        .origin
                        .distance(Vec3::from_array(data.vec3("origin")));
                    state.samples += 1;
                    if error > state.max_error {
                        state.max_error = error;
                        state.max_error_ack = ack;
                    }
                }
                let mut player = Player::from_server(
                    &data,
                    live.commands
                        .iter()
                        .rev()
                        .find(|(sequence, _, _)| *sequence <= ack)
                        .map_or(state.jump_held, |(_, input, _)| {
                            input.buttons & button::JUMP != 0
                        }),
                );
                if let Some(predicted) = predicted.or_else(|| state.authoritative.take()) {
                    player.surface_friction = predicted.surface_friction;
                    if !player.on_ground {
                        player.fall_speed = predicted.fall_speed;
                    }
                }
                state.authoritative = Some(player);
            }
            state.prediction.retain(|&sequence, _| sequence > ack);
            while live
                .commands
                .front()
                .is_some_and(|(sequence, _, _)| *sequence <= ack)
            {
                if let Some((_, input, _)) = live.commands.pop_front() {
                    state.jump_held = input.buttons & button::JUMP != 0;
                }
            }
        }
        let data = demo.client().client_data();
        let model = data.and_then(|data| demo.studio_model(data.i32("viewmodel")));
        if state.data_serial != live.data_serial
            && let Some(data) = data
        {
            state.data_serial = live.data_serial;
            state.origin = Vec3::from_array(data.vec3("origin"));
            state.eye_offset = Vec3::from_array(data.vec3("view_ofs"));
            state.velocity = Vec3::from_array(data.vec3("velocity"));
            state.health = data.i32("health");
            state.punch = Vec3::from_array(data.vec3("punchangle"));
            state.playable = player_is_playable(data);
            camera.origin = state.origin + state.eye_offset;
        }
        let mut model_offset = Vec3::ZERO;
        if let Some(mut predicted) = state.authoritative.clone() {
            for &(sequence, input, msec) in &live.commands {
                predicted.command(&solids, &vars, input, msec);
                if sequence > state.last_sound_command {
                    movement_sound(&mut self.effects, &predicted);
                    state.last_sound_command = sequence;
                }
                state.prediction.insert(sequence, predicted.clone());
            }
            camera.origin = predicted.eyes();
            model_offset = self.view_motion.update(seconds, camera, &predicted);
            camera.origin.z += self.view_motion.bob;
        }
        let transition = live_view_transition(
            &mut state.view_blend,
            model.filter(|_| state.playable),
            &self.studio,
            weapon_sequence,
            anim_time,
            seconds,
        );
        self.view_model = model.filter(|_| state.playable).map(|model| ModelEntity {
            model,
            origin: camera.origin + model_offset,
            angles: Vec3::new(
                -(camera.pitch + state.punch.x),
                camera.yaw + state.punch.y,
                0.0,
            ),
            skin: 0,
            body: i32::from(body),
            state: AnimationState {
                sequence: weapon_sequence,
                anim_time,
                ..AnimationState::default()
            },
            gait: None,
            carried: None,
            transition,
            number: None,
            view_model: true,
        });
        Ok(self.update(seconds, camera))
    }

    fn live_view(&self, camera: &Camera) -> Camera {
        Camera {
            origin: camera.origin,
            pitch: camera.pitch + self.live_player.punch.x,
            yaw: camera.yaw + self.live_player.punch.y,
        }
    }

    /// The crosshair and the rounds left, for a player with a gun.
    fn hud(&self, size: [f32; 2]) -> Vec<HudRect> {
        let settings = self.settings.borrow();
        let style = (settings.number("crosshair_size"), settings.color());
        if let Some(live) = &self.live {
            let health = self.live_player.health;
            let height = (size[1] / 18.0).round();
            let mut rects = if self.live_player.playable {
                crosshair(size, 6.0, style)
            } else {
                Vec::new()
            };
            rects.extend(number(
                health.max(0) as u32,
                height * 3.0,
                size[1] - height * 1.6,
                height,
                HUD_COLOR,
            ));
            if let Some(player) = &self.demo {
                live.hud.draw(size, player.client(), &mut rects);
            }
            return rects;
        }
        let Some(weapons) = &self.weapons else {
            return Vec::new();
        };
        let gap = if settings.get("cl_dynamiccrosshair") == "1" {
            weapons.crosshair_gap()
        } else {
            6.0
        };
        let mut rects = crosshair(size, gap, style);
        if let Some(clip) = weapons.clip() {
            let height = (size[1] / 18.0).round();
            rects.extend(number(
                clip,
                size[0] - height,
                size[1] - height * 1.6,
                height,
                HUD_COLOR,
            ));
        }
        rects
    }

    /// The world and the solid brush entities, for movement.
    pub fn solids(&self) -> Solids<'_> {
        Self::movement_solids(&self.world_trace, &self.entities)
    }

    fn movement_solids<'a>(world: &'a WorldTrace, entities: &BrushEntities) -> Solids<'a> {
        Solids {
            world,
            brushes: entities
                .list
                .iter()
                // Traces do not turn models, so turned ones are left out.
                .filter(|entity| entity.solid && !entity.hidden && entity.angles == Vec3::ZERO)
                .map(|entity| (entity.model, entity.collision_origin))
                .collect(),
            ladders: entities
                .list
                .iter()
                .filter(|entity| entity.classname == "func_ladder")
                .map(|entity| (entity.model, entity.origin, entity.origin + entity.center))
                .collect(),
            water: entities
                .list
                .iter()
                .filter(|entity| entity.classname == "func_water")
                .map(|entity| (entity.model, entity.collision_origin))
                .collect(),
            friction_volumes: entities
                .list
                .iter()
                .filter(|entity| entity.classname == "func_friction")
                .map(|entity| (entity.model, entity.collision_origin, entity.friction))
                .collect(),
            movers: entities
                .list
                .iter()
                .filter(|entity| {
                    entity.solid
                        && !entity.hidden
                        && entity.angles == Vec3::ZERO
                        && entity.push_velocity != Vec3::ZERO
                })
                .map(|entity| (entity.model, entity.collision_origin, entity.push_velocity))
                .collect(),
        }
    }

    /// Moves time on to `seconds` since the map started. A demo playing
    /// reads its messages up to then and takes over the camera. Returns
    /// the time to draw at: a demo's entities animate on the server clock.
    pub fn update(&mut self, seconds: f32, camera: &mut Camera) -> f32 {
        self.studio.transient.clear();
        self.sprites.transient.clear();
        if let Some(view_model) = &self.view_model {
            self.studio.transient.push(view_model.clone());
        }
        let Some(demo) = &mut self.demo else {
            self.effects.place(
                seconds,
                DEFAULT_GRAVITY,
                &self.world_trace,
                &mut self.studio,
                &mut self.sprites,
            );
            return seconds;
        };

        demo.advance(seconds);
        for (style, pattern) in demo.take_light_styles() {
            self.light_styles.set(usize::from(style), &pattern);
        }
        let time = demo.client_time(seconds);
        demo.place_entities(
            time,
            &self.world_trace,
            &mut self.effects,
            &mut self.entities,
            &mut self.studio,
            &mut self.sprites,
        );
        if let Some(view) = demo.camera(seconds) {
            *camera = view;
        }
        time
    }

    /// Draws the map as `camera` sees it at `seconds` since the map started.
    pub fn render(&mut self, renderer: &mut Renderer, camera: &Camera, seconds: f32) {
        let (fov, wide, volume, vsync) = {
            let settings = self.settings.borrow();
            (
                settings.number("fov"),
                settings.get("cl_widescreen_fov") == "1",
                settings.number("volume"),
                settings.vsync(),
            )
        };
        let aspect = renderer.aspect();
        let fov = if wide {
            (2.0 * ((fov.to_radians() * 0.5).tan() * aspect * 0.75).atan()).to_degrees()
        } else {
            fov
        };
        renderer.set_vsync(vsync);
        if let Some(sound) = &self.effects.sound {
            sound.set_volume(volume);
        }
        let eye = camera.origin;
        let forward = camera.forward();
        let right = camera.right();
        let view = View {
            eye,
            forward,
            right,
            up: right.cross(forward),
            view_projection: camera.view_projection(aspect, fov),
        };

        let visible = self.entities.visible(seconds, eye, forward);
        let light_styles = self.light_styles.values(seconds);
        let (studio, attachments) = self.studio.draws(seconds, &self.world_light, &light_styles);
        self.effects
            .studio_events(&self.studio, &attachments, seconds, &mut self.sprites);
        let particles = self.effects.particle_vertices(eye, forward, right, view.up);
        self.effects.listen(eye, right);
        let mut sprites = self.sprites.draws(seconds, &view, &self.world_light);
        sprites.extend(
            self.effects
                .decals
                .draws(eye, &self.sprites, &self.entities),
        );
        // Beams draw added, so they sort with the translucent sprites.
        if let Some(demo) = &mut self.demo {
            sprites.extend(demo.beam_draws(seconds, &view, &self.sprites, &attachments));
        }

        // Both lists come sorted; one stable sort of the two merges them.
        let mut translucent: Vec<_> = visible
            .iter()
            .enumerate()
            .filter_map(|(index, visible)| Some((visible.sort?, Translucent::Brush(index))))
            .chain(
                sprites
                    .iter()
                    .enumerate()
                    .filter_map(|(index, sprite)| Some((sprite.sort?, Translucent::Sprite(index)))),
            )
            .collect();
        translucent.sort_by(|(a, _), (b, _)| a.draw_order(b));
        let translucent: Vec<Translucent> = translucent.into_iter().map(|(_, item)| item).collect();

        let size = renderer.size();
        let mut hud = self.hud(size);
        if let Some(liquid) = self.solids().liquid(eye) {
            let color = match liquid {
                bsp::contents::SLIME => [0.16, 0.32, 0.04, 0.3],
                bsp::contents::LAVA => [0.88, 0.24, 0.04, 0.35],
                _ => [0.36, 0.25, 0.12, 0.28],
            };
            hud.insert(
                0,
                HudRect {
                    min: [0.0, 0.0],
                    max: size,
                    color,
                },
            );
        }

        renderer.render(&FrameInput {
            view_projection: view.view_projection,
            eye,
            seconds,
            light_styles,
            entities: &self.entities.list,
            visible: &visible,
            studio: &studio,
            sprites: &sprites,
            translucent: &translucent,
            particles: &particles,
            hud: &hud,
        });
    }
}

/// Map time between the frames of an offscreen check: enough to step
/// through light styles and texture animations.
const CHECK_FRAME_STEP: f32 = 0.1;
pub(crate) const CHECK_SIZE: [u32; 2] = [1280, 720];

/// Renders `frames` frames from the spawn point into a texture, without a
/// window, and waits for the GPU. A wgpu validation error aborts the
/// process.
pub fn check(
    scene: Scene,
    mut map: MapState,
    mut camera: Camera,
    start: f32,
    frames: u32,
    shot: Option<&str>,
    fire: bool,
) -> Result<(), Box<dyn Error>> {
    let mut renderer = pollster::block_on(Renderer::new(
        Output::Offscreen {
            width: CHECK_SIZE[0],
            height: CHECK_SIZE[1],
        },
        &scene,
        &map,
    ))?;
    drop(scene);

    if map.live.is_some() {
        let start = Instant::now();
        let mut walking = None;
        let mut initial = Vec3::ZERO;
        let mut distance: f32 = 0.0;
        let mut speed: f32 = 0.0;
        let mut direction = Vec3::ZERO;
        let mut rendered_spawn = false;
        loop {
            let time = start.elapsed().as_secs_f32();
            let walk = walking.map_or(0.0, |at| time - at);
            let movement = MoveInput {
                forward: if walking.is_some() && (0.2..0.85).contains(&walk) {
                    1.0
                } else {
                    0.0
                },
                ..MoveInput::default()
            };
            // Release between trigger pulls so a semi-automatic pistol fires again.
            let attack = walk > 1.0 && (walk - 1.0) % 0.35 < 0.15;
            let movement = MoveInput {
                side: if (0.9..1.2).contains(&walk) { 1.0 } else { 0.0 },
                jump: (1.2..1.28).contains(&walk),
                duck: (1.85..2.40).contains(&walk),
                ..movement
            };
            let mut buttons = 0;
            for (active, button) in [
                (attack, button::ATTACK),
                (movement.forward > 0.0, button::FORWARD),
                (movement.side > 0.0, button::RIGHT),
                (movement.jump, button::JUMP),
                (movement.duck, button::DUCK),
            ] {
                if active {
                    buttons |= button;
                }
            }
            let draw_time = map.update_live(time, &mut camera, movement, buttons)?;
            if walking.is_none() && map.live_player.playable {
                initial = map.live_player.origin;
                walking = Some(time);
                direction =
                    Vec3::new(camera.forward().x, camera.forward().y, 0.0).normalize_or_zero();
                println!(
                    "LAN spawned with {} health at {initial}",
                    map.live_player.health
                );
            }
            if !rendered_spawn && walk >= 0.12 && map.live_player.playable {
                let view = map.live_view(&camera);
                if map.world_trace.point_contents(view.origin) == bsp::contents::SOLID {
                    return Err("LAN spawn camera is inside the BSP world".into());
                }
                map.render(&mut renderer, &view, draw_time);
                rendered_spawn = true;
            }
            if walking.is_some() && walk <= 1.0 {
                distance = distance.max((map.live_player.origin - initial).dot(direction));
                speed = speed.max(map.live_player.velocity.truncate().length());
            }
            if walk >= 2.8 || time > 45.0 {
                let live = map.live.as_ref().expect("LAN check has a session");
                let count = map
                    .demo
                    .as_ref()
                    .expect("LAN scene source")
                    .client()
                    .entities()
                    .count();
                println!(
                    "LAN server origin {}, moved {distance:.1} units along spawn yaw, peak speed {speed:.1} units/s, {count} entities, {} local weapon events",
                    map.live_player.origin, live.shots
                );
                println!(
                    "LAN prediction maximum error {:.3} units at ack {} across {} acknowledged usercmds",
                    map.live_player.max_error,
                    map.live_player.max_error_ack,
                    map.live_player.samples
                );
                println!(
                    "LAN F3 AK-47 purchase: {}",
                    if live.bought_ak {
                        "confirmed"
                    } else {
                        "unconfirmed"
                    }
                );
                if !rendered_spawn || distance <= 2.0 || live.shots == 0 || count == 0 {
                    return Err("LAN check did not observe movement, entities and a shot".into());
                }
                println!("rendered LAN spawn frame offscreen");
                break;
            }
            std::thread::sleep(Duration::from_millis(4));
        }
    } else {
        for frame in 0..frames {
            let time = start + frame as f32 * CHECK_FRAME_STEP;
            let shooter = Shooter {
                origin: camera.origin - Vec3::Z * crate::player_move::VIEW_HEIGHT,
                angles: Vec3::new(camera.pitch, camera.yaw, 0.0),
                velocity: Vec3::ZERO,
                ducking: false,
                on_ground: true,
            };
            let input = WeaponInput {
                fire,
                ..WeaponInput::default()
            };
            map.update_weapons(time, CHECK_FRAME_STEP, input, &shooter, camera.origin);
            let seconds = map.update(time, &mut camera);
            map.render(&mut renderer, &camera, seconds);
        }
        println!("rendered {frames} frames offscreen");
    }
    renderer.finish()?;

    if let Some(path) = shot {
        let (pixels, [width, height]) = renderer.read_offscreen()?;
        write_ppm(path, &pixels, [width, height])?;
        println!("saved the last frame to {path}");
    }
    Ok(())
}

pub(crate) fn write_ppm(path: &str, rgba: &[u8], [width, height]: [u32; 2]) -> std::io::Result<()> {
    let mut ppm = format!("P6\n{width} {height}\n255\n").into_bytes();
    ppm.extend(
        rgba.as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&[r, g, b, _]| [r, g, b]),
    );
    std::fs::write(path, ppm)
}

pub struct App {
    title: String,
    scene: Option<Scene>,
    map: MapState,
    camera: Camera,
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    held_keys: HashMap<String, String>,
    command: Option<Effect>,
    mouse_captured: bool,
    mouse_uses_raw: bool,
    previous_motion: [f32; 2],
    wheel_key: Option<String>,
    last_frame: Instant,
    /// When the map was shown, the zero of light style animation.
    map_start: Instant,
    /// Map time at `map_start`.
    start_seconds: f32,
    fps_window_start: Instant,
    fps_frames: u32,
    /// The player walking the map; none while a demo plays.
    player: Option<Player>,
    /// Flies through walls instead of walking.
    noclip: bool,
    move_vars: MoveVars,
    /// Seconds until the next footstep may sound.
    step_time: f32,
    /// A weapon slot picked since the last frame.
    selected: Option<usize>,
    session_failed: bool,
}

impl App {
    pub fn new(
        title: String,
        scene: Scene,
        map: MapState,
        camera: Camera,
        start_seconds: f32,
    ) -> Self {
        let now = Instant::now();
        let player = map.demo.is_none().then(|| {
            let feet = camera.origin - Vec3::Z * (crate::player_move::VIEW_HEIGHT + 36.0);
            Player::standing_at(feet)
        });

        App {
            title,
            scene: Some(scene),
            map,
            camera,
            window: None,
            renderer: None,
            held_keys: HashMap::new(),
            command: None,
            mouse_captured: false,
            mouse_uses_raw: true,
            previous_motion: [0.0; 2],
            wheel_key: None,
            last_frame: now,
            map_start: now,
            start_seconds,
            fps_window_start: now,
            fps_frames: 0,
            player,
            noclip: false,
            move_vars: MoveVars::default(),
            step_time: 0.0,
            selected: None,
            session_failed: false,
        }
    }

    pub fn attach(&mut self, window: Arc<Window>) -> Result<(), Box<dyn Error>> {
        let scene = self.scene.take().ok_or("map renderer already started")?;
        self.renderer = Some(pollster::block_on(Renderer::new(
            Output::Window {
                window: window.clone(),
                vsync: self.map.settings.borrow().vsync(),
            },
            &scene,
            &self.map,
        ))?);
        window.set_title(&self.title);
        self.window = Some(window);
        self.last_frame = Instant::now();
        self.map_start = self.last_frame;
        Ok(())
    }

    pub fn session(&self) -> crate::menu::Session {
        crate::menu::Session { active: true }
    }

    pub fn player_roster(&self) -> Vec<(String, String, i16, i16)> {
        let Some(live) = &self.map.live else {
            return Vec::new();
        };
        let Some(demo) = &self.map.demo else {
            return Vec::new();
        };
        live.hud.roster(demo.client())
    }

    pub fn session_failed(&self) -> bool {
        self.session_failed
    }

    pub fn chatting(&self) -> bool {
        self.map
            .live
            .as_ref()
            .is_some_and(|live| live.hud.chat.is_some())
    }

    pub fn suspend_input(&mut self) {
        self.held_keys.clear();
        self.selected = None;
        if let Some(live) = &mut self.map.live {
            live.hud.scoreboard = false;
        }
        self.set_mouse_captured(false);
    }

    pub fn paint_menu(&mut self, menu: Option<&mut crate::menu::Menu>, show_menu: bool, dpi: f32) {
        let session = self.session();
        if let Some(renderer) = &mut self.renderer {
            let draws = menu.map_or_else(Vec::new, |menu| {
                menu.paint_overlay(renderer.size(), dpi, session, show_menu)
            });
            renderer.prepare_gui(&draws);
        }
    }

    fn set_mouse_captured(&mut self, captured: bool) {
        let Some(window) = &self.window else {
            return;
        };

        if captured {
            self.mouse_uses_raw = self.map.settings.borrow().get("m_rawinput") == "1";
            let grabbed = if self.mouse_uses_raw {
                window
                    .set_cursor_grab(CursorGrabMode::Locked)
                    .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
            } else {
                window
                    .set_cursor_grab(CursorGrabMode::Confined)
                    .and_then(|()| {
                        let size = window.inner_size();
                        window.set_cursor_position(PhysicalPosition::new(
                            size.width / 2,
                            size.height / 2,
                        ))
                    })
                    .or_else(|_| {
                        self.mouse_uses_raw = true;
                        self.map
                            .settings
                            .borrow_mut()
                            .print("Pointer warping is unavailable. Using device motion.");
                        window
                            .set_cursor_grab(CursorGrabMode::Locked)
                            .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
                    })
            };
            if let Err(err) = grabbed {
                eprintln!("cannot capture the mouse: {err}");
                return;
            }
        } else {
            let _ = window.set_cursor_grab(CursorGrabMode::None);
        }

        window.set_cursor_visible(!captured);
        self.mouse_captured = captured;
        self.previous_motion = [0.0; 2];
    }

    fn mouse_motion(&mut self, delta: [f32; 2]) {
        if self.chatting() {
            return;
        }
        let settings = self.map.settings.borrow();
        if settings.get("mlook") != "1" && !self.held("+mlook") {
            return;
        }
        let scale = MOUSE_DEGREES_PER_COUNT * settings.number("sensitivity");
        let sign = if settings.get("m_reverse") == "1" {
            -1.0
        } else {
            1.0
        };
        let [dx, dy] = if settings.get("m_filter") == "1" {
            [
                (delta[0] + self.previous_motion[0]) * 0.5,
                (delta[1] + self.previous_motion[1]) * 0.5,
            ]
        } else {
            delta
        };
        self.previous_motion = delta;
        self.camera.turn(dy * scale * sign, -dx * scale);
    }

    /// Walks the player with the keys held, or flies in noclip.
    fn held(&self, command: &str) -> bool {
        self.held_keys.values().any(|bound| bound == command)
    }

    fn axis(&self, positive: &str, negative: &str) -> f32 {
        f32::from(u8::from(self.held(positive))) - f32::from(u8::from(self.held(negative)))
    }

    fn movement_input(&self) -> MoveInput {
        MoveInput {
            forward: self.axis("+forward", "+back"),
            side: self.axis("+moveright", "+moveleft"),
            jump: self.held("+jump"),
            duck: self.held("+duck"),
            walk: self.held("+walk"),
        }
    }

    fn live_buttons(&self) -> u16 {
        [
            ("+forward", button::FORWARD),
            ("+back", button::BACK),
            ("+moveleft", button::LEFT),
            ("+moveright", button::RIGHT),
            ("+duck", button::DUCK),
            ("+jump", button::JUMP),
            ("+reload", button::RELOAD),
            ("+use", button::USE),
            ("+attack", button::ATTACK),
        ]
        .into_iter()
        .filter(|(action, _)| self.held(action))
        .fold(0, |bits, (_, button)| bits | button)
    }

    fn move_player(&mut self, seconds: f32) {
        let input = self.movement_input();
        match &mut self.player {
            Some(player) if !self.noclip => {
                let solids = self.map.solids();
                player.advance(
                    &solids,
                    &self.move_vars,
                    (self.camera.yaw, self.camera.pitch),
                    input,
                    seconds,
                );
                self.camera.origin = player.eyes();
                movement_sound(&mut self.map.effects, player);
                // Counter-Strike's steps: running on ground, climbing, or
                // moving through water, a step every 0.3 seconds.
                let speed = player.velocity.length();
                self.step_time -= seconds;
                let stepping = player.ladder
                    || player.water_level >= 2
                    || (player.on_ground && !player.ducked && speed > STEP_SPEED);
                if stepping && speed > 50.0 {
                    if self.step_time <= 0.0 {
                        self.step_time = STEP_INTERVAL;
                        let feet = player.origin - Vec3::Z * STANDING_HALF_HEIGHT;
                        self.map.effects.footstep(
                            &self.map.world_trace,
                            feet,
                            STEP_VOLUME,
                            player.ladder,
                            player.water_level,
                        );
                    }
                } else {
                    self.step_time = self.step_time.max(0.0);
                }
            }
            _ => self.fly(seconds),
        }
    }

    /// Works the gun with the buttons held; returns the view kick.
    fn use_weapon(&mut self, time: f32, frame_time: f32) -> Vec3 {
        let fire = self.held("+attack");
        let reload = self.held("+reload");
        let Some(player) = &mut self.player else {
            return Vec3::ZERO;
        };
        let walking = !self.noclip;
        let shooter = Shooter {
            origin: self.camera.origin - Vec3::Z * player.view_height,
            angles: Vec3::new(self.camera.pitch, self.camera.yaw, 0.0),
            velocity: if walking { player.velocity } else { Vec3::ZERO },
            ducking: walking && player.ducked,
            on_ground: !walking || player.on_ground,
        };
        let input = WeaponInput {
            fire,
            reload,
            select: self.selected.take(),
        };
        let punch = self
            .map
            .update_weapons(time, frame_time, input, &shooter, self.camera.origin);
        if walking {
            let model_offset = self.map.view_motion.update(time, &self.camera, player);
            self.camera.origin.z += self.map.view_motion.bob;
            if let Some(model) = &mut self.map.view_model {
                model.origin += self.map.view_motion.bob * Vec3::Z + model_offset;
            }
        }
        if let Some(weapons) = &self.map.weapons {
            player.max_speed = weapons.max_speed();
        }
        punch
    }

    fn toggle_noclip(&mut self) {
        let Some(player) = &mut self.player else {
            return;
        };
        self.noclip = !self.noclip;
        if !self.noclip {
            let feet = self.camera.origin - Vec3::Z * (player.view_height + 36.0);
            let max_speed = player.max_speed;
            *player = Player::standing_at(feet);
            player.max_speed = max_speed;
        }
    }

    fn fly(&mut self, seconds: f32) {
        let direction = self.camera.forward() * self.axis("+forward", "+back")
            + self.camera.right() * self.axis("+moveright", "+moveleft")
            + Vec3::Z * self.axis("+jump", "+duck");

        let mut speed = FLY_SPEED;
        if self.held("+walk") {
            speed *= FAST_MULTIPLIER;
        }

        self.camera.origin += direction.normalize_or_zero() * speed * seconds;
    }

    fn count_frame(&mut self, now: Instant) {
        self.fps_frames += 1;

        let elapsed = now - self.fps_window_start;
        if elapsed < Duration::from_secs(1) {
            return;
        }

        let fps = self.fps_frames as f32 / elapsed.as_secs_f32();
        let frame_ms = 1000.0 / fps;
        if let Some(window) = &self.window {
            window.set_title(&format!("{} - {fps:.0} fps, {frame_ms:.2} ms", self.title));
        }

        self.fps_window_start = now;
        self.fps_frames = 0;
    }

    pub fn take_command(&mut self) -> Option<Effect> {
        self.command.take()
    }

    pub fn forward_command(&mut self, command: &str) -> Result<bool, Box<dyn Error>> {
        if let Some(live) = &mut self.map.live {
            live.command(command)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn bound_input(&mut self, key: String, down: bool, repeat: bool) {
        if !down {
            self.held_keys.remove(&key);
            let scores = self.held("+showscores");
            if let Some(live) = &mut self.map.live {
                live.hud.scoreboard = scores;
            }
            return;
        }
        if repeat {
            return;
        }
        let Some(action) = self.map.settings.borrow().binding(&key).map(str::to_owned) else {
            return;
        };
        match action.as_str() {
            "+forward" | "+back" | "+moveleft" | "+moveright" | "+jump" | "+duck" | "+walk"
            | "+attack" | "+reload" | "+use" | "+showscores" | "+mlook" | "+left" | "+right"
            | "+lookup" | "+lookdown" => {
                if action == "+showscores"
                    && let Some(live) = &mut self.map.live
                {
                    live.hud.scoreboard = true;
                }
                self.held_keys.insert(key, action);
            }
            "force_centerview" => self.camera.pitch = 0.0,
            "messagemode" => {
                if let Some(live) = &mut self.map.live {
                    live.hud.chat = Some(String::new());
                    live.hud.scoreboard = false;
                    self.held_keys.clear();
                }
            }
            "noclip" if self.map.live.is_none() => self.toggle_noclip(),
            action @ ("slot1" | "slot2" | "slot3" | "slot4" | "slot5") => {
                let slot = action.as_bytes()[4] - b'1';
                if let Some(live) = &mut self.map.live {
                    if let Err(error) =
                        live.select_slot(slot, self.map.demo.as_ref().expect("LAN scene source"))
                    {
                        self.map
                            .settings
                            .borrow_mut()
                            .print(&format!("Weapon selection: {error}"));
                    }
                } else if slot < 3 {
                    self.selected = Some(usize::from(slot));
                }
            }
            "toggleconsole" | "togglemenu" => {}
            command => self.command = self.map.settings.borrow_mut().user_command(command),
        }
    }

    fn handle_key(&mut self, event: &KeyEvent) {
        let PhysicalKey::Code(code) = event.physical_key else {
            return;
        };
        if event.state == ElementState::Pressed
            && let Some(live) = &mut self.map.live
            && let Some(chat) = &mut live.hud.chat
        {
            match code {
                KeyCode::Escape => live.hud.chat = None,
                KeyCode::Backspace => {
                    chat.pop();
                }
                KeyCode::Enter | KeyCode::NumpadEnter => {
                    if let Some(command) = live.hud.chat.take().as_deref().and_then(say_command)
                        && let Err(error) = live.command(&command)
                    {
                        self.map
                            .settings
                            .borrow_mut()
                            .print(&format!("LAN chat: {error}"));
                    }
                }
                _ => {
                    if let Some(text) = &event.text {
                        for ch in text.chars().filter(|ch| !ch.is_control()) {
                            if chat.len() + ch.len_utf8() > 110 {
                                break;
                            }
                            chat.push(ch);
                        }
                    }
                }
            }
            return;
        }
        self.bound_input(
            format!("{code:?}"),
            event.state == ElementState::Pressed,
            event.repeat,
        );
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {}

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(renderer) = &mut self.renderer {
                    renderer.resize(size.width, size.height);
                }
            }
            WindowEvent::Focused(false) => {
                self.held_keys.clear();
                if let Some(live) = &mut self.map.live {
                    live.hud.scoreboard = false;
                }
                self.set_mouse_captured(false);
            }
            WindowEvent::CursorMoved { position, .. }
                if self.mouse_captured && !self.mouse_uses_raw =>
            {
                if let Some(window) = &self.window {
                    let size = window.inner_size();
                    let center = PhysicalPosition::new(
                        f64::from(size.width / 2),
                        f64::from(size.height / 2),
                    );
                    if position != center && window.set_cursor_position(center).is_ok() {
                        self.mouse_motion([
                            (position.x - center.x) as f32,
                            (position.y - center.y) as f32,
                        ]);
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } if self.mouse_captured && !self.chatting() => {
                let vertical = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(y),
                    MouseScrollDelta::PixelDelta(position) => position.y,
                };
                if vertical != 0.0 {
                    let key = if vertical > 0.0 {
                        "WheelUp"
                    } else {
                        "WheelDown"
                    }
                    .to_owned();
                    self.bound_input(key.clone(), true, false);
                    // Keep held actions active through the next simulation frame.
                    if let Some(previous) = self.wheel_key.replace(key.clone())
                        && previous != key
                    {
                        self.bound_input(previous, false, false);
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if self.chatting() {
                    return;
                }
                let down = state == ElementState::Pressed;
                if down && !self.mouse_captured {
                    self.set_mouse_captured(true);
                } else {
                    self.bound_input(mouse_key(button), down, false);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => self.handle_key(&event),
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let seconds = (now - self.last_frame).as_secs_f32();
                self.last_frame = now;
                self.camera.turn(
                    self.axis("+lookdown", "+lookup") * 150.0 * seconds.min(0.1),
                    self.axis("+left", "+right") * 210.0 * seconds.min(0.1),
                );

                if self.map.live.is_some() {
                    let time = (now - self.map_start).as_secs_f32();
                    let input = self.movement_input();
                    let buttons = self.live_buttons();
                    match self.map.update_live(time, &mut self.camera, input, buttons) {
                        Ok(time) => {
                            let view = self.map.live_view(&self.camera);
                            if let Some(renderer) = &mut self.renderer {
                                self.map.render(renderer, &view, time);
                            }
                        }
                        Err(error) => {
                            eprintln!("LAN session ended: {error}");
                            self.session_failed = true;
                        }
                    }
                    self.count_frame(now);
                    return;
                }

                self.move_player(seconds);
                let map_seconds = self.start_seconds + (now - self.map_start).as_secs_f32();
                let punch = self.use_weapon(map_seconds, seconds);

                if let Some(renderer) = &mut self.renderer {
                    let seconds = self.map.update(map_seconds, &mut self.camera);
                    // The gun's kick turns the view, not the aim.
                    let view = Camera {
                        origin: self.camera.origin,
                        pitch: self.camera.pitch + punch.x,
                        yaw: self.camera.yaw + punch.y,
                    };
                    self.map.render(renderer, &view, seconds);
                }

                self.count_frame(now);
                if let Some(key) = self.wheel_key.take() {
                    self.bound_input(key, false, false);
                }
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event
            && self.mouse_captured
            && self.mouse_uses_raw
        {
            self.mouse_motion([dx as f32, dy as f32]);
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}
