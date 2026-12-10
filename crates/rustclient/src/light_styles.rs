use bsp::Entity;

use crate::c_parse::atoi;

pub const STYLE_COUNT: usize = 128;
/// Letters advance ten times a second.
const FRAMES_PER_SECOND: f32 = 10.0;
/// Styles from here up belong to switchable lights; the map compiler hands
/// them out to `light` entities that have a `targetname`.
const FIRST_SWITCHABLE: usize = 32;
const START_OFF: u32 = 1;
/// An empty or never set style lights its samples as they are.
const UNSET_VALUE: u32 = 256;

/// The patterns the game library sets when the world spawns, for the styles
/// it does not leave to light entities.
const WORLD_PATTERNS: [(usize, &str); 14] = [
    (0, "m"),
    (1, "mmnmmommommnonmmonqnmmo"),
    (2, "abcdefghijklmnopqrstuvwxyzyxwvutsrqponmlkjihgfedcba"),
    (3, "mmmmmaaaaammmmmaaaaaabcdefgabcdefg"),
    (4, "mamamamamama"),
    (5, "jklmnopqrstuvwxyzyxwvutsrqponmlkj"),
    (6, "nmonqnmomnmomomno"),
    (7, "mmmaaaabcdefgmmmmaaaammmaamm"),
    (8, "mmmaaammmaaammmabcdefaaaammmmabcdefmmmaaaa"),
    (9, "aaaaaaaazzzzzzzz"),
    (10, "mmamammmmammamamaaamammma"),
    (11, "abcdefghijklmnopqrrqponmlkjihgfedcba"),
    (12, "mmnnmmnnnmmnn"),
    (63, "a"),
];

/// The brightness pattern of every light style.
pub struct LightStyles {
    patterns: [Vec<u8>; STYLE_COUNT],
}

impl LightStyles {
    /// The styles as they stand right after the map loads: the world's
    /// presets plus every switchable light in its initial state, following
    /// ReGameDLL's `CLight::Spawn`. Lights spawn in entity order, so the last
    /// light of a style decides it.
    pub fn for_map(entities: &[Entity]) -> Self {
        let mut patterns: [Vec<u8>; STYLE_COUNT] = std::array::from_fn(|_| Vec::new());
        for (style, pattern) in WORLD_PATTERNS {
            patterns[style] = pattern.as_bytes().to_vec();
        }

        for entity in entities {
            let is_light = matches!(
                entity.class_name(),
                Some("light" | "light_spot" | "light_environment")
            );
            // A light without a name can never be switched, so the game
            // removes it on spawn without touching its style.
            let has_name = entity
                .get("targetname")
                .is_some_and(|name| !name.is_empty());
            if !is_light || !has_name {
                continue;
            }

            let Ok(style) = usize::try_from(atoi(entity.get("style").unwrap_or(""))) else {
                continue;
            };
            if !(FIRST_SWITCHABLE..STYLE_COUNT).contains(&style) {
                continue;
            }

            let flags = atoi(entity.get("spawnflags").unwrap_or("")) as u32;
            // A present but empty pattern still counts as set and makes an
            // empty style.
            let pattern = if flags & START_OFF != 0 {
                "a"
            } else {
                entity.get("pattern").unwrap_or("m")
            };

            patterns[style] = pattern.as_bytes().to_vec();
        }

        LightStyles { patterns }
    }

    /// Gives `style` a new pattern, as a server's light style message does;
    /// an empty one unsets it.
    pub fn set(&mut self, style: usize, pattern: &str) {
        if let Some(slot) = self.patterns.get_mut(style) {
            *slot = pattern.as_bytes().to_vec();
        }
    }

    /// What each style multiplies its lightmap samples by at `seconds` since
    /// the map started, in 256ths.
    pub fn values(&self, seconds: f32) -> [u32; STYLE_COUNT] {
        let frame = (seconds * FRAMES_PER_SECOND) as usize;

        std::array::from_fn(|style| {
            let pattern = &self.patterns[style];
            if pattern.is_empty() {
                return UNSET_VALUE;
            }

            letter_value(pattern[frame % pattern.len()])
        })
    }
}

/// `a` is dark, `m` is normal, `z` is double: 22 per letter.
fn letter_value(letter: u8) -> u32 {
    u32::from(letter.saturating_sub(b'a')) * 22
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(pairs: &[(&str, &str)]) -> Entity {
        Entity {
            pairs: pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        }
    }

    #[test]
    fn a_server_pattern_replaces_the_spawn_one() {
        let mut styles = LightStyles::for_map(&[]);
        styles.set(32, "az");
        styles.set(0, "");

        let values = styles.values(0.15);
        assert_eq!(values[32], letter_value(b'z'));
        assert_eq!(values[0], UNSET_VALUE);
    }

    #[test]
    fn letters_scale_by_22() {
        assert_eq!(letter_value(b'a'), 0);
        assert_eq!(letter_value(b'm'), 264);
        assert_eq!(letter_value(b'z'), 550);
    }

    #[test]
    fn patterns_advance_ten_times_a_second() {
        let styles = LightStyles::for_map(&[]);

        // Style 4 is "mamamamamama".
        assert_eq!(styles.values(0.0)[4], letter_value(b'm'));
        assert_eq!(styles.values(0.15)[4], letter_value(b'a'));
        assert_eq!(styles.values(0.25)[4], letter_value(b'm'));
    }

    fn named(class_name: &str, style: &str, extra: &[(&str, &str)]) -> Entity {
        let mut entity = light(&[
            ("classname", class_name),
            ("targetname", "lamp"),
            ("style", style),
        ]);
        entity.pairs.extend(
            extra
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        );
        entity
    }

    #[test]
    fn switchable_lights_follow_their_flags() {
        let entities = [
            named("light", "32", &[]),
            named("light", "33", &[("spawnflags", "1")]),
            named("light_spot", "34", &[("pattern", "z")]),
            named("info_target", "35", &[("pattern", "z")]),
            light(&[("classname", "light"), ("style", "36"), ("pattern", "z")]),
            named("light_environment", "37x", &[("pattern", "b")]),
            named("light", "38", &[("pattern", "")]),
        ];

        let values = LightStyles::for_map(&entities).values(0.0);

        assert_eq!(values[32], letter_value(b'm'));
        assert_eq!(values[33], 0);
        assert_eq!(values[34], letter_value(b'z'));
        // Not a light, and a light without a name: the style stays unset.
        assert_eq!(values[35], UNSET_VALUE);
        assert_eq!(values[36], UNSET_VALUE);
        // atoi reads "37x" as 37.
        assert_eq!(values[37], letter_value(b'b'));
        assert_eq!(values[38], UNSET_VALUE);
    }

    #[test]
    fn last_light_of_a_style_wins() {
        let entities = [
            named("light", "33", &[("spawnflags", "1")]),
            named("light", "33", &[]),
        ];

        let values = LightStyles::for_map(&entities).values(0.0);

        assert_eq!(values[33], letter_value(b'm'));
    }
}
