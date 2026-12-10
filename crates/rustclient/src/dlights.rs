//! Dynamic and entity lights: allocated the way `CL_AllocDlight` /
//! `CL_AllocElight` do, decayed each frame, folded into studio lighting,
//! and uploaded as additive world lights in `world.wgsl`.

use glam::Vec3;

use crate::world_trace::{Hull, WorldTrace};

/// Client `MAX_DLIGHTS` (≥2× GoldSrc 32).
const MAX_DLIGHTS: usize = 64;
/// Client `MAX_ELIGHTS` (≥2× GoldSrc 64).
const MAX_ELIGHTS: usize = 128;
/// Ignore lights weaker than this at the model, as the studio path does.
const MIN_STRENGTH: f32 = 0.05;
/// How hard a nearby light pushes ambient, before clamping.
const AMBIENT_SCALE: f32 = 128.0;
/// Xash `FLASHLIGHT_DISTANCE`.
const FLASHLIGHT_DISTANCE: f32 = 2000.0;
/// Xash flashlight dlight radius.
const FLASHLIGHT_RADIUS: f32 = 80.0;
/// Key used for the local player's flashlight dlight (`CL_AllocDlight`).
pub const LOCAL_FLASHLIGHT_KEY: i32 = -1;

#[derive(Debug, Clone, Copy, Default)]
struct Light {
    origin: Vec3,
    radius: f32,
    color: [u8; 3],
    die: f32,
    decay: f32,
    key: i32,
}

/// One active light at a point in time, after decay.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveLight {
    pub origin: Vec3,
    pub radius: f32,
    pub color: [u8; 3],
}

pub struct Dlights {
    dynamic: [Light; MAX_DLIGHTS],
    entity: [Light; MAX_ELIGHTS],
    /// Last time `decay` ran.
    stepped_at: Option<f32>,
}

impl Default for Dlights {
    fn default() -> Self {
        Dlights {
            dynamic: [Light::default(); MAX_DLIGHTS],
            entity: [Light::default(); MAX_ELIGHTS],
            stepped_at: None,
        }
    }
}

impl Dlights {
    /// `CL_AllocDlight`: a world-affecting light keyed by `key` (0 = free slot).
    pub fn alloc_dynamic(
        &mut self,
        key: i32,
        origin: Vec3,
        radius: f32,
        color: [u8; 3],
        die: f32,
        decay: f32,
    ) {
        alloc(&mut self.dynamic, key, origin, radius, color, die, decay);
    }

    /// `CL_AllocElight`: a studio-only light keyed by `key`.
    pub fn alloc_entity(
        &mut self,
        key: i32,
        origin: Vec3,
        radius: f32,
        color: [u8; 3],
        die: f32,
        decay: f32,
    ) {
        alloc(&mut self.entity, key, origin, radius, color, die, decay);
    }

    /// Shrinks radii by decay since the last call and clears dead lights.
    pub fn decay(&mut self, time: f32) {
        let dt = self.stepped_at.map_or(0.0, |at| (time - at).max(0.0));
        self.stepped_at = Some(time);
        decay_list(&mut self.dynamic, time, dt);
        decay_list(&mut self.entity, time, dt);
    }

    /// Live lights that still have a radius at `time`.
    pub fn active(&self, time: f32) -> Vec<ActiveLight> {
        self.dynamic
            .iter()
            .chain(self.entity.iter())
            .filter(|light| light.radius > 0.0 && light.die >= time)
            .map(ActiveLight::from)
            .collect()
    }

    /// World-affecting `cl_dlights` only (not studio elights).
    pub fn active_dynamic(&self, time: f32) -> Vec<ActiveLight> {
        self.dynamic
            .iter()
            .filter(|light| light.radius > 0.0 && light.die >= time)
            .map(ActiveLight::from)
            .collect()
    }

    /// Xash `CL_UpdateFlashlight`: trace from the eye along `forward` and
    /// place a short-lived dlight at the hit with distance falloff.
    pub fn update_flashlight(
        &mut self,
        key: i32,
        eye: Vec3,
        forward: Vec3,
        time: f32,
        world: &WorldTrace,
    ) {
        let end = eye + forward * FLASHLIGHT_DISTANCE;
        let trace = world.trace_model(0, Hull::Point, Vec3::ZERO, eye, end);
        let hit = if trace.hit() { trace.end } else { end };
        let falloff_dist = trace.fraction * FLASHLIGHT_DISTANCE;
        let falloff = if falloff_dist < 500.0 {
            1.0
        } else {
            500.0 / falloff_dist
        };
        let falloff = falloff * falloff;
        let level = (falloff * 255.0).clamp(0.0, 255.0) as u8;
        self.alloc_dynamic(
            key,
            hit,
            FLASHLIGHT_RADIUS,
            [level, level, level],
            time + 0.01,
            0.0,
        );
    }
}

impl From<&Light> for ActiveLight {
    fn from(light: &Light) -> Self {
        ActiveLight {
            origin: light.origin,
            radius: light.radius,
            color: light.color,
        }
    }
}

fn alloc(
    lights: &mut [Light],
    key: i32,
    origin: Vec3,
    radius: f32,
    color: [u8; 3],
    die: f32,
    decay: f32,
) {
    let index = if key != 0 {
        lights.iter().position(|light| light.key == key)
    } else {
        None
    }
    .or_else(|| {
        lights
            .iter()
            .position(|light| light.key == 0 && light.radius <= 0.0)
    })
    .unwrap_or(0);
    lights[index] = Light {
        origin,
        radius,
        color,
        die,
        decay,
        key,
    };
}

fn decay_list(lights: &mut [Light], time: f32, dt: f32) {
    for light in lights {
        if light.radius <= 0.0 {
            continue;
        }
        if light.die < time {
            *light = Light::default();
            continue;
        }
        light.radius -= dt * light.decay;
        if light.radius <= 0.0 {
            *light = Light::default();
        }
    }
}

/// Adds nearby dynamic lights into a studio `ModelLight`, approximating
/// the engine's local elight contribution as ambient.
pub fn light_model(
    ambient: &mut f32,
    shade: &mut f32,
    color: &mut Vec3,
    origin: Vec3,
    lights: &[ActiveLight],
) {
    let mut added = Vec3::ZERO;
    let mut strength_sum = 0.0;
    for light in lights {
        let delta = origin - light.origin;
        let dist2 = delta.length_squared();
        let radius2 = light.radius * light.radius;
        if radius2 <= 0.0 {
            continue;
        }
        let strength = if dist2 > radius2 {
            radius2 / dist2
        } else {
            1.0
        };
        if strength < MIN_STRENGTH {
            continue;
        }
        let rgb = Vec3::new(
            light.color[0] as f32,
            light.color[1] as f32,
            light.color[2] as f32,
        ) / 255.0;
        added += rgb * strength;
        strength_sum += strength;
    }
    if strength_sum <= 0.0 {
        return;
    }
    *ambient = (*ambient + strength_sum * AMBIENT_SCALE).min(255.0);
    let mixed = *color + added;
    let brightest = mixed.max_element().max(1e-6);
    *color = mixed / brightest;
    if *ambient + *shade > 255.0 {
        *shade = (255.0 - *ambient).max(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyed_alloc_replaces_same_key() {
        let mut lights = Dlights::default();
        lights.alloc_dynamic(7, Vec3::ZERO, 100.0, [255, 0, 0], 1.0, 0.0);
        lights.alloc_dynamic(7, Vec3::X, 50.0, [0, 255, 0], 2.0, 10.0);
        let active = lights.active(0.0);
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].origin, Vec3::X);
        assert_eq!(active[0].radius, 50.0);
    }

    #[test]
    fn decay_shrinks_and_clears() {
        let mut lights = Dlights::default();
        lights.alloc_dynamic(0, Vec3::ZERO, 100.0, [255, 255, 255], 10.0, 50.0);
        lights.decay(0.0);
        lights.decay(1.0);
        let active = lights.active(1.0);
        assert_eq!(active.len(), 1);
        assert!((active[0].radius - 50.0).abs() < 0.01);
        lights.decay(3.0);
        assert!(lights.active(3.0).is_empty());
    }

    #[test]
    fn nearby_light_raises_ambient() {
        let mut ambient = 32.0;
        let mut shade = 64.0;
        let mut color = Vec3::ONE;
        light_model(
            &mut ambient,
            &mut shade,
            &mut color,
            Vec3::ZERO,
            &[ActiveLight {
                origin: Vec3::ZERO,
                radius: 200.0,
                color: [255, 200, 100],
            }],
        );
        assert!(ambient > 32.0);
        assert!(color.x >= color.z);
    }
}
