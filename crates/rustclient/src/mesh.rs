use bsp::Outlines;
use bytemuck::{Pod, Zeroable};
use glam::Vec3;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

impl Mesh {
    /// Flat-shaded world geometry: every corner carries its face's normal.
    pub fn from_outlines(outlines: &Outlines) -> Self {
        let mut vertices = Vec::with_capacity(outlines.positions.len());

        for span in &outlines.faces {
            let start = span.first as usize;
            let corners = &outlines.positions[start..start + span.count as usize];
            let normal = polygon_normal(corners).to_array();

            vertices.extend(corners.iter().map(|&position| Vertex { position, normal }));
        }

        Mesh {
            vertices,
            indices: outlines.triangle_indices(),
        }
    }
}

/// Newell's method: stays stable when some corners are collinear, which a
/// cross product of the first two edges does not.
fn polygon_normal(corners: &[[f32; 3]]) -> Vec3 {
    let mut normal = Vec3::ZERO;

    for (index, current) in corners.iter().enumerate() {
        let current = Vec3::from_array(*current);
        let next = Vec3::from_array(corners[(index + 1) % corners.len()]);

        normal.x += (current.y - next.y) * (current.z + next.z);
        normal.y += (current.z - next.z) * (current.x + next.x);
        normal.z += (current.x - next.x) * (current.y + next.y);
    }

    normal.normalize_or_zero()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_normal_follows_winding() {
        let square = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ];

        assert_eq!(polygon_normal(&square), Vec3::Z);
    }

    #[test]
    fn collinear_corner_does_not_break_normal() {
        let with_midpoint = [
            [0.0, 0.0, 0.0],
            [0.5, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
        ];

        assert_eq!(polygon_normal(&with_midpoint), Vec3::Z);
    }
}
