//! Beams a server asks for with `svc_temp_entity`: straight or noisy
//! beams between points and entities, trails behind entities and growing
//! cylinders. Made as the engine's `cl_efx.c` makes them and drawn as its
//! `gl_beams.c` draws them, as quads through the sprite renderer.

use std::f32::consts::TAU;

use glam::Vec3;
use protocol::temp_entity::{TempEntity, kind};
use sprite::Sprite;

use crate::render_fx::{FxRandom, RenderMode, SortKey};
use crate::sprites::{SpriteDraw, View};

const START_ENTITY: u32 = 0x1;
const END_ENTITY: u32 = 0x2;
const FADE_IN: u32 = 0x4;
const FADE_OUT: u32 = 0x8;
const SOLID: u32 = 0x20;
const SHADE_IN: u32 = 0x40;
const SHADE_OUT: u32 = 0x80;
/// Set on beams sent with no life: they stay until killed.
const FOREVER: u32 = 0x8000_0000;

/// Points of the noise table, less one.
const NOISE_DIVISIONS: usize = 64;
const MAX_SEGMENTS: usize = 64;
/// Circle beams are not capped by the engine; this only guards the
/// vertex count.
const MAX_CIRCLE_SEGMENTS: usize = 512;
/// A trail gets a new point once its entity is this far from the last.
const TRAIL_SPACING: f32 = 32.0;
/// Beams shorter than this are not drawn.
const MIN_LENGTH: f32 = 0.1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// From `source` to `target`, bent by noise.
    Segments,
    /// A trail of points left behind the start entity.
    Follow,
    /// A ring that grows out from `source`.
    Cylinder,
}

#[derive(Debug, Clone, PartialEq)]
struct TrailPoint {
    origin: Vec3,
    die: f32,
}

#[derive(Debug, Clone)]
struct Beam {
    shape: Shape,
    flags: u32,
    source: Vec3,
    target: Vec3,
    start_entity: i32,
    end_entity: i32,
    /// Index into the sprite scene's models.
    model: usize,
    start_frame: f32,
    frame_rate: f32,
    /// Grows by a second a second; scrolls the texture, and is the radius
    /// scale of a cylinder.
    freq: f32,
    die: f32,
    width: f32,
    /// The noise; for a trail, the life of its points.
    amplitude: f32,
    color: [f32; 3],
    brightness: f32,
    speed: f32,
    segments: usize,
    noise: [f32; NOISE_DIVISIONS + 1],
    /// A trail's points, newest first.
    trail: Vec<TrailPoint>,
}

#[derive(Default)]
pub struct Beams {
    list: Vec<Beam>,
    random: FxRandom,
    /// The time of the last draw, which the beams moved on from.
    drawn_at: Option<f32>,
}

impl Beams {
    /// Starts the beam of `te`, received at `time`. `sprite` turns a model
    /// index of the server into a loaded sprite. Kinds that are not beams
    /// are left alone.
    pub fn spawn(&mut self, te: &TempEntity, time: f32, sprite: impl Fn(i32) -> Option<usize>) {
        if te.kind == kind::KILL_BEAM {
            self.kill(te.start_entity, time);
            return;
        }

        let (shape, flags) = match te.kind {
            kind::BEAM_POINTS => (Shape::Segments, 0),
            kind::BEAM_ENT_POINT => (Shape::Segments, START_ENTITY),
            kind::BEAM_ENTS => (Shape::Segments, START_ENTITY | END_ENTITY),
            kind::BEAM_FOLLOW => (Shape::Follow, START_ENTITY),
            kind::BEAM_CYLINDER => (Shape::Cylinder, 0),
            _ => return,
        };
        let Some(model) = sprite(te.model) else {
            return;
        };

        let color =
            [te.color[0], te.color[1], te.color[2]].map(|channel| f32::from(channel) / 255.0);
        let brightness = f32::from(te.color[3]) / 255.0;
        let source = if flags & START_ENTITY != 0 {
            Vec3::ZERO
        } else {
            Vec3::from_array(te.origin)
        };
        let target = if shape == Shape::Follow {
            Vec3::ZERO
        } else {
            Vec3::from_array(te.end)
        };
        // A trail's noise is the life of its points, and it scrolls at one.
        let (amplitude, speed, start_frame, frame_rate) = if shape == Shape::Follow {
            (te.life, 1.0, 0.0, 1.0)
        } else {
            (te.noise, te.speed, te.start_frame as f32, te.frame_rate)
        };
        let forever = te.life == 0.0 && shape != Shape::Follow;

        self.list.push(Beam {
            shape,
            flags: flags | if forever { FOREVER } else { 0 },
            source,
            target,
            start_entity: te.start_entity,
            end_entity: te.end_entity,
            model,
            start_frame,
            frame_rate,
            freq: speed * time,
            die: time + te.life,
            width: te.width,
            amplitude,
            color,
            brightness,
            speed,
            segments: segment_count((target - source).length(), amplitude),
            noise: [0.0; NOISE_DIVISIONS + 1],
            trail: Vec::new(),
        });
    }

    /// `R_BeamKill`: beams from `entity` stop following it and go, but a
    /// trail keeps the points it left; beams to it go.
    fn kill(&mut self, entity: i32, time: f32) {
        for beam in &mut self.list {
            if beam.flags & START_ENTITY != 0 && beam.start_entity == entity {
                if beam.shape != Shape::Follow {
                    beam.die = time;
                }
                beam.flags &= !START_ENTITY;
            }
            if beam.flags & END_ENTITY != 0 && beam.end_entity == entity {
                beam.die = time;
                beam.flags &= !END_ENTITY;
            }
        }
    }

    /// Moves the beams on to `time`, drops those that are over and returns
    /// the quads of the rest. `point` finds where an entity, or one of its
    /// attachments, is.
    pub fn draws(
        &mut self,
        time: f32,
        view: &View,
        models: &[Sprite],
        point: impl Fn(i32) -> Option<Vec3>,
    ) -> Vec<SpriteDraw> {
        let frame_time = self
            .drawn_at
            .map_or(0.0, |drawn_at| (time - drawn_at).max(0.0));
        self.drawn_at = Some(time);

        for beam in &mut self.list {
            beam.trail.retain(|point| point.die >= time);
        }
        self.list.retain(|beam| {
            beam.flags & FOREVER != 0
                || (beam.shape == Shape::Follow && !beam.trail.is_empty())
                || beam.die > time
        });

        let mut draws = Vec::new();
        for beam in &mut self.list {
            beam.freq += frame_time;
            if frame_time != 0.0 && beam.amplitude != 0.0 && beam.shape == Shape::Segments {
                beam.noise = [0.0; NOISE_DIVISIONS + 1];
                fractal_noise(&mut beam.noise, &mut self.random);
            }
            beam.draw(time, view, models, &point, &mut draws);
        }
        draws
    }
}

impl Beam {
    fn draw(
        &mut self,
        time: f32,
        view: &View,
        models: &[Sprite],
        point: &impl Fn(i32) -> Option<Vec3>,
        draws: &mut Vec<SpriteDraw>,
    ) {
        if !self.follow_entities(time, point) {
            return;
        }
        if self.shape != Shape::Follow && (self.target - self.source).length() < MIN_LENGTH {
            return;
        }

        let alpha = if self.flags & (FADE_IN | FADE_OUT) != 0 {
            let left = self.freq + (self.die - time);
            let t = if left != 0.0 {
                1.0 - self.freq / left
            } else {
                0.0
            };
            if self.flags & FADE_IN != 0 {
                t * self.brightness
            } else {
                (1.0 - t) * self.brightness
            }
        } else {
            self.brightness
        };

        let model = &models[self.model];
        let frame_count = model.frames.len().max(1) as i32;
        let frame = ((self.start_frame + self.frame_rate * time) as i32).rem_euclid(frame_count);
        let mut quads = Quads {
            model: self.model,
            image: model.image(frame, time),
            mode: if self.flags & SOLID != 0 {
                RenderMode::Normal
            } else {
                RenderMode::TransAdd
            },
            // The triangle API's colors: added beams are the color scaled
            // by their alpha and the brightness at each point.
            color: self.color.map(|channel| channel * alpha),
            sort: None,
            draws,
        };

        match self.shape {
            Shape::Segments => {
                quads.sort = Some(SortKey::new(
                    (view.eye - (self.source + self.target) * 0.5).length_squared(),
                    quads.mode,
                ));
                self.draw_segments(view, &mut quads);
            }
            Shape::Follow => self.draw_trail(time, view, &mut quads),
            Shape::Cylinder => {
                quads.sort = Some(SortKey::new(
                    (view.eye - self.source).length_squared(),
                    quads.mode,
                ));
                self.draw_cylinder(&mut quads);
            }
        }
    }

    /// `R_BeamRecomputeEndpoints`: moves the ends to their entities.
    /// Returns false when the beam is not drawn this frame.
    fn follow_entities(&mut self, time: f32, point: &impl Fn(i32) -> Option<Vec3>) -> bool {
        if self.flags & (START_ENTITY | END_ENTITY) == 0 {
            return true;
        }
        if self.flags & START_ENTITY != 0 {
            match point(self.start_entity) {
                Some(at) => self.source = at,
                None if self.flags & FOREVER == 0 => self.flags &= !START_ENTITY,
                None => {}
            }
        }
        if self.flags & END_ENTITY != 0 {
            match point(self.end_entity) {
                Some(at) => self.target = at,
                None => {
                    if self.flags & FOREVER == 0 {
                        self.flags &= !END_ENTITY;
                        self.die = time;
                    }
                    return false;
                }
            }
        }
        if self.shape != Shape::Follow {
            self.segments = segment_count((self.target - self.source).length(), self.amplitude);
        }
        true
    }

    /// `R_DrawSegs`: a ribbon facing the eye from `source` to `target`,
    /// bent sideways by the noise table, its texture scrolling at `speed`.
    fn draw_segments(&self, view: &View, quads: &mut Quads) {
        let delta = self.target - self.source;
        let length = delta.length();
        let mut segments = self.segments;
        if segments < 2 {
            return;
        }
        // Segments no shorter than the beam is wide.
        let max_width = self.width * 0.5;
        if length / ((segments - 1) as f32) < max_width * 1.414 {
            segments = ((length / (max_width * 1.414)) as usize + 1).max(2);
        }
        let segments = segments.min(MAX_SEGMENTS);

        let div = 1.0 / (segments - 1) as f32;
        let scaled_length = length * 0.01;
        let v_step = scaled_length * div;
        let v_start = (self.freq * self.speed).rem_euclid(1.0);
        let scale = self.amplitude * scaled_length * 2.0;
        let noise_step = ((NOISE_DIVISIONS - 1) as f32 * div * 65536.0) as usize;
        let side = view.forward.cross(delta / length).normalize_or_zero();

        let points: Vec<(Vec3, f32, f32)> = (0..segments)
            .map(|index| {
                let fraction = index as f32 * div;
                let mut at = self.source + delta * fraction;
                if self.amplitude != 0.0 {
                    let noise = self.noise[((index * noise_step) >> 16).min(NOISE_DIVISIONS)];
                    at += side * (noise * scale);
                }
                (at, v_start + index as f32 * v_step, self.shade(fraction))
            })
            .collect();

        // Each point faces the eye across the segments on either side.
        let segment_normals: Vec<Vec3> = points
            .windows(2)
            .map(|pair| {
                (pair[0].0 - pair[1].0)
                    .cross(pair[0].0 - view.eye)
                    .normalize_or_zero()
            })
            .collect();
        let normals: Vec<Vec3> = (0..segments)
            .map(|index| match index {
                0 => segment_normals[0],
                _ if index == segments - 1 => segment_normals[index - 1],
                _ => (segment_normals[index - 1] + segment_normals[index]).normalize_or_zero(),
            })
            .collect();

        for index in 0..segments - 1 {
            let (near, near_v, near_shade) = points[index];
            let (far, far_v, far_shade) = points[index + 1];
            let near_side = normals[index] * self.width;
            let far_side = normals[index + 1] * self.width;
            quads.push(
                [
                    near - near_side,
                    near + near_side,
                    far + far_side,
                    far - far_side,
                ],
                [[1.0, near_v], [0.0, near_v], [0.0, far_v], [1.0, far_v]],
                [near_shade, near_shade, far_shade, far_shade],
            );
        }
    }

    /// How bright a segments beam is `fraction` along it.
    fn shade(&self, fraction: f32) -> f32 {
        match (self.flags & SHADE_IN != 0, self.flags & SHADE_OUT != 0) {
            (true, true) => fraction.min(1.0 - fraction),
            (true, false) => fraction,
            (false, true) => 1.0 - fraction,
            (false, false) => 1.0,
        }
    }

    /// `R_DrawBeamFollow`: the trail from the entity back through the
    /// points it left, each fading over the trail's life.
    fn draw_trail(&mut self, time: f32, view: &View, quads: &mut Quads) {
        let life = self.amplitude;
        if life <= 0.0 {
            return;
        }
        if self.flags & START_ENTITY != 0
            && self
                .trail
                .first()
                .is_none_or(|head| (head.origin - self.source).length() >= TRAIL_SPACING)
        {
            self.trail.insert(
                0,
                TrailPoint {
                    origin: self.source,
                    die: time + life,
                },
            );
        }

        // The entity, then its points; the oldest has faded out.
        let mut points = Vec::with_capacity(self.trail.len() + 1);
        if self
            .trail
            .first()
            .is_none_or(|head| head.origin != self.source)
        {
            points.push((self.source, (self.die - time) / life));
        }
        let last = self.trail.len().saturating_sub(1);
        for (index, point) in self.trail.iter().enumerate() {
            let fraction = if index < last {
                (point.die - time) / life
            } else {
                0.0
            };
            points.push((point.origin, fraction));
        }
        if points.len() < 2 {
            return;
        }

        quads.sort = Some(SortKey::new(
            (view.eye - points[0].0).length_squared(),
            quads.mode,
        ));
        let screen = |at: Vec3| {
            let to = at - view.eye;
            let depth = to.dot(view.forward).max(0.001);
            (to.dot(view.right) / depth, to.dot(view.up) / depth)
        };
        // Across the trail as it shows on the screen.
        let across = |from: Vec3, to: Vec3| {
            let (x0, y0) = screen(from);
            let (x1, y1) = screen(to);
            let (dx, dy) = (x1 - x0, y1 - y0);
            let length = (dx * dx + dy * dy).sqrt();
            if length == 0.0 {
                return Vec3::ZERO;
            }
            view.right * (-dy / length) + view.up * (dx / length)
        };

        let mut last_normal = across(points[0].0, points[1].0);
        for pair in points.windows(2) {
            let (newer, newer_fraction) = pair[0];
            let (older, older_fraction) = pair[1];
            let normal = across(newer, older);
            let newer_side = last_normal * self.width;
            let older_side = normal * self.width;
            let newer_shade = newer_fraction.clamp(0.0, 1.0);
            let older_shade = older_fraction.clamp(0.0, 1.0);
            quads.push(
                [
                    older + older_side,
                    newer + newer_side,
                    newer - newer_side,
                    older - older_side,
                ],
                [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]],
                [older_shade, newer_shade, newer_shade, older_shade],
            );
            last_normal = normal;
        }
    }

    /// `R_DrawCylinder`: a band around `source` whose radius is `freq`
    /// times the height between the two points, fading out at its top.
    fn draw_cylinder(&self, quads: &mut Quads) {
        let delta = self.target - self.source;
        let segments = self.segments.clamp(2, MAX_CIRCLE_SEGMENTS);
        let div = 1.0 / (segments - 1) as f32;
        let length = (delta.length() * 0.01).max(0.5);
        let v_step = length * div;
        let v_start = (self.freq * self.speed).rem_euclid(1.0);
        let inner = self.freq * delta.z;
        let outer = self.freq * (delta.z + self.width);

        let ring: Vec<(Vec3, Vec3, f32)> = (0..segments)
            .map(|index| {
                let (sin, cos) = (index as f32 * div * TAU).sin_cos();
                let top = self.source + Vec3::new(sin * inner, cos * inner, self.width);
                let bottom = self.source + Vec3::new(sin * outer, cos * outer, -self.width);
                (top, bottom, v_start + index as f32 * v_step)
            })
            .collect();
        for pair in ring.windows(2) {
            let (top, bottom, v) = pair[0];
            let (next_top, next_bottom, next_v) = pair[1];
            quads.push(
                [bottom, top, next_top, next_bottom],
                [[0.0, v], [1.0, v], [1.0, next_v], [0.0, next_v]],
                [1.0, 0.0, 0.0, 1.0],
            );
        }
    }
}

/// Collects one beam's quads.
struct Quads<'a> {
    model: usize,
    image: usize,
    mode: RenderMode,
    color: [f32; 3],
    sort: Option<SortKey>,
    draws: &'a mut Vec<SpriteDraw>,
}

impl Quads<'_> {
    fn push(&mut self, corners: [Vec3; 4], uvs: [[f32; 2]; 4], shades: [f32; 4]) {
        let [red, green, blue] = self.color;
        self.draws.push(SpriteDraw {
            model: self.model,
            image: self.image,
            corners,
            uvs,
            colors: shades.map(|shade| [red * shade, green * shade, blue * shade, 1.0]),
            repeat: true,
            mode: self.mode,
            sort: self.sort,
        });
    }
}

/// The segments `R_BeamSetup` gives a beam `length` long.
fn segment_count(length: f32, amplitude: f32) -> usize {
    let per_unit = if amplitude >= 0.5 { 0.25 } else { 0.075 };
    (length * per_unit) as usize + 3
}

/// Midpoint displacement between the ends of `noise`, by up to an eighth
/// of the span at each level.
fn fractal_noise(noise: &mut [f32], random: &mut FxRandom) {
    let span = noise.len() - 1;
    let middle = span / 2;
    if middle == 0 {
        return;
    }
    let offset = (random.next() & 0xffff) as f32 / 65535.0 * 0.25 - 0.125;
    noise[middle] = (noise[0] + noise[span]) * 0.5 + span as f32 * offset;
    if middle > 1 {
        fractal_noise(&mut noise[..=middle], random);
        fractal_noise(&mut noise[middle..], random);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_counts_grow_with_length_and_noise() {
        assert_eq!(segment_count(100.0, 0.0), 10);
        assert_eq!(segment_count(100.0, 0.5), 28);
    }

    #[test]
    fn noise_keeps_its_ends_and_stays_in_bounds() {
        let mut noise = [0.0; NOISE_DIVISIONS + 1];
        fractal_noise(&mut noise, &mut FxRandom::default());
        assert_eq!(noise[0], 0.0);
        assert_eq!(noise[NOISE_DIVISIONS], 0.0);
        // Each level adds at most an eighth of its span: 8 + 4 + ... < 16.
        assert!(noise.iter().all(|value| value.abs() < 16.0));
        assert!(noise.iter().any(|&value| value != 0.0));
    }

    #[test]
    fn kill_ends_beams_on_the_entity_but_keeps_trails() {
        let te = |kind, life| TempEntity {
            kind,
            start_entity: 5,
            life,
            ..TempEntity::default()
        };
        let mut beams = Beams::default();
        beams.spawn(&te(kind::BEAM_ENT_POINT, 0.0), 1.0, |_| Some(0));
        beams.spawn(&te(kind::BEAM_FOLLOW, 2.0), 1.0, |_| Some(0));
        beams.spawn(&te(kind::KILL_BEAM, 0.0), 1.5, |_| Some(0));

        assert_eq!(beams.list[0].die, 1.5);
        assert_eq!(beams.list[0].flags & START_ENTITY, 0);
        assert_eq!(beams.list[1].die, 3.0);
        assert_eq!(beams.list[1].flags & START_ENTITY, 0);
    }
}
