use std::fmt;

const HEADER_SIZE: usize = 18;
const UNCOMPRESSED_TRUE_COLOR: u8 = 2;
const RLE_TRUE_COLOR: u8 = 10;
/// Descriptor bit set when rows run from the top down.
const TOP_TO_BOTTOM: u8 = 0x20;

/// A decoded image, RGBA8, rows from the top down.
#[derive(Debug, PartialEq, Eq)]
pub struct Tga {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum TgaError {
    TooShort,
    Unsupported { image_type: u8, bits: u8 },
    Truncated,
}

impl fmt::Display for TgaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TgaError::TooShort => write!(f, "shorter than a TGA header"),
            TgaError::Unsupported { image_type, bits } => {
                write!(
                    f,
                    "TGA type {image_type} with {bits} bits per pixel is not supported"
                )
            }
            TgaError::Truncated => write!(f, "pixel data ends early"),
        }
    }
}

impl std::error::Error for TgaError {}

impl Tga {
    /// Reads an image the way the engine reads a sky side: rows from the
    /// bottom up, whatever the header says. Some maps ship skies marked as
    /// top-down, drawn upright only because the mark is ignored.
    pub fn parse_as_engine(data: &[u8]) -> Result<Self, TgaError> {
        let mut image = Self::parse(data)?;
        if data[17] & TOP_TO_BOTTOM != 0 {
            let row = image.width as usize * 4;
            image.rgba = image
                .rgba
                .chunks_exact(row)
                .rev()
                .flatten()
                .copied()
                .collect();
        }
        Ok(image)
    }

    /// Reads 24- and 32-bit true color images, plain or run-length encoded:
    /// the kinds GoldSrc sky boxes come in.
    pub fn parse(data: &[u8]) -> Result<Self, TgaError> {
        if data.len() < HEADER_SIZE {
            return Err(TgaError::TooShort);
        }

        let id_length = usize::from(data[0]);
        let has_color_map = data[1] != 0;
        let image_type = data[2];
        let width = u32::from(u16::from_le_bytes([data[12], data[13]]));
        let height = u32::from(u16::from_le_bytes([data[14], data[15]]));
        let bits = data[16];
        let descriptor = data[17];

        let bytes_per_pixel = match bits {
            24 => 3,
            32 => 4,
            _ => 0,
        };
        let known_type = image_type == UNCOMPRESSED_TRUE_COLOR || image_type == RLE_TRUE_COLOR;
        if bytes_per_pixel == 0 || !known_type || has_color_map {
            return Err(TgaError::Unsupported { image_type, bits });
        }

        let pixels = data
            .get(HEADER_SIZE + id_length..)
            .ok_or(TgaError::Truncated)?;
        let pixel_count = width as usize * height as usize;
        let file_order = if image_type == RLE_TRUE_COLOR {
            decode_rle(pixels, pixel_count, bytes_per_pixel)?
        } else {
            pixels
                .get(..pixel_count * bytes_per_pixel)
                .ok_or(TgaError::Truncated)?
                .to_vec()
        };

        let mut rgba = Vec::with_capacity(pixel_count * 4);
        let row_bytes = width as usize * bytes_per_pixel;
        for row in 0..height as usize {
            let source_row = if descriptor & TOP_TO_BOTTOM != 0 {
                row
            } else {
                height as usize - 1 - row
            };

            let start = source_row * row_bytes;
            for bgra in file_order[start..start + row_bytes].chunks_exact(bytes_per_pixel) {
                let alpha = if bytes_per_pixel == 4 { bgra[3] } else { 255 };
                rgba.extend_from_slice(&[bgra[2], bgra[1], bgra[0], alpha]);
            }
        }

        Ok(Tga {
            width,
            height,
            rgba,
        })
    }
}

/// Expands RLE packets: a header byte whose high bit marks a run of one
/// repeated pixel, and whose low 7 bits hold the count minus one.
fn decode_rle(
    data: &[u8],
    pixel_count: usize,
    bytes_per_pixel: usize,
) -> Result<Vec<u8>, TgaError> {
    let mut out = Vec::with_capacity(pixel_count * bytes_per_pixel);
    let mut at = 0;

    while out.len() < pixel_count * bytes_per_pixel {
        let header = *data.get(at).ok_or(TgaError::Truncated)?;
        at += 1;
        let count = usize::from(header & 0x7f) + 1;

        if header & 0x80 != 0 {
            let pixel = data
                .get(at..at + bytes_per_pixel)
                .ok_or(TgaError::Truncated)?;
            at += bytes_per_pixel;
            for _ in 0..count {
                out.extend_from_slice(pixel);
            }
        } else {
            let raw = data
                .get(at..at + count * bytes_per_pixel)
                .ok_or(TgaError::Truncated)?;
            at += raw.len();
            out.extend_from_slice(raw);
        }
    }

    // A run may cross the end of the image; the excess is not part of it.
    out.truncate(pixel_count * bytes_per_pixel);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(image_type: u8, width: u16, height: u16, bits: u8, descriptor: u8) -> Vec<u8> {
        let mut out = vec![0; HEADER_SIZE];
        out[2] = image_type;
        out[12..14].copy_from_slice(&width.to_le_bytes());
        out[14..16].copy_from_slice(&height.to_le_bytes());
        out[16] = bits;
        out[17] = descriptor;
        out
    }

    #[test]
    fn flips_bottom_up_rows_and_swaps_blue_red() {
        let mut data = header(UNCOMPRESSED_TRUE_COLOR, 1, 2, 24, 0);
        // Bottom row first, stored as BGR.
        data.extend_from_slice(&[1, 2, 3, 4, 5, 6]);

        let image = Tga::parse(&data).unwrap();

        assert_eq!(image.rgba, [6, 5, 4, 255, 3, 2, 1, 255]);
    }

    #[test]
    fn keeps_top_down_rows_and_alpha() {
        let mut data = header(UNCOMPRESSED_TRUE_COLOR, 1, 2, 32, TOP_TO_BOTTOM);
        data.extend_from_slice(&[1, 2, 3, 10, 4, 5, 6, 20]);

        let image = Tga::parse(&data).unwrap();

        assert_eq!(image.rgba, [3, 2, 1, 10, 6, 5, 4, 20]);
    }

    #[test]
    fn a_sky_side_is_read_bottom_up_whatever_it_says() {
        let pixels = [1, 2, 3, 4, 5, 6];
        let mut plain = header(UNCOMPRESSED_TRUE_COLOR, 1, 2, 24, 0);
        let mut marked = header(UNCOMPRESSED_TRUE_COLOR, 1, 2, 24, TOP_TO_BOTTOM);
        plain.extend_from_slice(&pixels);
        marked.extend_from_slice(&pixels);

        assert_eq!(Tga::parse_as_engine(&marked), Tga::parse_as_engine(&plain));
    }

    #[test]
    fn expands_runs_and_raw_packets() {
        let mut data = header(RLE_TRUE_COLOR, 3, 1, 24, TOP_TO_BOTTOM);
        // A run of two blue pixels, then one raw red pixel.
        data.extend_from_slice(&[0x81, 255, 0, 0, 0x00, 0, 0, 255]);

        let image = Tga::parse(&data).unwrap();

        assert_eq!(image.rgba, [0, 0, 255, 255, 0, 0, 255, 255, 255, 0, 0, 255]);
    }

    #[test]
    fn rejects_truncated_and_paletted_images() {
        let mut short = header(UNCOMPRESSED_TRUE_COLOR, 2, 2, 24, 0);
        short.extend_from_slice(&[0; 5]);
        assert_eq!(Tga::parse(&short), Err(TgaError::Truncated));

        let paletted = header(1, 2, 2, 8, 0);
        assert_eq!(
            Tga::parse(&paletted),
            Err(TgaError::Unsupported {
                image_type: 1,
                bits: 8
            })
        );
    }
}
