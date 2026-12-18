//! Where entities were over the last packets, so they can be drawn moving
//! smoothly a little in the past rather than jumping at each packet, as
//! the engine's position history does.

use std::collections::HashMap;

use glam::{EulerRot, Quat, Vec3};
use protocol::state::EntityState;

/// `ex_interp`: entities are drawn this many seconds in the past.
pub const INTERPOLATION_DELAY: f32 = 0.1;
const HISTORY: usize = 128;
/// `GAME_FPS`: a move longer than the fastest speed covers in one such
/// frame is a teleport, not to be smoothed over.
const TELEPORT_FPS: f32 = 20.0;
/// How far past the newest position a player may be extrapolated, as a
/// fraction of the last step.
const PLAYER_EXTRAPOLATION: f32 = 1.2;

pub mod move_type {
    pub const NONE: i32 = 0;
    pub const WALK: i32 = 3;
    pub const STEP: i32 = 4;
    pub const FLY: i32 = 5;
    pub const COMPOUND: i32 = 14;
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Sample {
    origin: Vec3,
    angles: Vec3,
    /// 0 for none.
    time: f32,
}

#[derive(Debug, Clone)]
struct Track {
    samples: [Sample; HISTORY],
    current: usize,
    /// The packet state last seen, and when.
    origin: Vec3,
    anim_time: f32,
    message_time: f32,
    /// The packet that last carried the entity.
    packet: u64,
    sequence: i32,
    blending: [u8; 2],
    /// The last change of sequence.
    change: Option<SequenceChange>,
    /// The frame last sent, of 256, and how often the animation has
    /// started: a new sequence, or the same one from the top again.
    frame: f32,
    starts: u32,
}

/// `latched.prevsequence` and its company: what an entity showed before
/// its sequence last changed, and when it changed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SequenceChange {
    pub sequence: i32,
    pub blending: [u8; 2],
    pub time: f32,
}

impl Track {
    fn new(sample: Sample, packet: u64, state: &EntityState) -> Self {
        let mut track = Track {
            samples: [Sample::default(); HISTORY],
            current: 1,
            origin: sample.origin,
            anim_time: sample.time,
            message_time: sample.time,
            packet,
            sequence: state.sequence,
            blending: [state.blending[0], state.blending[1]],
            change: None,
            frame: state.frame,
            starts: 0,
        };
        track.samples[0] = sample;
        track.samples[1] = sample;
        track
    }

    /// `CL_ResetPositions`: only the newest position stays.
    fn reset(&mut self) {
        let newest = self.samples[self.current];
        self.samples = [Sample::default(); HISTORY];
        self.samples[0] = newest;
        self.samples[1] = newest;
        self.current = 1;
    }

    /// `CL_UpdatePositions`. A time older than the last moves on from it
    /// by the time between the messages instead.
    fn push(&mut self, mut sample: Sample, message_time: f32) {
        let previous = self.samples[self.current];
        if sample.time < previous.time {
            sample.time = previous.time + (message_time - self.message_time).max(0.0);
        }
        self.current = (self.current + 1) % HISTORY;
        self.samples[self.current] = sample;
    }

    fn at(&self, back: usize) -> &Sample {
        &self.samples[(self.current + HISTORY - back % HISTORY) % HISTORY]
    }

    /// `CL_FindInterpolationUpdates`: the newer and the older position
    /// around `time`, or the two newest when `time` is past them all.
    fn around(&self, time: f32) -> (&Sample, &Sample) {
        for back in 1..HISTORY - 1 {
            let sample = self.at(back);
            if sample.time == 0.0 {
                break;
            }
            if time > sample.time {
                return (self.at(back - 1), sample);
            }
        }
        (self.at(0), self.at(1))
    }
}

/// The position histories of every entity a server sent.
#[derive(Debug, Default)]
pub struct EntityTracks {
    tracks: HashMap<u16, Track>,
    packet: u64,
}

impl EntityTracks {
    /// Takes in a packet of entities, received at server time
    /// `message_time`. `max_velocity` is the server's `sv_maxvelocity`.
    pub fn update<'a>(
        &mut self,
        entities: impl Iterator<Item = &'a EntityState>,
        message_time: f32,
        max_velocity: f32,
        brush: impl Fn(&EntityState) -> bool,
    ) {
        self.packet += 1;
        let teleport = max_velocity / TELEPORT_FPS;

        for state in entities {
            let origin = Vec3::from_array(state.origin);
            // Brushes and entities the client cannot predict are timed by
            // the message that moved them.
            let anim_time = if brush(state) || !move_type_lerps_itself(state.move_type) {
                message_time
            } else {
                state.anim_time
            };
            let sample = Sample {
                origin,
                angles: Vec3::from_array(state.angles),
                time: anim_time,
            };

            let packet = self.packet;
            let Some(track) = self.tracks.get_mut(&state.number) else {
                self.tracks
                    .insert(state.number, Track::new(sample, packet, state));
                continue;
            };
            // Back in view after an absence: no path to smooth along.
            if track.packet + 1 != packet {
                *track = Track::new(sample, packet, state);
                continue;
            }

            let changed = (anim_time * 1000.0) as i32 - (track.anim_time * 1000.0) as i32 > 1;
            if changed || state.move_type == move_type::NONE {
                track.push(sample, message_time);
            }
            if changed && state.sequence != track.sequence {
                track.change = Some(SequenceChange {
                    sequence: track.sequence,
                    blending: track.blending,
                    time: anim_time,
                });
            }
            if state.sequence != track.sequence || state.frame + 1.0 < track.frame {
                track.starts = track.starts.wrapping_add(1);
            }
            track.frame = state.frame;
            track.sequence = state.sequence;
            track.blending = [state.blending[0], state.blending[1]];
            if (origin - track.origin).length() > teleport {
                track.reset();
            }
            track.origin = origin;
            track.anim_time = anim_time;
            track.message_time = message_time;
            track.packet = packet;
        }
    }

    pub fn velocity(&self, number: u16) -> Vec3 {
        let Some(track) = self.tracks.get(&number) else {
            return Vec3::ZERO;
        };
        let newest = track.at(0);
        let previous = track.at(1);
        let dt = newest.time - previous.time;
        if previous.time > 0.0 && dt > 0.0 {
            (newest.origin - previous.origin) / dt
        } else {
            Vec3::ZERO
        }
    }

    /// The animation time the entity's frame counts from: the message
    /// time for those smoothed by it.
    pub fn anim_time(&self, number: u16) -> Option<f32> {
        self.tracks.get(&number).map(|track| track.anim_time)
    }

    /// Counts the starts of the entity's animation.
    pub fn starts(&self, number: u16) -> u32 {
        self.tracks.get(&number).map_or(0, |track| track.starts)
    }

    pub fn sequence_change(&self, number: u16) -> Option<SequenceChange> {
        self.tracks.get(&number)?.change
    }

    /// `CL_PureOrigin`: where player `number` was at `time`; it may run a
    /// little past the newest position.
    pub fn player(&self, number: u16, time: f32) -> Option<(Vec3, Vec3)> {
        let track = self.tracks.get(&number)?;
        let (newer, older) = track.around(time);
        if newer.time == 0.0 {
            return Some((older.origin, older.angles));
        }

        let fraction = if newer.time == older.time {
            1.0
        } else {
            (time - older.time) / (newer.time - older.time)
        };
        Some(blend(
            older,
            newer,
            fraction.clamp(0.0, PLAYER_EXTRAPOLATION),
        ))
    }

    /// `CL_InterpolateModel`: where entity `number` was at `time`, and
    /// whether that was found; when not, it is drawn where it is now, or
    /// for some entities not at all.
    pub fn model(&self, number: u16, time: f32) -> Option<(Vec3, Vec3)> {
        let track = self.tracks.get(&number)?;
        let (newer, older) = track.around(time);

        if time < older.time {
            return None;
        }
        if older.time == 0.0 {
            return None;
        }
        if newer.time == older.time {
            return Some((newer.origin, newer.angles));
        }

        let fraction = (time - older.time) / (newer.time - older.time);
        Some(blend(older, newer, fraction.min(1.0)))
    }
}

/// `CL_EntityCustomLerp` turned round: these move types are smoothed by
/// the server's animation time rather than the message time.
fn move_type_lerps_itself(move_type: i32) -> bool {
    matches!(
        move_type,
        move_type::NONE | move_type::STEP | move_type::WALK | move_type::FLY | move_type::COMPOUND
    )
}

/// Whether a studio model or sprite with this move type is smoothed at
/// all: those timed by message, and monsters, which Counter-Strike's
/// engine smooths too.
pub fn model_lerps(move_type: i32) -> bool {
    !move_type_lerps_itself(move_type) || move_type == move_type::STEP
}

/// Positions between two samples, turning the angles by the shortest
/// rotation between them.
fn blend(from: &Sample, to: &Sample, fraction: f32) -> (Vec3, Vec3) {
    let origin = from.origin + (to.origin - from.origin) * fraction;
    let rotation = quaternion(from.angles).slerp(quaternion(to.angles), fraction);
    let (yaw, pitch, roll) = rotation.to_euler(EulerRot::ZYX);
    (
        origin,
        Vec3::new(pitch.to_degrees(), yaw.to_degrees(), roll.to_degrees()),
    )
}

/// `AngleQuaternion`: yaw about Z, then pitch about Y, then roll about X.
fn quaternion(angles: Vec3) -> Quat {
    Quat::from_euler(
        EulerRot::ZYX,
        angles.y.to_radians(),
        angles.x.to_radians(),
        angles.z.to_radians(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(number: u16, x: f32, anim_time: f32) -> EntityState {
        EntityState {
            number,
            origin: [x, 0.0, 0.0],
            anim_time,
            move_type: move_type::WALK,
            ..EntityState::default()
        }
    }

    #[test]
    fn players_are_drawn_between_the_packets_around_the_time() {
        let mut tracks = EntityTracks::default();
        for (step, time) in [1.0, 1.1, 1.2].into_iter().enumerate() {
            let state = state(1, step as f32 * 10.0, time);
            tracks.update([&state].into_iter(), time, 2000.0, |_| false);
        }

        let (origin, _) = tracks.player(1, 1.15).unwrap();
        assert!((origin.x - 15.0).abs() < 1e-3);
        // Past the newest packet it runs on a little, then stops.
        let (origin, _) = tracks.player(1, 1.5).unwrap();
        assert!((origin.x - 22.0).abs() < 1e-3);
    }

    #[test]
    fn a_teleport_drops_the_path() {
        let mut tracks = EntityTracks::default();
        let first = state(1, 0.0, 1.0);
        let second = state(1, 500.0, 1.1);
        tracks.update([&first].into_iter(), 1.0, 2000.0, |_| false);
        tracks.update([&second].into_iter(), 1.1, 2000.0, |_| false);

        let (origin, _) = tracks.player(1, 1.05).unwrap();
        assert_eq!(origin.x, 500.0);
    }

    #[test]
    fn models_wait_for_two_positions_around_the_time() {
        let mut tracks = EntityTracks::default();
        let mut moving = state(70, 0.0, 0.0);
        moving.move_type = 6;
        tracks.update([&moving].into_iter(), 2.0, 2000.0, |_| false);
        moving.origin[0] = 8.0;
        tracks.update([&moving].into_iter(), 2.1, 2000.0, |_| false);

        assert_eq!(tracks.model(70, 1.9), None);
        let (origin, _) = tracks.model(70, 2.05).unwrap();
        assert!((origin.x - 4.0).abs() < 1e-3);
    }

    #[test]
    fn angles_turn_the_short_way() {
        let from = Sample {
            angles: Vec3::new(0.0, 350.0, 0.0),
            ..Sample::default()
        };
        let to = Sample {
            angles: Vec3::new(0.0, 10.0, 0.0),
            ..Sample::default()
        };

        let (_, angles) = blend(&from, &to, 0.5);
        assert!(angles.y.abs() < 1e-3, "{angles}");
    }
}

#[cfg(test)]
mod sequence_tests {
    use super::*;

    #[test]
    fn a_new_sequence_remembers_the_old_one() {
        let mut tracks = EntityTracks::default();
        let mut state = EntityState {
            number: 3,
            sequence: 4,
            blending: [10, 20, 0, 0],
            anim_time: 1.0,
            move_type: move_type::WALK,
            ..EntityState::default()
        };
        tracks.update([&state].into_iter(), 1.0, 2000.0, |_| false);
        state.anim_time = 1.1;
        tracks.update([&state].into_iter(), 1.1, 2000.0, |_| false);
        assert_eq!(tracks.sequence_change(3), None);

        state.sequence = 7;
        state.anim_time = 1.2;
        tracks.update([&state].into_iter(), 1.2, 2000.0, |_| false);
        assert_eq!(
            tracks.sequence_change(3),
            Some(SequenceChange {
                sequence: 4,
                blending: [10, 20],
                time: 1.2,
            })
        );
    }
}
