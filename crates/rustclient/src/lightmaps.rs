use bsp::{Bsp, BspError, LIGHTMAP_SCALE, LightmapExtents, NO_LIGHT_STYLE, Outlines, TexInfo};

use crate::light_styles::STYLE_COUNT;

const ATLAS_WIDTH: u32 = 1024;
/// The texel faces drawn without a lightmap read: always full brightness.
const WHITE_TEXEL: [u32; 2] = [0, 0];
/// The texel faces that should be lit but have no lightmap read: no style
/// lights it, so it stays black.
const BLACK_TEXEL: [u32; 2] = [1, 0];
/// Light style slots per face.
pub const STYLE_SLOTS: usize = 4;
/// A slot style meaning "this slot is empty", as in the BSP.
pub const NO_STYLE: u8 = NO_LIGHT_STYLE;
/// A slot style meaning "light at exactly 1.0", for faces the engine does
/// not lightmap at all. Outside the BSP style range, so it cannot clash.
pub const FULL_BRIGHT_STYLE: u8 = 254;

/// Where a face reads its light from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceLight {
    /// Lightmaps at `origin` in every atlas layer up to the last used slot.
    Lightmap {
        origin: [u32; 2],
        extents: LightmapExtents,
        styles: [u8; STYLE_SLOTS],
    },
    /// Liquids, the sky, and every face of a map compiled without light.
    FullBright,
    /// A face that should be lit but has no lightmap: black, as in the
    /// engine.
    Dark,
}

impl FaceLight {
    /// Atlas texel coordinates for a point with these texture texels.
    pub fn texel(&self, texture_texel: [f32; 2]) -> [f32; 2] {
        match self {
            FaceLight::Lightmap {
                origin, extents, ..
            } => [0, 1].map(|axis| {
                let offset = texture_texel[axis] - extents.texture_mins[axis] as f32;
                // +0.5 lands on sample centers, so filtering never reaches
                // into the neighbouring lightmap.
                origin[axis] as f32 + offset / LIGHTMAP_SCALE as f32 + 0.5
            }),
            FaceLight::FullBright => WHITE_TEXEL.map(|coord| coord as f32 + 0.5),
            FaceLight::Dark => BLACK_TEXEL.map(|coord| coord as f32 + 0.5),
        }
    }

    /// The light style of each slot; empty slots come last.
    pub fn styles(&self) -> [u8; STYLE_SLOTS] {
        match self {
            FaceLight::Lightmap { styles, .. } => *styles,
            FaceLight::FullBright => [FULL_BRIGHT_STYLE, NO_STYLE, NO_STYLE, NO_STYLE],
            FaceLight::Dark => [NO_STYLE; STYLE_SLOTS],
        }
    }
}

/// Every lightmap of the world in one RGBA texture array: layer `n` holds
/// the lightmaps of style slot `n`.
pub struct LightmapAtlas {
    pub width: u32,
    pub height: u32,
    pub layers: Vec<Vec<u8>>,
    /// The light style of each slot, per texel, row by row.
    pub texel_styles: Vec<[u8; STYLE_SLOTS]>,
    /// One entry per `Outlines::faces` entry.
    pub faces: Vec<FaceLight>,
}

impl LightmapAtlas {
    pub fn build(map: &Bsp, outlines: &Outlines, tex_infos: &[TexInfo]) -> Result<Self, BspError> {
        let faces = map.faces()?;
        let map_is_lit = !map.lump(bsp::LumpKind::Lighting).is_empty();

        // Each face with its samples per used slot, not yet placed.
        let mut placed: Vec<(FaceLight, Vec<&[u8]>)> = Vec::with_capacity(outlines.faces.len());
        for span in &outlines.faces {
            let face = &faces[span.face as usize];
            let tex_info = &tex_infos[usize::from(span.tex_info)];

            if !map_is_lit || tex_info.flags & TexInfo::SPECIAL != 0 {
                placed.push((FaceLight::FullBright, Vec::new()));
                continue;
            }

            let start = span.first as usize;
            let corners = &outlines.positions[start..start + span.count as usize];
            let extents = LightmapExtents::of_face(corners, tex_info);

            let mut slots = Vec::new();
            for slot in 0..STYLE_SLOTS {
                match map.lightmap_samples(span.face, face, &extents, slot)? {
                    Some(samples) => slots.push(samples),
                    None => break,
                }
            }

            if slots.is_empty() {
                placed.push((FaceLight::Dark, slots));
                continue;
            }

            let mut styles = [NO_STYLE; STYLE_SLOTS];
            for (slot, style) in styles.iter_mut().enumerate().take(slots.len()) {
                let raw = face.light_styles[slot];
                // The engine has 64 styles; a larger number lights nothing.
                *style = if usize::from(raw) < STYLE_COUNT {
                    raw
                } else {
                    NO_STYLE
                };
            }

            let light = FaceLight::Lightmap {
                origin: [0, 0],
                extents,
                styles,
            };
            placed.push((light, slots));
        }

        let sizes: Vec<[u32; 2]> = placed
            .iter()
            .map(|(light, _)| match light {
                FaceLight::Lightmap { extents, .. } => extents.size,
                FaceLight::FullBright | FaceLight::Dark => [0, 0],
            })
            .collect();
        let (origins, height) = pack_shelves(&sizes, ATLAS_WIDTH, 1);
        let layer_count = placed
            .iter()
            .map(|(_, slots)| slots.len())
            .max()
            .unwrap_or(0)
            .max(1);

        let mut atlas = LightmapAtlas {
            width: ATLAS_WIDTH,
            height,
            layers: vec![vec![0; (ATLAS_WIDTH * height * 4) as usize]; layer_count],
            texel_styles: vec![[NO_STYLE; STYLE_SLOTS]; (ATLAS_WIDTH * height) as usize],
            faces: Vec::with_capacity(placed.len()),
        };
        atlas.put(0, WHITE_TEXEL, [255, 255, 255]);
        atlas.texel_styles[0] = FaceLight::FullBright.styles();

        for ((mut light, slots), origin) in placed.into_iter().zip(origins) {
            if let FaceLight::Lightmap {
                origin: at,
                extents,
                styles,
            } = &mut light
            {
                *at = origin;
                atlas.set_styles(origin, extents.size, *styles);
                for (layer, samples) in slots.iter().enumerate() {
                    for (index, rgb) in samples.as_chunks::<3>().0.iter().enumerate() {
                        let x = origin[0] + index as u32 % extents.size[0];
                        let y = origin[1] + index as u32 / extents.size[0];
                        atlas.put(layer, [x, y], *rgb);
                    }
                }
            }

            atlas.faces.push(light);
        }

        Ok(atlas)
    }

    fn set_styles(&mut self, origin: [u32; 2], size: [u32; 2], styles: [u8; STYLE_SLOTS]) {
        for y in origin[1]..origin[1] + size[1] {
            let row = (y * self.width) as usize;
            let start = row + origin[0] as usize;
            self.texel_styles[start..start + size[0] as usize].fill(styles);
        }
    }

    fn put(&mut self, layer: usize, [x, y]: [u32; 2], [r, g, b]: [u8; 3]) {
        let at = ((y * self.width + x) * 4) as usize;
        self.layers[layer][at..at + 4].copy_from_slice(&[r, g, b, 255]);
    }
}

/// Places rectangles on shelves from tallest to shortest, starting at row
/// `first_row`. Returns each rectangle's origin, in input order, and the
/// total height used. Zero-sized rectangles get no space.
fn pack_shelves(sizes: &[[u32; 2]], width: u32, first_row: u32) -> (Vec<[u32; 2]>, u32) {
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|&index| std::cmp::Reverse(sizes[index][1]));

    let mut origins = vec![[0, 0]; sizes.len()];
    let (mut x, mut y, mut shelf_height) = (0, first_row, 0);

    for index in order {
        let [w, h] = sizes[index];
        if w == 0 || h == 0 {
            continue;
        }

        if x + w > width {
            x = 0;
            y += shelf_height;
            shelf_height = 0;
        }

        origins[index] = [x, y];
        x += w;
        shelf_height = shelf_height.max(h);
    }

    (origins, y + shelf_height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shelves_do_not_overlap() {
        let sizes = [[3, 2], [4, 5], [0, 0], [5, 2], [2, 5]];

        let (origins, height) = pack_shelves(&sizes, 8, 1);

        assert_eq!(origins[1], [0, 1]);
        assert_eq!(origins[4], [4, 1]);
        assert_eq!(origins[0], [0, 6]);
        assert_eq!(origins[3], [3, 6]);
        assert_eq!(height, 8);

        for a in 0..sizes.len() {
            for b in a + 1..sizes.len() {
                let overlap = (0..2).all(|axis| {
                    origins[a][axis] < origins[b][axis] + sizes[b][axis]
                        && origins[b][axis] < origins[a][axis] + sizes[a][axis]
                });
                assert!(!overlap, "{a} and {b} overlap");
            }
        }
    }

    #[test]
    fn lightmap_texel_hits_sample_centers() {
        let light = FaceLight::Lightmap {
            origin: [10, 20],
            extents: LightmapExtents {
                texture_mins: [-16, 32],
                size: [3, 2],
            },
            styles: [0, NO_STYLE, NO_STYLE, NO_STYLE],
        };

        assert_eq!(light.texel([-16.0, 32.0]), [10.5, 20.5]);
        assert_eq!(light.texel([16.0, 48.0]), [12.5, 21.5]);
    }

    #[test]
    fn unlightmapped_faces_read_the_white_texel() {
        assert_eq!(FaceLight::FullBright.texel([123.0, -7.0]), [0.5, 0.5]);
        assert_eq!(FaceLight::Dark.texel([123.0, -7.0]), [1.5, 0.5]);
    }

    #[test]
    fn only_full_bright_faces_light_their_white_texel() {
        assert_eq!(FaceLight::FullBright.styles()[0], FULL_BRIGHT_STYLE);
        assert_eq!(FaceLight::Dark.styles(), [NO_STYLE; STYLE_SLOTS]);
    }
}
