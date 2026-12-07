use std::fmt;
use std::ops::Range;

use bsp::{FaceSpan, LightmapExtents, Outlines, TexInfo};
use bytemuck::{Pod, Zeroable};

use crate::animation::TextureAnimations;
use crate::lightmaps::{FaceLight, LightmapAtlas};
use crate::textures::Image;

/// The engine cuts liquid faces into pieces at most this many units across,
/// so its per-vertex warp and waves have vertices to move.
const SUBDIVIDE_SIZE: f32 = 64.0;
/// A cut closer than this to a piece's edge is skipped.
const SUBDIVIDE_MARGIN: f32 = 8.0;

/// What the vertex shader does to a vertex beyond placing it.
pub mod kind {
    pub const SURFACE: u32 = 0;
    /// `uv` holds texels without the texture offset, warped in the shader,
    /// and the vertex rides the entity's waves.
    pub const WATER: u32 = 1;
    /// `uv.x` scrolls by the entity's conveyor speed.
    pub const CONVEYOR: u32 = 2;
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct Vertex {
    /// In model space.
    pub position: [f32; 3],
    /// Texture coordinates where 1.0 is one full repeat of the texture.
    pub uv: [f32; 2],
    /// Normalized coordinates in the lightmap atlas.
    pub light_uv: [f32; 2],
    /// One of `kind`.
    pub kind: u32,
    /// 1 / texture width, which turns a conveyor speed in texels into `uv`.
    pub texel_width: f32,
}

/// Triangles that share one texture, as a range of `Mesh::indices`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    pub texture: usize,
    pub indices: Range<u32>,
}

/// The triangles of one model as one entity shows it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Part {
    pub batches: Vec<Batch>,
    /// Liquid surfaces, which entities draw from both sides.
    pub water: Vec<Batch>,
    /// Faces that show the sky box instead of their texture.
    pub sky: Range<u32>,
}

pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// One per range passed to `build`.
    pub parts: Vec<Part>,
}

#[derive(Debug)]
pub struct MeshError {
    tex_info: u16,
    texture: u32,
}

impl fmt::Display for MeshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "texinfo {} points at texture {}, which does not exist",
            self.tex_info, self.texture
        )
    }
}

impl std::error::Error for MeshError {}

impl Mesh {
    /// Textured, lightmapped geometry. Each range of `outlines.faces` in
    /// `parts` becomes one `Part`, grouped by texture.
    pub fn build(
        outlines: &Outlines,
        parts: &[Range<usize>],
        tex_infos: &[TexInfo],
        images: &[Image],
        lightmaps: &LightmapAtlas,
    ) -> Result<Self, MeshError> {
        let mut mesh = Mesh {
            vertices: Vec::with_capacity(outlines.positions.len()),
            indices: Vec::new(),
            parts: Vec::with_capacity(parts.len()),
        };

        let animations = TextureAnimations::new(images.iter().map(|image| image.name.as_str()));
        for range in parts {
            let part = mesh.build_part(
                outlines,
                range.clone(),
                tex_infos,
                images,
                lightmaps,
                &animations,
            )?;
            mesh.parts.push(part);
        }

        Ok(mesh)
    }

    fn build_part(
        &mut self,
        outlines: &Outlines,
        faces: Range<usize>,
        tex_infos: &[TexInfo],
        images: &[Image],
        lightmaps: &LightmapAtlas,
        animations: &TextureAnimations,
    ) -> Result<Part, MeshError> {
        let atlas_size = [lightmaps.width as f32, lightmaps.height as f32];
        let mut by_texture: Vec<Vec<u32>> = vec![Vec::new(); images.len()];
        let mut sky_indices = Vec::new();

        for face in faces {
            let span = &outlines.faces[face];
            // Outlines checked that the tex_info exists.
            let tex_info = &tex_infos[usize::from(span.tex_info)];
            let image = images.get(tex_info.texture as usize).ok_or(MeshError {
                tex_info: span.tex_info,
                texture: tex_info.texture,
            })?;

            let start = span.first as usize;
            let corners = &outlines.positions[start..start + span.count as usize];
            let texture_mins = LightmapExtents::of_face(corners, tex_info).texture_mins;
            let texture = animations.tile(
                tex_info.texture as usize,
                texture_mins,
                [image.width, image.height],
            );
            let out = if image.is_sky() {
                &mut sky_indices
            } else {
                &mut by_texture[texture]
            };

            if image.is_water() {
                // Liquids are never lightmapped.
                let light = FaceLight::FullBright;
                for piece in subdivide(corners) {
                    self.push_polygon(&piece, out, |position| {
                        let [s, t] = tex_info.texel(position);
                        Vertex {
                            position,
                            uv: [s - tex_info.s[3], t - tex_info.t[3]],
                            light_uv: normalize(light.texel([s, t]), atlas_size),
                            kind: kind::WATER,
                            texel_width: 0.0,
                        }
                    });
                }
                continue;
            }

            let light = &lightmaps.faces[face];
            let kind = if image.is_conveyor() {
                kind::CONVEYOR
            } else {
                kind::SURFACE
            };
            self.push_polygon(corners, out, |position| {
                let [s, t] = tex_info.texel(position);
                Vertex {
                    position,
                    uv: [s / image.width as f32, t / image.height as f32],
                    light_uv: normalize(light.texel([s, t]), atlas_size),
                    kind,
                    texel_width: 1.0 / image.width as f32,
                }
            });
        }

        let mut part = Part::default();
        for (texture, texture_indices) in by_texture.into_iter().enumerate() {
            if texture_indices.is_empty() {
                continue;
            }

            let start = self.indices.len() as u32;
            self.indices.extend(texture_indices);
            let batch = Batch {
                texture,
                indices: start..self.indices.len() as u32,
            };

            if images[texture].is_water() {
                part.water.push(batch);
            } else {
                part.batches.push(batch);
            }
        }

        let sky_start = self.indices.len() as u32;
        self.indices.extend(sky_indices);
        part.sky = sky_start..self.indices.len() as u32;

        Ok(part)
    }

    /// Adds a convex polygon as a triangle fan.
    fn push_polygon(
        &mut self,
        corners: &[[f32; 3]],
        indices: &mut Vec<u32>,
        vertex: impl Fn([f32; 3]) -> Vertex,
    ) {
        let first = self.vertices.len() as u32;
        self.vertices
            .extend(corners.iter().map(|&corner| vertex(corner)));

        for corner in 1..corners.len() as u32 - 1 {
            indices.extend([first, first + corner, first + corner + 1]);
        }
    }
}

/// Joins outlines into one, returning where each input's faces landed.
pub fn concat(parts: Vec<Outlines>) -> (Outlines, Vec<Range<usize>>) {
    let mut joined = Outlines::default();
    let mut ranges = Vec::with_capacity(parts.len());

    for part in parts {
        let shift = joined.positions.len() as u32;
        let start = joined.faces.len();

        joined.positions.extend(part.positions);
        joined
            .faces
            .extend(part.faces.into_iter().map(|span| FaceSpan {
                first: span.first + shift,
                ..span
            }));
        ranges.push(start..joined.faces.len());
    }

    (joined, ranges)
}

fn normalize([x, y]: [f32; 2], [width, height]: [f32; 2]) -> [f32; 2] {
    [x / width, y / height]
}

/// The engine's `SubdividePolygon_r`: cuts a convex polygon on the 64-unit
/// grid line nearest its middle, along each axis in turn, until no piece
/// spans a grid line by more than 8 units on both sides. Pieces keep the
/// polygon's winding.
fn subdivide(corners: &[[f32; 3]]) -> Vec<Vec<[f32; 3]>> {
    let mut pieces = Vec::new();
    subdivide_into(corners.to_vec(), &mut pieces);
    pieces
}

fn subdivide_into(corners: Vec<[f32; 3]>, pieces: &mut Vec<Vec<[f32; 3]>>) {
    let mut mins = [f32::MAX; 3];
    let mut maxs = [f32::MIN; 3];
    for corner in &corners {
        for axis in 0..3 {
            mins[axis] = mins[axis].min(corner[axis]);
            maxs[axis] = maxs[axis].max(corner[axis]);
        }
    }

    for axis in 0..3 {
        let middle = (mins[axis] + maxs[axis]) * 0.5;
        let cut = SUBDIVIDE_SIZE * (middle / SUBDIVIDE_SIZE + 0.5).floor();
        if maxs[axis] - cut < SUBDIVIDE_MARGIN || cut - mins[axis] < SUBDIVIDE_MARGIN {
            continue;
        }

        let mut front = Vec::new();
        let mut back = Vec::new();
        for (index, &corner) in corners.iter().enumerate() {
            let next = corners[(index + 1) % corners.len()];
            let distance = corner[axis] - cut;
            let next_distance = next[axis] - cut;

            if distance >= 0.0 {
                front.push(corner);
            }
            if distance <= 0.0 {
                back.push(corner);
            }
            if distance == 0.0 || next_distance == 0.0 {
                continue;
            }
            if (distance > 0.0) != (next_distance > 0.0) {
                let fraction = distance / (distance - next_distance);
                let split = [0, 1, 2].map(|i| corner[i] + fraction * (next[i] - corner[i]));
                front.push(split);
                back.push(split);
            }
        }

        subdivide_into(front, pieces);
        subdivide_into(back, pieces);
        return;
    }

    pieces.push(corners);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every face is full bright and reads texel (0, 0) of a 4x2 atlas.
    fn atlas(face_count: usize) -> LightmapAtlas {
        LightmapAtlas {
            width: 4,
            height: 2,
            layers: vec![vec![0; 4 * 2 * 4]],
            texel_styles: vec![[0; 4]; 4 * 2],
            faces: vec![FaceLight::FullBright; face_count],
        }
    }

    fn image(name: &str, size: u32) -> Image {
        Image {
            name: name.into(),
            width: size,
            height: size,
            levels: std::array::from_fn(|_| Vec::new()),
            masked: false,
        }
    }

    fn tex_info(texture: u32) -> TexInfo {
        TexInfo {
            s: [1.0, 0.0, 0.0, 0.0],
            t: [0.0, 1.0, 0.0, 0.0],
            texture,
            flags: 0,
        }
    }

    fn triangle(first: u32, tex_info: u16) -> FaceSpan {
        FaceSpan {
            first,
            count: 3,
            normal: [0.0, 0.0, 1.0],
            tex_info,
            face: 0,
        }
    }

    fn outlines(faces: Vec<FaceSpan>) -> Outlines {
        let corner = [[0.0, 0.0, 0.0], [32.0, 0.0, 0.0], [32.0, 64.0, 0.0]];

        Outlines {
            positions: corner.repeat(faces.len()),
            faces,
        }
    }

    fn build_one(outlines: &Outlines, tex_infos: &[TexInfo], images: &[Image]) -> Mesh {
        let faces = outlines.faces.len();
        Mesh::build(
            outlines,
            std::slice::from_ref(&(0..faces)),
            tex_infos,
            images,
            &atlas(faces),
        )
        .unwrap()
    }

    #[test]
    fn uv_is_texels_over_size_and_light_uv_is_normalized() {
        let mesh = build_one(
            &outlines(vec![triangle(0, 0)]),
            &[tex_info(0)],
            &[image("wall", 64)],
        );

        assert_eq!(mesh.vertices[2].uv, [0.5, 1.0]);
        assert_eq!(mesh.vertices[2].light_uv, [0.125, 0.25]);
        assert_eq!(mesh.vertices[2].kind, kind::SURFACE);
    }

    #[test]
    fn groups_faces_by_texture_and_keeps_sky_and_water_apart() {
        let faces = vec![
            triangle(0, 0),
            triangle(3, 1),
            triangle(6, 0),
            triangle(9, 2),
            triangle(12, 3),
        ];
        let images = [
            image("a", 16),
            image("sky", 16),
            image("b", 16),
            image("!w", 16),
        ];
        let tex_infos = [tex_info(0), tex_info(1), tex_info(2), tex_info(3)];

        let mesh = build_one(&outlines(faces), &tex_infos, &images);
        let part = &mesh.parts[0];

        assert_eq!(
            part.batches,
            [
                Batch {
                    texture: 0,
                    indices: 0..6
                },
                Batch {
                    texture: 2,
                    indices: 6..9
                },
            ]
        );
        assert_eq!(part.water[0].texture, 3);
        assert_eq!(part.water[0].indices, 9..12);
        assert_eq!(part.sky, 12..15);
        assert_eq!(mesh.indices[12..15], [3, 4, 5]);
    }

    #[test]
    fn parts_split_faces_by_range() {
        let outlines = outlines(vec![triangle(0, 0), triangle(3, 0)]);

        let mesh = Mesh::build(
            &outlines,
            &[0..1, 1..2],
            &[tex_info(0)],
            &[image("a", 16)],
            &atlas(2),
        )
        .unwrap();

        assert_eq!(mesh.parts[0].batches[0].indices, 0..3);
        assert_eq!(mesh.parts[1].batches[0].indices, 3..6);
    }

    #[test]
    fn water_keeps_texels_without_offset() {
        let mut water_tex_info = tex_info(0);
        water_tex_info.s[3] = 5.0;

        let mesh = build_one(
            &outlines(vec![triangle(0, 0)]),
            &[water_tex_info],
            &[image("!water", 64)],
        );

        let corner = mesh
            .vertices
            .iter()
            .find(|vertex| vertex.position == [32.0, 64.0, 0.0])
            .unwrap();
        assert_eq!(corner.uv, [32.0, 64.0]);
        assert_eq!(corner.kind, kind::WATER);
    }

    #[test]
    fn subdivision_cuts_on_the_64_unit_grid() {
        let square = [
            [0.0, 0.0, 0.0],
            [0.0, 128.0, 0.0],
            [128.0, 128.0, 0.0],
            [128.0, 0.0, 0.0],
        ];

        let pieces = subdivide(&square);

        assert_eq!(pieces.len(), 4);
        for piece in &pieces {
            assert_eq!(piece.len(), 4);
            for axis in 0..2 {
                let low = piece.iter().map(|p| p[axis]).fold(f32::MAX, f32::min);
                let high = piece.iter().map(|p| p[axis]).fold(f32::MIN, f32::max);
                assert_eq!(high - low, 64.0);
            }
        }
    }

    #[test]
    fn subdivision_skips_cuts_near_an_edge() {
        let strip = [
            [0.0, 0.0, 0.0],
            [0.0, 70.0, 0.0],
            [70.0, 70.0, 0.0],
            [70.0, 0.0, 0.0],
        ];

        assert_eq!(subdivide(&strip).len(), 1);
    }

    #[test]
    fn concat_shifts_positions() {
        let (joined, ranges) = concat(vec![
            outlines(vec![triangle(0, 0)]),
            outlines(vec![triangle(0, 0), triangle(3, 0)]),
        ]);

        assert_eq!(ranges, [0..1, 1..3]);
        assert_eq!(joined.faces[2].first, 6);
        assert_eq!(joined.positions.len(), 9);
    }

    #[test]
    fn rejects_missing_texture() {
        let outlines = outlines(vec![triangle(0, 0)]);
        let result = Mesh::build(
            &outlines,
            std::slice::from_ref(&(0..1)),
            &[tex_info(7)],
            &[image("wall", 16)],
            &atlas(1),
        );

        assert!(result.is_err());
    }
}
