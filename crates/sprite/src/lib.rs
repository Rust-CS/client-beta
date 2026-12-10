//! Half-Life sprites (`.spr`, version 2): a palette and a list of frames,
//! some of which are groups that cycle on their own clock.

use std::fmt;

/// `IDSP`.
pub const SPRITE_ID: [u8; 4] = *b"IDSP";
pub const SPRITE_VERSION: i32 = 2;
const HEADER_SIZE: usize = 40;
const PALETTE_COLORS: usize = 256;
/// A group interval the file gives as 0 or less; the engine replaces it
/// with this rather than divide by it.
const BAD_INTERVAL: f32 = 1.0;

/// How a sprite turns to face the viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    /// Upright, parallel to the view plane.
    ParallelUpright,
    /// Upright, turned towards the eye.
    FacingUpright,
    /// Parallel to the view plane.
    Parallel,
    /// Fixed by the entity's angles.
    Oriented,
    /// Parallel to the view plane, rolled by the entity's roll.
    ParallelOriented,
}

/// How the palette turns into colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextureFormat {
    Normal,
    Additive,
    /// Every pixel has the color of index 255 and its index as alpha.
    IndexAlpha,
    /// Index 255 is transparent.
    AlphaTest,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    /// The top left corner relative to the sprite origin, x right and y up.
    pub origin: [i32; 2],
    pub width: u32,
    pub height: u32,
    /// Palette indices, row by row from the top.
    pub pixels: Vec<u8>,
}

impl Image {
    pub fn up(&self) -> f32 {
        self.origin[1] as f32
    }

    pub fn down(&self) -> f32 {
        (self.origin[1] - self.height as i32) as f32
    }

    pub fn left(&self) -> f32 {
        self.origin[0] as f32
    }

    pub fn right(&self) -> f32 {
        (self.origin[0] + self.width as i32) as f32
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Frame {
    /// Index into `Sprite::images`.
    Single(usize),
    /// Images from `first` that cycle: image `i` shows until the clock,
    /// wrapped to the last interval, reaches `intervals[i]`.
    Group { first: usize, intervals: Vec<f32> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sprite {
    pub orientation: Orientation,
    pub format: TextureFormat,
    /// Width and height of the bounds the sprite fits in.
    pub bounds: [i32; 2],
    pub palette: [[u8; 3]; PALETTE_COLORS],
    pub frames: Vec<Frame>,
    pub images: Vec<Image>,
}

impl Sprite {
    /// The image frame `frame` shows at `time` seconds on the client
    /// clock; frames past either end clamp to it.
    pub fn image(&self, frame: i32, time: f32) -> usize {
        let last = self.frames.len() - 1;
        let index = usize::try_from(frame).unwrap_or(0).min(last);

        match &self.frames[index] {
            Frame::Single(image) => *image,
            Frame::Group { first, intervals } => {
                let full = intervals[intervals.len() - 1];
                let target = time - (time / full).floor() * full;
                let offset = intervals
                    .iter()
                    .position(|&interval| interval > target)
                    .unwrap_or(intervals.len() - 1);
                first + offset
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpriteError {
    BadId,
    BadVersion(i32),
    /// A record runs past the end of the file.
    Truncated(&'static str),
    /// A count or enum value that cannot be right.
    Bad(&'static str),
}

impl fmt::Display for SpriteError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            SpriteError::BadId => write!(f, "not a sprite"),
            SpriteError::BadVersion(version) => write!(f, "sprite version {version}, not 2"),
            SpriteError::Truncated(what) => write!(f, "{what} runs past the end of the file"),
            SpriteError::Bad(what) => write!(f, "bad {what}"),
        }
    }
}

impl std::error::Error for SpriteError {}

struct Cursor<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, len: usize, what: &'static str) -> Result<&'a [u8], SpriteError> {
        let end = self
            .at
            .checked_add(len)
            .filter(|&end| end <= self.data.len())
            .ok_or(SpriteError::Truncated(what))?;
        let bytes = &self.data[self.at..end];
        self.at = end;
        Ok(bytes)
    }

    fn i32(&mut self, what: &'static str) -> Result<i32, SpriteError> {
        Ok(i32::from_le_bytes(self.take(4, what)?.try_into().unwrap()))
    }

    fn f32(&mut self, what: &'static str) -> Result<f32, SpriteError> {
        Ok(f32::from_le_bytes(self.take(4, what)?.try_into().unwrap()))
    }

    fn u16(&mut self, what: &'static str) -> Result<u16, SpriteError> {
        Ok(u16::from_le_bytes(self.take(2, what)?.try_into().unwrap()))
    }

    fn count(&mut self, what: &'static str) -> Result<usize, SpriteError> {
        usize::try_from(self.i32(what)?).map_err(|_| SpriteError::Bad(what))
    }
}

pub fn parse(data: &[u8]) -> Result<Sprite, SpriteError> {
    if data.len() < HEADER_SIZE || data[..4] != SPRITE_ID {
        return Err(SpriteError::BadId);
    }

    let mut cursor = Cursor { data, at: 4 };
    let version = cursor.i32("header")?;
    if version != SPRITE_VERSION {
        return Err(SpriteError::BadVersion(version));
    }
    let orientation = match cursor.i32("header")? {
        0 => Orientation::ParallelUpright,
        1 => Orientation::FacingUpright,
        2 => Orientation::Parallel,
        3 => Orientation::Oriented,
        4 => Orientation::ParallelOriented,
        _ => return Err(SpriteError::Bad("orientation")),
    };
    let format = match cursor.i32("header")? {
        0 => TextureFormat::Normal,
        1 => TextureFormat::Additive,
        2 => TextureFormat::IndexAlpha,
        3 => TextureFormat::AlphaTest,
        _ => return Err(SpriteError::Bad("texture format")),
    };
    let _bounding_radius = cursor.f32("header")?;
    let bounds = [cursor.i32("header")?, cursor.i32("header")?];
    let frame_count = cursor.count("frame count")?;
    // Beam length and sync type; the engine draws without either.
    cursor.take(8, "header")?;

    if frame_count == 0 {
        return Err(SpriteError::Bad("frame count"));
    }

    let colors = usize::from(cursor.u16("palette")?);
    if colors > PALETTE_COLORS {
        return Err(SpriteError::Bad("palette size"));
    }
    let mut palette = [[0; 3]; PALETTE_COLORS];
    let (colors, _) = cursor.take(colors * 3, "palette")?.as_chunks::<3>();
    palette[..colors.len()].copy_from_slice(colors);

    // Every frame takes at least its 4-byte type, which bounds the count
    // before anything is sized by it.
    if frame_count > (data.len() - cursor.at) / 4 {
        return Err(SpriteError::Truncated("frames"));
    }
    let mut frames = Vec::with_capacity(frame_count);
    let mut images = Vec::new();
    for _ in 0..frame_count {
        let frame = match cursor.i32("frame type")? {
            0 => {
                images.push(read_image(&mut cursor)?);
                Frame::Single(images.len() - 1)
            }
            1 => {
                let count = cursor.count("group size")?;
                if count == 0 {
                    return Err(SpriteError::Bad("group size"));
                }
                let bytes = count.checked_mul(4).ok_or(SpriteError::Bad("group size"))?;
                let intervals = cursor
                    .take(bytes, "group intervals")?
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|&bytes| {
                        let interval = f32::from_le_bytes(bytes);
                        if interval > 0.0 {
                            interval
                        } else {
                            BAD_INTERVAL
                        }
                    })
                    .collect();

                let first = images.len();
                for _ in 0..count {
                    images.push(read_image(&mut cursor)?);
                }
                Frame::Group { first, intervals }
            }
            _ => return Err(SpriteError::Bad("frame type")),
        };
        frames.push(frame);
    }

    Ok(Sprite {
        orientation,
        format,
        bounds,
        palette,
        frames,
        images,
    })
}

fn read_image(cursor: &mut Cursor) -> Result<Image, SpriteError> {
    let origin = [cursor.i32("frame")?, cursor.i32("frame")?];
    let width = u32::try_from(cursor.i32("frame")?).map_err(|_| SpriteError::Bad("frame size"))?;
    let height = u32::try_from(cursor.i32("frame")?).map_err(|_| SpriteError::Bad("frame size"))?;
    if width == 0 || height == 0 {
        return Err(SpriteError::Bad("frame size"));
    }
    let len = usize::try_from(u64::from(width) * u64::from(height))
        .map_err(|_| SpriteError::Bad("frame size"))?;
    let pixels = cursor.take(len, "frame pixels")?.to_vec();

    Ok(Image {
        origin,
        width,
        height,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(frames: i32) -> Vec<u8> {
        let mut data = SPRITE_ID.to_vec();
        for value in [2, 2, 3, 0, 8, 4, frames, 0, 0] {
            data.extend_from_slice(&i32::to_le_bytes(value));
        }
        data.extend_from_slice(&2u16.to_le_bytes());
        data.extend_from_slice(&[10, 20, 30, 40, 50, 60]);
        data
    }

    fn image(data: &mut Vec<u8>, origin: [i32; 2], size: [i32; 2], fill: u8) {
        for value in [origin[0], origin[1], size[0], size[1]] {
            data.extend_from_slice(&value.to_le_bytes());
        }
        data.extend(std::iter::repeat_n(fill, (size[0] * size[1]) as usize));
    }

    #[test]
    fn reads_single_frames_and_groups() {
        let mut data = header(2);
        data.extend_from_slice(&0i32.to_le_bytes());
        image(&mut data, [-4, 2], [8, 4], 1);
        data.extend_from_slice(&1i32.to_le_bytes());
        data.extend_from_slice(&2i32.to_le_bytes());
        data.extend_from_slice(&0.1f32.to_le_bytes());
        data.extend_from_slice(&0.3f32.to_le_bytes());
        image(&mut data, [0, 0], [1, 1], 2);
        image(&mut data, [0, 0], [1, 1], 3);

        let sprite = parse(&data).unwrap();

        assert_eq!(sprite.orientation, Orientation::Parallel);
        assert_eq!(sprite.format, TextureFormat::AlphaTest);
        assert_eq!(sprite.palette[1], [40, 50, 60]);
        assert_eq!(sprite.palette[2], [0, 0, 0]);
        assert_eq!(sprite.images.len(), 3);
        let first = &sprite.images[0];
        assert_eq!(
            [first.left(), first.right(), first.up(), first.down()],
            [-4.0, 4.0, 2.0, -2.0]
        );

        assert_eq!(sprite.image(0, 5.0), 0);
        assert_eq!(sprite.image(-3, 5.0), 0);
        assert_eq!(sprite.image(1, 0.05), 1);
        assert_eq!(sprite.image(1, 0.2), 2);
        assert_eq!(sprite.image(1, 0.35), 1);
        assert_eq!(sprite.image(9, 0.2), 2);
    }

    #[test]
    fn rejects_truncated_files() {
        let mut data = header(1);
        data.extend_from_slice(&0i32.to_le_bytes());
        image(&mut data, [0, 0], [4, 4], 0);
        data.truncate(data.len() - 1);

        assert_eq!(parse(&data), Err(SpriteError::Truncated("frame pixels")));
        assert_eq!(parse(&data[..20]), Err(SpriteError::BadId));
    }
}
