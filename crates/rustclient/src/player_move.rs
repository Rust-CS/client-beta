//! Player movement as the shared `pm_shared` code of Half-Life and
//! Counter-Strike moves a walking player: gravity, friction, ground and
//! air acceleration, sliding along walls, climbing steps, jumping and
//! ducking, all against the clipping hulls of the world.

use glam::Vec3;

use crate::world_trace::{Hull, Trace, WorldTrace};

/// The movement variables of a stock Counter-Strike server.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoveVars {
    pub gravity: f32,
    pub friction: f32,
    pub stop_speed: f32,
    pub accelerate: f32,
    pub air_accelerate: f32,
    pub max_velocity: f32,
    pub step_size: f32,
}

impl Default for MoveVars {
    fn default() -> Self {
        MoveVars {
            gravity: 800.0,
            friction: 4.0,
            stop_speed: 75.0,
            accelerate: 5.0,
            air_accelerate: 10.0,
            max_velocity: 2000.0,
            step_size: 18.0,
        }
    }
}

/// `VEC_VIEW` and `VEC_DUCK_VIEW`: the eyes above the origin.
pub const VIEW_HEIGHT: f32 = 17.0;
pub const DUCK_VIEW_HEIGHT: f32 = 12.0;
/// How far the origin moves when the hull changes: the difference of the
/// standing and ducked hulls' bottoms.
const DUCK_HULL_SHIFT: f32 = 18.0;
/// A surface at least this level is ground.
const GROUND_NORMAL: f32 = 0.7;
/// Rising faster than this leaves the ground.
const LEAVE_GROUND_SPEED: f32 = 180.0;
/// The speed of a jump of 45 units: sqrt(2 * 800 * 45).
const JUMP_SPEED: f32 = 268.328_16;
/// `PLAYER_DUCKING_MULTIPLIER`.
const DUCK_SPEED_SCALE: f32 = 0.333;
/// `cl_movespeedkey`: the share of speed kept while walking.
const WALK_SPEED_SCALE: f32 = 0.52;
/// Air acceleration is aimed at no more than this speed.
const AIR_WISH_SPEED: f32 = 30.0;
/// The view moves to its new height at this many units a second.
const VIEW_HEIGHT_SPEED: f32 = 5.0 / 0.4 * 2.0;
const MAX_CLIP_PLANES: usize = 5;
const MAX_BUMPS: usize = 4;
/// Movement runs in steps no longer than this, as at 100 frames a second.
const MAX_STEP: f32 = 0.01;

/// What the player asks for in a frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MoveInput {
    /// -1..=1 backwards to forwards.
    pub forward: f32,
    /// -1..=1 left to right.
    pub side: f32,
    pub jump: bool,
    pub duck: bool,
    pub walk: bool,
}

/// What the world is made of for movement: the world and the solid
/// brush models placed in it.
pub struct Solids<'a> {
    pub world: &'a WorldTrace,
    /// Brush models by model index and origin.
    pub brushes: Vec<(usize, Vec3)>,
}

impl Solids<'_> {
    /// The trace that stops first among everything solid.
    pub fn trace(&self, hull: Hull, start: Vec3, end: Vec3) -> Trace {
        let mut best = self.world.trace_hull(hull, start, end);
        for &(model, origin) in &self.brushes {
            let trace = self.world.trace_model(model, hull, origin, start, end);
            if trace.all_solid || trace.start_solid || trace.fraction < best.fraction {
                let keep_solid = best.start_solid;
                best = Trace {
                    start_solid: trace.start_solid || keep_solid,
                    ..trace
                };
            }
        }
        best
    }

    fn is_solid(&self, hull: Hull, point: Vec3) -> bool {
        self.trace(hull, point, point).start_solid
    }
}

/// A walking player.
#[derive(Debug, Clone, PartialEq)]
pub struct Player {
    /// The center of its box.
    pub origin: Vec3,
    pub velocity: Vec3,
    pub on_ground: bool,
    pub ducked: bool,
    /// The eyes above the origin, moving to the height of the stance.
    pub view_height: f32,
    /// The jump key was down last frame: holding it does not jump again.
    jump_held: bool,
    pub max_speed: f32,
}

impl Player {
    /// A player standing with its feet at `feet`.
    pub fn standing_at(feet: Vec3) -> Self {
        Player {
            origin: feet + Vec3::new(0.0, 0.0, 36.0),
            velocity: Vec3::ZERO,
            on_ground: false,
            ducked: false,
            view_height: VIEW_HEIGHT,
            jump_held: false,
            max_speed: 250.0,
        }
    }

    pub fn eyes(&self) -> Vec3 {
        self.origin + Vec3::new(0.0, 0.0, self.view_height)
    }

    fn hull(&self) -> Hull {
        if self.ducked {
            Hull::Ducked
        } else {
            Hull::Standing
        }
    }

    /// Moves the player through `seconds` looking along `yaw`.
    pub fn advance(
        &mut self,
        solids: &Solids,
        vars: &MoveVars,
        yaw: f32,
        input: MoveInput,
        seconds: f32,
    ) {
        let mut left = seconds.min(0.25);
        while left > 0.0 {
            let step = left.min(MAX_STEP);
            self.step(solids, vars, yaw, input, step);
            left -= step;
        }
    }

    /// `PM_PlayerMove` for a walking player out of water.
    fn step(
        &mut self,
        solids: &Solids,
        vars: &MoveVars,
        yaw: f32,
        input: MoveInput,
        frame_time: f32,
    ) {
        self.categorize(solids);
        self.duck(solids, input.duck);

        let target = if self.ducked {
            DUCK_VIEW_HEIGHT
        } else {
            VIEW_HEIGHT
        };
        let change = VIEW_HEIGHT_SPEED * frame_time;
        self.view_height += (target - self.view_height).clamp(-change, change);

        // Half the gravity before the move and half after it is exact for
        // steady acceleration.
        if !self.on_ground {
            self.velocity.z -= vars.gravity * 0.5 * frame_time;
        }
        if input.jump {
            self.jump();
        } else {
            self.jump_held = false;
        }
        if self.on_ground {
            self.velocity.z = 0.0;
            self.friction(vars, frame_time);
        }
        self.clamp_velocity(vars);

        let (wish_direction, wish_speed) = self.wish(yaw, input);
        if self.on_ground {
            self.walk(solids, vars, wish_direction, wish_speed, frame_time);
        } else {
            self.air(solids, vars, wish_direction, wish_speed, frame_time);
        }

        self.categorize(solids);
        self.clamp_velocity(vars);
        if !self.on_ground {
            self.velocity.z -= vars.gravity * 0.5 * frame_time;
        } else {
            self.velocity.z = 0.0;
        }
    }

    /// The direction and speed the keys ask for, flat on the ground.
    fn wish(&self, yaw: f32, input: MoveInput) -> (Vec3, f32) {
        let (sin, cos) = yaw.to_radians().sin_cos();
        let forward = Vec3::new(cos, sin, 0.0);
        let right = Vec3::new(sin, -cos, 0.0);
        let mut speed = self.max_speed;
        if input.walk {
            speed *= WALK_SPEED_SCALE;
        }
        if self.ducked {
            speed *= DUCK_SPEED_SCALE;
        }
        let wish = (forward * input.forward + right * input.side) * speed;
        let length = wish.length();
        if length < 1e-4 {
            return (Vec3::ZERO, 0.0);
        }
        (wish / length, length.min(speed))
    }

    /// `PM_CategorizePosition`: stands on what lies just below, unless
    /// rising fast.
    fn categorize(&mut self, solids: &Solids) {
        if self.velocity.z > LEAVE_GROUND_SPEED {
            self.on_ground = false;
            return;
        }
        let below = self.origin - Vec3::new(0.0, 0.0, 2.0);
        let trace = solids.trace(self.hull(), self.origin, below);
        self.on_ground = trace.hit() && trace.normal.z >= GROUND_NORMAL;
        if self.on_ground && !trace.start_solid && !trace.all_solid {
            self.origin = trace.end;
        }
    }

    /// `PM_Duck`, at once: the hull shrinks around the feet on the
    /// ground, around the head in the air, and grows back where there is
    /// room.
    fn duck(&mut self, solids: &Solids, wants: bool) {
        let shift = Vec3::new(0.0, 0.0, DUCK_HULL_SHIFT);
        if wants && !self.ducked {
            if self.on_ground {
                self.origin -= shift;
            }
            self.ducked = true;
        } else if !wants && self.ducked {
            let standing = if self.on_ground {
                self.origin + shift
            } else {
                self.origin
            };
            if !solids.is_solid(Hull::Standing, standing) {
                self.origin = standing;
                self.ducked = false;
            }
        }
    }

    /// `PM_Jump`: once a press, from the ground.
    fn jump(&mut self) {
        if !self.on_ground || self.jump_held {
            return;
        }
        self.jump_held = true;
        self.on_ground = false;
        self.velocity.z = JUMP_SPEED;
    }

    /// `PM_Friction`: slows down, slow movement stopping faster.
    fn friction(&mut self, vars: &MoveVars, frame_time: f32) {
        let speed = self.velocity.length();
        if speed < 0.1 {
            return;
        }
        let control = speed.max(vars.stop_speed);
        let drop = control * vars.friction * frame_time;
        self.velocity *= (speed - drop).max(0.0) / speed;
    }

    fn clamp_velocity(&mut self, vars: &MoveVars) {
        self.velocity = self.velocity.clamp(
            Vec3::splat(-vars.max_velocity),
            Vec3::splat(vars.max_velocity),
        );
    }

    /// `PM_Accelerate`.
    fn accelerate(&mut self, direction: Vec3, wish_speed: f32, accelerate: f32, frame_time: f32) {
        let add = wish_speed - self.velocity.dot(direction);
        if add <= 0.0 {
            return;
        }
        let speed = (accelerate * frame_time * wish_speed).min(add);
        self.velocity += direction * speed;
    }

    /// `PM_WalkMove`: accelerates along the ground and moves, stepping up
    /// what is low enough.
    fn walk(
        &mut self,
        solids: &Solids,
        vars: &MoveVars,
        direction: Vec3,
        wish_speed: f32,
        frame_time: f32,
    ) {
        self.velocity.z = 0.0;
        self.accelerate(direction, wish_speed, vars.accelerate, frame_time);
        self.velocity.z = 0.0;
        if self.velocity.length() < 1.0 {
            self.velocity = Vec3::ZERO;
            return;
        }

        let hull = self.hull();
        let destination = self.origin + self.velocity * frame_time;
        let trace = solids.trace(hull, self.origin, destination);
        if !trace.hit() {
            self.origin = trace.end;
            return;
        }

        // `PM_StepMove`: slide along the floor, or step up, across and
        // down again, and keep whichever got farther.
        let original = self.origin;
        let original_velocity = self.velocity;
        self.fly(solids, frame_time);
        let down = self.origin;
        let down_velocity = self.velocity;

        self.origin = original;
        self.velocity = original_velocity;
        let up = Vec3::new(0.0, 0.0, vars.step_size);
        let trace = solids.trace(hull, self.origin, self.origin + up);
        if !trace.start_solid && !trace.all_solid {
            self.origin = trace.end;
        }
        self.fly(solids, frame_time);
        let trace = solids.trace(hull, self.origin, self.origin - up);
        if trace.normal.z < GROUND_NORMAL && trace.hit() {
            self.origin = down;
            self.velocity = down_velocity;
            return;
        }
        if !trace.start_solid && !trace.all_solid {
            self.origin = trace.end;
        }

        let flat = |point: Vec3| (point - original).truncate().length_squared();
        if flat(down) > flat(self.origin) {
            self.origin = down;
            self.velocity = down_velocity;
        } else {
            self.velocity.z = down_velocity.z;
        }
    }

    /// `PM_AirMove`: steers a little towards the keys and flies.
    fn air(
        &mut self,
        solids: &Solids,
        vars: &MoveVars,
        direction: Vec3,
        wish_speed: f32,
        frame_time: f32,
    ) {
        let add = wish_speed.min(AIR_WISH_SPEED) - self.velocity.dot(direction);
        if add > 0.0 {
            let speed = (vars.air_accelerate * wish_speed * frame_time).min(add);
            self.velocity += direction * speed;
        }
        self.fly(solids, frame_time);
    }

    /// `PM_FlyMove`: moves on, sliding along what it hits.
    fn fly(&mut self, solids: &Solids, frame_time: f32) {
        let hull = self.hull();
        let primal = self.velocity;
        let mut original = self.velocity;
        let mut planes: Vec<Vec3> = Vec::with_capacity(MAX_CLIP_PLANES);
        let mut time_left = frame_time;
        let mut moved = false;

        for _ in 0..MAX_BUMPS {
            if self.velocity == Vec3::ZERO {
                break;
            }
            let end = self.origin + self.velocity * time_left;
            let trace = solids.trace(hull, self.origin, end);
            if trace.all_solid {
                self.velocity = Vec3::ZERO;
                return;
            }
            if trace.fraction > 0.0 {
                self.origin = trace.end;
                original = self.velocity;
                planes.clear();
                moved = true;
            }
            if !trace.hit() {
                return;
            }

            time_left -= time_left * trace.fraction;
            if planes.len() >= MAX_CLIP_PLANES {
                self.velocity = Vec3::ZERO;
                break;
            }
            planes.push(trace.normal);

            if !self.on_ground {
                // In the air every plane deflects the motion in turn.
                for &plane in &planes {
                    original = clip_velocity(original, plane, 1.0);
                }
                self.velocity = original;
            } else {
                // Find a direction that leaves every plane, or run along
                // the crease of two.
                let mut found = false;
                for (index, &plane) in planes.iter().enumerate() {
                    let velocity = clip_velocity(original, plane, 1.0);
                    let leaves_all = planes
                        .iter()
                        .enumerate()
                        .all(|(other, &next)| other == index || velocity.dot(next) >= 0.0);
                    if leaves_all {
                        self.velocity = velocity;
                        found = true;
                        break;
                    }
                }
                if !found {
                    if planes.len() != 2 {
                        self.velocity = Vec3::ZERO;
                        break;
                    }
                    let crease = planes[0].cross(planes[1]);
                    self.velocity = crease * crease.dot(self.velocity);
                }
                if self.velocity.dot(primal) <= 0.0 {
                    self.velocity = Vec3::ZERO;
                    break;
                }
            }
        }
        if !moved {
            self.velocity = Vec3::ZERO;
        }
    }
}

/// `PM_ClipVelocity`: the motion with its part into the plane removed,
/// and `overbounce` more taken off to push away.
fn clip_velocity(velocity: Vec3, normal: Vec3, overbounce: f32) -> Vec3 {
    let back_off = velocity.dot(normal) * overbounce;
    (velocity - normal * back_off).map(|axis| if axis.abs() < 0.1 { 0.0 } else { axis })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_trace::tests::floor;

    fn run(player: &mut Player, world: &WorldTrace, input: MoveInput, seconds: f32) {
        let solids = Solids {
            world,
            brushes: Vec::new(),
        };
        let mut left = seconds;
        while left > 0.0 {
            player.advance(&solids, &MoveVars::default(), 0.0, input, 0.01);
            left -= 0.01;
        }
    }

    #[test]
    fn players_fall_to_the_floor_and_stand() {
        let world = floor();
        let mut player = Player::standing_at(Vec3::new(0.0, 0.0, 100.0));
        run(&mut player, &world, MoveInput::default(), 2.0);
        assert!(player.on_ground);
        assert!(player.origin.z > 36.0 && player.origin.z < 37.0);
        assert_eq!(player.velocity, Vec3::ZERO);
    }

    #[test]
    fn walking_reaches_the_maximum_speed() {
        let world = floor();
        let mut player = Player::standing_at(Vec3::ZERO);
        let forward = MoveInput {
            forward: 1.0,
            ..MoveInput::default()
        };
        run(&mut player, &world, forward, 2.0);
        assert!(
            (player.velocity.x - 250.0).abs() < 1.0,
            "{}",
            player.velocity
        );
        assert!(player.velocity.y.abs() < 1e-3);
    }

    #[test]
    fn jumps_rise_about_45_units() {
        let world = floor();
        let mut player = Player::standing_at(Vec3::ZERO);
        run(&mut player, &world, MoveInput::default(), 0.1);
        let ground = player.origin.z;
        let jump = MoveInput {
            jump: true,
            ..MoveInput::default()
        };
        let mut peak = ground;
        for _ in 0..60 {
            run(&mut player, &world, jump, 0.01);
            peak = peak.max(player.origin.z);
        }
        assert!((peak - ground - 45.0).abs() < 2.0, "{}", peak - ground);
    }

    #[test]
    fn ducking_lowers_the_box_and_slows_down() {
        let world = floor();
        let mut player = Player::standing_at(Vec3::ZERO);
        run(&mut player, &world, MoveInput::default(), 0.1);
        let standing = player.origin.z;
        let duck = MoveInput {
            duck: true,
            forward: 1.0,
            ..MoveInput::default()
        };
        run(&mut player, &world, duck, 2.0);
        assert!(player.ducked);
        assert!((standing - player.origin.z - DUCK_HULL_SHIFT).abs() < 0.5);
        assert!(player.velocity.x < 250.0 * DUCK_SPEED_SCALE + 1.0);
    }

    /// Walks around a real map given by `RUSTCLIENT_MAP`; run by hand.
    #[test]
    #[ignore]
    fn walks_a_real_map() {
        let path = std::env::var("RUSTCLIENT_MAP").unwrap();
        let data = std::fs::read(path).unwrap();
        let map = bsp::Bsp::parse(&data).unwrap();
        let world = WorldTrace::build(&map).unwrap();
        let entities = bsp::parse_entities(&map.entities_text());
        let spawn = entities
            .iter()
            .find(|entity| entity.class_name() == Some("info_player_start"))
            .unwrap();
        let origin = Vec3::from_array(spawn.origin().unwrap());
        let mut player = Player::standing_at(origin - Vec3::Z * 36.0);
        let solids = Solids {
            world: &world,
            brushes: Vec::new(),
        };
        let vars = MoveVars::default();
        for (yaw, seconds) in [
            (0.0, 0.5),
            (0.0, 3.0),
            (90.0, 3.0),
            (180.0, 3.0),
            (270.0, 3.0),
        ] {
            let input = MoveInput {
                forward: 1.0,
                ..MoveInput::default()
            };
            let mut left: f32 = seconds;
            while left > 0.0 {
                player.advance(&solids, &vars, yaw, input, 0.016);
                left -= 0.016;
            }
            println!(
                "yaw {yaw}: origin {} velocity {} ground {}",
                player.origin, player.velocity, player.on_ground
            );
        }
    }
}
