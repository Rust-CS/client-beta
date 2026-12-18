use std::error::Error;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Mat4, Vec3};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalPosition;
use winit::event::{DeviceEvent, DeviceId, ElementState, KeyEvent, MouseScrollDelta, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::binds::{self, Keys};
use crate::brush_entities::{BrushEntities, Visible};
use crate::camera::Camera;
use crate::demo_player::{DemoPlayer, info_value};
use crate::effects::Effects;
use crate::frustum::Frustum;
use crate::gamma::GammaTables;
use crate::hud::{CrosshairDynamics, HudRect, crosshair, number};
use crate::light_styles::LightStyles;
use crate::light_styles::STYLE_COUNT;
use crate::lightmaps::LightmapAtlas;
use crate::live::{Input as LiveInput, Live, button, player_is_playable};
use crate::live_hud::{
    LiveHud, OverviewBlip, PlayerStatus, RadarBlip, say_command, say_team_command, typed_command,
};
use crate::mesh::Mesh;
use crate::perf::{self, Counter, Stage};
use crate::player_move::{
    MAX_PHYSENT_BRUSHES, MAX_PHYSENT_PLAYERS, MoveInput, MoveVars, Player, Solids,
};
use crate::renderer::{FrameInput, Output, Renderer, Translucent};
use crate::settings::{Client, Effect, mouse_key};
use crate::sky::SkyBox;
use crate::spectator::{self, Spectator, Watched};
use crate::sprites::{SpriteDraw, SpriteScene, View};
use crate::studio_models::ModelEntity;
use crate::studio_models::StudioDraw;
use crate::studio_models::StudioScene;
use crate::textures::Image;
use crate::weapons::{Shooter, WeaponInput, Weapons};
use crate::world_light::WorldLight;
use crate::world_trace::WorldTrace;
use protocol::state::Fields;
use studio::pose::AnimationState;

/// Stock mouse yaw and pitch per count, multiplied by sensitivity.
/// How far the waves of `world.wgsl` go, per unit of wave height.
const WAVE_REACH: f32 = 30.0;
/// How fast the dynamic crosshair opens and settles, in pixels a second.
const GAP_OPENING: f32 = 33.0;
const GAP_SETTLING: f32 = 21.0;
/// Units per second, the stock `sv_maxspeed`.
const FLY_SPEED: f32 = 320.0;
const FAST_MULTIPLIER: f32 = 3.0;
/// `sv_gravity` on a map with no server.
const DEFAULT_GRAVITY: f32 = 800.0;
/// GoldSrc suppresses ordinary steps at or below this speed.
const STEP_SPEED: f32 = 150.0;
/// From a standing player's origin down to the feet.

const SOLID_BBOX: i16 = 2;
const SOLID_SLIDEBOX: i16 = 3;
const MOVETYPE_FOLLOW: i32 = 12;
/// GoldSrc observer modes from `iuser1`.
const OBS_CHASE_LOCKED: i32 = 1;
const OBS_CHASE_FREE: i32 = 2;
pub(crate) const OBS_ROAMING: i32 = 3;
pub(crate) const OBS_IN_EYE: i32 = 4;
const OBS_MAP_FREE: i32 = 5;
const OBS_MAP_CHASE: i32 = 6;

fn spectator_target<'a>(
    demo: &'a DemoPlayer,
    data: &Fields,
    view_entity: Option<u16>,
) -> Option<&'a protocol::state::EntityState> {
    let mode = data.i32("iuser1");
    // While observing, `iuser2` is the watched player. `svc_setview` often
    // still names the local pawn, so it must not win over `iuser2`.
    let mut number = if mode != 0 {
        u16::try_from(data.i32("iuser2"))
            .ok()
            .filter(|&n| n != 0)
            .or(view_entity.filter(|&n| n != 0))
    } else {
        view_entity
            .filter(|&n| n != 0)
            .or_else(|| u16::try_from(data.i32("iuser2")).ok().filter(|&n| n != 0))
    };
    // Deathcam with no target yet: fall back to the local player entity.
    if number.is_none() && mode == 0 && data.i32("health") <= 0 {
        number = demo.client().server.as_ref().map(|server| {
            // `player_number` is 0-based; entity slot is +1.
            u16::from(server.player_number) + 1
        });
    }
    let number = number?;
    demo.client()
        .entities()
        .find(|entity| entity.number == number)
}

/// What the HUD shows of the local player's `data`.
fn player_status(demo: &DemoPlayer, data: &Fields, view_entity: Option<u16>) -> PlayerStatus {
    let target_id = spectator_target(demo, data, view_entity)
        .and_then(|entity| u8::try_from(entity.number).ok())
        .unwrap_or(0);
    let target = if target_id > 0 {
        demo.client()
            .user_info
            .get(&target_id.saturating_sub(1))
            .and_then(|info| info_value(info, "name"))
            .map(str::to_owned)
            .unwrap_or_default()
    } else {
        String::new()
    };
    PlayerStatus {
        health: data.i32("health"),
        playable: player_is_playable(data),
        spectator_mode: data.i32("iuser1"),
        spectator_target: target,
        spectator_target_id: target_id,
        fov: {
            let fov = data.f32("fov");
            if fov > 1.0 { fov } else { 90.0 }
        },
        health_flash_until: None,
    }
}

fn local_player_number(demo: &DemoPlayer) -> Option<u16> {
    demo.client()
        .server
        .as_ref()
        .map(|server| u16::from(server.player_number) + 1)
}

/// Reject unset / baseline origins. Stock `V_GetChasePos` falls back to
/// `vJumpOrigin` when the target entity is missing — never world 0,0,0.
fn origin_plausible(origin: Vec3) -> bool {
    origin.length_squared() > 1.0
}

/// The team that wears player model `model`.
fn team_of_model(model: &str) -> Option<&'static str> {
    match model.to_ascii_lowercase().as_str() {
        "terror" | "leet" | "arctic" | "guerilla" | "militia" => Some("TERRORIST"),
        "urban" | "gsg9" | "sas" | "gign" | "vip" | "spetsnaz" => Some("CT"),
        _ => None,
    }
}

/// The watched player where they are drawn now, or `None` while the server
/// has not sent them.
fn watched_player(
    demo: &DemoPlayer,
    data: &Fields,
    view_entity: Option<u16>,
    seconds: f32,
) -> Option<(u16, Watched)> {
    let target = spectator_target(demo, data, view_entity)?;
    let pose = demo.player_pose(target.number, seconds);
    let origin = pose
        .map(|(origin, _)| origin)
        .filter(|&origin| origin_plausible(origin))
        .unwrap_or_else(|| Vec3::from_array(target.origin));
    let angles = pose.map_or_else(|| Vec3::from_array(target.angles), |(_, angles)| angles);
    origin_plausible(origin).then_some((
        target.number,
        Watched {
            origin,
            angles,
            // SOLID_NOT: dead. Hull 1: ducked.
            ducked: target.use_hull == 1,
            dead: target.solid == 0,
        },
    ))
}

/// What the spectator cameras read besides the server's data.
struct SpectatorScene<'a> {
    solids: Solids<'a>,
    /// The overview's origin and zoom.
    overview: Option<(Vec3, f32)>,
    /// Zoom and pan keys held, each -1, 0 or 1.
    keys: (f32, f32),
    auto_director: bool,
    /// Where free flight stands, when the client predicts it.
    flight: Option<Vec3>,
}

/// Points `camera` as the stock client does for a dead player or observer.
fn apply_spectator_camera(
    camera: &mut Camera,
    demo: &DemoPlayer,
    data: &Fields,
    view_entity: Option<u16>,
    scene: &SpectatorScene,
    seconds: f32,
    spectator: &mut Spectator,
) {
    let mode = data.i32("iuser1");
    let own = Vec3::from_array(data.vec3("origin"));
    let eyes = own + Vec3::from_array(data.vec3("view_ofs"));
    let watched = watched_player(demo, data, view_entity, seconds);
    // The server's choice, which holds still while the watched player is
    // missing from a packet; the cameras would start over otherwise.
    let target = u16::try_from(data.i32("iuser2")).unwrap_or(0);
    let elapsed = spectator.begin(camera, mode, target, seconds);
    let look = spectator.look;
    let free = |camera: &mut Camera, origin: Vec3| {
        if origin_plausible(origin) {
            camera.origin = origin;
        }
        (camera.pitch, camera.yaw) = look;
    };

    match mode {
        0 => {
            free(camera, eyes);
            if data.i32("health") <= 0 {
                camera.roll = 80.0;
            }
        }
        OBS_ROAMING => free(camera, scene.flight.unwrap_or(own)),
        OBS_MAP_FREE => {
            let overview = scene.overview.unwrap_or((own, 1.0));
            let (zoom, pan) = scene.keys;
            *camera = spectator.map_free(overview, zoom, pan, elapsed);
        }
        _ => {
            // Chasing oneself is the death view.
            let dying = matches!(mode, OBS_CHASE_LOCKED | OBS_CHASE_FREE)
                && local_player_number(demo)
                    == Some(u16::try_from(data.i32("iuser2")).unwrap_or(0));
            if dying {
                let killer = u16::try_from(data.i32("iuser3"))
                    .ok()
                    .filter(|&n| n != 0 && Some(n) != local_player_number(demo))
                    .and_then(|number| {
                        demo.client()
                            .entities()
                            .find(|entity| entity.number == number)
                    })
                    .map(|entity| Vec3::from_array(entity.origin));
                if origin_plausible(own) {
                    *camera = spectator.death(&scene.solids, own, killer, elapsed);
                }
            } else if let Some((_, watched)) = watched {
                *camera = match mode {
                    OBS_IN_EYE => spectator::in_eye(&watched),
                    OBS_MAP_CHASE => spectator.map_chase(
                        watched.origin,
                        scene.auto_director.then_some(watched.angles.y),
                    ),
                    _ if scene.auto_director => {
                        spectator.director(&scene.solids, &watched, elapsed)
                    }
                    OBS_CHASE_LOCKED => spectator.locked(&scene.solids, &watched),
                    _ => spectator.chase(&scene.solids, &watched, None),
                };
            } else {
                // The target is not here yet: stay where the camera was.
                (camera.pitch, camera.yaw) = look;
            }
        }
    }
    spectator.end(camera);
}

/// Held actions the client acts on itself; the rest of the `+` commands go
/// to the server.
/// Holds the next frame back to `fps_max`; 0 does not.
pub fn pace(next: &mut Option<Instant>, fps_max: f32) {
    if fps_max <= 0.0 {
        *next = None;
        return;
    }
    let now = Instant::now();
    let due = next.unwrap_or(now);
    std::thread::sleep(due.saturating_duration_since(now));
    let frame = std::time::Duration::from_secs_f32(1.0 / fps_max.max(20.0));
    *next = Some(due.max(now) + frame);
}

fn is_client_button(command: &str) -> bool {
    matches!(
        command,
        "+forward"
            | "+back"
            | "+moveleft"
            | "+moveright"
            | "+jump"
            | "+duck"
            | "+walk"
            | "+speed"
            | "+attack"
            | "+attack2"
            | "+reload"
            | "+use"
            | "+showscores"
            | "+mlook"
            | "+left"
            | "+right"
            | "+lookup"
            | "+lookdown"
            | "+voicerecord"
            // Stock binds the client does not implement yet.
            | "+commandmenu"
            | "+moveup"
            | "+movedown"
            | "+strafe"
            | "+klook"
    )
}

fn movement_sound(effects: &mut Effects, world: &WorldTrace, player: &Player) -> bool {
    let volume = if player.jumped && player.velocity.truncate().length() >= STEP_SPEED {
        1.0
    } else if player.landed >= 250.0 && player.water_level > 0 {
        0.5
    } else if player.landed > 580.0 {
        1.0
    } else if player.landed >= 350.0 {
        0.85
    } else {
        return false;
    };
    effects.footstep(
        world,
        player.feet(),
        player.ladder,
        player.water_level,
        player.ducked,
        Some(volume),
    );
    true
}

/// The local player's sounds after `seconds` of movement: a jump, a landing,
/// or the next footstep once `step_time` has run out. Walking is silent.
fn player_sounds(
    effects: &mut Effects,
    world: &WorldTrace,
    player: &Player,
    step_time: &mut f32,
    seconds: f32,
) {
    *step_time = (*step_time - seconds).max(0.0);
    if movement_sound(effects, world, player) {
        *step_time = 0.3;
    } else if *step_time == 0.0
        && (player.on_ground || player.ladder)
        && player.velocity.length() > STEP_SPEED
    {
        *step_time = effects.footstep(
            world,
            player.feet(),
            player.ladder,
            player.water_level,
            player.ducked,
            None,
        );
    }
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

/// `V_CalcBob`: the walk cycle that lifts the eyes and pushes the gun.
/// Counter-Strike's gun does not trail behind a turn or dip on landing.
#[derive(Default)]
pub struct ViewMotion {
    cycle: f32,
    bob: f32,
    last_time: Option<f32>,
}

impl ViewMotion {
    /// Where the gun sits from the bobbed eyes: the eyes already carry the
    /// vertical bob, so it only slides along the view.
    fn update(&mut self, time: f32, camera: &Camera, player: &Player) -> Vec3 {
        let dt = self
            .last_time
            .replace(time)
            .map_or(0.0, |last| (time - last).clamp(0.0, 0.1));
        if player.on_ground {
            // cl_bobcycle 0.8, cl_bobup 0.5, cl_bob 0.01
            self.cycle = (self.cycle + dt) % 0.8;
            let phase = self.cycle / 0.8 * std::f32::consts::TAU;
            self.bob = (player.velocity.truncate().length() * 0.01 * (0.3 + 0.7 * phase.sin()))
                .clamp(-7.0, 4.0);
        }
        camera.forward() * (0.4 * self.bob) - Vec3::Z
    }
}

/// What the options preview draws on top of the map: the HUD and crosshair together.
pub(crate) struct PreviewOverlay<'a> {
    pub hud: &'a mut crate::live_hud::LiveHud,
    pub crosshair: crate::hud::CrosshairStyle,
    pub dynamic: bool,
}

pub struct MapState {
    pub settings: Client,
    pub light_styles: LightStyles,
    pub entities: BrushEntities,
    pub studio: StudioScene,
    pub sprites: SpriteScene,
    pub world_light: WorldLight,
    pub world_trace: WorldTrace,
    pub pvs: crate::pvs::Pvs,
    pub effects: Effects,
    /// The local player's guns, when walking a map.
    pub weapons: Option<Weapons>,
    /// The gun in the hands this frame.
    pub view_model: Option<ModelEntity>,
    /// The demo playing, which places the entities and the camera.
    pub demo: Option<DemoPlayer>,
    pub live: Option<Live>,
    /// The play HUD of a demo, which only `--bench` shows.
    pub demo_hud: Option<LiveHud>,
    pub live_player: LivePlayer,
    pub view_motion: ViewMotion,
}

/// Where the player stood and looked as a command ran.
struct ShotFrom {
    origin: Vec3,
    velocity: Vec3,
    angles: Vec3,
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
    firing: bool,
    /// The last command the server's snapshot accounts for.
    acknowledged: u32,
    guns: crate::gunplay::Prediction,
    /// Live `cl_dynamiccrosshair` gap (pixels), eases with fire / rest.
    crosshair_gap: f32,
    gap_at: Option<f32>,
    last_sound_command: u32,
    /// Seconds until the next predicted footstep may sound.
    step_time: f32,
    spectator: Spectator,
    /// The player the inset of a map view looks through, and their eyes.
    inset: Option<(usize, Camera)>,
    /// What can be seen from there; the main view keeps its own.
    inset_pvs: Option<crate::pvs::Pvs>,
    /// What the server was last told of the auto director.
    sent_director: Option<bool>,
    watched_hands: Option<usize>,
    /// What the server last said of the watched player's hands and body.
    watched_anim: u8,
    watched_reloading: bool,
    view_shots: usize,
}

/// Remembers the watched player's weapon and says when it is another.
fn in_eye_model_changed(last: &mut Option<usize>, now: Option<usize>) -> bool {
    std::mem::replace(last, now) != now && now.is_some()
}

/// The studio model of the weapon in the viewed player's hands.
fn data_model(demo: &DemoPlayer) -> Option<usize> {
    if demo.watched_in_eye().is_some() {
        return demo.watched_view_model();
    }
    let data = demo.client().client_data()?;
    demo.studio_model(data.i32("viewmodel"))
}

impl MapState {
    /// Looking through another player's eyes, their hands are sent no
    /// animation message: its number comes with our own client data. A second
    /// reload in a row leaves the number as it was, and shows on the body.
    fn follow_watched_hands(
        watch: &mut LivePlayer,
        models: &[studio::StudioModel],
        min_models: bool,
        demo: &DemoPlayer,
        live: &mut Live,
        seconds: f32,
    ) {
        let new_hands = in_eye_model_changed(&mut watch.watched_hands, demo.watched_view_model());
        let Some(model) = demo
            .watched_in_eye()
            .and_then(|_| demo.watched_view_model())
        else {
            return;
        };
        let anim = demo.server_weapon_anim();
        let reloading = demo.watched_reloading(models, min_models);
        let now = demo.client_time(seconds);
        let (shown, body, since) = live.weapon_anim;
        if new_hands || watch.watched_anim != anim {
            live.weapon_anim = (anim, body, now);
        } else if reloading && !watch.watched_reloading {
            let sequences = models.get(model).map(|model| &model.sequences);
            // A shotgun's next shell, else whatever is called a reload.
            let reload = sequences.and_then(|all| {
                all.iter()
                    .position(|sequence| sequence.label == "insert")
                    .or_else(|| all.iter().position(|one| one.label.contains("reload")))
            });
            if let Some(reload) = reload.and_then(|index| u8::try_from(index).ok())
                && (shown != reload || now - since > 1.0)
            {
                live.weapon_anim = (reload, body, now);
            }
        }
        watch.watched_anim = anim;
        watch.watched_reloading = reloading;
    }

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
        let right_hand = self.settings.borrow().get("cl_righthand") != "0";
        self.view_model =
            weapons.view_model(eyes, shooter.angles + punch, time, &self.studio, right_hand);
        punch
    }

    fn update_live(
        &mut self,
        seconds: f32,
        camera: &mut Camera,
        movement: MoveInput,
        buttons: u16,
        impulse: u8,
        fps: f32,
    ) -> Result<f32, Box<dyn Error>> {
        let Some(live) = &mut self.live else {
            return Ok(self.update(seconds, camera));
        };
        let demo = self.demo.as_mut().expect("live session has a scene source");
        let (forward, side) = {
            let settings = self.settings.borrow();
            let slow = if movement.walk {
                settings.number("cl_movespeedkey")
            } else {
                1.0
            };
            let speed = if movement.forward < 0.0 {
                "cl_backspeed"
            } else {
                "cl_forwardspeed"
            };
            (
                movement.forward * settings.number(speed) * slow,
                movement.side * settings.number("cl_sidespeed") * slow,
            )
        };
        let observing = !self.live_player.playable && live.hud.status.spectator_mode != 0;
        let (pitch, yaw) = if observing {
            self.live_player.spectator.look
        } else {
            (camera.pitch, camera.yaw)
        };
        let input = LiveInput {
            angles: Vec3::new(pitch, yaw, 0.0),
            forward,
            side,
            buttons,
            impulse,
        };
        live.poll(demo, seconds, input)?;
        self.live_player.firing = buttons & button::ATTACK != 0;
        {
            let kick = self.settings.borrow().crosshair_kind().1 == CrosshairDynamics::Kick;
            let rate = if kick { 4.0 } else { 1.0 };
            let elapsed = self
                .live_player
                .gap_at
                .replace(seconds)
                .map_or(0.0, |at| (seconds - at).clamp(0.0, 0.1));
            let gap = &mut self.live_player.crosshair_gap;
            if *gap <= 0.0 {
                *gap = 6.0;
            }
            // Opens while holding fire, settles when idle.
            if self.live_player.firing && self.live_player.playable {
                *gap = (*gap + GAP_OPENING * rate * elapsed).min(if kick { 10.0 } else { 14.0 });
            } else {
                *gap = (*gap - GAP_SETTLING * rate * elapsed).max(4.0);
            }
        }
        if self.effects.take_new_round() {
            live.hud.clear_corpses();
        }
        live.hud.refresh_sprites();
        for (name, pitch, volume) in live.hud.take_sounds() {
            self.effects.play(
                &name,
                crate::weapons::LOCAL_PLAYER,
                crate::sound::channel::AUTO,
                None,
                volume,
                0.0,
                pitch,
            );
        }
        camera.roll = 0.0;
        if let Some(angles) = live.angle.take() {
            camera.pitch = angles.x;
            camera.yaw = angles.y;
            self.live_player.spectator.face(camera);
        }
        let min_models = self.settings.borrow().get("cl_minmodels") != "0";
        Self::follow_watched_hands(
            &mut self.live_player,
            &self.studio.models,
            min_models,
            demo,
            live,
            seconds,
        );
        if let Some(shot) = demo.local_shot.take()
            && let Some(model) = data_model(demo)
            && let Some(model) = self.studio.models.get(model)
        {
            let labels = model
                .sequences
                .iter()
                .map(|sequence| sequence.label.as_str());
            let choices = crate::weapon_events::shoot_sequences(labels, &shot);
            if !choices.is_empty() {
                // Each shot of a burst starts over, with another of the takes.
                let take = choices[self.live_player.view_shots % choices.len()];
                self.live_player.view_shots = self.live_player.view_shots.wrapping_add(1);
                live.weapon_anim = (take as u8, live.weapon_anim.1, demo.client_time(seconds));
            }
        }
        let (sequence, body, anim_time) = live.weapon_anim;
        let weapon_sequence = usize::from(sequence);
        let state = &mut self.live_player;
        let solids = Self::movement_solids_with_players(
            &self.world_trace,
            &self.entities,
            Self::solid_players(demo),
        );
        let solids = Solids {
            boxes: Self::solid_boxes(demo),
            ..solids
        };
        let server = demo.client().move_vars.clone();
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
            state.acknowledged = ack;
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
                // How this player moves is on its own entity.
                let local = demo.client().server.as_ref().and_then(|server| {
                    let number = u16::from(server.player_number) + 1;
                    demo.client()
                        .entities()
                        .find(|entity| entity.number == number)
                });
                if let Some(local) = local {
                    player.move_type = local.move_type;
                    if local.gravity != 0.0 {
                        player.gravity = local.gravity;
                    }
                }
                if let Some(predicted) = predicted.or_else(|| state.authoritative.take()) {
                    player.surface_friction = predicted.surface_friction;
                    if predicted.water_jump_push != Vec3::ZERO {
                        player.water_jump_push = predicted.water_jump_push;
                    }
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
        let hltv = demo.client().is_hltv();
        if hltv {
            let players = demo.living_players();
            let server = demo.client().move_vars.clone();
            let vars = spectator::FlightVars {
                friction: server.friction,
                stop_speed: server.stop_speed,
                accelerate: server.accelerate,
                max_speed: server.spectator_max_speed,
            };
            let observer = live.hltv.get_or_insert_default();
            observer.set_players(players);
            for &(sequence, input, msec) in &live.commands {
                if sequence > observer.sequence {
                    observer.sequence = sequence;
                    if observer.mode == OBS_ROAMING {
                        (observer.origin, observer.velocity) = spectator::fly(
                            observer.origin,
                            observer.velocity,
                            (input.angles.x, input.angles.y),
                            (input.forward, input.side),
                            &vars,
                            f32::from(msec) / 1000.0,
                        );
                    }
                }
            }
            // The free camera sets out from whoever was watched.
            if observer.mode != OBS_ROAMING
                && let Some(state) = demo
                    .client()
                    .entities()
                    .find(|state| state.number == observer.target)
            {
                observer.origin = Vec3::from_array(state.origin);
                observer.velocity = Vec3::ZERO;
            }
            let (mode, target, origin) = (observer.mode, observer.target, observer.origin);
            demo.set_hltv_view(mode, target, origin);
        } else {
            live.hltv = None;
        }
        let data = demo.client().client_data();
        let model = data_model(demo);
        let view_entity = live.view_entity;
        if (hltv || state.data_serial != live.data_serial)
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
            let status = player_status(demo, data, view_entity);
            let mode = status.spectator_mode;
            live.hud.set_status(status);
            live.hud
                .weapon_menu
                .set_owned(data.i32("weapons") as u32, state.playable);
            if state.playable || mode == 0 {
                live.hud.spec_menu_open = false;
            }
            if !live.map_name.is_empty() {
                live.hud.set_map_label(&live.map_name);
                live.hud.load_overview(&live.files, &live.map_name);
            }
        }
        let view_origin = [camera.origin.x, camera.origin.y, camera.origin.z];
        live.hud.resolve_damage(view_origin, camera.yaw);
        if state.playable {
            let yaw = camera.yaw.to_radians();
            let forward = Vec3::new(yaw.cos(), yaw.sin(), 0.0);
            let right = Vec3::new(-yaw.sin(), yaw.cos(), 0.0);
            let origin = Vec3::from_array(view_origin);
            let local_id = demo
                .client()
                .server
                .as_ref()
                .map_or(1, |server| server.player_number.saturating_add(1));
            live.hud.set_local_location(local_id);
            let local_team = live.hud.team_of(local_id).map(str::to_owned);
            let mut blips = Vec::new();
            for entity in demo.client().entities() {
                if entity.number == 0 || entity.number > 32 || entity.number == u16::from(local_id)
                {
                    continue;
                }
                let pos = Vec3::from_array(entity.origin);
                let delta = pos - origin;
                let distance = delta.length_squared();
                if !(1.0..800.0 * 800.0).contains(&distance) {
                    continue;
                }
                let id = entity.number as u8;
                // Classic CS radar only shows teammates (plus bomb / hostages below).
                let friendly = match (local_team.as_deref(), live.hud.team_of(id)) {
                    (Some(a), Some(b)) => a == b,
                    _ => false,
                };
                if !friendly {
                    continue;
                }
                blips.push(RadarBlip {
                    forward: delta.dot(forward),
                    right: delta.dot(right),
                    friendly: true,
                    bomb: live.hud.carries_bomb(id),
                    hostage: false,
                });
            }
            let (bomb, hostages) = live.hud.objective_origins();
            if let Some(pos) = bomb {
                let delta = Vec3::from_array(pos) - origin;
                blips.push(RadarBlip {
                    forward: delta.dot(forward),
                    right: delta.dot(right),
                    friendly: true,
                    bomb: true,
                    hostage: false,
                });
            }
            for pos in hostages {
                let delta = Vec3::from_array(pos) - origin;
                blips.push(RadarBlip {
                    forward: delta.dot(forward),
                    right: delta.dot(right),
                    friendly: true,
                    bomb: false,
                    hostage: true,
                });
            }
            live.hud.radar_enabled = self.settings.borrow().get("hud_radar") != "0";
            live.hud.radar_solid = self.settings.borrow().get("cl_radartype") != "0";
            live.hud.set_radar(blips);
            live.hud.set_overview_focus(None);
        } else if !state.playable && live.hud.status.spectator_mode != 0 {
            // Overview blips: living players + bomb / hostages.
            let target = live.hud.status.spectator_target_id;
            let draw_names = self.settings.borrow().get("spec_drawnames") != "0";
            let mut blips = Vec::new();
            let mut focus = None;
            for entity in demo.client().entities() {
                if entity.number == 0 || entity.number > 32 {
                    continue;
                }
                let id = entity.number as u8;
                // A proxy sends no teams; the model a player wears tells.
                let team = live.hud.team_of(id).or_else(|| {
                    (hltv && entity.solid != 0)
                        .then(|| demo.client().user_info.get(&(id - 1)))
                        .flatten()
                        .and_then(|info| info_value(info, "model"))
                        .and_then(team_of_model)
                });
                let kind = match team {
                    Some(team) if team.eq_ignore_ascii_case("CT") => 1,
                    Some(team) if team.eq_ignore_ascii_case("TERRORIST") => 0,
                    _ => continue,
                };
                let position = [entity.origin[0], entity.origin[1]];
                let name = draw_names
                    .then(|| demo.client().user_info.get(&(id - 1)))
                    .flatten()
                    .and_then(|info| info_value(info, "name"))
                    .map(str::to_owned);
                blips.push(OverviewBlip {
                    position,
                    kind,
                    is_target: id == target,
                    name,
                });
                if live.hud.carries_bomb(id) {
                    blips.push(OverviewBlip::object(position, 2));
                }
                if id == target {
                    focus = Some((entity.origin[0], entity.origin[1], entity.angles[1]));
                }
            }
            let (bomb, hostages) = live.hud.objective_origins();
            if let Some(pos) = bomb {
                blips.push(OverviewBlip::object([pos[0], pos[1]], 2));
            }
            for pos in hostages {
                blips.push(OverviewBlip::object([pos[0], pos[1]], 3));
            }
            live.hud.set_overview_blips(blips);
            live.hud.set_overview_focus(focus);
        }
        let mode = self.settings.borrow().number("net_graph").clamp(0.0, 3.0) as u8;
        live.sync_net_graph(mode, fps);
        live.hud.sync_avatars(demo.client());
        let mut model_offset = Vec3::ZERO;
        let mut shot_by_hand = None;
        if state.playable {
            state.spectator.leave();
            state.sent_director = None;
            let mut ran = Vec::new();
            if let Some(mut predicted) = state.authoritative.clone() {
                for &(sequence, input, msec) in &live.commands {
                    predicted.command(&solids, &vars, input, msec);
                    ran.push((
                        crate::gunplay::Cmd {
                            sequence,
                            msec,
                            buttons: input.buttons,
                            on_ground: predicted.on_ground,
                            ducked: predicted.ducked,
                            speed: predicted.velocity.truncate().length(),
                        },
                        ShotFrom {
                            origin: predicted.origin,
                            velocity: predicted.velocity,
                            angles: input.angles,
                        },
                    ));
                    if sequence > state.last_sound_command {
                        if demo.client().move_vars.footsteps {
                            player_sounds(
                                &mut self.effects,
                                &self.world_trace,
                                &predicted,
                                &mut state.step_time,
                                f32::from(msec) / 1000.0,
                            );
                        }
                        state.last_sound_command = sequence;
                    }
                    state.prediction.insert(sequence, predicted.clone());
                }
                // Commands go out at `cl_cmdrate`, far fewer than the frames
                // drawn: the view runs the one still being made, as the
                // stock client does every frame.
                let msec = live.unsent_msec();
                if msec > 0 {
                    let mut unsent = input;
                    unsent.buttons |= live.latched_buttons();
                    predicted.command(&solids, &vars, unsent, msec);
                }
                camera.origin = predicted.eyes();
                model_offset = self.view_motion.update(seconds, camera, &predicted);
                camera.origin.z += self.view_motion.bob;
            }
            let lw = self.settings.borrow().get("cl_lw") != "0";
            let server = demo.client().client_data().zip(demo.client().weapon_data());
            if lw
                && !hltv
                && let Some((data, weapons)) = server
            {
                let players = demo.player_boxes();
                let own = local_player_number(demo).map_or(0, usize::from);
                let touches = |range: f32| {
                    let Some((_, from)) = ran.last() else {
                        return false;
                    };
                    let eyes = from.origin + state.eye_offset;
                    let end = eyes + crate::sprites::angle_vectors(from.angles).0 * range;
                    self.world_trace.trace(eyes, end).fraction < 1.0
                        || players
                            .iter()
                            .any(|player| player.number != own && player.entry(eyes, end).is_some())
                };
                let commands: Vec<_> = ran.iter().map(|(cmd, _)| *cmd).collect();
                let server = crate::gunplay::Server {
                    client: data,
                    weapons,
                };
                let (effects, guns) =
                    state
                        .guns
                        .update(state.acknowledged, &server, &commands, &touches);
                state.punch = guns.punch;
                for (cmd, effect) in effects {
                    let now = demo.client_time(seconds);
                    let body = live.weapon_anim.1;
                    match effect {
                        crate::gunplay::Effect::Animate(sequence) => {
                            live.weapon_anim = (sequence, body, now);
                        }
                        crate::gunplay::Effect::Shot {
                            script,
                            floats,
                            ints,
                            bools,
                        } => {
                            let Some((_, from)) =
                                ran.iter().find(|(run, _)| run.sequence == cmd.sequence)
                            else {
                                continue;
                            };
                            let args = crate::weapon_events::EventArgs {
                                entity: own,
                                origin: from.origin,
                                angles: from.angles,
                                velocity: from.velocity,
                                ducking: cmd.ducked,
                                float_params: floats,
                                int_params: ints,
                                bool_params: bools,
                            };
                            self.effects.fire(
                                script,
                                &args,
                                true,
                                &self.world_trace,
                                &players,
                                seconds,
                                &self.sprites,
                            );
                            let flags = crate::weapon_events::ShotFlags::from_event(script, &args);
                            shot_by_hand = Some(crate::weapon_events::LocalShot {
                                script: script.to_owned(),
                                empty: flags.empty,
                                silenced: flags.silenced,
                            });
                            live.shots += 1;
                        }
                    }
                }
            } else {
                state.guns.clear();
            }
        } else if let Some(data) = data {
            state.guns.clear();
            let mode = data.i32("iuser1");
            // The game turns the director off for whoever dies.
            if data.i32("health") <= 0
                && local_player_number(demo) == Some(u16::try_from(data.i32("iuser2")).unwrap_or(0))
            {
                live.hud.spec_auto_director = false;
            }
            let director = live.hud.spec_auto_director;
            if mode != 0 && state.sent_director != Some(director) {
                state.sent_director = Some(director);
                live.command(&format!("spec_set_ad {}", u8::from(director)))?;
            }
            let flight = (mode == OBS_ROAMING).then(|| {
                if let Some(observer) = &live.hltv {
                    return observer.origin;
                }
                let vars = spectator::FlightVars {
                    friction: server.friction,
                    stop_speed: server.stop_speed,
                    accelerate: server.accelerate,
                    max_speed: server.spectator_max_speed,
                };
                let mut origin = Vec3::from_array(data.vec3("origin"));
                let mut velocity = Vec3::from_array(data.vec3("velocity"));
                for &(_, input, msec) in &live.commands {
                    (origin, velocity) = spectator::fly(
                        origin,
                        velocity,
                        (input.angles.x, input.angles.y),
                        (input.forward, input.side),
                        &vars,
                        f32::from(msec) / 1000.0,
                    );
                }
                origin
            });
            let scene = SpectatorScene {
                // The cameras pass through players, the watched one first.
                solids: Self::movement_solids(&self.world_trace, &self.entities),
                overview: live.hud.overview_view(),
                keys: (movement.forward, movement.side),
                auto_director: director,
                flight,
            };
            apply_spectator_camera(
                camera,
                demo,
                data,
                view_entity,
                &scene,
                seconds,
                &mut state.spectator,
            );
        }
        live.hud.set_map_view(
            (!state.playable
                && matches!(live.hud.status.spectator_mode, OBS_MAP_FREE | OBS_MAP_CHASE))
            .then_some(*camera),
        );
        state.inset = (!state.playable
            && live.hud.spec_pip
            && matches!(live.hud.status.spectator_mode, OBS_MAP_FREE | OBS_MAP_CHASE))
        .then(|| watched_player(demo, data?, view_entity, seconds))
        .flatten()
        .map(|(number, watched)| (usize::from(number), spectator::in_eye(&watched)));
        // The hands act it out in the next frame.
        if shot_by_hand.is_some() {
            demo.local_shot = shot_by_hand;
        }
        let right_hand = self.settings.borrow().get("cl_righthand") != "0";
        let in_eye = demo.watched_in_eye().is_some();
        self.view_model = model
            .filter(|_| state.playable || in_eye)
            .map(|model| ModelEntity {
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
                worn: Vec::new(),
                // The engine switches the hands' sequences at once.
                transition: None,
                number: None,
                starts: None,
                view_model: true,
                mirror_view: demo.mirrors_view(model, right_hand),
                render: Default::default(),
            });
        Ok(self.update(seconds, camera))
    }

    /// The world as the watched player sees it, for the inset of a map view.
    /// Called once the main view's scene is built: it takes the watched
    /// player and the hands out of the models of this frame.
    fn inset_scene(
        &mut self,
        size: [f32; 2],
        seconds: f32,
        light_styles: &[u32; STYLE_COUNT],
        fov: f32,
    ) -> Option<InsetScene> {
        let (number, camera) = self.live_player.inset?;
        let rect = crate::live_hud::spectator_inset_rect(size);
        let (eye, forward, right) = (camera.origin, camera.forward(), camera.right());
        let view = View {
            eye,
            forward,
            right,
            up: right.cross(forward),
            view_projection: camera.view_projection(rect[2] / rect[3].max(1.0), fov),
        };
        let pvs = self
            .live_player
            .inset_pvs
            .get_or_insert_with(|| self.pvs.clone());
        pvs.mark(eye);
        let frustum = Frustum::new(view.view_projection);
        let mut visible = self.entities.visible(seconds, eye, forward);
        visible.retain(|slot| {
            let (mins, maxs) = self.entities.list[slot.entity].world_aabb();
            !frustum.hides_box(mins, maxs) && pvs.box_visible(mins, maxs)
        });
        // Both lists are filled anew every frame.
        let studio = &mut self.studio;
        for list in [&mut studio.entities, &mut studio.transient] {
            list.retain(|entity| !entity.view_model && entity.number != Some(number));
        }
        let (studio, _) = self.studio.draws(
            seconds,
            &self.world_light,
            light_styles,
            eye,
            forward,
            &[],
            Some(&frustum),
            |origin| pvs.point_visible(origin),
        );
        let mut sprites = self.sprites.draws(seconds, &view, &self.world_light);
        sprites.retain(|sprite| !frustum.hides(&sprite.corners));
        self.effects.decals.draws(
            eye,
            &frustum,
            pvs,
            &self.sprites,
            &self.entities,
            &mut sprites,
        );
        let (sprites, translucent) = draw_order(&visible, &sprites);
        Some(InsetScene {
            view_projection: view.view_projection,
            eye,
            right,
            rect,
            visible,
            studio,
            sprites,
            translucent,
        })
    }

    fn live_view(&self, camera: &Camera) -> Camera {
        let (shake_origin, shake_angles) = self
            .live
            .as_ref()
            .map(|live| live.hud.shake_offset())
            .unwrap_or(([0.0; 3], [0.0; 3]));
        Camera {
            origin: camera.origin + Vec3::new(shake_origin[0], shake_origin[1], shake_origin[2]),
            pitch: camera.pitch + self.live_player.punch.x + shake_angles[0],
            yaw: camera.yaw + self.live_player.punch.y + shake_angles[1],
            roll: camera.roll + shake_angles[2],
        }
    }

    /// The HUD of the live session, or of the demo `--bench` plays.
    fn play_hud(&self) -> Option<&LiveHud> {
        match &self.live {
            Some(live) => Some(&live.hud),
            None => self.demo_hud.as_ref(),
        }
    }

    /// The crosshair and the classic CS 1.6 play HUD.
    fn hud(&self, size: [f32; 2]) -> Vec<HudRect> {
        let settings = self.settings.borrow();
        let style = settings.crosshair_style(size[0]);
        if let Some(hud) = self.play_hud() {
            let playable = self.live_player.playable || self.live.is_none();
            // Observers aim with one through another's eyes and in flight.
            let observing = !playable
                && match hud.status.spectator_mode {
                    OBS_IN_EYE => true,
                    OBS_ROAMING => settings.get("cl_observercrosshair") != "0",
                    _ => false,
                };
            let mut rects = if (playable || observing) && !hud.hide_crosshair() {
                let fired = if self.live_player.crosshair_gap > 0.0 {
                    self.live_player.crosshair_gap
                } else {
                    6.0
                };
                let gap = match settings.crosshair_kind().1 {
                    CrosshairDynamics::Still => 6.0,
                    CrosshairDynamics::Fire | CrosshairDynamics::Kick => fired,
                    CrosshairDynamics::Full => {
                        let velocity = self.live_player.velocity;
                        let run = (velocity.truncate().length() / 250.0).min(1.0) * 6.0;
                        let air = if velocity.z.abs() > 1.0 { 5.0 } else { 0.0 };
                        fired + run + air
                    }
                };
                crosshair(size, gap, style)
            } else {
                Vec::new()
            };
            if let Some(player) = &self.demo {
                hud.set_center_names(settings.get("hud_centerid") != "0");
                hud.set_hud_scale(settings.hud_scale());
                hud.draw(size, player.client(), &mut rects, settings.hud_color());
            }
            return rects;
        }
        let Some(weapons) = &self.weapons else {
            return Vec::new();
        };
        let gap = if settings.crosshair_kind().1 != CrosshairDynamics::Still {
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
                settings.hud_color(),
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
                .filter(|entity| entity.solid && !entity.hidden)
                .map(|entity| (entity.model, entity.collision_origin, entity.angles))
                .take(MAX_PHYSENT_BRUSHES)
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
                    entity.solid && !entity.hidden && entity.push_velocity != Vec3::ZERO
                })
                .map(|entity| {
                    (
                        entity.model,
                        entity.collision_origin,
                        entity.angles,
                        entity.push_velocity,
                    )
                })
                .collect(),
            players: Vec::new(),
            boxes: Vec::new(),
        }
    }

    /// Like `movement_solids`, plus other players as AABB physents
    /// (`CL_SetSolidPlayers`).
    pub fn movement_solids_with_players<'a>(
        world: &'a WorldTrace,
        entities: &BrushEntities,
        mut players: Vec<(Vec3, bool)>,
    ) -> Solids<'a> {
        let mut solids = Self::movement_solids(world, entities);
        if players.len() > MAX_PHYSENT_PLAYERS {
            let drop = players.len() - MAX_PHYSENT_PLAYERS;
            players.drain(0..drop);
        }
        solids.players = players;
        solids
    }

    /// Entities other than players that are solid as a box
    /// (`CL_SetSolidEntities`), but for one's own.
    fn solid_boxes(demo: &DemoPlayer) -> Vec<(Vec3, Vec3)> {
        let max_clients = demo.client().max_clients();
        let local = demo
            .client()
            .server
            .as_ref()
            .map(|server| i32::from(server.player_number) + 1);
        demo.client()
            .entities()
            .filter(|entity| {
                usize::from(entity.number) > max_clients
                    && matches!(entity.solid, SOLID_BBOX | SOLID_SLIDEBOX)
                    && entity.move_type != MOVETYPE_FOLLOW
                    && Some(entity.owner) != local
                    && entity.mins != entity.maxs
            })
            .map(|entity| {
                let origin = Vec3::from_array(entity.origin);
                (
                    origin + Vec3::from_array(entity.mins),
                    origin + Vec3::from_array(entity.maxs),
                )
            })
            .collect()
    }

    /// Other clients as physents for prediction (`CL_SetSolidPlayers`).
    fn solid_players(demo: &DemoPlayer) -> Vec<(Vec3, bool)> {
        let local = demo
            .client()
            .server
            .as_ref()
            .map(|server| u16::from(server.player_number) + 1);
        demo.client()
            .entities()
            .filter(|entity| {
                entity.number >= 1
                    && entity.number <= 32
                    && Some(entity.number) != local
                    && entity.solid != 0
                    && entity.model_index != 0
            })
            .map(|entity| (Vec3::from_array(entity.origin), entity.use_hull == 1))
            .collect()
    }

    /// Moves time on to `seconds` since the map started. A demo playing
    /// reads its messages up to then and takes over the camera. Returns
    /// the time to draw at: a demo's entities animate on the server clock.
    pub fn update(&mut self, seconds: f32, camera: &mut Camera) -> f32 {
        self.studio.transient.clear();
        self.sprites.transient.clear();
        self.sprites.cards.clear();
        if let Some(view_model) = &self.view_model {
            self.studio.transient.push(view_model.clone());
        }
        if let Some(live) = &mut self.live {
            live.hud
                .prune_corpses(self.settings.borrow().number("cl_corpsestay"));
        }
        if let Some(live) = &self.live {
            for corpse in live.hud.corpses() {
                let path = if corpse.model.contains('/') {
                    corpse.model.clone()
                } else {
                    format!(
                        "models/player/{0}/{0}.mdl",
                        corpse.model.to_ascii_lowercase()
                    )
                };
                let Some(model) = self.studio.load(&live.files, &path) else {
                    continue;
                };
                let anim_time = corpse.anim_started.elapsed().as_secs_f32();
                self.studio.transient.push(ModelEntity {
                    model,
                    origin: Vec3::from_array(corpse.origin),
                    angles: Vec3::from_array(corpse.angles),
                    skin: 0,
                    body: i32::from(corpse.body),
                    state: AnimationState {
                        sequence: usize::from(corpse.sequence),
                        anim_time,
                        frame_rate: 1.0,
                        ..AnimationState::default()
                    },
                    gait: None,
                    carried: None,
                    worn: Vec::new(),
                    transition: None,
                    number: None,
                    starts: None,
                    view_model: false,
                    mirror_view: false,
                    render: Default::default(),
                });
            }
        }
        {
            let settings = self.settings.borrow();
            let limit = |name| settings.number(name).max(0.0) as usize;
            self.effects.set_limits(
                limit("mp_decals"),
                limit("max_shells"),
                limit("max_smokepuffs"),
            );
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

        {
            let _timer = perf::stage(Stage::Messages);
            demo.advance(seconds, self.demo_hud.as_mut());
        }
        if let Some(hud) = &mut self.demo_hud
            && let Some(data) = demo.client().client_data()
        {
            hud.set_status(player_status(demo, data, None));
        }
        for (style, pattern) in demo.take_light_styles() {
            self.light_styles.set(usize::from(style), &pattern);
        }
        let time = demo.client_time(seconds);
        let weather_hud = self
            .live
            .as_ref()
            .map(|live| &live.hud)
            .or(self.demo_hud.as_ref());
        if let Some(kind) = weather_hud.map(|hud| hud.weather()) {
            if kind != 0 {
                let amount = self.settings.borrow().number("cl_weather");
                self.effects.set_weather_amount(amount);
                self.effects.set_weather_cover(&self.entities);
                self.effects
                    .weather(camera.origin, kind, time, &self.world_trace);
            }
        }
        let min_models = self.settings.borrow().get("cl_minmodels") != "0";
        let timer = perf::stage(Stage::Entities);
        demo.place_entities(
            time,
            &self.world_trace,
            &mut self.effects,
            &mut self.entities,
            &mut self.studio,
            &mut self.sprites,
            min_models,
        );
        drop(timer);
        if let Some(view) = demo.camera(seconds) {
            *camera = view;
        }
        time
    }

    /// The field of view the server set, such as a scope's.
    fn server_fov(&self) -> Option<f32> {
        self.demo
            .as_ref()
            .and_then(|demo| demo.client().client_data())
            .map(|data| data.f32("fov"))
            .filter(|&fov| fov > 1.0 && fov < 150.0)
    }

    /// Whether the offline weapon in hand looks through its scope.
    fn scoped(&self) -> bool {
        self.weapons
            .as_ref()
            .is_some_and(crate::weapons::Weapons::scoped)
    }

    /// The field of view while something narrows it.
    fn zoom_fov(&self) -> Option<f32> {
        if self.scoped() {
            Some(40.0)
        } else {
            self.server_fov().filter(|&fov| fov < 90.0)
        }
    }

    /// Draws the map as `camera` sees it at `seconds` since the map started.
    pub fn render(&mut self, renderer: &mut Renderer, camera: &Camera, seconds: f32) {
        self.render_with_preview(renderer, camera, seconds, None);
    }

    pub(crate) fn render_with_preview(
        &mut self,
        renderer: &mut Renderer,
        camera: &Camera,
        seconds: f32,
        mut preview: Option<PreviewOverlay<'_>>,
    ) {
        let (base_fov, wide, volume, vsync, logofile, logocolor) = {
            let settings = self.settings.borrow();
            (
                settings.number("fov"),
                settings.get("cl_widescreen_fov") == "1",
                settings.number("volume"),
                settings.vsync(),
                settings.get("cl_logofile").to_owned(),
                settings.get("cl_logocolor").to_owned(),
            )
        };
        if let Some(live) = &self.live {
            self.effects
                .decals
                .ensure_spray(&live.files, &mut self.sprites, &logofile, &logocolor);
            for (&player, wad) in &live.peer_sprays {
                self.effects
                    .decals
                    .set_peer_spray(player, wad, &mut self.sprites);
            }
            // Xash `CL_UpdateFlashlight` for the local EF_DIMLIGHT beam.
            if live.hud.flashlight_on() {
                self.effects.dlights.update_flashlight(
                    crate::dlights::LOCAL_FLASHLIGHT_KEY,
                    camera.origin,
                    camera.forward(),
                    seconds,
                    &self.world_trace,
                );
            }
        }
        renderer.sync_models(&self.studio, &mut self.sprites);
        let server_fov = self.server_fov();
        let scoped = self.scoped();
        let fov = if scoped {
            40.0
        } else {
            server_fov.unwrap_or(base_fov)
        };
        let aspect = {
            let settings = self.settings.borrow();
            match settings.get("vid_aspect") {
                "4:3" => 4.0 / 3.0,
                "16:9" => 16.0 / 9.0,
                "16:10" => 16.0 / 10.0,
                "21:9" => 21.0 / 9.0,
                _ => renderer.aspect(),
            }
        };
        let fov = if wide && server_fov.is_none() && !scoped {
            (2.0 * ((fov.to_radians() * 0.5).tan() * aspect * 0.75).atan()).to_degrees()
        } else {
            fov
        };
        renderer.set_vsync(vsync);
        {
            let s = self.settings.borrow();
            renderer.set_texture_filter(s.get("gl_texture_filter") != "0");
            renderer.set_gamma(s.number("gamma"), s.number("brightness"));
        }
        if let Some(sound) = &mut self.effects.sound {
            sound.set_volume(volume);
            let settings = self.settings.borrow();
            sound.update_output(settings.get("audio_output"));
            let voice_scale = settings.number("voice_scale");
            sound.set_voice_scale(voice_scale);
            sound.set_group_volumes(|name| settings.number(name));
            sound.set_high_quality(settings.get("hisound") != "0");
            drop(settings);
            if let Some(live) = &mut self.live {
                sound.set_room_type(live.room_type);
                for (player, samples, rate) in live.pending_voice.drain(..) {
                    sound.play_voice_pcm(usize::from(player), &samples, rate);
                }
            }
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

        let frustum = Frustum::new(view.view_projection);
        self.pvs.mark(eye);
        let mut visible = self.entities.visible(seconds, eye, forward);
        visible.retain(|slot| {
            let entity = &self.entities.list[slot.entity];
            let (mins, maxs) = entity.world_aabb();
            // Waves lift the surface of water out of its box.
            let waves = Vec3::splat(entity.wave_height.abs() * WAVE_REACH);
            !frustum.hides_box(mins - waves, maxs + waves) && self.pvs.box_visible(mins, maxs)
        });
        let mut light_styles = self.light_styles.values(seconds);
        // Night vision: raise light-style multipliers (approx. brighter ambient).
        if self
            .live
            .as_ref()
            .is_some_and(|live| live.hud.nightvision())
        {
            for value in &mut light_styles {
                *value = (*value).saturating_add(180).min(550);
            }
        }
        let lights = self.effects.dlights.active(seconds);
        let world_lights = self.effects.dlights.active_dynamic(seconds);
        let pvs = &self.pvs;
        let timer = perf::stage(Stage::Bones);
        let (studio, attachments) = self.studio.draws(
            seconds,
            &self.world_light,
            &light_styles,
            eye,
            forward,
            &lights,
            Some(&frustum),
            |origin| {
                pvs.point_visible(origin) || {
                    let pad = Vec3::splat(32.0);
                    pvs.box_visible(origin - pad, origin + pad)
                }
            },
        );
        drop(timer);
        let timer = perf::stage(Stage::Effects);
        self.effects
            .studio_events(&self.studio, &attachments, seconds, &mut self.sprites);
        let particles = self.effects.particle_vertices(eye, forward, right, view.up);
        self.effects.listen(eye, right);
        let mut sprites = self.sprites.draws(seconds, &view, &self.world_light);
        sprites.retain(|sprite| !frustum.hides(&sprite.corners));
        self.effects.decals.draws(
            eye,
            &frustum,
            &self.pvs,
            &self.sprites,
            &self.entities,
            &mut sprites,
        );
        // Beams draw added, so they sort with the translucent sprites.
        if let Some(demo) = &mut self.demo {
            sprites.extend(demo.beam_draws(seconds, &view, &self.sprites, &attachments));
        }

        drop(timer);
        perf::count(Counter::Models, studio.len());
        perf::count(Counter::SpriteQuads, sprites.len());

        let (sprites, translucent) = draw_order(&visible, &sprites);

        let size = renderer.size();
        let inset = self.inset_scene(size, seconds, &light_styles, fov);
        let timer = perf::stage(Stage::HudBuild);
        let mut hud = match &mut preview {
            Some(overlay) => {
                let settings = self.settings.borrow();
                let gap = if overlay.dynamic {
                    self.weapons.as_ref().map_or(6.0, Weapons::crosshair_gap)
                } else {
                    6.0
                };
                let mut rects = crosshair(size, gap, overlay.crosshair);
                overlay.hud.set_hud_scale(settings.hud_scale());
                rects.extend(overlay.hud.draw_preview(size, settings.hud_color()));
                rects
            }
            None => self.hud(size),
        };
        drop(timer);
        if let Some(liquid) = self.solids().liquid(eye) {
            let color = match liquid {
                bsp::contents::SLIME => [0.16, 0.32, 0.04, 0.3],
                bsp::contents::LAVA => [0.88, 0.24, 0.04, 0.35],
                _ => [0.36, 0.25, 0.12, 0.28],
            };
            hud.insert(0, HudRect::solid([0.0, 0.0], size, color));
        }

        let hud_atlas = match &preview {
            Some(overlay) => overlay.hud.sprite_atlas(),
            None => self.play_hud().and_then(LiveHud::sprite_atlas),
        };
        let overview_atlas = self.play_hud().and_then(LiveHud::overview_atlas);
        let avatar_atlas = self.play_hud().and_then(LiveHud::avatar_atlas);
        let fog = self
            .live
            .as_ref()
            .and_then(|live| live.hud.world_fog())
            .or_else(|| {
                self.solids().liquid(eye).map(|liquid| {
                    let color = match liquid {
                        bsp::contents::SLIME => [0.16, 0.32, 0.04],
                        bsp::contents::LAVA => [0.88, 0.24, 0.04],
                        _ => [0.12, 0.22, 0.28],
                    };
                    (color, 2.5)
                })
            })
            .unwrap_or(([0.0; 3], 0.0));
        let frame = FrameInput {
            view_projection: view.view_projection,
            eye,
            right,
            seconds,
            light_styles,
            entities: &self.entities.list,
            visible: &visible,
            studio: &studio,
            sprites: &sprites,
            translucent: &translucent,
            particles: &particles,
            hud: &hud,
            hud_atlas,
            overview_atlas,
            avatar_atlas,
            dlights: &world_lights,
            fog,
            pvs: &self.pvs,
        };
        let inset_frame =
            inset
                .as_ref()
                .zip(self.live_player.inset_pvs.as_ref())
                .map(|(inset, pvs)| {
                    let frame = FrameInput {
                        view_projection: inset.view_projection,
                        eye: inset.eye,
                        right: inset.right,
                        entities: &self.entities.list,
                        visible: &inset.visible,
                        studio: &inset.studio,
                        sprites: &inset.sprites,
                        translucent: &inset.translucent,
                        particles: &[],
                        hud: &[],
                        hud_atlas: None,
                        overview_atlas: None,
                        avatar_atlas: None,
                        dlights: &world_lights,
                        pvs,
                        ..frame
                    };
                    (frame, inset.rect)
                });
        renderer.render_views(
            &frame,
            inset_frame.as_ref().map(|(frame, rect)| (frame, *rect)),
        );
    }
}

/// What the inset view draws, kept until the frame is handed over.
struct InsetScene {
    view_projection: Mat4,
    eye: Vec3,
    right: Vec3,
    rect: [f32; 4],
    visible: Vec<Visible>,
    studio: Vec<StudioDraw>,
    sprites: Vec<SpriteDraw>,
    translucent: Vec<Translucent>,
}

/// Merges the translucent brush entities and sprites far to near, and puts
/// the sprites in the order they draw in, the solid ones first.
fn draw_order(visible: &[Visible], sprites: &[SpriteDraw]) -> (Vec<SpriteDraw>, Vec<Translucent>) {
    enum Item<'a> {
        Brush(usize),
        Sprite(&'a SpriteDraw),
    }

    let mut items: Vec<_> = visible
        .iter()
        .enumerate()
        .filter_map(|(index, visible)| Some((visible.sort?, Item::Brush(index))))
        .chain(
            sprites
                .iter()
                .filter_map(|sprite| Some((sprite.sort?, Item::Sprite(sprite)))),
        )
        .collect();
    items.sort_by(|(a, _), (b, _)| a.draw_order(b));

    let mut ordered = Vec::with_capacity(sprites.len());
    ordered.extend(
        sprites
            .iter()
            .filter(|sprite| sprite.sort.is_none())
            .cloned(),
    );
    let mut translucent = Vec::new();
    for (_, item) in items {
        match item {
            Item::Brush(index) => translucent.push(Translucent::Brush(index)),
            Item::Sprite(sprite) => {
                let at = ordered.len();
                ordered.push(sprite.clone());
                match translucent.last_mut() {
                    Some(Translucent::Sprites(run)) => run.end = at + 1,
                    _ => translucent.push(Translucent::Sprites(at..at + 1)),
                }
            }
        }
    }
    (ordered, translucent)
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
            let draw_time = map.update_live(time, &mut camera, movement, buttons, 0, 0.0)?;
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
                    "LAN weapon prediction: {} of {} acknowledged commands differed",
                    map.live_player.guns.wrong, map.live_player.guns.checked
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
    keys: Keys,
    /// Buttons pressed by a command rather than a held key, as aliases do.
    scripted: std::collections::BTreeSet<String>,
    /// Buttons pressed since the last frame, which count for it even when
    /// let go again at once, as `+duck;-duck` in a bind does.
    tapped: std::collections::BTreeSet<String>,
    /// What binds asked of the shell, oldest first.
    commands: std::collections::VecDeque<Effect>,
    mouse_captured: bool,
    mouse_uses_raw: bool,
    previous_motion: [f32; 2],
    /// Strafing asked for by the mouse since the last frame, as a part of
    /// `cl_sidespeed`.
    mouse_side: f32,
    next_frame: Option<Instant>,
    wheel_key: Option<String>,
    last_frame: Instant,
    /// When the map was shown, the zero of light style animation.
    map_start: Instant,
    /// Map time at `map_start`.
    start_seconds: f32,
    fps_window_start: Instant,
    fps_frames: u32,
    /// Smoothed FPS for `net_graph` / title.
    fps_display: f32,
    /// The player walking the map; none while a demo plays.
    player: Option<Player>,
    /// Flies through walls instead of walking.
    noclip: bool,
    move_vars: MoveVars,
    /// Seconds until the next footstep may sound.
    step_time: f32,
    /// A weapon slot picked since the last frame.
    selected: Option<usize>,
    /// Pending `usercmd_t.impulse` for the next live move.
    pending_impulse: u8,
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
            keys: Keys::default(),
            scripted: Default::default(),
            tapped: Default::default(),
            commands: Default::default(),
            pending_impulse: 0,
            mouse_captured: false,
            mouse_uses_raw: true,
            mouse_side: 0.0,
            next_frame: None,
            previous_motion: [0.0; 2],
            wheel_key: None,
            last_frame: now,
            map_start: now,
            start_seconds,
            fps_window_start: now,
            fps_frames: 0,
            fps_display: 0.0,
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

    pub(crate) fn attach_with_gpu(
        &mut self,
        window: Arc<Window>,
        mut gpu: crate::renderer::GpuOutput,
    ) -> Result<(), Box<dyn Error>> {
        let scene = self.scene.take().ok_or("map renderer already started")?;
        let size = window.inner_size();
        if size.width > 0 && size.height > 0 {
            gpu.config.width = size.width;
            gpu.config.height = size.height;
        }
        crate::renderer::set_vsync(
            &gpu.target,
            &gpu.device,
            &mut gpu.config,
            self.map.settings.borrow().vsync(),
        );
        self.renderer = Some(Renderer::from_gpu(gpu, &scene, &self.map)?);
        window.set_title(&self.title);
        self.window = Some(window);
        self.last_frame = Instant::now();
        self.map_start = self.last_frame;
        Ok(())
    }

    pub(crate) fn take_gpu(&mut self) -> Option<crate::renderer::GpuOutput> {
        self.renderer.take().map(Renderer::into_gpu)
    }

    pub fn session(&self) -> crate::menu::Session {
        crate::menu::Session { active: true }
    }

    /// Session key (for timestamp resets) and current Discord Rich Presence snapshot.
    pub fn discord_presence(
        &self,
        start_timestamp: Option<i64>,
        opts: crate::discord_rpc::PresenceOptions,
        catalog: &i18n::Catalog,
    ) -> (String, crate::discord_rpc::PresenceSnapshot) {
        use crate::discord_rpc::{LivePresence, PresenceSnapshot, clean_map_name};

        if let Some(live) = &self.map.live {
            let address = live.address().to_string();
            let map_clean = clean_map_name(&live.map_name);
            let session_key = format!("live:{address}:{map_clean}");
            let (max_players, local_team) = match &self.map.demo {
                Some(demo) => {
                    let client = demo.client();
                    let local_id = client.server.as_ref().map(|s| s.player_number + 1);
                    let team = local_id.and_then(|id| live.hud.team_of(id));
                    (client.max_clients(), team)
                }
                None => (0, None),
            };
            let hostname = live.hostname();
            let snapshot = PresenceSnapshot::live(
                &LivePresence {
                    server_name: hostname
                        .as_deref()
                        .unwrap_or_else(|| live.hud.server_name()),
                    address: &address,
                    map_name: &live.map_name,
                    players: live.hud.player_count(),
                    max_players,
                    local_team,
                },
                start_timestamp,
                opts,
                catalog,
            );
            return (session_key, snapshot);
        }

        if self.map.demo.is_some() {
            let label = clean_map_name(&self.title);
            let session_key = format!("demo:{label}");
            return (
                session_key,
                PresenceSnapshot::demo(&label, start_timestamp, catalog),
            );
        }

        let map = clean_map_name(&self.title);
        let session_key = format!("map:{map}");
        (
            session_key,
            PresenceSnapshot::local_map(&map, start_timestamp, catalog),
        )
    }

    /// Score slot, name, team, K/D, and whether that player is muted locally.
    pub fn player_roster(&self) -> Vec<(u8, String, String, i16, i16, bool)> {
        let Some(live) = &self.map.live else {
            return Vec::new();
        };
        let Some(demo) = &self.map.demo else {
            return Vec::new();
        };
        live.hud
            .roster(demo.client())
            .into_iter()
            .map(|(id, name, team, frags, deaths)| {
                let muted = id
                    .checked_sub(1)
                    .is_some_and(|slot| live.voice.is_muted(slot));
                (id, name, team, frags, deaths, muted)
            })
            .collect()
    }

    pub fn toggle_voice_mute(&mut self, score_id: u8) {
        let Some(live) = &mut self.map.live else {
            return;
        };
        let Some(slot) = score_id.checked_sub(1) else {
            return;
        };
        live.voice.toggle_muted(slot);
        let mask = live.voice.vban_mask();
        let _ = live.command(&format!("vban {mask:x}"));
    }

    pub fn play_mic_test(&self) {
        if let Some(sound) = &self.map.effects.sound {
            sound.play_mic_test();
        }
    }

    pub fn session_failed(&self) -> bool {
        self.session_failed
    }

    /// The server to come back to after a kick that Steam caused.
    pub fn steam_drop_address(&self) -> Option<std::net::SocketAddr> {
        self.map
            .live
            .as_ref()
            .filter(|live| live.steam_dropped)
            .map(Live::address)
    }

    /// Server asked for a map change — reconnect to this address.
    pub fn reconnect_address(&self) -> Option<std::net::SocketAddr> {
        self.map
            .live
            .as_ref()
            .filter(|live| live.needs_reconnect())
            .map(Live::reconnect_target)
    }

    pub fn start_demo_record(&mut self, path: &str, game: &str) -> Result<(), Box<dyn Error>> {
        let live = self
            .map
            .live
            .as_mut()
            .ok_or("record: join a server first")?;
        let map_name = live
            .map()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .unwrap_or("map");
        live.recorder = Some(crate::demo_record::DemoRecorder::start(
            std::path::Path::new(path),
            map_name,
            game,
            48,
        )?);
        Ok(())
    }

    pub fn stop_demo_record(&mut self) -> Result<bool, Box<dyn Error>> {
        let Some(live) = self.map.live.as_mut() else {
            return Ok(false);
        };
        let Some(recorder) = live.recorder.take() else {
            return Ok(false);
        };
        recorder.finish()?;
        Ok(true)
    }

    /// The map being played, such as `de_dust2`; empty outside live play.
    pub fn map_name(&self) -> String {
        self.map.live.as_ref().map_or_else(String::new, |live| {
            let name = live.map_name.trim_start_matches("maps/");
            name.trim_end_matches(".bsp").to_owned()
        })
    }

    pub fn live_address(&self) -> Option<std::net::SocketAddr> {
        self.map.live.as_ref().map(Live::address)
    }

    pub fn chatting(&self) -> bool {
        self.map
            .live
            .as_ref()
            .is_some_and(|live| live.hud.chat.is_some())
    }

    pub fn suspend_input(&mut self) {
        self.release_all();
        self.selected = None;
        if let Some(live) = &mut self.map.live {
            live.hud.scoreboard = false;
            live.hud.local_talking = false;
            live.voice.set_transmit(false);
        }
        self.set_mouse_captured(false);
    }

    /// Re-grab the pointer after focus returns (Alt+Tab) or a menu closes.
    pub fn resume_mouse_capture(&mut self) {
        if !self.chatting() && !self.spec_menu_active() {
            self.set_mouse_captured(true);
        }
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
        // As the stock client: a narrower view turns slower by as much,
        // times `zoom_sensitivity_ratio`.
        let zoom = self.map.zoom_fov().map_or(1.0, |fov| {
            fov / 90.0 * settings.number("zoom_sensitivity_ratio")
        });
        let sensitivity = settings.number("sensitivity") * zoom;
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
        let strafing = self.held("+strafe") || settings.get("lookstrafe") == "1";
        let pitch = dy * settings.number("m_pitch") * sensitivity * sign;
        let yaw = dx * settings.number("m_yaw") * sensitivity;
        let side_speed = settings.number("cl_sidespeed").max(1.0);
        drop(settings);
        self.previous_motion = delta;
        if strafing {
            // `m_side` of the stock client.
            self.mouse_side += dx * sensitivity * 0.8 / side_speed;
            self.camera.turn(pitch, 0.0);
        } else {
            self.camera.turn(pitch, -yaw);
        }
    }

    /// Walks the player with the keys held, or flies in noclip.
    fn held(&self, command: &str) -> bool {
        let pressed = |command: &str| {
            self.keys.held(command)
                || self.scripted.contains(command)
                || self.tapped.contains(command)
        };
        // `+speed` is the stock name of walking.
        pressed(command) || (command == "+walk" && pressed("+speed"))
    }

    fn axis(&self, positive: &str, negative: &str) -> f32 {
        f32::from(u8::from(self.held(positive))) - f32::from(u8::from(self.held(negative)))
    }

    fn movement_input(&self) -> MoveInput {
        // `+klook` turns forward and back into looking, `+strafe` turns the
        // turning keys and the mouse into strafing.
        let forward = if self.held("+klook") {
            0.0
        } else {
            self.axis("+forward", "+back")
        };
        let mut side = self.axis("+moveright", "+moveleft");
        if self.held("+strafe") {
            side += self.axis("+right", "+left");
        }
        MoveInput {
            forward,
            side: side.clamp(-1.0, 1.0),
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
            ("+attack2", button::ATTACK2),
            ("+showscores", button::SCORE),
        ]
        .into_iter()
        .filter(|(action, _)| self.held(action))
        .fold(0, |bits, (_, button)| bits | button)
    }

    fn move_player(&mut self, seconds: f32) {
        let mut input = self.movement_input();
        input.side = (input.side + std::mem::take(&mut self.mouse_side)).clamp(-1.0, 1.0);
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
                player_sounds(
                    &mut self.map.effects,
                    &self.map.world_trace,
                    player,
                    &mut self.step_time,
                    seconds,
                );
            }
            _ => self.fly(seconds),
        }
    }

    /// Works the gun with the buttons held; returns the view kick.
    fn use_weapon(&mut self, time: f32, frame_time: f32) -> Vec3 {
        let fire = self.held("+attack");
        let reload = self.held("+reload");
        let secondary = self.held("+attack2");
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
            secondary,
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
        self.fps_display = fps;
        let frame_ms = 1000.0 / fps;
        if let Some(window) = &self.window {
            window.set_title(&format!("{} - {fps:.0} fps, {frame_ms:.2} ms", self.title));
        }

        self.fps_window_start = now;
        self.fps_frames = 0;
    }

    pub fn take_vgui_menu(&mut self) -> Option<(u8, u16)> {
        self.map.live.as_mut()?.hud.take_vgui_menu()
    }

    /// `_vgui_menus 0` asks for the server's text menus instead.
    pub fn vgui_menus(&self) -> bool {
        let settings = self.map.settings.borrow();
        settings
            .userinfo()
            .get("_vgui_menus")
            .is_none_or(|value| value != "0")
    }

    /// Saves the next frame shown.
    /// Once a map has ended and its scoreboard is up, whether to save the
    /// picture of it (`cl_endgamescreenshot`).
    pub fn take_end_screenshot(&mut self) -> bool {
        let Some(live) = &mut self.map.live else {
            return false;
        };
        if live
            .intermission
            .is_none_or(|at| at.elapsed().as_secs_f32() < 1.0)
        {
            return false;
        }
        live.intermission = None;
        self.map.settings.borrow().get("cl_endgamescreenshot") != "0"
    }

    pub fn screenshot(&mut self, path: std::path::PathBuf) {
        if let Some(renderer) = &mut self.renderer {
            renderer.capture(path);
        }
    }

    /// Whether a demo, not a server, is being watched.
    pub fn playing_demo(&self) -> bool {
        self.map.live.is_none() && self.map.demo.is_some()
    }

    pub fn can_buy(&self) -> bool {
        self.map
            .live
            .as_ref()
            .is_some_and(|live| live.hud.can_buy())
    }

    pub fn take_command(&mut self) -> Option<Effect> {
        self.commands.pop_front()
    }

    /// The JSON of `rustclient.game` in live play.
    pub fn page_state(&self) -> Option<String> {
        let live = self.map.live.as_ref()?;
        let client = self.map.demo.as_ref()?.client();
        Some(live.hud.page_state(client).to_string())
    }

    pub fn take_motd(&mut self) -> Option<(String, String)> {
        self.map.live.as_mut()?.hud.take_motd()
    }

    pub fn live_hud_mut(&mut self) -> Option<&mut crate::live_hud::LiveHud> {
        self.map.live.as_mut().map(|live| &mut live.hud)
    }

    pub fn forward_command(&mut self, command: &str) -> Result<bool, Box<dyn Error>> {
        if let Some(live) = &mut self.map.live {
            live.command(command)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn spec_menu_active(&self) -> bool {
        self.map.live.as_ref().is_some_and(|live| {
            !live.hud.status.playable
                && live.hud.status.spectator_mode != 0
                && live.hud.spec_menu_open
        })
    }

    fn bound_input(&mut self, key: String, down: bool, repeat: bool) {
        if !down {
            let ended = self.keys.release(&key);
            self.end_binds(&ended);
            return;
        }
        if repeat {
            return;
        }
        let Some((chord, action)) = self.keys.press(&key, self.map.settings.borrow().binds())
        else {
            return;
        };
        // A bind that waits or releases by itself is a script: what it
        // presses stays down until it says otherwise, not while the key is.
        if binds::commands(&action).any(|command| command == "wait" || command.starts_with('-')) {
            self.run_command(&action);
            return;
        }
        let mut held = false;
        for command in binds::commands(&action) {
            held |= self.run_bound(command);
        }
        if held {
            self.keys.hold(&key, chord, action);
        }
    }

    /// Runs one command of a pressed bind. Says whether it lasts as long as
    /// the key does: a `+` command, ended by its `-` form.
    fn run_bound(&mut self, action: &str) -> bool {
        // With the weapon menu up, firing takes the choice and shoots nothing.
        if action == "+attack"
            && let Some(live) = &mut self.map.live
            && live.hud.weapon_menu.is_open()
        {
            let press = live.hud.weapon_menu.confirm();
            if let Err(error) = live.weapon_menu(press) {
                self.map
                    .settings
                    .borrow_mut()
                    .print(&format!("Weapon selection: {error}"));
            }
            return false;
        }
        if action.starts_with('+') {
            if is_client_button(action) {
                self.tapped.insert(action.to_owned());
            }
            // CS: duck while observing toggles the bottom spectator menu & mouse cursor.
            if action == "+duck"
                && let Some(live) = self.map.live.as_mut()
                && !live.hud.status.playable
                && live.hud.status.spectator_mode != 0
            {
                live.hud.spec_menu_open = !live.hud.spec_menu_open;
                live.hud.spec_popup = crate::live_hud::SpecPopup::None;
                let open = live.hud.spec_menu_open;
                self.set_mouse_captured(!open);
                return false;
            }
            // An HLTV proxy leaves the watching to the client.
            if let Some(live) = &mut self.map.live
                && let Some(observer) = &live.hltv
                && !live.hud.spec_menu_open
            {
                let next = observer.mode % 6 + 1;
                let command = match action {
                    "+attack" => Some("follownext 0".to_owned()),
                    "+attack2" => Some("follownext 1".to_owned()),
                    "+jump" => Some(format!("specmode {next}")),
                    _ => None,
                };
                if let Some(command) = command {
                    if action == "+jump" {
                        live.hud.choose_spectator_mode(next);
                    }
                    let _ = live.command(&command);
                }
            }
            // +use while observing switches the inset map.
            if action == "+use"
                && let Some(live) = &mut self.map.live
                && !live.hud.status.playable
                && live.hud.status.spectator_mode != 0
            {
                live.hud.spec_pip = !live.hud.spec_pip;
            }
            if action == "+showscores"
                && let Some(live) = &mut self.map.live
            {
                live.hud.scoreboard = true;
            }
            if action == "+voicerecord"
                && let Some(live) = &mut self.map.live
            {
                let enabled = self.map.settings.borrow().get("voice_enable") != "0";
                live.voice.set_transmit(enabled);
                live.hud.local_talking = enabled;
            }
            // Any other is the server's, such as a plugin's `+grab`.
            if !is_client_button(action) {
                self.run_command(action);
            }
            return true;
        }
        match action {
            "force_centerview" => self.camera.pitch = 0.0,
            "messagemode" => self.open_chat(false, None),
            "noclip" if self.map.live.is_none() => self.toggle_noclip(),
            action @ ("slot1" | "slot2" | "slot3" | "slot4" | "slot5" | "slot6" | "slot7"
            | "slot8" | "slot9" | "slot10") => {
                let number: u8 = action["slot".len()..].parse().unwrap_or(1);
                let slot = number - 1;
                // The key that carries the command: 0 for `slot10`.
                let digit = number % 10;
                if let Some(live) = &mut self.map.live {
                    // Spectator options: keys 1–6 map to OBS modes (locked…map chase).
                    if live.hud.spec_menu_open
                        && !live.hud.status.playable
                        && live.hud.status.spectator_mode != 0
                        && digit >= 1
                        && digit <= 6
                    {
                        live.hud.choose_spectator_mode(digit.into());
                        let _ = live.command(&format!("specmode {digit}"));
                        live.hud.spec_menu_open = false;
                    } else if live.hud.menu_accepts(digit) {
                        if let Err(error) = live.menuselect(digit) {
                            self.map
                                .settings
                                .borrow_mut()
                                .print(&format!("Menu: {error}"));
                        }
                    } else {
                        let fast = self.map.settings.borrow().get("hud_fastswitch") != "0";
                        let press = live.hud.press_slot(slot, fast);
                        if let Err(error) = live.weapon_menu(press) {
                            self.map
                                .settings
                                .borrow_mut()
                                .print(&format!("Weapon selection: {error}"));
                        }
                    }
                } else if (slot as usize) < crate::weapons::Weapons::count() {
                    self.selected = Some(usize::from(slot));
                }
            }
            "lastinv" => {
                if let Some(live) = &mut self.map.live
                    && let Err(error) =
                        live.last_inv(self.map.demo.as_ref().expect("LAN scene source"))
                {
                    self.map
                        .settings
                        .borrow_mut()
                        .print(&format!("Last weapon: {error}"));
                }
            }
            "invnext" | "invprev" => {
                let next = action == "invnext";
                if let Some(live) = &mut self.map.live {
                    live.hud.step_weapon(next);
                } else if self.map.weapons.is_some() {
                    let count = crate::weapons::Weapons::count();
                    let current = self.selected.unwrap_or(0);
                    self.selected = Some(if next {
                        (current + 1) % count
                    } else {
                        current.checked_sub(1).unwrap_or(count - 1)
                    });
                }
            }
            "messagemode2" => self.open_chat(true, None),
            "toggleconsole" | "togglemenu" => {}
            // Stock binds for client commands that are not implemented yet:
            // they must not be forwarded to the server.
            "sizeup" | "sizedown" => {}
            command if command.starts_with("impulse ") => {
                if let Ok(value) = command["impulse ".len()..].trim().parse::<u8>() {
                    self.pending_impulse = value;
                }
            }
            command => self.run_command(command),
        }
        false
    }

    /// Opens the line a server's `messagemode` asked for.
    pub fn open_server_chat(&mut self, line: &str) {
        if let Some((team, to)) = message_mode(line) {
            self.open_chat(team, to);
            if let Some(live) = &mut self.map.live {
                live.hud.chat_from_server = true;
            }
        }
    }

    /// Opens the line `messagemode` types into.
    fn open_chat(&mut self, team: bool, to: Option<String>) {
        if let Some(live) = &mut self.map.live {
            live.hud.chat = Some(String::new());
            live.hud.chat_team = team;
            live.hud.chat_to = to;
            live.hud.chat_from_server = false;
            live.hud.scoreboard = false;
            live.hud.local_talking = false;
            live.voice.set_transmit(false);
            // Typing takes the keys over.
            self.release_all();
        }
    }

    /// Ends the `+` commands of binds no longer held.
    fn end_binds(&mut self, ended: &[String]) {
        for command in ended.iter().flat_map(|action| binds::commands(action)) {
            if command == "+voicerecord" {
                if let Some(live) = &mut self.map.live {
                    live.voice.set_transmit(false);
                    live.hud.local_talking = false;
                }
            } else if let Some(name) = command.strip_prefix('+')
                && !is_client_button(command)
            {
                self.run_command(&format!("-{name}"));
            }
        }
        let scores = self.held("+showscores");
        if let Some(live) = &mut self.map.live {
            live.hud.scoreboard = scores;
        }
    }

    /// Lets go of the wheel's last notch.
    fn release_wheel(&mut self) {
        if let Some(key) = self.wheel_key.take() {
            self.bound_input(key, false, false);
        }
    }

    fn release_all(&mut self) {
        let ended = self.keys.clear();
        for button in std::mem::take(&mut self.scripted) {
            self.end_binds(&[button]);
        }
        self.end_binds(&ended);
    }

    /// Carries out a command that is the running client's to do, from the
    /// console, a script or a menu. Says whether it was one.
    pub fn client_command(&mut self, line: &str) -> bool {
        // What `messagemode` sends the typed text as keeps its case, and is
        // never run here, whatever is in it.
        if let Some((team, to)) = message_mode(line)
            && to.is_some()
        {
            self.open_chat(team, to);
            return true;
        }
        let line = line.trim().to_ascii_lowercase();
        if line.starts_with('+') && is_client_button(&line) {
            self.run_bound(&line);
            self.scripted.insert(line);
            return true;
        }
        if let Some(name) = line.strip_prefix('-') {
            let button = format!("+{name}");
            if is_client_button(&button) {
                self.scripted.remove(&button);
                self.end_binds(&[button]);
                return true;
            }
        }
        let (name, rest) = line.split_once(' ').unwrap_or((&line, ""));
        if let "play" | "spk" | "speak" | "stopsound" | "stopmusic" = name {
            if let Some(sound) = &mut self.map.effects.sound {
                let rest = rest.trim_matches('"');
                match name {
                    "stopsound" => sound.stop_all(),
                    "stopmusic" => sound.stop_server_sounds(),
                    "play" => sound.say(&[rest]),
                    _ => sound.say(&rest.split_whitespace().collect::<Vec<_>>()),
                }
            }
            return true;
        }
        match line.as_str() {
            "autobuy" | "rebuy" => {
                if let Some(live) = &mut self.map.live
                    && let Err(error) = live.auto_buy(line == "rebuy")
                {
                    self.map
                        .settings
                        .borrow_mut()
                        .print(&format!("Buy: {error}"));
                }
                self.map.live.is_some()
            }
            "messagemode" | "messagemode2" | "lastinv" | "invnext" | "invprev"
            | "force_centerview" | "slot1" | "slot2" | "slot3" | "slot4" | "slot5" | "slot6"
            | "slot7" | "slot8" | "slot9" | "slot10" => {
                self.run_bound(&line);
                true
            }
            _ if line.starts_with("impulse ") => {
                self.run_bound(&line);
                true
            }
            _ => false,
        }
    }

    /// A console command from a bind; what it asks of the shell waits in
    /// turn.
    fn run_command(&mut self, line: &str) {
        let mut settings = self.map.settings.borrow_mut();
        let mut effect = settings.user_command(line);
        while let Some(next) = effect {
            self.commands.push_back(next);
            effect = settings.take_effect();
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
                KeyCode::Escape => {
                    live.hud.chat = None;
                    live.hud.chat_team = false;
                }
                KeyCode::Backspace => {
                    chat.pop();
                }
                KeyCode::Enter | KeyCode::NumpadEnter => {
                    let team = live.hud.chat_team;
                    live.hud.chat_team = false;
                    let to = live.hud.chat_to.take();
                    // The player's own `messagemode <command>` runs in the
                    // console, as typed there; chat and a server's line go
                    // straight to the server.
                    let console = to.is_some() && !live.hud.chat_from_server;
                    let command = live.hud.chat.take().as_deref().and_then(|text| {
                        if let Some(to) = &to {
                            typed_command(to, text)
                        } else if team {
                            say_team_command(text)
                        } else {
                            say_command(text)
                        }
                    });
                    if console {
                        if let Some(command) = command {
                            self.run_command(&command);
                        }
                    } else if let Some(command) = command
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
        if event.state == ElementState::Pressed
            && !event.repeat
            && let Some(live) = &mut self.map.live
        {
            if code == KeyCode::Escape && live.hud.weapon_menu.is_open() {
                let press = live.hud.weapon_menu.cancel();
                let _ = live.weapon_menu(press);
                return;
            }
            if code == KeyCode::Escape && live.hud.menu().is_some() {
                let _ = live.menuselect(0);
                live.hud.clear_menu();
                return;
            }
            // Spectator Options: O toggles the overview inset (PiP).
            if code == KeyCode::KeyO
                && live.hud.spec_menu_open
                && !live.hud.status.playable
                && live.hud.status.spectator_mode != 0
            {
                live.hud.spec_pip = !live.hud.spec_pip;
                return;
            }
            let digit = match code {
                KeyCode::Digit0 | KeyCode::Numpad0 => Some(0),
                KeyCode::Digit1 | KeyCode::Numpad1 => Some(1),
                KeyCode::Digit2 | KeyCode::Numpad2 => Some(2),
                KeyCode::Digit3 | KeyCode::Numpad3 => Some(3),
                KeyCode::Digit4 | KeyCode::Numpad4 => Some(4),
                KeyCode::Digit5 | KeyCode::Numpad5 => Some(5),
                KeyCode::Digit6 | KeyCode::Numpad6 => Some(6),
                KeyCode::Digit7 | KeyCode::Numpad7 => Some(7),
                KeyCode::Digit8 | KeyCode::Numpad8 => Some(8),
                KeyCode::Digit9 | KeyCode::Numpad9 => Some(9),
                _ => None,
            };
            if let Some(digit) = digit
                && live.hud.menu_accepts(digit)
            {
                if let Err(error) = live.menuselect(digit) {
                    self.map
                        .settings
                        .borrow_mut()
                        .print(&format!("Menu: {error}"));
                }
                return;
            }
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
            WindowEvent::Focused(focused) => {
                if focused {
                    // Alt+Tab / click-to-focus: restore grab without requiring an extra LMB.
                    self.resume_mouse_capture();
                } else {
                    self.release_all();
                    if let Some(live) = &mut self.map.live {
                        live.hud.scoreboard = false;
                        live.hud.local_talking = false;
                        live.voice.set_transmit(false);
                    }
                    self.set_mouse_captured(false);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if self.spec_menu_active()
                    && let Some(live) = self.map.live.as_mut()
                {
                    live.hud.spec_cursor = [position.x as f32, position.y as f32];
                } else if self.mouse_captured && !self.mouse_uses_raw {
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
                    // Each notch is a press of its own, so the one before
                    // ends first; this one lasts until a frame has run.
                    self.release_wheel();
                    self.bound_input(key.clone(), true, false);
                    self.wheel_key = Some(key);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if self.chatting() {
                    return;
                }
                let down = state == ElementState::Pressed;
                if self.spec_menu_active() && down {
                    if down
                        && button == winit::event::MouseButton::Left
                        && let Some(window) = &self.window
                        && let Some(demo) = self.map.demo.as_ref()
                        && let Some(live) = self.map.live.as_mut()
                    {
                        let size = window.inner_size();
                        let cursor = live.hud.spec_cursor;
                        if let Some(action) = live.hud.click_spectator_menu(
                            [size.width as f32, size.height as f32],
                            cursor,
                            demo.client(),
                        ) {
                            use crate::live_hud::SpecAction;
                            match action {
                                SpecAction::Close => {
                                    live.hud.spec_menu_open = false;
                                    live.hud.spec_popup = crate::live_hud::SpecPopup::None;
                                    self.set_mouse_captured(true);
                                }
                                SpecAction::TogglePip => {
                                    live.hud.spec_pip = !live.hud.spec_pip;
                                }
                                SpecAction::ToggleScores => {
                                    live.hud.scoreboard = !live.hud.scoreboard;
                                }
                                SpecAction::ToggleDirector => {
                                    live.hud.spec_auto_director = !live.hud.spec_auto_director;
                                }
                                SpecAction::PrevPlayer => {
                                    let _ = live.command("follownext 1");
                                }
                                SpecAction::NextPlayer => {
                                    let _ = live.command("follownext 0");
                                }
                                SpecAction::SelectPlayer(name) => {
                                    let safe = name.replace('"', "");
                                    let _ = live.command(&format!("follow \"{safe}\""));
                                }
                                SpecAction::SelectMode(mode) => {
                                    live.hud.choose_spectator_mode(mode);
                                    let _ = live.command(&format!("specmode {mode}"));
                                }
                            }
                        }
                    }
                    return;
                }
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
                let (pitch_speed, yaw_speed) = {
                    let settings = self.map.settings.borrow();
                    let slow = if self.held("+walk") {
                        settings.number("cl_anglespeedkey")
                    } else {
                        1.0
                    };
                    (
                        settings.number("cl_pitchspeed") * slow,
                        settings.number("cl_yawspeed") * slow,
                    )
                };
                let klook = if self.held("+klook") {
                    self.axis("+back", "+forward")
                } else {
                    0.0
                };
                let turn = if self.held("+strafe") {
                    0.0
                } else {
                    self.axis("+left", "+right")
                };
                self.camera.turn(
                    (self.axis("+lookdown", "+lookup") + klook) * pitch_speed * seconds.min(0.1),
                    turn * yaw_speed * seconds.min(0.1),
                );

                if self.map.live.is_some() {
                    let time = (now - self.map_start).as_secs_f32();
                    let input = self.movement_input();
                    let buttons = self.live_buttons();
                    let impulse = std::mem::take(&mut self.pending_impulse);
                    let mouse_side = std::mem::take(&mut self.mouse_side);
                    if let Some(live) = &mut self.map.live {
                        let speed = self.map.settings.borrow().number("cl_sidespeed");
                        live.strafe_by_mouse(mouse_side * speed.max(1.0));
                    }
                    match self.map.update_live(
                        time,
                        &mut self.camera,
                        input,
                        buttons,
                        impulse,
                        self.fps_display,
                    ) {
                        Ok(time) => {
                            let view = self.map.live_view(&self.camera);
                            if let Some(renderer) = &mut self.renderer {
                                self.map.render(renderer, &view, time);
                            }
                        }
                        Err(error) => {
                            if error.to_string() == "mapchange" {
                                eprintln!("LAN map changed — reconnecting…");
                            } else {
                                eprintln!("LAN session ended: {error}");
                            }
                            self.session_failed = true;
                        }
                    }
                    self.count_frame(now);
                    self.tapped.clear();
                    self.release_wheel();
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
                        roll: self.camera.roll,
                    };
                    self.map.render(renderer, &view, seconds);
                }

                self.count_frame(now);
                self.tapped.clear();
                self.release_wheel();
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
        crate::steam::run_callbacks();
        pace(
            &mut self.next_frame,
            self.map.settings.borrow().number("fps_max"),
        );
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}

/// Whether `line` is `messagemode` or `messagemode2`, the latter a team's,
/// with the command the typed text is for.
fn message_mode(line: &str) -> Option<(bool, Option<String>)> {
    let line = line.trim();
    let (name, to) = line.split_once(' ').unwrap_or((line, ""));
    let team = match name.to_ascii_lowercase().as_str() {
        "messagemode" => false,
        "messagemode2" => true,
        _ => return None,
    };
    let to = to.trim().trim_matches('"').trim();
    Some((team, (!to.is_empty()).then(|| to.to_owned())))
}
