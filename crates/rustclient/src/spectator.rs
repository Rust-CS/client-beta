//! The spectator's cameras, behaving as the stock Counter-Strike client's:
//! first person, the two chase views and the director's, the death view,
//! free flight and the two map views.
//!
//! Angles here are view angles in degrees, pitch positive looking down.

use crate::{camera::Camera, player_move::Solids, world_trace::Hull};
use glam::Vec3;

/// `cl_chasedist`.
const CHASE_DISTANCE: f32 = 112.0;
/// The director stands a little farther, and half as far again from a body.
const DIRECTOR_DISTANCE: f32 = 128.0;
/// How far the death view backs away, from where, and how fast.
const DEATH_DISTANCE: f32 = 168.0;
const DEATH_START: f32 = 64.0;
const DEATH_SPEED: f32 = 96.0;
/// The director backs away from a new scene at this speed.
const DIRECTOR_SPEED: f32 = 32.0;
/// The camera stops this far off the wall it would enter.
const WALL_GAP: f32 = 4.0;
/// Eyes above the origin: standing, ducked, dead.
const VIEW_HEIGHT: f32 = 17.0;
const DUCK_VIEW_HEIGHT: f32 = 12.0;
const DEAD_VIEW_HEIGHT: f32 = -8.0;
const DEAD_ROLL: f32 = 80.0;
/// How fast the director and the death view turn, degrees a second.
const TURN_SPEED: f32 = 120.0;
/// The free map view's distance at zoom 1, and the chased one's.
const MAP_DISTANCE: f32 = 4096.0;
const MAP_CHASE_DISTANCE: f32 = 1536.0;
const MAP_ZOOM: (f32, f32) = (0.5, 3.0);
/// Zoom and pan of the free map view, a second of a held key.
const ZOOM_SPEED: f32 = 0.6;
const PAN_SPEED: f32 = 720.0;

/// The watched player as the server describes them.
#[derive(Clone, Copy, Debug)]
pub struct Watched {
    pub origin: Vec3,
    /// Entity angles: the pitch is the view's divided by -3.
    pub angles: Vec3,
    pub ducked: bool,
    pub dead: bool,
}

impl Watched {
    fn view_pitch(&self) -> f32 {
        (-3.0 * self.angles.x).clamp(-89.0, 89.0)
    }
}

/// The view from the watched player's eyes.
pub fn in_eye(watched: &Watched) -> Camera {
    let height = if watched.dead {
        DEAD_VIEW_HEIGHT
    } else if watched.ducked {
        DUCK_VIEW_HEIGHT
    } else {
        VIEW_HEIGHT
    };
    Camera {
        origin: watched.origin + Vec3::Z * height,
        pitch: watched.view_pitch(),
        yaw: watched.angles.y.rem_euclid(360.0),
        roll: if watched.dead { DEAD_ROLL } else { 0.0 },
    }
}

/// Backs away from `focus` against the view, stopping short of walls, and
/// says how far it got.
pub fn pull_back(solids: &Solids, focus: Vec3, pitch: f32, yaw: f32, distance: f32) -> (Vec3, f32) {
    let look = Camera {
        origin: focus,
        pitch,
        yaw,
        roll: 0.0,
    };
    let trace = solids.trace(Hull::Point, focus, focus - look.forward() * distance);
    let normal = if trace.hit() {
        trace.normal
    } else {
        Vec3::ZERO
    };
    (trace.end + normal * WALL_GAP, (trace.end - focus).length())
}

/// `from` turned towards `to` at [`TURN_SPEED`], easing into the last
/// degrees.
fn turn_towards(from: (f32, f32), to: (f32, f32), seconds: f32) -> (f32, f32) {
    let axis = |from: f32, to: f32| {
        let delta = wrap(to - from);
        let size = delta.abs();
        if size <= 0.01 {
            return to;
        }
        let slow = TURN_SPEED / 4.0;
        let mut step = TURN_SPEED * seconds;
        if size < slow {
            step *= (size / slow).powi(2);
        }
        if step > size {
            to
        } else {
            from + step.copysign(delta)
        }
    };
    (axis(from.0, to.0), axis(from.1, to.1))
}

/// An angle difference in -180..180.
fn wrap(degrees: f32) -> f32 {
    (degrees + 180.0).rem_euclid(360.0) - 180.0
}

/// The overview's mouse pitch: from 12.5 to 90 degrees down, so that the
/// bottom of the map never shows.
fn map_pitch(mouse: f32) -> f32 {
    51.25 + 38.75 * (mouse / 90.0)
}

/// What the cameras remember between frames.
#[derive(Debug, Default)]
pub struct Spectator {
    /// Mode and target of the last frame.
    key: (i32, u16),
    fresh: bool,
    /// How far the director and death cameras are from their target.
    distance: f32,
    /// Where they last looked.
    angles: (f32, f32),
    /// Where the mouse points, kept apart from the view a camera takes over.
    pub look: (f32, f32),
    /// The view angles the last frame left in the camera.
    shown: Option<(f32, f32)>,
    seconds: Option<f32>,
    /// The free map view: how close, and over which point.
    pub zoom: f32,
    pub pan: Vec3,
    map_ready: bool,
}

impl Spectator {
    /// Starts a frame: takes in how far the mouse turned `camera` since the
    /// last one, notes a change of mode or target, and returns the time gone.
    pub fn begin(&mut self, camera: &Camera, mode: i32, target: u16, seconds: f32) -> f32 {
        match self.shown {
            Some((pitch, yaw)) => {
                self.look.0 = (self.look.0 + camera.pitch - pitch).clamp(-89.0, 89.0);
                self.look.1 = (self.look.1 + wrap(camera.yaw - yaw)).rem_euclid(360.0);
            }
            None => self.look = (camera.pitch, camera.yaw),
        }
        let key = (mode, target);
        self.fresh = self.key != key || self.shown.is_none();
        if self.key.0 != mode {
            self.map_ready = false;
        }
        self.key = key;
        let elapsed = self
            .seconds
            .replace(seconds)
            .map_or(0.0, |last| (seconds - last).clamp(0.0, 0.1));
        if self.fresh {
            self.angles = self.look;
        }
        elapsed
    }

    /// The server turned the view: the mouse starts from there.
    pub fn face(&mut self, camera: &Camera) {
        if self.shown.is_some() {
            self.look = (camera.pitch, camera.yaw);
            self.end(camera);
        }
    }

    pub fn end(&mut self, camera: &Camera) {
        self.shown = Some((camera.pitch, camera.yaw));
    }

    /// Alive again, or gone: the next look starts from the camera.
    pub fn leave(&mut self) {
        *self = Self::default();
    }

    /// Chase view with the mouse's angles, or with `angles`.
    pub fn chase(&self, solids: &Solids, watched: &Watched, angles: Option<(f32, f32)>) -> Camera {
        let (pitch, yaw) = angles.unwrap_or(self.look);
        let focus = watched.origin + Vec3::Z * VIEW_HEIGHT;
        let (origin, _) = pull_back(solids, focus, pitch, yaw, CHASE_DISTANCE);
        Camera {
            origin,
            pitch,
            yaw,
            roll: 0.0,
        }
    }

    /// The locked chase without the director: behind the player, looking a
    /// third as far up or down as they do.
    pub fn locked(&self, solids: &Solids, watched: &Watched) -> Camera {
        let angles = (-watched.angles.x, watched.angles.y.rem_euclid(360.0));
        self.chase(solids, watched, Some(angles))
    }

    /// The director's view of one player: behind and to a side, a little
    /// above, turning smoothly.
    pub fn director(&mut self, solids: &Solids, watched: &Watched, seconds: f32) -> Camera {
        let full = DIRECTOR_DISTANCE * if watched.dead { 1.5 } else { 1.0 };
        self.distance = if self.fresh {
            full
        } else {
            (self.distance + DIRECTOR_SPEED * seconds).min(full)
        };
        let height = if watched.dead { 2.0 } else { VIEW_HEIGHT };
        let wanted = (watched.angles.x + 12.5, watched.angles.y - 22.5);
        self.angles = turn_towards(self.angles, wanted, seconds);
        let (pitch, yaw) = self.angles;
        let focus = watched.origin + Vec3::Z * height;
        let (origin, got) = pull_back(solids, focus, pitch, yaw, self.distance);
        self.distance = got;
        Camera {
            origin,
            pitch,
            yaw: yaw.rem_euclid(360.0),
            roll: 0.0,
        }
    }

    /// One's own death: from the body towards the killer, or down on the
    /// body, backing away.
    pub fn death(
        &mut self,
        solids: &Solids,
        body: Vec3,
        killer: Option<Vec3>,
        seconds: f32,
    ) -> Camera {
        self.distance = if self.fresh {
            DEATH_START
        } else {
            (self.distance + DEATH_SPEED * seconds).min(DEATH_DISTANCE)
        };
        let wanted = killer.map_or((90.0, 0.0), |killer| {
            let to = killer - body;
            (
                (-to.z).atan2(to.truncate().length()).to_degrees(),
                to.y.atan2(to.x).to_degrees(),
            )
        });
        self.angles = turn_towards(self.angles, wanted, seconds);
        let (pitch, yaw) = self.angles;
        let focus = body + Vec3::Z * VIEW_HEIGHT;
        let (origin, got) = pull_back(solids, focus, pitch, yaw, self.distance);
        self.distance = got;
        Camera {
            origin,
            pitch,
            yaw: yaw.rem_euclid(360.0),
            roll: 0.0,
        }
    }

    /// The free map view over the overview's `origin`; `zoom_keys` and
    /// `pan_keys` are -1, 0 or 1.
    pub fn map_free(
        &mut self,
        (origin, zoom): (Vec3, f32),
        zoom_keys: f32,
        pan_keys: f32,
        seconds: f32,
    ) -> Camera {
        if !self.map_ready {
            self.map_ready = true;
            self.pan = origin;
            self.zoom = zoom;
        }
        self.zoom = (self.zoom + zoom_keys * ZOOM_SPEED * seconds).clamp(MAP_ZOOM.0, MAP_ZOOM.1);
        let pitch = map_pitch(self.look.0);
        let yaw = self.look.1;
        let mut view = Camera {
            origin: Vec3::ZERO,
            pitch,
            yaw,
            roll: 0.0,
        };
        self.pan += view.right() * pan_keys * PAN_SPEED * seconds;
        let mut focus = self.pan;
        focus.z *= (90.0 - pitch) / 90.0;
        view.origin = focus - view.forward() * (MAP_DISTANCE / self.zoom.max(0.01));
        view
    }

    /// The map view that follows `target`; `yaw` turns it, the mouse's if
    /// `None`.
    pub fn map_chase(&self, target: Vec3, director_yaw: Option<f32>) -> Camera {
        let (pitch, yaw) = match director_yaw {
            Some(yaw) => (45.0, yaw),
            None => (map_pitch(self.look.0), self.look.1),
        };
        let mut view = Camera {
            origin: Vec3::ZERO,
            pitch,
            yaw,
            roll: 0.0,
        };
        let mut focus = target;
        focus.z *= (90.0 - pitch) / 90.0;
        view.origin = focus - view.forward() * MAP_CHASE_DISTANCE;
        view
    }
}

/// The observer's choices on an HLTV proxy, which the game server cannot
/// make there: the client keeps them itself.
#[derive(Debug)]
pub struct Hltv {
    pub mode: i32,
    pub target: u16,
    /// Where the free camera is, and how fast it flies.
    pub origin: Vec3,
    pub velocity: Vec3,
    /// The last user command flown.
    pub sequence: u32,
    /// The living players by entity number, with their names.
    pub players: Vec<(u16, String)>,
}

impl Default for Hltv {
    fn default() -> Self {
        Self {
            mode: 1,
            target: 0,
            origin: Vec3::ZERO,
            velocity: Vec3::ZERO,
            sequence: 0,
            players: Vec::new(),
        }
    }
}

impl Hltv {
    /// Takes who is alive; a target that is gone passes to the next one.
    pub fn set_players(&mut self, mut players: Vec<(u16, String)>) {
        players.sort_by_key(|&(number, _)| number);
        self.players = players;
        if !self
            .players
            .iter()
            .any(|&(number, _)| number == self.target)
        {
            self.follow_next(false);
        }
    }

    fn follow_next(&mut self, back: bool) {
        let numbers = self.players.iter().map(|&(number, _)| number);
        let next = if back {
            let mut lower = numbers.clone().filter(|&number| number < self.target);
            lower.next_back().or_else(|| numbers.clone().next_back())
        } else {
            let mut higher = numbers.clone().filter(|&number| number > self.target);
            higher.next().or_else(|| numbers.clone().next())
        };
        if let Some(number) = next {
            self.target = number;
        }
    }

    /// Carries out a spectator command; false for any other.
    pub fn command(&mut self, line: &str) -> bool {
        let (name, argument) = line.split_once(' ').unwrap_or((line, ""));
        let argument = argument.trim().trim_matches('"');
        match name {
            "specmode" => {
                if let Ok(mode @ 1..=6) = argument.parse() {
                    self.mode = mode;
                }
            }
            "follownext" => self.follow_next(argument == "1"),
            "follow" => {
                if let Some(&(number, _)) = self
                    .players
                    .iter()
                    .find(|(_, name)| name.eq_ignore_ascii_case(argument))
                {
                    self.target = number;
                }
            }
            // The director runs here as it is.
            "spec_set_ad" => {}
            _ => return false,
        }
        true
    }
}

/// What free flight takes from the server's movement settings.
#[derive(Clone, Copy, Debug)]
pub struct FlightVars {
    pub friction: f32,
    pub stop_speed: f32,
    pub accelerate: f32,
    pub max_speed: f32,
}

/// One command of free flight (`PM_SpectatorMove`): through walls, with
/// half as much friction again as walking.
pub fn fly(
    origin: Vec3,
    velocity: Vec3,
    (pitch, yaw): (f32, f32),
    (forward, side): (f32, f32),
    vars: &FlightVars,
    seconds: f32,
) -> (Vec3, Vec3) {
    let mut velocity = velocity;
    let speed = velocity.length();
    if speed < 1.0 {
        velocity = Vec3::ZERO;
    } else {
        let drop = speed.max(vars.stop_speed) * vars.friction * 1.5 * seconds;
        velocity *= (speed - drop).max(0.0) / speed;
    }
    let look = Camera {
        origin,
        pitch,
        yaw,
        roll: 0.0,
    };
    let wish = look.forward() * forward + look.right() * side;
    let direction = wish.normalize_or_zero();
    let wish_speed = wish.length().min(vars.max_speed);
    let add = wish_speed - velocity.dot(direction);
    // As the engine does it, no speed to add also means no movement.
    if add <= 0.0 {
        return (origin, velocity);
    }
    velocity += direction * (vars.accelerate * seconds * wish_speed).min(add);
    (origin + velocity * seconds, velocity)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watched() -> Watched {
        Watched {
            origin: Vec3::new(100.0, 200.0, 40.0),
            angles: Vec3::new(-10.0, 90.0, 0.0),
            ducked: false,
            dead: false,
        }
    }

    #[test]
    fn hltv_keeps_its_own_target_and_mode() {
        let mut hltv = Hltv::default();
        hltv.set_players(vec![(5, "Bob".into()), (2, "Ann".into())]);
        assert_eq!(hltv.target, 2);
        assert!(hltv.command("follownext 0"));
        assert_eq!(hltv.target, 5);
        hltv.command("follownext 0");
        assert_eq!(hltv.target, 2);
        hltv.command("follownext 1");
        assert_eq!(hltv.target, 5);
        hltv.command("follow \"ann\"");
        hltv.command("specmode 4");
        assert_eq!((hltv.target, hltv.mode), (2, 4));
        hltv.set_players(vec![(5, "Bob".into())]);
        assert_eq!(hltv.target, 5);
        assert!(!hltv.command("say hi"));
    }

    #[test]
    fn eyes_follow_the_stance() {
        let view = in_eye(&watched());
        assert_eq!(view.origin.z, 57.0);
        assert_eq!((view.pitch, view.yaw, view.roll), (30.0, 90.0, 0.0));
        let ducked = in_eye(&Watched {
            ducked: true,
            ..watched()
        });
        assert_eq!(ducked.origin.z, 52.0);
        let dead = in_eye(&Watched {
            dead: true,
            ..watched()
        });
        assert_eq!((dead.origin.z, dead.roll), (32.0, 80.0));
    }

    #[test]
    fn the_mouse_survives_a_camera_that_takes_the_view() {
        let mut spectator = Spectator::default();
        let mut camera = Camera {
            origin: Vec3::ZERO,
            pitch: 5.0,
            yaw: 40.0,
            roll: 0.0,
        };
        spectator.begin(&camera, 4, 3, 0.0);
        camera.pitch = 30.0;
        camera.yaw = 200.0;
        spectator.end(&camera);
        camera.yaw += 10.0;
        spectator.begin(&camera, 2, 3, 0.1);
        assert_eq!(spectator.look, (5.0, 50.0));
    }

    #[test]
    fn turning_takes_the_short_way_and_arrives() {
        let (_, yaw) = turn_towards((0.0, 350.0), (0.0, 30.0), 0.1);
        assert!((yaw - 362.0).abs() < 0.01, "{yaw}");
        assert_eq!(turn_towards((0.0, 0.0), (0.0, 90.0), 1.0).1, 90.0);
    }

    #[test]
    fn the_free_map_zooms_within_its_limits() {
        let mut spectator = Spectator::default();
        spectator.look = (90.0, 0.0);
        let map = (Vec3::new(10.0, 20.0, -192.0), 1.5);
        let view = spectator.map_free(map, 0.0, 0.0, 0.1);
        assert_eq!(view.pitch, 90.0);
        assert!((view.origin.z - 4096.0 / 1.5).abs() < 0.1);
        spectator.map_free(map, 1.0, 0.0, 100.0);
        assert_eq!(spectator.zoom, 3.0);
    }

    #[test]
    fn flight_speeds_up_and_stops() {
        let vars = FlightVars {
            friction: 4.0,
            stop_speed: 75.0,
            accelerate: 5.0,
            max_speed: 500.0,
        };
        let (mut origin, mut velocity) = (Vec3::ZERO, Vec3::ZERO);
        for _ in 0..200 {
            (origin, velocity) = fly(origin, velocity, (0.0, 0.0), (400.0, 0.0), &vars, 0.01);
        }
        assert!(
            origin.x > 300.0 && velocity.x > 200.0,
            "{origin} {velocity}"
        );
        for _ in 0..200 {
            (origin, velocity) = fly(origin, velocity, (0.0, 0.0), (0.0, 0.0), &vars, 0.01);
        }
        assert_eq!(velocity, Vec3::ZERO);
    }
}
