use std::fmt;

use crate::{Bsp, BspError, Edge, Face, Plane, SurfEdge};

/// Why a face could not be turned into a polygon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceProblem {
    TooFewEdges(u16),
    EdgesOutOfRange,
    EdgeIndex(u32),
    VertexIndex(u16),
    PlaneIndex(u16),
    TexInfoIndex(u16),
    LightmapOutOfRange,
}

impl fmt::Display for FaceProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FaceProblem::TooFewEdges(count) => write!(f, "{count} edges, a polygon needs 3"),
            FaceProblem::EdgesOutOfRange => write!(f, "edge range runs past the SurfEdges lump"),
            FaceProblem::EdgeIndex(index) => write!(f, "edge {index} does not exist"),
            FaceProblem::VertexIndex(index) => write!(f, "vertex {index} does not exist"),
            FaceProblem::PlaneIndex(index) => write!(f, "plane {index} does not exist"),
            FaceProblem::TexInfoIndex(index) => write!(f, "texinfo {index} does not exist"),
            FaceProblem::LightmapOutOfRange => write!(f, "lightmap runs past the Lighting lump"),
        }
    }
}

/// Where one face's corners sit in `Outlines::positions`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceSpan {
    pub first: u32,
    pub count: u32,
    /// Unit normal of the side the face is seen from.
    pub normal: [f32; 3],
    /// Index into the TexInfo lump, already checked to exist.
    pub tex_info: u16,
    /// Index into the Faces lump.
    pub face: u32,
}

/// The corners of every face, stored one after another in face order. A flat
/// list instead of a Vec per face goes to the GPU as a single buffer.
///
/// Corners run clockwise when seen from the visible side, as the map
/// compiler writes them.
#[derive(Debug, Default, PartialEq)]
pub struct Outlines {
    pub positions: Vec<[f32; 3]>,
    pub faces: Vec<FaceSpan>,
}

impl Outlines {
    /// The faces of model 0, the world itself.
    pub fn world(bsp: &Bsp) -> Result<Self, BspError> {
        Self::model(bsp, 0)
    }

    pub fn model(bsp: &Bsp, model: usize) -> Result<Self, BspError> {
        let vertices = bsp.vertices()?;
        let edges = bsp.edges()?;
        let surf_edges = bsp.surf_edges()?;
        let faces = bsp.faces()?;
        let planes = bsp.planes()?;
        let tex_info_count = bsp.tex_infos()?.len();

        let bad_model = BspError::BadModel(model);
        let range = bsp
            .models()?
            .get(model)
            .ok_or(bad_model.clone())
            .and_then(|m| {
                let first = m.first_face as usize;
                let end = first.checked_add(m.face_count as usize);
                end.filter(|&end| end <= faces.len())
                    .map(|end| first..end)
                    .ok_or(bad_model)
            })?;

        let mut outlines = Outlines::default();
        for (index, face) in faces.iter().enumerate().take(range.end).skip(range.start) {
            let first = outlines.positions.len() as u32;
            let as_bad_face = |problem| BspError::BadFace {
                face: index,
                problem,
            };

            let normal = visible_normal(face, &planes).map_err(as_bad_face)?;
            if usize::from(face.tex_info) >= tex_info_count {
                return Err(as_bad_face(FaceProblem::TexInfoIndex(face.tex_info)));
            }

            corners(
                face,
                &surf_edges,
                &edges,
                &vertices,
                &mut outlines.positions,
            )
            .map_err(as_bad_face)?;

            outlines.faces.push(FaceSpan {
                first,
                count: u32::from(face.edge_count),
                normal,
                tex_info: face.tex_info,
                face: index as u32,
            });
        }

        Ok(outlines)
    }

    /// Indices into `positions` that split every face into a triangle fan.
    /// BSP faces are convex, so a fan from the first corner covers each one.
    pub fn triangle_indices(&self) -> Vec<u32> {
        let mut indices = Vec::new();

        for span in &self.faces {
            for corner in 1..span.count - 1 {
                indices.push(span.first);
                indices.push(span.first + corner);
                indices.push(span.first + corner + 1);
            }
        }

        indices
    }
}

fn visible_normal(face: &Face, planes: &[Plane]) -> Result<[f32; 3], FaceProblem> {
    let plane = planes
        .get(usize::from(face.plane))
        .ok_or(FaceProblem::PlaneIndex(face.plane))?;

    if face.back_side {
        Ok(plane.normal.map(|axis| -axis))
    } else {
        Ok(plane.normal)
    }
}

fn corners(
    face: &Face,
    surf_edges: &[SurfEdge],
    edges: &[Edge],
    vertices: &[[f32; 3]],
    out: &mut Vec<[f32; 3]>,
) -> Result<(), FaceProblem> {
    if face.edge_count < 3 {
        return Err(FaceProblem::TooFewEdges(face.edge_count));
    }

    let first = face.first_edge as usize;
    let outline = first
        .checked_add(usize::from(face.edge_count))
        .and_then(|end| surf_edges.get(first..end))
        .ok_or(FaceProblem::EdgesOutOfRange)?;

    for surf_edge in outline {
        let edge = edges
            .get(surf_edge.edge as usize)
            .ok_or(FaceProblem::EdgeIndex(surf_edge.edge))?;

        let vertex = surf_edge.first_vertex(*edge);
        let position = vertices
            .get(usize::from(vertex))
            .ok_or(FaceProblem::VertexIndex(vertex))?;

        out.push(*position);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQUARE: [[f32; 3]; 4] = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];

    // Edge 0 is the unused placeholder, as in real maps.
    const SQUARE_EDGES: [Edge; 5] = [
        Edge { start: 0, end: 0 },
        Edge { start: 0, end: 1 },
        Edge { start: 2, end: 1 },
        Edge { start: 2, end: 3 },
        Edge { start: 3, end: 0 },
    ];

    fn face(first_edge: u32, edge_count: u16) -> Face {
        Face {
            plane: 0,
            back_side: false,
            first_edge,
            edge_count,
            tex_info: 0,
            light_styles: [255; 4],
            light_offset: None,
        }
    }

    fn surf(edge: u32, reversed: bool) -> SurfEdge {
        SurfEdge { edge, reversed }
    }

    #[test]
    fn walks_reversed_edges_in_order() {
        let surf_edges = [
            surf(1, false),
            surf(2, true),
            surf(3, false),
            surf(4, false),
        ];

        let mut out = Vec::new();
        corners(&face(0, 4), &surf_edges, &SQUARE_EDGES, &SQUARE, &mut out).unwrap();

        assert_eq!(out, SQUARE);
    }

    #[test]
    fn rejects_edge_range_past_lump() {
        let surf_edges = [surf(1, false); 3];
        let result = corners(
            &face(1, 3),
            &surf_edges,
            &SQUARE_EDGES,
            &SQUARE,
            &mut Vec::new(),
        );

        assert_eq!(result, Err(FaceProblem::EdgesOutOfRange));
    }

    #[test]
    fn rejects_huge_first_edge() {
        let surf_edges = [surf(1, false); 3];
        let result = corners(
            &face(u32::MAX, 3),
            &surf_edges,
            &SQUARE_EDGES,
            &SQUARE,
            &mut Vec::new(),
        );

        assert_eq!(result, Err(FaceProblem::EdgesOutOfRange));
    }

    #[test]
    fn rejects_missing_edge_and_vertex() {
        let missing_edge = [surf(1, false), surf(9, false), surf(3, false)];
        let result = corners(
            &face(0, 3),
            &missing_edge,
            &SQUARE_EDGES,
            &SQUARE,
            &mut Vec::new(),
        );
        assert_eq!(result, Err(FaceProblem::EdgeIndex(9)));

        let bad_vertex_edges = [Edge { start: 0, end: 0 }, Edge { start: 7, end: 0 }];
        let surf_edges = [surf(1, false); 3];
        let result = corners(
            &face(0, 3),
            &surf_edges,
            &bad_vertex_edges,
            &SQUARE,
            &mut Vec::new(),
        );
        assert_eq!(result, Err(FaceProblem::VertexIndex(7)));
    }

    #[test]
    fn back_side_flips_plane_normal() {
        let planes = [Plane {
            normal: [0.0, 0.0, 1.0],
            distance: 0.0,
            kind: 2,
        }];
        let mut back = face(0, 3);
        back.back_side = true;

        assert_eq!(visible_normal(&face(0, 3), &planes), Ok([0.0, 0.0, 1.0]));
        assert_eq!(visible_normal(&back, &planes), Ok([-0.0, -0.0, -1.0]));
    }

    #[test]
    fn rejects_missing_plane() {
        let mut face = face(0, 3);
        face.plane = 4;

        assert_eq!(visible_normal(&face, &[]), Err(FaceProblem::PlaneIndex(4)));
    }

    #[test]
    fn rejects_face_with_two_edges() {
        let result = corners(&face(0, 2), &[], &SQUARE_EDGES, &SQUARE, &mut Vec::new());

        assert_eq!(result, Err(FaceProblem::TooFewEdges(2)));
    }

    #[test]
    fn fans_each_face_from_its_first_corner() {
        let outlines = Outlines {
            positions: vec![[0.0; 3]; 7],
            faces: vec![
                FaceSpan {
                    first: 0,
                    count: 3,
                    normal: [0.0; 3],
                    tex_info: 0,
                    face: 0,
                },
                FaceSpan {
                    first: 3,
                    count: 4,
                    normal: [0.0; 3],
                    tex_info: 0,
                    face: 0,
                },
            ],
        };

        assert_eq!(outlines.triangle_indices(), [0, 1, 2, 3, 4, 5, 3, 5, 6]);
    }
}
