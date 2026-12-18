//! Classic CS 1.6 HUD chrome from `sprites/hud.txt` and the referenced
//! `.spr` sheets — the same table `CHud::VidInit` loads in the stock client.
//! Also packs sniper scope arc TGAs used by `CHudSniperScope`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use sprite::{Frame, Sprite, TextureFormat};

use crate::game_files::GameFiles;
use crate::hud::HudRect;
use crate::tga::Tga;

static REVISION: AtomicU64 = AtomicU64::new(1);

/// One named HUD glyph cropped from a sprite sheet.
#[derive(Clone, Copy)]
struct Entry {
    /// Atlas UV min/max.
    uv: [f32; 4],
    /// Source pixel size (before HUD scale).
    size: [f32; 2],
    additive: bool,
}

/// Loaded `hud.txt` glyphs packed into one RGBA atlas.
pub struct HudSprites {
    entries: HashMap<String, Entry>,
    pub atlas: Vec<u8>,
    pub atlas_size: [u32; 2],
    /// Another for each atlas loaded, as none changes afterwards.
    pub revision: u64,
}

impl HudSprites {
    /// Prefers the 640-res rows when present (CS does the same above 480p).
    pub fn load(files: &GameFiles) -> Option<Self> {
        Self::load_with(files, &[])
    }

    /// Also with the sprites of `weapons`, named as `WeaponList` has them.
    pub fn load_with(files: &GameFiles, weapons: &[&str]) -> Option<Self> {
        let text = files
            .find("sprites/hud.txt")
            .and_then(|p| std::fs::read(p).ok())?;
        let text = String::from_utf8_lossy(&text);
        let mut sheets: HashMap<String, Sprite> = HashMap::new();
        let mut pending: Vec<(String, u16, String, [u32; 4])> = Vec::new();

        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with("//") || line.chars().all(|c| c.is_ascii_digit())
            {
                continue;
            }
            let mut parts = line.split_whitespace();
            let Some(name) = parts.next() else {
                continue;
            };
            let Ok(res) = parts.next().unwrap_or("").parse::<u16>() else {
                continue;
            };
            let Some(sheet) = parts.next() else {
                continue;
            };
            let Ok(left) = parts.next().unwrap_or("0").parse::<u32>() else {
                continue;
            };
            let Ok(top) = parts.next().unwrap_or("0").parse::<u32>() else {
                continue;
            };
            let Ok(width) = parts.next().unwrap_or("0").parse::<u32>() else {
                continue;
            };
            let Ok(height) = parts.next().unwrap_or("0").parse::<u32>() else {
                continue;
            };
            if width == 0 || height == 0 {
                continue;
            }
            pending.push((
                name.to_ascii_lowercase(),
                res,
                sheet.to_ascii_lowercase(),
                [left, top, width, height],
            ));
            if !sheets.contains_key(&sheet.to_ascii_lowercase()) {
                let path = format!("sprites/{sheet}.spr");
                if let Some(bytes) = files.find(&path).and_then(|p| std::fs::read(p).ok())
                    && let Ok(sprite) = sprite::parse(&bytes)
                {
                    sheets.insert(sheet.to_ascii_lowercase(), sprite);
                }
            }
        }

        // `sprites/weapon_*.txt`, and the files a server names its own
        // weapons by → atlas keys `ammo_<key>`, `weapon_<key>`,
        // `weapon_s_<key>`.
        let stock = files.list("sprites").into_iter().filter_map(|path| {
            let weapon = path.file_stem()?.to_str()?.strip_prefix("weapon_")?;
            Some((weapon.to_owned(), path))
        });
        let named = weapons.iter().filter_map(|name| {
            let path = files.find(&format!("sprites/{name}.txt"))?;
            Some((crate::weapon_menu::sprite_key(name), path))
        });
        for (weapon, path) in stock.chain(named) {
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            for kind in ["ammo", "weapon", "weapon_s"] {
                let mut best: Option<(u16, String, [u32; 4])> = None;
                for line in text.lines() {
                    let mut parts = line.split_whitespace();
                    let Some(name) = parts.next() else {
                        continue;
                    };
                    if !name.eq_ignore_ascii_case(kind) {
                        continue;
                    }
                    let Ok(res) = parts.next().unwrap_or("").parse::<u16>() else {
                        continue;
                    };
                    let Some(sheet) = parts.next() else {
                        continue;
                    };
                    let Ok(left) = parts.next().unwrap_or("0").parse::<u32>() else {
                        continue;
                    };
                    let Ok(top) = parts.next().unwrap_or("0").parse::<u32>() else {
                        continue;
                    };
                    let Ok(width) = parts.next().unwrap_or("0").parse::<u32>() else {
                        continue;
                    };
                    let Ok(height) = parts.next().unwrap_or("0").parse::<u32>() else {
                        continue;
                    };
                    if width == 0 || height == 0 {
                        continue;
                    }
                    let sheet = sheet.to_ascii_lowercase();
                    if !sheets.contains_key(&sheet) {
                        let spr = format!("sprites/{sheet}.spr");
                        if let Some(bytes) = files.find(&spr).and_then(|p| std::fs::read(p).ok())
                            && let Ok(sprite) = sprite::parse(&bytes)
                        {
                            sheets.insert(sheet.clone(), sprite);
                        }
                    }
                    if best.as_ref().is_none_or(|(r, ..)| res >= *r) {
                        best = Some((res, sheet, [left, top, width, height]));
                    }
                }
                if let Some((_, sheet, rect)) = best {
                    pending.push((
                        format!("{kind}_{}", weapon.to_ascii_lowercase()),
                        640,
                        sheet,
                        rect,
                    ));
                }
            }
        }

        // Prefer 640 entries; fall back to 320 for names that only exist there.
        let mut chosen: HashMap<String, (String, [u32; 4])> = HashMap::new();
        for (name, res, sheet, rect) in &pending {
            let replace = match chosen.get(name) {
                None => true,
                Some(_) if *res == 640 => true,
                Some(_) => false,
            };
            if replace {
                chosen.insert(name.clone(), (sheet.clone(), *rect));
            }
        }

        let mut placements = Vec::new();
        for (name, (sheet, [left, top, width, height])) in &chosen {
            let Some(sprite) = sheets.get(sheet) else {
                continue;
            };
            let Some(rgba) = crop_sprite(sprite, 0, [*left, *top, *width, *height]) else {
                continue;
            };
            let additive = matches!(
                sprite.format,
                TextureFormat::Normal | TextureFormat::Additive
            ) && name != "radaropaque";
            placements.push((name.clone(), *width, *height, rgba, additive));
        }
        placements.extend(rarity_icons(files));
        placements.extend(train_frames(files));
        placements.extend(pain_arcs(files));
        // Sniper scope arcs and classic VGUI voice status icons (not in hud.txt).
        for (name, paths) in [
            ("scope_nw", ["sprites/scope_arc_nw.tga", ""].as_slice()),
            ("scope_ne", ["sprites/scope_arc_ne.tga", ""].as_slice()),
            ("scope_se", ["sprites/scope_arc.tga", ""].as_slice()),
            ("scope_sw", ["sprites/scope_arc_sw.tga", ""].as_slice()),
            (
                "voice_speaker",
                ["gfx/vgui/640_speaker4.tga", "gfx/vgui/speaker4.tga"].as_slice(),
            ),
            ("voice_local", ["gfx/vgui/icntlk_pl.tga", ""].as_slice()),
            ("voice_server", ["gfx/vgui/icntlk_sv.tga", ""].as_slice()),
        ] {
            for &path in paths {
                if path.is_empty() {
                    continue;
                }
                if let Some(bytes) = files.find(path).and_then(|p| std::fs::read(p).ok())
                    && let Ok(image) = Tga::parse(&bytes)
                {
                    placements.push((
                        name.to_owned(),
                        image.width,
                        image.height,
                        image.rgba,
                        false,
                    ));
                    break;
                }
            }
        }
        if placements.is_empty() {
            return None;
        }

        // Rows, tallest first; one column would outgrow the texture limit.
        placements.sort_by(|a, b| (b.2, &a.0).cmp(&(a.2, &b.0)));
        let atlas_w = placements.iter().map(|p| p.1).max()?.max(1024);
        let (mut x, mut y, mut row_h) = (0_u32, 0_u32, 0_u32);
        let mut corners = Vec::with_capacity(placements.len());
        for (_, width, height, ..) in &placements {
            if x + width > atlas_w {
                (x, y, row_h) = (0, y + row_h, 0);
            }
            corners.push([x, y]);
            x += width;
            row_h = row_h.max(*height);
        }
        let atlas_h = y + row_h;

        let mut atlas = vec![0_u8; (atlas_w * atlas_h * 4) as usize];
        let mut entries = HashMap::new();
        for ((name, width, height, rgba, additive), [x, y]) in placements.into_iter().zip(corners) {
            for row in 0..height {
                let src = (row * width * 4) as usize;
                let dst = (((y + row) * atlas_w + x) * 4) as usize;
                let span = (width * 4) as usize;
                atlas[dst..dst + span].copy_from_slice(&rgba[src..src + span]);
            }
            entries.insert(
                name,
                Entry {
                    uv: [
                        x as f32 / atlas_w as f32,
                        y as f32 / atlas_h as f32,
                        (x + width) as f32 / atlas_w as f32,
                        (y + height) as f32 / atlas_h as f32,
                    ],
                    size: [width as f32, height as f32],
                    additive,
                },
            );
        }

        Some(Self {
            entries,
            atlas,
            atlas_size: [atlas_w, atlas_h],
            revision: REVISION.fetch_add(1, Ordering::Relaxed),
        })
    }

    /// Source pixel size of a glyph, if loaded.
    pub fn size_of(&self, name: &str) -> Option<[f32; 2]> {
        self.entries
            .get(&name.to_ascii_lowercase())
            .map(|entry| entry.size)
    }

    /// One HUD glyph at top-left `pos`, scaled like CS (`scale` ≈ height/480).
    pub fn blit(&self, name: &str, pos: [f32; 2], scale: f32, color: [f32; 4]) -> Option<HudRect> {
        let entry = self.entries.get(&name.to_ascii_lowercase())?;
        // Pixel-snap so scaled 640 glyphs don't smear / look "torn".
        let x = pos[0].round();
        let y = pos[1].round();
        let size = [
            (entry.size[0] * scale).round().max(1.0),
            (entry.size[1] * scale).round().max(1.0),
        ];
        Some(HudRect {
            min: [x, y],
            max: [x + size[0], y + size[1]],
            color,
            uv: Some(entry.uv),
            overview: false,
            avatar: false,
            additive: entry.additive,
            glyph: false,
            disc: None,
            quad: None,
        })
    }

    /// Blit with a left-fill fraction in `0..=1` (flashlight battery).
    pub fn blit_fill(
        &self,
        name: &str,
        pos: [f32; 2],
        scale: f32,
        fill: f32,
        color: [f32; 4],
    ) -> Option<HudRect> {
        let entry = self.entries.get(&name.to_ascii_lowercase())?;
        let fill = fill.clamp(0.0, 1.0);
        if fill <= 0.0 {
            return None;
        }
        let [u0, v0, u1, v1] = entry.uv;
        let u_end = u0 + (u1 - u0) * fill;
        let x = pos[0].round();
        let y = pos[1].round();
        let w = (entry.size[0] * scale * fill).round().max(1.0);
        let h = (entry.size[1] * scale).round().max(1.0);
        Some(HudRect {
            min: [x, y],
            max: [x + w, y + h],
            color,
            uv: Some([u0, v0, u_end, v1]),
            overview: false,
            avatar: false,
            additive: entry.additive,
            glyph: false,
            disc: None,
            quad: None,
        })
    }

    /// Top-drain overlay (`CHudBattery`): draw the bottom `empty_frac` of a
    /// sprite (armor missing portion over the full icon).
    pub fn blit_top_drain(
        &self,
        name: &str,
        pos: [f32; 2],
        scale: f32,
        empty_frac: f32,
        color: [f32; 4],
    ) -> Option<HudRect> {
        let entry = self.entries.get(&name.to_ascii_lowercase())?;
        let empty = empty_frac.clamp(0.0, 1.0);
        if empty <= 0.0 {
            return None;
        }
        let [u0, v0, u1, v1] = entry.uv;
        let v_start = v0 + (v1 - v0) * (1.0 - empty);
        let x = pos[0].round();
        let full_h = (entry.size[1] * scale).round().max(1.0);
        let h = (full_h * empty).round().max(1.0);
        let y = (pos[1].round() + full_h - h).round();
        let w = (entry.size[0] * scale).round().max(1.0);
        Some(HudRect {
            min: [x, y],
            max: [x + w, y + h],
            color,
            uv: Some([u0, v_start, u1, v1]),
            overview: false,
            avatar: false,
            additive: entry.additive,
            glyph: false,
            disc: None,
            quad: None,
        })
    }

    /// True when a named glyph is in the atlas.
    pub fn contains(&self, name: &str) -> bool {
        self.entries.contains_key(&name.to_ascii_lowercase())
    }

    /// Left-to-right zero-padded digits (timer seconds).
    pub fn number_ltr(
        &self,
        value: u32,
        left: f32,
        top: f32,
        scale: f32,
        color: [f32; 4],
        min_digits: usize,
    ) -> (Vec<HudRect>, f32) {
        let text = format!("{value:0min_digits$}");
        let mut rects = Vec::with_capacity(text.len());
        let mut x = left.round();
        let top = top.round();
        for digit in text.bytes() {
            let name = format!("number_{}", digit - b'0');
            let Some(entry) = self.entries.get(&name) else {
                continue;
            };
            let w = (entry.size[0] * scale).round().max(1.0);
            let h = (entry.size[1] * scale).round().max(1.0);
            rects.push(HudRect {
                min: [x, top],
                max: [x + w, top + h],
                color,
                uv: Some(entry.uv),
                overview: false,
                avatar: false,
                additive: entry.additive,
                glyph: false,
                disc: None,
                quad: None,
            });
            // Stock DrawHudNumber advances by glyph width only (no gap).
            x += w;
        }
        (rects, x)
    }

    /// CS `DrawHudNumber`: LTR, fixed `digits` field, skip leading zeros but
    /// still advance (`DHN_3DIGITS`); always draw the ones place when
    /// `draw_zero` (`DHN_DRAWZERO`).
    pub fn number_field(
        &self,
        value: u32,
        left: f32,
        top: f32,
        scale: f32,
        color: [f32; 4],
        digits: usize,
        draw_zero: bool,
    ) -> (Vec<HudRect>, f32) {
        let width = self
            .size_of("number_0")
            .map(|[w, _]| (w * scale).round().max(1.0))
            .unwrap_or((20.0 * scale).round());
        let top = top.round();
        let mut x = left.round();
        let mut rects = Vec::with_capacity(digits);
        // Powers: for 3 digits → 100, 10, 1.
        let mut place = 10u32.pow(digits.saturating_sub(1) as u32);
        let mut started = false;
        for i in 0..digits {
            let digit = (value / place) % 10;
            let is_ones = i + 1 == digits;
            let draw = digit != 0 || started || (is_ones && (draw_zero || value == 0));
            if draw {
                started = true;
                let name = format!("number_{digit}");
                if let Some(entry) = self.entries.get(&name) {
                    let w = (entry.size[0] * scale).round().max(1.0);
                    let h = (entry.size[1] * scale).round().max(1.0);
                    rects.push(HudRect {
                        min: [x, top],
                        max: [x + w, top + h],
                        color,
                        uv: Some(entry.uv),
                        overview: false,
                        avatar: false,
                        additive: entry.additive,
                        glyph: false,
                        disc: None,
                        quad: None,
                    });
                }
            }
            x += width;
            place = (place / 10).max(1);
        }
        (rects, x)
    }
}

/// The speed dial of a driven `func_vehicle`, a frame a setting.
fn train_frames(files: &GameFiles) -> Vec<(String, u32, u32, Vec<u8>, bool)> {
    let Some(sprite) = files
        .find("sprites/640_train.spr")
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| sprite::parse(&bytes).ok())
    else {
        return Vec::new();
    };
    sprite
        .frames
        .iter()
        .enumerate()
        .filter_map(|(index, frame)| {
            let image = match frame {
                Frame::Single(image) => sprite.images.get(*image)?,
                Frame::Group { first, .. } => sprite.images.get(*first)?,
            };
            let (width, height) = (image.width, image.height);
            let rgba = crop_sprite(&sprite, index, [0, 0, width, height])?;
            Some((format!("train_{index}"), width, height, rgba, true))
        })
        .collect()
}

/// The kill feed's extra icons, from the game's `kill_rarity.spr` or the one
/// NextClient ships, shrunk to the size they are drawn at.
fn rarity_icons(files: &GameFiles) -> Vec<(String, u32, u32, Vec<u8>, bool)> {
    const SHIPPED: &[u8] = include_bytes!("../assets/kill_rarity.spr");
    let bytes = files
        .find("sprites/kill_rarity.spr")
        .and_then(|path| std::fs::read(path).ok())
        .unwrap_or_else(|| SHIPPED.to_vec());
    let Ok(sprite) = sprite::parse(&bytes) else {
        return Vec::new();
    };
    let side = crate::kill_feed::ICON;
    let mut icons = Vec::new();
    for (index, image) in sprite.images.iter().enumerate() {
        let mut rgba = Vec::with_capacity((side * side * 4) as usize);
        for y in 0..side {
            for x in 0..side {
                // The mean of the source pixels under this one.
                let (mut sum, mut count) = (0u32, 0u32);
                for sy in y * image.height / side..(y + 1) * image.height / side {
                    for sx in x * image.width / side..(x + 1) * image.width / side {
                        let pixel = image.pixels[(sy * image.width + sx) as usize];
                        let rgb = sprite.palette[usize::from(pixel)];
                        sum += u32::from(rgb[0].max(rgb[1]).max(rgb[2]));
                        count += 1;
                    }
                }
                rgba.extend([255, 255, 255, (sum / count.max(1)) as u8]);
            }
        }
        icons.push((format!("rarity_{index}"), side, side, rgba, true));
    }
    icons
}

/// The four arcs that point at whoever hurt the player, `pain_0` ahead and
/// on clockwise. They are Half-Life's own, one frame each.
fn pain_arcs(files: &GameFiles) -> Vec<(String, u32, u32, Vec<u8>, bool)> {
    let Some(mut sprite) = ["sprites/640_pain.spr", "sprites/320_pain.spr"]
        .iter()
        .find_map(|path| files.find(path))
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| sprite::parse(&bytes).ok())
    else {
        return Vec::new();
    };
    let mut arcs = Vec::new();
    for (index, frame) in std::mem::take(&mut sprite.frames)
        .into_iter()
        .take(4)
        .enumerate()
    {
        let image = match frame {
            Frame::Single(image) => image,
            Frame::Group { first, .. } => first,
        };
        let Some((width, height)) = sprite.images.get(image).map(|i| (i.width, i.height)) else {
            continue;
        };
        sprite.frames = vec![Frame::Single(image)];
        if let Some(rgba) = crop_sprite(&sprite, 0, [0, 0, width, height]) {
            arcs.push((format!("pain_{index}"), width, height, rgba, true));
        }
    }
    arcs
}

fn crop_sprite(sprite: &Sprite, frame: usize, rect: [u32; 4]) -> Option<Vec<u8>> {
    let [left, top, width, height] = rect;
    let image = match sprite.frames.get(frame)? {
        Frame::Single(index) => sprite.images.get(*index)?,
        Frame::Group { first, .. } => sprite.images.get(*first)?,
    };
    if left + width > image.width || top + height > image.height {
        return None;
    }
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    let last = sprite.palette[255];
    for y in top..top + height {
        for x in left..left + width {
            let index = image.pixels[(y * image.width + x) as usize];
            let rgb = sprite.palette[usize::from(index)];
            let pixel = match sprite.format {
                TextureFormat::AlphaTest if index == 255 => [0, 0, 0, 0],
                TextureFormat::AlphaTest => [rgb[0], rgb[1], rgb[2], 255],
                TextureFormat::IndexAlpha => [last[0], last[1], last[2], index],
                TextureFormat::Normal | TextureFormat::Additive => {
                    // Additive HUD glyphs are white-ish; keep luminance as alpha
                    // so a color tint works like SPR_DrawAdditive.
                    let a = *rgb.iter().max().unwrap_or(&0);
                    [255, 255, 255, a]
                }
            };
            rgba.extend_from_slice(&pixel);
        }
    }
    Some(rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_installed_hud_txt() {
        let path = std::path::Path::new(
            "/home/kotyarakryt/.steam/steam/steamapps/common/Half-Life/cstrike",
        );
        if !path.exists() {
            return;
        }
        let files = GameFiles::for_game_dir(path);
        let hud = HudSprites::load(&files).expect("hud.txt + sprites");
        assert!(hud.blit("number_0", [0.0, 0.0], 1.0, [1.0; 4]).is_some());
        assert!(hud.blit("cross", [0.0, 0.0], 1.0, [1.0; 4]).is_some());
        assert!(hud.blit("dollar", [0.0, 0.0], 1.0, [1.0; 4]).is_some());
        assert!(hud.atlas_size.iter().all(|&side| side > 0 && side <= 8192));
        assert!(hud.contains("ammo_usp") && hud.contains("weapon_knife"));
        let (digits, _) = hud.number_field(100, 0.0, 10.0, 1.0, [1.0; 4], 3, true);
        assert_eq!(digits.len(), 3);
        let (fifty, _) = hud.number_field(53, 0.0, 10.0, 1.0, [1.0; 4], 3, true);
        // Leading hundreds blank → 2 glyphs drawn.
        assert_eq!(fifty.len(), 2);
    }
}
