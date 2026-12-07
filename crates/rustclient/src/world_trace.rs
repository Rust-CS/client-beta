//! Point traces through the world, as the player movement code traces a
//! point-sized hull: bullets and bouncing temp entities move along them.
//! The world model's drawing tree serves as hull 0, the one for points.

use bsp::{Bsp, BspError, Child, LIGHTMAP_SCALE, LightmapExtents, Node, Outlines, Plane, TexInfo};
use glam::Vec3;

/// How far a trace stops short of the plane it hits.
const DIST_EPSILON: f32 = 0.03125;
/// How far back a trace steps when its end lands inside solid.
const BACK_OFF_STEP: f32 = 0.1;

/// Where a trace ended.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trace {
    /// The share of the way travelled, 1 when nothing was hit.
    pub fraction: f32,
    pub end: Vec3,
    /// The normal of the plane hit, facing the side the trace came from.
    pub normal: Vec3,
    /// The trace started inside solid.
    pub start_solid: bool,
    /// The trace never left solid.
    pub all_solid: bool,
}

impl Trace {
    pub fn hit(&self) -> bool {
        self.fraction < 1.0
    }
}

struct TracedFace {
    tex_info: TexInfo,
    extents: LightmapExtents,
    /// The texture's name in lower case.
    texture: String,
}

pub struct WorldTrace {
    nodes: Vec<Node>,
    /// Leaf contents, see `bsp::contents`.
    leaves: Vec<i32>,
    planes: Vec<Plane>,
    root: Child,
    /// Indexed by BSP face; `None` for faces outside the world model.
    faces: Vec<Option<TracedFace>>,
}

impl WorldTrace {
    pub fn build(map: &Bsp) -> Result<Self, BspError> {
        let nodes = map.nodes()?;
        let planes = map.planes()?;
        let leaves: Vec<i32> = map.leaves()?.iter().map(|leaf| leaf.contents).collect();
        let tex_infos = map.tex_infos()?;
        let textures = map.textures()?;
        let face_count = map.faces()?.len();
        let world = Outlines::world(map)?;
        let root = match map.models()?.first().map(|model| model.head_nodes[0]) {
            Some(head) => match usize::try_from(head) {
                Ok(node) => Child::Node(node),
                Err(_) => Child::Leaf((-1 - head) as usize),
            },
            None => return Err(BspError::BadModel(0)),
        };

        let mut faces: Vec<Option<TracedFace>> = (0..face_count).map(|_| None).collect();
        for span in &world.faces {
            let tex_info = tex_infos[usize::from(span.tex_info)];
            let corners = &world.positions[span.first as usize..(span.first + span.count) as usize];
            let texture = textures
                .get(tex_info.texture as usize)
                .and_then(Option::as_ref)
                .map(|texture| texture.name.to_ascii_lowercase())
                .unwrap_or_default();
            faces[span.face as usize] = Some(TracedFace {
                tex_info,
                extents: LightmapExtents::of_face(corners, &tex_info),
                texture,
            });
        }

        // Walking the tree indexes freely, so a tree pointing outside
        // itself is refused here.
        let bad = BspError::BadLumpSize(bsp::LumpKind::Nodes);
        let child_ok = |child: Child| match child {
            Child::Node(node) => node < nodes.len(),
            Child::Leaf(leaf) => leaf < leaves.len(),
        };
        if !child_ok(root) {
            return Err(bad);
        }
        for node in &nodes {
            let faces_end = usize::from(node.first_face) + usize::from(node.face_count);
            if node.plane as usize >= planes.len()
                || !node.children.iter().all(|&child| child_ok(child))
                || faces_end > faces.len()
            {
                return Err(bad);
            }
        }

        Ok(WorldTrace {
            nodes,
            leaves,
            planes,
            root,
            faces,
        })
    }

    /// What fills the world at `point`, one of `bsp::contents`.
    pub fn point_contents(&self, point: Vec3) -> i32 {
        self.contents_from(self.root, point)
    }

    fn contents_from(&self, mut child: Child, point: Vec3) -> i32 {
        loop {
            match child {
                Child::Leaf(leaf) => return self.leaves[leaf],
                Child::Node(index) => {
                    let node = &self.nodes[index];
                    let side = usize::from(self.distance(node, point) < 0.0);
                    child = node.children[side];
                }
            }
        }
    }

    /// Moves a point from `start` towards `end` until it would enter solid.
    pub fn trace(&self, start: Vec3, end: Vec3) -> Trace {
        let mut trace = Trace {
            fraction: 1.0,
            end,
            normal: Vec3::ZERO,
            start_solid: false,
            all_solid: true,
        };
        self.hull_check(self.root, 0.0, 1.0, start, end, &mut trace);
        if trace.all_solid {
            trace.start_solid = true;
        }
        if trace.fraction == 1.0 {
            trace.end = end;
        } else if !trace.start_solid {
            trace.end = start.lerp(end, trace.fraction);
        }
        trace
    }

    /// `PM_RecursiveHullCheck`: false once the trace has stopped.
    fn hull_check(
        &self,
        child: Child,
        start_fraction: f32,
        end_fraction: f32,
        start: Vec3,
        end: Vec3,
        trace: &mut Trace,
    ) -> bool {
        let index = match child {
            Child::Leaf(leaf) => {
                if self.leaves[leaf] == bsp::contents::SOLID {
                    trace.start_solid = true;
                } else {
                    trace.all_solid = false;
                }
                return true;
            }
            Child::Node(index) => index,
        };

        let node = &self.nodes[index];
        let front = self.distance(node, start);
        let back = self.distance(node, end);
        if front >= 0.0 && back >= 0.0 {
            return self.hull_check(
                node.children[0],
                start_fraction,
                end_fraction,
                start,
                end,
                trace,
            );
        }
        if front < 0.0 && back < 0.0 {
            return self.hull_check(
                node.children[1],
                start_fraction,
                end_fraction,
                start,
                end,
                trace,
            );
        }

        // Stop a little short of the plane, on the near side.
        let fraction = if front < 0.0 {
            (front + DIST_EPSILON) / (front - back)
        } else {
            (front - DIST_EPSILON) / (front - back)
        }
        .clamp(0.0, 1.0);
        let mut mid_fraction = start_fraction + (end_fraction - start_fraction) * fraction;
        let mut mid = start + (end - start) * fraction;
        let side = usize::from(front < 0.0);

        if !self.hull_check(
            node.children[side],
            start_fraction,
            mid_fraction,
            start,
            mid,
            trace,
        ) {
            return false;
        }
        if self.contents_from(node.children[1 - side], mid) != bsp::contents::SOLID {
            return self.hull_check(
                node.children[1 - side],
                mid_fraction,
                end_fraction,
                mid,
                end,
                trace,
            );
        }
        if trace.all_solid {
            return false;
        }

        let normal = Vec3::from_array(self.planes[node.plane as usize].normal);
        trace.normal = if side == 0 { normal } else { -normal };

        // Float error can leave the stopping point inside solid; step back
        // until it is out.
        let mut fraction = fraction;
        while self.point_contents(mid) == bsp::contents::SOLID {
            fraction -= BACK_OFF_STEP;
            if fraction < 0.0 {
                trace.fraction = mid_fraction;
                trace.end = mid;
                return false;
            }
            mid_fraction = start_fraction + (end_fraction - start_fraction) * fraction;
            mid = start + (end - start) * fraction;
        }
        trace.fraction = mid_fraction;
        trace.end = mid;
        false
    }

    /// `PM_TraceTexture`: the texture of the first face the segment
    /// crosses, in lower case.
    pub fn texture(&self, start: Vec3, end: Vec3) -> Option<&str> {
        self.surface_at(self.root, start, end)
            .and_then(|face| self.faces[face].as_ref())
            .map(|face| face.texture.as_str())
    }

    fn surface_at(&self, child: Child, start: Vec3, end: Vec3) -> Option<usize> {
        let Child::Node(index) = child else {
            return None;
        };
        let node = &self.nodes[index];
        let front = self.distance(node, start);
        let back = self.distance(node, end);
        let side = usize::from(front < 0.0);
        if (back < 0.0) == (front < 0.0) {
            return self.surface_at(node.children[side], start, end);
        }

        let mid = start + (end - start) * (front / (front - back));
        if let Some(face) = self.surface_at(node.children[side], start, mid) {
            return Some(face);
        }
        let first = usize::from(node.first_face);
        let hit = (first..first + usize::from(node.face_count)).find(|&index| {
            self.faces[index]
                .as_ref()
                .is_some_and(|face| face_contains(face, mid))
        });
        hit.or_else(|| self.surface_at(node.children[1 - side], mid, end))
    }

    fn distance(&self, node: &Node, point: Vec3) -> f32 {
        let plane = &self.planes[node.plane as usize];
        point.dot(Vec3::from_array(plane.normal)) - plane.distance
    }
}

/// Whether `point` on the face's plane lies within its texture extents,
/// as the engine's `SurfaceAtPoint` checks it.
fn face_contains(face: &TracedFace, point: Vec3) -> bool {
    let [s, t] = face
        .tex_info
        .texel(point.to_array())
        .map(|texel| texel as i32);
    let ds = s - face.extents.texture_mins[0];
    let dt = t - face.extents.texture_mins[1];
    let extent = |axis: usize| (face.extents.size[axis] as i32 - 1) * LIGHTMAP_SCALE;
    ds >= 0 && dt >= 0 && ds <= extent(0) && dt <= extent(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A floor: solid below z = 0, empty above.
    fn floor() -> WorldTrace {
        WorldTrace {
            nodes: vec![Node {
                plane: 0,
                children: [Child::Leaf(0), Child::Leaf(1)],
                first_face: 0,
                face_count: 0,
            }],
            leaves: vec![bsp::contents::EMPTY, bsp::contents::SOLID],
            planes: vec![Plane {
                normal: [0.0, 0.0, 1.0],
                distance: 0.0,
                kind: 2,
            }],
            root: Child::Node(0),
            faces: Vec::new(),
        }
    }

    #[test]
    fn traces_stop_short_of_the_floor() {
        let world = floor();
        let trace = world.trace(Vec3::new(0.0, 0.0, 10.0), Vec3::new(0.0, 0.0, -10.0));
        assert!(trace.hit());
        assert!((trace.end.z - DIST_EPSILON).abs() < 1e-4);
        assert_eq!(trace.normal, Vec3::Z);
        assert!(!trace.start_solid);
    }

    #[test]
    fn open_traces_reach_their_end() {
        let world = floor();
        let end = Vec3::new(5.0, 0.0, 1.0);
        let trace = world.trace(Vec3::new(0.0, 0.0, 10.0), end);
        assert!(!trace.hit());
        assert_eq!(trace.end, end);
    }

    #[test]
    fn traces_from_inside_solid_say_so() {
        let world = floor();
        let trace = world.trace(Vec3::new(0.0, 0.0, -5.0), Vec3::new(0.0, 0.0, -6.0));
        assert!(trace.all_solid && trace.start_solid);
        assert_eq!(
            world.point_contents(Vec3::new(0.0, 0.0, -1.0)),
            bsp::contents::SOLID
        );
    }
}
