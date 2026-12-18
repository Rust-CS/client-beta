//! What the camera can see at all: the six planes of its view.

use glam::{Mat4, Vec3, Vec4, Vec4Swizzles};

pub struct Frustum {
    /// Points with a negative distance to any of these are out of sight.
    planes: [Vec4; 6],
}

impl Frustum {
    pub fn new(view_projection: Mat4) -> Self {
        let [x, y, z, w] = [0, 1, 2, 3].map(|row| view_projection.row(row));
        Frustum {
            planes: [w + x, w - x, w + y, w - y, z, w - z],
        }
    }

    /// Whether some plane has all of `points` behind it. A shape with these
    /// corners is then off the screen; one near a corner of the view may be
    /// off the screen and still get `false`.
    pub fn hides(&self, points: &[Vec3]) -> bool {
        self.planes.iter().any(|plane| {
            points
                .iter()
                .all(|&point| plane.dot(point.extend(1.0)) < 0.0)
        })
    }

    /// The same for an axis-aligned box.
    pub fn hides_box(&self, mins: Vec3, maxs: Vec3) -> bool {
        self.planes.iter().any(|plane| {
            // The corner furthest along the plane's normal.
            let corner = Vec3::select(plane.xyz().cmpge(Vec3::ZERO), maxs, mins);
            plane.dot(corner.extend(1.0)) < 0.0
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;

    /// Looks from the origin along +X, 90 degrees wide and high.
    fn frustum() -> Frustum {
        let camera = Camera {
            origin: Vec3::ZERO,
            pitch: 0.0,
            yaw: 0.0,
            roll: 0.0,
        };
        Frustum::new(camera.view_projection(1.0, 90.0))
    }

    #[test]
    fn hides_what_is_behind_and_beside() {
        let around = |center: Vec3| {
            let half = Vec3::splat(10.0);
            frustum().hides_box(center - half, center + half)
        };

        assert!(!around(Vec3::new(100.0, 0.0, 0.0)));
        assert!(!around(Vec3::new(100.0, 105.0, 0.0)));
        assert!(around(Vec3::new(100.0, 130.0, 0.0)));
        assert!(around(Vec3::new(100.0, 0.0, -130.0)));
        assert!(around(Vec3::new(-100.0, 0.0, 0.0)));
        // The camera inside the box.
        assert!(!around(Vec3::ZERO));
    }

    #[test]
    fn keeps_a_quad_larger_than_the_view() {
        let wall = [[-1.0, -1.0], [-1.0, 1.0], [1.0, 1.0], [1.0, -1.0]]
            .map(|[y, z]| Vec3::new(50.0, y * 500.0, z * 500.0));

        assert!(!frustum().hides(&wall));
        assert!(frustum().hides(&wall.map(|corner| corner - Vec3::X * 100.0)));
    }
}
