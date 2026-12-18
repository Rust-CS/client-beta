//! Leaf PVS from the BSP Visibility lump (`R_MarkLeaves` / `Mod_LeafPVS`).

use bsp::{Bsp, Leaf, Node, Plane};
use glam::Vec3;

/// Decompressed Potentially Visible Set for the view leaf.
#[derive(Clone)]
pub struct Pvs {
    leaves: Vec<Leaf>,
    nodes: Vec<Node>,
    planes: Vec<Plane>,
    /// Raw Visibility lump.
    vis: Vec<u8>,
    /// MarkSurfaces face indices.
    marks: Vec<u16>,
    face_count: usize,
    /// Bitset sized to `(leaf_count + 7) / 8`, leaf 0 unused (solid).
    bits: Vec<u8>,
    /// Faces marked from visible leaves (`R_MarkLeaves` surface chain).
    face_bits: Vec<u8>,
    /// When true, skip per-face cull and draw stock texture batches.
    all_faces: bool,
    view_leaf: usize,
}

impl Pvs {
    pub fn build(map: &Bsp<'_>) -> Result<Self, bsp::BspError> {
        let faces = map.faces()?;
        Ok(Self {
            leaves: map.leaves()?,
            nodes: map.nodes()?,
            planes: map.planes()?,
            vis: map.lump(bsp::LumpKind::Visibility).to_vec(),
            marks: map.mark_surfaces()?,
            face_count: faces.len(),
            bits: Vec::new(),
            face_bits: Vec::new(),
            all_faces: true,
            view_leaf: 0,
        })
    }

    /// Point → leaf index (0 = solid leaf).
    pub fn point_leaf(&self, point: Vec3) -> usize {
        use bsp::Child;
        let mut index = 0usize;
        loop {
            let Some(n) = self.nodes.get(index) else {
                return 0;
            };
            let Some(plane) = self.planes.get(n.plane as usize) else {
                return 0;
            };
            let dist = point.dot(Vec3::from_array(plane.normal)) - plane.distance;
            match n.children[usize::from(dist < 0.0)] {
                Child::Node(next) => index = next,
                Child::Leaf(leaf) => return leaf,
            }
        }
    }

    /// Refresh the PVS bitset for `eye` (`R_MarkLeaves`).
    pub fn mark(&mut self, eye: Vec3) {
        let leaf = self.point_leaf(eye);
        if leaf == self.view_leaf && !self.bits.is_empty() {
            return;
        }
        self.view_leaf = leaf;
        // Vis bitset covers leaves[1..] only — bit i ↔ leaf i+1 (Quake/Xash).
        let vis_leafs = self.leaves.len().saturating_sub(1);
        let bytes = (vis_leafs + 7) / 8;
        self.bits = vec![0; bytes];
        let face_bytes = (self.face_count + 7) / 8;
        self.face_bits = vec![0; face_bytes];
        if leaf == 0 || leaf >= self.leaves.len() {
            // Solid / invalid: show everything.
            self.bits.fill(0xff);
            self.face_bits.fill(0xff);
            self.all_faces = true;
            return;
        }
        let visofs = self.leaves[leaf].vis_offset;
        if visofs < 0 || self.vis.is_empty() {
            self.bits.fill(0xff);
            self.face_bits.fill(0xff);
            self.all_faces = true;
            return;
        }
        decompress(&self.vis[visofs as usize..], &mut self.bits);
        // Always see our own leaf (bit leaf-1).
        set_bit(&mut self.bits, leaf - 1);
        self.mark_faces();
        self.all_faces = false;
    }

    fn mark_faces(&mut self) {
        self.face_bits.fill(0);
        for (li, leaf) in self.leaves.iter().enumerate().skip(1) {
            if !self.leaf_visible(li) {
                continue;
            }
            let start = usize::from(leaf.first_mark_surface);
            let end = start.saturating_add(usize::from(leaf.mark_surface_count));
            for &face in self
                .marks
                .get(start..end.min(self.marks.len()))
                .unwrap_or(&[])
            {
                let face = usize::from(face);
                if face < self.face_count {
                    set_bit(&mut self.face_bits, face);
                }
            }
        }
    }

    pub fn leaf_visible(&self, leaf: usize) -> bool {
        if self.bits.is_empty() {
            return true;
        }
        // Leaf 0 is solid; vis bits start at leaf 1 → bit 0.
        if leaf == 0 || leaf >= self.leaves.len() {
            return true;
        }
        test_bit(&self.bits, leaf - 1)
    }

    /// World face visible after the last [`Self::mark`].
    pub fn face_visible(&self, face: usize) -> bool {
        if self.face_bits.is_empty() {
            return true;
        }
        if face >= self.face_count {
            return true;
        }
        test_bit(&self.face_bits, face)
    }

    /// True when PVS is unset or every face should draw (stock texture batches).
    pub fn shows_all_faces(&self) -> bool {
        self.all_faces || self.face_bits.is_empty()
    }

    pub fn view_leaf(&self) -> usize {
        self.view_leaf
    }

    /// Axis-aligned box visible if the center or any corner leaf is in the PVS.
    pub fn box_visible(&self, mins: Vec3, maxs: Vec3) -> bool {
        if self.bits.is_empty() {
            return true;
        }
        let center = (mins + maxs) * 0.5;
        if self.leaf_visible(self.point_leaf(center)) {
            return true;
        }
        for z in [mins.z, maxs.z] {
            for y in [mins.y, maxs.y] {
                for x in [mins.x, maxs.x] {
                    if self.leaf_visible(self.point_leaf(Vec3::new(x, y, z))) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// True when `point` lies in a PVS leaf (or PVS is unset).
    pub fn point_visible(&self, point: Vec3) -> bool {
        self.leaf_visible(self.point_leaf(point))
    }
}

/// GoldSrc RLE visibility decompress into `out`.
fn decompress(src: &[u8], out: &mut [u8]) {
    let mut i = 0;
    let mut o = 0;
    while o < out.len() && i < src.len() {
        let byte = src[i];
        i += 1;
        if byte == 0 {
            let Some(&count) = src.get(i) else {
                break;
            };
            i += 1;
            let end = (o + usize::from(count)).min(out.len());
            out[o..end].fill(0);
            o = end;
        } else {
            out[o] = byte;
            o += 1;
        }
    }
}

fn set_bit(bits: &mut [u8], leaf: usize) {
    if let Some(byte) = bits.get_mut(leaf / 8) {
        *byte |= 1 << (leaf & 7);
    }
}

fn test_bit(bits: &[u8], leaf: usize) -> bool {
    bits.get(leaf / 8)
        .is_some_and(|byte| byte & (1 << (leaf & 7)) != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decompresses_runs_of_zeros() {
        let mut out = [0xff; 8];
        decompress(&[0x01, 0x00, 0x03, 0x02], &mut out);
        assert_eq!(&out[..5], &[0x01, 0x00, 0x00, 0x00, 0x02]);
    }
}
