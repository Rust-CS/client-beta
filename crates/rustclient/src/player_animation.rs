//! What Counter-Strike's client works out for each player it draws: which
//! way the legs face and how far their walk cycle has run, and the blends
//! that turn and tilt the upper body toward where the player looks.

use glam::Vec3;
use studio::Sequence;
use studio::pose::Gait;

/// Slower than this, in units a second, a player stands still.
const MIN_GAIT_SPEED: f32 = 5.0;
/// At or above this speed (units/s), prefer a run gait over walk.
const RUN_GAIT_SPEED: f32 = 135.0;
/// Past this many degrees between body and legs, the legs turn round and
/// walk backwards instead.
const MAX_BODY_YAW: f32 = 120.0;
/// The pitch blend covers this many degrees of view pitch either way.
const PITCH_RANGE: i32 = 45;
/// A player with no gait sequence has its bone controllers centred.
const CENTRED_CONTROLLER: u8 = 127;
/// How fast pitch blend catches up (1/s).
const PITCH_BLEND_RATE: f32 = 10.0;

/// What a player's animation keeps from one frame to the next.
#[derive(Debug, Clone)]
pub struct PlayerAnimation {
    gait_yaw: f32,
    previous_origin: Vec3,
    gait_frame: f32,
    /// Low-passed pitch blend (0..=255).
    pitch_blend: f32,
}

impl Default for PlayerAnimation {
    fn default() -> Self {
        Self {
            gait_yaw: 0.0,
            previous_origin: Vec3::ZERO,
            gait_frame: 0.0,
            pitch_blend: 127.0,
        }
    }
}

/// How to draw a player this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerPose {
    /// The model's angles: no pitch, and the legs' yaw.
    pub angles: Vec3,
    pub blending: [u8; 2],
    pub controllers: [u8; 4],
    pub gait: Gait,
}

impl PlayerAnimation {
    /// Advances the legs by `seconds` of client time for a player now at
    /// `origin` looking along `angles`, sent pitch included. `gait` is the
    /// gait sequence, when the server sent one. When gait is missing,
    /// `sequences` is searched for walk/run by speed.
    pub fn update(
        &mut self,
        origin: Vec3,
        angles: Vec3,
        controllers: [u8; 4],
        gait: Option<(usize, &Sequence)>,
        sequences: &[Sequence],
        frame_rate: f32,
        seconds: f32,
    ) -> PlayerPose {
        let dt = seconds.clamp(0.0, 1.0);
        let mut movement = self.estimate_gait(origin, angles.y, dt);
        let speed = if dt > 0.0 { movement.abs() / dt } else { 0.0 };

        let (yaw_blend, legs_yaw) = self.yaw_blend(angles.y, &mut movement);
        let pitch_blend = self.smooth_pitch_blend(angles.x, dt);

        let gait = gait.or_else(|| pick_gait_by_speed(sequences, speed));

        let controllers = match gait {
            Some(_) => controllers,
            None => [CENTRED_CONTROLLER; 4],
        };
        if let Some((_, sequence)) = gait {
            self.advance_gait_frame(sequence, movement, frame_rate, dt);
        }

        PlayerPose {
            angles: Vec3::new(0.0, legs_yaw, angles.z),
            blending: [yaw_blend, pitch_blend],
            controllers,
            gait: Gait {
                sequence: gait.map_or(0, |(index, _)| index),
                frame: self.gait_frame,
            },
        }
    }

    /// `StudioEstimateGait`: how far the player moved this frame, and the
    /// legs turned toward where it went, or slowly after the body when it
    /// stands.
    fn estimate_gait(&mut self, origin: Vec3, body_yaw: f32, dt: f32) -> f32 {
        if dt == 0.0 {
            return 0.0;
        }

        let mut velocity = origin - self.previous_origin;
        self.previous_origin = origin;
        let mut movement = velocity.length();
        if movement / dt < MIN_GAIT_SPEED {
            movement = 0.0;
            velocity.x = 0.0;
            velocity.y = 0.0;
        }

        if velocity.x == 0.0 && velocity.y == 0.0 {
            let mut turn = wrap_half_turn(truncated_mod(body_yaw - self.gait_yaw));
            turn *= if dt < 0.25 { dt * 4.0 } else { dt };
            self.gait_yaw = truncated_mod(self.gait_yaw + turn);
            0.0
        } else {
            self.gait_yaw = velocity
                .y
                .atan2(velocity.x)
                .to_degrees()
                .clamp(-180.0, 180.0);
            movement
        }
    }

    /// `CalculateYawBlend`: the blend that turns the upper body from the
    /// legs to `body_yaw`, and the yaw to draw the model at. Legs turned
    /// too far round walk backwards.
    fn yaw_blend(&mut self, body_yaw: f32, movement: &mut f32) -> (u8, f32) {
        let mut yaw = wrap_half_turn((body_yaw - self.gait_yaw) % 360.0);
        if yaw > MAX_BODY_YAW {
            self.gait_yaw -= 180.0;
            *movement = -*movement;
            yaw -= 180.0;
        } else if yaw < -MAX_BODY_YAW {
            self.gait_yaw += 180.0;
            *movement = -*movement;
            yaw += 180.0;
        }

        let blend = 255.0 - ((yaw / 90.0) * 128.0 + 127.0).clamp(0.0, 255.0);
        let legs_yaw = if self.gait_yaw < 0.0 {
            self.gait_yaw + 360.0
        } else {
            self.gait_yaw
        };
        (blend as u8, legs_yaw)
    }

    /// `StudioProcessGait`: the walk cycle runs by distance when the gait
    /// sequence moves the model, by time when it does not.
    fn advance_gait_frame(&mut self, sequence: &Sequence, movement: f32, frame_rate: f32, dt: f32) {
        let frames = sequence.frame_count as f32;
        if sequence.linear_movement[0] > 0.0 {
            self.gait_frame += movement / sequence.linear_movement[0] * frames;
        } else {
            self.gait_frame += sequence.fps * dt * frame_rate;
        }

        if frames > 0.0 {
            self.gait_frame -= (self.gait_frame / frames).trunc() * frames;
            if self.gait_frame < 0.0 {
                self.gait_frame += frames;
            }
        }
    }

    fn smooth_pitch_blend(&mut self, pitch: f32, dt: f32) -> u8 {
        let target = f32::from(pitch_blend(pitch));
        let t = (dt * PITCH_BLEND_RATE).clamp(0.0, 1.0);
        self.pitch_blend += (target - self.pitch_blend) * t;
        self.pitch_blend.round().clamp(0.0, 255.0) as u8
    }
}

/// When the server leaves `gaitsequence` at 0, pick walk/run from speed.
fn pick_gait_by_speed(sequences: &[Sequence], speed: f32) -> Option<(usize, &Sequence)> {
    if speed < MIN_GAIT_SPEED || sequences.is_empty() {
        return None;
    }
    let want_run = speed >= RUN_GAIT_SPEED;
    let find = |needle: &str| {
        sequences.iter().enumerate().find(|(_, seq)| {
            let label = seq.label.to_ascii_lowercase();
            label == needle || label.starts_with(needle)
        })
    };
    if want_run {
        find("run")
            .or_else(|| find("walk"))
            .or_else(|| sequences.get(4).map(|seq| (4, seq)))
    } else {
        find("walk").or_else(|| sequences.get(3).map(|seq| (3, seq)))
    }
}

/// `StudioPlayerBlend`: the model's pitch, a third of the view's with the
/// sign turned, as a blend from up (0) to down (255).
fn pitch_blend(pitch: f32) -> u8 {
    let blend = (pitch * 3.0) as i32;
    if blend <= -PITCH_RANGE {
        255
    } else if blend >= PITCH_RANGE {
        0
    } else {
        (255.0 * (PITCH_RANGE - blend) as f32 / (2 * PITCH_RANGE) as f32) as u8
    }
}

/// The remainder of a division by 360 with the dividend's sign, as the
/// client computes it with an integer cast.
fn truncated_mod(angle: f32) -> f32 {
    angle - (angle / 360.0).trunc() * 360.0
}

fn wrap_half_turn(angle: f32) -> f32 {
    if angle > 180.0 {
        angle - 360.0
    } else if angle < -180.0 {
        angle + 360.0
    } else {
        angle
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pitch_blend_spans_a_third_of_the_view_pitch() {
        assert_eq!(pitch_blend(0.0), 127);
        assert_eq!(pitch_blend(-15.0), 255);
        assert_eq!(pitch_blend(15.0), 0);
        assert_eq!(pitch_blend(5.0), 85);
    }

    #[test]
    fn legs_follow_movement_and_the_body_turns_on_top() {
        let mut animation = PlayerAnimation::default();
        animation.update(Vec3::ZERO, Vec3::ZERO, [0; 4], None, &[], 1.0, 0.1);

        // Moving along +Y while looking along +X: legs face +Y, the body
        // turns 90 degrees right of them.
        let pose = animation.update(
            Vec3::new(0.0, 25.0, 0.0),
            Vec3::ZERO,
            [0; 4],
            None,
            &[],
            1.0,
            0.1,
        );
        assert_eq!(pose.angles, Vec3::new(0.0, 90.0, 0.0));
        assert_eq!(pose.blending[0], 255);
        assert_eq!(pose.controllers, [CENTRED_CONTROLLER; 4]);
    }

    #[test]
    fn walking_backwards_turns_the_legs_round() {
        let mut animation = PlayerAnimation::default();
        animation.update(Vec3::ZERO, Vec3::ZERO, [0; 4], None, &[], 1.0, 0.1);

        // Moving along -X while looking along +X.
        let pose = animation.update(
            Vec3::new(-25.0, 0.0, 0.0),
            Vec3::ZERO,
            [0; 4],
            None,
            &[],
            1.0,
            0.1,
        );
        assert_eq!(pose.angles.y, 360.0);
        assert_eq!(pose.blending[0], 128);
    }

    #[test]
    fn standing_legs_turn_after_the_body() {
        let mut animation = PlayerAnimation::default();
        animation.update(Vec3::ZERO, Vec3::ZERO, [0; 4], None, &[], 1.0, 0.1);

        let pose = animation.update(
            Vec3::ZERO,
            Vec3::new(0.0, 90.0, 0.0),
            [0; 4],
            None,
            &[],
            1.0,
            0.1,
        );
        // A tenth of a second turns the legs 0.4 of the way.
        assert!((pose.angles.y - 36.0).abs() < 1e-3);
    }
}
