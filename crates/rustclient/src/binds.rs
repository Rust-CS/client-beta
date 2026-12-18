//! Key chords such as `lctrl+r`: names, matching and the held actions.
//!
//! A chord is written `held+held+trigger`. Keys inside use lowercased winit
//! names (`keyr`, `controlleft`); `ctrl`, `shift` and `alt` mean either side.

use std::collections::{BTreeSet, HashMap};

/// Config-file spelling and the internal name, one pair per key that differs.
const NAMES: &[(&str, &str)] = &[
    ("lctrl", "controlleft"),
    ("rctrl", "controlright"),
    ("lshift", "shiftleft"),
    ("rshift", "shiftright"),
    ("lalt", "altleft"),
    ("ralt", "altright"),
    ("uparrow", "arrowup"),
    ("downarrow", "arrowdown"),
    ("leftarrow", "arrowleft"),
    ("rightarrow", "arrowright"),
    ("mwheelup", "wheelup"),
    ("mwheeldown", "wheeldown"),
    ("pgup", "pageup"),
    ("pgdn", "pagedown"),
    ("ins", "insert"),
    ("del", "delete"),
    ("esc", "escape"),
    ("`", "backquote"),
    ("'", "quote"),
    ("/", "slash"),
    (";", "semicolon"),
    (",", "comma"),
    (".", "period"),
    ("[", "bracketleft"),
    ("]", "bracketright"),
    ("\\", "backslash"),
    ("-", "minus"),
    ("=", "equal"),
];

fn internal_key(key: &str) -> String {
    let key = key.trim().to_ascii_lowercase();
    if let Some((_, name)) = NAMES.iter().find(|(file, _)| *file == key) {
        return (*name).into();
    }
    match key.as_str() {
        "~" => "backquote".into(),
        "control" => "ctrl".into(),
        _ if key.len() == 1 && key.as_bytes()[0].is_ascii_alphabetic() => format!("key{key}"),
        _ if key.len() == 1 && key.as_bytes()[0].is_ascii_digit() => format!("digit{key}"),
        _ => key,
    }
}

fn file_key(key: &str) -> &str {
    if let Some((file, _)) = NAMES.iter().find(|(_, name)| *name == key) {
        return file;
    }
    key.strip_prefix("key")
        .or_else(|| key.strip_prefix("digit"))
        .filter(|rest| rest.len() == 1)
        .unwrap_or(key)
}

/// The canonical internal form of any spelling: held keys sorted, trigger last.
pub fn normalize(chord: &str) -> String {
    let mut keys: Vec<String> = chord.split('+').map(internal_key).collect();
    if keys.iter().any(String::is_empty) {
        return internal_key(chord);
    }
    let trigger = keys.pop().unwrap_or_default();
    keys.sort();
    keys.dedup();
    keys.retain(|key| *key != trigger);
    keys.push(trigger);
    keys.join("+")
}

/// The spelling written to the config file.
pub fn file_name(chord: &str) -> String {
    chord.split('+').map(file_key).collect::<Vec<_>>().join("+")
}

fn key_label(key: &str) -> String {
    let named = match key {
        "arrowup" => "Up",
        "arrowdown" => "Down",
        "arrowleft" => "Left",
        "arrowright" => "Right",
        "wheelup" => "Wheel Up",
        "wheeldown" => "Wheel Down",
        "space" => "Space",
        "ctrl" => "Ctrl",
        "shift" => "Shift",
        "alt" => "Alt",
        "shiftleft" => "Left Shift",
        "shiftright" => "Right Shift",
        "controlleft" => "Left Ctrl",
        "controlright" => "Right Ctrl",
        "altleft" => "Left Alt",
        "altright" => "Right Alt",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "quote" => "'",
        "slash" => "/",
        "semicolon" => ";",
        "comma" => ",",
        "period" => ".",
        "bracketleft" => "[",
        "bracketright" => "]",
        "backslash" => "\\",
        "minus" => "-",
        "equal" => "=",
        "tab" => "Tab",
        "enter" => "Enter",
        "escape" => "Escape",
        "end" => "End",
        "home" => "Home",
        "insert" => "Insert",
        "delete" => "Delete",
        "backquote" => "`",
        key => return file_key(key).to_ascii_uppercase(),
    };
    named.into()
}

/// What the Keyboard page shows, such as `Left Ctrl + R`.
pub fn label(chord: &str) -> String {
    chord
        .split('+')
        .map(key_label)
        .collect::<Vec<_>>()
        .join(" + ")
}

/// Whether a physical key satisfies one part of a chord.
pub fn covers(part: &str, key: &str) -> bool {
    part == key
        || matches!(
            (part, key),
            ("ctrl", "controlleft" | "controlright")
                | ("shift", "shiftleft" | "shiftright")
                | ("alt", "altleft" | "altright")
        )
}

/// The bind that pressing `key` runs while `down` is held. Longer chords beat
/// shorter ones, then an exact side beats `ctrl`/`shift`/`alt`.
pub fn resolve<'a>(
    binds: &'a [(String, String)],
    key: &str,
    down: &BTreeSet<String>,
) -> Option<&'a (String, String)> {
    binds
        .iter()
        .filter_map(|bind| {
            let mut parts = bind.0.split('+').rev();
            let trigger = parts.next()?;
            if !covers(trigger, key) {
                return None;
            }
            let (mut count, mut exact) = (0, usize::from(trigger == key));
            for part in parts {
                let held = down.iter().find(|k| *k != key && covers(part, k))?;
                count += 1;
                exact += usize::from(held == part);
            }
            Some(((count, exact), bind))
        })
        .max_by_key(|(score, _)| *score)
        .map(|(_, bind)| bind)
}

/// The commands of a bind: parted at `;`, except inside quotes.
pub fn commands(action: &str) -> impl Iterator<Item = &str> {
    let mut quoted = false;
    action
        .split(move |ch| {
            quoted ^= ch == '"';
            ch == ';' && !quoted
        })
        .map(str::trim)
        .filter(|command| !command.is_empty())
}

/// The keys physically down and the held actions they started.
#[derive(Default)]
pub struct Keys {
    down: BTreeSet<String>,
    /// Trigger key to its chord and the bind's commands.
    held: HashMap<String, (String, String)>,
}

impl Keys {
    /// Records a press and returns the bind it runs, if any. The caller calls
    /// `hold` for actions that last as long as the keys do.
    pub fn press(&mut self, key: &str, binds: &[(String, String)]) -> Option<(String, String)> {
        let key = key.to_ascii_lowercase();
        let bind = resolve(binds, &key, &self.down).cloned();
        self.down.insert(key);
        bind
    }

    pub fn hold(&mut self, key: &str, chord: String, command: String) {
        self.held.insert(key.to_ascii_lowercase(), (chord, command));
    }

    /// Releasing any key of a chord ends it. Returns the ended binds.
    pub fn release(&mut self, key: &str) -> Vec<String> {
        let key = key.to_ascii_lowercase();
        self.down.remove(&key);
        let ended: Vec<String> = self
            .held
            .iter()
            .filter(|(trigger, (chord, _))| {
                **trigger == key || chord.split('+').rev().skip(1).any(|p| covers(p, &key))
            })
            .map(|(trigger, _)| trigger.clone())
            .collect();
        ended
            .iter()
            .filter_map(|trigger| self.held.remove(trigger))
            .map(|(_, command)| command)
            .collect()
    }

    pub fn held(&self, command: &str) -> bool {
        self.held
            .values()
            .any(|(_, held)| commands(held).any(|held| held == command))
    }

    /// Lets go of everything. Returns the ended binds.
    pub fn clear(&mut self) -> Vec<String> {
        self.down.clear();
        self.held.drain().map(|(_, (_, command))| command).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binds(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(chord, command)| (normalize(chord), (*command).into()))
            .collect()
    }

    fn press(keys: &mut Keys, binds: &[(String, String)], key: &str) -> Option<String> {
        let (chord, command) = keys.press(key, binds)?;
        keys.hold(key, chord, command.clone());
        Some(command)
    }

    #[test]
    fn spellings_round_trip() {
        for chord in [
            "r",
            "ctrl+r",
            "lctrl+rshift+1",
            "mouse4+mwheelup",
            "uparrow",
        ] {
            assert_eq!(file_name(&normalize(chord)), chord);
        }
        assert_eq!(normalize("R+CTRL"), "keyr+ctrl");
        assert_eq!(label(&normalize("lctrl+r")), "Left Ctrl + R");
    }

    #[test]
    fn a_chord_replaces_only_its_trigger_and_order_matters() {
        let binds = binds(&[("ctrl", "+duck"), ("r", "+reload"), ("ctrl+r", "drop")]);
        let mut keys = Keys::default();
        assert_eq!(press(&mut keys, &binds, "controlleft").unwrap(), "+duck");
        assert_eq!(press(&mut keys, &binds, "keyr").unwrap(), "drop");
        assert!(keys.held("+duck") && !keys.held("+reload"));
        keys.clear();
        assert_eq!(press(&mut keys, &binds, "keyr").unwrap(), "+reload");
        assert_eq!(press(&mut keys, &binds, "controlleft").unwrap(), "+duck");
    }

    #[test]
    fn releasing_either_key_ends_the_chord() {
        let binds = binds(&[("ctrl", "+duck"), ("ctrl+e", "+use")]);
        let mut keys = Keys::default();
        press(&mut keys, &binds, "controlright");
        press(&mut keys, &binds, "keye");
        assert_eq!(keys.release("controlright").len(), 2);
        assert!(!keys.held("+use"));
    }

    #[test]
    fn a_bind_of_several_commands_holds_and_ends_all_of_them() {
        assert_eq!(
            commands(r#"+a; +b ;say "x;y";"#).collect::<Vec<_>>(),
            ["+a", "+b", r#"say "x;y""#]
        );
        let binds = binds(&[("c", "+jump;+duck")]);
        let mut keys = Keys::default();
        press(&mut keys, &binds, "keyc");
        assert!(keys.held("+jump") && keys.held("+duck"));
        assert_eq!(keys.release("keyc"), ["+jump;+duck"]);
        press(&mut keys, &binds, "keyc");
        assert_eq!(keys.clear(), ["+jump;+duck"]);
        assert!(!keys.held("+duck"));
    }

    #[test]
    fn sides_and_other_held_keys() {
        let binds = binds(&[
            ("ctrl", "any"),
            ("rctrl", "right"),
            ("r", "+reload"),
            ("lctrl+r", "left"),
            ("w+mouse1", "pair"),
        ]);
        let mut keys = Keys::default();
        assert_eq!(press(&mut keys, &binds, "controlright").unwrap(), "right");
        // The left-only chord does not fire for the right key.
        assert_eq!(press(&mut keys, &binds, "keyr").unwrap(), "+reload");
        keys.clear();
        assert_eq!(press(&mut keys, &binds, "controlleft").unwrap(), "any");
        assert_eq!(press(&mut keys, &binds, "keyr").unwrap(), "left");
        keys.clear();
        // An unrelated held key leaves single binds working.
        press(&mut keys, &binds, "keyw");
        assert_eq!(press(&mut keys, &binds, "keyr").unwrap(), "+reload");
        assert_eq!(press(&mut keys, &binds, "mouse1").unwrap(), "pair");
    }
}
