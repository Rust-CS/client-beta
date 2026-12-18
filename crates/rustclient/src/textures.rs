use std::path::PathBuf;

use bsp::{Bsp, MIP_LEVELS, MipPixels, MipTexture, Wad};

use crate::game_files::GameFiles;
use crate::hd_textures;

/// The palette index that is see-through in a `{` texture.
const TRANSPARENT_INDEX: u8 = 255;
const MISSING_SIZE: u32 = 16;

/// A texture decoded to RGBA, ready to upload.
pub struct Image {
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// RGBA8 bytes of each mip level.
    pub levels: [Vec<u8>; MIP_LEVELS],
    /// Pixels are either opaque or fully transparent, to be alpha tested.
    pub masked: bool,
    /// A larger copy to upload in place of `levels`. `width` and `height`
    /// stay those of the original, which texture coordinates are counted in.
    pub upscaled: Option<Upscaled>,
}

pub struct Upscaled {
    pub scale: u32,
    /// RGBA8 bytes of each mip level, down to the original's smallest.
    pub levels: Vec<Vec<u8>>,
}

impl Image {
    pub fn is_sky(&self) -> bool {
        self.name.eq_ignore_ascii_case("sky")
    }

    /// A liquid surface, which the engine draws warped: `!name`, or a name
    /// starting with `water` or `laser` in any case.
    pub fn is_water(&self) -> bool {
        let starts_with = |prefix: &str| {
            self.name
                .get(..prefix.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
        };

        self.name.starts_with('!') || starts_with("water") || starts_with("laser")
    }

    /// A conveyor belt surface, scrolled by its entity's speed.
    pub fn is_conveyor(&self) -> bool {
        self.name.starts_with("scroll")
    }
}

/// One image per entry of the BSP texture lump, in the same order. A texture
/// that cannot be found becomes a checkerboard, so the map still loads.
pub fn load(
    map: &Bsp,
    files: &GameFiles,
    texture_gamma: &[u8; 256],
    scale: u32,
) -> Result<Vec<Image>, bsp::BspError> {
    let upscaled = (scale > 1).then(|| hd_textures::directory(scale)).flatten();
    let wad_data = read_wads(map, files);
    let wads: Vec<Wad> = wad_data
        .iter()
        .filter_map(|(path, data)| match Wad::parse(data) {
            Ok(wad) => Some(wad),
            Err(err) => {
                eprintln!("{}: {err}", path.display());
                None
            }
        })
        .collect();

    let images = map
        .textures()?
        .into_iter()
        .enumerate()
        .map(|(index, texture)| {
            let Some(texture) = texture else {
                return missing(format!("#{index}"));
            };

            match find_pixels(&texture, &wads) {
                Some(pixels) => {
                    let mut image = decode(&texture, &pixels, texture_gamma);
                    if let Some(directory) = &upscaled {
                        image.upscaled =
                            load_upscaled(directory, scale, &texture, &pixels, texture_gamma);
                    }
                    image
                }
                None => {
                    eprintln!("texture {} not found", texture.name);
                    missing(texture.name)
                }
            }
        })
        .collect();

    Ok(images)
}

/// Level 0 as the palette has it, before any gamma: what gets upscaled.
fn palette_rgba(texture: &MipTexture, pixels: &MipPixels) -> Vec<u8> {
    let masked = texture.name.contains('{');
    pixels.levels[0]
        .iter()
        .flat_map(|&index| {
            if masked && index == TRANSPARENT_INDEX {
                return [0, 0, 0, 0];
            }
            let [r, g, b] = pixels.palette[usize::from(index)];
            [r, g, b, 255]
        })
        .collect()
}

fn load_upscaled(
    directory: &std::path::Path,
    scale: u32,
    texture: &MipTexture,
    pixels: &MipPixels,
    texture_gamma: &[u8; 256],
) -> Option<Upscaled> {
    let size = [texture.width, texture.height];
    let key = hd_textures::key(&texture.name, size, &palette_rgba(texture, pixels));
    let mut top = hd_textures::load(directory, &key, size, scale)?;
    if !texture.name.contains('{') {
        for texel in top.as_chunks_mut::<4>().0 {
            for channel in &mut texel[..3] {
                *channel = texture_gamma[usize::from(*channel)];
            }
        }
    }

    let mut levels = vec![top];
    let [mut width, mut height] = size.map(|side| (side * scale) as usize);
    for _ in 1..MIP_LEVELS + scale.ilog2() as usize {
        levels.push(halve(levels.last()?, width, height));
        (width, height) = (width / 2, height / 2);
    }
    Some(Upscaled { scale, levels })
}

/// Writes every texture of the map into `directory` for upscaling, and says
/// how many there were.
pub fn export(
    map: &Bsp,
    files: &GameFiles,
    directory: &std::path::Path,
) -> Result<usize, Box<dyn std::error::Error>> {
    let wad_data = read_wads(map, files);
    let wads: Vec<Wad> = wad_data
        .iter()
        .filter_map(|(_, data)| Wad::parse(data).ok())
        .collect();

    std::fs::create_dir_all(directory)?;
    let mut written = 0;
    for texture in map.textures()?.into_iter().flatten() {
        let Some(pixels) = find_pixels(&texture, &wads) else {
            continue;
        };
        // The sky brush texture is never drawn.
        if texture.name.eq_ignore_ascii_case("sky") {
            continue;
        }
        let size = [texture.width, texture.height];
        let rgba = palette_rgba(&texture, &pixels);
        let key = hd_textures::key(&texture.name, size, &rgba);
        hd_textures::write_tga(&directory.join(format!("{key}.tga")), size, &rgba)?;
        written += 1;
    }
    Ok(written)
}

fn find_pixels(texture: &MipTexture, wads: &[Wad]) -> Option<MipPixels> {
    if let Some(pixels) = &texture.pixels {
        return Some(pixels.clone());
    }

    // Earlier WADs in the list win, as in the engine.
    wads.iter()
        .find_map(|wad| wad.texture(&texture.name))
        .and_then(|found| match found {
            Ok(found) => found.pixels,
            Err(err) => {
                eprintln!("{err}");
                None
            }
        })
}

/// Reads the WADs named by the world's `wad` key. Map compilers store the
/// path from the mapper's machine, so only the file name is kept and looked
/// up in the game directories.
fn read_wads(map: &Bsp, files: &GameFiles) -> Vec<(PathBuf, Vec<u8>)> {
    let entities = bsp::parse_entities(&map.entities_text());
    let Some(list) = entities.first().and_then(|world| world.get("wad")) else {
        return Vec::new();
    };

    list.split(';')
        .filter_map(|entry| entry.rsplit(['\\', '/']).next())
        .filter(|name| !name.is_empty())
        .filter_map(|name| {
            let path = files.find(name)?;
            match std::fs::read(&path) {
                Ok(data) => Some((path, data)),
                Err(err) => {
                    eprintln!("{}: {err}", path.display());
                    None
                }
            }
        })
        .collect()
}

/// Masked textures keep their palette as it is; the rest go through the
/// texture gamma table, as the engine loads Half-Life textures. A `{`
/// anywhere in the name makes a texture masked.
fn decode(texture: &MipTexture, pixels: &MipPixels, texture_gamma: &[u8; 256]) -> Image {
    let masked = texture.name.contains('{');

    let mut levels: [Vec<u8>; MIP_LEVELS] = pixels.levels.each_ref().map(|level| {
        level
            .iter()
            .flat_map(|&index| {
                if masked && index == TRANSPARENT_INDEX {
                    return [0, 0, 0, 0];
                }

                let rgb = pixels.palette[usize::from(index)];
                let [r, g, b] = if masked {
                    rgb
                } else {
                    rgb.map(|channel| texture_gamma[usize::from(channel)])
                };
                [r, g, b, 255]
            })
            .collect()
    });

    // The engine builds the smaller levels itself. Some maps carry ones with
    // the holes of a `{` texture filled in black.
    if masked {
        for level in 1..MIP_LEVELS {
            let (width, height) = (texture.width >> (level - 1), texture.height >> (level - 1));
            levels[level] = halve(&levels[level - 1], width as usize, height as usize);
        }
    }

    Image {
        name: texture.name.clone(),
        width: texture.width,
        height: texture.height,
        levels,
        masked,
        upscaled: None,
    }
}

/// An RGBA image at half the size. A texel takes the color of the opaque ones
/// it covers, so holes do not darken the edges, and their share as alpha.
fn halve(pixels: &[u8], width: usize, height: usize) -> Vec<u8> {
    let (half_width, half_height) = (width / 2, height / 2);
    let mut out = Vec::with_capacity(half_width * half_height * 4);
    for y in 0..half_height {
        for x in 0..half_width {
            let mut sum = [0u32; 4];
            let mut opaque = 0;
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let at = ((y * 2 + dy) * width + x * 2 + dx) * 4;
                let texel = &pixels[at..at + 4];
                sum[3] += u32::from(texel[3]);
                if texel[3] != 0 {
                    opaque += 1;
                    for channel in 0..3 {
                        sum[channel] += u32::from(texel[channel]);
                    }
                }
            }
            let colors = opaque.max(1);
            out.extend([
                (sum[0] / colors) as u8,
                (sum[1] / colors) as u8,
                (sum[2] / colors) as u8,
                (sum[3] / 4) as u8,
            ]);
        }
    }
    out
}

/// A magenta and black checkerboard that stands out on any map.
fn missing(name: String) -> Image {
    let levels = std::array::from_fn(|level| {
        let size = MISSING_SIZE >> level;
        let cell = (size / 2).max(1);

        (0..size * size)
            .flat_map(|i| {
                let (x, y) = (i % size, i / size);
                if (x / cell + y / cell).is_multiple_of(2) {
                    [255, 0, 255, 255]
                } else {
                    [0, 0, 0, 255]
                }
            })
            .collect()
    });

    Image {
        name,
        width: MISSING_SIZE,
        height: MISSING_SIZE,
        levels,
        masked: false,
        upscaled: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gamma::GammaTables;

    fn texture(name: &str, index: u8) -> (MipTexture, MipPixels) {
        let levels = std::array::from_fn(|level| vec![index; (256 >> (2 * level)) as usize]);
        let palette = (0..=255u8).map(|c| [c, c, c]).collect();
        let pixels = MipPixels { levels, palette };

        let texture = MipTexture {
            name: name.into(),
            width: 16,
            height: 16,
            pixels: None,
        };

        (texture, pixels)
    }

    #[test]
    fn index_255_is_transparent_only_in_masked_textures() {
        let gamma = GammaTables::stock().texture;
        let (fence, pixels) = texture("{fence", 255);
        assert_eq!(decode(&fence, &pixels, &gamma).levels[0][..4], [0, 0, 0, 0]);

        let (wall, pixels) = texture("wall", 255);
        assert_eq!(
            decode(&wall, &pixels, &gamma).levels[0][..4],
            [255, 255, 255, 255]
        );
    }

    #[test]
    fn smaller_levels_of_a_masked_texture_keep_its_holes() {
        // One opaque white texel among three holes.
        let halved = halve(
            &[255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            2,
            2,
        );

        assert_eq!(halved, [255, 255, 255, 63]);
    }

    #[test]
    fn only_unmasked_textures_get_texture_gamma() {
        let gamma = GammaTables::stock().texture;
        let (wall, mut pixels) = texture("wall", 7);
        pixels.palette[7] = [128, 0, 255];
        assert_eq!(
            decode(&wall, &pixels, &gamma).levels[0][..4],
            [146, 0, 255, 255]
        );

        let (fence, _) = texture("{fence", 7);
        assert_eq!(
            decode(&fence, &pixels, &gamma).levels[0][..4],
            [128, 0, 255, 255]
        );
    }

    #[test]
    fn levels_shrink_by_half() {
        let (wall, pixels) = texture("wall", 1);
        let image = decode(&wall, &pixels, &GammaTables::stock().texture);

        assert_eq!(
            image.levels.each_ref().map(Vec::len),
            [16 * 16 * 4, 8 * 8 * 4, 4 * 4 * 4, 2 * 2 * 4]
        );
    }
}
