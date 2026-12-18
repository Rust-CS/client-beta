//! Weapon events: what Counter-Strike's client library does when a gun
//! fires. A shell flies out of the gun and the bullets are traced through
//! the world, through thin walls too, to find where they hit.

use glam::Vec3;

use crate::render_fx::FxRandom;
use crate::sprites::angle_vectors;
use crate::world_trace::{Trace, WorldTrace};

/// `DEFAULT_VIEWHEIGHT` and `VEC_DUCK_VIEW` of Counter-Strike: the eyes
/// above a player's origin, standing and ducked.
const VIEW_HEIGHT: f32 = 17.0;
const DUCK_VIEW_HEIGHT: f32 = 12.0;
/// The spread of every buckshot pellet.
const BUCKSHOT_SPREAD: f32 = 0.0725;

/// The meanings of the two GoldSrc event booleans depend on the weapon script.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ShotFlags {
    pub empty: bool,
    pub silenced: bool,
}

impl ShotFlags {
    pub fn from_event(script: &str, args: &EventArgs) -> Self {
        let [first, second] = args.bool_params;
        match script_name(script) {
            "m4a1" => Self {
                silenced: first,
                ..Self::default()
            },
            "usp" => Self {
                empty: first,
                silenced: second,
            },
            "elite_left" | "elite_right" => Self {
                empty: args.int_params[1] == 0,
                ..Self::default()
            },
            _ => Self {
                empty: first,
                ..Self::default()
            },
        }
    }

    pub fn event_bools(self, script: &str) -> [bool; 2] {
        match script_name(script) {
            "m4a1" => [self.silenced, false],
            "usp" => [self.empty, self.silenced],
            "elite_left" | "elite_right" => [false, false],
            _ => [self.empty, false],
        }
    }
}

fn script_name(script: &str) -> &str {
    script.trim_start_matches("events/").trim_end_matches(".sc")
}

/// An event's arguments, completed from the entity that fired it.
#[derive(Debug, Clone, PartialEq)]
pub struct EventArgs {
    pub entity: usize,
    pub origin: Vec3,
    /// The view angles; a player's pitch is already the view's.
    pub angles: Vec3,
    pub velocity: Vec3,
    pub ducking: bool,
    pub float_params: [f32; 2],
    pub int_params: [i32; 2],
    pub bool_params: [bool; 2],
}

/// The shell models; a model index of this kind finds its loaded model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellModel {
    Rifle,
    Pistol,
    Shotgun,
}

impl ShellModel {
    pub const ALL: [ShellModel; 3] = [ShellModel::Rifle, ShellModel::Pistol, ShellModel::Shotgun];

    pub fn path(self) -> &'static str {
        match self {
            ShellModel::Rifle => "models/rshell.mdl",
            ShellModel::Pistol => "models/pshell.mdl",
            ShellModel::Shotgun => "models/shotgunshell.mdl",
        }
    }
}

/// `BULLET_PLAYER_*`: how far a bullet may travel through walls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bullet {
    Nine,
    Acp45,
    Ae50,
    Mm762,
    Mm556,
    Magnum338,
    Mm57,
    Sig357,
    Buckshot,
}

impl Bullet {
    /// The farthest a bullet still goes through a wall after.
    fn penetration_distance(self) -> f32 {
        match self {
            Bullet::Nine | Bullet::Sig357 => 800.0,
            Bullet::Acp45 => 500.0,
            Bullet::Ae50 => 1000.0,
            Bullet::Mm762 => 5000.0,
            Bullet::Mm556 => 4000.0,
            Bullet::Magnum338 => 8000.0,
            Bullet::Mm57 => 2000.0,
            Bullet::Buckshot => 0.0,
        }
    }
}

/// How the event's parameters turn into the shot's spread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spread {
    /// `fparam1` and `fparam2` along right and up.
    Params,
    /// The same in thousandths, as the Scout sends them.
    Thousandths,
    /// Random pellets in a fixed cone.
    Buckshot { pellets: u32 },
    /// `fparam2` and `iparam1` hundredths, as the Elites send them.
    Elite,
}

/// How `iparam1` and `iparam2` turn the view as recoil.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Punch {
    Hundredths,
    TenMillionths,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Weapon {
    shell: Option<ShellModel>,
    /// The shell's start relative to the eyes, forward, up and right,
    /// when the firing player is the one watched.
    local_shell: [f32; 3],
    bullet: Bullet,
    distance: f32,
    /// How many surfaces a bullet may pass.
    penetration: u32,
    spread: Spread,
    punch: Punch,
    /// The Elites fire from either hand: the gun's side offset.
    side: f32,
}

impl Weapon {
    const fn new(shell: Option<ShellModel>, local_shell: [f32; 3], bullet: Bullet) -> Self {
        Weapon {
            shell,
            local_shell,
            bullet,
            distance: 8192.0,
            penetration: 2,
            spread: Spread::Params,
            punch: Punch::Hundredths,
            side: 0.0,
        }
    }
}

/// The weapon an event script such as `events/ak47.sc` fires.
pub fn is_weapon(script: &str) -> bool {
    weapon(script).is_some()
}

fn weapon(script: &str) -> Option<Weapon> {
    use Bullet::*;
    use ShellModel::{Pistol, Rifle, Shotgun};

    let name = script_name(script);
    let rifle = |local| Weapon::new(Some(Rifle), local, Mm556);
    let pistol = |local, bullet| Weapon::new(Some(Pistol), local, bullet);
    Some(match name {
        "ak47" => Weapon::new(Some(Rifle), [20.0, -8.0, 10.0], Mm762),
        "m4a1" | "sg552" | "galil" => Weapon {
            punch: if name == "galil" {
                Punch::TenMillionths
            } else {
                Punch::Hundredths
            },
            ..rifle([20.0, -8.0, 10.0])
        },
        "aug" => rifle([17.0, -8.0, 14.0]),
        "famas" => Weapon {
            punch: Punch::TenMillionths,
            ..rifle([17.0, -8.0, 14.0])
        },
        "m249" => rifle([20.0, -10.0, 13.0]),
        "g3sg1" => Weapon::new(Some(Rifle), [17.0, -8.0, 10.0], Mm762),
        "sg550" => rifle([17.0, -8.0, 10.0]),
        "awp" => Weapon {
            penetration: 3,
            ..Weapon::new(None, [0.0; 3], Magnum338)
        },
        "scout" => Weapon {
            spread: Spread::Thousandths,
            ..Weapon::new(None, [0.0; 3], Mm762)
        },
        "deagle" => pistol([35.0, -11.0, 16.0], Ae50),
        "usp" => pistol([36.0, -14.0, 14.0], Acp45),
        "glock18" => Weapon {
            distance: 4096.0,
            ..pistol([36.0, -14.0, 14.0], Nine)
        },
        "p228" => pistol([36.0, -14.0, 14.0], Sig357),
        "fiveseven" => pistol([36.0, -14.0, 14.0], Mm57),
        "elite_left" | "elite_right" => {
            let side = if name == "elite_right" { 1.0 } else { -1.0 };
            Weapon {
                spread: Spread::Elite,
                punch: Punch::None,
                side: side * 5.0,
                ..pistol([35.0, -11.0, -16.0 * side], Nine)
            }
        }
        "mac10" => Weapon::new(Some(Rifle), [32.0, -9.0, 11.0], Acp45),
        "tmp" => pistol([32.0, -6.0, 11.0], Nine),
        "mp5n" => Weapon::new(Some(Rifle), [36.0, -10.0, 11.0], Nine),
        "ump45" => pistol([34.0, -10.0, 11.0], Acp45),
        "p90" => Weapon::new(Some(Rifle), [35.0, -16.0, 22.0], Mm57),
        "m3" | "xm1014" => Weapon {
            penetration: 1,
            spread: Spread::Buckshot {
                pellets: if name == "m3" { 9 } else { 6 },
            },
            ..Weapon::new(Some(Shotgun), [22.0, -9.0, 11.0], Buckshot)
        },
        _ => return None,
    })
}

/// A shot of the local player, for the hands to act out.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalShot {
    pub script: String,
    /// The last round, which leaves a pistol's slide open.
    pub empty: bool,
    pub silenced: bool,
}

/// The viewmodel sequences, by their labels, that act out `shot`. The
/// client library picks the animation itself; the server sends none.
pub fn shoot_sequences<'a>(
    labels: impl Iterator<Item = &'a str> + Clone,
    shot: &LocalShot,
) -> Vec<usize> {
    let has_unsilenced = labels.clone().any(|label| label.ends_with("_unsil"));
    let side = ["left", "right"]
        .into_iter()
        .find(|side| shot.script.ends_with(&format!("_{side}.sc")));
    let shooting: Vec<(usize, &str)> = labels
        .enumerate()
        .filter(|(_, label)| label.starts_with("shoot"))
        .filter(|(_, label)| !has_unsilenced || label.ends_with("_unsil") != shot.silenced)
        .filter(|(_, label)| side.is_none_or(|side| label.contains(side)))
        // The Glock's `shoot` and `shoot2` show three rounds each, while every
        // round, those of a burst too, comes with a shot of its own.
        .filter(|(_, label)| {
            !shot.script.ends_with("glock18.sc") || !matches!(*label, "shoot" | "shoot2")
        })
        .collect();
    let is_last = |label: &str| label.contains("empty") || label.contains("last");
    let pick = |last: bool| -> Vec<usize> {
        shooting
            .iter()
            .filter(|(_, label)| is_last(label) == last)
            .map(|&(index, _)| index)
            .collect()
    };
    let wanted = pick(shot.empty);
    if wanted.is_empty() {
        pick(false)
    } else {
        wanted
    }
}

/// A shell thrown out of a gun.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shell {
    pub model: ShellModel,
    pub origin: Vec3,
    pub velocity: Vec3,
    pub yaw: f32,
}

/// Where a bullet struck a surface of the world.
#[derive(Debug, Clone, PartialEq)]
pub struct Impact {
    pub point: Vec3,
    pub normal: Vec3,
    /// The texture hit, in lower case.
    pub texture: Option<String>,
}

/// What a shot made.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shot {
    pub shell: Option<Shell>,
    pub impacts: Vec<Impact>,
}

/// A player standing in the way of bullets, as its bounding box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerBox {
    pub number: usize,
    pub mins: Vec3,
    pub maxs: Vec3,
}

impl PlayerBox {
    /// `HUD_GetHullBounds`: the box of a player standing or ducked.
    pub fn at(number: usize, origin: Vec3, ducked: bool) -> Self {
        let half = if ducked {
            Vec3::new(16.0, 16.0, 18.0)
        } else {
            Vec3::new(16.0, 16.0, 36.0)
        };
        PlayerBox {
            number,
            mins: origin - half,
            maxs: origin + half,
        }
    }

    /// Where along `start..end` the segment enters the box, as a share.
    pub fn entry(&self, start: Vec3, end: Vec3) -> Option<f32> {
        let delta = end - start;
        let mut low: f32 = 0.0;
        let mut high: f32 = 1.0;
        for axis in 0..3 {
            if delta[axis].abs() < 1e-6 {
                if start[axis] < self.mins[axis] || start[axis] > self.maxs[axis] {
                    return None;
                }
                continue;
            }
            let a = (self.mins[axis] - start[axis]) / delta[axis];
            let b = (self.maxs[axis] - start[axis]) / delta[axis];
            low = low.max(a.min(b));
            high = high.min(a.max(b));
            if low > high {
                return None;
            }
        }
        (low > 0.0).then_some(low)
    }
}

/// Plays the weapon event `script`; `None` when it is no gun's.
/// `local` is set for the player whose eyes the view is.
pub fn fire(
    script: &str,
    args: &EventArgs,
    local: bool,
    world: &WorldTrace,
    players: &[PlayerBox],
    random: &mut FxRandom,
) -> Option<Shot> {
    let weapon = weapon(script)?;
    let punch = match weapon.punch {
        Punch::Hundredths => 100.0,
        Punch::TenMillionths => 10_000_000.0,
        Punch::None => f32::INFINITY,
    };
    let angles = args.angles
        + Vec3::new(
            args.int_params[0] as f32 / punch,
            args.int_params[1] as f32 / punch,
            0.0,
        );
    let (forward, right, up) = angle_vectors(angles);
    let eyes = Vec3::new(
        0.0,
        0.0,
        if args.ducking {
            DUCK_VIEW_HEIGHT
        } else {
            VIEW_HEIGHT
        },
    );

    let shell = weapon.shell.map(|model| {
        // `EV_GetDefaultShellInfo`; other players' guns all throw from
        // the same spot.
        let [forward_scale, up_scale, right_scale] = if local {
            weapon.local_shell
        } else {
            [20.0, -12.0, 4.0]
        };
        let right_speed = random.float(50.0, 70.0);
        let up_speed = random.float(75.0, 175.0);
        let forward_speed = random.float(25.0, 250.0);
        let direction = if right_scale > 0.0 { -1.0 } else { 1.0 };
        Shell {
            model,
            origin: args.velocity * 0.1
                + args.origin
                + eyes
                + up * up_scale
                + forward * forward_scale
                + right * right_scale,
            velocity: args.velocity * 0.5
                + right * right_speed * direction
                + up * up_speed
                + forward * forward_speed,
            yaw: angles.y,
        }
    });

    let source = args.origin + eyes + right * weapon.side;
    let (spread, pellets) = match weapon.spread {
        Spread::Params => (args.float_params, 1),
        Spread::Thousandths => (args.float_params.map(|value| value / 1000.0), 1),
        Spread::Elite => ([args.float_params[1], args.int_params[0] as f32 / 100.0], 1),
        Spread::Buckshot { pellets } => ([BUCKSHOT_SPREAD; 2], pellets),
    };

    let mut impacts = Vec::new();
    for _ in 0..pellets {
        let direction = match weapon.spread {
            Spread::Buckshot { .. } => {
                let (x, y) = loop {
                    let x = random.float(-0.5, 0.5) + random.float(-0.5, 0.5);
                    let y = random.float(-0.5, 0.5) + random.float(-0.5, 0.5);
                    if x * x + y * y <= 1.0 {
                        break (x, y);
                    }
                };
                forward + right * (x * spread[0]) + up * (y * spread[1])
            }
            _ => forward + right * spread[0] + up * spread[1],
        };
        trace_bullet(
            world,
            players,
            args.entity,
            source,
            direction,
            &weapon,
            &mut impacts,
        );
    }

    Some(Shot { shell, impacts })
}

/// `EV_HLDM_FireBullets`' walk of one bullet: each surface it strikes,
/// and the far side of those thin enough to pass.
fn trace_bullet(
    world: &WorldTrace,
    players: &[PlayerBox],
    shooter: usize,
    source: Vec3,
    direction: Vec3,
    weapon: &Weapon,
    impacts: &mut Vec<Impact>,
) {
    let mut start = source;
    let mut distance = weapon.distance;
    let mut end = start + direction * distance;
    let mut left = weapon.penetration as i32;
    let mut passed: Vec<usize> = vec![shooter];

    while left != 0 {
        if world.point_contents(start) == bsp::contents::SOLID {
            break;
        }
        let trace = world.trace(start, end);
        // A player in front of the wall takes the bullet instead.
        let player = players
            .iter()
            .filter(|player| !passed.contains(&player.number))
            .filter_map(|player| Some((player.number, player.entry(start, end)?)))
            .filter(|&(_, fraction)| fraction < trace.fraction)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let (fraction, end_point) = match player {
            Some((number, fraction)) => {
                passed.push(number);
                (fraction, start.lerp(end, fraction))
            }
            None => (trace.fraction, trace.end),
        };

        let travelled = fraction * distance;
        if travelled == 0.0 {
            break;
        }
        if travelled > weapon.bullet.penetration_distance() {
            left = 0;
        } else {
            left -= 1;
        }
        if player.is_none() && trace.hit() {
            impacts.push(impact(world, &trace, start, end));
        }
        if left <= 0 {
            break;
        }

        distance = (distance - travelled) * 0.5;
        start = end_point + direction * weapon.penetration as f32;
        end = start + direction * distance;
        if world.point_contents(start) != bsp::contents::SOLID {
            // The way out of the wall marks its far side.
            let back = world.trace(start, source);
            if !back.start_solid && back.hit() {
                impacts.push(impact(world, &back, start, source));
            }
        }
    }
}

fn impact(world: &WorldTrace, trace: &Trace, start: Vec3, end: Vec3) -> Impact {
    // The texture is found along the trace, a little past where it ends.
    let reach = trace.end + (end - start).normalize_or_zero() * 2.0;
    Impact {
        point: trace.end,
        normal: trace.normal,
        texture: world.texture(start, reach).map(str::to_owned),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_scripts_name_their_guns() {
        assert_eq!(
            weapon("events/ak47.sc").unwrap().shell,
            Some(ShellModel::Rifle)
        );
        assert_eq!(weapon("events/awp.sc").unwrap().penetration, 3);
        assert_eq!(
            weapon("events/m3.sc").unwrap().shell,
            Some(ShellModel::Shotgun)
        );
        assert!(weapon("events/knife.sc").is_none());
        let right = weapon("events/elite_right.sc").unwrap();
        assert_eq!(right.side, 5.0);
    }

    #[test]
    fn shots_pick_their_sequences_by_label() {
        let usp = [
            "idle",
            "shoot1",
            "shootlast",
            "idle_unsil",
            "shoot1_unsil",
            "shootlast_unsil",
        ];
        let shot = |script: &str, empty, silenced| LocalShot {
            script: script.into(),
            empty,
            silenced,
        };
        let pick = |labels: &[&str], shot| shoot_sequences(labels.iter().copied(), &shot);
        assert_eq!(pick(&usp, shot("events/usp.sc", false, false)), [4]);
        assert_eq!(pick(&usp, shot("events/usp.sc", true, true)), [2]);
        let deagle = ["idle1", "shoot1", "shoot2", "shoot_empty", "reload"];
        assert_eq!(
            pick(&deagle, shot("events/deagle.sc", false, false)),
            [1, 2]
        );
        let elite = ["idle", "shoot_left1", "shoot_leftlast", "shoot_right1"];
        assert_eq!(
            pick(&elite, shot("events/elite_right.sc", false, false)),
            [3]
        );
        let glock = ["idle1", "shoot", "shoot2", "shoot3", "shoot_empty"];
        assert_eq!(pick(&glock, shot("events/glock18.sc", false, false)), [3]);
        assert_eq!(pick(&glock, shot("events/glock18.sc", true, false)), [4]);
    }

    #[test]
    fn boxes_are_entered_from_outside_only() {
        let player = PlayerBox::at(1, Vec3::new(100.0, 0.0, 0.0), false);
        let fraction = player
            .entry(Vec3::ZERO, Vec3::new(200.0, 0.0, 0.0))
            .unwrap();
        assert!((fraction - 84.0 / 200.0).abs() < 1e-6);
        assert_eq!(player.entry(Vec3::ZERO, Vec3::new(0.0, 200.0, 0.0)), None);
        assert_eq!(
            player.entry(Vec3::new(100.0, 0.0, 0.0), Vec3::new(300.0, 0.0, 0.0)),
            None
        );
    }
}
