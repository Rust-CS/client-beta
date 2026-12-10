//! Light for models, read from the world the way the engine does: a ray
//! from the model down to the floor picks up the lightmap where it lands,
//! and a model under open sky takes the sky color of `light_environment`.

use bsp::{
    Bsp, BspError, Child, Entity, LIGHTMAP_SCALE, LightmapExtents, NO_LIGHT_STYLE, Node, Outlines,
    Plane, TexInfo,
};
use glam::Vec3;

use crate::c_parse::{atof, vector};
use crate::light_styles::STYLE_COUNT;

/// How far down the floor is looked for.
const FLOOR_REACH: f32 = 2048.0;
/// How far towards the sky the sky check looks.
const SKY_REACH: f32 = 8192.0;
/// The floor ray starts this far above the model's origin.
const RAY_LIFT: f32 = 8.0;
/// Side offset of the four extra rays that tilt the light direction.
const GRADIENT_STEP: f32 = 16.0;
/// The `direct` cvar: the share of the light that comes from one direction.
const DIRECT: f32 = 0.9;
const MAX_AMBIENT: f32 = 128.0;
const MAX_LIGHT: f32 = 255.0;

/// What a model is lit with, `alight_t` in the engine.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelLight {
    /// Light every side gets, 0..=128.
    pub ambient: f32,
    /// Light that depends on facing `direction`.
    pub shade: f32,
    /// The direction the light travels in.
    pub direction: Vec3,
    /// The light's color, its brightest channel 1.
    pub color: Vec3,
}

struct LitFace {
    tex_info: TexInfo,
    extents: LightmapExtents,
    /// Sky and liquids carry no lightmap.
    special: bool,
    sky: bool,
    styles: [u8; 4],
    light_offset: Option<u32>,
}

/// The sky light set by `light_environment`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SkyLight {
    color: Vec3,
    direction: Vec3,
}

pub struct WorldLight {
    nodes: Vec<Node>,
    /// Leaf contents, see `bsp::contents`.
    leaves: Vec<i32>,
    planes: Vec<Plane>,
    root: Child,
    /// Indexed by BSP face; `None` for faces outside the world model.
    faces: Vec<Option<LitFace>>,
    samples: Vec<u8>,
    sky: Option<SkyLight>,
}

impl WorldLight {
    /// A world of open space with no light.
    #[cfg(test)]
    pub fn empty() -> Self {
        WorldLight {
            nodes: Vec::new(),
            leaves: vec![bsp::contents::EMPTY],
            planes: Vec::new(),
            root: Child::Leaf(0),
            faces: Vec::new(),
            samples: Vec::new(),
            sky: None,
        }
    }

    pub fn build(map: &Bsp, entities: &[Entity]) -> Result<Self, BspError> {
        let nodes = map.nodes()?;
        let planes = map.planes()?;
        let tex_infos = map.tex_infos()?;
        let textures = map.textures()?;
        let map_faces = map.faces()?;
        let world = Outlines::world(map)?;
        let root = map
            .models()?
            .first()
            .map(|model| head_child(model.head_nodes[0]))
            .ok_or(BspError::BadModel(0))?;

        let mut faces: Vec<Option<LitFace>> = (0..map_faces.len()).map(|_| None).collect();
        for span in &world.faces {
            let face = &map_faces[span.face as usize];
            let tex_info = tex_infos[usize::from(span.tex_info)];
            let corners = &world.positions[span.first as usize..(span.first + span.count) as usize];
            let sky = textures
                .get(tex_info.texture as usize)
                .and_then(Option::as_ref)
                .is_some_and(|texture| texture.name.to_ascii_lowercase().starts_with("sky"));

            faces[span.face as usize] = Some(LitFace {
                tex_info,
                extents: LightmapExtents::of_face(corners, &tex_info),
                special: tex_info.flags & TexInfo::SPECIAL != 0,
                sky,
                styles: face.light_styles,
                light_offset: face.light_offset,
            });
        }

        let light = WorldLight {
            nodes,
            leaves: map.leaves()?.iter().map(|leaf| leaf.contents).collect(),
            planes,
            root,
            faces,
            samples: map.lump(bsp::LumpKind::Lighting).to_vec(),
            sky: sky_light(entities),
        };
        light.check()?;
        Ok(light)
    }

    /// Rejects trees that point outside themselves, so walking them can
    /// index freely.
    fn check(&self) -> Result<(), BspError> {
        let bad = BspError::BadLumpSize(bsp::LumpKind::Nodes);
        let child_ok = |child: Child| match child {
            Child::Node(node) => node < self.nodes.len(),
            Child::Leaf(_) => true,
        };

        if !child_ok(self.root) {
            return Err(bad);
        }
        for node in &self.nodes {
            let faces_end = usize::from(node.first_face) + usize::from(node.face_count);
            if node.plane as usize >= self.planes.len()
                || !node.children.into_iter().all(child_ok)
                || faces_end > self.faces.len()
            {
                return Err(bad);
            }
        }
        Ok(())
    }

    /// `R_EntityDynamicLight` for a model at `origin`, without dynamic
    /// lights.
    pub fn model_light(&self, origin: Vec3, styles: &[u32; STYLE_COUNT]) -> ModelLight {
        let mut direction = Vec3::NEG_Z;
        let start = origin + Vec3::new(0.0, 0.0, RAY_LIFT);
        let mut light = Vec3::ZERO;

        if let Some(sky) = self.sky {
            let end = origin - sky.direction * SKY_REACH;
            if self.surface_is_sky(start, end) {
                direction = sky.direction;
                light = sky.color;
            }
        }

        if light == Vec3::ZERO {
            let end = start + direction * FLOOR_REACH;
            light = self.light_at(start, end, styles);

            // Without per-sample light directions the engine tilts the
            // light towards where the floor is brighter.
            let gradient = |dx: f32, dy: f32| {
                let offset = Vec3::new(dx, dy, 0.0);
                self.light_at(start + offset, end + offset, styles)
                    .element_sum()
                    / 768.0
            };
            let g = [
                gradient(-GRADIENT_STEP, -GRADIENT_STEP),
                gradient(GRADIENT_STEP, -GRADIENT_STEP),
                gradient(GRADIENT_STEP, GRADIENT_STEP),
                gradient(-GRADIENT_STEP, GRADIENT_STEP),
            ];
            direction.x = g[0] - g[1] - g[2] + g[3];
            direction.y = g[1] + g[0] - g[2] - g[3];
            direction = direction.normalize_or_zero();
        }

        let brightest = light.max_element();
        let total = if brightest == 0.0 { 1.0 } else { brightest };
        let scaled = direction * total * DIRECT;

        let mut shade = scaled.length();
        let ambient = (total - shade).min(MAX_AMBIENT);
        if ambient + shade > MAX_LIGHT {
            shade = MAX_LIGHT - ambient;
        }

        ModelLight {
            ambient,
            shade,
            direction: scaled.normalize_or_zero(),
            color: if brightest > 0.0 {
                light / brightest
            } else {
                Vec3::ONE
            },
        }
    }

    /// `R_LightVec` on the world: the light of the first lit surface the
    /// segment crosses, each channel 0..=255.
    fn light_at(&self, start: Vec3, end: Vec3, styles: &[u32; STYLE_COUNT]) -> Vec3 {
        if self.samples.is_empty() {
            return Vec3::splat(255.0);
        }

        let sum = self
            .light_point(self.root, start, end, styles)
            .unwrap_or([0; 3]);
        Vec3::from_array(sum.map(|channel| (channel >> 8).min(255) as f32))
    }

    /// `RecursiveLightPoint`: `None` when the segment hits nothing.
    fn light_point(
        &self,
        child: Child,
        start: Vec3,
        end: Vec3,
        styles: &[u32; STYLE_COUNT],
    ) -> Option<[u32; 3]> {
        let (node, side, mid) = self.split(child, start, end)?;
        let node = match node {
            Split::Same(child) => return self.light_point(child, start, end, styles),
            Split::Crossing(node) => node,
        };

        if let Some(hit) = self.light_point(node.children[side], start, mid, styles) {
            return Some(hit);
        }

        for index in usize::from(node.first_face)
            ..usize::from(node.first_face) + usize::from(node.face_count)
        {
            let Some(face) = &self.faces[index] else {
                continue;
            };
            if face.special {
                continue;
            }
            let Some([ds, dt]) = face_offset(face, mid) else {
                continue;
            };

            let Some(offset) = face.light_offset else {
                return Some([0; 3]);
            };
            let step = LIGHTMAP_SCALE as usize;
            let size = face.extents.sample_count() * 3;
            let mut at = offset as usize
                + ((dt as usize / step) * face.extents.size[0] as usize + ds as usize / step) * 3;
            let mut sum = [0u32; 3];
            for &style in face
                .styles
                .iter()
                .take_while(|&&style| style != NO_LIGHT_STYLE)
            {
                let scale = styles[usize::from(style) % STYLE_COUNT];
                if let Some(rgb) = self.samples.get(at..at + 3) {
                    for (total, &sample) in sum.iter_mut().zip(rgb) {
                        *total += u32::from(sample) * scale;
                    }
                }
                at += size;
            }
            return Some(sum);
        }

        self.light_point(node.children[1 - side], mid, end, styles)
    }

    /// Where a point moving from `start` to `end` first enters solid
    /// world, as a point-sized trace through hull 0.
    pub fn first_solid(&self, start: Vec3, end: Vec3) -> Option<Vec3> {
        self.solid_along(self.root, start, end)
    }

    fn solid_along(&self, child: Child, start: Vec3, end: Vec3) -> Option<Vec3> {
        if let Child::Leaf(leaf) = child {
            let solid = self.leaves.get(leaf) == Some(&bsp::contents::SOLID);
            return solid.then_some(start);
        }

        let (node, side, mid) = self.split(child, start, end)?;
        match node {
            Split::Same(child) => self.solid_along(child, start, end),
            Split::Crossing(node) => self
                .solid_along(node.children[side], start, mid)
                .or_else(|| self.solid_along(node.children[1 - side], mid, end)),
        }
    }

    /// Whether the first surface the segment crosses is sky.
    fn surface_is_sky(&self, start: Vec3, end: Vec3) -> bool {
        self.surface_at(self.root, start, end)
            .is_some_and(|face| self.faces[face].as_ref().is_some_and(|face| face.sky))
    }

    fn surface_at(&self, child: Child, start: Vec3, end: Vec3) -> Option<usize> {
        let (node, side, mid) = self.split(child, start, end)?;
        let node = match node {
            Split::Same(child) => return self.surface_at(child, start, end),
            Split::Crossing(node) => node,
        };

        if let Some(hit) = self.surface_at(node.children[side], start, mid) {
            return Some(hit);
        }

        let first = usize::from(node.first_face);
        let hit = (first..first + usize::from(node.face_count)).find(|&index| {
            self.faces[index]
                .as_ref()
                .is_some_and(|face| face.special || face_offset(face, mid).is_some())
        });
        if hit.is_some() {
            return hit;
        }

        self.surface_at(node.children[1 - side], mid, end)
    }

    /// Where a segment meets a node's plane: the child to keep walking when
    /// it stays on one side, otherwise the node with the near side and the
    /// crossing point.
    fn split(&self, child: Child, start: Vec3, end: Vec3) -> Option<(Split<'_>, usize, Vec3)> {
        let Child::Node(index) = child else {
            return None;
        };
        let node = &self.nodes[index];
        let plane = &self.planes[node.plane as usize];
        let normal = Vec3::from_array(plane.normal);
        let front = start.dot(normal) - plane.distance;
        let back = end.dot(normal) - plane.distance;
        let side = usize::from(front < 0.0);

        if (back < 0.0) == (front < 0.0) {
            return Some((Split::Same(node.children[side]), side, start));
        }

        let fraction = front / (front - back);
        Some((
            Split::Crossing(node),
            side,
            start + (end - start) * fraction,
        ))
    }
}

enum Split<'a> {
    Same(Child),
    Crossing(&'a Node),
}

/// Texel offset of `point` from the face's lightmap corner, when the point
/// lies within the lightmap. The engine truncates to whole texels.
fn face_offset(face: &LitFace, point: Vec3) -> Option<[i32; 2]> {
    let [s, t] = face
        .tex_info
        .texel(point.to_array())
        .map(|texel| texel as i32);
    let ds = s - face.extents.texture_mins[0];
    let dt = t - face.extents.texture_mins[1];
    let extent = |axis: usize| (face.extents.size[axis] as i32 - 1) * LIGHTMAP_SCALE;

    (ds >= 0 && dt >= 0 && ds <= extent(0) && dt <= extent(1)).then_some([ds, dt])
}

fn head_child(head: i32) -> Child {
    match usize::try_from(head) {
        Ok(node) => Child::Node(node),
        Err(_) => Child::Leaf((-1 - head) as usize),
    }
}

/// `CEnvLight`: the color from `_light` the way the game library rescales
/// it, and the direction from the entity's angles.
fn sky_light(entities: &[Entity]) -> Option<SkyLight> {
    let entity = entities
        .iter()
        .rfind(|entity| entity.class_name() == Some("light_environment"))?;

    let color = entity.get("_light").map_or(Vec3::ZERO, |text| {
        let numbers: Vec<i32> = text
            .split_whitespace()
            .map_while(|word| word.parse::<f32>().ok().map(|value| value as i32))
            .take(4)
            .collect();
        let [r, g, b] = match numbers[..] {
            [v] => [v; 3],
            [r, g, b, v] => [r, g, b].map(|c| (f64::from(c) * (f64::from(v) / 255.0)) as i32),
            [r, g, b, ..] => [r, g, b],
            _ => [0; 3],
        };
        Vec3::from_array(
            [r, g, b].map(|c| ((f64::from(c) / 114.0).powf(0.6) * 264.0) as i32 as f32),
        )
    });
    if color == Vec3::ZERO {
        return None;
    }

    let mut angles = match entity.get("angles") {
        Some(angles) => Vec3::from_array(vector(angles)),
        None => Vec3::new(0.0, entity.get("angle").map_or(0.0, atof), 0.0),
    };
    if let Some(pitch) = entity.get("pitch") {
        angles.x = atof(pitch);
    }

    // UTIL_MakeAimVectors negates the pitch before taking the forward vector.
    let (sp, cp) = (-angles.x).to_radians().sin_cos();
    let (sy, cy) = angles.y.to_radians().sin_cos();
    Some(SkyLight {
        color,
        direction: Vec3::new(cp * cy, cp * sy, -sp),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn environment(pairs: &[(&str, &str)]) -> Vec<Entity> {
        let mut text = String::from("{\n\"classname\" \"light_environment\"\n");
        for (key, value) in pairs {
            text += &format!("\"{key}\" \"{value}\"\n");
        }
        text += "}\n";
        bsp::parse_entities(&text)
    }

    #[test]
    fn sky_color_is_rescaled_like_the_game() {
        let sky = sky_light(&environment(&[
            ("_light", "114 228 0 255"),
            ("pitch", "-90"),
        ]))
        .unwrap();

        assert_eq!(sky.color, Vec3::new(264.0, 400.0, 0.0));
    }

    #[test]
    fn sky_pointing_down_travels_down() {
        let sky = sky_light(&environment(&[("_light", "255 255 255"), ("pitch", "-90")])).unwrap();

        assert!((sky.direction - Vec3::NEG_Z).length() < 1e-5);
    }

    #[test]
    fn black_sky_lights_nothing() {
        assert_eq!(sky_light(&environment(&[("_light", "0 0 0")])), None);
    }
}
