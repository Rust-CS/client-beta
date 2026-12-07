use crate::StudioError;
use crate::reader::Reader;

pub(crate) const MODEL_SIZE: usize = 112;
const MESH_SIZE: usize = 20;
const TRI_VERTEX_SIZE: usize = 8;

pub(crate) enum Problem {
    Read(StudioError),
    Mesh(usize),
}

impl From<StudioError> for Problem {
    fn from(error: StudioError) -> Self {
        Problem::Read(error)
    }
}

/// One choice of a body part: vertices and normals bound rigidly to bones.
#[derive(Debug, Clone, PartialEq)]
pub struct SubModel {
    pub name: String,
    pub vertices: Vec<[f32; 3]>,
    pub vertex_bones: Vec<u8>,
    pub normals: Vec<[f32; 3]>,
    pub normal_bones: Vec<u8>,
    pub meshes: Vec<Mesh>,
}

/// The triangles that share one skin reference.
#[derive(Debug, Clone, PartialEq)]
pub struct Mesh {
    pub skin_ref: usize,
    /// Triangle list, three per triangle, in the order the engine's strips
    /// and fans emit them.
    pub triangles: Vec<MeshVertex>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeshVertex {
    pub vertex: u16,
    pub normal: u16,
    /// Texel coordinates on the skin.
    pub s: i16,
    pub t: i16,
}

impl SubModel {
    pub(crate) fn read(reader: &Reader, at: usize) -> Result<Self, Problem> {
        let vertex_count = reader.count(at + 80, "model vertices")?;
        let normal_count = reader.count(at + 92, "model normals")?;
        let (mesh_count, meshes_at) = reader.table(at + 72, MESH_SIZE, "meshes")?;
        let vec3s = |count: usize, offset: usize| -> Result<Vec<[f32; 3]>, StudioError> {
            let offset = reader.count(offset, "model points")?;
            (0..count).map(|i| reader.vec3(offset + i * 12)).collect()
        };
        let bones = |count: usize, offset: usize| -> Result<Vec<u8>, StudioError> {
            let offset = reader.count(offset, "model bones")?;
            Ok(reader.bytes(offset, count, "model bones")?.to_vec())
        };

        let meshes = (0..mesh_count)
            .map(|mesh| {
                let base = meshes_at + mesh * MESH_SIZE;
                let commands = reader.count(base + 4, "triangle commands")?;
                let triangles = read_commands(reader, commands, vertex_count, normal_count)
                    .ok_or(Problem::Mesh(mesh))?;
                Ok(Mesh {
                    skin_ref: reader.count(base + 8, "skin reference")?,
                    triangles,
                })
            })
            .collect::<Result<_, Problem>>()?;

        Ok(SubModel {
            name: reader.name(at, 64)?,
            vertices: vec3s(vertex_count, at + 88)?,
            vertex_bones: bones(vertex_count, at + 84)?,
            normals: vec3s(normal_count, at + 100)?,
            normal_bones: bones(normal_count, at + 96)?,
            meshes,
        })
    }
}

/// Unrolls triangle commands: a positive count starts a strip, a negative
/// one a fan, zero ends the list.
fn read_commands(
    reader: &Reader,
    mut at: usize,
    vertex_count: usize,
    normal_count: usize,
) -> Option<Vec<MeshVertex>> {
    let mut out = Vec::new();

    loop {
        let count = reader.i16(at).ok()?;
        at += 2;
        if count == 0 {
            return Some(out);
        }

        let fan = count < 0;
        let run: Vec<MeshVertex> = (0..usize::from(count.unsigned_abs()))
            .map(|index| {
                let base = at + index * TRI_VERTEX_SIZE;
                let vertex = reader.u16(base).ok()?;
                let normal = reader.u16(base + 2).ok()?;
                if usize::from(vertex) >= vertex_count || usize::from(normal) >= normal_count {
                    return None;
                }
                Some(MeshVertex {
                    vertex,
                    normal,
                    s: reader.i16(base + 4).ok()?,
                    t: reader.i16(base + 6).ok()?,
                })
            })
            .collect::<Option<_>>()?;
        at += run.len() * TRI_VERTEX_SIZE;

        for index in 2..run.len() {
            let corners = if fan {
                [0, index - 1, index]
            } else if index % 2 == 0 {
                [index - 2, index - 1, index]
            } else {
                // GL flips every other strip triangle to keep one winding.
                [index - 1, index - 2, index]
            };
            out.extend(corners.map(|corner| run[corner]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commands(runs: &[i16]) -> Vec<u8> {
        runs.iter().flat_map(|value| value.to_le_bytes()).collect()
    }

    fn vertex(index: i16) -> [i16; 4] {
        [index, 0, index, 0]
    }

    #[test]
    fn strips_alternate_and_fans_pivot() {
        let mut data = vec![4];
        (0..4).for_each(|i| data.extend(vertex(i)));
        data.push(-4);
        (0..4).for_each(|i| data.extend(vertex(i)));
        data.push(0);
        let bytes = commands(&data);

        let triangles = read_commands(&Reader::new(&bytes), 0, 4, 1).unwrap();
        let order: Vec<u16> = triangles.iter().map(|v| v.vertex).collect();

        assert_eq!(order, [0, 1, 2, 2, 1, 3, 0, 1, 2, 0, 2, 3]);
    }

    #[test]
    fn rejects_vertices_out_of_range() {
        let mut data = vec![3];
        (0..3).for_each(|i| data.extend(vertex(i)));
        data.push(0);

        assert!(read_commands(&Reader::new(&commands(&data)), 0, 2, 1).is_none());
    }
}
