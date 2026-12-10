//! Bone poses as the engine's studio renderer builds them: frame
//! estimation, bone controllers, blends and the bone matrices.

use crate::{BONE_CHANNELS, Sequence, StudioModel};

/// A 3x4 matrix: rotation columns 0..3 and the translation in column 3.
pub type Matrix3x4 = [[f32; 4]; 3];

pub type Quaternion = [f32; 4];

/// Bone controller kinds, `STUDIO_X` and on.
const CONTROLLER_X: i32 = 0x0001;
const CONTROLLER_Y: i32 = 0x0002;
const CONTROLLER_Z: i32 = 0x0004;
const CONTROLLER_XR: i32 = 0x0008;
const CONTROLLER_YR: i32 = 0x0010;
const CONTROLLER_ZR: i32 = 0x0020;
const CONTROLLER_TYPES: i32 = 0x7FFF;
const CONTROLLER_RLOOP: i32 = 0x8000;
const MOUTH_CONTROLLER: i32 = 4;

/// What the server sends about an entity's animation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimationState {
    pub sequence: usize,
    /// Where the sequence was at `anim_time`, 0..=255 over its frames.
    pub frame: f32,
    pub anim_time: f32,
    /// Playback speed; 0 holds `frame`.
    pub frame_rate: f32,
    pub controllers: [u8; 4],
    pub blending: [u8; 2],
    pub mouth: u8,
}

impl Default for AnimationState {
    fn default() -> Self {
        AnimationState {
            sequence: 0,
            frame: 0.0,
            anim_time: 0.0,
            frame_rate: 1.0,
            controllers: [0; 4],
            blending: [0; 2],
            mouth: 0,
        }
    }
}

/// `R_StudioEstimateFrame`: the fractional frame of `sequence` at `time`.
pub fn estimate_frame(sequence: &Sequence, state: &AnimationState, time: f32) -> f32 {
    let last = sequence.frame_count.saturating_sub(1) as f64;
    let elapsed = if time < state.anim_time {
        0.0
    } else {
        f64::from(time - state.anim_time) * f64::from(state.frame_rate) * f64::from(sequence.fps)
    };

    let mut frame = if sequence.frame_count <= 1 {
        0.0
    } else {
        f64::from(state.frame) * last / 256.0
    };
    frame += elapsed;

    if sequence.is_looping() {
        if sequence.frame_count > 1 {
            frame -= (frame / last).trunc() * last;
        }
        if frame < 0.0 {
            frame += last;
        }
    } else {
        frame = frame.min(last - 0.001).max(0.0);
    }

    frame as f32
}

/// `R_StudioCalcBoneAdj` with no interpolation between server updates:
/// what each controller adds to its channel.
pub fn controller_adjustments(model: &StudioModel, state: &AnimationState) -> Vec<f32> {
    model
        .controllers
        .iter()
        .map(|controller| {
            let lerp = |value: f32| {
                let value = value.clamp(0.0, 1.0);
                (1.0 - value) * controller.start + value * controller.end
            };

            let value = if controller.index == MOUTH_CONTROLLER {
                lerp(f32::from(state.mouth) / 64.0)
            } else if let Some(&setting) = usize::try_from(controller.index)
                .ok()
                .and_then(|index| state.controllers.get(index))
            {
                if controller.kind & CONTROLLER_RLOOP != 0 {
                    f32::from(setting) * (360.0 / 256.0) + controller.start
                } else {
                    lerp(f32::from(setting) / 255.0)
                }
            } else {
                0.0
            };

            match controller.kind & CONTROLLER_TYPES {
                CONTROLLER_XR | CONTROLLER_YR | CONTROLLER_ZR => value.to_radians(),
                CONTROLLER_X | CONTROLLER_Y | CONTROLLER_Z => value,
                _ => 0.0,
            }
        })
        .collect()
}

/// The sequence an entity showed before its current one, faded out over
/// the first moments of the new one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transition {
    pub sequence: usize,
    /// The frame it was left at, in frames of the sequence.
    pub frame: f32,
    pub blending: [u8; 2],
    /// How much of it still shows, 1 at the change down to 0.
    pub weight: f32,
}

/// Every bone's matrix in the space `root` maps to.
pub fn bone_matrices(
    model: &StudioModel,
    state: &AnimationState,
    transition: Option<&Transition>,
    time: f32,
    root: &Matrix3x4,
) -> Vec<Matrix3x4> {
    let Some((sequence, frame)) = current_frame(model, state, time) else {
        return vec![*root; model.bones.len()];
    };
    let adjust = controller_adjustments(model, state);
    let (mut positions, mut rotations) =
        engine_pose(model, sequence, frame, &adjust, state.blending);

    if let Some(transition) = transition
        && let Some(previous) = model.sequences.get(transition.sequence)
    {
        let (old_positions, old_rotations) = engine_pose(
            model,
            previous,
            transition.frame,
            &adjust,
            transition.blending,
        );
        slerp_bones(
            &mut rotations,
            &mut positions,
            &old_rotations,
            &old_positions,
            transition.weight,
        );
    }

    to_matrices(model, &positions, &rotations, root)
}

/// `R_StudioEstimateFrame` for the sequence an entity shows: its frame
/// at `time`, in frames of the sequence.
pub fn sequence_frame(model: &StudioModel, state: &AnimationState, time: f32) -> f32 {
    current_frame(model, state, time).map_or(0.0, |(_, frame)| frame)
}

/// The engine's own blending: two blends by `blending[0]`, and for four
/// the second pair too, mixed by `blending[1]`.
fn engine_pose(
    model: &StudioModel,
    sequence: &Sequence,
    frame: f32,
    adjust: &[f32],
    blending: [u8; 2],
) -> (Vec<[f32; 3]>, Vec<Quaternion>) {
    let (mut positions, mut rotations) = blend_pose(model, sequence, 0, frame, adjust);

    if sequence.blends.len() > 1 {
        let (positions2, rotations2) = blend_pose(model, sequence, 1, frame, adjust);
        let s = f32::from(blending[0]) / 255.0;
        slerp_bones(&mut rotations, &mut positions, &rotations2, &positions2, s);

        if sequence.blends.len() == 4 {
            let (mut positions3, mut rotations3) = blend_pose(model, sequence, 2, frame, adjust);
            let (positions4, rotations4) = blend_pose(model, sequence, 3, frame, adjust);
            slerp_bones(
                &mut rotations3,
                &mut positions3,
                &rotations4,
                &positions4,
                s,
            );

            let s = f32::from(blending[1]) / 255.0;
            slerp_bones(&mut rotations, &mut positions, &rotations3, &positions3, s);
        }
    }

    (positions, rotations)
}

/// The legs of a player: a sequence of their own, at a frame the client
/// advances by how far the player moved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gait {
    pub sequence: usize,
    /// In frames of the sequence, not 0..=255.
    pub frame: f32,
}

/// Player sequences that move the whole body, legs included.
const DEATH_SEQUENCES: std::ops::RangeInclusive<usize> = 101..=159;
const EMOTION_SEQUENCES: std::ops::RangeInclusive<usize> = 198..=207;
const SWIM_SEQUENCES: [usize; 2] = [8, 9];
/// The walk gait, whose upper body turns a little less.
const WALK_SEQUENCE: usize = 3;
const WALK_YAW_BLEND: u8 = 26;
/// The bones from this one on follow the upper body sequence, until a bone
/// hangs off the pelvis again.
const SPINE_BONE: &str = "Bip01 Spine";
const PELVIS_BONE: &str = "Bip01 Pelvis";

/// The bones of a Counter-Strike player: the upper body from its sequence,
/// aimed through a grid of nine blends by `blending` (yaw, pitch), and the
/// legs from `gait`.
pub fn player_bone_matrices(
    model: &StudioModel,
    state: &AnimationState,
    gait: Gait,
    transition: Option<&Transition>,
    time: f32,
    root: &Matrix3x4,
) -> Vec<Matrix3x4> {
    let Some((sequence, frame)) = current_frame(model, state, time) else {
        return vec![*root; model.bones.len()];
    };
    let adjust = controller_adjustments(model, state);

    let mut blending = state.blending;
    if gait.sequence == WALK_SEQUENCE {
        blending[0] = blending[0].saturating_sub(WALK_YAW_BLEND);
    }
    let upper_body = |sequence: &Sequence, frame: f32, blending: [u8; 2]| {
        if sequence.blends.len() == 9 {
            grid_pose(model, sequence, frame, &adjust, blending)
        } else {
            blend_pose(model, sequence, 0, frame, &adjust)
        }
    };
    let (mut positions, mut rotations) = upper_body(sequence, frame, blending);

    if let Some(transition) = transition
        && let Some(previous) = model.sequences.get(transition.sequence)
    {
        // Counter-Strike's client overwrites the old blends with the
        // current ones each frame.
        let (old_positions, old_rotations) = upper_body(previous, transition.frame, blending);
        slerp_bones(
            &mut rotations,
            &mut positions,
            &old_rotations,
            &old_positions,
            transition.weight,
        );
    }

    let index = state.sequence.min(model.sequences.len() - 1);
    let whole_body = DEATH_SEQUENCES.contains(&state.sequence)
        || EMOTION_SEQUENCES.contains(&state.sequence)
        || SWIM_SEQUENCES.contains(&index);
    if !whole_body {
        let gait_sequence = model
            .sequences
            .get(gait.sequence)
            .unwrap_or(&model.sequences[0]);
        let (legs, leg_rotations) = blend_pose(model, gait_sequence, 0, gait.frame, &adjust);

        let mut copy = true;
        for (index, bone) in model.bones.iter().enumerate() {
            if bone.name == SPINE_BONE {
                copy = false;
            } else if bone
                .parent
                .is_some_and(|parent| model.bones[parent].name == PELVIS_BONE)
            {
                copy = true;
            }
            if copy {
                positions[index] = legs[index];
                rotations[index] = leg_rotations[index];
            }
        }
    }

    to_matrices(model, &positions, &rotations, root)
}

/// `StudioMergeBones`: the bones of a model carried by another, such as a
/// weapon in a player's hands. Bones named like one of the carrier's take
/// its matrix; the rest follow from them.
pub fn merged_bone_matrices(
    model: &StudioModel,
    state: &AnimationState,
    time: f32,
    root: &Matrix3x4,
    carrier: &StudioModel,
    carrier_bones: &[Matrix3x4],
) -> Vec<Matrix3x4> {
    let Some((sequence, frame)) = current_frame(model, state, time) else {
        return vec![*root; model.bones.len()];
    };
    let adjust = controller_adjustments(model, state);
    let (positions, rotations) = blend_pose(model, sequence, 0, frame, &adjust);

    let mut out: Vec<Matrix3x4> = Vec::with_capacity(model.bones.len());
    for (index, bone) in model.bones.iter().enumerate() {
        let carried = carrier
            .bones
            .iter()
            .position(|other| other.name == bone.name)
            .and_then(|other| carrier_bones.get(other));
        let world = match carried {
            Some(matrix) => *matrix,
            None => {
                let local = quaternion_matrix(rotations[index], positions[index]);
                let parent = bone.parent.map_or(root, |parent| &out[parent]);
                concat(parent, &local)
            }
        };
        out.push(world);
    }
    out
}

/// The sequence to show, the first when the index is out of range, and
/// its frame at `time`.
fn current_frame<'a>(
    model: &'a StudioModel,
    state: &AnimationState,
    time: f32,
) -> Option<(&'a Sequence, f32)> {
    let index = if state.sequence < model.sequences.len() {
        state.sequence
    } else {
        0
    };
    let sequence = model.sequences.get(index)?;
    Some((sequence, estimate_frame(sequence, state, time)))
}

/// The nine blends of a player sequence as a 3x3 grid: the yaw blend picks
/// a column pair, the pitch blend a row pair, each half of its range
/// stretched over the pair.
fn grid_pose(
    model: &StudioModel,
    sequence: &Sequence,
    frame: f32,
    adjust: &[f32],
    blending: [u8; 2],
) -> (Vec<[f32; 3]>, Vec<Quaternion>) {
    let half = |value: u8| {
        let value = f32::from(value);
        if value <= 127.0 {
            (false, value * 2.0)
        } else {
            (true, 2.0 * (value - 127.0))
        }
    };
    let (right, s) = half(blending[0]);
    let (down, t) = half(blending[1]);
    let first = usize::from(right) + 3 * usize::from(down);

    let pose = |blend| blend_pose(model, sequence, blend, frame, adjust);
    let (mut positions, mut rotations) = pose(first);
    let (positions2, rotations2) = pose(first + 1);
    let (mut positions3, mut rotations3) = pose(first + 3);
    let (positions4, rotations4) = pose(first + 4);

    let (s, t) = (s / 255.0, t / 255.0);
    slerp_bones(&mut rotations, &mut positions, &rotations2, &positions2, s);
    slerp_bones(
        &mut rotations3,
        &mut positions3,
        &rotations4,
        &positions4,
        s,
    );
    slerp_bones(&mut rotations, &mut positions, &rotations3, &positions3, t);
    (positions, rotations)
}

fn to_matrices(
    model: &StudioModel,
    positions: &[[f32; 3]],
    rotations: &[Quaternion],
    root: &Matrix3x4,
) -> Vec<Matrix3x4> {
    let mut out: Vec<Matrix3x4> = Vec::with_capacity(model.bones.len());
    for (index, bone) in model.bones.iter().enumerate() {
        let local = quaternion_matrix(rotations[index], positions[index]);
        let parent = bone.parent.map_or(root, |parent| &out[parent]);
        let world = concat(parent, &local);
        out.push(world);
    }
    out
}

/// `R_StudioCalcRotations` for one blend track.
fn blend_pose(
    model: &StudioModel,
    sequence: &Sequence,
    blend: usize,
    frame: f32,
    adjust: &[f32],
) -> (Vec<[f32; 3]>, Vec<Quaternion>) {
    let animation = &sequence.blends[blend];
    let mut frame = frame;
    if frame > sequence.frame_count.saturating_sub(1) as f32 {
        frame = 0.0;
    } else if frame < -0.01 {
        frame = -0.01;
    }
    let whole = frame as i32;
    let s = frame - whole as f32;
    let whole = whole.max(0) as usize;

    let mut positions = Vec::with_capacity(model.bones.len());
    let mut rotations = Vec::with_capacity(model.bones.len());
    for (index, bone) in model.bones.iter().enumerate() {
        let channel = |channel: usize, frame: usize| {
            let adjust = bone.controllers[channel]
                .and_then(|controller| adjust.get(controller))
                .copied()
                .unwrap_or(0.0);
            bone.value[channel]
                + f32::from(animation.raw(index, channel, frame)) * bone.scale[channel]
                + adjust
        };
        let v1: [f32; BONE_CHANNELS] = std::array::from_fn(|c| channel(c, whole));
        let v2: [f32; BONE_CHANNELS] = std::array::from_fn(|c| channel(c, whole + 1));

        positions.push(std::array::from_fn(|axis| {
            v1[axis] + s * (v2[axis] - v1[axis])
        }));

        let angles1 = [v1[3], v1[4], v1[5]];
        let angles2 = [v2[3], v2[4], v2[5]];
        rotations.push(if angles1 == angles2 {
            angle_quaternion(angles1)
        } else {
            slerp(angle_quaternion(angles1), angle_quaternion(angles2), s)
        });
    }

    if let Some(position) = positions.get_mut(sequence.motion_bone) {
        for (axis, flag) in [CONTROLLER_X, CONTROLLER_Y, CONTROLLER_Z]
            .into_iter()
            .enumerate()
        {
            if sequence.motion_type & flag != 0 {
                position[axis] = 0.0;
            }
        }
    }

    (positions, rotations)
}

fn slerp_bones(
    rotations: &mut [Quaternion],
    positions: &mut [[f32; 3]],
    rotations2: &[Quaternion],
    positions2: &[[f32; 3]],
    s: f32,
) {
    let s = s.clamp(0.0, 1.0);
    for (rotation, other) in rotations.iter_mut().zip(rotations2) {
        *rotation = slerp(*rotation, *other, s);
    }
    for (position, other) in positions.iter_mut().zip(positions2) {
        *position = std::array::from_fn(|axis| position[axis] + s * (other[axis] - position[axis]));
    }
}

/// `AngleQuaternion` for studio angles: radians, X, Y, Z rotations.
pub fn angle_quaternion(angles: [f32; 3]) -> Quaternion {
    let (sy, cy) = (angles[2] * 0.5).sin_cos();
    let (sp, cp) = (angles[1] * 0.5).sin_cos();
    let (sr, cr) = (angles[0] * 0.5).sin_cos();

    [
        sr * cp * cy - cr * sp * sy,
        cr * sp * cy + sr * cp * sy,
        cr * cp * sy - sr * sp * cy,
        cr * cp * cy + sr * sp * sy,
    ]
}

/// `QuaternionSlerp`: takes the shorter way round.
pub fn slerp(p: Quaternion, q: Quaternion, t: f32) -> Quaternion {
    let mut a = 0.0;
    let mut b = 0.0;
    for i in 0..4 {
        a += (p[i] - q[i]) * (p[i] - q[i]);
        b += (p[i] + q[i]) * (p[i] + q[i]);
    }
    let q = if a > b { q.map(|value| -value) } else { q };

    let cosom = p[0] * q[0] + p[1] * q[1] + p[2] * q[2] + p[3] * q[3];
    if 1.0 + cosom > 0.000001 {
        let (sclp, sclq) = if 1.0 - cosom > 0.000001 {
            let omega = cosom.acos();
            let sinom = omega.sin();
            (((1.0 - t) * omega).sin() / sinom, (t * omega).sin() / sinom)
        } else {
            (1.0 - t, t)
        };
        std::array::from_fn(|i| sclp * p[i] + sclq * q[i])
    } else {
        let perpendicular = [-q[1], q[0], -q[3], q[2]];
        let sclp = ((1.0 - t) * (0.5 * std::f32::consts::PI)).sin();
        let sclq = (t * (0.5 * std::f32::consts::PI)).sin();
        let mut out = perpendicular;
        for i in 0..3 {
            out[i] = sclp * p[i] + sclq * perpendicular[i];
        }
        out
    }
}

/// `Matrix3x4_FromOriginQuat`.
pub fn quaternion_matrix(q: Quaternion, origin: [f32; 3]) -> Matrix3x4 {
    [
        [
            1.0 - 2.0 * q[1] * q[1] - 2.0 * q[2] * q[2],
            2.0 * q[0] * q[1] - 2.0 * q[3] * q[2],
            2.0 * q[0] * q[2] + 2.0 * q[3] * q[1],
            origin[0],
        ],
        [
            2.0 * q[0] * q[1] + 2.0 * q[3] * q[2],
            1.0 - 2.0 * q[0] * q[0] - 2.0 * q[2] * q[2],
            2.0 * q[1] * q[2] - 2.0 * q[3] * q[0],
            origin[1],
        ],
        [
            2.0 * q[0] * q[2] - 2.0 * q[3] * q[1],
            2.0 * q[1] * q[2] + 2.0 * q[3] * q[0],
            1.0 - 2.0 * q[0] * q[0] - 2.0 * q[1] * q[1],
            origin[2],
        ],
    ]
}

/// `a * b` for affine 3x4 matrices.
pub fn concat(a: &Matrix3x4, b: &Matrix3x4) -> Matrix3x4 {
    std::array::from_fn(|row| {
        std::array::from_fn(|column| {
            let rotated =
                a[row][0] * b[0][column] + a[row][1] * b[1][column] + a[row][2] * b[2][column];
            if column == 3 {
                rotated + a[row][3]
            } else {
                rotated
            }
        })
    })
}

/// `Matrix3x4_CreateFromEntity` for studio models, whose pitch the engine
/// negates first.
pub fn entity_matrix(origin: [f32; 3], angles: [f32; 3]) -> Matrix3x4 {
    let [pitch, yaw, roll] = angles;
    let (sy, cy) = yaw.to_radians().sin_cos();
    let (sp, cp) = (-pitch).to_radians().sin_cos();
    let (sr, cr) = roll.to_radians().sin_cos();

    [
        [
            cp * cy,
            sr * sp * cy - cr * sy,
            cr * sp * cy + sr * sy,
            origin[0],
        ],
        [
            cp * sy,
            sr * sp * sy + cr * cy,
            cr * sp * sy - sr * cy,
            origin[1],
        ],
        [-sp, sr * cp, cr * cp, origin[2]],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn quarter_turn_about_z() {
        let q = angle_quaternion([0.0, 0.0, std::f32::consts::FRAC_PI_2]);
        let m = quaternion_matrix(q, [1.0, 2.0, 3.0]);

        // X goes to Y.
        assert!(close(m[0][0], 0.0) && close(m[1][0], 1.0) && close(m[2][0], 0.0));
        assert_eq!([m[0][3], m[1][3], m[2][3]], [1.0, 2.0, 3.0]);
    }

    #[test]
    fn slerp_ends_and_middle() {
        let a = angle_quaternion([0.0, 0.0, 0.0]);
        let b = angle_quaternion([0.0, 0.0, 1.0]);

        assert_eq!(slerp(a, b, 0.0), a);
        let mid = slerp(a, b, 0.5);
        let expected = angle_quaternion([0.0, 0.0, 0.5]);
        assert!((0..4).all(|i| close(mid[i], expected[i])));
    }

    #[test]
    fn concat_applies_parent_after_child() {
        let parent = entity_matrix([10.0, 0.0, 0.0], [0.0, 90.0, 0.0]);
        let child = quaternion_matrix([0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);

        let world = concat(&parent, &child);

        // The child's offset along X turns to Y under a 90 degree yaw.
        assert!(close(world[0][3], 10.0) && close(world[1][3], 1.0));
    }

    #[test]
    fn studio_pitch_is_negated() {
        let m = entity_matrix([0.0; 3], [30.0, 0.0, 0.0]);

        // Positive pitch lifts the model's front.
        assert!(m[2][0] > 0.0);
    }
}
