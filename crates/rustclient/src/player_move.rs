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
    pub edge_friction: f32,
    pub water_friction: f32,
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
            edge_friction: 2.0,
            water_friction: 1.0,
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
/// `WJ_HEIGHT`: how high up the wall in front is felt for.
const WATER_JUMP_HEIGHT: f32 = 8.0;
const MOVETYPE_WALK: i32 = 3;
const MOVETYPE_NOCLIP: i32 = 8;
const DUCK_TIME: f32 = 0.4;
const MAX_CLIP_PLANES: usize = 10;
const MAX_BUMPS: usize = 8;
/// Cap on brush physents collected for movement (≥2× stock).
pub const MAX_PHYSENT_BRUSHES: usize = 1200;
/// Cap on other-player AABB physents (≥2× stock clients).
pub const MAX_PHYSENT_PLAYERS: usize = 128;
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
    /// Brush models: (model, origin, angles). Angles enable Xash-style
    /// inverse-transform traces for rotating doors/plats.
    pub brushes: Vec<(usize, Vec3, Vec3)>,
    pub ladders: Vec<(usize, Vec3, Vec3)>,
    pub water: Vec<(usize, Vec3)>,
    pub friction_volumes: Vec<(usize, Vec3, f32)>,
    /// Movers: (model, origin, angles, push velocity).
    pub movers: Vec<(usize, Vec3, Vec3, Vec3)>,
    /// Other players as AABB physents: (origin, ducked).
    pub players: Vec<(Vec3, bool)>,
    /// Entities solid as their box (`SOLID_BBOX`, `SOLID_SLIDEBOX`), as
    /// plugins make them: (mins, maxs) in the world.
    pub boxes: Vec<(Vec3, Vec3)>,
}

impl Solids<'_> {
    /// The trace that stops first among everything solid.
    pub fn trace(&self, hull: Hull, start: Vec3, end: Vec3) -> Trace {
        let mut best = self.world.trace_hull(hull, start, end);
        for &(model, origin, angles) in &self.brushes {
            let trace = self
                .world
                .trace_model_oriented(model, hull, origin, angles, start, end);
            if trace.all_solid || trace.start_solid || trace.fraction < best.fraction {
                let keep_solid = best.start_solid;
                best = Trace {
                    start_solid: trace.start_solid || keep_solid,
                    ..trace
                };
            }
        }
        let players = self.players.iter().map(|&(origin, ducked)| {
            let half = Vec3::new(16.0, 16.0, if ducked { 18.0 } else { 36.0 });
            (origin - half, origin + half)
        });
        for (mins, maxs) in players.chain(self.boxes.iter().copied()) {
            let trace = self.world.trace_box(mins, maxs, hull, start, end);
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

    pub fn liquid(&self, point: Vec3) -> Option<i32> {
        let contents = self.world.point_contents(point);
        match contents {
            bsp::contents::LAVA..=bsp::contents::WATER => Some(contents),
            -14..=-9 => Some(bsp::contents::WATER),
            // A water entity's leaves say water, not solid: as the engine's
            // `SV_LinkContents`, anything but empty is inside it.
            bsp::contents::EMPTY => self
                .water
                .iter()
                .map(|&(model, origin)| self.world.model_point_contents(model, origin, point))
                .find(|&inside| inside != bsp::contents::EMPTY)
                .map(|inside| match inside {
                    bsp::contents::SLIME | bsp::contents::LAVA => inside,
                    _ => bsp::contents::WATER,
                }),
            _ => None,
        }
    }

    fn ground_motion(&self, hull: Hull, point: Vec3) -> Vec3 {
        let end = point - Vec3::Z * 2.0;
        let ground = self.trace(hull, point, end);
        self.movers
            .iter()
            .find_map(|&(model, origin, angles, velocity)| {
                let hit = self
                    .world
                    .trace_model_oriented(model, hull, origin, angles, point, end);
                (hit.hit() && hit.normal.z >= GROUND_NORMAL && hit.fraction == ground.fraction)
                    .then_some(velocity)
            })
            .unwrap_or(Vec3::ZERO)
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
    pub surface_friction: f32,
    pub fall_speed: f32,
    pub landed: f32,
    pub jumped: bool,
    pub water_level: u8,
    duck_time: f32,
    /// `bInDuck`: going down, the box not yet lowered.
    in_duck: bool,
    pub stamina: f32,
    water_jump: f32,
    /// The push towards the ledge while jumping out of water. The server
    /// keeps its own and does not send it.
    pub water_jump_push: Vec3,
    pub ladder: bool,
    /// The server's `movetype`, walking unless a plugin or an admin set it.
    pub move_type: i32,
    /// `pev->gravity`: this player's share of the server's gravity.
    pub gravity: f32,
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
            surface_friction: 1.0,
            fall_speed: 0.0,
            landed: 0.0,
            jumped: false,
            water_level: 0,
            duck_time: 0.0,
            in_duck: false,
            stamina: 0.0,
            water_jump: 0.0,
            water_jump_push: Vec3::ZERO,
            ladder: false,
            move_type: MOVETYPE_WALK,
            gravity: 1.0,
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

    /// Moves the player through `seconds` at the given yaw and pitch.
    pub fn advance(
        &mut self,
        solids: &Solids,
        vars: &MoveVars,
        angles: (f32, f32),
        input: MoveInput,
        seconds: f32,
    ) {
        self.jumped = false;
        self.landed = 0.0;
        let mut left = seconds.min(0.25);
        while left > 0.0 {
            let step = left.min(MAX_STEP);
            self.step(solids, vars, angles, input, step);
            left -= step;
        }
    }

    pub fn from_server(data: &protocol::state::Fields, jump_held: bool) -> Self {
        let mut player = Self::standing_at(Vec3::ZERO);
        player.origin = Vec3::from_array(data.vec3("origin"));
        player.velocity = Vec3::from_array(data.vec3("velocity"));
        let flags = data.i32("flags");
        player.on_ground = flags & (1 << 9) != 0;
        player.ducked = flags & (1 << 14) != 0;
        player.view_height = data.f32("view_ofs[2]");
        player.max_speed = data.f32("maxspeed");
        player.stamina = data.f32("fuser2");
        player.water_jump = data.f32("waterjumptime") * 0.001;
        if player.water_jump > 0.0 {
            player.water_jump_push = player.velocity.with_z(0.0);
        }
        player.jump_held = jump_held;
        if data.i32("bInDuck") != 0 {
            player.in_duck = true;
            player.duck_time = (1000.0 - data.f32("flDuckTime")) * 0.001;
        }
        player
    }

    pub fn command(
        &mut self,
        solids: &Solids,
        vars: &MoveVars,
        input: crate::live::Input,
        msec: u8,
    ) {
        use crate::live::button;
        let axes = glam::Vec2::new(input.forward, input.side);
        let scale = axes.length().max(self.max_speed).max(1.0);
        self.jumped = false;
        self.landed = 0.0;
        let movement = MoveInput {
            forward: axes.x / scale,
            side: axes.y / scale,
            jump: input.buttons & button::JUMP != 0,
            duck: input.buttons & button::DUCK != 0,
            walk: false,
        };
        let angles = (input.angles.y, input.angles.x);
        // The server runs commands longer than 50 ms in two equal halves.
        let steps = if msec > 50 { 2 } else { 1 };
        let dt = f32::from(msec / steps) * 0.001;
        for _ in 0..steps {
            self.step(solids, vars, angles, movement, dt);
        }
    }

    fn step(
        &mut self,
        solids: &Solids,
        vars: &MoveVars,
        angles: (f32, f32),
        input: MoveInput,
        frame_time: f32,
    ) {
        let (yaw, pitch) = angles;
        let vars = &MoveVars {
            gravity: vars.gravity * self.gravity,
            ..*vars
        };
        self.stamina = (self.stamina - frame_time * 1000.0).max(0.0);
        self.categorize(solids);
        for &(model, origin, friction) in &solids.friction_volumes {
            if solids
                .world
                .model_contains(model, self.hull(), origin, self.origin)
            {
                self.surface_friction = friction;
            }
        }
        let ground_motion = if self.on_ground {
            solids.ground_motion(self.hull(), self.origin)
        } else {
            Vec3::ZERO
        };
        let duck_speed = self.ducked || self.in_duck || input.duck;
        self.duck(solids, input.duck, frame_time);
        let (sin, cos) = yaw.to_radians().sin_cos();
        let (sp, cp) = pitch.to_radians().sin_cos();
        let flat = Vec3::new(cos, sin, 0.0);
        let forward = flat * cp - Vec3::Z * sp;
        let right = Vec3::new(sin, -cos, 0.0);
        if !input.jump {
            self.jump_held = false;
        }
        if self.move_type == MOVETYPE_NOCLIP {
            // `PM_NoClip`: straight where the keys point, through anything.
            let wish = (forward * input.forward + right * input.side) * self.max_speed;
            self.origin += wish * frame_time;
            self.velocity = Vec3::ZERO;
            self.on_ground = false;
            self.fall_speed = 0.0;
            return;
        }
        if self.climb(solids, forward, right, input, frame_time) {
            return;
        }
        // `PM_WaterJump`: no gravity until out of the water or standing,
        // and pushed at the ledge all the way, or its wall would stop it.
        if self.water_jump > 0.0 {
            self.water_jump = (self.water_jump - frame_time).max(0.0);
            if self.water_level == 0 {
                self.water_jump = 0.0;
            }
            self.velocity.x = self.water_jump_push.x;
            self.velocity.y = self.water_jump_push.y;
            self.fly(solids, frame_time);
            self.categorize(solids);
            return;
        }
        if self.water_level >= 2 {
            if self.water_level == 2 {
                self.start_water_jump(solids, flat);
            }
            // `PM_Duck` slows the keys down in water as on land.
            let slow = if duck_speed { DUCK_SPEED_SCALE } else { 1.0 };
            let direction = (forward * input.forward + right * input.side) * slow;
            self.swim(solids, vars, direction, input.jump, frame_time);
            return;
        }

        // Half the gravity before the move and half after it is exact for
        // steady acceleration.
        if !self.on_ground {
            self.velocity.z -= vars.gravity * 0.5 * frame_time;
        }
        if input.jump {
            if self.jump() {
                self.velocity.z -= vars.gravity * 0.5 * frame_time;
            }
            self.jump_held = true;
        } else {
            self.jump_held = false;
        }
        if self.on_ground {
            self.velocity.z = 0.0;
            self.friction(solids, vars, frame_time);
        }
        self.clamp_velocity(vars);
        if !self.on_ground {
            self.fall_speed = self.fall_speed.max(-self.velocity.z);
        }

        let (wish_direction, wish_speed) = self.wish(yaw, input);
        let wish_speed = wish_speed * if duck_speed { DUCK_SPEED_SCALE } else { 1.0 };
        if self.on_ground {
            self.walk(solids, vars, wish_direction, wish_speed, frame_time);
        } else {
            self.air(solids, vars, wish_direction, wish_speed, frame_time);
        }

        if ground_motion != Vec3::ZERO {
            let end = self.origin + ground_motion * frame_time;
            self.origin = solids.trace(self.hull(), self.origin, end).end;
        }
        self.categorize(solids);
        self.clamp_velocity(vars);
        if !self.on_ground {
            if self.water_level < 2 {
                self.velocity.z -= vars.gravity * 0.5 * frame_time;
            }
        } else {
            self.velocity.z = 0.0;
            self.landed = self.landed.max(self.fall_speed);
            self.fall_speed = 0.0;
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
        let feet = self.feet();
        self.water_level = if solids.liquid(feet).is_none() {
            0
        } else if solids.liquid(self.origin).is_none() {
            1
        } else if solids.liquid(self.eyes()).is_none() {
            2
        } else {
            3
        };
        if self.velocity.z > LEAVE_GROUND_SPEED {
            self.on_ground = false;
            return;
        }
        let below = self.origin - Vec3::new(0.0, 0.0, 2.0);
        let trace = solids.trace(self.hull(), self.origin, below);
        self.on_ground = trace.hit() && trace.normal.z >= GROUND_NORMAL;
        if self.on_ground {
            self.water_jump = 0.0;
        }
        if self.on_ground && self.water_level < 2 && !trace.start_solid && !trace.all_solid {
            self.origin = trace.end;
        }
    }

    pub fn feet(&self) -> Vec3 {
        self.origin - Vec3::Z * (self.half_height() - 1.0)
    }

    fn half_height(&self) -> f32 {
        if self.ducked { 18.0 } else { 36.0 }
    }

    fn duck(&mut self, solids: &Solids, wants: bool, frame_time: f32) {
        let shift = Vec3::Z * DUCK_HULL_SHIFT;
        if wants && !self.ducked {
            let time = self.duck_time;
            self.duck_time += frame_time;
            self.in_duck = true;
            if time >= DUCK_TIME || !self.on_ground {
                if self.on_ground {
                    self.origin -= shift;
                }
                self.ducked = true;
                self.in_duck = false;
                self.duck_time = 0.0;
                self.view_height = DUCK_VIEW_HEIGHT;
            } else {
                let t = time / DUCK_TIME;
                let eased = t * t * (3.0 - 2.0 * t);
                self.view_height =
                    VIEW_HEIGHT + eased * (DUCK_VIEW_HEIGHT - DUCK_HULL_SHIFT - VIEW_HEIGHT);
            }
        } else if !wants {
            // `PM_UnDuck` lifts a player on the ground even when the duck
            // had not finished: a tap of the key hops the box up, as in
            // the game's duck tap.
            let ducking = self.ducked || self.in_duck;
            let lift = ducking && self.on_ground;
            let standing = self.origin + if lift { shift } else { Vec3::ZERO };
            if !ducking || !solids.is_solid(Hull::Standing, standing) {
                self.origin = standing;
                self.ducked = false;
                self.in_duck = false;
                self.duck_time = 0.0;
                self.view_height = VIEW_HEIGHT;
                if lift {
                    self.categorize(solids);
                }
            }
        }
    }

    /// `PM_CheckWaterJump`: at the surface, facing a wall that ends just
    /// above the head, the player is thrown up and over it.
    fn start_water_jump(&mut self, solids: &Solids, flat: Vec3) {
        let moving = self.velocity.with_z(0.0);
        if self.velocity.z < -180.0 || moving.dot(flat) < 0.0 {
            return;
        }
        let start = self.origin + Vec3::Z * WATER_JUMP_HEIGHT;
        let wall = solids.trace(Hull::Point, start, start + flat * 24.0);
        let top = self.origin + Vec3::Z * self.half_height();
        if wall.hit()
            && wall.normal.z.abs() < 0.1
            && !solids.trace(Hull::Point, top, top + flat * 24.0).hit()
        {
            self.water_jump_push = -wall.normal * 50.0;
            self.water_jump = 2.0;
            self.velocity.z = 225.0;
            self.jump_held = true;
        }
    }

    /// `PM_WaterMove`, after the jump key's part of `PM_Jump`.
    fn swim(&mut self, solids: &Solids, vars: &MoveVars, direction: Vec3, jump: bool, dt: f32) {
        if jump && self.water_jump == 0.0 {
            self.on_ground = false;
            self.velocity.z = match solids.liquid(self.origin) {
                Some(bsp::contents::SLIME) => 80.0,
                Some(bsp::contents::LAVA) => 50.0,
                _ => 100.0,
            };
        }
        let mut wish = direction * self.max_speed;
        // Sinks unless a movement key is held; the jump key is not one.
        if direction == Vec3::ZERO {
            wish.z -= 60.0;
        }
        let wish_speed = wish.length().min(self.max_speed) * 0.8;
        // Water drags by `sv_friction`, not by `sv_waterfriction`.
        let speed = self.velocity.length();
        let slowed = (speed - dt * speed * vars.friction * self.surface_friction).max(0.0);
        if speed > 0.0 {
            self.velocity *= slowed / speed;
        }
        if wish_speed < 0.1 {
            self.categorize(solids);
            return;
        }
        let add = wish_speed - slowed;
        if add > 0.0 {
            let gain = vars.accelerate * wish_speed * dt * self.surface_friction;
            self.velocity += wish.normalize_or_zero() * gain.min(add);
        }
        let end = self.origin + self.velocity * dt;
        let trace = solids.trace(self.hull(), end + Vec3::Z * (vars.step_size + 1.0), end);
        if !trace.start_solid && !trace.all_solid {
            self.origin = trace.end;
        } else {
            self.fly(solids, dt);
        }
        self.categorize(solids);
        self.fall_speed = 0.0;
    }

    fn climb(
        &mut self,
        solids: &Solids,
        forward: Vec3,
        right: Vec3,
        input: MoveInput,
        dt: f32,
    ) -> bool {
        let direction = forward * input.forward + right * input.side;
        let normal = solids.ladders.iter().find_map(|&(model, origin, center)| {
            if !solids
                .world
                .model_contains(model, self.hull(), origin, self.origin)
            {
                return None;
            }
            let trace = |start, end| {
                solids
                    .world
                    .trace_model(model, Hull::Point, origin, start, end)
            };
            let hit = trace(self.origin, center);
            if hit.normal != Vec3::ZERO {
                return Some(hit.normal);
            }
            [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y]
                .into_iter()
                .map(|axis| trace(self.origin + axis * 64.0, self.origin))
                .filter(|hit| !hit.start_solid && hit.normal != Vec3::ZERO)
                .max_by(|a, b| a.fraction.total_cmp(&b.fraction))
                .map(|hit| hit.normal)
        });
        let Some(normal) = normal.filter(|&normal| self.ladder || direction.dot(normal) < 0.0)
        else {
            self.ladder = false;
            return false;
        };
        if self.jump_held && self.velocity.dot(normal) > 0.0 {
            return false;
        }
        if input.jump && !self.jump_held {
            self.ladder = false;
            self.jump_held = true;
            self.velocity = normal * 270.0;
            self.fly(solids, dt);
            return true;
        }
        self.ladder = true;
        let speed = self.max_speed.min(200.0) * if self.ducked { DUCK_SPEED_SCALE } else { 1.0 };
        let into = direction.dot(normal);
        let up = normal.cross(Vec3::Z.cross(normal).normalize_or_zero());
        self.velocity = (direction - normal * into - up * into) * speed;
        if self.on_ground && into > 0.0 {
            self.velocity += normal * 200.0;
        }
        self.fly(solids, dt);
        self.categorize(solids);
        self.fall_speed = 0.0;
        true
    }

    /// `PM_Jump`: once a press, from the ground.
    fn jump(&mut self) -> bool {
        if !self.on_ground || self.jump_held {
            return false;
        }
        self.jump_held = true;
        self.on_ground = false;
        self.jumped = true;
        self.velocity.z = JUMP_SPEED * (1.0 - self.stamina * 0.00019);
        self.stamina = 1315.7894;
        true
    }

    /// `PM_Friction`: slows down, slow movement stopping faster.
    fn friction(&mut self, solids: &Solids, vars: &MoveVars, frame_time: f32) {
        let speed = self.velocity.length();
        if speed < 0.1 {
            return;
        }
        let control = speed.max(vars.stop_speed);
        let edge = self.origin + self.velocity * (16.0 / speed) - Vec3::Z * self.half_height();
        let ground = solids.trace(self.hull(), edge, edge - Vec3::Z * 34.0);
        let friction = if ground.hit() || ground.start_solid {
            vars.friction
        } else {
            vars.friction * vars.edge_friction
        };
        let drop = control * friction * self.surface_friction * frame_time;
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
        self.velocity *= 1.0 - self.stamina * 0.00019;
        self.accelerate(
            direction,
            wish_speed,
            vars.accelerate * self.surface_friction,
            frame_time,
        );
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
            let speed =
                (vars.air_accelerate * self.surface_friction * wish_speed * frame_time).min(add);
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
            ladders: Vec::new(),
            boxes: Vec::new(),
            water: Vec::new(),
            friction_volumes: Vec::new(),
            movers: Vec::new(),
            players: Vec::new(),
        };
        let mut left = seconds;
        while left > 0.0 {
            player.advance(&solids, &MoveVars::default(), (0.0, 0.0), input, 0.01);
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
    fn holding_jump_does_not_apply_extra_gravity_to_later_substeps() {
        let world = floor();
        let solids = Solids {
            world: &world,
            brushes: Vec::new(),
            ladders: Vec::new(),
            boxes: Vec::new(),
            water: Vec::new(),
            friction_volumes: Vec::new(),
            movers: Vec::new(),
            players: Vec::new(),
        };
        let mut grouped = Player::standing_at(Vec3::new(0.0, 0.0, 100.0));
        run(&mut grouped, &world, MoveInput::default(), 2.0);
        let mut separate = grouped.clone();
        let vars = MoveVars::default();
        let input = MoveInput {
            jump: true,
            ..MoveInput::default()
        };
        grouped.advance(&solids, &vars, (0.0, 0.0), input, 4.0 * MAX_STEP);
        for _ in 0..4 {
            separate.advance(&solids, &vars, (0.0, 0.0), input, MAX_STEP);
        }
        assert!(grouped.jumped);
        assert!((grouped.velocity.z - separate.velocity.z).abs() < 0.001);
        assert!((grouped.origin.z - separate.origin.z).abs() < 0.001);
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

    #[test]
    fn a_tap_of_duck_hops_the_box_up() {
        let world = floor();
        let mut player = Player::standing_at(Vec3::ZERO);
        run(&mut player, &world, MoveInput::default(), 0.1);
        let standing = player.origin.z;
        let duck = MoveInput {
            duck: true,
            ..MoveInput::default()
        };
        run(&mut player, &world, duck, 0.01);
        assert_eq!(player.origin.z, standing);
        run(&mut player, &world, MoveInput::default(), 0.01);
        assert!(player.origin.z - standing > 17.0);
        assert!(!player.on_ground && !player.ducked);
        run(&mut player, &world, MoveInput::default(), 1.0);
        assert!((player.origin.z - standing).abs() < 0.5);
    }

    #[test]
    fn water_level_and_swimming_use_bsp_contents() {
        let world = crate::world_trace::tests::pool(60.0);
        let mut player = Player::standing_at(Vec3::ZERO);
        run(&mut player, &world, MoveInput::default(), 0.01);
        assert_eq!(player.water_level, 3);
        player.origin.z = 48.0;
        run(&mut player, &world, MoveInput::default(), 0.01);
        assert_eq!(player.water_level, 2);
        let height = player.origin.z;
        run(
            &mut player,
            &world,
            MoveInput {
                jump: true,
                ..MoveInput::default()
            },
            0.08,
        );
        assert!(player.origin.z > height + 5.0);
        player.origin.z = 65.0;
        run(&mut player, &world, MoveInput::default(), 0.01);
        assert_eq!(player.water_level, 1);
    }

    #[test]
    fn noclip_goes_where_it_looks_and_does_not_fall() {
        let world = crate::world_trace::tests::pool(60.0);
        let mut player = Player::standing_at(Vec3::Z * 200.0);
        player.move_type = MOVETYPE_NOCLIP;
        let start = player.origin;
        run(&mut player, &world, MoveInput::default(), 0.5);
        assert_eq!(player.origin, start);
        let forward = MoveInput {
            forward: 1.0,
            ..MoveInput::default()
        };
        run(&mut player, &world, forward, 0.5);
        assert!(player.origin.x > start.x + 100.0 && player.origin.z == start.z);
    }

    #[test]
    fn swimming_reaches_four_fifths_of_the_running_speed() {
        let world = crate::world_trace::tests::pool(1000.0);
        let mut player = Player::standing_at(Vec3::Z * 100.0);
        let forward = MoveInput {
            forward: 1.0,
            ..MoveInput::default()
        };
        run(&mut player, &world, forward, 1.0);
        let speed = player.velocity.length();
        assert!((speed - player.max_speed * 0.8).abs() < 2.0, "{speed}");
    }

    #[test]
    fn a_water_jump_rises_without_gravity_and_keeps_its_push() {
        let world = crate::world_trace::tests::pool(60.0);
        let mut player = Player::standing_at(Vec3::Z * 20.0);
        player.water_jump = 2.0;
        player.water_jump_push = Vec3::X * 50.0;
        player.velocity.z = 225.0;
        run(&mut player, &world, MoveInput::default(), 0.1);
        assert_eq!(player.velocity, Vec3::new(50.0, 0.0, 225.0));
        run(&mut player, &world, MoveInput::default(), 0.4);
        assert_eq!(player.water_jump, 0.0);
        assert!(player.velocity.z < 225.0 && player.velocity.x > 49.0);
    }

    #[test]
    #[ignore = "needs the installed game"]
    fn water_entities_of_a_real_map_are_swum_in() {
        let path = std::env::var("RUSTCLIENT_MAP").unwrap();
        let data = std::fs::read(path).unwrap();
        let map = bsp::Bsp::parse(&data).unwrap();
        let world = WorldTrace::build(&map).unwrap();
        let entities = bsp::parse_entities(&map.entities_text());
        let water: Vec<_> = entities
            .iter()
            .filter(|entity| entity.class_name() == Some("func_water"))
            .map(|entity| {
                let model = entity.get("model").unwrap()[1..].parse::<usize>().unwrap();
                (model, Vec3::ZERO)
            })
            .collect();
        let models = map.models().unwrap();
        let middle = water.iter().map(|&(model, _)| {
            (Vec3::from_array(models[model].mins) + Vec3::from_array(models[model].maxs)) * 0.5
        });
        let solids = Solids {
            world: &world,
            brushes: Vec::new(),
            ladders: Vec::new(),
            boxes: Vec::new(),
            water: water.clone(),
            friction_volumes: Vec::new(),
            movers: Vec::new(),
            players: Vec::new(),
        };
        let wet = middle
            .filter(|&point| solids.liquid(point).is_some())
            .count();
        assert!(
            !water.is_empty() && wet * 2 > water.len(),
            "{wet}/{}",
            water.len()
        );
    }

    #[test]
    fn touching_a_ladder_with_forward_intent_climbs_and_jump_detaches() {
        let world = crate::world_trace::tests::ladder();
        let solids = Solids {
            world: &world,
            brushes: Vec::new(),
            ladders: vec![(1, Vec3::ZERO, Vec3::new(2.0, 0.0, 70.0))],
            boxes: Vec::new(),
            water: Vec::new(),
            friction_volumes: Vec::new(),
            movers: Vec::new(),
            players: Vec::new(),
        };
        let mut player = Player::standing_at(Vec3::NEG_X * 10.0);
        let vars = MoveVars::default();
        let forward = MoveInput {
            forward: 1.0,
            ..MoveInput::default()
        };
        player.advance(&solids, &vars, (0.0, -25.0), forward, 0.1);
        assert!(player.ladder && player.origin.z > 56.0);
        player.advance(
            &solids,
            &vars,
            (0.0, -25.0),
            MoveInput {
                jump: true,
                ..forward
            },
            0.01,
        );
        assert!(!player.ladder);
        assert!(player.velocity.x < -260.0);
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
            ladders: Vec::new(),
            boxes: Vec::new(),
            water: Vec::new(),
            friction_volumes: Vec::new(),
            movers: Vec::new(),
            players: Vec::new(),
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
                player.advance(&solids, &vars, (yaw, 0.0), input, 0.016);
                left -= 0.016;
            }
            println!(
                "yaw {yaw}: origin {} velocity {} ground {}",
                player.origin, player.velocity, player.on_ground
            );
        }
    }
}
