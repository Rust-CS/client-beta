use std::fmt;

mod entities;
mod geometry;

pub use entities::{Entity, parse_entities};
pub use geometry::{FaceProblem, FaceSpan, Outlines};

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

#[derive(Debug, PartialEq, Eq)]
pub enum BspError {
    TooShort,
    BadVersion(i32),
    LumpOutOfBounds(LumpKind),
    BadLumpSize(LumpKind),
    BadFace { face: usize, problem: FaceProblem },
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

    /// The entity lump is NUL-terminated text.
    pub fn entities_text(&self) -> String {
        let bytes = self.lump(LumpKind::Entities);
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());

        String::from_utf8_lossy(&bytes[..end]).into_owned()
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

fn read_u16(data: &[u8], at: usize) -> u16 {
    let bytes: [u8; 2] = data[at..at + 2].try_into().expect("slice is 2 bytes long");
    u16::from_le_bytes(bytes)
}

fn read_i32(data: &[u8], at: usize) -> i32 {
    let bytes: [u8; 4] = data[at..at + 4].try_into().expect("slice is 4 bytes long");
    i32::from_le_bytes(bytes)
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
