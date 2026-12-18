//! Pack the local spray logo into `tempdecal.wad` and announce it with
//! `clc_resourcelist`, the way GoldSrc / Xash do before a file upload.

use crate::game_files::GameFiles;

const SPRAY_MAX_SURFACE: usize = 24_456;
const MIP_HEADER: usize = 40;
const WAD_HEADER: usize = 12;
const WAD_ENTRY: usize = 32;
const TYP_PALETTE: u8 = 64;
const RES_CUSTOM: u8 = 1 << 2;
const T_DECAL: u8 = 3;
const CLC_RESOURCELIST: u8 = 5;

/// Packed spray bytes and the MD5 used for `!MD5…` uploads.
pub struct SprayPackage {
    pub wad: Vec<u8>,
    pub md5: [u8; 16],
}

impl SprayPackage {
    /// Transfer name the server expects (`SV_ProcessFile`).
    pub fn upload_name(&self) -> String {
        let mut name = String::from("!MD5");
        for byte in self.md5 {
            name.push_str(&format!("{byte:02X}"));
        }
        name
    }
}

/// Pack `cl_logofile` / `cl_logocolor` into a WAD3 customization buffer.
pub fn package(files: &GameFiles, logo: &str, color: &str) -> Option<SprayPackage> {
    let wad = pack_logo(files, logo, color)?;
    let digest = md5::compute(&wad);
    Some(SprayPackage { wad, md5: digest.0 })
}

/// Builds a `clc_resourcelist` for the current `cl_logofile` / `cl_logocolor`.
/// An empty list (`[5, 0, 0]`) when no logo packs.
pub fn resource_list(files: &GameFiles, logo: &str, color: &str) -> Vec<u8> {
    let Some(package) = package(files, logo, color) else {
        return vec![CLC_RESOURCELIST, 0, 0];
    };
    let mut message = vec![CLC_RESOURCELIST];
    message.extend_from_slice(&1u16.to_le_bytes());
    message.extend_from_slice(b"tempdecal.wad\0");
    message.push(T_DECAL);
    message.extend_from_slice(&0u16.to_le_bytes());
    message.extend_from_slice(&(package.wad.len() as u32).to_le_bytes());
    message.push(RES_CUSTOM);
    message.extend_from_slice(&package.md5);
    message
}

fn pack_logo(files: &GameFiles, name: &str, color: &str) -> Option<Vec<u8>> {
    let path = files
        .spray_logos()
        .into_iter()
        .find(|(logo, _)| logo.eq_ignore_ascii_case(name))
        .or_else(|| {
            files
                .spray_logos()
                .into_iter()
                .find(|(logo, _)| logo.eq_ignore_ascii_case("lambda"))
        })?
        .1;
    let bytes = std::fs::read(path).ok()?;
    let (src_w, src_h, indices, mut palette) = parse_bmp8(&bytes)?;
    let mut width = src_w;
    let mut height = src_h;
    adjust_size(&mut width, &mut height);
    let pixels = resize_nearest(&indices, src_w, src_h, width, height);
    let tint = spray_tint(color);
    // Indexed BMPs use a TYP_PALETTE gradient to the tint, matching Xash.
    for (i, slot) in palette.iter_mut().enumerate() {
        let t = i as f32 / 255.0;
        *slot = [
            (tint[0] as f32 * t) as u8,
            (tint[1] as f32 * t) as u8,
            (tint[2] as f32 * t) as u8,
        ];
    }
    Some(write_wad(width, height, &pixels, &palette))
}

fn spray_tint(color: &str) -> [u8; 3] {
    match color {
        "Yellow" => [255, 230, 62],
        "Red" => [245, 55, 45],
        "Green" => [60, 220, 78],
        "Blue" => [80, 140, 255],
        "White" => [255; 3],
        _ => [255, 130, 37],
    }
}

fn parse_bmp8(bytes: &[u8]) -> Option<(usize, usize, Vec<u8>, [[u8; 3]; 256])> {
    let word = |i| Some(u16::from_le_bytes(bytes.get(i..i + 2)?.try_into().ok()?));
    let dword = |i| Some(u32::from_le_bytes(bytes.get(i..i + 4)?.try_into().ok()?));
    let pixel = dword(10)? as usize;
    let header = usize::try_from(dword(14)?).ok()?;
    let (width, height) = (dword(18)? as usize, dword(22)? as i32);
    let rows = height.unsigned_abs() as usize;
    if !bytes.starts_with(b"BM")
        || !(40..=124).contains(&header)
        || word(26)? != 1
        || word(28)? != 8
        || dword(30)? != 0
        || !(1..=256).contains(&width)
        || !(1..=256).contains(&rows)
    {
        return None;
    }
    let stride = (width + 3) & !3;
    let indices = bytes.get(pixel..)?.get(..rows * stride)?;
    let palette_bytes = bytes.get(14 + header..pixel)?;
    let mut palette = [[0_u8; 3]; 256];
    for (i, slot) in palette.iter_mut().enumerate() {
        let base = i * 4;
        let bgr = palette_bytes.get(base..base + 3)?;
        *slot = [bgr[2], bgr[1], bgr[0]];
    }
    let mut pixels = Vec::with_capacity(width * rows);
    for row in 0..rows {
        let y = if height > 0 { rows - row - 1 } else { row };
        pixels.extend_from_slice(&indices[y * stride..y * stride + width]);
    }
    Some((width, rows, pixels, palette))
}

fn adjust_size(width: &mut usize, height: &mut usize) {
    let aspect = *width as f32 / *height as f32;
    let mut h = (*height / 16) * 16;
    while h >= 16 {
        let w = ((h as f32 * aspect) as usize / 16) * 16;
        if w >= 16 && w <= *width && w * h < SPRAY_MAX_SURFACE {
            *width = w;
            *height = h;
            return;
        }
        h -= 16;
    }
    *width = 16;
    *height = 16;
}

fn resize_nearest(src: &[u8], src_w: usize, src_h: usize, dst_w: usize, dst_h: usize) -> Vec<u8> {
    if src_w == dst_w && src_h == dst_h {
        return src[..src_w * src_h].to_vec();
    }
    let mut out = vec![0; dst_w * dst_h];
    for y in 0..dst_h {
        let sy = y * src_h / dst_h;
        for x in 0..dst_w {
            let sx = x * src_w / dst_w;
            out[y * dst_w + x] = src[sy * src_w + sx];
        }
    }
    out
}

pub(crate) fn write_wad(
    width: usize,
    height: usize,
    level0: &[u8],
    palette: &[[u8; 3]; 256],
) -> Vec<u8> {
    let m0 = width * height;
    let m1 = m0 / 4;
    let m2 = m0 / 16;
    let m3 = m0 / 64;
    let (mip1, mip2, mip3) = generate_mips(level0, width, height);
    let mip_size = MIP_HEADER + m0 + m1 + m2 + m3 + 2 + 256 * 3;

    let mut data = Vec::with_capacity(WAD_HEADER + mip_size + 4 + WAD_ENTRY);
    data.extend_from_slice(b"WAD3");
    data.extend_from_slice(&1i32.to_le_bytes());
    data.extend_from_slice(&0i32.to_le_bytes()); // directory offset filled later

    let lump_at = data.len();
    let mut name = [0u8; 16];
    name[..5].copy_from_slice(b"{LOGO");
    data.extend_from_slice(&name);
    data.extend_from_slice(&(width as u32).to_le_bytes());
    data.extend_from_slice(&(height as u32).to_le_bytes());
    let o0 = MIP_HEADER as u32;
    let o1 = o0 + m0 as u32;
    let o2 = o1 + m1 as u32;
    let o3 = o2 + m2 as u32;
    data.extend_from_slice(&o0.to_le_bytes());
    data.extend_from_slice(&o1.to_le_bytes());
    data.extend_from_slice(&o2.to_le_bytes());
    data.extend_from_slice(&o3.to_le_bytes());
    data.extend_from_slice(&level0[..m0]);
    data.extend_from_slice(&mip1);
    data.extend_from_slice(&mip2);
    data.extend_from_slice(&mip3);
    data.extend_from_slice(&256u16.to_le_bytes());
    for rgb in palette {
        data.extend_from_slice(rgb);
    }
    while data.len() % 4 != 0 {
        data.push(0);
    }

    let directory_at = data.len() as i32;
    data.extend_from_slice(&(lump_at as i32).to_le_bytes());
    data.extend_from_slice(&(mip_size as i32).to_le_bytes());
    data.extend_from_slice(&(mip_size as i32).to_le_bytes());
    data.push(TYP_PALETTE);
    data.extend_from_slice(&[0, 0, 0]);
    let mut lump_name = [0u8; 16];
    lump_name[..9].copy_from_slice(b"tempdecal");
    data.extend_from_slice(&lump_name);
    data[8..12].copy_from_slice(&directory_at.to_le_bytes());
    data
}

fn generate_mips(src: &[u8], width: usize, height: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let mip1 = downsample(src, width, height);
    let mip2 = downsample(&mip1, width / 2, height / 2);
    let mip3 = downsample(&mip2, width / 4, height / 4);
    (mip1, mip2, mip3)
}

fn downsample(src: &[u8], width: usize, height: usize) -> Vec<u8> {
    let dw = width / 2;
    let dh = height / 2;
    let mut out = vec![0; dw * dh];
    for y in 0..dh {
        for x in 0..dw {
            let i00 = src[y * 2 * width + x * 2] as u16;
            let i10 = src[y * 2 * width + x * 2 + 1] as u16;
            let i01 = src[(y * 2 + 1) * width + x * 2] as u16;
            let i11 = src[(y * 2 + 1) * width + x * 2 + 1] as u16;
            out[y * dw + x] = ((i00 + i10 + i01 + i11) / 4) as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bmp8(width: usize, height: usize, fill: u8) -> Vec<u8> {
        let stride = (width + 3) & !3;
        let pixel_at = 14 + 40 + 256 * 4;
        let size = pixel_at + stride * height;
        let mut data = vec![0u8; size];
        data[0..2].copy_from_slice(b"BM");
        data[10..14].copy_from_slice(&(pixel_at as u32).to_le_bytes());
        data[14..18].copy_from_slice(&40u32.to_le_bytes());
        data[18..22].copy_from_slice(&(width as u32).to_le_bytes());
        data[22..26].copy_from_slice(&(height as i32).to_le_bytes());
        data[26..28].copy_from_slice(&1u16.to_le_bytes());
        data[28..30].copy_from_slice(&8u16.to_le_bytes());
        for i in 0..256 {
            let base = 14 + 40 + i * 4;
            data[base] = i as u8;
            data[base + 1] = i as u8;
            data[base + 2] = i as u8;
        }
        for row in 0..height {
            for x in 0..width {
                data[pixel_at + row * stride + x] = fill;
            }
        }
        data
    }

    #[test]
    fn packs_tempdecal_wad() {
        let bmp = bmp8(64, 64, 200);
        let (w, h, pixels, palette) = parse_bmp8(&bmp).unwrap();
        assert_eq!((w, h), (64, 64));
        let wad = write_wad(w, h, &pixels, &palette);
        assert!(wad.starts_with(b"WAD3"));
        assert!(wad.windows(5).any(|chunk| chunk == b"{LOGO"));
        assert!(wad.windows(9).any(|chunk| chunk == b"tempdecal"));
        let mip = bsp::MipTexture::parse(&wad[WAD_HEADER..]).unwrap();
        assert_eq!(mip.name, "{LOGO");
        assert_eq!((mip.width, mip.height), (64, 64));
        assert!(mip.pixels.is_some());
    }

    #[test]
    fn resource_list_carries_md5() {
        let bmp = bmp8(32, 32, 100);
        let (w, h, pixels, mut palette) = parse_bmp8(&bmp).unwrap();
        let tint = spray_tint("Orange");
        for (i, slot) in palette.iter_mut().enumerate() {
            let t = i as f32 / 255.0;
            *slot = [
                (tint[0] as f32 * t) as u8,
                (tint[1] as f32 * t) as u8,
                (tint[2] as f32 * t) as u8,
            ];
        }
        let wad = write_wad(w, h, &pixels, &palette);
        let digest = md5::compute(&wad);
        let mut message = vec![CLC_RESOURCELIST];
        message.extend_from_slice(&1u16.to_le_bytes());
        message.extend_from_slice(b"tempdecal.wad\0");
        message.push(T_DECAL);
        message.extend_from_slice(&0u16.to_le_bytes());
        message.extend_from_slice(&(wad.len() as u32).to_le_bytes());
        message.push(RES_CUSTOM);
        message.extend_from_slice(&digest.0);
        assert_eq!(message[0], 5);
        assert_eq!(&message[1..3], &1u16.to_le_bytes());
        assert!(message.windows(13).any(|chunk| chunk == b"tempdecal.wad"));
        assert_eq!(message[message.len() - 16..], digest.0);
    }
}
