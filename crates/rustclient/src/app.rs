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

use crate::binds::Keys;
use crate::brush_entities::BrushEntities;
use crate::camera::Camera;
use crate::demo_player::{DemoPlayer, info_value};
use crate::effects::Effects;
use crate::gamma::GammaTables;
use crate::hud::{HudRect, crosshair, number};
use crate::light_styles::LightStyles;
use crate::lightmaps::LightmapAtlas;
use crate::live::{Input as LiveInput, Live, button, player_is_playable};
use crate::live_hud::{PlayerStatus, RadarBlip, say_command, say_team_command};
use crate::mesh::Mesh;
use crate::player_move::{
    MAX_PHYSENT_BRUSHES, MAX_PHYSENT_PLAYERS, MoveInput, MoveVars, Player, Solids,
};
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
use protocol::state::Fields;
use studio::pose::AnimationState;

/// Stock mouse yaw and pitch per count, multiplied by sensitivity.
const MOUSE_DEGREES_PER_COUNT: f32 = 0.022;
/// Units per second, the stock `sv_maxspeed`.
const FLY_SPEED: f32 = 320.0;
const FAST_MULTIPLIER: f32 = 3.0;
/// `sv_gravity` on a map with no server.
const DEFAULT_GRAVITY: f32 = 800.0;
/// GoldSrc suppresses ordinary steps at or below this speed.
const STEP_SPEED: f32 = 150.0;
/// From a standing player's origin down to the feet.

/// GoldSrc observer modes from `iuser1`.
const OBS_CHASE_LOCKED: i32 = 1;
const OBS_CHASE_FREE: i32 = 2;
const OBS_ROAMING: i32 = 3;
const OBS_IN_EYE: i32 = 4;
const OBS_MAP_FREE: i32 = 5;
const OBS_MAP_CHASE: i32 = 6;

/// Standing eye height used by the CS client spectator helpers.
const SPEC_VIEW_HEIGHT: f32 = 28.0;
const SPEC_DUCK_VIEW: f32 = 12.0;
const SPEC_DEAD_VIEW: f32 = -8.0;
/// Stock GoldSrc chase camera distance (`V_GetChaseOrigin`).
const SPEC_CHASE_DIST: f32 = 96.0;
/// Altitude for fallback 3D top-down overview camera when no 2D overview BMP exists.
const SPEC_MAP_HEIGHT: f32 = 512.0;
/// How fast chase distance recovers after clearing a wall (`1/s`).
const SPEC_CHASE_OUT_RATE: f32 = 6.0;
/// How fast eye height follows duck/stand (`1/s`).
const SPEC_HEIGHT_RATE: f32 = 14.0;
/// Soft follow on chase/map camera origin so wall clips do not stutter.
const SPEC_ORIGIN_RATE: f32 = 18.0;
/// Smooth follow rate for server-driven roaming origin (`OBS_ROAMING`).
const SPEC_ROAM_RATE: f32 = 28.0;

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

fn spectator_eye_height(target: &protocol::state::EntityState) -> f32 {
    // SOLID_NOT (0): dead / non-solid. usehull 1: ducked.
    if target.solid == 0 {
        SPEC_DEAD_VIEW
    } else if target.use_hull == 1 {
        SPEC_DUCK_VIEW
    } else {
        SPEC_VIEW_HEIGHT
    }
}

/// Recover view pitch from networked player angles (`angles[0] = pitch/3`).
fn in_eye_pitch(entity_pitch: f32) -> f32 {
    (-entity_pitch * 3.0).clamp(-89.0, 89.0)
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

/// Feet of the watched player: prefer clientdata when chasing self (after
/// death the pawn entity is often NODRAW with a stale/zero origin), else the
/// interpolated entity pose, else the last good focus (`vJumpOrigin`).
fn spectator_feet(
    demo: &DemoPlayer,
    data: &Fields,
    target: &protocol::state::EntityState,
    seconds: f32,
    last_focus: Option<Vec3>,
) -> (Vec3, Vec3) {
    let client_feet = Vec3::from_array(data.vec3("origin"));
    let pose = demo.player_pose(target.number, seconds);
    let entity_feet = pose
        .map(|(origin, _)| origin)
        .unwrap_or_else(|| Vec3::from_array(target.origin));
    let entity_angles = pose
        .map(|(_, angles)| angles)
        .unwrap_or_else(|| Vec3::from_array(target.angles));

    let watching_self = local_player_number(demo) == Some(target.number);
    let feet = if watching_self && origin_plausible(client_feet) {
        // Dying / deathcam: server keeps simorg on the corpse; the entity
        // slot for self is unreliable (EF_NODRAW → often 0,0,0).
        client_feet
    } else if origin_plausible(entity_feet) {
        entity_feet
    } else if origin_plausible(client_feet) {
        client_feet
    } else if let Some(prev) = last_focus.filter(|&p| origin_plausible(p)) {
        prev
    } else {
        client_feet
    };
    (feet, entity_angles)
}

fn chase_origin(
    world: &WorldTrace,
    focus: Vec3,
    pitch: f32,
    yaw: f32,
    distance: f32,
) -> (Vec3, f32) {
    let look = Camera {
        origin: focus,
        pitch,
        yaw,
        roll: 0.0,
    };
    // Trace backward from the focus along the view (same idea as V_GetChaseOrigin).
    let back = -look.forward();
    let end = focus + back * distance;
    let hit = world.trace(focus, end);
    if hit.hit() {
        let kept = (hit.end - focus).length().max(0.0) - 4.0;
        (focus + back * kept.max(0.0), kept.max(0.0))
    } else {
        (end, distance)
    }
}

fn ease_toward(current: f32, target: f32, rate: f32, dt: f32) -> f32 {
    let t = 1.0 - (-rate * dt.max(0.0)).exp();
    current + (target - current) * t.clamp(0.0, 1.0)
}

fn ease_vec(current: Vec3, target: Vec3, rate: f32, dt: f32) -> Vec3 {
    let t = 1.0 - (-rate * dt.max(0.0)).exp();
    current.lerp(target, t.clamp(0.0, 1.0))
}

/// Keep a stable camera when the desired point jumps into garbage (world 0).
fn settle_spec_origin(
    state: &mut LivePlayer,
    desired: Vec3,
    reset: bool,
    rate: f32,
    dt: f32,
) -> Vec3 {
    let origin = if reset {
        desired
    } else if let Some(prev) = state.spec_origin {
        let jump = (desired - prev).length_squared();
        // Real teleports (new target) snap; a plunge toward world origin does not.
        if jump > 200.0 * 200.0 {
            if origin_plausible(desired) || !origin_plausible(prev) {
                desired
            } else {
                prev
            }
        } else {
            ease_vec(prev, desired, rate, dt)
        }
    } else {
        desired
    };
    state.spec_origin = Some(origin);
    origin
}

fn look_at(from: Vec3, to: Vec3) -> Option<(f32, f32)> {
    let delta = to - from;
    if delta.length_squared() <= 1.0 {
        return None;
    }
    let flat = Vec3::new(delta.x, delta.y, 0.0);
    let yaw = if flat.length_squared() > 1.0 {
        flat.y.atan2(flat.x).to_degrees().rem_euclid(360.0)
    } else {
        return None;
    };
    let pitch = (-delta.z)
        .atan2(flat.length())
        .to_degrees()
        .clamp(-30.0, 60.0);
    Some((pitch, yaw))
}

fn apply_spectator_camera(
    camera: &mut Camera,
    demo: &DemoPlayer,
    data: &Fields,
    view_entity: Option<u16>,
    world: &WorldTrace,
    seconds: f32,
    state: &mut LivePlayer,
) {
    let mode = data.i32("iuser1");
    let client_feet = Vec3::from_array(data.vec3("origin"));
    let local_origin = client_feet + Vec3::from_array(data.vec3("view_ofs"));
    let dt = if state.spec_seconds > 0.0 {
        (seconds - state.spec_seconds).clamp(0.0, 0.1)
    } else {
        0.0
    };
    state.spec_seconds = seconds;

    // Free Look (OBS_ROAMING) and Free Map Overview (OBS_MAP_FREE) move freely
    // using the spectator's own position rather than locking onto a target.
    if mode == OBS_ROAMING {
        let reset = state.spec_key.0 != OBS_ROAMING;
        state.spec_key = (OBS_ROAMING, 0);
        let desired = if origin_plausible(local_origin) {
            local_origin
        } else if origin_plausible(client_feet) {
            client_feet
        } else {
            state.spec_origin.unwrap_or(local_origin)
        };
        camera.origin = settle_spec_origin(state, desired, reset, SPEC_ROAM_RATE, dt);
        state.spec_focus = Some(camera.origin);
        return;
    }

    if mode == OBS_MAP_FREE {
        let reset = state.spec_key.0 != OBS_MAP_FREE;
        state.spec_key = (OBS_MAP_FREE, 0);
        let base = if origin_plausible(local_origin) {
            local_origin
        } else if origin_plausible(client_feet) {
            client_feet
        } else {
            state.spec_focus.unwrap_or(local_origin)
        };
        state.spec_focus = Some(base);
        // Top-down overview camera; trace upward so we stay inside the map ceiling.
        let ceil = world.trace(base, base + Vec3::Z * SPEC_MAP_HEIGHT);
        let top = if ceil.hit() {
            ceil.end - Vec3::Z * 16.0
        } else {
            base + Vec3::Z * SPEC_MAP_HEIGHT
        };
        camera.pitch = 89.0;
        camera.yaw = 0.0;
        camera.origin = settle_spec_origin(state, top, reset, SPEC_ORIGIN_RATE, dt);
        return;
    }

    let Some(target) = spectator_target(demo, data, view_entity) else {
        // Same idea as `vJumpOrigin`: keep the last in-map camera if simorg is junk.
        if mode == 0 {
            camera.origin = if origin_plausible(local_origin) {
                local_origin
            } else if origin_plausible(client_feet) {
                client_feet
            } else {
                state.spec_origin.unwrap_or(local_origin)
            };
            state.spec_origin = Some(camera.origin);
            state.spec_focus = Some(client_feet);
        }
        state.spec_key = (mode, 0);
        return;
    };
    let key = (mode, target.number);
    let reset = state.spec_key != key;
    state.spec_key = key;

    let (feet, entity_angles) = spectator_feet(demo, data, target, seconds, state.spec_focus);
    state.spec_focus = Some(feet);

    let wanted_height = spectator_eye_height(target);
    let height = if reset || state.spec_height == 0.0 {
        wanted_height
    } else {
        ease_toward(state.spec_height, wanted_height, SPEC_HEIGHT_RATE, dt)
    };
    state.spec_height = height;
    let focus = feet + Vec3::Z * height;

    // Dying chase: server packs the killer in `iuser3` (self is `iuser2`).
    let killer = u16::try_from(data.i32("iuser3"))
        .ok()
        .filter(|&n| n != 0 && n != target.number);
    let killer_origin = killer.and_then(|killer_n| {
        demo.player_pose(killer_n, seconds)
            .map(|(origin, _)| origin)
            .or_else(|| {
                demo.client()
                    .entities()
                    .find(|e| e.number == killer_n)
                    .map(|e| Vec3::from_array(e.origin))
            })
            .filter(|&p| origin_plausible(p))
    });

    let target_dead = local_player_number(demo) == Some(target.number) || target.solid == 0;
    // Deathcam free-chase: aim once at the killer (`V_GetDirectedChasePosition`).
    let death_chase = mode == OBS_CHASE_FREE && killer_origin.is_some() && target_dead;
    if death_chase {
        if !state.spec_death_look {
            if let Some((pitch, yaw)) = killer_origin.and_then(|pos| look_at(focus, pos)) {
                camera.pitch = pitch;
                camera.yaw = yaw;
                state.spec_death_look = true;
            }
        }
    } else {
        state.spec_death_look = false;
    }

    let locked_angles = if mode == OBS_CHASE_LOCKED && target_dead {
        killer_origin
            .and_then(|pos| look_at(focus, pos))
            .unwrap_or_else(|| {
                (
                    in_eye_pitch(entity_angles.x),
                    entity_angles.y.rem_euclid(360.0),
                )
            })
    } else {
        (
            in_eye_pitch(entity_angles.x),
            entity_angles.y.rem_euclid(360.0),
        )
    };

    let mut set_chase = |pitch: f32, yaw: f32, max_dist: f32| {
        let (_, hit_dist) = chase_origin(world, focus, pitch, yaw, max_dist);
        let dist = if reset {
            hit_dist
        } else if hit_dist < state.spec_chase_dist {
            // Pull in immediately so walls do not clip the camera.
            hit_dist
        } else {
            ease_toward(state.spec_chase_dist, hit_dist, SPEC_CHASE_OUT_RATE, dt)
        };
        state.spec_chase_dist = dist;
        let look = Camera {
            origin: focus,
            pitch,
            yaw,
            roll: 0.0,
        };
        let desired = focus - look.forward() * dist;
        camera.origin = settle_spec_origin(state, desired, reset, SPEC_ORIGIN_RATE, dt);
    };

    match mode {
        OBS_IN_EYE => {
            // Prefer exact server-synced eye origin when close to the watched player.
            let view_ofs = Vec3::from_array(data.vec3("view_ofs"));
            let exact_eye = origin_plausible(local_origin)
                && view_ofs.z > 0.0
                && client_feet.distance_squared(feet) < 48.0 * 48.0;
            camera.origin = if exact_eye { local_origin } else { focus };
            camera.pitch = in_eye_pitch(entity_angles.x);
            camera.yaw = entity_angles.y.rem_euclid(360.0);
            if target.solid == 0 {
                // Dead first-person: tip the view like the stock client.
                camera.pitch = 80.0;
            }
            state.spec_origin = Some(camera.origin);
            state.spec_chase_dist = SPEC_CHASE_DIST;
        }
        OBS_CHASE_LOCKED => {
            let (pitch, yaw) = locked_angles;
            camera.pitch = pitch;
            camera.yaw = yaw;
            set_chase(pitch, yaw, SPEC_CHASE_DIST);
        }
        OBS_CHASE_FREE => {
            if reset && !death_chase {
                camera.yaw = entity_angles.y.rem_euclid(360.0);
                camera.pitch = 15.0;
            }
            set_chase(camera.pitch, camera.yaw, SPEC_CHASE_DIST);
        }
        OBS_MAP_CHASE => {
            let yaw = entity_angles.y.rem_euclid(360.0);
            let ceil = world.trace(focus, focus + Vec3::Z * SPEC_MAP_HEIGHT);
            let top = if ceil.hit() {
                ceil.end - Vec3::Z * 16.0
            } else {
                focus + Vec3::Z * SPEC_MAP_HEIGHT
            };
            camera.pitch = 89.0;
            camera.yaw = yaw;
            camera.origin = settle_spec_origin(state, top, reset, SPEC_ORIGIN_RATE, dt);
        }
        _ => {
            // Pre-observer deathcam (iuser1 still 0): lift above the body.
            let desired = feet + Vec3::Z * 40.0;
            camera.origin = settle_spec_origin(state, desired, reset, SPEC_ORIGIN_RATE, dt);
            let fallback_killer = u16::try_from(data.i32("iuser2"))
                .ok()
                .filter(|&n| n != 0 && n != target.number)
                .and_then(|n| {
                    demo.player_pose(n, seconds)
                        .map(|(origin, _)| origin)
                        .or_else(|| {
                            demo.client()
                                .entities()
                                .find(|e| e.number == n)
                                .map(|e| Vec3::from_array(e.origin))
                        })
                        .filter(|&p| origin_plausible(p))
                });
            if let Some((pitch, yaw)) = killer_origin
                .or(fallback_killer)
                .and_then(|pos| look_at(camera.origin, pos))
            {
                camera.pitch = pitch;
                camera.yaw = yaw;
            } else {
                camera.pitch = 15.0;
                camera.yaw = entity_angles.y.rem_euclid(360.0);
            }
        }
    }
}

#[cfg(test)]
mod spectator_tests {
    use super::*;

    #[test]
    fn in_eye_recovers_view_pitch_from_network_angles() {
        // Entity stores pitch/3; looking 30° down → network −10 → view +30.
        assert!((in_eye_pitch(-10.0) - 30.0).abs() < 0.01);
        assert!((in_eye_pitch(10.0) - (-30.0)).abs() < 0.01);
    }

    #[test]
    fn settle_rejects_teleport_into_world_origin() {
        let mut state = LivePlayer {
            spec_origin: Some(Vec3::new(1000.0, 2000.0, 50.0)),
            ..LivePlayer::default()
        };
        let kept = settle_spec_origin(&mut state, Vec3::ZERO, false, SPEC_ORIGIN_RATE, 0.016);
        assert!(origin_plausible(kept));
        assert!((kept - Vec3::new(1000.0, 2000.0, 50.0)).length() < 1.0);
    }

    #[test]
    fn origin_zero_is_not_plausible() {
        assert!(!origin_plausible(Vec3::ZERO));
        assert!(origin_plausible(Vec3::new(100.0, 0.0, 0.0)));
    }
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
    firing: bool,
    /// Live `cl_dynamiccrosshair` gap (pixels), eases with fire / rest.
    crosshair_gap: f32,
    last_sound_command: u32,
    /// Previous viewmodel sequence for a short blend into the new pose.
    /// Spectator smoothing: last mode/target, eye height, chase distance, origin.
    spec_key: (i32, u16),
    spec_height: f32,
    spec_chase_dist: f32,
    spec_origin: Option<Vec3>,
    /// Last good chase focus (`vJumpOrigin` stand-in).
    spec_focus: Option<Vec3>,
    /// Deathcam already aimed at `iuser3` once.
    spec_death_look: bool,
    spec_seconds: f32,
    watched_hands: Option<usize>,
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
                impulse,
            },
        )?;
        self.live_player.firing = buttons & button::ATTACK != 0;
        {
            let gap = &mut self.live_player.crosshair_gap;
            if *gap <= 0.0 {
                *gap = 6.0;
            }
            // Per-tick ease: opens while holding fire, settles when idle.
            if self.live_player.firing && self.live_player.playable {
                *gap = (*gap + 0.55).min(14.0);
            } else {
                *gap = (*gap - 0.35).max(4.0);
            }
        }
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
        if let Some(angles) = live.angle.take() {
            camera.pitch = angles.x;
            camera.yaw = angles.y;
        }
        // The server sends the watched player's hands no animation, so a
        // new weapon in them starts from its idle.
        if in_eye_model_changed(
            &mut self.live_player.watched_hands,
            demo.watched_view_model(),
        ) {
            live.weapon_anim = (0, 0, demo.client_time(seconds));
        }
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
        let model = data_model(demo);
        let view_entity = live.view_entity;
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
            let mode = data.i32("iuser1");
            live.hud.set_status(PlayerStatus {
                health: state.health,
                playable: state.playable,
                spectator_mode: mode,
                spectator_target: target,
                spectator_target_id: target_id,
                fov: {
                    let fov = data.f32("fov");
                    if fov > 1.0 { fov } else { 90.0 }
                },
                health_flash_until: None,
            });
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
            let mut blips = Vec::new();
            let mut focus = None;
            for entity in demo.client().entities() {
                if entity.number == 0 || entity.number > 32 {
                    continue;
                }
                let id = entity.number as u8;
                if live.hud.team_of(id).is_none() {
                    continue;
                }
                let kind = if live
                    .hud
                    .team_of(id)
                    .is_some_and(|t| t.eq_ignore_ascii_case("CT"))
                {
                    1
                } else {
                    0
                };
                blips.push((entity.origin[0], entity.origin[1], kind, id == target));
                if live.hud.carries_bomb(id) {
                    blips.push((entity.origin[0], entity.origin[1], 2, false));
                }
                if id == target {
                    focus = Some((entity.origin[0], entity.origin[1], entity.angles[1]));
                }
            }
            let (bomb, hostages) = live.hud.objective_origins();
            if let Some(pos) = bomb {
                blips.push((pos[0], pos[1], 2, false));
            }
            for pos in hostages {
                blips.push((pos[0], pos[1], 3, false));
            }
            live.hud.set_overview_blips(blips);
            live.hud.set_overview_focus(focus);
        }
        let mode = self.settings.borrow().number("net_graph").clamp(0.0, 3.0) as u8;
        live.sync_net_graph(mode, fps);
        live.hud.sync_avatars(demo.client());
        let mut model_offset = Vec3::ZERO;
        if state.playable {
            if let Some(mut predicted) = state.authoritative.clone() {
                for &(sequence, input, msec) in &live.commands {
                    predicted.command(&solids, &vars, input, msec);
                    if sequence > state.last_sound_command {
                        if demo.client().move_vars.footsteps {
                            movement_sound(&mut self.effects, &self.world_trace, &predicted);
                        }
                        state.last_sound_command = sequence;
                    }
                    state.prediction.insert(sequence, predicted.clone());
                }
                camera.origin = predicted.eyes();
                model_offset = self.view_motion.update(seconds, camera, &predicted);
                camera.origin.z += self.view_motion.bob;
            }
        } else if let Some(data) = data {
            apply_spectator_camera(
                camera,
                demo,
                data,
                view_entity,
                &self.world_trace,
                seconds,
                state,
            );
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
                // The engine switches the hands' sequences at once.
                transition: None,
                number: None,
                view_model: true,
                mirror_view: demo.mirrors_view(model, right_hand),
                render: Default::default(),
            });
        Ok(self.update(seconds, camera))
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

    /// The crosshair and the classic CS 1.6 play HUD.
    fn hud(&self, size: [f32; 2]) -> Vec<HudRect> {
        let settings = self.settings.borrow();
        let style = settings.crosshair_style(size[0]);
        if let Some(live) = &self.live {
            let mut rects = if self.live_player.playable && !live.hud.hide_crosshair() {
                let gap = if settings.get("cl_dynamiccrosshair") == "1" {
                    if self.live_player.crosshair_gap > 0.0 {
                        self.live_player.crosshair_gap
                    } else {
                        6.0
                    }
                } else {
                    6.0
                };
                crosshair(size, gap, style)
            } else {
                Vec::new()
            };
            if let Some(player) = &self.demo {
                live.hud.set_hud_scale(settings.hud_scale());
                live.hud
                    .draw(size, player.client(), &mut rects, settings.hud_color());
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
        if let Some(view_model) = &self.view_model {
            self.studio.transient.push(view_model.clone());
        }
        if let Some(live) = &mut self.live {
            live.hud.prune_corpses();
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
                    transition: None,
                    number: None,
                    view_model: false,
                    mirror_view: false,
                    render: Default::default(),
                });
            }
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
        if let Some(live) = &self.live {
            let kind = live.hud.weather();
            if kind != 0 {
                self.effects.weather(camera.origin, kind, time);
            }
        }
        let min_models = self.settings.borrow().get("cl_minmodels") != "0";
        demo.place_entities(
            time,
            &self.world_trace,
            &mut self.effects,
            &mut self.entities,
            &mut self.studio,
            &mut self.sprites,
            min_models,
        );
        if let Some(view) = demo.camera(seconds) {
            *camera = view;
        }
        time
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
        let server_fov = self
            .demo
            .as_ref()
            .and_then(|demo| demo.client().client_data())
            .map(|data| data.f32("fov"))
            .filter(|&fov| fov > 1.0 && fov < 150.0);
        let scoped = self
            .weapons
            .as_ref()
            .is_some_and(crate::weapons::Weapons::scoped);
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
            sound.set_suit_volume(settings.number("suitvolume"));
            sound.set_music_volume(settings.number("mp3volume"));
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

        self.pvs.mark(eye);
        let mut visible = self.entities.visible(seconds, eye, forward);
        visible.retain(|slot| {
            let entity = &self.entities.list[slot.entity];
            let (mins, maxs) = entity.world_aabb();
            self.pvs.box_visible(mins, maxs)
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
        let (studio, attachments) = self.studio.draws(
            seconds,
            &self.world_light,
            &light_styles,
            eye,
            forward,
            &lights,
            |origin| {
                pvs.point_visible(origin) || {
                    let pad = Vec3::splat(32.0);
                    pvs.box_visible(origin - pad, origin + pad)
                }
            },
        );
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
            None => self.live.as_ref().and_then(|live| live.hud.sprite_atlas()),
        };
        let overview_atlas = self
            .live
            .as_ref()
            .and_then(|live| live.hud.overview_atlas());
        let avatar_atlas = self.live.as_ref().and_then(|live| live.hud.avatar_atlas());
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
        renderer.render(&FrameInput {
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
            command: None,
            pending_impulse: 0,
            mouse_captured: false,
            mouse_uses_raw: true,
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
            let (max_players, local_team, local_kd) = match &self.map.demo {
                Some(demo) => {
                    let client = demo.client();
                    let local_id = client.server.as_ref().map(|s| s.player_number + 1);
                    let team = local_id.and_then(|id| live.hud.team_of(id));
                    let kd = local_id.and_then(|id| live.hud.player_kd(id));
                    (client.max_clients(), team, kd)
                }
                None => (0, None, None),
            };
            let hostname = live.hostname();
            let snapshot = PresenceSnapshot::live(
                &LivePresence {
                    server_name: hostname
                        .as_deref()
                        .unwrap_or_else(|| live.hud.server_name()),
                    address: &address,
                    map_name: &live.map_name,
                    team_score: live.hud.team_score(),
                    players: live.hud.player_count(),
                    max_players,
                    local_team,
                    local_kd,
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
        self.keys.clear();
        self.selected = None;
        if let Some(live) = &mut self.map.live {
            live.hud.scoreboard = false;
            live.hud.local_talking = false;
            live.voice.set_transmit(false);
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
        self.keys.held(command)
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
            ("+attack2", button::ATTACK2),
            ("+showscores", button::SCORE),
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
                self.step_time = (self.step_time - seconds).max(0.0);
                if movement_sound(&mut self.map.effects, &self.map.world_trace, player) {
                    self.step_time = 0.3;
                } else if self.step_time == 0.0
                    && (player.on_ground || player.ladder)
                    && player.velocity.length() > STEP_SPEED
                {
                    self.step_time = self.map.effects.footstep(
                        &self.map.world_trace,
                        player.feet(),
                        player.ladder,
                        player.water_level,
                        player.ducked,
                        None,
                    );
                }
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

    pub fn take_command(&mut self) -> Option<Effect> {
        self.command.take()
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
            let was_voice = self
                .keys
                .release(&key)
                .iter()
                .any(|action| action == "+voicerecord");
            let scores = self.held("+showscores");
            if let Some(live) = &mut self.map.live {
                live.hud.scoreboard = scores;
                if was_voice {
                    live.voice.set_transmit(false);
                    live.hud.local_talking = false;
                }
            }
            return;
        }
        if repeat {
            return;
        }
        let Some((chord, action)) = self.keys.press(&key, self.map.settings.borrow().binds())
        else {
            return;
        };
        match action.as_str() {
            "+forward" | "+back" | "+moveleft" | "+moveright" | "+jump" | "+duck" | "+walk"
            | "+attack" | "+attack2" | "+reload" | "+use" | "+showscores" | "+mlook" | "+left"
            | "+right" | "+lookup" | "+lookdown" | "+voicerecord" => {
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
                    return;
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
                self.keys.hold(&key, chord, action);
            }
            "force_centerview" => self.camera.pitch = 0.0,
            "messagemode" => {
                if let Some(live) = &mut self.map.live {
                    live.hud.chat = Some(String::new());
                    live.hud.chat_team = false;
                    live.hud.scoreboard = false;
                    live.hud.local_talking = false;
                    live.voice.set_transmit(false);
                    self.keys.clear();
                }
            }
            "noclip" if self.map.live.is_none() => self.toggle_noclip(),
            action @ ("slot1" | "slot2" | "slot3" | "slot4" | "slot5" | "slot6") => {
                let slot = action.as_bytes()[4] - b'1';
                let digit = slot + 1;
                if let Some(live) = &mut self.map.live {
                    // Spectator options: keys 1–6 map to OBS modes (locked…map chase).
                    if live.hud.spec_menu_open
                        && !live.hud.status.playable
                        && live.hud.status.spectator_mode != 0
                        && digit >= 1
                        && digit <= 6
                    {
                        let _ = live.command(&format!("specmode {digit}"));
                        live.hud.spec_menu_open = false;
                    } else if live.hud.menu_accepts(digit) {
                        if let Err(error) = live.menuselect(digit) {
                            self.map
                                .settings
                                .borrow_mut()
                                .print(&format!("Menu: {error}"));
                        }
                    } else if let Err(error) =
                        live.select_slot(slot, self.map.demo.as_ref().expect("LAN scene source"))
                    {
                        self.map
                            .settings
                            .borrow_mut()
                            .print(&format!("Weapon selection: {error}"));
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
                    if let Err(error) =
                        live.cycle_weapon(self.map.demo.as_ref().expect("LAN scene source"), next)
                    {
                        self.map
                            .settings
                            .borrow_mut()
                            .print(&format!("Weapon cycle: {error}"));
                    }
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
            "messagemode2" => {
                if let Some(live) = &mut self.map.live {
                    live.hud.chat = Some(String::new());
                    live.hud.chat_team = true;
                    live.hud.scoreboard = false;
                    live.hud.local_talking = false;
                    live.voice.set_transmit(false);
                    self.keys.clear();
                }
            }
            "toggleconsole" | "togglemenu" => {}
            // Stock binds for client commands that are not implemented yet:
            // they must not be forwarded to the server.
            "+commandmenu" | "+moveup" | "+movedown" | "+strafe" | "+klook" | "snapshot"
            | "quit" | "quit prompt" | "sizeup" | "sizedown" | "showbriefing" | "slot7"
            | "slot8" | "slot9" | "slot10" => {}
            command if command.starts_with("impulse ") => {
                if let Ok(value) = command["impulse ".len()..].trim().parse::<u8>() {
                    self.pending_impulse = value;
                }
            }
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
                    let command = live.hud.chat.take().as_deref().and_then(|text| {
                        if team {
                            say_team_command(text)
                        } else {
                            say_command(text)
                        }
                    });
                    if let Some(command) = command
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
            WindowEvent::Focused(false) => {
                self.keys.clear();
                if let Some(live) = &mut self.map.live {
                    live.hud.scoreboard = false;
                    live.hud.local_talking = false;
                    live.voice.set_transmit(false);
                }
                self.set_mouse_captured(false);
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
                if self.spec_menu_active() {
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
                                SpecAction::PrevPlayer => {
                                    let _ = live.command("spec_prev");
                                }
                                SpecAction::NextPlayer => {
                                    let _ = live.command("spec_next");
                                }
                                SpecAction::SelectPlayer(name) => {
                                    let safe = name.replace('"', "");
                                    let _ = live.command(&format!("spec_player \"{safe}\""));
                                }
                                SpecAction::SelectMode(mode) => {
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
                self.camera.turn(
                    self.axis("+lookdown", "+lookup") * 150.0 * seconds.min(0.1),
                    self.axis("+left", "+right") * 210.0 * seconds.min(0.1),
                );

                if self.map.live.is_some() {
                    let time = (now - self.map_start).as_secs_f32();
                    let input = self.movement_input();
                    let buttons = self.live_buttons();
                    let impulse = std::mem::take(&mut self.pending_impulse);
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
