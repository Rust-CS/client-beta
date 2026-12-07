use crate::TexInfo;

/// Texture texels covered by one lightmap sample along each axis.
pub const LIGHTMAP_SCALE: i32 = 16;

/// Where a face's lightmap sits in texture space and how many samples it
/// has. Sample `(x, y)` lies at texel
/// `texture_mins + (x, y) * LIGHTMAP_SCALE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LightmapExtents {
    pub texture_mins: [i32; 2],
    pub size: [u32; 2],
}

impl LightmapExtents {
    /// Computes the extents from the face corners bit for bit as the map
    /// compiler did, since the stored lightmap sizes depend on it. Its x87
    /// code evaluated the projection in extended precision and stored the
    /// result as a float; pure f32 or pure f64 arithmetic both disagree with
    /// the stored layout on real maps whenever a corner sits close to a
    /// multiple of 16.
    pub fn of_face(corners: &[[f32; 3]], tex_info: &TexInfo) -> Self {
        let mut mins = [f32::INFINITY; 2];
        let mut maxs = [f32::NEG_INFINITY; 2];

        for corner in corners {
            for (axis, vector) in [tex_info.s, tex_info.t].iter().enumerate() {
                let value = (f64::from(corner[0]) * f64::from(vector[0])
                    + f64::from(corner[1]) * f64::from(vector[1])
                    + f64::from(corner[2]) * f64::from(vector[2])
                    + f64::from(vector[3])) as f32;

                mins[axis] = mins[axis].min(value);
                maxs[axis] = maxs[axis].max(value);
            }
        }

        let scale = LIGHTMAP_SCALE as f32;
        let texture_mins = [0, 1].map(|axis| (mins[axis] / scale).floor() as i32);
        let block_maxs = [0, 1].map(|axis| (maxs[axis] / scale).ceil() as i32);

        LightmapExtents {
            texture_mins: texture_mins.map(|block| block * LIGHTMAP_SCALE),
            size: [0, 1].map(|axis| (block_maxs[axis] - texture_mins[axis] + 1) as u32),
        }
    }

    pub fn sample_count(&self) -> usize {
        self.size[0] as usize * self.size[1] as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tex_info(offset_s: f32) -> TexInfo {
        TexInfo {
            s: [1.0, 0.0, 0.0, offset_s],
            t: [0.0, 1.0, 0.0, 0.0],
            texture: 0,
            flags: 0,
        }
    }

    #[test]
    fn aligned_square_has_one_extra_sample() {
        let square = [
            [0.0, 0.0, 0.0],
            [32.0, 0.0, 0.0],
            [32.0, 64.0, 0.0],
            [0.0, 64.0, 0.0],
        ];

        let extents = LightmapExtents::of_face(&square, &tex_info(0.0));

        assert_eq!(extents.texture_mins, [0, 0]);
        assert_eq!(extents.size, [3, 5]);
    }

    #[test]
    fn unaligned_edges_round_outwards() {
        let strip = [[0.0, 0.0, 0.0], [20.0, 0.0, 0.0], [20.0, 16.0, 0.0]];

        let extents = LightmapExtents::of_face(&strip, &tex_info(-4.0));

        // s runs from -4 to 16: blocks -1 to 1.
        assert_eq!(extents.texture_mins, [-16, 0]);
        assert_eq!(extents.size, [3, 2]);
        assert_eq!(extents.sample_count(), 6);
    }
}
