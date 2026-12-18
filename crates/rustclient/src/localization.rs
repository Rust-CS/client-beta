//! Valve tokens shared by GameUI, keyboard settings, and HUD messages.

use gui::{keyvalues::Value, scheme::Localization};
use i18n::Catalog;

use crate::game_files::GameFiles;

const TOKEN_GROUPS: &[&str] = &["cstrike", "gameui", "valve", "vgui", "platform"];

fn load_named(files: &GameFiles, name: &str) -> Option<Value> {
    let relative = format!("resource/{name}");
    let path = files
        .find(&relative)
        .or_else(|| files.platform_resource(&relative))
        .or_else(|| files.platform_resource(name))
        .or_else(|| files.find(name))?;
    gui::keyvalues::load(&path, &["LINUX", "POSIX"]).ok()
}

fn load_language_tokens(files: &GameFiles, language: &str, mut insert: impl FnMut(&str, &str)) {
    for group in TOKEN_GROUPS {
        if let Some(resource) = load_named(files, &format!("{group}_{language}.txt"))
            && let Some(tokens) = resource.root().get("Tokens")
        {
            for (key, value) in tokens.entries() {
                if let Some(text) = value.as_text() {
                    insert(key, text);
                }
            }
        }
    }
}

fn for_each_token(
    files: &GameFiles,
    catalog: &Catalog,
    menu_fallback: bool,
    mut insert: impl FnMut(&str, &str),
) {
    load_language_tokens(files, "english", &mut insert);
    if menu_fallback && catalog.code() != "en" {
        use i18n::Key;
        for (token, key) in [
            ("ResumeGame", Key::MenuResumeGame),
            ("Disconnect", Key::MenuDisconnect),
            ("PlayerList", Key::MenuPlayerList),
            ("NewGame", Key::MenuNewGame),
            ("FindServers", Key::MenuFindServers),
            ("Options", Key::MenuOptions),
            ("Quit", Key::MenuQuit),
        ] {
            insert(&format!("GameUI_GameMenu_{token}"), catalog.t(key));
        }
    }
    load_translated_layer(files, catalog, &mut insert);
}

fn load_translated_layer(files: &GameFiles, catalog: &Catalog, mut insert: impl FnMut(&str, &str)) {
    if catalog.valve_lang() != "english" {
        load_language_tokens(files, catalog.valve_lang(), &mut insert);
    }
    for (key, text) in catalog.valve_overrides() {
        insert(key, text);
    }
}

pub fn load_translated_tokens(files: &GameFiles, catalog: &Catalog) -> Localization {
    let mut language = Localization::default();
    load_translated_layer(files, catalog, |key, text| language.insert(key, text));
    language
}

pub fn load_game_tokens(files: &GameFiles, catalog: &Catalog) -> Localization {
    let mut language = Localization::default();
    for_each_token(files, catalog, false, |key, value| {
        language.insert(key, value)
    });
    language.insert(
        "RustClient_MotdFallback",
        catalog.t(i18n::Key::HudWelcomePressOkToContinue),
    );
    language.insert(
        "RustClient_MotdLoadFailed",
        catalog.t(i18n::Key::HudMotdLoadFailed),
    );
    for (name, key) in [
        ("RustClient_MotdBack", i18n::Key::HudMotdBack),
        ("RustClient_MotdForward", i18n::Key::HudMotdForward),
        ("RustClient_MotdReload", i18n::Key::HudMotdReload),
        ("RustClient_MotdStop", i18n::Key::HudMotdStop),
        ("RustClient_MotdCopyUrl", i18n::Key::HudMotdCopyUrl),
    ] {
        language.insert(name, catalog.t(key));
    }
    language.insert(
        "RustClient_MotdBrowserOff",
        catalog.t(i18n::Key::HudMotdBrowserOff),
    );
    language.insert(
        "RustClient_MotdNoBrowser",
        catalog.t(i18n::Key::HudMotdNoBrowser),
    );
    language
}

pub fn load_menu_tokens(files: &GameFiles, catalog: &Catalog) -> Localization {
    let mut language = Localization::default();
    for_each_token(files, catalog, true, |key, value| {
        language.insert(key, value)
    });
    language
}

pub fn load_titles(
    files: &GameFiles,
    catalog: &Catalog,
    titles: &mut std::collections::HashMap<String, String>,
) {
    for_each_token(files, catalog, false, |key, value| {
        titles.insert(
            key.trim_start_matches('#').to_ascii_lowercase(),
            value.replace(r"\n", "\n"),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn game_ui_and_hud_use_the_same_valve_layers() {
        let root = std::env::temp_dir().join(format!("rustclient-tokens-{}", std::process::id()));
        let game_dir = root.join("cstrike");
        let resources = game_dir.join("resource");
        let locales = root.join("locales");
        fs::create_dir_all(&resources).unwrap();
        fs::create_dir_all(&locales).unwrap();
        fs::write(
            resources.join("cstrike_english.txt"),
            r#"lang { Tokens { EnglishOnly "Fallback" Translated "English" Overridden "Base" } }"#,
        )
        .unwrap();
        let russian: Vec<_> = r#"lang { Tokens { translated "Перевод" Overridden "Русский" } }"#
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        fs::write(resources.join("cstrike_russian.txt"), russian).unwrap();
        fs::write(
            locales.join("ru.toml"),
            "[valve_overrides]\nOVERRIDDEN = \"Из TOML\"",
        )
        .unwrap();

        let files = GameFiles::for_game_dir(&game_dir);
        let i18n = i18n::I18n::load_from_config_dir("ru", Some(&root));
        let catalog = i18n.active();
        let game_ui = load_game_tokens(&files, catalog);
        let mut titles = std::collections::HashMap::new();
        load_titles(&files, catalog, &mut titles);
        for (key, expected) in [
            ("englishonly", "Fallback"),
            ("translated", "Перевод"),
            ("overridden", "Из TOML"),
        ] {
            assert_eq!(game_ui.resolve(&format!("#{key}")), expected);
            assert_eq!(titles[key], expected);
        }
        fs::remove_dir_all(root).unwrap();
    }
}
