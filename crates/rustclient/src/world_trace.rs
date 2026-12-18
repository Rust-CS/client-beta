//! Traces through the world as the player movement code makes them. A
//! hull is the world grown by the size of a box, so a box moves through
//! it as a point: hull 0 is for points and is the drawing tree, hulls 1
//! to 3 are the compiled clipping trees for standing players, large
//! monsters and ducked players.

use bsp::{
    Bsp, BspError, Child, ClipNode, LIGHTMAP_SCALE, LightmapExtents, Node, Outlines, Plane, TexInfo,
};
use glam::{Mat4, Vec3, Vec4};

/// How far a trace stops short of the plane it hits.
const DIST_EPSILON: f32 = 0.03125;
/// How far back a trace steps when its end lands inside solid.
const BACK_OFF_STEP: f32 = 0.1;

/// The hulls of a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hull {
    Point = 0,
    Standing = 1,
    /// Large monsters; players never use it.
    #[allow(dead_code)]
    Large = 2,
    Ducked = 3,
}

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

    fn open(end: Vec3) -> Self {
        Trace {
            fraction: 1.0,
            end,
            normal: Vec3::ZERO,
            start_solid: false,
            all_solid: true,
        }
    }
}

struct TracedFace {
    tex_info: TexInfo,
    extents: LightmapExtents,
    /// The texture's name in lower case.
    texture: String,
}

pub struct WorldTrace {
    /// The drawing tree, which texture lookups walk.
    nodes: Vec<Node>,
    planes: Vec<Plane>,
    /// Hull 0 as clip nodes, then the clip nodes of the map: one array,
    /// so every hull walks the same way.
    clip_nodes: Vec<ClipNode>,
    /// Where each model's four hulls start in `clip_nodes`, or the
    /// contents of a hull that is a single leaf.
    heads: Vec<[i32; 4]>,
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
        let models = map.models()?;
        let bad = BspError::BadLumpSize(bsp::LumpKind::Nodes);

        // `Mod_MakeHull0`: the drawing tree with leaves turned into their
        // contents. The map's clip nodes follow it.
        let leaf_contents = |leaf: usize| leaves.get(leaf).copied().ok_or(bad.clone());
        let mut clip_nodes = Vec::with_capacity(nodes.len());
        for node in &nodes {
            let mut children = [0; 2];
            for (slot, child) in children.iter_mut().zip(node.children) {
                *slot = match child {
                    Child::Node(index) => i32::try_from(index).map_err(|_| bad.clone())?,
                    Child::Leaf(leaf) => leaf_contents(leaf)?,
                };
            }
            clip_nodes.push(ClipNode {
                plane: node.plane,
                children,
            });
        }
        let clip_base = clip_nodes.len() as i32;
        for node in map.clip_nodes()? {
            let children = node
                .children
                .map(|child| if child >= 0 { child + clip_base } else { child });
            clip_nodes.push(ClipNode {
                plane: node.plane,
                children,
            });
        }

        let mut heads = Vec::with_capacity(models.len());
        for model in &models {
            let [head0, head1, head2, head3] = model.head_nodes;
            let hull0 = if head0 >= 0 {
                head0
            } else {
                leaf_contents((-1 - head0) as usize)?
            };
            let clip = |head: i32| if head >= 0 { head + clip_base } else { head };
            heads.push([hull0, clip(head1), clip(head2), clip(head3)]);
        }
        if heads.is_empty() {
            return Err(BspError::BadModel(0));
        }

        // Walking the trees indexes freely, so trees pointing outside
        // themselves are refused here.
        let node_ok = |child: i32| child < 0 || (child as usize) < clip_nodes.len();
        let planes_ok = clip_nodes.iter().all(|node| {
            (node.plane as usize) < planes.len()
                && node.children.iter().all(|&child| node_ok(child))
        });
        if !planes_ok || !heads.iter().flatten().all(|&head| node_ok(head)) {
            return Err(bad);
        }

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
        for node in &nodes {
            let faces_end = usize::from(node.first_face) + usize::from(node.face_count);
            let children_ok = node.children.iter().all(|&child| match child {
                Child::Node(index) => index < nodes.len(),
                Child::Leaf(leaf) => leaf < leaves.len(),
            });
            if faces_end > faces.len() || !children_ok {
                return Err(BspError::BadLumpSize(bsp::LumpKind::Nodes));
            }
        }

        Ok(WorldTrace {
            nodes,
            planes,
            clip_nodes,
            heads,
            faces,
        })
    }

    /// What fills the world at `point`, one of `bsp::contents`.
    pub fn point_contents(&self, point: Vec3) -> i32 {
        self.hull_contents(self.heads[0][0], point)
    }

    /// What brush model `model` at `origin` holds at `point`: `EMPTY`
    /// outside it, its liquid inside a water entity.
    pub fn model_point_contents(&self, model: usize, origin: Vec3, point: Vec3) -> i32 {
        self.heads.get(model).map_or(bsp::contents::EMPTY, |heads| {
            self.hull_contents(heads[Hull::Point as usize], point - origin)
        })
    }

    pub fn model_contains(&self, model: usize, hull: Hull, origin: Vec3, point: Vec3) -> bool {
        self.heads.get(model).is_some_and(|heads| {
            self.hull_contents(heads[hull as usize], point - origin) == bsp::contents::SOLID
        })
    }

    fn hull_contents(&self, mut node: i32, point: Vec3) -> i32 {
        while node >= 0 {
            let clip = &self.clip_nodes[node as usize];
            let side = usize::from(self.distance(clip.plane, point) < 0.0);
            node = clip.children[side];
        }
        node
    }

    /// Moves a point from `start` towards `end` until it would enter solid.
    pub fn trace(&self, start: Vec3, end: Vec3) -> Trace {
        self.trace_hull(Hull::Point, start, end)
    }

    /// Moves a box of `hull`'s size, by its center, through the world.
    pub fn trace_hull(&self, hull: Hull, start: Vec3, end: Vec3) -> Trace {
        self.trace_model(0, hull, Vec3::ZERO, start, end)
    }

    /// The same through brush model `model` placed at `origin`, unturned.
    pub fn trace_model(
        &self,
        model: usize,
        hull: Hull,
        origin: Vec3,
        start: Vec3,
        end: Vec3,
    ) -> Trace {
        self.trace_model_oriented(model, hull, origin, Vec3::ZERO, start, end)
    }

    /// Xash `PM_PlayerTraceExt` rotated-brush path: inverse-transform the
    /// segment into model space, hull-check, then bring the normal back.
    pub fn trace_model_oriented(
        &self,
        model: usize,
        hull: Hull,
        origin: Vec3,
        angles: Vec3,
        start: Vec3,
        end: Vec3,
    ) -> Trace {
        let Some(heads) = self.heads.get(model) else {
            return Trace {
                all_solid: false,
                ..Trace::open(end)
            };
        };
        let head = heads[hull as usize];
        let (local_start, local_end, rotation) = if angles.abs().max_element() < 1e-4 {
            (start - origin, end - origin, None)
        } else {
            let transform = entity_matrix(origin, angles);
            let inverse = transform.inverse();
            (
                inverse.transform_point3(start),
                inverse.transform_point3(end),
                Some(Mat4::from_quat(transform.to_scale_rotation_translation().1)),
            )
        };
        let mut trace = Trace::open(end);
        self.hull_check(head, head, 0.0, 1.0, local_start, local_end, &mut trace);
        if trace.all_solid {
            trace.start_solid = true;
        }
        if trace.fraction == 1.0 {
            trace.end = end;
        } else {
            trace.end = start.lerp(end, trace.fraction);
            if let Some(rotation) = rotation {
                trace.normal = rotation.transform_vector3(trace.normal).normalize_or_zero();
            }
        }
        trace
    }

    /// Point-trace against an AABB expanded by a player hull (other players).
    pub fn trace_box(&self, mins: Vec3, maxs: Vec3, hull: Hull, start: Vec3, end: Vec3) -> Trace {
        let (expand_mins, expand_maxs) = match hull {
            Hull::Point => (Vec3::ZERO, Vec3::ZERO),
            Hull::Standing => (Vec3::new(-16.0, -16.0, -36.0), Vec3::new(16.0, 16.0, 36.0)),
            Hull::Large => (Vec3::new(-32.0, -32.0, -32.0), Vec3::new(32.0, 32.0, 32.0)),
            Hull::Ducked => (Vec3::new(-16.0, -16.0, -18.0), Vec3::new(16.0, 16.0, 18.0)),
        };
        // Expand the other box by our hull (Minkowski sum), then point-trace.
        let mins = mins + expand_mins;
        let maxs = maxs + expand_maxs;
        clip_box(mins, maxs, start, end)
    }

    /// `PM_RecursiveHullCheck`: false once the trace has stopped.
    #[allow(clippy::too_many_arguments)]
    fn hull_check(
        &self,
        head: i32,
        node: i32,
        start_fraction: f32,
        end_fraction: f32,
        start: Vec3,
        end: Vec3,
        trace: &mut Trace,
    ) -> bool {
        if node < 0 {
            if node == bsp::contents::SOLID {
                trace.start_solid = true;
            } else {
                trace.all_solid = false;
            }
            return true;
        }

        let clip = &self.clip_nodes[node as usize];
        let front = self.distance(clip.plane, start);
        let back = self.distance(clip.plane, end);
        if front >= 0.0 && back >= 0.0 {
            return self.hull_check(
                head,
                clip.children[0],
                start_fraction,
                end_fraction,
                start,
                end,
                trace,
            );
        }
        if front < 0.0 && back < 0.0 {
            return self.hull_check(
                head,
                clip.children[1],
                start_fraction,
                end_fraction,
                start,
                end,
                trace,
            );
        }

        // Stop a little short of the plane, on the near side.
        let mut fraction = if front < 0.0 {
            (front + DIST_EPSILON) / (front - back)
        } else {
            (front - DIST_EPSILON) / (front - back)
        }
        .clamp(0.0, 1.0);
        let mut mid_fraction = start_fraction + (end_fraction - start_fraction) * fraction;
        let mut mid = start + (end - start) * fraction;
        let side = usize::from(front < 0.0);

        if !self.hull_check(
            head,
            clip.children[side],
            start_fraction,
            mid_fraction,
            start,
            mid,
            trace,
        ) {
            return false;
        }
        if self.hull_contents(clip.children[1 - side], mid) != bsp::contents::SOLID {
            return self.hull_check(
                head,
                clip.children[1 - side],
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

        let normal = Vec3::from_array(self.planes[clip.plane as usize].normal);
        trace.normal = if side == 0 { normal } else { -normal };

        // Float error can leave the stopping point inside solid; step back
        // until it is out.
        while self.hull_contents(head, mid) == bsp::contents::SOLID {
            fraction -= BACK_OFF_STEP;
            if fraction < 0.0 {
                trace.fraction = mid_fraction;
                return false;
            }
            mid_fraction = start_fraction + (end_fraction - start_fraction) * fraction;
            mid = start + (end - start) * fraction;
        }
        trace.fraction = mid_fraction;
        false
    }

    /// `PM_TraceTexture`: the texture of the first face the segment
    /// crosses, in lower case.
    pub fn texture(&self, start: Vec3, end: Vec3) -> Option<&str> {
        let root = match self.heads[0][0] {
            head if head >= 0 => Child::Node(head as usize),
            _ => return None,
        };
        self.surface_at(root, start, end)
            .and_then(|face| self.faces[face].as_ref())
            .map(|face| face.texture.as_str())
    }

    fn surface_at(&self, child: Child, start: Vec3, end: Vec3) -> Option<usize> {
        let Child::Node(index) = child else {
            return None;
        };
        let node = &self.nodes[index];
        let front = self.distance(node.plane, start);
        let back = self.distance(node.plane, end);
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

    fn distance(&self, plane: u32, point: Vec3) -> f32 {
        let plane = &self.planes[plane as usize];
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

/// Xash `Matrix4x4_CreateFromEntity` (same as `BrushEntity::transform`).
fn entity_matrix(origin: Vec3, angles: Vec3) -> Mat4 {
    let [pitch, yaw, roll] = angles.to_array().map(f32::to_radians);
    let (sp, cp) = pitch.sin_cos();
    let (sy, cy) = yaw.sin_cos();
    let (sr, cr) = roll.sin_cos();
    Mat4::from_cols(
        Vec4::new(cp * cy, cp * sy, -sp, 0.0),
        Vec4::new(sr * sp * cy - cr * sy, sr * sp * sy + cr * cy, sr * cp, 0.0),
        Vec4::new(cr * sp * cy + sr * sy, cr * sp * sy - sr * cy, cr * cp, 0.0),
        origin.extend(1.0),
    )
}

/// Point-trace against an AABB with GoldSrc `DIST_EPSILON` on each face.
fn clip_box(mins: Vec3, maxs: Vec3, start: Vec3, end: Vec3) -> Trace {
    let mut enter = 0.0_f32;
    let mut leave = 1.0_f32;
    let mut normal = Vec3::ZERO;
    let mut start_solid = true;
    for axis in 0..3 {
        let (s, e, min, max) = (start[axis], end[axis], mins[axis], maxs[axis]);
        if s < min {
            start_solid = false;
            if e < min {
                return Trace {
                    all_solid: false,
                    ..Trace::open(end)
                };
            }
            let d = (min - s) / (e - s);
            if d > enter {
                enter = d;
                normal = Vec3::ZERO;
                normal[axis] = -1.0;
            }
        } else if s > max {
            start_solid = false;
            if e > max {
                return Trace {
                    all_solid: false,
                    ..Trace::open(end)
                };
            }
            let d = (max - s) / (e - s);
            if d > enter {
                enter = d;
                normal = Vec3::ZERO;
                normal[axis] = 1.0;
            }
        }
        if e < min {
            let d = (min - s) / (e - s);
            leave = leave.min(d);
        } else if e > max {
            let d = (max - s) / (e - s);
            leave = leave.min(d);
        }
    }
    if start_solid {
        return Trace {
            fraction: 0.0,
            end: start,
            normal: Vec3::ZERO,
            start_solid: true,
            all_solid: true,
        };
    }
    if enter > leave || enter >= 1.0 {
        return Trace {
            all_solid: false,
            ..Trace::open(end)
        };
    }
    let fraction = (enter - DIST_EPSILON / (end - start).length().max(1e-6)).max(0.0);
    Trace {
        fraction,
        end: start.lerp(end, fraction),
        normal,
        start_solid: false,
        all_solid: false,
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A floor at z = 0: each hull's plane sits where the center of its
    /// box rests on it.
    pub fn floor() -> WorldTrace {
        let heights = [0.0, 36.0, 32.0, 18.0];
        WorldTrace {
            nodes: vec![Node {
                plane: 0,
                children: [Child::Leaf(0), Child::Leaf(1)],
                first_face: 0,
                face_count: 0,
            }],
            planes: heights
                .iter()
                .map(|&distance| Plane {
                    normal: [0.0, 0.0, 1.0],
                    distance,
                    kind: 2,
                })
                .collect(),
            clip_nodes: (0..4)
                .map(|plane| ClipNode {
                    plane,
                    children: [bsp::contents::EMPTY, bsp::contents::SOLID],
                })
                .collect(),
            heads: vec![[0, 1, 2, 3]],
            faces: Vec::new(),
        }
    }

    pub fn pool(surface: f32) -> WorldTrace {
        let mut world = floor();
        world.planes.push(Plane {
            normal: [0.0, 0.0, 1.0],
            distance: surface,
            kind: 2,
        });
        world.clip_nodes[0].children[0] = 4;
        world.clip_nodes.push(ClipNode {
            plane: 4,
            children: [bsp::contents::EMPTY, bsp::contents::WATER],
        });
        world
    }

    pub fn ladder() -> WorldTrace {
        let mut world = floor();
        for distance in [0.0, 16.0] {
            let index = world.planes.len() as u32;
            world.planes.push(Plane {
                normal: [-1.0, 0.0, 0.0],
                distance,
                kind: 3,
            });
            world.clip_nodes.push(ClipNode {
                plane: index,
                children: [bsp::contents::EMPTY, bsp::contents::SOLID],
            });
        }
        world.heads.push([4, 5, 5, 5]);
        world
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

    #[test]
    fn models_trace_where_they_are_placed() {
        let world = floor();
        let trace = world.trace_model(
            0,
            Hull::Standing,
            Vec3::new(0.0, 0.0, 100.0),
            Vec3::new(0.0, 0.0, 150.0),
            Vec3::new(0.0, 0.0, 50.0),
        );
        assert!((trace.end.z - (136.0 + DIST_EPSILON)).abs() < 1e-3);
    }
}
