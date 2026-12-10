use std::fmt;

use crate::{read_u16, read_u32};

pub const MIP_LEVELS: usize = 4;
const NAME_SIZE: usize = 16;
const HEADER_SIZE: usize = NAME_SIZE + 4 + 4 + MIP_LEVELS * 4;
const PALETTE_COLORS: usize = 256;

/// A paletted texture with its four mip levels, in the layout shared by the
/// BSP texture lump and WAD3 files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MipTexture {
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// `None` when the pixels live in a WAD file instead.
    pub pixels: Option<MipPixels>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MipPixels {
    /// Palette indices of each level, the level `n` being
    /// `(width >> n) * (height >> n)` bytes.
    pub levels: [Vec<u8>; MIP_LEVELS],
    pub palette: Vec<[u8; 3]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextureProblem {
    TooShort,
    BadSize { width: u32, height: u32 },
    LevelOutOfRange(usize),
    PaletteOutOfRange,
    BadPaletteSize(u16),
}

impl fmt::Display for TextureProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TextureProblem::TooShort => write!(f, "shorter than a texture header"),
            TextureProblem::BadSize { width, height } => {
                write!(f, "size {width}x{height} is not a nonzero multiple of 16")
            }
            TextureProblem::LevelOutOfRange(level) => {
                write!(f, "mip level {level} runs past the data")
            }
            TextureProblem::PaletteOutOfRange => write!(f, "palette runs past the data"),
            TextureProblem::BadPaletteSize(size) => {
                write!(f, "palette of {size} colors, expected 256")
            }
        }
    }
}

impl MipTexture {
    /// Parses a texture whose header starts at `data[0]`; level offsets are
    /// relative to that start.
    pub fn parse(data: &[u8]) -> Result<Self, TextureProblem> {
        if data.len() < HEADER_SIZE {
            return Err(TextureProblem::TooShort);
        }

        let name = name_from_bytes(&data[..NAME_SIZE]);
        let width = read_u32(data, NAME_SIZE);
        let height = read_u32(data, NAME_SIZE + 4);

        // The engine refuses other sizes, and the smallest level of a
        // multiple of 16 is still at least 2x2.
        if width == 0 || height == 0 || !width.is_multiple_of(16) || !height.is_multiple_of(16) {
            return Err(TextureProblem::BadSize { width, height });
        }

        let offsets: [u32; MIP_LEVELS] =
            std::array::from_fn(|level| read_u32(data, NAME_SIZE + 8 + level * 4));

        if offsets[0] == 0 {
            return Ok(MipTexture {
                name,
                width,
                height,
                pixels: None,
            });
        }

        let mut levels: [Vec<u8>; MIP_LEVELS] = Default::default();
        for (level, out) in levels.iter_mut().enumerate() {
            let size = ((width >> level) * (height >> level)) as usize;
            *out = slice(data, offsets[level] as usize, size)
                .ok_or(TextureProblem::LevelOutOfRange(level))?
                .to_vec();
        }

        // The palette follows the last level: a u16 color count, then RGB.
        let last = MIP_LEVELS - 1;
        let palette_at = offsets[last] as usize + levels[last].len();
        let count_bytes = slice(data, palette_at, 2).ok_or(TextureProblem::PaletteOutOfRange)?;
        let count = read_u16(count_bytes, 0);
        if usize::from(count) != PALETTE_COLORS {
            return Err(TextureProblem::BadPaletteSize(count));
        }

        let palette = slice(data, palette_at + 2, PALETTE_COLORS * 3)
            .ok_or(TextureProblem::PaletteOutOfRange)?
            .as_chunks::<3>()
            .0
            .iter()
            .map(|rgb| [rgb[0], rgb[1], rgb[2]])
            .collect();

        Ok(MipTexture {
            name,
            width,
            height,
            pixels: Some(MipPixels { levels, palette }),
        })
    }
}

/// Reads a fixed-size, NUL-padded name.
pub(crate) fn name_from_bytes(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());

    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn slice(data: &[u8], start: usize, len: usize) -> Option<&[u8]> {
    data.get(start..start.checked_add(len)?)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A complete 16x16 texture with every pixel set to `index` and a
    /// palette where color `n` is `[n, n, n]`.
    pub(crate) fn texture_bytes(name: &str, index: u8) -> Vec<u8> {
        let mut out = vec![0; NAME_SIZE];
        out[..name.len()].copy_from_slice(name.as_bytes());
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&16u32.to_le_bytes());

        let sizes = [256, 64, 16, 4];
        let mut offset = HEADER_SIZE as u32;
        for size in sizes {
            out.extend_from_slice(&offset.to_le_bytes());
            offset += size;
        }
        for size in sizes {
            out.extend(std::iter::repeat_n(index, size as usize));
        }

        out.extend_from_slice(&256u16.to_le_bytes());
        for color in 0..=255u8 {
            out.extend_from_slice(&[color; 3]);
        }

        out
    }

    #[test]
    fn reads_embedded_texture() {
        let texture = MipTexture::parse(&texture_bytes("{fence", 7)).unwrap();
        let pixels = texture.pixels.unwrap();

        assert_eq!(texture.name, "{fence");
        assert_eq!((texture.width, texture.height), (16, 16));
        assert_eq!(pixels.levels.each_ref().map(Vec::len), [256, 64, 16, 4]);
        assert!(pixels.levels[3].iter().all(|&index| index == 7));
        assert_eq!(pixels.palette[200], [200; 3]);
    }

    #[test]
    fn external_texture_has_no_pixels() {
        let mut bytes = texture_bytes("wall", 0);
        bytes[NAME_SIZE + 8..HEADER_SIZE].fill(0);

        assert_eq!(MipTexture::parse(&bytes).unwrap().pixels, None);
    }

    #[test]
    fn rejects_unaligned_size() {
        let mut bytes = texture_bytes("wall", 0);
        bytes[NAME_SIZE..NAME_SIZE + 4].copy_from_slice(&20u32.to_le_bytes());

        assert_eq!(
            MipTexture::parse(&bytes),
            Err(TextureProblem::BadSize {
                width: 20,
                height: 16
            })
        );
    }

    #[test]
    fn rejects_truncated_palette() {
        let mut bytes = texture_bytes("wall", 0);
        bytes.truncate(bytes.len() - 1);

        assert_eq!(
            MipTexture::parse(&bytes),
            Err(TextureProblem::PaletteOutOfRange)
        );
    }
}
