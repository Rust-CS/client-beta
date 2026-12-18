//! The player's own guns, predicted for `cl_lw 1`.
//!
//! With client weapons on, the server neither animates the hands nor sends
//! the player their own shots, and only then does it compensate their lag.
//! This runs the game's weapon rules over the usercmds the server has not
//! acknowledged yet, starting from the weapon data it did acknowledge.
//! Damage stays the server's: what is predicted here is what is seen and
//! heard.

use std::collections::BTreeMap;

use glam::Vec3;
use protocol::state::Fields;

const ATTACK: u16 = 1;
const ATTACK2: u16 = 1 << 11;
const RELOAD: u16 = 1 << 13;

/// `iuser3` of the client data.
const CAN_SHOOT: i32 = 1;
const FREEZE: i32 = 1 << 1;
const IN_BOMB_ZONE: i32 = 1 << 2;
const HOLDING_SHIELD: i32 = 1 << 3;

/// `m_iWeaponState`.
const USP_SILENCED: i32 = 1;
const GLOCK_BURST: i32 = 1 << 1;
const M4A1_SILENCED: i32 = 1 << 2;
const ELITE_LEFT: i32 = 1 << 3;
const FAMAS_BURST: i32 = 1 << 4;
const SHIELD_DRAWN: i32 = 1 << 5;

const DEFAULT_FOV: i32 = 90;
/// Effects of one kind closer than this are one: less than any weapon's
/// time between two shots.
const SAME_EFFECT: f32 = 0.04;
const WEAPONS: usize = 32;

/// The usercmd and the player as it moved by it.
#[derive(Debug, Clone, Copy)]
pub struct Cmd {
    /// The sequence of its packet, which seeds its random numbers.
    pub sequence: u32,
    pub msec: u8,
    pub buttons: u16,
    pub on_ground: bool,
    pub ducked: bool,
    pub speed: f32,
}

/// What a command made the gun do.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// The hands play this sequence.
    Animate(u8),
    /// A shot: the event script and the arguments the server would send.
    Shot {
        script: &'static str,
        floats: [f32; 2],
        ints: [i32; 2],
        bools: [bool; 2],
    },
}

/// What the server says of the weapons as of an acknowledged command.
pub struct Server<'a> {
    pub client: &'a Fields,
    pub weapons: &'a [Fields],
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Gun {
    clip: i32,
    next_primary: f32,
    next_secondary: f32,
    idle: f32,
    in_reload: bool,
    special_reload: i32,
    shots_fired: i32,
    state: i32,
    start_throw: f32,
    release_throw: f32,
    // Only the client keeps these.
    accuracy: f32,
    last_fire: Option<f32>,
    /// Which way the recoil drifts sideways.
    drift_left: bool,
    delay_fire: bool,
    decrease_at: f32,
    last_cycle: Option<(f32, f32)>,
    swings: u32,
    burst_left: u32,
    burst_at: f32,
    burst_spread: f32,
    arming: Option<f32>,
    placing: bool,
    /// What the server last said of the magazine, to see a reload end.
    server_clip: i32,
    server_reload: bool,
}

/// The weapons of the player between two commands.
#[derive(Debug, Clone, Default)]
pub struct Guns {
    /// Seconds of commands run, the clock of the client-only timers.
    time: f32,
    active: usize,
    next_attack: f32,
    fov: i32,
    resume_zoom: Option<i32>,
    reserve: i32,
    flags: i32,
    guns: [Gun; WEAPONS],
    /// Magazine sizes the server has shown, 0 where it has not: a plugin
    /// may make them other than the game's.
    clip_max: [i32; WEAPONS],
    /// The view kick, as of the last command.
    pub punch: Vec3,
}

/// A spread of `base + times * accuracy`.
type Line = [f32; 2];
/// `KickBack`: up, sideways, their growth, their limits, how rarely it turns.
type Kick = ([f32; 6], i32);

/// An automatic weapon.
struct Auto {
    cycle: f32,
    /// Power of the shot count, divisor, base and most.
    accuracy: (i32, f32, f32, f32),
    /// In the air, running and standing.
    spread: [Line; 3],
    running: f32,
    /// Running, in the air, ducking and standing.
    kick: [Kick; 4],
    /// Which of the first two kicks wins when both apply.
    air_first: bool,
}

struct Pistol {
    cycle: f32,
    /// Seconds to recover in, how fast, the worst and the best.
    accuracy: (f32, f32, f32, f32),
    /// Times what accuracy lacks: in the air, moving, ducking, standing.
    spread: [f32; 4],
}

enum Kind {
    Auto(Auto),
    Pistol(Pistol),
    /// Scout and AWP.
    Bolt,
    /// G3SG1 and SG550.
    Marksman,
    Shotgun {
        cycle: f32,
        insert: f32,
        kick: [[i32; 2]; 2],
    },
    Knife,
    Grenade,
    Bomb,
}

struct Spec {
    clip: i32,
    reload: f32,
    script: &'static str,
    /// Idle, reload and draw sequences of the hands.
    idle: u8,
    reload_anim: u8,
    draw: u8,
    kind: Kind,
}

const fn kick(values: [f32; 6], turn: i32) -> Kick {
    (values, turn)
}

#[rustfmt::skip]
fn spec(id: usize) -> Option<Spec> {
    let auto = |cycle, accuracy, spread, running, air_first, kick| {
        Kind::Auto(Auto { cycle, accuracy, spread, running, kick, air_first })
    };
    let pistol = |cycle, accuracy, spread| Kind::Pistol(Pistol { cycle, accuracy, spread });
    let spec = |clip, reload, script, [idle, reload_anim, draw]: [u8; 3], kind| {
        Spec { clip, reload, script, idle, reload_anim, draw, kind }
    };
    const LONG: [u8; 3] = [0, 1, 2];
    Some(match id {
        1 => spec(13, 2.7, "events/p228.sc", [0, 5, 6], pistol(0.15, (0.325, 0.3, 0.6, 0.9), [1.5, 0.255, 0.075, 0.15])),
        3 => spec(10, 2.0, "events/scout.sc", [0, 3, 4], Kind::Bolt),
        4 | 9 | 25 => spec(0, 0.0, "", [0, 0, 3], Kind::Grenade),
        5 => spec(7, 0.0, "events/xm1014.sc", [0, 3, 6], Kind::Shotgun { cycle: 0.25, insert: 0.3, kick: [[3, 5], [7, 10]] }),
        6 => spec(0, 0.0, "", [0, 0, 1], Kind::Bomb),
        7 => spec(30, 3.15, "events/mac10.sc", LONG, auto(0.07, (3, 200.0, 0.6, 1.65), [[0.0, 0.375], [0.0, 0.03], [0.0, 0.03]], f32::INFINITY, true, [
            kick([0.9, 0.45, 0.25, 0.035, 3.5, 2.75], 7), kick([1.3, 0.55, 0.4, 0.05, 4.75, 3.75], 5),
            kick([0.75, 0.4, 0.175, 0.03, 2.75, 2.5], 10), kick([0.775, 0.425, 0.2, 0.03, 3.0, 2.75], 9)])),
        8 => spec(30, 3.3, "events/aug.sc", LONG, auto(0.0825, (3, 215.0, 0.3, 1.0), [[0.035, 0.4], [0.035, 0.07], [0.0, 0.02]], 140.0, false, [
            kick([1.0, 0.45, 0.275, 0.05, 4.0, 2.5], 7), kick([1.25, 0.45, 0.22, 0.18, 5.5, 4.0], 5),
            kick([0.575, 0.325, 0.2, 0.011, 3.25, 2.0], 8), kick([0.625, 0.375, 0.25, 0.0125, 3.5, 2.25], 8)])),
        10 => spec(30, 4.5, "", [0, 14, 15], pistol(0.122, (0.325, 0.275, 0.55, 0.88), [1.3, 0.175, 0.08, 0.1])),
        11 => spec(20, 2.7, "events/fiveseven.sc", [0, 4, 5], pistol(0.15, (0.275, 0.25, 0.725, 0.92), [1.5, 0.255, 0.075, 0.15])),
        12 => spec(25, 3.5, "events/ump45.sc", LONG, auto(0.1, (2, 210.0, 0.5, 1.0), [[0.0, 0.24], [0.0, 0.04], [0.0, 0.04]], f32::INFINITY, true, [
            kick([0.55, 0.3, 0.225, 0.03, 3.5, 2.5], 10), kick([0.125, 0.65, 0.55, 0.0475, 5.5, 4.0], 10),
            kick([0.25, 0.175, 0.125, 0.02, 2.25, 1.25], 10), kick([0.275, 0.2, 0.15, 0.0225, 2.5, 1.5], 10)])),
        13 => spec(30, 3.35, "events/sg550.sc", [0, 3, 4], Kind::Marksman),
        14 => spec(35, 2.45, "events/galil.sc", LONG, auto(0.0875, (3, 200.0, 0.35, 1.25), [[0.04, 0.3], [0.04, 0.07], [0.0, 0.0375]], 140.0, false, [
            kick([1.0, 0.45, 0.28, 0.045, 3.75, 3.0], 7), kick([1.2, 0.5, 0.23, 0.15, 5.5, 3.5], 6),
            kick([0.6, 0.3, 0.2, 0.0125, 3.25, 2.0], 7), kick([0.65, 0.35, 0.25, 0.015, 3.5, 2.25], 7)])),
        15 => spec(25, 3.3, "events/famas.sc", LONG, auto(0.0825, (3, 215.0, 0.3, 1.0), [[0.03, 0.3], [0.03, 0.07], [0.0, 0.02]], 140.0, false, [
            kick([1.0, 0.45, 0.275, 0.05, 4.0, 2.5], 7), kick([1.25, 0.45, 0.22, 0.18, 5.5, 4.0], 5),
            kick([0.575, 0.325, 0.2, 0.011, 3.25, 2.0], 8), kick([0.625, 0.375, 0.25, 0.0125, 3.5, 2.25], 8)])),
        16 => spec(12, 2.7, "events/usp.sc", [0, 5, 6], pistol(0.15, (0.3, 0.275, 0.6, 0.92), [1.2, 0.225, 0.08, 0.1])),
        17 => spec(20, 2.2, "events/glock18.sc", [0, 7, 8], pistol(0.15, (0.325, 0.275, 0.6, 0.9), [1.0, 0.165, 0.075, 0.1])),
        18 => spec(10, 2.5, "events/awp.sc", [0, 4, 5], Kind::Bolt),
        19 => spec(30, 2.63, "events/mp5n.sc", LONG, auto(0.075, (2, 220.1, 0.45, 0.75), [[0.0, 0.2], [0.0, 0.04], [0.0, 0.04]], f32::INFINITY, true, [
            kick([0.5, 0.275, 0.2, 0.03, 3.0, 2.0], 10), kick([0.9, 0.475, 0.35, 0.0425, 5.0, 3.0], 6),
            kick([0.225, 0.15, 0.1, 0.015, 2.0, 1.0], 10), kick([0.25, 0.175, 0.125, 0.02, 2.25, 1.25], 10)])),
        20 => spec(100, 4.7, "events/m249.sc", [0, 3, 4], auto(0.1, (3, 175.0, 0.4, 0.9), [[0.045, 0.5], [0.045, 0.095], [0.0, 0.03]], 140.0, true, [
            kick([1.1, 0.5, 0.3, 0.06, 4.0, 3.0], 8), kick([1.8, 0.65, 0.45, 0.125, 5.0, 3.5], 8),
            kick([0.75, 0.325, 0.25, 0.025, 3.5, 2.5], 9), kick([0.8, 0.35, 0.3, 0.03, 3.75, 3.0], 9)])),
        21 => spec(8, 0.0, "events/m3.sc", [0, 3, 6], Kind::Shotgun { cycle: 0.875, insert: 0.45, kick: [[4, 6], [8, 11]] }),
        22 => spec(30, 3.05, "events/m4a1.sc", [0, 4, 5], auto(0.0875, (3, 220.0, 0.3, 1.0), [[0.035, 0.4], [0.035, 0.07], [0.0, 0.02]], 140.0, false, [
            kick([1.0, 0.45, 0.28, 0.045, 3.75, 3.0], 7), kick([1.2, 0.5, 0.23, 0.15, 5.5, 3.5], 6),
            kick([0.6, 0.3, 0.2, 0.0125, 3.25, 2.0], 7), kick([0.65, 0.35, 0.25, 0.015, 3.5, 2.25], 7)])),
        23 => spec(30, 2.12, "events/tmp.sc", LONG, auto(0.07, (3, 200.0, 0.55, 1.4), [[0.0, 0.25], [0.0, 0.03], [0.0, 0.03]], f32::INFINITY, true, [
            kick([0.8, 0.4, 0.2, 0.03, 3.0, 2.5], 7), kick([1.1, 0.5, 0.35, 0.045, 4.5, 3.5], 6),
            kick([0.7, 0.35, 0.125, 0.025, 2.5, 2.0], 10), kick([0.725, 0.375, 0.15, 0.025, 2.75, 2.25], 9)])),
        24 => spec(20, 3.5, "events/g3sg1.sc", [0, 3, 4], Kind::Marksman),
        26 => spec(7, 2.2, "events/deagle.sc", [0, 4, 5], pistol(0.225, (0.4, 0.35, 0.55, 0.9), [1.5, 0.25, 0.115, 0.13])),
        27 => spec(30, 3.0, "events/sg552.sc", LONG, auto(0.0825, (3, 220.0, 0.3, 1.0), [[0.035, 0.45], [0.035, 0.075], [0.0, 0.02]], 140.0, false, [
            kick([1.0, 0.45, 0.28, 0.04, 4.25, 2.5], 7), kick([1.25, 0.45, 0.22, 0.18, 6.0, 4.0], 5),
            kick([0.6, 0.35, 0.2, 0.0125, 3.7, 2.0], 10), kick([0.625, 0.375, 0.25, 0.0125, 4.0, 2.25], 9)])),
        28 => spec(30, 2.45, "events/ak47.sc", LONG, auto(0.0955, (3, 200.0, 0.35, 1.25), [[0.04, 0.4], [0.04, 0.07], [0.0, 0.0275]], 140.0, false, [
            kick([1.5, 0.45, 0.225, 0.05, 6.5, 2.5], 7), kick([2.0, 1.0, 0.5, 0.35, 9.0, 6.0], 5),
            kick([0.9, 0.35, 0.15, 0.025, 5.5, 1.5], 9), kick([1.0, 0.375, 0.175, 0.0375, 5.75, 1.75], 8)])),
        29 => spec(0, 0.0, "", [0, 0, 3], Kind::Knife),
        30 => spec(50, 3.4, "events/p90.sc", LONG, auto(0.066, (2, 175.0, 0.45, 1.0), [[0.0, 0.3], [0.0, 0.115], [0.0, 0.045]], 170.0, true, [
            kick([0.45, 0.3, 0.2, 0.0275, 4.0, 2.25], 7), kick([0.9, 0.45, 0.35, 0.04, 5.25, 3.5], 4),
            kick([0.275, 0.2, 0.125, 0.02, 3.0, 1.0], 9), kick([0.3, 0.225, 0.125, 0.02, 3.25, 1.25], 8)])),
        _ => return None,
    })
}

/// How accurate a weapon is once its burst has been forgotten.
fn base_accuracy(id: usize) -> f32 {
    match id {
        1 | 17 | 26 => 0.9,
        10 => 0.88,
        11 | 16 => 0.92,
        13 => 0.9,
        8 | 14 | 15 | 20 | 22 | 23 | 24 | 27 | 28 | 30 => 0.2,
        7 => 0.15,
        _ => 0.0,
    }
}

impl Guns {
    /// Takes over what the server says, keeping what only the client knows.
    /// Returns the draw animation when another weapon came to hand.
    pub fn correct(&mut self, server: &Server) -> Option<Effect> {
        let data = server.client;
        let active = usize::try_from(data.i32("m_iId")).unwrap_or(0) % WEAPONS;
        let changed = active != self.active;
        self.flags = data.i32("iuser3");
        self.next_attack = data.f32("m_flNextAttack");
        self.reserve = data.vec3("vuser4")[1] as i32;
        self.punch = Vec3::from_array(data.vec3("punchangle"));
        let fov = data.f32("fov") as i32;
        self.fov = if fov == 0 { DEFAULT_FOV } else { fov };
        for (id, fields) in server.weapons.iter().enumerate().take(WEAPONS) {
            if fields.i32("m_iId") as usize != id || id == 0 {
                continue;
            }
            let gun = &mut self.guns[id];
            gun.clip = fields.i32("m_iClip");
            let reloading = fields.i32("m_fInReload") != 0 || fields.i32("m_fInSpecialReload") != 0;
            gun.next_primary = fields.f32("m_flNextPrimaryAttack");
            gun.next_secondary = fields.f32("m_flNextSecondaryAttack");
            gun.idle = fields.f32("m_flTimeWeaponIdle");
            gun.in_reload = fields.i32("m_fInReload") != 0;
            gun.special_reload = fields.i32("m_fInSpecialReload");
            gun.shots_fired = fields.i32("m_fInZoom");
            gun.state = fields.i32("m_iWeaponState");
            if id == active
                && let Some(spec) = spec(id)
                && spec.clip > 0
            {
                let size = if self.clip_max[id] > 0 {
                    self.clip_max[id]
                } else {
                    spec.clip
                };
                let shells = matches!(spec.kind, Kind::Shotgun { .. });
                // More than the size while shells go in, or where a reload
                // ended: a full one, unless the reserve ran out first.
                let ended = gun.server_reload && !reloading && gun.clip != gun.server_clip;
                if (shells && reloading && gun.clip > size) || (ended && gun.clip > size) {
                    self.clip_max[id] = gun.clip;
                } else if ended && !shells && self.reserve > 0 {
                    self.clip_max[id] = gun.clip;
                }
            }
            gun.server_clip = gun.clip;
            gun.server_reload = reloading;
        }
        if !changed {
            return None;
        }
        self.active = active;
        self.resume_zoom = None;
        let gun = &mut self.guns[active];
        *gun = Gun {
            accuracy: base_accuracy(active),
            last_fire: None,
            last_cycle: None,
            delay_fire: false,
            burst_left: 0,
            arming: None,
            release_throw: -1.0,
            start_throw: 0.0,
            ..*gun
        };
        spec(active).map(|spec| Effect::Animate(self.draw_anim(&spec)))
    }

    fn shield(&self) -> bool {
        self.flags & HOLDING_SHIELD != 0
    }

    /// Whether the magazine in hand takes no more: exactly the size the
    /// server has shown, or, until it has, at least the game's. What the
    /// server does with more than that, it says itself.
    fn full(&self, spec: &Spec) -> bool {
        let clip = self.guns[self.active].clip;
        match self.clip_max[self.active] {
            0 => clip >= spec.clip,
            size => clip == size,
        }
    }

    fn size(&self, spec: &Spec) -> i32 {
        match self.clip_max[self.active] {
            0 => spec.clip,
            size => size,
        }
    }

    fn reload_anim(&self, spec: &Spec) -> u8 {
        let state = self.guns[self.active].state;
        match self.active {
            _ if self.shield() && matches!(spec.kind, Kind::Pistol(_)) => 4,
            16 if state & USP_SILENCED == 0 => 13,
            22 if state & M4A1_SILENCED == 0 => 11,
            17 if self.time.to_bits() & 1 == 0 => 12,
            _ => spec.reload_anim,
        }
    }

    fn draw_anim(&self, spec: &Spec) -> u8 {
        let state = self.guns[self.active].state;
        match self.active {
            _ if self.shield() && matches!(spec.kind, Kind::Pistol(_)) => 5,
            16 if state & USP_SILENCED == 0 => 14,
            22 if state & M4A1_SILENCED == 0 => 12,
            _ => spec.draw,
        }
    }

    /// Runs one command: what `PostThink` does with the weapon in hand.
    /// `touches` tells whether something is within a knife's reach.
    pub fn run(&mut self, cmd: &Cmd, touches: &dyn Fn(f32) -> bool, out: &mut Vec<Effect>) {
        let seconds = f32::from(cmd.msec) / 1000.0;
        self.time += seconds;
        // `PM_DropPunchAngle`, which the movement before it does.
        let length = self.punch.length();
        if length > 0.0 {
            let left = (length - (10.0 + length * 0.5) * seconds).max(0.0);
            self.punch *= left / length;
        }
        if let Some(spec) = spec(self.active)
            && self.next_attack <= 0.0
        {
            self.frame(&spec, cmd, touches, out);
        }
        let gun = &mut self.guns[self.active];
        gun.next_primary = (gun.next_primary - seconds).max(-1.0);
        gun.next_secondary = (gun.next_secondary - seconds).max(-0.001);
        gun.idle = (gun.idle - seconds).max(-0.001);
        self.next_attack = (self.next_attack - seconds).max(-0.001);
    }

    fn frame(
        &mut self,
        spec: &Spec,
        cmd: &Cmd,
        touches: &dyn Fn(f32) -> bool,
        out: &mut Vec<Effect>,
    ) {
        let id = self.active;
        self.fire_burst(spec, cmd, out);
        if self.guns[id].next_primary <= 0.0
            && let Some(fov) = self.resume_zoom.take()
        {
            self.fov = fov;
        }
        if cmd.buttons & ATTACK == 0 {
            self.guns[id].last_cycle = None;
        }
        let size = self.size(spec);
        let gun = &mut self.guns[id];
        if gun.in_reload {
            // Below nothing for a magazine over its size: it comes down
            // to it, and the rest goes back to the reserve.
            let taken = (size - gun.clip).min(self.reserve);
            gun.clip += taken;
            self.reserve -= taken;
            gun.in_reload = false;
        }
        let secondary =
            self.shield() || matches!(id, 3 | 8 | 13 | 15 | 16 | 17 | 18 | 22 | 24 | 27 | 29);
        let can_shoot = self.flags & CAN_SHOOT != 0 && self.flags & FREEZE == 0;
        let gun = self.guns[id];
        if secondary && cmd.buttons & ATTACK2 != 0 && gun.next_secondary <= 0.0 {
            self.secondary(cmd, touches, out);
        } else if cmd.buttons & ATTACK != 0 && gun.next_primary <= 0.0 {
            if can_shoot {
                self.primary(spec, cmd, touches, out);
            }
        } else if cmd.buttons & RELOAD != 0
            && spec.clip > 0
            && !gun.in_reload
            && gun.next_primary < 0.0
        {
            if gun.burst_left == 0 && gun.state & SHIELD_DRAWN == 0 {
                self.reload(spec, out);
            }
        } else if cmd.buttons & (ATTACK | ATTACK2) == 0 {
            self.released(spec, out);
        }
    }

    /// Nothing is pressed: the burst is forgotten and the weapon reloads or
    /// idles.
    fn released(&mut self, spec: &Spec, out: &mut Vec<Effect>) {
        let (id, time) = (self.active, self.time);
        let gun = &mut self.guns[id];
        if gun.delay_fire {
            gun.delay_fire = false;
            gun.shots_fired = gun.shots_fired.min(15);
            gun.decrease_at = time + 0.4;
        }
        if matches!(spec.kind, Kind::Pistol(_)) {
            gun.shots_fired = 0;
        } else if gun.shots_fired > 0 && gun.decrease_at < time {
            gun.decrease_at = time + 0.0225;
            gun.shots_fired -= 1;
            if gun.shots_fired == 0 {
                gun.accuracy = base_accuracy(id);
            }
        }
        if gun.state & SHIELD_DRAWN == 0
            && spec.clip > 0
            && gun.clip == 0
            && gun.next_primary < 0.0
            && gun.burst_left == 0
        {
            self.reload(spec, out);
            return;
        }
        self.idle(spec, out);
    }

    fn idle(&mut self, spec: &Spec, out: &mut Vec<Effect>) {
        let (id, time, reserve, shield) = (self.active, self.time, self.reserve, self.shield());
        let gun = &mut self.guns[id];
        match spec.kind {
            Kind::Grenade => {
                if gun.release_throw == 0.0 && gun.start_throw != 0.0 {
                    gun.release_throw = time;
                }
                if gun.idle > 0.0 {
                    return;
                }
                if gun.start_throw != 0.0 {
                    out.push(Effect::Animate(2));
                    gun.start_throw = 0.0;
                    gun.next_primary = 0.5;
                    gun.idle = 0.75;
                    self.reserve -= 1;
                } else if gun.release_throw > 0.0 {
                    gun.release_throw = -1.0;
                    gun.idle = 10.0;
                    if reserve > 0 {
                        out.push(Effect::Animate(spec.draw));
                    }
                } else if reserve > 0 {
                    gun.idle = 10.0;
                    out.push(Effect::Animate(spec.idle));
                }
            }
            Kind::Bomb => {
                if gun.arming.take().is_some() {
                    gun.next_primary = 1.0;
                    out.push(Effect::Animate(if gun.placing {
                        spec.draw
                    } else {
                        spec.idle
                    }));
                }
            }
            Kind::Shotgun { .. } => {
                if gun.idle >= 0.0 {
                    return;
                }
                let size = match self.clip_max[id] {
                    0 => spec.clip,
                    size => size,
                };
                let more = gun.clip < size && reserve > 0;
                if gun.special_reload == 0 && gun.clip == 0 && reserve > 0 {
                    self.reload(spec, out);
                } else if gun.special_reload != 0 {
                    if more {
                        self.reload(spec, out);
                    } else {
                        gun.special_reload = 0;
                        gun.idle = 1.5;
                        out.push(Effect::Animate(4));
                    }
                } else {
                    gun.idle = 20.0;
                    out.push(Effect::Animate(spec.idle));
                }
            }
            _ => {
                if gun.idle > 0.0 {
                    return;
                }
                if shield {
                    gun.idle = 20.0;
                    if gun.state & SHIELD_DRAWN != 0 {
                        out.push(Effect::Animate(if id == 29 { 4 } else { 6 }));
                    }
                    return;
                }
                if matches!(spec.kind, Kind::Pistol(_) | Kind::Bolt | Kind::Marksman)
                    && gun.clip == 0
                {
                    return;
                }
                let (anim, again) = match id {
                    // The Glock picks one of three.
                    17 => match time.to_bits() % 10 {
                        0..3 => (2, 3.0625),
                        3..6 => (0, 3.75),
                        _ => (1, 2.5),
                    },
                    10 => (u8::from(gun.clip == 1), 60.0),
                    16 if gun.state & USP_SILENCED == 0 => (8, 60.0),
                    22 if gun.state & M4A1_SILENCED == 0 => (7, 20.0),
                    11 | 26 | 1 => (spec.idle, 3.0625),
                    16 | 3 | 13 | 18 | 24 => (spec.idle, 60.0),
                    _ => (spec.idle, 20.0),
                };
                gun.idle = again;
                out.push(Effect::Animate(anim));
            }
        }
    }

    fn reload(&mut self, spec: &Spec, out: &mut Vec<Effect>) {
        let (id, reserve, full) = (self.active, self.reserve, self.full(spec));
        let anim = self.reload_anim(spec);
        let gun = &mut self.guns[id];
        if let Kind::Shotgun { insert, .. } = spec.kind {
            if reserve <= 0 || full || gun.next_primary > 0.0 {
                return;
            }
            match gun.special_reload {
                0 => {
                    out.push(Effect::Animate(5));
                    gun.special_reload = 1;
                    gun.next_secondary = 0.55;
                    gun.idle = 0.55;
                    self.next_attack = 0.55;
                    gun.next_primary = 0.55;
                }
                1 if gun.idle <= 0.0 => {
                    gun.special_reload = 2;
                    gun.idle = insert;
                    out.push(Effect::Animate(spec.reload_anim));
                }
                2 if gun.idle <= 0.0 => {
                    gun.clip += 1;
                    self.reserve -= 1;
                    gun.special_reload = 1;
                }
                _ => {}
            }
            return;
        }
        if reserve <= 0 || full {
            return;
        }
        out.push(Effect::Animate(anim));
        gun.in_reload = true;
        gun.idle = spec.reload + 0.5;
        gun.accuracy = base_accuracy(id);
        gun.shots_fired = 0;
        gun.delay_fire = false;
        self.next_attack = spec.reload;
        self.resume_zoom = None;
        self.fov = DEFAULT_FOV;
    }

    fn secondary(&mut self, cmd: &Cmd, touches: &dyn Fn(f32) -> bool, out: &mut Vec<Effect>) {
        let (id, shield) = (self.active, self.shield());
        let gun = &mut self.guns[id];
        if shield && matches!(id, 1 | 10 | 11 | 16 | 17 | 26 | 29) {
            let [up, down] = if id == 29 { [5, 6] } else { [7, 8] };
            out.push(Effect::Animate(if gun.state & SHIELD_DRAWN != 0 {
                down
            } else {
                up
            }));
            gun.state ^= SHIELD_DRAWN;
            gun.next_primary = 0.4;
            gun.next_secondary = 0.4;
            gun.idle = 0.6;
            return;
        }
        match id {
            16 | 22 => {
                let (bit, attach, detach, seconds) = if id == 16 {
                    (USP_SILENCED, 7, 15, 3.0)
                } else {
                    (M4A1_SILENCED, 6, 13, 2.0)
                };
                out.push(Effect::Animate(if gun.state & bit != 0 {
                    detach
                } else {
                    attach
                }));
                gun.state ^= bit;
                gun.idle = seconds;
                gun.next_primary = seconds;
                gun.next_secondary = seconds;
            }
            15 | 17 => {
                gun.state ^= if id == 15 { FAMAS_BURST } else { GLOCK_BURST };
                gun.next_secondary = 0.3;
            }
            8 | 27 => {
                self.fov = if self.fov == DEFAULT_FOV {
                    55
                } else {
                    DEFAULT_FOV
                };
                gun.next_secondary = 0.3;
            }
            3 | 13 | 18 | 24 => {
                let near = if id == 18 { 10 } else { 15 };
                self.fov = match self.fov {
                    DEFAULT_FOV => 40,
                    40 => near,
                    _ => DEFAULT_FOV,
                };
                gun.next_secondary = 0.3;
            }
            29 => {
                let hit = touches(32.0);
                out.push(Effect::Animate(if hit { 4 } else { 5 }));
                let wait = if hit { 1.1 } else { 1.0 };
                gun.next_primary = wait;
                gun.next_secondary = wait;
                gun.idle = 2.0;
                let _ = cmd;
            }
            _ => {}
        }
    }

    /// `GetNextAttackDelay`: the cycle, less what the last shot came late.
    fn delay(&mut self, cycle: f32) -> f32 {
        let time = self.time;
        let gun = &mut self.guns[self.active];
        let late = gun.last_cycle.map_or(0.0, |(at, wait)| {
            let since = time - at;
            if since > 0.0 { since - wait } else { 0.0 }
        });
        let next = cycle - late;
        gun.last_cycle = Some((time, next));
        next
    }

    fn primary(
        &mut self,
        spec: &Spec,
        cmd: &Cmd,
        touches: &dyn Fn(f32) -> bool,
        out: &mut Vec<Effect>,
    ) {
        let (id, time, reserve, shield) = (self.active, self.time, self.reserve, self.shield());
        let gun = &mut self.guns[id];
        match spec.kind {
            Kind::Knife => {
                if gun.state & SHIELD_DRAWN != 0 {
                    return;
                }
                let hit = touches(48.0);
                if shield {
                    out.push(Effect::Animate(2));
                    gun.next_primary = 1.0;
                    gun.next_secondary = 1.2;
                } else {
                    out.push(Effect::Animate(6 + (gun.swings % 2) as u8));
                    gun.swings += 1;
                    gun.next_primary = if hit { 0.4 } else { 0.35 };
                    gun.next_secondary = 0.5;
                }
                gun.idle = 2.0;
                return;
            }
            Kind::Grenade => {
                if gun.state & SHIELD_DRAWN == 0 && gun.start_throw == 0.0 && reserve > 0 {
                    gun.release_throw = 0.0;
                    gun.start_throw = time;
                    gun.idle = 0.5;
                    out.push(Effect::Animate(1));
                }
                return;
            }
            Kind::Bomb => {
                if reserve <= 0 {
                    return;
                }
                let can = cmd.on_ground && self.flags & IN_BOMB_ZONE != 0;
                match gun.arming {
                    None if can => {
                        gun.arming = Some(time + 3.0);
                        gun.placing = false;
                        out.push(Effect::Animate(3));
                        gun.next_primary = 0.3;
                    }
                    None => gun.next_primary = 1.0,
                    Some(at) if can => {
                        if at <= time {
                            gun.arming = None;
                        } else if at - 0.75 <= time && !gun.placing {
                            gun.placing = true;
                            out.push(Effect::Animate(2));
                        }
                        gun.next_primary = 0.3;
                    }
                    Some(_) => {
                        gun.arming = None;
                        gun.next_primary = 1.5;
                        out.push(Effect::Animate(if gun.placing { spec.draw } else { 0 }));
                    }
                }
                return;
            }
            Kind::Shotgun { cycle, kick, .. } => {
                if gun.clip <= 0 {
                    self.reload(spec, out);
                    let gun = &mut self.guns[id];
                    if gun.clip == 0 {
                        gun.next_primary = 1.0;
                    }
                    return;
                }
                gun.clip -= 1;
                let [low, high] = kick[usize::from(!cmd.on_ground)];
                self.punch.x -= shared_long(cmd.sequence.wrapping_add(1), low, high) as f32;
                gun.idle = if gun.clip != 0 {
                    if id == 21 { 2.5 } else { 2.25 }
                } else {
                    cycle
                };
                gun.special_reload = 0;
                gun.next_primary = cycle;
                gun.next_secondary = cycle;
                out.push(Effect::Shot {
                    script: spec.script,
                    floats: [0.0; 2],
                    ints: [0; 2],
                    bools: [false; 2],
                });
                return;
            }
            _ => {}
        }
        match &spec.kind {
            Kind::Auto(auto) => self.fire_auto(spec, auto, cmd, out),
            Kind::Pistol(pistol) => self.fire_pistol(spec, pistol, cmd, out),
            Kind::Bolt => self.fire_bolt(spec, cmd, out),
            Kind::Marksman => self.fire_marksman(spec, cmd, out),
            _ => {}
        }
    }

    /// Takes a round for a shot; an empty gun only waits.
    fn take_round(&mut self) -> bool {
        let gun = &mut self.guns[self.active];
        if gun.clip <= 0 {
            gun.next_primary = 0.2;
            return false;
        }
        gun.clip -= 1;
        true
    }

    fn fire_auto(&mut self, spec: &Spec, auto: &Auto, cmd: &Cmd, out: &mut Vec<Effect>) {
        let id = self.active;
        let burst = id == 15 && self.guns[id].state & FAMAS_BURST != 0;
        let accuracy = self.guns[id].accuracy;
        let line = if !cmd.on_ground {
            auto.spread[0]
        } else if cmd.speed > auto.running {
            auto.spread[1]
        } else {
            auto.spread[2]
        };
        let mut spread = line[0] + line[1] * accuracy;
        if id == 15 && !burst {
            spread += 0.01;
        }
        let gun = &mut self.guns[id];
        gun.delay_fire = true;
        gun.shots_fired += 1;
        let (power, divisor, base, most) = auto.accuracy;
        gun.accuracy = ((gun.shots_fired as f32).powi(power) / divisor + base).min(most);
        if !self.take_round() {
            return;
        }
        let zoomed = matches!(id, 8 | 27) && self.fov != DEFAULT_FOV;
        let cycle = if burst {
            0.55
        } else if zoomed {
            0.135
        } else {
            auto.cycle
        };
        let next = self.delay(cycle);
        let gun = &mut self.guns[id];
        gun.next_primary = next;
        gun.next_secondary = next;
        gun.idle = 1.9;
        if burst {
            gun.burst_left = 2;
            gun.burst_spread = spread;
            gun.burst_at = self.time + 0.05;
        }
        self.shoot(spec, cmd, spread, out);

        let index = match (cmd.speed > 0.0, !cmd.on_ground) {
            (_, true) if auto.air_first => 1,
            (true, _) => 0,
            (false, true) => 1,
            _ if cmd.ducked => 2,
            _ => 3,
        };
        self.kick(auto.kick[index], cmd.sequence);
    }

    fn kick(&mut self, (values, turn): Kick, sequence: u32) {
        let [up, side, up_step, side_step, up_most, side_most] = values;
        let gun = &mut self.guns[self.active];
        let shots = if gun.shots_fired == 1 {
            0.0
        } else {
            gun.shots_fired as f32
        };
        self.punch.x = (self.punch.x - (up + shots * up_step)).max(-up_most);
        let side = side + shots * side_step;
        self.punch.y = if gun.drift_left {
            (self.punch.y + side).min(side_most)
        } else {
            (self.punch.y - side).max(-side_most)
        };
        // The server's dice for this are its own; its punch corrects ours.
        if turn > 0 && shared_long(sequence, 0, turn) == 0 {
            gun.drift_left = !gun.drift_left;
        }
    }

    fn fire_pistol(&mut self, spec: &Spec, pistol: &Pistol, cmd: &Cmd, out: &mut Vec<Effect>) {
        let (id, time) = (self.active, self.time);
        let burst = id == 17 && self.guns[id].state & GLOCK_BURST != 0;
        let silenced = id == 16 && self.guns[id].state & USP_SILENCED != 0;
        let condition = if !cmd.on_ground {
            0
        } else if cmd.speed > 0.0 {
            1
        } else if cmd.ducked {
            2
        } else {
            3
        };
        let factor = match () {
            _ if burst => [1.2, 0.185, 0.095, 0.3][condition],
            _ if silenced => [1.3, 0.25, 0.125, 0.15][condition],
            _ => pistol.spread[condition],
        };
        let gun = &mut self.guns[id];
        // The spread is of the accuracy before this shot.
        let spread = factor * (1.0 - gun.accuracy);
        if !burst {
            gun.shots_fired += 1;
            if gun.shots_fired > 1 {
                return;
            }
        }
        let (window, rate, worst, best) = pistol.accuracy;
        let since = gun.last_fire.map(|last| time - last);
        if let Some(since) = since {
            gun.accuracy = (gun.accuracy - (window - since) * rate).clamp(worst, best);
        }
        gun.last_fire = Some(time);
        if !self.take_round() {
            return;
        }
        let next = self.delay(if burst { 0.5 } else { pistol.cycle });
        let gun = &mut self.guns[id];
        gun.next_primary = next;
        gun.next_secondary = next;
        gun.idle = 2.0;
        if burst {
            gun.burst_left = 2;
            gun.burst_at = time + 0.1;
        }
        if id == 10 {
            let left = gun.state & ELITE_LEFT != 0;
            gun.state ^= ELITE_LEFT;
            let clip = gun.clip;
            let [x, y] = shot_offset(cmd.sequence, spread);
            out.push(Effect::Shot {
                script: if left {
                    "events/elite_left.sc"
                } else {
                    "events/elite_right.sc"
                },
                floats: [since.unwrap_or(1.0), x],
                ints: [(y * 100.0) as i32, clip],
                bools: [false; 2],
            });
        } else {
            self.shoot(spec, cmd, spread, out);
        }
        // The Glock does not kick the view.
        if id != 17 {
            self.punch.x -= 2.0;
        }
    }

    fn fire_bolt(&mut self, spec: &Spec, cmd: &Cmd, out: &mut Vec<Effect>) {
        let awp = self.active == 18;
        let mut spread = match () {
            _ if !cmd.on_ground => {
                if awp {
                    0.85
                } else {
                    0.2
                }
            }
            _ if awp && cmd.speed > 140.0 => 0.25,
            _ if awp && cmd.speed > 10.0 => 0.1,
            _ if !awp && cmd.speed > 170.0 => 0.075,
            _ if cmd.ducked => 0.0,
            _ => {
                if awp {
                    0.001
                } else {
                    0.007
                }
            }
        };
        if self.fov == DEFAULT_FOV {
            spread += if awp { 0.08 } else { 0.025 };
        }
        if !self.take_round() {
            return;
        }
        if self.fov != DEFAULT_FOV {
            self.resume_zoom = Some(self.fov);
            self.fov = DEFAULT_FOV;
        }
        let cycle = if awp { 1.45 } else { 1.25 };
        let gun = &mut self.guns[self.active];
        gun.next_primary = cycle;
        gun.next_secondary = cycle;
        gun.idle = 2.0;
        self.shoot(spec, cmd, spread, out);
        self.punch.x -= 2.0;
    }

    fn fire_marksman(&mut self, spec: &Spec, cmd: &Cmd, out: &mut Vec<Effect>) {
        let (id, time) = (self.active, self.time);
        let scoped = self.fov != DEFAULT_FOV;
        let gun = &mut self.guns[id];
        let lacking = 1.0 - gun.accuracy;
        let mut spread = if id == 24 {
            match () {
                _ if !cmd.on_ground => 0.45,
                _ if cmd.speed > 0.0 => 0.15,
                _ if cmd.ducked => 0.035,
                _ => 0.055,
            }
        } else {
            match () {
                _ if !cmd.on_ground => 0.45 * lacking,
                _ if cmd.speed > 0.0 => 0.15,
                _ if cmd.ducked => 0.04 * lacking,
                _ => 0.05 * lacking,
            }
        };
        if !scoped {
            spread += 0.025;
        }
        let (rate, base) = if id == 24 { (0.3, 0.55) } else { (0.35, 0.65) };
        gun.accuracy = match gun.last_fire {
            Some(last) => ((time - last) * rate + base).min(0.98),
            None if id == 24 => 0.98,
            None => gun.accuracy,
        };
        gun.last_fire = Some(time);
        if id == 24 {
            spread *= 1.0 - gun.accuracy;
        }
        if !self.take_round() {
            return;
        }
        let gun = &mut self.guns[id];
        gun.next_primary = 0.25;
        gun.next_secondary = 0.25;
        gun.idle = 1.8;
        self.shoot(spec, cmd, spread, out);
        let most = if id == 24 { 1.75 } else { 1.25 };
        self.punch.x -=
            shared_float(cmd.sequence.wrapping_add(4), 0.75, most) + self.punch.x * 0.25;
        self.punch.y += shared_float(cmd.sequence.wrapping_add(5), -0.75, 0.75);
    }

    /// The event of a bullet leaving along the spread of this command.
    fn shoot(&mut self, spec: &Spec, cmd: &Cmd, spread: f32, out: &mut Vec<Effect>) {
        let gun = &self.guns[self.active];
        let [x, y] = shot_offset(cmd.sequence, spread);
        // The Scout's event carries thousandths.
        let scale = if self.active == 3 { 1000.0 } else { 1.0 };
        let punch = if matches!(self.active, 14 | 15) {
            10_000_000.0
        } else {
            100.0
        };
        let empty = gun.clip == 0;
        let bools = match self.active {
            22 => [gun.state & M4A1_SILENCED != 0, false],
            16 => [empty, gun.state & USP_SILENCED != 0],
            1 | 11 | 17 | 26 => [empty, false],
            _ => [false; 2],
        };
        out.push(Effect::Shot {
            script: spec.script,
            floats: [x * scale, y * scale],
            ints: [(self.punch.x * punch) as i32, (self.punch.y * punch) as i32],
            bools,
        });
    }

    /// The second and third rounds of a burst, which need no trigger.
    fn fire_burst(&mut self, spec: &Spec, cmd: &Cmd, out: &mut Vec<Effect>) {
        let (id, time) = (self.active, self.time);
        let gun = &mut self.guns[id];
        if gun.burst_left == 0 || time <= gun.burst_at {
            return;
        }
        if gun.clip <= 0 {
            gun.burst_left = 0;
            return;
        }
        gun.clip -= 1;
        gun.burst_left -= 1;
        gun.burst_at = time + 0.1;
        let spread = if id == 17 { 0.05 } else { gun.burst_spread };
        self.shoot(spec, cmd, spread, out);
    }
}

/// The predicted weapons after each command, to start over from when the
/// server has spoken.
#[derive(Default)]
pub struct Prediction {
    states: BTreeMap<u32, Guns>,
    corrected: Option<u32>,
    /// The magazine sizes learned, kept through a respawn.
    clip_max: [i32; WEAPONS],
    /// The effects already given out, by the client clock.
    shown: Vec<(f32, Effect)>,
    /// Commands whose weapon the server has confirmed, and those of them
    /// where it had other rounds or another wait than predicted.
    pub checked: usize,
    pub wrong: usize,
}

impl Prediction {
    pub fn clear(&mut self) {
        *self = Self {
            clip_max: self.clip_max,
            ..Self::default()
        };
    }

    /// Whether `effect`, run at `time`, has not been given out yet. A shot
    /// or a move the server's word shifted to another command is the same
    /// one; a command run before must not undo what a later one showed.
    fn fresh(&mut self, time: f32, effect: &Effect, new: bool) -> bool {
        let shot = matches!(effect, Effect::Shot { .. });
        let seen = self.shown.iter().any(|(at, shown)| {
            let same = match (shown, effect) {
                (Effect::Shot { .. }, Effect::Shot { .. }) => true,
                (Effect::Animate(a), Effect::Animate(b)) => a == b,
                _ => false,
            };
            (same && (at - time).abs() < SAME_EFFECT) || (!new && !shot && *at > time)
        });
        if !seen {
            self.shown.retain(|(at, _)| time - at < 1.0);
            self.shown.push((time, effect.clone()));
        }
        !seen
    }

    /// Takes the server's word about the command `acknowledged`, then runs
    /// `commands`, the unacknowledged ones, in order. Effects come out once,
    /// for the commands not run before.
    pub fn update(
        &mut self,
        acknowledged: u32,
        server: &Server,
        commands: &[Cmd],
        touches: &dyn Fn(f32) -> bool,
    ) -> (Vec<(Cmd, Effect)>, Guns) {
        let mut effects = Vec::new();
        let done = self.states.keys().next_back().copied();
        let mut replay = false;
        let mut state = if self.corrected != Some(acknowledged) {
            self.corrected = Some(acknowledged);
            replay = true;
            if let Some(predicted) = self.states.get(&acknowledged) {
                self.checked += 1;
                if let Some(fields) = server.weapons.get(predicted.active) {
                    let gun = &predicted.guns[predicted.active];
                    let clip = fields.i32("m_iClip");
                    let wait = fields.f32("m_flNextPrimaryAttack");
                    let predicted_wait = gun.next_primary.max(-0.001);
                    if predicted.active != 0
                        && (clip != gun.clip || (wait - predicted_wait).abs() > 0.02)
                    {
                        self.wrong += 1;
                        if self.wrong <= 8 {
                            eprintln!(
                                "gunplay: command {acknowledged}, weapon {}: predicted {} rounds, \
                                 wait {:.3}; server {clip}, {wait:.3}",
                                predicted.active, gun.clip, gun.next_primary
                            );
                        }
                    }
                }
            }
            let mut state = self
                .states
                .get(&acknowledged)
                .or_else(|| self.states.values().next_back())
                .cloned()
                .unwrap_or_default();
            let predicted = self.states.get(&acknowledged).map(|predicted| {
                let gun = &predicted.guns[predicted.active];
                (predicted.active, gun.in_reload || gun.special_reload != 0)
            });
            state.clip_max = self.clip_max;
            let drawn = state.correct(server);
            self.clip_max = state.clip_max;
            if let Some(effect) = drawn {
                if let Some(&cmd) = commands.last() {
                    effects.push((cmd, effect));
                }
            } else if let Some((active, false)) = predicted
                && active == state.active
                && let Some(effect) = self.reload_of_the_server(&state, server)
                && let Some(&cmd) = commands.last()
            {
                effects.push((cmd, effect));
            }
            self.states.retain(|&sequence, _| sequence > acknowledged);
            state
        } else {
            self.states
                .values()
                .next_back()
                .cloned()
                .unwrap_or_default()
        };
        let mut out = Vec::new();
        for cmd in commands {
            let new = done.is_none_or(|done| cmd.sequence > done);
            if cmd.sequence <= acknowledged || !(replay || new) {
                continue;
            }
            state.run(cmd, touches, &mut out);
            for effect in out.drain(..) {
                if self.fresh(state.time, &effect, new) {
                    effects.push((*cmd, effect));
                }
            }
            self.states.insert(cmd.sequence, state.clone());
        }
        (effects, state)
    }
}

impl Prediction {
    /// The animation of a reload the server started and the client did not:
    /// a magazine of a size not yet known.
    fn reload_of_the_server(&mut self, state: &Guns, server: &Server) -> Option<Effect> {
        let gun = &state.guns[state.active];
        if !gun.in_reload && gun.special_reload == 0 {
            return None;
        }
        let spec = spec(state.active)?;
        let shells = matches!(spec.kind, Kind::Shotgun { .. });
        let usual = if shells { 5 } else { state.reload_anim(&spec) };
        let anim = u8::try_from(server.client.i32("weaponanim"))
            .ok()
            .filter(|&anim| anim != 0)
            .unwrap_or(usual);
        // The client's own reload, a little ahead of the server's.
        let shown = self.shown.iter().any(|(at, effect)| {
            state.time - at < 1.0
                && (*effect == Effect::Animate(anim) || *effect == Effect::Animate(usual))
        });
        (!shown).then(|| {
            self.shown.push((state.time, Effect::Animate(anim)));
            Effect::Animate(anim)
        })
    }
}

/// Where a bullet leaves the line of sight: right and up.
fn shot_offset(seed: u32, spread: f32) -> [f32; 2] {
    let random = |add| shared_float(seed.wrapping_add(add), -0.5, 0.5);
    [
        (random(0) + random(1)) * spread,
        (random(2) + random(3)) * spread,
    ]
}

/// The generator client and server share, restarted from a seed.
struct Shared(u32);

impl Shared {
    fn new(seed: u32) -> Self {
        Self(SEEDS[(seed & 0xff) as usize])
    }

    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(69069);
        self.0 = self.0.wrapping_add(SEEDS[(self.0 & 0xff) as usize] + 1);
        self.0 & 0x0fff_ffff
    }
}

/// `UTIL_SharedRandomLong`.
fn shared_long(seed: u32, low: i32, high: i32) -> i32 {
    let range = (high - low + 1) as u32;
    let mut random = Shared::new(seed.wrapping_add_signed(low + high));
    if range == 1 {
        return low;
    }
    low + (random.next() % range) as i32
}

/// `UTIL_SharedRandomFloat`: the width of the range counts in whole units.
fn shared_float(seed: u32, low: f32, high: f32) -> f32 {
    let range = (high - low) as u32;
    let mut random = Shared::new(
        seed.wrapping_add(low.to_bits())
            .wrapping_add(high.to_bits()),
    );
    random.next();
    random.next();
    if range == 0 {
        return low;
    }
    let part = (random.next() & 0xffff) as f32 / 65536.0;
    low + part * range as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn armed(id: usize, clip: i32) -> Guns {
        let mut guns = Guns {
            active: id,
            flags: CAN_SHOOT,
            fov: DEFAULT_FOV,
            reserve: 90,
            ..Guns::default()
        };
        guns.guns[id].clip = clip;
        // The server rests a ready weapon just under nothing.
        guns.guns[id].next_primary = -0.001;
        guns.guns[id].accuracy = base_accuracy(id);
        guns
    }

    fn cmd(sequence: u32, buttons: u16) -> Cmd {
        Cmd {
            sequence,
            msec: 10,
            buttons,
            on_ground: true,
            ducked: false,
            speed: 0.0,
        }
    }

    fn shots(guns: &mut Guns, commands: u32, buttons: u16) -> usize {
        let mut out = Vec::new();
        for sequence in 0..commands {
            guns.run(&cmd(sequence, buttons), &|_| false, &mut out);
        }
        out.iter()
            .filter(|effect| matches!(effect, Effect::Shot { .. }))
            .count()
    }

    #[test]
    fn a_held_trigger_fires_at_the_rate_of_the_weapon() {
        // One second of an AK-47 at 0.0955 s a round.
        assert_eq!(shots(&mut armed(28, 30), 100, ATTACK), 11);
        // A pistol gives one round a pull.
        assert_eq!(shots(&mut armed(16, 12), 100, ATTACK), 1);
        // A Glock in burst mode gives three.
        let mut glock = armed(17, 20);
        glock.guns[17].state = GLOCK_BURST;
        assert_eq!(shots(&mut glock, 40, ATTACK), 3);
    }

    #[test]
    fn a_magazine_over_its_size_still_reloads() {
        let mut guns = armed(28, 50);
        let mut out = Vec::new();
        // Until the server has shown the size, more than the game's is left
        // to it.
        guns.run(&cmd(1, RELOAD), &|_| false, &mut out);
        assert!(!out.contains(&Effect::Animate(1)));
        out.clear();
        guns.clip_max[28] = 30;
        guns.run(&cmd(1, RELOAD), &|_| false, &mut out);
        assert_eq!(out, [Effect::Animate(1)]);
        for sequence in 2..260 {
            guns.run(&cmd(sequence, 0), &|_| false, &mut out);
        }
        assert_eq!((guns.guns[28].clip, guns.reserve), (30, 110));
    }

    #[test]
    fn a_larger_magazine_reloads_once_its_size_is_known() {
        let mut guns = armed(28, 30);
        guns.clip_max[28] = 50;
        let mut out = Vec::new();
        guns.run(&cmd(1, RELOAD), &|_| false, &mut out);
        assert_eq!(out, [Effect::Animate(1)]);
        for sequence in 2..260 {
            guns.run(&cmd(sequence, 0), &|_| false, &mut out);
        }
        assert_eq!((guns.guns[28].clip, guns.reserve), (50, 70));
    }

    #[test]
    fn an_effect_moved_to_another_command_is_given_out_once() {
        let mut prediction = Prediction::default();
        let shot = Effect::Animate(3);
        assert!(prediction.fresh(1.0, &shot, true));
        assert!(!prediction.fresh(1.01, &shot, false));
        assert!(prediction.fresh(1.1, &shot, true));
        // A command run before does not undo what a later one showed.
        assert!(!prediction.fresh(1.0, &Effect::Animate(0), false));
    }

    #[test]
    fn a_reload_moves_rounds_once_its_time_has_passed() {
        let mut guns = armed(28, 0);
        let mut out = Vec::new();
        guns.run(&cmd(1, RELOAD), &|_| false, &mut out);
        assert_eq!(out, [Effect::Animate(1)]);
        for sequence in 2..260 {
            guns.run(&cmd(sequence, 0), &|_| false, &mut out);
        }
        assert_eq!((guns.guns[28].clip, guns.reserve), (30, 60));
    }

    #[test]
    fn a_shotgun_takes_its_shells_one_by_one() {
        let mut guns = armed(21, 6);
        let mut out = Vec::new();
        guns.run(&cmd(1, RELOAD), &|_| false, &mut out);
        for sequence in 2..300 {
            guns.run(&cmd(sequence, 0), &|_| false, &mut out);
        }
        assert_eq!(guns.guns[21].clip, 8);
        // Start, two shells and the pump.
        assert_eq!(out[..4], [5, 3, 3, 4].map(Effect::Animate), "{out:?}");
    }

    #[test]
    fn nothing_is_fired_in_the_freeze_time() {
        let mut guns = armed(28, 30);
        guns.flags |= FREEZE;
        assert_eq!(shots(&mut guns, 50, ATTACK), 0);
    }

    #[test]
    fn shared_numbers_stay_in_their_range() {
        for seed in 0..500 {
            assert!((-0.5..0.5).contains(&shared_float(seed, -0.5, 0.5)));
            assert!((4..=6).contains(&shared_long(seed, 4, 6)));
        }
        assert_eq!(shared_float(3, 0.75, 1.25), 0.75);
    }
}

/// The seeds of the shared generator, the same in every GoldSrc client and
/// game library: without them a predicted spread would not be the server's.
#[rustfmt::skip]
const SEEDS: [u32; 256] = [
    28985, 27138, 26457, 9451, 17764, 10909, 28790, 8716, 6361, 4853, 17798, 21977,
    19643, 20662, 10834, 20103, 27067, 28634, 18623, 25849, 8576, 26234, 23887, 18228,
    32587, 4836, 3306, 1811, 3035, 24559, 18399, 315, 26766, 907, 24102, 12370,
    9674, 2972, 10472, 16492, 22683, 11529, 27968, 30406, 13213, 2319, 23620, 16823,
    10013, 23772, 21567, 1251, 19579, 20313, 18241, 30130, 8402, 20807, 27354, 7169,
    21211, 17293, 5410, 19223, 10255, 22480, 27388, 9946, 15628, 24389, 17308, 2370,
    9530, 31683, 25927, 23567, 11694, 26397, 32602, 15031, 18255, 17582, 1422, 28835,
    23607, 12597, 20602, 10138, 5212, 1252, 10074, 23166, 19823, 31667, 5902, 24630,
    18948, 14330, 14950, 8939, 23540, 21311, 22428, 22391, 3583, 29004, 30498, 18714,
    4278, 2437, 22430, 3439, 28313, 23161, 25396, 13471, 19324, 15287, 2563, 18901,
    13103, 16867, 9714, 14322, 15197, 26889, 19372, 26241, 31925, 14640, 11497, 8941,
    10056, 6451, 28656, 10737, 13874, 17356, 8281, 25937, 1661, 4850, 7448, 12744,
    21826, 5477, 10167, 16705, 26897, 8839, 30947, 27978, 27283, 24685, 32298, 3525,
    12398, 28726, 9475, 10208, 617, 13467, 22287, 2376, 6097, 26312, 2974, 9114,
    21787, 28010, 4725, 15387, 3274, 10762, 31695, 17320, 18324, 12441, 16801, 27376,
    22464, 7500, 5666, 18144, 15314, 31914, 31627, 6495, 5226, 31203, 2331, 4668,
    12650, 18275, 351, 7268, 31319, 30119, 7600, 2905, 13826, 11343, 13053, 15583,
    30055, 31093, 5067, 761, 9685, 11070, 21369, 27155, 3663, 26542, 20169, 12161,
    15411, 30401, 7580, 31784, 8985, 29367, 20989, 14203, 29694, 21167, 10337, 1706,
    28578, 887, 3373, 19477, 14382, 675, 7033, 15111, 26138, 12252, 30996, 21409,
    25678, 18555, 13256, 23316, 22407, 16727, 991, 9236, 5373, 29402, 6117, 15241,
    27715, 19291, 19888, 19847,
];
