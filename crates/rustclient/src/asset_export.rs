//! `--export-textures` for what is not a map: a model, a sprite, a sky
//! side or a WAD of decals.

use std::error::Error;
use std::path::Path;

use crate::tga::Tga;
use crate::{decals, hd_textures, sprite_renderer, studio_renderer};

/// Writes the textures of `path` into `directory` and says how many.
pub fn export(path: &Path, directory: &Path) -> Result<usize, Box<dyn Error>> {
    std::fs::create_dir_all(directory)?;
    let extension = path
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase());
    match extension.as_deref() {
        Some("mdl") => model(path, directory),
        Some("spr") => sprite(&sprite::parse(&std::fs::read(path)?)?, directory),
        Some("wad") => {
            let data = std::fs::read(path)?;
            let wad = bsp::Wad::parse(&data)?;
            let mut written = 0;
            for name in wad.texture_names() {
                if let Some(Ok(texture)) = wad.texture(name)
                    && let Some(decal) = decals::decal_sprite(texture)
                {
                    written += sprite(&decal, directory)?;
                }
            }
            Ok(written)
        }
        Some("tga") => {
            let side = Tga::parse_as_engine(&std::fs::read(path)?)?;
            let size = [side.width, side.height];
            hd_textures::export(directory, "sky", size, &side.rgba)?;
            Ok(1)
        }
        _ => Err("cannot export textures from this kind of file".into()),
    }
}

fn sprite(model: &sprite::Sprite, directory: &Path) -> Result<usize, Box<dyn Error>> {
    for (index, image) in model.images.iter().enumerate() {
        let size = [image.width, image.height];
        let pixels = sprite_renderer::file_pixels(model, index);
        hd_textures::export(directory, "sprite", size, &pixels)?;
    }
    Ok(model.images.len())
}

fn model(path: &Path, directory: &Path) -> Result<usize, Box<dyn Error>> {
    let data = std::fs::read(path)?;
    let companions = studio::companions(&data)?;
    let stem = path.with_extension("").to_string_lossy().into_owned();
    let sibling = |names: [String; 2]| {
        names
            .iter()
            .find_map(|name| std::fs::read(name).ok())
            .ok_or_else(|| format!("{} not found", names[0]))
    };
    let textures = if companions.texture_file {
        Some(sibling([format!("{stem}t.mdl"), format!("{stem}T.mdl")])?)
    } else {
        None
    };
    let groups = (1..=companions.sequence_groups)
        .map(|group| {
            let name = format!("{stem}{group:02}.mdl");
            sibling([name.clone(), name])
        })
        .collect::<Result<Vec<_>, _>>()?;
    let groups: Vec<&[u8]> = groups.iter().map(Vec::as_slice).collect();
    let model = studio::parse(&data, textures.as_deref(), &groups)?;
    for texture in &model.textures {
        let size = [texture.width.max(1), texture.height.max(1)];
        let pixels = studio_renderer::file_pixels(texture);
        hd_textures::export(directory, &texture.name, size, &pixels)?;
    }
    Ok(model.textures.len())
}
