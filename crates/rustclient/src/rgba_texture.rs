//! RGBA8 textures with a box-filtered mip chain, as the engine builds
//! them for models and sprites.

/// Uploads `pixels`, `size[0]` by `size[1]` RGBA texels, with every smaller
/// level down to 1x1 when `mipmaps` is set.
pub fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    pixels: Vec<u8>,
    size: [u32; 2],
    mipmaps: bool,
) -> wgpu::TextureView {
    let mut levels = vec![(pixels, size)];
    if mipmaps {
        while levels.last().is_some_and(|(_, [w, h])| *w > 1 || *h > 1) {
            let (pixels, size) = levels.last().unwrap();
            let next = next_level(pixels, *size);
            levels.push(next);
        }
    }

    let gpu = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: levels.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });

    for (level, (pixels, [width, height])) in levels.iter().enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &gpu,
                mip_level: level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(*height),
            },
            wgpu::Extent3d {
                width: *width,
                height: *height,
                depth_or_array_layers: 1,
            },
        );
    }

    gpu.create_view(&Default::default())
}

/// Runs the colors of RGBA texels through the texture gamma table.
pub fn apply_gamma(pixels: &mut [u8], texture_gamma: &[u8; 256]) {
    for texel in pixels.as_chunks_mut::<4>().0 {
        for channel in &mut texel[..3] {
            *channel = texture_gamma[usize::from(*channel)];
        }
    }
}

/// Halves a level with a box filter; odd edges reuse their last texel.
fn next_level(pixels: &[u8], [width, height]: [u32; 2]) -> (Vec<u8>, [u32; 2]) {
    let size = [(width / 2).max(1), (height / 2).max(1)];
    let mut out = Vec::with_capacity((size[0] * size[1] * 4) as usize);

    for y in 0..size[1] {
        for x in 0..size[0] {
            let texel = |dx: u32, dy: u32| {
                let sx = (x * 2 + dx).min(width - 1);
                let sy = (y * 2 + dy).min(height - 1);
                ((sy * width + sx) * 4) as usize
            };
            let corners = [texel(0, 0), texel(1, 0), texel(0, 1), texel(1, 1)];
            for channel in 0..4 {
                let sum: u32 = corners
                    .iter()
                    .map(|&at| u32::from(pixels[at + channel]))
                    .sum();
                out.push(((sum + 2) / 4) as u8);
            }
        }
    }

    (out, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halving_averages_blocks() {
        let pixels = [0, 0, 0, 0, 4, 4, 4, 4, 8, 8, 8, 8, 12, 12, 12, 12];

        let (out, size) = next_level(&pixels, [2, 2]);

        assert_eq!(size, [1, 1]);
        assert_eq!(out, [6, 6, 6, 6]);
    }
}
