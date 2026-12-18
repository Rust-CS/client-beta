//! Upscaled copies of the game's textures, made on the player's machine by
//! `tools/textures/upscale.py` and kept in their cache.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::tga::Tga;

/// The name an upscaled texture is filed under: its own name and texels, so
/// that two maps' different `wall` do not meet.
pub fn key(name: &str, [width, height]: [u32; 2], rgba: &[u8]) -> String {
    // FNV-1a.
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for bytes in [
        name.to_ascii_lowercase().as_bytes(),
        &width.to_le_bytes(),
        &height.to_le_bytes(),
        rgba,
    ] {
        for &byte in bytes {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
        }
    }
    format!("{hash:016x}")
}

/// `gl_hd_textures` as the loaded map read it, for what is uploaded after.
static SCALE: AtomicU32 = AtomicU32::new(1);

pub fn set_scale(scale: u32) {
    SCALE.store(scale, Ordering::Relaxed);
}

/// The upscaled copy of a model, sprite or sky texture and its size, if the
/// setting asks for one and it has been made. `rgba` is as the file has
/// it, before any gamma.
pub fn upscaled(name: &str, size: [u32; 2], rgba: &[u8]) -> Option<(Vec<u8>, [u32; 2])> {
    let scale = SCALE.load(Ordering::Relaxed);
    if scale <= 1 {
        return None;
    }
    let pixels = load(&directory(scale)?, &key(name, size, rgba), size, scale)?;
    Some((pixels, size.map(|side| side * scale)))
}

/// Writes a texture that does not tile for upscaling: `.c` tells the script
/// to continue its edges instead of wrapping them round.
pub fn export(directory: &Path, name: &str, size: [u32; 2], rgba: &[u8]) -> std::io::Result<()> {
    let file = format!("{}.c.tga", key(name, size, rgba));
    write_tga(&directory.join(file), size, rgba)
}

/// Where the textures upscaled `scale` times are.
pub fn directory(scale: u32) -> Option<PathBuf> {
    let variable = |name: &str| std::env::var_os(name).map(PathBuf::from);
    #[cfg(windows)]
    let cache = variable("LOCALAPPDATA");
    #[cfg(not(windows))]
    let cache = variable("XDG_CACHE_HOME")
        .filter(|path| path.is_absolute())
        .or_else(|| Some(variable("HOME")?.join(".cache")));
    Some(cache?.join(format!("rustclient/textures/x{scale}")))
}

/// The upscaled texels of `key`, if they are there and `scale` times `size`.
pub fn load(directory: &Path, key: &str, [width, height]: [u32; 2], scale: u32) -> Option<Vec<u8>> {
    let data = std::fs::read(directory.join(format!("{key}.tga"))).ok()?;
    let image = Tga::parse(&data).ok()?;
    (image.width == width * scale && image.height == height * scale).then_some(image.rgba)
}

/// Writes RGBA texels, rows from the top, as a 32-bit TGA.
pub fn write_tga(path: &Path, [width, height]: [u32; 2], rgba: &[u8]) -> std::io::Result<()> {
    let side = |value: u32| u16::try_from(value).map_err(std::io::Error::other);
    let mut data = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    data.extend(side(width)?.to_le_bytes());
    data.extend(side(height)?.to_le_bytes());
    data.extend([32, 0x28]);
    data.extend(
        rgba.as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&[r, g, b, a]| [b, g, r, a]),
    );
    std::fs::write(path, data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_written_texture_is_read_back_only_at_its_scale() {
        let directory = std::env::temp_dir().join(format!("rustclient-hd-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let rgba: Vec<u8> = (0..4 * 4 * 4).map(|i| i as u8).collect();
        let name = key("{Grate", [2, 2], &rgba);
        assert_eq!(name, key("{grate", [2, 2], &rgba));
        assert_ne!(name, key("{grate", [4, 1], &rgba));
        write_tga(&directory.join(format!("{name}.tga")), [4, 4], &rgba).unwrap();
        assert_eq!(load(&directory, &name, [2, 2], 2), Some(rgba));
        assert_eq!(load(&directory, &name, [2, 2], 4), None);
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
