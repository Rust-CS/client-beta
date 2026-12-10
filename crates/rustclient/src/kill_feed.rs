//! The top right list of kills, laid out as NextClient draws it, with the
//! extra icons of ReGameDLL's `mp_deathmsg_flags`.

use sprite::{Frame, TextureFormat};

use crate::game_files::GameFiles;
use crate::hud::{HudRect, text, text_width};
use crate::hud_sprites::HudSprites;

/// Rarity bits of ReGameDLL's extended `DeathMsg`.
pub mod rarity {
    pub const HEADSHOT: u32 = 0x001;
    pub const KILLER_BLIND: u32 = 0x002;
    pub const NOSCOPE: u32 = 0x004;
    pub const PENETRATED: u32 = 0x008;
    pub const THROUGH_SMOKE: u32 = 0x010;
    pub const ASSIST_FLASH: u32 = 0x020;
    pub const DOMINATION_BEGAN: u32 = 0x040;
    pub const DOMINATION: u32 = 0x080;
    pub const REVENGE: u32 = 0x100;
    pub const IN_AIR: u32 = 0x200;
}

/// `hud_deathnotice_max` and `hud_deathnotice_time`.
pub const MAX_NOTICES: usize = 5;
pub const NOTICE_SECONDS: u64 = 6;

/// A kill rarity icon's side: the 48 pixel frames drawn at 0.375.
pub const ICON: u32 = 18;
const ICON_ALPHA: f32 = 0.68;
const PADDING: f32 = 3.0;
const BOX_PADDING: f32 = 8.0;
const BOX_HEIGHT: f32 = 29.0;
/// A box, its outline and the space to the next.
const PITCH: f32 = BOX_HEIGHT + 6.0;
const FONT_HEIGHT: u32 = 23;
const FONT_SCALE: f32 = 2.0;

/// The weapon string, assistant and rarity of a `DeathMsg` after its three
/// leading bytes.
pub fn parse_death(data: &[u8]) -> (String, u8, u32) {
    let end = data
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(data.len());
    let weapon = String::from_utf8_lossy(&data[..end]).into_owned();
    let mut rest = data.get(end + 1..).unwrap_or_default();
    let mut take = |count: usize| {
        let (head, tail) = rest.split_at_checked(count)?;
        rest = tail;
        let mut bytes = [0; 4];
        bytes[..count.min(4)].copy_from_slice(&head[..count.min(4)]);
        Some(u32::from_le_bytes(bytes))
    };
    let (mut assistant, mut kill) = (0, 0);
    if let Some(flags) = take(4) {
        // Where the victim died: three coordinates, not shown.
        if flags & 1 != 0 {
            for _ in 0..3 {
                take(2);
            }
        }
        if flags & 2 != 0 {
            assistant = take(1).unwrap_or(0) as u8;
        }
        if flags & 4 != 0 {
            kill = take(4).unwrap_or(0);
        }
    }
    (weapon, assistant, kill)
}

/// A weapon icon the server sent for one notice (`DeathMsgWpn`).
#[derive(Clone)]
pub struct CustomIcon {
    width: u32,
    height: u32,
    rgba: Vec<[f32; 4]>,
    additive: bool,
}

impl CustomIcon {
    /// Reads the message and its sprite, scaled to the height of the text.
    pub fn from_message(data: &[u8], files: &GameFiles) -> Option<Self> {
        let end = data.iter().position(|&byte| byte == 0)?;
        let path = std::str::from_utf8(&data[..end]).ok()?;
        let [frame, mode, r, g, b, a] = *data.get(end + 1..end + 7)? else {
            return None;
        };
        // The server names the file: keep it inside the sprites.
        if !path.starts_with("sprites/")
            || !path.ends_with(".spr")
            || path.contains("..")
            || path.contains('\\')
        {
            return None;
        }
        let bytes = std::fs::read(files.find(path)?).ok()?;
        let sprite = sprite::parse(&bytes).ok()?;
        let image = match sprite.frames.get(usize::from(frame))? {
            Frame::Single(index) => sprite.images.get(*index)?,
            Frame::Group { first, .. } => sprite.images.get(*first)?,
        };
        if image.width == 0 || image.height == 0 {
            return None;
        }
        let height = FONT_HEIGHT;
        let width = (image.width * height).div_ceil(image.height).min(256);
        let tint = [r, g, b, a].map(|channel| f32::from(channel) / 255.0);
        let mut rgba = Vec::with_capacity((width * height) as usize);
        for y in 0..height {
            for x in 0..width {
                let (sx, sy) = (x * image.width / width, y * image.height / height);
                let index = image.pixels[(sy * image.width + sx) as usize];
                let rgb = sprite.palette[usize::from(index)];
                let alpha = match sprite.format {
                    TextureFormat::AlphaTest if index == 255 => 0.0,
                    _ => 1.0,
                };
                let channel = |i: usize| f32::from(rgb[i]) / 255.0 * tint[i];
                rgba.push([channel(0), channel(1), channel(2), alpha * tint[3]]);
            }
        }
        Some(CustomIcon {
            width,
            height,
            rgba,
            // `kRenderTransAdd`.
            additive: mode == 5,
        })
    }

    fn draw(&self, rects: &mut Vec<HudRect>, [x, y]: [f32; 2]) {
        for (index, &color) in self.rgba.iter().enumerate() {
            let black = color[..3].iter().all(|&channel| channel <= 0.0);
            if color[3] <= 0.0 || (self.additive && black) {
                continue;
            }
            let px = x + (index as u32 % self.width) as f32;
            let py = y + (index as u32 / self.width) as f32;
            let mut rect = HudRect::solid([px, py], [px + 1.0, py + 1.0], color);
            rect.additive = self.additive;
            rects.push(rect);
        }
    }
}

pub struct DeathNotice {
    /// Empty for a suicide or a death by the world.
    pub killer: String,
    pub victim: String,
    pub assistant: String,
    /// HUD sprite name, e.g. `d_ak47`.
    pub weapon: String,
    pub custom: Option<CustomIcon>,
    pub rarity: u32,
    pub killer_color: [f32; 4],
    pub victim_color: [f32; 4],
    pub assistant_color: [f32; 4],
    /// The local player made or helped the kill, or died.
    pub own_kill: bool,
    pub own_death: bool,
    pub expires: std::time::Instant,
}

enum Piece<'a> {
    Text(&'a str, [f32; 4]),
    /// A frame of `kill_rarity.spr`, and how far it is raised.
    Icon(usize, f32),
    Weapon,
}

impl DeathNotice {
    fn pieces(&self) -> Vec<Piece<'_>> {
        let has = |bit| self.rarity & bit != 0;
        let mut pieces = Vec::new();
        if has(rarity::DOMINATION) {
            pieces.push(Piece::Icon(6, 0.0));
        } else if has(rarity::REVENGE) {
            pieces.push(Piece::Icon(7, 0.0));
        }
        if has(rarity::KILLER_BLIND) {
            pieces.push(Piece::Icon(1, 0.0));
        }
        if !self.killer.is_empty() {
            pieces.push(Piece::Text(&self.killer, self.killer_color));
        }
        if !self.assistant.is_empty() {
            pieces.push(Piece::Text("+", [1.0; 4]));
            if has(rarity::ASSIST_FLASH) {
                pieces.push(Piece::Icon(5, 0.0));
            }
            pieces.push(Piece::Text(&self.assistant, self.assistant_color));
        }
        if has(rarity::IN_AIR) {
            pieces.push(Piece::Icon(8, (ICON / 2) as f32));
        }
        pieces.push(Piece::Weapon);
        for (bit, frame) in [
            (rarity::NOSCOPE, 2),
            (rarity::THROUGH_SMOKE, 4),
            (rarity::PENETRATED, 3),
            (rarity::HEADSHOT, 0),
        ] {
            if has(bit) {
                pieces.push(Piece::Icon(frame, 0.0));
            }
        }
        pieces.push(Piece::Text(&self.victim, self.victim_color));
        pieces
    }

    fn weapon_name<'a>(&'a self, sprites: &HudSprites) -> &'a str {
        if sprites.contains(&self.weapon) {
            &self.weapon
        } else {
            "d_skull"
        }
    }

    fn weapon_size(&self, sprites: Option<&HudSprites>) -> [f32; 2] {
        if let Some(custom) = &self.custom {
            return [custom.width as f32, custom.height as f32];
        }
        sprites
            .and_then(|sprites| sprites.size_of(self.weapon_name(sprites)))
            .unwrap_or([0.0, 0.0])
    }
}

/// Draws the notices downwards from `top`, against the right edge.
pub fn draw<'a>(
    notices: impl Iterator<Item = &'a DeathNotice>,
    sprites: Option<&HudSprites>,
    screen_width: f32,
    top: f32,
    rects: &mut Vec<HudRect>,
) {
    for (row, notice) in notices.enumerate() {
        let y = top + PITCH * row as f32;
        let pieces = notice.pieces();
        let width = |piece: &Piece| {
            PADDING * 2.0
                + match piece {
                    Piece::Text(value, _) => text_width(value, FONT_SCALE).ceil(),
                    Piece::Icon(..) => ICON as f32,
                    Piece::Weapon => notice.weapon_size(sprites)[0],
                }
        };
        let right = screen_width - 16.0;
        let mut x = (right - pieces.iter().map(width).sum::<f32>()).round();
        let (min, max) = ([x - BOX_PADDING, y], [right + BOX_PADDING, y + BOX_HEIGHT]);
        let back = if notice.own_death {
            [150.0 / 255.0, 0.0, 20.0 / 255.0, 100.0 / 255.0]
        } else {
            [0.0, 0.0, 0.0, 100.0 / 255.0]
        };
        rects.push(HudRect::solid(min, max, back));
        if notice.own_kill && !notice.own_death {
            let red = [230.0 / 255.0, 20.0 / 255.0, 0.0, 1.0];
            for (from, to) in [
                ([min[0] - 1.0, min[1] - 1.0], [max[0] + 1.0, min[1]]),
                ([min[0] - 1.0, max[1]], [max[0] + 1.0, max[1] + 1.0]),
                ([min[0] - 1.0, min[1]], [min[0], max[1]]),
                ([max[0], min[1]], [max[0] + 1.0, max[1]]),
            ] {
                rects.push(HudRect::solid(from, to, red));
            }
        }
        let middle = |height: f32| y + ((BOX_HEIGHT - height) / 2.0).floor();
        for piece in &pieces {
            let at = x + PADDING;
            match piece {
                Piece::Text(value, color) => text(rects, value, [at, y + 3.0], FONT_SCALE, *color),
                Piece::Icon(frame, raise) => {
                    let name = format!("rarity_{frame}");
                    let top = middle(ICON as f32) - raise;
                    let color = [1.0, 1.0, 1.0, ICON_ALPHA];
                    rects.extend(sprites.and_then(|s| s.blit(&name, [at, top], 1.0, color)));
                }
                Piece::Weapon => {
                    let top = middle(notice.weapon_size(sprites)[1]);
                    if let Some(custom) = &notice.custom {
                        custom.draw(rects, [at, top]);
                    } else if let Some(sprites) = sprites {
                        let name = notice.weapon_name(sprites);
                        rects.extend(sprites.blit(name, [at, top], 1.0, [1.0; 4]));
                    }
                }
            }
            x += width(piece);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_plain_and_extended_death_messages() {
        assert_eq!(parse_death(b"ak47\0"), ("ak47".into(), 0, 0));
        let mut data = b"awp\0".to_vec();
        data.extend(7u32.to_le_bytes());
        data.extend([1, 0, 2, 0, 3, 0]);
        data.push(4);
        data.extend((rarity::NOSCOPE | rarity::IN_AIR).to_le_bytes());
        assert_eq!(parse_death(&data), ("awp".into(), 4, 0x204));
    }

    #[test]
    fn server_icons_stay_inside_the_sprites() {
        let files = GameFiles::for_game_dir(std::path::Path::new("missing/cstrike"));
        let message = b"sprites/../../x.spr\0\0\x05\xff\xff\xff\xff";
        assert!(CustomIcon::from_message(message, &files).is_none());
    }
}
