use std::path::PathBuf;

use bsp::{Bsp, MIP_LEVELS, MipPixels, MipTexture, Wad};

use crate::game_files::GameFiles;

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
) -> Result<Vec<Image>, bsp::BspError> {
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
                Some(pixels) => decode(&texture, &pixels, texture_gamma),
                None => {
                    eprintln!("texture {} not found", texture.name);
                    missing(texture.name)
                }
            }
        })
        .collect();

    Ok(images)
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

    let levels = pixels.levels.each_ref().map(|level| {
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

    Image {
        name: texture.name.clone(),
        width: texture.width,
        height: texture.height,
        levels,
        masked,
    }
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
