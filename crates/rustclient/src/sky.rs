use bsp::Bsp;

use crate::game_files::GameFiles;
use crate::hd_textures;
use crate::tga::Tga;

/// The sky used when the world names none, the stock `sv_skyname`.
const DEFAULT_SKY: &str = "desert";

/// File suffixes in layer order, facing +X, -X, +Y, -Y, +Z and -Z. The
/// shader picks the layer by the same order.
const SUFFIXES: [&str; 6] = ["rt", "lf", "bk", "ft", "up", "dn"];

/// Six square sky images of one size, RGBA8, in `SUFFIXES` order.
pub struct SkyBox {
    pub name: String,
    pub size: u32,
    pub layers: [Vec<u8>; 6],
}

impl SkyBox {
    /// Loads `gfx/env/<skyname><suffix>.tga`. `None`, after a message, when
    /// a side is missing or broken: the map is still worth showing.
    pub fn load(map: &Bsp, files: &GameFiles) -> Option<Self> {
        let entities = bsp::parse_entities(&map.entities_text());
        let name = entities
            .first()
            .and_then(|world| world.get("skyname"))
            .filter(|name| !name.is_empty())
            .unwrap_or(DEFAULT_SKY)
            .to_owned();

        let mut sides = Vec::with_capacity(SUFFIXES.len());
        for suffix in SUFFIXES {
            let relative = format!("gfx/env/{name}{suffix}.tga");
            let Some(path) = files.find(&relative) else {
                eprintln!("sky: {relative} not found");
                return None;
            };

            let parsed = std::fs::read(&path)
                .map_err(|err| err.to_string())
                .and_then(|data| Tga::parse_as_engine(&data).map_err(|err| err.to_string()));
            match parsed {
                Ok(image) => sides.push(image),
                Err(err) => {
                    eprintln!("{}: {err}", path.display());
                    return None;
                }
            }
        }

        // Upscaled only if every side is, so that they still match.
        let larger: Option<Vec<Tga>> = sides
            .iter()
            .map(|side| {
                let (rgba, [width, height]) =
                    hd_textures::upscaled("sky", [side.width, side.height], &side.rgba)?;
                Some(Tga {
                    width,
                    height,
                    rgba,
                })
            })
            .collect();
        let sides = larger.unwrap_or(sides);

        // Layers of one texture share a size; the first side sets it.
        let size = sides[0].width;
        let layers = std::array::from_fn(|index| resize_nearest(&sides[index], size));

        Some(SkyBox { name, size, layers })
    }
}

fn resize_nearest(image: &Tga, size: u32) -> Vec<u8> {
    if image.width == size && image.height == size {
        return image.rgba.clone();
    }

    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let source_x = x * image.width / size;
            let source_y = y * image.height / size;
            let at = ((source_y * image.width + source_x) * 4) as usize;
            out.extend_from_slice(&image.rgba[at..at + 4]);
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_resize_repeats_source_pixels() {
        let image = Tga {
            width: 1,
            height: 2,
            rgba: vec![1, 1, 1, 1, 2, 2, 2, 2],
        };

        let resized = resize_nearest(&image, 2);

        assert_eq!(resized, [1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2]);
    }
}
