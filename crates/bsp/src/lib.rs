use std::fmt;

mod entities;
mod geometry;
mod lightmap;
mod texture;
mod wad;

pub use entities::{Entity, parse_entities};
pub use geometry::{FaceProblem, FaceSpan, Outlines};
pub use lightmap::{LIGHTMAP_SCALE, LightmapExtents};
pub use texture::{MIP_LEVELS, MipPixels, MipTexture, TextureProblem};
pub use wad::{Wad, WadError};

const BSP_VERSION: i32 = 30;
const LUMP_COUNT: usize = 15;
const HEADER_SIZE: usize = 4 + LUMP_COUNT * 8;

/// Lump order in a GoldSrc BSP v30 header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LumpKind {
    Entities,
    Planes,
    Textures,
    Vertices,
    Visibility,
    Nodes,
    TexInfo,
    Faces,
    Lighting,
    ClipNodes,
    Leaves,
    MarkSurfaces,
    Edges,
    SurfEdges,
    Models,
}

const LUMP_KINDS: [LumpKind; LUMP_COUNT] = [
    LumpKind::Entities,
    LumpKind::Planes,
    LumpKind::Textures,
    LumpKind::Vertices,
    LumpKind::Visibility,
    LumpKind::Nodes,
    LumpKind::TexInfo,
    LumpKind::Faces,
    LumpKind::Lighting,
    LumpKind::ClipNodes,
    LumpKind::Leaves,
    LumpKind::MarkSurfaces,
    LumpKind::Edges,
    LumpKind::SurfEdges,
    LumpKind::Models,
];

#[derive(Debug, Clone, Copy)]
struct Lump {
    offset: usize,
    length: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BspError {
    TooShort,
    BadVersion(i32),
    LumpOutOfBounds(LumpKind),
    BadLumpSize(LumpKind),
    BadFace {
        face: usize,
        problem: FaceProblem,
    },
    BadTexture {
        index: usize,
        problem: TextureProblem,
    },
    BadModel(usize),
}

/// One polygon of the map. Its outline is `edge_count` entries of the
/// SurfEdges lump starting at `first_edge`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Face {
    pub plane: u16,
    /// Nonzero when the face looks at the back of its plane.
    pub back_side: bool,
    pub first_edge: u32,
    pub edge_count: u16,
    pub tex_info: u16,
    pub light_styles: [u8; 4],
    /// Byte offset into the Lighting lump, or `None` for an unlit face.
    pub light_offset: Option<u32>,
}

/// The set of points `p` where `dot(normal, p) == distance`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plane {
    pub normal: [f32; 3],
    pub distance: f32,
    /// 0..=2 for a plane facing along X, Y or Z, 3..=5 for one closest to
    /// that axis. The compiler stores it so traces can skip a dot product.
    pub kind: i32,
}

/// A `light_styles` slot that holds no style. Used slots come first.
pub const NO_LIGHT_STYLE: u8 = 255;

const PLANE_SIZE: usize = 20;
const VERTEX_SIZE: usize = 12;
const FACE_SIZE: usize = 20;

/// A segment between two entries of the Vertices lump.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edge {
    pub start: u16,
    pub end: u16,
}

const EDGE_SIZE: usize = 4;

/// A reference from a face outline to an edge. The file stores it as a
/// signed index whose sign gives the direction, so edge 0 cannot be walked
/// backwards and compilers leave it unused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfEdge {
    pub edge: u32,
    /// The outline walks this edge from `end` to `start`.
    pub reversed: bool,
}

impl SurfEdge {
    /// The vertex this outline step starts from.
    pub fn first_vertex(self, edge: Edge) -> u16 {
        if self.reversed { edge.end } else { edge.start }
    }
}

const SURF_EDGE_SIZE: usize = 4;

/// How a texture is laid on a face: texel coordinates of a point `p` are
/// `dot(p, s.xyz) + s.w` and `dot(p, t.xyz) + t.w`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TexInfo {
    pub s: [f32; 4],
    pub t: [f32; 4],
    pub texture: u32,
    pub flags: u32,
}

impl TexInfo {
    /// Sky and liquids: no lightmap, drawn by their own rules.
    pub const SPECIAL: u32 = 1;

    pub fn texel(&self, point: [f32; 3]) -> [f32; 2] {
        let project =
            |axis: [f32; 4]| point[0] * axis[0] + point[1] * axis[1] + point[2] * axis[2] + axis[3];

        [project(self.s), project(self.t)]
    }
}

const TEX_INFO_SIZE: usize = 40;

/// Model 0 is the world; the others are brush entities such as doors and
/// triggers, referenced from the entity lump as `*1`, `*2` and so on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Model {
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
    pub origin: [f32; 3],
    pub head_nodes: [i32; 4],
    pub vis_leafs: i32,
    pub first_face: u32,
    pub face_count: u32,
}

const MODEL_SIZE: usize = 64;

/// Where a node's side leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Child {
    Node(usize),
    Leaf(usize),
}

/// A split of space by a plane; the faces on that plane are listed with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Node {
    pub plane: u32,
    /// The front side, then the back side.
    pub children: [Child; 2],
    pub first_face: u16,
    pub face_count: u16,
}

const NODE_SIZE: usize = 24;

/// A split of a clipping hull: each child is a clip node, or when
/// negative the contents on that side, one of [`contents`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipNode {
    pub plane: u32,
    /// The front side, then the back side.
    pub children: [i32; 2],
}

const CLIP_NODE_SIZE: usize = 8;

/// What fills a leaf: empty space, solid, water, sky and so on.
pub mod contents {
    pub const EMPTY: i32 = -1;
    pub const SOLID: i32 = -2;
    pub const WATER: i32 = -3;
    pub const SLIME: i32 = -4;
    pub const LAVA: i32 = -5;
    pub const SKY: i32 = -6;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Leaf {
    /// One of [`contents`].
    pub contents: i32,
    /// Byte offset into the Visibility lump, or `-1` when none.
    pub vis_offset: i32,
    pub mins: [i16; 3],
    pub maxs: [i16; 3],
    pub first_mark_surface: u16,
    pub mark_surface_count: u16,
}

const LEAF_SIZE: usize = 28;

impl fmt::Display for BspError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BspError::TooShort => write!(f, "file is shorter than a BSP header"),
            BspError::BadVersion(v) => write!(f, "BSP version {v}, expected {BSP_VERSION}"),
            BspError::LumpOutOfBounds(kind) => {
                write!(f, "lump {kind:?} points past the end of the file")
            }
            BspError::BadLumpSize(kind) => {
                write!(f, "lump {kind:?} length is not a whole number of records")
            }
            BspError::BadFace { face, problem } => write!(f, "face {face}: {problem}"),
            BspError::BadTexture { index, problem } => write!(f, "texture {index}: {problem}"),
            BspError::BadModel(index) => write!(f, "model {index} has faces past the Faces lump"),
        }
    }
}

impl std::error::Error for BspError {}

/// A parsed BSP that borrows the file bytes instead of copying them.
pub struct Bsp<'a> {
    data: &'a [u8],
    lumps: [Lump; LUMP_COUNT],
}

impl<'a> Bsp<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self, BspError> {
        if data.len() < HEADER_SIZE {
            return Err(BspError::TooShort);
        }

        let version = read_i32(data, 0);
        if version != BSP_VERSION {
            return Err(BspError::BadVersion(version));
        }

        let mut lumps = [Lump {
            offset: 0,
            length: 0,
        }; LUMP_COUNT];
        for (index, lump) in lumps.iter_mut().enumerate() {
            let at = 4 + index * 8;
            let kind = LUMP_KINDS[index];

            // Negative values come from a damaged file; try_from rejects them.
            let (Ok(offset), Ok(length)) = (
                usize::try_from(read_i32(data, at)),
                usize::try_from(read_i32(data, at + 4)),
            ) else {
                return Err(BspError::LumpOutOfBounds(kind));
            };

            if offset
                .checked_add(length)
                .is_none_or(|end| end > data.len())
            {
                return Err(BspError::LumpOutOfBounds(kind));
            }

            *lump = Lump { offset, length };
        }

        Ok(Bsp { data, lumps })
    }

    pub fn lump(&self, kind: LumpKind) -> &'a [u8] {
        let lump = self.lumps[kind as usize];
        &self.data[lump.offset..lump.offset + lump.length]
    }

    /// The map data covered by the multiplayer checksum, in header order.
    pub fn checksum_lumps(&self) -> impl Iterator<Item = &'a [u8]> + '_ {
        LUMP_KINDS[1..].iter().map(|&kind| self.lump(kind))
    }

    /// The entity lump is NUL-terminated text.
    pub fn entities_text(&self) -> String {
        let bytes = self.lump(LumpKind::Entities);
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());

        String::from_utf8_lossy(&bytes[..end]).into_owned()
    }

    pub fn tex_infos(&self) -> Result<Vec<TexInfo>, BspError> {
        let records = records(
            self.lump(LumpKind::TexInfo),
            TEX_INFO_SIZE,
            LumpKind::TexInfo,
        )?;

        let tex_infos = records
            .map(|r| TexInfo {
                s: std::array::from_fn(|i| read_f32(r, i * 4)),
                t: std::array::from_fn(|i| read_f32(r, 16 + i * 4)),
                texture: read_u32(r, 32),
                flags: read_u32(r, 36),
            })
            .collect();

        Ok(tex_infos)
    }

    pub fn models(&self) -> Result<Vec<Model>, BspError> {
        let records = records(self.lump(LumpKind::Models), MODEL_SIZE, LumpKind::Models)?;

        let models = records
            .map(|r| {
                let vec3 = |at: usize| std::array::from_fn(|i| read_f32(r, at + i * 4));

                Model {
                    mins: vec3(0),
                    maxs: vec3(12),
                    origin: vec3(24),
                    head_nodes: std::array::from_fn(|i| read_i32(r, 36 + i * 4)),
                    vis_leafs: read_i32(r, 52),
                    first_face: read_u32(r, 56),
                    face_count: read_u32(r, 60),
                }
            })
            .collect();

        Ok(models)
    }

    /// Entries of the texture lump in order; `None` marks a slot the
    /// compiler left empty.
    pub fn textures(&self) -> Result<Vec<Option<MipTexture>>, BspError> {
        let lump = self.lump(LumpKind::Textures);
        if lump.is_empty() {
            return Ok(Vec::new());
        }

        let bad_table = BspError::BadLumpSize(LumpKind::Textures);
        let count = lump
            .get(..4)
            .and_then(|bytes| usize::try_from(read_i32(bytes, 0)).ok())
            .ok_or(bad_table.clone())?;
        let table = count
            .checked_mul(4)
            .and_then(|len| lump.get(4..4 + len))
            .ok_or(bad_table)?;

        table
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .map(|(index, offset)| {
                let Ok(offset) = usize::try_from(read_i32(offset, 0)) else {
                    return Ok(None);
                };

                let bytes = lump.get(offset..).unwrap_or_default();
                MipTexture::parse(bytes)
                    .map(Some)
                    .map_err(|problem| BspError::BadTexture { index, problem })
            })
            .collect()
    }

    /// RGB samples of one light style of a face, `None` when the face has
    /// no lightmap or no style in that slot. `face_index` only labels the
    /// error.
    pub fn lightmap_samples(
        &self,
        face_index: u32,
        face: &Face,
        extents: &LightmapExtents,
        slot: usize,
    ) -> Result<Option<&'a [u8]>, BspError> {
        let Some(offset) = face.light_offset else {
            return Ok(None);
        };
        if face.light_styles[slot] == NO_LIGHT_STYLE {
            return Ok(None);
        }

        let size = extents.sample_count() * 3;
        let start = offset as usize + slot * size;

        self.lump(LumpKind::Lighting)
            .get(start..start + size)
            .map(Some)
            .ok_or(BspError::BadFace {
                face: face_index as usize,
                problem: FaceProblem::LightmapOutOfRange,
            })
    }

    /// The nodes of every model's hull 0; a model's tree starts at its
    /// `head_nodes[0]`.
    pub fn nodes(&self) -> Result<Vec<Node>, BspError> {
        let records = records(self.lump(LumpKind::Nodes), NODE_SIZE, LumpKind::Nodes)?;

        Ok(records
            .map(|r| {
                let child = |at: usize| {
                    let value = read_u16(r, at) as i16;
                    if value >= 0 {
                        Child::Node(value as usize)
                    } else {
                        Child::Leaf((-1 - i32::from(value)) as usize)
                    }
                };

                Node {
                    plane: read_u32(r, 0),
                    children: [child(4), child(6)],
                    first_face: read_u16(r, 20),
                    face_count: read_u16(r, 22),
                }
            })
            .collect())
    }

    /// The clipping trees of hulls 1 to 3, which collide boxes the size
    /// of players and monsters; a model's trees start at its
    /// `head_nodes[1..]`.
    pub fn clip_nodes(&self) -> Result<Vec<ClipNode>, BspError> {
        let records = records(
            self.lump(LumpKind::ClipNodes),
            CLIP_NODE_SIZE,
            LumpKind::ClipNodes,
        )?;

        Ok(records
            .map(|r| ClipNode {
                plane: read_u32(r, 0),
                children: [
                    i32::from(read_u16(r, 4) as i16),
                    i32::from(read_u16(r, 6) as i16),
                ],
            })
            .collect())
    }

    pub fn leaves(&self) -> Result<Vec<Leaf>, BspError> {
        let records = records(self.lump(LumpKind::Leaves), LEAF_SIZE, LumpKind::Leaves)?;

        Ok(records
            .map(|r| Leaf {
                contents: read_i32(r, 0),
                vis_offset: read_i32(r, 4),
                mins: [read_i16(r, 8), read_i16(r, 10), read_i16(r, 12)],
                maxs: [read_i16(r, 14), read_i16(r, 16), read_i16(r, 18)],
                first_mark_surface: read_u16(r, 20),
                mark_surface_count: read_u16(r, 22),
            })
            .collect())
    }

    /// MarkSurfaces lump: face indices referenced by each leaf.
    pub fn mark_surfaces(&self) -> Result<Vec<u16>, BspError> {
        let records = records(self.lump(LumpKind::MarkSurfaces), 2, LumpKind::MarkSurfaces)?;
        Ok(records.map(|r| read_u16(r, 0)).collect())
    }

    pub fn planes(&self) -> Result<Vec<Plane>, BspError> {
        let records = records(self.lump(LumpKind::Planes), PLANE_SIZE, LumpKind::Planes)?;

        let planes = records
            .map(|r| Plane {
                normal: [read_f32(r, 0), read_f32(r, 4), read_f32(r, 8)],
                distance: read_f32(r, 12),
                kind: read_i32(r, 16),
            })
            .collect();

        Ok(planes)
    }

    pub fn vertices(&self) -> Result<Vec<[f32; 3]>, BspError> {
        let records = records(
            self.lump(LumpKind::Vertices),
            VERTEX_SIZE,
            LumpKind::Vertices,
        )?;

        let vertices = records
            .map(|r| [read_f32(r, 0), read_f32(r, 4), read_f32(r, 8)])
            .collect();

        Ok(vertices)
    }

    pub fn faces(&self) -> Result<Vec<Face>, BspError> {
        let records = records(self.lump(LumpKind::Faces), FACE_SIZE, LumpKind::Faces)?;

        let faces = records
            .map(|r| Face {
                plane: read_u16(r, 0),
                back_side: read_u16(r, 2) != 0,
                // The compiler writes these as signed; a negative value only
                // comes from a broken file, so it is read as a huge index that
                // the SurfEdges range check will reject later.
                first_edge: read_i32(r, 4) as u32,
                edge_count: read_u16(r, 8),
                tex_info: read_u16(r, 10),
                light_styles: [r[12], r[13], r[14], r[15]],
                light_offset: u32::try_from(read_i32(r, 16)).ok(),
            })
            .collect();

        Ok(faces)
    }

    pub fn edges(&self) -> Result<Vec<Edge>, BspError> {
        let records = records(self.lump(LumpKind::Edges), EDGE_SIZE, LumpKind::Edges)?;

        let edges = records
            .map(|r| Edge {
                start: read_u16(r, 0),
                end: read_u16(r, 2),
            })
            .collect();

        Ok(edges)
    }

    pub fn surf_edges(&self) -> Result<Vec<SurfEdge>, BspError> {
        let records = records(
            self.lump(LumpKind::SurfEdges),
            SURF_EDGE_SIZE,
            LumpKind::SurfEdges,
        )?;

        let surf_edges = records
            .map(|r| {
                let value = read_i32(r, 0);

                // unsigned_abs also covers i32::MIN, where plain negation
                // would overflow.
                SurfEdge {
                    edge: value.unsigned_abs(),
                    reversed: value < 0,
                }
            })
            .collect();

        Ok(surf_edges)
    }
}

/// Splits a lump into fixed-size records.
fn records(
    lump: &[u8],
    size: usize,
    kind: LumpKind,
) -> Result<impl Iterator<Item = &[u8]>, BspError> {
    if !lump.len().is_multiple_of(size) {
        return Err(BspError::BadLumpSize(kind));
    }

    Ok(lump.chunks_exact(size))
}

pub(crate) fn read_u16(data: &[u8], at: usize) -> u16 {
    let bytes: [u8; 2] = data[at..at + 2].try_into().expect("slice is 2 bytes long");
    u16::from_le_bytes(bytes)
}

pub(crate) fn read_i16(data: &[u8], at: usize) -> i16 {
    let bytes: [u8; 2] = data[at..at + 2].try_into().expect("slice is 2 bytes long");
    i16::from_le_bytes(bytes)
}

pub(crate) fn read_i32(data: &[u8], at: usize) -> i32 {
    let bytes: [u8; 4] = data[at..at + 4].try_into().expect("slice is 4 bytes long");
    i32::from_le_bytes(bytes)
}

pub(crate) fn read_u32(data: &[u8], at: usize) -> u32 {
    let bytes: [u8; 4] = data[at..at + 4].try_into().expect("slice is 4 bytes long");
    u32::from_le_bytes(bytes)
}

fn read_f32(data: &[u8], at: usize) -> f32 {
    let bytes: [u8; 4] = data[at..at + 4].try_into().expect("slice is 4 bytes long");
    f32::from_le_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(version: i32, lumps: &[(i32, i32)]) -> Vec<u8> {
        let mut out = version.to_le_bytes().to_vec();
        for index in 0..LUMP_COUNT {
            let (offset, length) = lumps.get(index).copied().unwrap_or((HEADER_SIZE as i32, 0));
            out.extend_from_slice(&offset.to_le_bytes());
            out.extend_from_slice(&length.to_le_bytes());
        }
        out
    }

    #[test]
    fn rejects_short_file() {
        assert_eq!(Bsp::parse(&[0; 10]).err(), Some(BspError::TooShort));
    }

    #[test]
    fn rejects_quake_version() {
        assert_eq!(
            Bsp::parse(&header(29, &[])).err(),
            Some(BspError::BadVersion(29))
        );
    }

    #[test]
    fn rejects_lump_past_end() {
        let data = header(30, &[(HEADER_SIZE as i32, 100)]);
        assert_eq!(
            Bsp::parse(&data).err(),
            Some(BspError::LumpOutOfBounds(LumpKind::Entities))
        );
    }

    #[test]
    fn rejects_negative_offset() {
        let data = header(30, &[(-1, 0)]);
        assert_eq!(
            Bsp::parse(&data).err(),
            Some(BspError::LumpOutOfBounds(LumpKind::Entities))
        );
    }

    fn with_lump(kind: LumpKind, bytes: &[u8]) -> Vec<u8> {
        let mut lumps = [(HEADER_SIZE as i32, 0); LUMP_COUNT];
        lumps[kind as usize] = (HEADER_SIZE as i32, bytes.len() as i32);

        let mut data = header(30, &lumps);
        data.extend_from_slice(bytes);
        data
    }

    fn with_faces(face_bytes: &[u8]) -> Vec<u8> {
        with_lump(LumpKind::Faces, face_bytes)
    }

    #[test]
    fn reads_edges() {
        let bytes: Vec<u8> = [0u16, 0, 5, 9]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();

        let data = with_lump(LumpKind::Edges, &bytes);
        let edges = Bsp::parse(&data).unwrap().edges().unwrap();

        assert_eq!(
            edges,
            [Edge { start: 0, end: 0 }, Edge { start: 5, end: 9 }]
        );
    }

    #[test]
    fn reads_plane() {
        let mut bytes = Vec::new();
        for value in [0.0f32, 0.0, 1.0, 64.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&2i32.to_le_bytes());

        let data = with_lump(LumpKind::Planes, &bytes);
        let planes = Bsp::parse(&data).unwrap().planes().unwrap();

        assert_eq!(
            planes,
            [Plane {
                normal: [0.0, 0.0, 1.0],
                distance: 64.0,
                kind: 2,
            }]
        );
    }

    #[test]
    fn rejects_partial_edge() {
        let data = with_lump(LumpKind::Edges, &[0; EDGE_SIZE + 2]);
        let bsp = Bsp::parse(&data).unwrap();

        assert_eq!(
            bsp.edges().err(),
            Some(BspError::BadLumpSize(LumpKind::Edges))
        );
    }

    #[test]
    fn reads_surf_edge_direction() {
        let bytes: Vec<u8> = [3i32, -3, i32::MIN]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();

        let data = with_lump(LumpKind::SurfEdges, &bytes);
        let surf_edges = Bsp::parse(&data).unwrap().surf_edges().unwrap();

        assert_eq!(
            surf_edges,
            [
                SurfEdge {
                    edge: 3,
                    reversed: false
                },
                SurfEdge {
                    edge: 3,
                    reversed: true
                },
                SurfEdge {
                    edge: 1 << 31,
                    reversed: true
                },
            ]
        );
    }

    #[test]
    fn surf_edge_picks_vertex_by_direction() {
        let edge = Edge { start: 5, end: 9 };

        assert_eq!(
            SurfEdge {
                edge: 1,
                reversed: false
            }
            .first_vertex(edge),
            5
        );
        assert_eq!(
            SurfEdge {
                edge: 1,
                reversed: true
            }
            .first_vertex(edge),
            9
        );
    }

    #[test]
    fn reads_face_fields() {
        let mut face = Vec::new();
        face.extend_from_slice(&7u16.to_le_bytes());
        face.extend_from_slice(&1u16.to_le_bytes());
        face.extend_from_slice(&100i32.to_le_bytes());
        face.extend_from_slice(&4u16.to_le_bytes());
        face.extend_from_slice(&3u16.to_le_bytes());
        face.extend_from_slice(&[0, 255, 255, 255]);
        face.extend_from_slice(&(-1i32).to_le_bytes());

        let data = with_faces(&face);
        let faces = Bsp::parse(&data).unwrap().faces().unwrap();

        assert_eq!(
            faces,
            [Face {
                plane: 7,
                back_side: true,
                first_edge: 100,
                edge_count: 4,
                tex_info: 3,
                light_styles: [0, 255, 255, 255],
                light_offset: None,
            }]
        );
    }

    #[test]
    fn rejects_partial_face() {
        let data = with_faces(&[0; FACE_SIZE + 1]);
        let bsp = Bsp::parse(&data).unwrap();

        assert_eq!(
            bsp.faces().err(),
            Some(BspError::BadLumpSize(LumpKind::Faces))
        );
    }

    #[test]
    fn reads_entities_up_to_nul() {
        let text = b"{\n\"classname\" \"worldspawn\"\n}\n\0";
        let mut data = header(30, &[(HEADER_SIZE as i32, text.len() as i32)]);
        data.extend_from_slice(text);

        let bsp = Bsp::parse(&data).unwrap();
        assert!(bsp.entities_text().ends_with("}\n"));
    }
}
