//! Load Valve localization token files (English base, Russian overrides).

use gui::{keyvalues::Value, scheme::Localization};

use crate::game_files::GameFiles;

const TOKEN_FILES: &[&str] = &[
    "cstrike_english.txt",
    "gameui_english.txt",
    "valve_english.txt",
    "vgui_english.txt",
    "cstrike_russian.txt",
    "gameui_russian.txt",
    "valve_russian.txt",
    "vgui_russian.txt",
    "platform_russian.txt",
];

fn load_named(files: &GameFiles, name: &str) -> Option<Value> {
    let relative = format!("resource/{name}");
    let path = files
        .find(&relative)
        .or_else(|| files.platform_resource(&relative))
        .or_else(|| files.platform_resource(name))
        .or_else(|| files.find(name))?;
    gui::keyvalues::load(&path, &["LINUX", "POSIX"]).ok()
}

fn read_token_text(path: &std::path::Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.starts_with(&[0xFF, 0xFE])
        || bytes
            .chunks_exact(2)
            .take(32)
            .filter(|chunk| chunk[1] == 0 && chunk[0] != 0)
            .count()
            > 8
    {
        let words: Vec<_> = bytes
            .chunks_exact(2)
            .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
            .collect();
        Some(String::from_utf16_lossy(&words))
    } else {
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }
}

/// English first, then Russian (and other later files) so Cyrillic tokens win.
pub fn load_game_tokens(files: &GameFiles) -> Localization {
    let mut language = Localization::default();
    for name in TOKEN_FILES {
        if let Some(value) = load_named(files, name) {
            language.import(&value);
        }
    }
    language
}

/// Merge token files into a HUD `#Token` map with original key casing.
pub fn load_titles(files: &GameFiles, titles: &mut std::collections::HashMap<String, String>) {
    for name in TOKEN_FILES {
        let relative = format!("resource/{name}");
        let Some(path) = files
            .find(&relative)
            .or_else(|| files.platform_resource(&relative))
            .or_else(|| files.platform_resource(name))
        else {
            continue;
        };
        let Some(text) = read_token_text(&path) else {
            continue;
        };
        for line in text.lines() {
            let mut parts = line.trim_start().split('"');
            if let (Some(""), Some(key), Some(_), Some(value)) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            {
                titles.insert(key.to_owned(), value.replace(r"\n", "\n"));
            }
        }
    }
}
