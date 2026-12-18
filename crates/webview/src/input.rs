//! Keyboard input, described the way the DOM names keys.

use serde_json::{Value, json};

/// One key press or release.
#[derive(Clone, Debug, Default)]
pub struct Key {
    pub pressed: bool,
    pub repeat: bool,
    /// `KeyboardEvent.key`: the character, or a name such as `Enter`.
    pub key: String,
    /// `KeyboardEvent.code`: the physical key, such as `KeyA`.
    pub code: String,
    /// What the press types.
    pub text: Option<String>,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
}

/// The parameters of `Input.dispatchKeyEvent`.
pub fn key_event(key: &Key) -> Value {
    // A shortcut types nothing, and only Enter types a control character.
    let text = key.text.as_deref().filter(|text| {
        key.pressed
            && !(key.ctrl || key.alt || key.meta)
            && (*text == "\r" || !text.contains(char::is_control))
    });
    let kind = match (key.pressed, text) {
        (false, _) => "keyUp",
        (true, Some(_)) => "keyDown",
        (true, None) => "rawKeyDown",
    };
    let modifiers = u8::from(key.alt)
        | u8::from(key.ctrl) << 1
        | u8::from(key.meta) << 2
        | u8::from(key.shift) << 3;
    let mut event = json!({
        "type": kind,
        "key": key.key,
        "code": key.code,
        "windowsVirtualKeyCode": virtual_key(&key.code),
        "modifiers": modifiers,
        "autoRepeat": key.repeat,
    });
    if let Some(text) = text {
        event["text"] = json!(text);
    }
    event
}

/// The Windows key code of a physical key, which the browser uses for editing
/// and shortcuts whatever the layout types.
fn virtual_key(code: &str) -> u32 {
    let single = |prefix: &str| {
        let rest = code.strip_prefix(prefix)?;
        (rest.len() == 1).then(|| u32::from(rest.as_bytes()[0]))
    };
    if let Some(letter) = single("Key") {
        return letter;
    }
    if let Some(digit) = single("Digit") {
        return digit;
    }
    if let Some(digit) = single("Numpad") {
        return digit + 48;
    }
    if let Some(number @ 1..=12) = code.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
        return 111 + number;
    }
    match code {
        "Backspace" => 8,
        "Tab" => 9,
        "Enter" | "NumpadEnter" => 13,
        "ShiftLeft" | "ShiftRight" => 16,
        "ControlLeft" | "ControlRight" => 17,
        "AltLeft" | "AltRight" => 18,
        "Escape" => 27,
        "Space" => 32,
        "PageUp" => 33,
        "PageDown" => 34,
        "End" => 35,
        "Home" => 36,
        "ArrowLeft" => 37,
        "ArrowUp" => 38,
        "ArrowRight" => 39,
        "ArrowDown" => 40,
        "Insert" => 45,
        "Delete" => 46,
        "Semicolon" => 186,
        "Equal" => 187,
        "Comma" => 188,
        "Minus" => 189,
        "Period" => 190,
        "Slash" => 191,
        "Backquote" => 192,
        "BracketLeft" => 219,
        "Backslash" => 220,
        "BracketRight" => 221,
        "Quote" => 222,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_keep_their_physical_key_and_type_nothing() {
        let event = key_event(&Key {
            pressed: true,
            key: "ф".into(),
            code: "KeyA".into(),
            text: Some("ф".into()),
            ctrl: true,
            ..Key::default()
        });
        assert_eq!(event["type"], "rawKeyDown");
        assert_eq!(event["windowsVirtualKeyCode"], 65);
        assert_eq!(event["modifiers"], 2);
        assert_eq!(event.get("text"), None);
        assert_eq!(virtual_key("Digit7"), 55);
        assert_eq!(virtual_key("Numpad7"), 103);
        assert_eq!(virtual_key("F12"), 123);
    }
}
