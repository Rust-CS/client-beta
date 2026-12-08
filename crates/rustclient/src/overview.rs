//! CS spectator overview maps: `overviews/<map>.txt` + BMP layer.

use crate::game_files::GameFiles;

/// Parsed `overviews/<map>.txt` plus decoded layer image.
pub struct Overview {
    pub zoom: f32,
    pub origin: [f32; 3],
    pub rotated: bool,
    pub inset: [f32; 4],
    /// Layer camera height from the overview txt (kept for map-mode camera).
    #[allow(dead_code)]
    pub height: f32,
    pub rgba: Vec<u8>,
    pub size: [u32; 2],
}

impl Overview {
    /// Load `overviews/<stem>.txt` and its IMAGE BMP for the current map path.
    pub fn load(files: &GameFiles, map_path: &str) -> Option<Self> {
        let stem = map_stem(map_path)?;
        let txt_path = format!("overviews/{stem}.txt");
        let text = files
            .find(&txt_path)
            .and_then(|p| std::fs::read_to_string(p).ok())?;
        let meta = parse_overview_txt(&text)?;
        let image_path = meta.image.as_deref().unwrap_or("");
        if image_path.is_empty() {
            return None;
        }
        let bytes = files.find(image_path).and_then(|p| std::fs::read(p).ok())?;
        let (w, h, rgba) = decode_bmp_rgba(&bytes)?;
        Some(Self {
            zoom: meta.zoom,
            origin: meta.origin,
            rotated: meta.rotated,
            inset: meta.inset,
            height: meta.height,
            rgba,
            size: [w, h],
        })
    }

    /// World XY → overview pixel UV in 0..=1 (top-left origin).
    pub fn world_to_uv(&self, x: f32, y: f32) -> [f32; 2] {
        // GoldSrc overview: pixels per unit ≈ zoom * (image fits ~1024 world scale).
        // Stock draws with TriAPI; this matches the common client mapping:
        //   mapX = (worldX - originX) / (8192/zoom)  then flip/rotate.
        let scale = 8192.0 / self.zoom.max(0.01);
        let mut dx = (x - self.origin[0]) / scale;
        let mut dy = (y - self.origin[1]) / scale;
        if self.rotated {
            // 90° CW: (dx,dy) → (dy, -dx), then re-center.
            let (rx, ry) = (dy, -dx);
            dx = rx;
            dy = ry;
        }
        // Center of image is overview origin.
        let u = 0.5 + dx;
        let v = 0.5 - dy;
        [u, v]
    }
}

struct OverviewMeta {
    zoom: f32,
    origin: [f32; 3],
    rotated: bool,
    inset: [f32; 4],
    image: Option<String>,
    height: f32,
}

fn map_stem(map_path: &str) -> Option<String> {
    let name = map_path.rsplit(['/', '\\']).next().unwrap_or(map_path);
    let stem = name
        .strip_suffix(".bsp")
        .or_else(|| name.strip_suffix(".BSP"))
        .unwrap_or(name);
    (!stem.is_empty()).then(|| stem.to_ascii_lowercase())
}

fn parse_overview_txt(source: &str) -> Option<OverviewMeta> {
    let mut zoom = 1.0_f32;
    let mut origin = [0.0_f32; 3];
    let mut rotated = false;
    let mut inset = [4.0_f32, 4.0, 240.0, 180.0];
    let mut image = None::<String>;
    let mut height = 0.0_f32;
    let mut section = "";
    for raw in source.lines() {
        let line = raw.split("//").next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.eq_ignore_ascii_case("global") || line.eq_ignore_ascii_case("layer") {
            section = line;
            continue;
        }
        if line == "{" || line == "}" {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else {
            continue;
        };
        match (
            section.to_ascii_lowercase().as_str(),
            key.to_ascii_lowercase().as_str(),
        ) {
            ("global", "zoom") => {
                if let Some(v) = parts.next().and_then(|s| s.parse().ok()) {
                    zoom = v;
                }
            }
            ("global", "origin") => {
                let vals: Vec<f32> = parts.filter_map(|s| s.parse().ok()).collect();
                if vals.len() >= 3 {
                    origin = [vals[0], vals[1], vals[2]];
                }
            }
            ("global", "rotated") => {
                rotated = parts.next().is_some_and(|s| s != "0");
            }
            ("global", "inset") => {
                let vals: Vec<f32> = parts.filter_map(|s| s.parse().ok()).collect();
                if vals.len() >= 4 {
                    inset = [vals[0], vals[1], vals[2], vals[3]];
                }
            }
            ("layer", "image") => {
                image = parts.next().map(|s| s.trim_matches('"').to_owned());
            }
            ("layer", "height") => {
                if let Some(v) = parts.next().and_then(|s| s.parse().ok()) {
                    height = v;
                }
            }
            _ => {}
        }
    }
    Some(OverviewMeta {
        zoom,
        origin,
        rotated,
        inset,
        image,
        height,
    })
}

/// 8-bit uncompressed Windows BMP → top-down RGBA (any reasonable size).
fn decode_bmp_rgba(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let word = |i| Some(u16::from_le_bytes(bytes.get(i..i + 2)?.try_into().ok()?));
    let dword = |i| Some(u32::from_le_bytes(bytes.get(i..i + 4)?.try_into().ok()?));
    if !bytes.starts_with(b"BM") {
        return None;
    }
    let pixel = dword(10)? as usize;
    let header = usize::try_from(dword(14)?).ok()?;
    let width = dword(18)? as usize;
    let height_i = dword(22)? as i32;
    let rows = height_i.unsigned_abs() as usize;
    let bpp = word(28)?;
    let compression = dword(30)?;
    if !(40..=124).contains(&header) || word(26)? != 1 || bpp != 8 || compression != 0 {
        return None;
    }
    if !(16..=2048).contains(&width) || !(16..=2048).contains(&rows) {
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
    let mut rgba = Vec::with_capacity(width * rows * 4);
    for row in 0..rows {
        let y = if height_i > 0 { rows - row - 1 } else { row };
        for x in 0..width {
            let index = indices[y * stride + x] as usize;
            let [r, g, b] = palette[index];
            // Index 0 is often the void / transparent green-screen in overviews.
            let a = if index == 0 { 0 } else { 255 };
            rgba.extend_from_slice(&[r, g, b, a]);
        }
    }
    Some((width as u32, rows as u32, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_inferno_style_txt() {
        let txt = r#"
global
{
	ZOOM	1.49
	ORIGIN	490 	1280	-64
	ROTATED	1
}
layer
{
	IMAGE	"overviews/de_inferno.bmp"
	HEIGHT	-64
}
"#;
        let meta = parse_overview_txt(txt).unwrap();
        assert!((meta.zoom - 1.49).abs() < 0.001);
        assert_eq!(meta.origin, [490.0, 1280.0, -64.0]);
        assert!(meta.rotated);
        assert_eq!(meta.image.as_deref(), Some("overviews/de_inferno.bmp"));
        assert_eq!(meta.height, -64.0);
    }

    #[test]
    fn loads_installed_inferno_overview() {
        let path = std::path::Path::new(
            "/home/kotyarakryt/.steam/steam/steamapps/common/Half-Life/cstrike",
        );
        if !path.exists() {
            return;
        }
        let files = GameFiles::for_game_dir(path);
        let ov = Overview::load(&files, "maps/de_inferno.bsp").expect("overview");
        assert_eq!(ov.size[0], 1024);
        assert_eq!(ov.size[1], 768);
        assert!(ov.rotated);
    }
}
