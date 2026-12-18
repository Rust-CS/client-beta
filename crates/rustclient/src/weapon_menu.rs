//! The stock weapon selection menu: a slot key opens a column of the weapons
//! carried, more presses or the wheel walk it and the fire button takes one.

use std::collections::{BTreeMap, HashMap};

use crate::hud::HudRect;
use crate::hud_sprites::HudSprites;
use crate::live::WeaponSlot;

/// Slots across the top of the menu.
const SLOTS: u8 = 5;
/// `ITEM_FLAG_SELECTONEMPTY`.
const SELECT_ON_EMPTY: u8 = 1;
const GAP: f32 = 5.0;

pub const SOUND_OPEN: &str = "common/wpn_hudon.wav";
pub const SOUND_CLOSE: &str = "common/wpn_hudoff.wav";
pub const SOUND_MOVE: &str = "common/wpn_moveselect.wav";
pub const SOUND_SELECT: &str = "common/wpn_select.wav";

/// What a key did: a command for the server, a sound to play.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Press {
    pub command: Option<String>,
    pub sound: Option<&'static str>,
}

#[derive(Debug, Clone, Copy)]
struct Selection {
    slot: u8,
    /// `None` for a slot with nothing to take.
    id: Option<u8>,
}

#[derive(Debug, Default)]
pub struct WeaponMenu {
    list: BTreeMap<u8, WeaponSlot>,
    clips: HashMap<u8, i8>,
    current: u8,
    owned: u32,
    open: Option<Selection>,
}

/// The name of a weapon's sprites in the atlas, after `weapon_` or `ammo_`.
pub fn sprite_key(name: &str) -> String {
    name.strip_prefix("weapon_")
        .unwrap_or(name)
        .to_ascii_lowercase()
}

impl WeaponMenu {
    pub fn register(&mut self, id: u8, weapon: WeaponSlot) {
        self.list.insert(id, weapon);
    }

    pub fn get(&self, id: u8) -> Option<&WeaponSlot> {
        self.list.get(&id)
    }

    pub fn weapons(&self) -> impl Iterator<Item = &WeaponSlot> {
        self.list.values()
    }

    /// `CurWeapon`: the clip of a weapon, and whether it is the one in hand.
    pub fn current_weapon(&mut self, state: u8, id: u8, clip: i8) {
        self.clips.insert(id, clip);
        if state != 0 {
            self.current = id;
        }
    }

    /// The `weapons` bits of the client data; the menu closes with death.
    pub fn set_owned(&mut self, owned: u32, alive: bool) {
        self.owned = owned;
        if !alive {
            self.open = None;
        }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    fn carried(&self, id: u8) -> bool {
        id < 32 && self.owned & (1 << id) != 0
    }

    /// Whether there is anything to fire or throw.
    fn usable(&self, id: u8, ammo: &[u8]) -> bool {
        let Some(weapon) = self.list.get(&id) else {
            return false;
        };
        let Some(ammo_type) = weapon.ammo_type else {
            return true;
        };
        weapon.max_ammo.is_none()
            || weapon.flags & SELECT_ON_EMPTY != 0
            // A clip not told of yet is taken for a loaded one.
            || self.clips.get(&id).is_none_or(|&clip| clip > 0)
            || ammo.get(usize::from(ammo_type)).is_some_and(|&count| count > 0)
    }

    /// The carried weapons of a slot, top to bottom.
    fn column(&self, slot: u8) -> Vec<u8> {
        let mut ids: Vec<(u8, u8)> = self
            .list
            .iter()
            .filter(|&(&id, weapon)| weapon.slot == slot && self.carried(id))
            .map(|(&id, weapon)| (weapon.position, id))
            .collect();
        ids.sort_unstable();
        ids.into_iter().map(|(_, id)| id).collect()
    }

    fn take(&self, id: u8) -> Option<String> {
        self.list.get(&id).map(|weapon| weapon.name.clone())
    }

    /// A slot key, `slot` counted from 0. With `fast` (`hud_fastswitch`) a
    /// slot of one weapon is taken at once.
    pub fn press_slot(&mut self, slot: u8, ammo: &[u8], fast: bool) -> Press {
        if slot >= SLOTS || self.owned & !(1 << 31) == 0 {
            return Press::default();
        }
        let column: Vec<u8> = self
            .column(slot)
            .into_iter()
            .filter(|&id| self.usable(id, ammo))
            .collect();
        let selected = self
            .open
            .filter(|open| open.slot == slot)
            .and_then(|open| open.id);
        if selected.is_none() && fast {
            if let [only] = column[..] {
                self.open = None;
                return Press {
                    command: self.take(only),
                    sound: Some(SOUND_OPEN),
                };
            }
            if column.is_empty() {
                self.open = None;
                return Press::default();
            }
        }
        let after = selected.and_then(|id| column.iter().position(|&other| other == id));
        let id = match after {
            Some(index) => column.get((index + 1) % column.len()),
            None => column.first(),
        }
        .copied();
        self.open = Some(Selection { slot, id });
        Press {
            command: None,
            sound: Some(if selected.is_some() {
                SOUND_MOVE
            } else {
                SOUND_OPEN
            }),
        }
    }

    /// `invnext` and `invprev`: through every slot, round and round.
    pub fn step(&mut self, next: bool, ammo: &[u8]) {
        let order: Vec<u8> = (0..SLOTS).flat_map(|slot| self.column(slot)).collect();
        let from = self.open.and_then(|open| open.id).unwrap_or(self.current);
        let start = order.iter().position(|&id| id == from);
        let count = order.len();
        let found = (1..=count)
            .map(|step| {
                let step = if next { step } else { count - step };
                let start = start.unwrap_or(if next { count - 1 } else { 0 });
                order[(start + step) % count]
            })
            .find(|&id| self.usable(id, ammo));
        self.open = found.and_then(|id| {
            let slot = self.list.get(&id)?.slot;
            Some(Selection { slot, id: Some(id) })
        });
    }

    /// The fire button while the menu is up: the choice is taken.
    pub fn confirm(&mut self) -> Press {
        let Some(open) = self.open.take() else {
            return Press::default();
        };
        Press {
            command: open
                .id
                .filter(|&id| self.carried(id))
                .and_then(|id| self.take(id)),
            sound: Some(SOUND_SELECT),
        }
    }

    pub fn cancel(&mut self) -> Press {
        Press {
            command: None,
            sound: self.open.take().map(|_| SOUND_CLOSE),
        }
    }

    /// Draws the menu with its left edge at `left`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        sprites: &HudSprites,
        left: f32,
        scale: f32,
        color: [f32; 4],
        ammo: &[u8],
        rects: &mut Vec<HudRect>,
    ) {
        let Some(open) = self.open else {
            return;
        };
        let shade = |amount: f32| {
            [
                color[0] * amount,
                color[1] * amount,
                color[2] * amount,
                color[3],
            ]
        };
        let red = |alpha: f32| [1.0, 16.0 / 255.0, 16.0 / 255.0, alpha];
        let bucket = sprites.size_of("bucket1").map_or(20.0, |size| size[0]) * scale;
        let gap = GAP * scale;
        let top = 10.0 * scale;
        let mut x = left;
        for slot in 0..SLOTS {
            let column = self.column(slot);
            let chosen = slot == open.slot && open.id.is_some();
            // The chosen column is as wide as its pictures.
            let [width, height] = column
                .iter()
                .filter(|_| chosen)
                .find_map(|id| self.picture(sprites, "weapon", *id))
                .map_or([bucket; 2], |(_, size)| [size[0] * scale, size[1] * scale]);
            let number = format!("bucket{}", slot + 1);
            let brightness = if chosen { 1.0 } else { 192.0 / 255.0 };
            rects.extend(sprites.blit(&number, [x, top], scale, shade(brightness)));
            let mut y = top + bucket + gap;
            for id in column {
                let usable = self.usable(id, ammo);
                if !chosen {
                    let fill = if usable {
                        [color[0], color[1], color[2], 128.0 / 255.0]
                    } else {
                        red(96.0 / 255.0)
                    };
                    let mut rect = HudRect::solid([x, y], [x + bucket, y + bucket], fill);
                    rect.additive = true;
                    rects.push(rect);
                    y += bucket + gap;
                    continue;
                }
                let selected = open.id == Some(id);
                let (kind, tint) = if selected {
                    ("weapon_s", shade(1.0))
                } else if usable {
                    ("weapon", shade(192.0 / 255.0))
                } else {
                    ("weapon", red(128.0 / 255.0))
                };
                if let Some((name, _)) = self
                    .picture(sprites, kind, id)
                    .or_else(|| self.picture(sprites, "weapon", id))
                {
                    rects.extend(sprites.blit(&name, [x, y], scale, tint));
                }
                if selected {
                    rects.extend(sprites.blit("selection", [x, y], scale, shade(1.0)));
                }
                self.ammo_bar(id, ammo, [x + 10.0 * scale, y], scale, color, rects);
                y += height + gap;
            }
            x += width + gap;
        }
    }

    fn picture(&self, sprites: &HudSprites, kind: &str, id: u8) -> Option<(String, [f32; 2])> {
        let name = format!("{kind}_{}", sprite_key(&self.list.get(&id)?.name));
        sprites.size_of(&name).map(|size| (name, size))
    }

    /// How much of the reserve is left, in green.
    fn ammo_bar(
        &self,
        id: u8,
        ammo: &[u8],
        [x, y]: [f32; 2],
        scale: f32,
        color: [f32; 4],
        rects: &mut Vec<HudRect>,
    ) {
        let Some(weapon) = self.list.get(&id) else {
            return;
        };
        let (Some(ammo_type), Some(max)) = (weapon.ammo_type, weapon.max_ammo) else {
            return;
        };
        let count = ammo.get(usize::from(ammo_type)).copied().unwrap_or(0);
        if count == 0 || max == 0 {
            return;
        }
        let (width, height) = (20.0 * scale, 4.0 * scale);
        let full = (width * f32::from(count) / f32::from(max)).clamp(1.0, width);
        let green = [0.0, 160.0 / 255.0, 0.0, 1.0];
        rects.push(HudRect::solid([x, y], [x + full, y + height], green));
        if full < width {
            let rest = [color[0], color[1], color[2], 128.0 / 255.0];
            rects.push(HudRect::solid([x + full, y], [x + width, y + height], rest));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn weapon(name: &str, slot: u8, position: u8, ammo: Option<u8>) -> WeaponSlot {
        WeaponSlot {
            name: name.into(),
            slot,
            position,
            ammo_type: ammo,
            max_ammo: ammo.map(|_| 1),
            flags: 0,
        }
    }

    fn grenades() -> WeaponMenu {
        let mut menu = WeaponMenu::default();
        menu.register(29, weapon("weapon_knife", 2, 1, None));
        menu.register(4, weapon("weapon_hegrenade", 3, 1, Some(1)));
        menu.register(9, weapon("i18/smoke/weapon_smoke", 3, 3, Some(2)));
        menu.register(2, weapon("i18/healthnade/weapon_healthnade", 3, 4, Some(3)));
        menu.set_owned(1 << 29 | 1 << 4 | 1 << 9 | 1 << 2, true);
        menu.current_weapon(1, 29, -1);
        menu
    }

    const AMMO: [u8; 4] = [0, 1, 1, 1];

    #[test]
    fn a_slot_key_walks_its_column_and_fire_takes_the_choice() {
        let mut menu = grenades();
        assert_eq!(menu.press_slot(3, &AMMO, false).sound, Some(SOUND_OPEN));
        assert_eq!(menu.press_slot(3, &AMMO, false).sound, Some(SOUND_MOVE));
        let press = menu.confirm();
        assert_eq!(press.command.as_deref(), Some("i18/smoke/weapon_smoke"));
        assert!(!menu.is_open());
    }

    #[test]
    fn the_wheel_goes_on_from_the_weapon_in_hand_and_skips_the_empty() {
        let mut menu = grenades();
        menu.current_weapon(0, 4, 0);
        let ammo = [0, 0, 1, 1];
        menu.step(true, &ammo);
        assert_eq!(
            menu.confirm().command.as_deref(),
            Some("i18/smoke/weapon_smoke")
        );
        menu.step(false, &ammo);
        assert_eq!(
            menu.confirm().command.as_deref(),
            Some("i18/healthnade/weapon_healthnade")
        );
    }

    #[test]
    fn fast_switching_takes_a_lone_weapon_at_once() {
        let mut menu = grenades();
        let press = menu.press_slot(2, &AMMO, true);
        assert_eq!(press.command.as_deref(), Some("weapon_knife"));
        assert!(!menu.is_open());
        assert_eq!(menu.press_slot(3, &AMMO, true).command, None);
        assert!(menu.is_open());
        menu.set_owned(1 << 29, false);
        assert!(!menu.is_open());
    }
}
