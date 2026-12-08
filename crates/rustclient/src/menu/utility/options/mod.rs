use super::*;
use crate::binds;

pub(super) const PAGES: &[&str] = &[
    "Multiplayer",
    "Keyboard",
    "Mouse",
    "Audio",
    "Video",
    "Voice",
];
/// Measured from retail Options tabs (Lock omitted).
pub(super) const TAB_WIDTHS: &[f32] = &[99.0, 88.0, 65.0, 64.0, 64.0, 64.0];
pub(super) const PAGE_MULTIPLAYER: usize = 0;
pub(super) const PAGE_KEYBOARD: usize = 1;
pub(super) const PAGE_MOUSE: usize = 2;
pub(super) const PAGE_AUDIO: usize = 3;
pub(super) const PAGE_VIDEO: usize = 4;
pub(super) const PAGE_VOICE: usize = 5;
pub(super) const OPTION_TABS: usize = 2800;
pub(super) const OPTION_TAB_LAST: usize = OPTION_TABS + PAGES.len() - 1;
pub(super) const CONTROLS: usize = 3000;
pub(super) const EDIT_KEY: usize = 2900;
pub(super) const ADD_KEY: usize = 2901;
/// The footer button; the selected row's "+" plate uses `ADD_KEY`.
pub(super) const ADD_KEY_BUTTON: usize = 2909;
/// One id per key plate on the Keyboard page (`CHIPS + n`).
pub(super) const CHIPS: usize = 2400;
pub(super) const CLEAR_KEY: usize = 2902;
pub(super) const DEFAULTS: usize = 2903;
pub(super) const NAME: usize = 2904;
pub(super) const ADVANCED: usize = 2908;
pub(super) const LOGO: usize = 2910;
pub(super) const LOGO_COLOR: usize = 2912;
pub(super) const CROSSHAIR_SIZE: usize = 2913;
pub(super) const CROSSHAIR_COLOR: usize = 2914;
pub(super) const CROSSHAIR_TRANS: usize = 2915;
pub(super) const MIC_TEST: usize = 2911;
pub(super) const SENSITIVITY_FIELD: usize = 2916;
/// The search box's name in `option_field`; not a setting.
pub(super) const SEARCH: &str = "_search";
pub(super) const COMBO_ITEMS: usize = 3100;
pub(super) const ADV_DRAG: usize = 3200;
pub(super) const ADV_CLOSE: usize = 3201;
pub(super) const ADV_OK: usize = 3202;
pub(super) const ADV_CANCEL: usize = 3203;
pub(super) const ADV_BODY: usize = 3204;
pub(super) const ADV_SCROLL: usize = 3205;
pub(super) const ADV_SCROLL_UP: usize = 3206;
pub(super) const ADV_SCROLL_DOWN: usize = 3207;
pub(super) const ADV_SCROLL_IDS: [usize; 3] = [ADV_SCROLL, ADV_SCROLL_UP, ADV_SCROLL_DOWN];
pub(super) const ADV_ROWS: usize = 3300;
pub(super) const KB_DEFAULTS_OK: usize = 3400;
pub(super) const KB_DEFAULTS_CANCEL: usize = 3401;
pub(super) const KB_DEFAULTS_BODY: usize = 3402;
pub(super) const KB_DEFAULTS_DRAG: usize = 3403;
pub(super) const KB_DEFAULTS_CLOSE: usize = 3404;

const GOLD: Color = [196, 181, 80, 255];
const GRAY: Color = [216, 216, 216, 255];
const MUTED: Color = [160, 170, 149, 255];
const DISABLED: Color = [117, 128, 111, 255];

#[derive(Clone, Copy)]
pub(super) enum Control {
    Toggle,
    Range(f32, f32, f32),
    Choice(&'static [&'static str]),
}

pub(super) struct OptionRow(
    pub &'static str,
    pub &'static str,
    pub &'static str,
    pub Control,
    /// When false the control is shown greyed out (no runtime effect).
    pub bool,
);
use Control::{Choice, Range, Toggle};

const fn row(key: &'static str, label: &'static str, tip: &'static str, kind: Control) -> OptionRow {
    OptionRow(key, label, tip, kind, true)
}
const fn row_off(
    key: &'static str,
    label: &'static str,
    tip: &'static str,
    kind: Control,
) -> OptionRow {
    OptionRow(key, label, tip, kind, false)
}

pub(super) const SPRAY_COLORS: &[&str] = &[
    "Orange", "Yellow", "Blue", "Ltblue", "Green", "Red", "Brown", "Ltgray", "Dkgray",
];
pub(super) const CROSSHAIR_SIZES: &[&str] = &["auto", "small", "medium", "large"];
pub(super) const CROSSHAIR_SIZE_LABELS: &[&str] = &["Auto-size", "Small", "Medium", "Large"];
pub(super) const CROSSHAIR_COLORS: &[&str] = &[
    "50 250 50",
    "250 50 50",
    "50 50 250",
    "250 250 50",
    "50 200 250",
];
pub(super) const CROSSHAIR_COLOR_LABELS: &[&str] = &["Green", "Red", "Blue", "Yellow", "Ltblue"];

const MOUSE: &[OptionRow] = &[
    row(
        "m_reverse",
        "Reverse mouse",
        "Reverse mouse up-down axis",
        Toggle,
    ),
    row("mlook", "Mouse look", "Use the mouse to look around", Toggle),
    row(
        "m_filter",
        "Mouse filter",
        "Smooth out mouse movement",
        Toggle,
    ),
    row_off("joystick", "Joystick", "Enable the joystick", Toggle),
    row_off(
        "jlook",
        "Joystick look",
        "Use the joystick to look around",
        Toggle,
    ),
    row_off(
        "sv_aim",
        "Auto-Aim",
        "Aims at enemies automatically.",
        Toggle,
    ),
    row(
        "m_rawinput",
        "Raw mouse input",
        "Directly access mouse data",
        Toggle,
    ),
    row(
        "sensitivity",
        "Mouse sensitivity",
        "",
        Range(0.2, 20.0, 0.05),
    ),
];
const AUDIO: &[OptionRow] = &[
    row("volume", "Sound effects volume", "SFX Slider", Range(0.0, 1.0, 0.01)),
    row("mp3volume", "MP3 volume", "MP3 Volume", Range(0.0, 1.0, 0.01)),
    row("hisound", "Sound quality", "Sound Quality", Choice(&["1", "0"])),
];
const VIDEO: &[OptionRow] = &[
    row_off(
        "vid_renderer",
        "Renderer",
        "Renderer",
        Choice(&["wgpu"]),
    ),
    row(
        "vid_resolution",
        "Resolution",
        "Resolution",
        Choice(&["auto"]), // real list comes from Utility::video_modes
    ),
    row(
        "vid_aspect",
        "Display Mode",
        "AspectRatio",
        Choice(&["4:3", "16:9"]),
    ),
    row("vid_windowed", "Run in a window", "Windowed", Toggle),
    row("vsync", "Wait for vertical sync", "VSync", Toggle),
    row_off(
        "cl_hdmodels",
        "Enable HD models if available",
        "HDModels",
        Toggle,
    ),
    row_off(
        "cl_allowdownload",
        "Allow custom addon content",
        "CustomAddons",
        Toggle,
    ),
    row(
        "gl_texture_filter",
        "Low video quality",
        "Helps with slower video cards.",
        Toggle,
    ),
    row("brightness", "Brightness", "Brightness", Range(0.0, 2.0, 0.05)),
    row("gamma", "Gamma", "Gamma", Range(1.0, 3.0, 0.05)),
];
const VOICE: &[OptionRow] = &[
    row(
        "voice_enable",
        "Enable voice in this game",
        "voice_modenable",
        Toggle,
    ),
    // Transmit has no separate gain path; only receive is mixed (voice_scale).
    row_off(
        "voice_volume",
        "Voice transmit volume",
        "VoiceVolume",
        Range(0.0, 1.0, 0.01),
    ),
    row(
        "voice_scale",
        "Voice receive volume",
        "VoiceReceive",
        Range(0.0, 1.0, 0.01),
    ),
    row_off("voice_boost", "Boost microphone gain", "MicBoost", Toggle),
];

/// Multiplayer Advanced rows. `enabled` marks runtime support.
pub(super) const ADVANCED_ROWS: &[OptionRow] = &[
    row_off(
        "cl_corpsestay",
        "Time before dead bodies disappear",
        "",
        Range(0.0, 600.0, 1.0),
    ),
    row_off(
        "mp_decals",
        "Multiplayer decal limit",
        "",
        Range(0.0, 4096.0, 1.0),
    ),
    row_off("max_shells", "Max shells", "", Range(0.0, 500.0, 1.0)),
    row_off(
        "max_smokepuffs",
        "Max smoke puffs",
        "",
        Range(0.0, 500.0, 1.0),
    ),
    row_off(
        "cl_smoke_quality",
        "Smoke Gas Grenade sprite quality",
        "",
        Choice(&["0", "1", "2"]),
    ),
    row(
        "cl_righthand",
        "Weapon alignment",
        "",
        Choice(&["0", "1"]),
    ),
    row_off(
        "cl_buymenu",
        "Buy menu type",
        "",
        Choice(&["0", "1"]),
    ),
    row(
        "cl_autowepswitch",
        "Automatically switch to picked up weapons",
        "",
        Toggle,
    ),
    row(
        "cl_minmodels",
        "Use minimum player models",
        "",
        Toggle,
    ),
    row_off("cl_centername", "Center player names", "", Toggle),
    row_off("cl_autohelp", "Auto-help", "", Toggle),
    row_off(
        "cl_endgamescreenshot",
        "Automatically take end-game screenshots",
        "",
        Toggle,
    ),
    row_off("cl_observercrosshair", "Observer crosshair", "", Toggle),
    row(
        "cl_radartype",
        "Radar type",
        "",
        Choice(&["0", "1"]),
    ),
    row(
        "hud_radar",
        "Show radar",
        "",
        Toggle,
    ),
    row(
        "cl_dynamiccrosshair",
        "Dynamic crosshair",
        "",
        Toggle,
    ),
];

pub(super) fn mouse_rows() -> &'static [OptionRow] {
    MOUSE
}
pub(super) fn audio_rows() -> &'static [OptionRow] {
    AUDIO
}
pub(super) fn video_rows() -> &'static [OptionRow] {
    VIDEO
}
pub(super) fn voice_rows() -> &'static [OptionRow] {
    VOICE
}

pub(super) fn controls(page: usize) -> &'static [OptionRow] {
    match page {
        PAGE_MOUSE => MOUSE,
        PAGE_AUDIO => AUDIO,
        PAGE_VIDEO => VIDEO,
        PAGE_VOICE => VOICE,
        _ => &[],
    }
}

pub(super) fn caption(ui: &mut Widgets<'_>, r: Rect, label: &str, color: Color) {
    ui.paints.push(WidgetPaint::Text(
        r,
        label.into(),
        color,
        Align::Left,
        Role::Normal,
    ));
}

pub(super) fn caption_small(ui: &mut Widgets<'_>, r: Rect, label: &str, color: Color) {
    ui.paints.push(WidgetPaint::Text(
        r,
        label.into(),
        color,
        Align::Left,
        Role::Small,
    ));
}

/// Options chrome: Steam icon, close, six tabs, returns the page client area.
pub(super) fn frame(
    ui: &mut Widgets<'_>,
    r: Rect,
    page: usize,
    focus: f32,
) -> (Rect, Option<Rect>) {
    let (client, icon) = ui.frame_ex(r, "Options", (DRAG, Some(CLOSE), Some(RESIZE)), focus, true);
    // Tabs measured at window y≈34; frame_ex client starts at y+30.
    let sheet = rect(client.x, r.y + 34.0, client.w, r.h - 72.0);
    let page_r = ui.property_sheet_tabs(
        sheet,
        OPTION_TABS,
        PAGES,
        page.min(PAGES.len() - 1),
        TAB_WIDTHS,
    );
    let _ = client;
    (page_r, icon)
}

pub(super) fn spray_color_label(value: &str) -> &str {
    SPRAY_COLORS
        .iter()
        .find(|c| c.eq_ignore_ascii_case(value))
        .copied()
        .unwrap_or(value)
}

pub(super) fn crosshair_size_label(value: &str) -> &str {
    CROSSHAIR_SIZES
        .iter()
        .position(|v| *v == value)
        .and_then(|i| CROSSHAIR_SIZE_LABELS.get(i).copied())
        .unwrap_or_else(|| match value {
            "0" | "0.0" => "Auto-size",
            "1" | "1.0" => "Small",
            "2" | "2.0" => "Medium",
            "3" | "3.0" => "Large",
            _ => "Small",
        })
}

pub(super) fn crosshair_color_label(value: &str) -> &str {
    CROSSHAIR_COLORS
        .iter()
        .position(|v| *v == value)
        .and_then(|i| CROSSHAIR_COLOR_LABELS.get(i).copied())
        .unwrap_or("Green")
}

pub(super) fn crosshair_size_factor(value: &str) -> f32 {
    match value {
        "auto" | "0" | "0.0" => 1.0,
        "small" | "1" | "1.0" => 1.0,
        "medium" | "2" | "2.0" => 2.0,
        "large" | "3" | "3.0" => 3.0,
        other => other.parse::<f32>().unwrap_or(1.0).clamp(0.5, 3.0),
    }
}

pub(super) fn hisound_label(value: &str) -> &str {
    if value == "1" { "High" } else { "Low" }
}

pub(super) fn aspect_label(value: &str) -> &str {
    match value {
        "16:9" => "Widescreen",
        _ => "Normal",
    }
}

pub(super) fn smoke_label(value: &str) -> &str {
    match value {
        "1" => "Medium quality",
        "2" => "Worst looking, fastest",
        _ => "Best looking, slowest",
    }
}

pub(super) fn hand_label(value: &str) -> &str {
    if value == "0" {
        "Left handed"
    } else {
        "Right handed"
    }
}

pub(super) fn buy_label(value: &str) -> &str {
    if value == "1" {
        "VGUI menus"
    } else {
        "Old style menus"
    }
}

pub(super) fn radar_type_label(value: &str) -> &str {
    if value == "1" {
        "Solid"
    } else {
        "Transparent"
    }
}

pub(super) fn draw_check(
    ui: &mut Widgets<'_>,
    id: usize,
    r: Rect,
    label: &str,
    checked: bool,
    enabled: bool,
) {
    if enabled {
        ui.check_tick(id, r, label, checked);
    } else {
        let mark = rect(r.x, r.y + ((r.h - 15.0) * 0.5).floor(), 15.0, 15.0);
        ui.inset(mark);
        caption(
            ui,
            rect(r.x + 24.0, r.y, r.w - 24.0, r.h),
            label,
            DISABLED,
        );
    }
}

pub(super) fn draw_slider(
    ui: &mut Widgets<'_>,
    id: usize,
    r: Rect,
    fraction: f32,
    tip: &'static str,
    enabled: bool,
) {
    if enabled {
        ui.slider(id, r, fraction, tip);
    } else {
        ui.inset(rect(r.x, r.y + r.h * 0.5 - 2.0, r.w, 4.0));
        let thumb = rect(
            r.x + (r.w - 12.0).max(0.0) * fraction.clamp(0.0, 1.0),
            r.y + 1.0,
            12.0,
            r.h - 2.0,
        );
        ui.fill(thumb, [90, 100, 80, 255]);
        ui.bevel(thumb, "buttonborder", false);
    }
}

pub(super) fn draw_control(
    ui: &mut Widgets<'_>,
    id: usize,
    r: Rect,
    spec: &OptionRow,
    settings: &Settings,
    inline_label: bool,
) {
    let OptionRow(key, label, _, kind, enabled) = spec;
    match kind {
        Toggle => {
            let checked = settings.get(key) == "1";
            draw_check(ui, id, r, label, checked, *enabled);
        }
        Range(min, max, _) => {
            if inline_label {
                caption(
                    ui,
                    rect(r.x, r.y - 22.0, r.w, 21.0),
                    label,
                    if *enabled { GRAY } else { DISABLED },
                );
            }
            let track = rect(r.x, r.y, (r.w - 59.0).max(24.0), r.h.min(19.0));
            let fraction = (settings.number(key) - min) / (max - min);
            draw_slider(ui, id, track, fraction, label, *enabled);
            for i in 0..=10 {
                let x = track.x + 6.0 + (track.w - 12.0) * i as f32 / 10.0;
                ui.fill(rect(x, track.y + track.h, 1.0, 4.0), MUTED);
            }
            let value = rect(track.x + track.w + 8.0, r.y, 51.0, 23.0);
            ui.inset(value);
            caption(
                ui,
                rect(value.x + 3.0, value.y, value.w - 4.0, value.h),
                &format!("{:.2}", settings.number(key)),
                if *enabled { GRAY } else { DISABLED },
            );
        }
        Choice(_) => {
            if inline_label {
                caption(
                    ui,
                    rect(r.x, r.y - 21.0, r.w, 20.0),
                    label,
                    if *enabled { GRAY } else { DISABLED },
                );
            }
            let value = display_choice(key, settings.get(key));
            ui.combo_box_enabled(id, r, value, false, *enabled);
        }
    }
}

pub(super) fn display_choice<'a>(key: &str, value: &'a str) -> &'a str {
    match key {
        "hisound" => hisound_label(value),
        "vid_aspect" => aspect_label(value),
        "vid_renderer" => "OpenGL",
        "cl_smoke_quality" => smoke_label(value),
        "cl_righthand" => hand_label(value),
        "cl_buymenu" => buy_label(value),
        "cl_radartype" => radar_type_label(value),
        "crosshair_size" => crosshair_size_label(value),
        "crosshair_color" => crosshair_color_label(value),
        "cl_logocolor" => spray_color_label(value),
        _ => value,
    }
}

pub(super) fn actions(files: &GameFiles) -> Vec<(String, String)> {
    let mut language = Localization::default();
    for name in ["valve_english.txt", "cstrike_english.txt"] {
        if let Some(value) = resource(files, name) {
            language.import(&value);
        }
    }
    let mut entries = Vec::new();
    if let Some(source) = files
        .find("gfx/shell/kb_act.lst")
        .and_then(|p| std::fs::read_to_string(p).ok())
    {
        for line in source.lines() {
            let mut parts = line.split('"').skip(1).step_by(2);
            let (Some(command), Some(label)) = (parts.next(), parts.next()) else {
                continue;
            };
            if label.starts_with('=') {
                continue;
            }
            let command = match command {
                "+speed" => "+walk",
                "buyammo1" => "primammo",
                "buyammo2" => "secammo",
                command => command,
            };
            let resolved = language.resolve(label);
            let label = if let Some((_, fallback)) = resolved
                .strip_prefix('#')
                .and_then(|token| token.split_once('_'))
            {
                fallback.trim_end_matches("_Title").replace('_', " ")
            } else {
                resolved.to_owned()
            };
            entries.push((command.into(), label));
        }
    }
    if entries.is_empty() {
        entries.push(("blank".into(), "Movement".into()));
    }
    for &(_, command, label) in BINDS {
        if !entries.iter().any(|(bound, _)| bound == command) {
            entries.push((command.into(), label.into()));
        }
    }
    entries
}

/// Rows of the key table matching the search, with their section headers.
pub(super) fn filter_rows(
    data: &Settings,
    actions: &[(String, String)],
    query: &str,
) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    let mut rows = Vec::new();
    let mut header = None;
    for (line, (command, label)) in actions.iter().enumerate() {
        if command == "blank" {
            header = Some(line);
            continue;
        }
        if label.to_lowercase().contains(&query)
            || data
                .keys_for(command)
                .any(|chord| binds::label(chord).to_lowercase().contains(&query))
        {
            rows.extend(header.take());
            rows.push(line);
        }
    }
    rows
}

/// A plate wide enough for its text in the 15px dialog font. Widgets cannot
/// measure text, so this rounds each glyph class up.
fn plate_width(text: &str) -> f32 {
    let glyphs: f32 = text
        .chars()
        .map(|c| match c {
            'W' | 'M' => 15.0,
            'm' | 'w' | '+' => 13.0,
            'i' | 'l' | 'j' | ' ' | '.' | ',' | ';' | '\'' | '`' => 5.0,
            'f' | 'r' | 't' | '[' | ']' | '/' | '\\' | '-' => 7.0,
            c if c.is_uppercase() || c.is_ascii_digit() => 11.0,
            _ => 9.0,
        })
        .sum();
    (glyphs + 12.0).max(20.0)
}

pub(super) struct KeyTable<'a> {
    pub data: &'a Settings,
    pub actions: &'a [(String, String)],
    pub rows: &'a [usize],
    pub scroll: usize,
    pub selected: usize,
    pub chord: Option<&'a str>,
}

/// Draws the action list with one plate per bound key. Fills `chips` with the
/// row and chord behind each `CHIPS + n` id and returns the scroll limit.
pub(super) fn keyboard(
    ui: &mut Widgets<'_>,
    list: Rect,
    table: KeyTable<'_>,
    chips: &mut Vec<(usize, String)>,
) -> usize {
    const PLATE: Color = [149, 136, 49, 255];
    const WHITE: Color = [255, 255, 255, 255];
    chips.clear();
    ui.list_panel(list);
    let row = 22.0;
    let header = 24.0;
    let count = table.rows.len();
    let visible = ((list.h - header - 1.0) / row).max(1.0) as usize;
    let maximum = count.saturating_sub(visible);
    let start = table.scroll.min(maximum);
    let blank = |line: usize| table.actions[line].0 == "blank";
    // The header stays put and names the section being scrolled through.
    let section = table
        .rows
        .iter()
        .take(start + 1)
        .rev()
        .find(|&&line| blank(line))
        .map_or_else(String::new, |&line| {
            table.actions[line].1.to_ascii_uppercase()
        });
    let keys_x = 200.0 + ((list.w - 480.0).max(0.0) * 0.4).floor();
    caption_small(
        ui,
        rect(list.x + 7.0, list.y + 6.0, keys_x - 13.0, 20.0),
        &section,
        GOLD,
    );
    caption_small(
        ui,
        rect(list.x + keys_x, list.y + 6.0, 80.0, 20.0),
        "KEYS",
        GOLD,
    );
    let first = start + usize::from(table.rows.get(start).is_some_and(|&line| blank(line)));
    for (n, &line) in table.rows.iter().skip(first).take(visible).enumerate() {
        let y = list.y + header + row * n as f32;
        let r = rect(list.x + 7.0, y, list.w - 28.0, row);
        let (command, label) = &table.actions[line];
        if blank(line) {
            caption_small(ui, r, &label.to_ascii_uppercase(), GOLD);
            continue;
        }
        let selected = line == table.selected;
        ui.hit(ROWS + line, r, true, "");
        if selected {
            ui.fill(r, PLATE);
        }
        caption(
            ui,
            rect(r.x + 6.0, y, keys_x - 19.0, row),
            label,
            WHITE,
        );
        let mut x = list.x + keys_x;
        let end = r.x + r.w - 4.0;
        let total = table.data.keys_for(command).count();
        for (index, chord) in table.data.keys_for(command).enumerate() {
            let text = binds::label(chord);
            let width = plate_width(&text);
            // Leave room for the "+N" marker or the add button.
            let reserve = match (index + 1 < total, selected) {
                (true, _) => 36.0,
                (false, true) => 24.0,
                (false, false) => 0.0,
            };
            if x + width > end - reserve {
                caption(ui, rect(x, y, 34.0, row), &format!("+{}", total - index), WHITE);
                x += 34.0;
                break;
            }
            let plate = rect(x, y + 2.0, width, row - 4.0);
            let active = selected && table.chord == Some(chord);
            ui.hit(CHIPS + chips.len(), plate, true, "");
            ui.fill(
                plate,
                if active {
                    [220, 202, 90, 255]
                } else {
                    [76, 88, 68, 255]
                },
            );
            ui.bevel(plate, "buttonborder", active);
            // One pixel down: the line box sits high over capitals.
            ui.paints.push(WidgetPaint::Text(
                rect(plate.x, plate.y + 1.0, plate.w, plate.h),
                text,
                if active { [24, 28, 20, 255] } else { WHITE },
                Align::Center,
                Role::Normal,
            ));
            chips.push((line, chord.to_owned()));
            x += width + 4.0;
        }
        if selected && x + 20.0 <= end {
            let plate = rect(x, y + 2.0, 20.0, row - 4.0);
            ui.hit(ADD_KEY, plate, true, "");
            ui.fill(plate, [76, 88, 68, 255]);
            ui.bevel(plate, "buttonborder", ui.input.pressed == Some(ADD_KEY));
            // Drawn as bars: a font's "+" does not sit in the middle of the line.
            ui.fill(rect(plate.x + 6.0, plate.y + 8.0, 8.0, 2.0), WHITE);
            ui.fill(rect(plate.x + 9.0, plate.y + 5.0, 2.0, 8.0), WHITE);
        }
    }
    if count == 0 {
        caption(
            ui,
            rect(list.x + 13.0, list.y + header, list.w - 40.0, row),
            "No actions match the search.",
            MUTED,
        );
    }
    ui.menu_scroll_bar(
        SCROLL_IDS,
        rect(list.x + list.w - 18.0, list.y + 1.0, 17.0, list.h - 2.0),
        start,
        visible,
        count,
    );
    maximum
}

pub(super) fn logo(bytes: &[u8], color: &str) -> Option<Tga> {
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
    let tint = match color {
        "Yellow" => [255, 230, 62],
        "Blue" => [80, 140, 255],
        "Ltblue" => [120, 200, 255],
        "Green" => [60, 220, 78],
        "Red" => [245, 55, 45],
        "Brown" => [160, 100, 50],
        "Ltgray" => [200, 200, 200],
        "Dkgray" => [110, 110, 110],
        _ => [255, 130, 37], // Orange
    };
    let stride = (width + 3) & !3;
    let indices = bytes.get(pixel..)?.get(..rows * stride)?;
    let palette = bytes.get(14 + header..pixel)?;
    let mut rgba = Vec::with_capacity(width * rows * 4);
    for row in 0..rows {
        let y = if height > 0 { rows - row - 1 } else { row };
        for &index in &indices[y * stride..y * stride + width] {
            let base = usize::from(index) * 4;
            let bgr = palette.get(base..base + 3)?;
            let light = u16::from(*bgr.iter().max()?);
            rgba.extend(tint.map(|c| (c * light / 255) as u8));
            rgba.push(255);
        }
    }
    Some(Tga {
        width: width as u32,
        height: rows as u32,
        rgba,
    })
}

/// Draw a live crosshair preview into an inset square.
pub(super) fn crosshair_preview(
    ui: &mut Widgets<'_>,
    r: Rect,
    size: &str,
    color: &str,
    translucent: bool,
) {
    ui.inset(r);
    // Brick-ish backdrop approximating the retail dust preview.
    ui.fill(
        rect(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0),
        [92, 78, 58, 255],
    );
    for i in 0..4 {
        let y = r.y + 8.0 + i as f32 * 14.0;
        ui.fill(rect(r.x + 2.0, y, r.w - 4.0, 1.0), [70, 58, 42, 255]);
    }
    let rgb: Vec<u8> = color
        .split_whitespace()
        .filter_map(|p| p.parse().ok())
        .collect();
    let [rr, gg, bb] = match rgb.as_slice() {
        [r, g, b, ..] => [*r, *g, *b],
        _ => [50, 250, 50],
    };
    let a = if translucent { 140 } else { 255 };
    let factor = crosshair_size_factor(size);
    let scale = 1.0;
    let length = (5.0 * scale * factor).round().max(2.0);
    let thick = 1.0;
    let gap = (3.0 * scale * factor).round().max(1.0);
    let cx = (r.x + r.w * 0.5).floor();
    let cy = (r.y + r.h * 0.5).floor();
    let color = [rr, gg, bb, a];
    let line = |ui: &mut Widgets<'_>, x0, y0, w, h| {
        ui.fill(rect(x0, y0, w, h), color);
    };
    line(ui, cx - gap - length, cy, length, thick);
    line(ui, cx + thick + gap, cy, length, thick);
    line(ui, cx, cy - gap - length, thick, length);
    line(ui, cx, cy + thick + gap, thick, length);
}

/// Open combo menu shared by Options dropdowns.
pub(super) fn paint_combo_menu(
    ui: &mut Widgets<'_>,
    field: Rect,
    items: &[&str],
    selected: usize,
    scroll: usize,
    visible: usize,
    armed: Option<usize>,
    base_id: usize,
) -> usize {
    let count = items.len();
    if count == 0 {
        return 0;
    }
    let shown = visible.min(count).max(1);
    let max_scroll = count.saturating_sub(shown);
    let start = scroll.min(max_scroll);
    let row = 20.0;
    let scroll_w = if count > shown { 17.0 } else { 0.0 };
    let menu = rect(
        field.x,
        field.y + field.h + 1.0,
        field.w,
        row * shown as f32 + 2.0,
    );
    ui.menu(menu);
    for (draw, index) in (start..start + shown).enumerate() {
        let bounds = rect(
            menu.x + 1.0,
            menu.y + 1.0 + draw as f32 * row,
            (menu.w - 2.0 - scroll_w).max(0.0),
            row,
        );
        let hot = armed == Some(index) || (armed.is_none() && index == selected);
        ui.menu_item(base_id + index, bounds, items[index], hot);
    }
    if scroll_w > 0.0 {
        ui.menu_scroll_bar(
            SCROLL_IDS,
            rect(
                menu.x + menu.w - scroll_w - 1.0,
                menu.y + 1.0,
                scroll_w,
                menu.h - 2.0,
            ),
            start,
            shown,
            count,
        );
    }
    max_scroll
}

mod advanced;
pub(super) use advanced::Advanced;
