use glam::camera::rh::{proj, view};
use glam::{Mat4, Vec3};

/// Horizontal field of view, the stock `default_fov`.
const HORIZONTAL_FOV_DEGREES: f32 = 90.0;
const NEAR: f32 = 4.0;
const FAR: f32 = 16384.0;
const PITCH_LIMIT: f32 = 89.0;

/// A free-flying camera in GoldSrc world space: X forward at yaw 0, Y left,
/// Z up. Angles are in degrees, and a positive pitch looks down, as in the
/// engine.
pub struct Camera {
    pub origin: Vec3,
    pub pitch: f32,
    pub yaw: f32,
}

impl Camera {
    pub fn forward(&self) -> Vec3 {
        let (pitch_sin, pitch_cos) = self.pitch.to_radians().sin_cos();
        let (yaw_sin, yaw_cos) = self.yaw.to_radians().sin_cos();

        Vec3::new(pitch_cos * yaw_cos, pitch_cos * yaw_sin, -pitch_sin)
    }

    pub fn right(&self) -> Vec3 {
        let (yaw_sin, yaw_cos) = self.yaw.to_radians().sin_cos();

        Vec3::new(yaw_sin, -yaw_cos, 0.0)
    }

    pub fn turn(&mut self, pitch_delta: f32, yaw_delta: f32) {
        self.pitch = (self.pitch + pitch_delta).clamp(-PITCH_LIMIT, PITCH_LIMIT);
        self.yaw = (self.yaw + yaw_delta).rem_euclid(360.0);
    }

    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        // The field of view is horizontal, so a wider window shows less
        // vertically instead of more horizontally.
        let half_horizontal = (HORIZONTAL_FOV_DEGREES * 0.5).to_radians();
        let vertical = 2.0 * (half_horizontal.tan() / aspect).atan();

        let projection = proj::directx::perspective(vertical, aspect, NEAR, FAR);
        let view = view::look_to_mat4(self.origin, self.forward(), Vec3::Z);

        projection * view
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera(pitch: f32, yaw: f32) -> Camera {
        Camera {
            origin: Vec3::ZERO,
            pitch,
            yaw,
        }
    }

    #[test]
    fn yaw_zero_looks_along_x() {
        assert!(camera(0.0, 0.0).forward().abs_diff_eq(Vec3::X, 1e-6));
        assert!(camera(0.0, 90.0).forward().abs_diff_eq(Vec3::Y, 1e-6));
    }

    #[test]
    fn positive_pitch_looks_down() {
        assert!(camera(30.0, 0.0).forward().z < 0.0);
    }

    #[test]
    fn right_is_clockwise_from_forward() {
        assert!(camera(0.0, 0.0).right().abs_diff_eq(-Vec3::Y, 1e-6));
    }

    #[test]
    fn pitch_stops_short_of_vertical() {
        let mut camera = camera(0.0, 0.0);
        camera.turn(500.0, 0.0);

        assert_eq!(camera.pitch, PITCH_LIMIT);
    }
}
