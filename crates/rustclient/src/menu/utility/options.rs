use super::*;

pub(super) const PAGES: &[&str] = &[
    "Multiplayer",
    "Game",
    "Keyboard",
    "Mouse",
    "Audio",
    "Video",
    "Voice",
    "Miscellaneous",
];
pub(super) const PAGE_MULTIPLAYER: usize = 0;
pub(super) const PAGE_GAME: usize = 1;
pub(super) const PAGE_KEYBOARD: usize = 2;
pub(super) const PAGE_MOUSE: usize = 3;
pub(super) const PAGE_AUDIO: usize = 4;
pub(super) const PAGE_VIDEO: usize = 5;
pub(super) const PAGE_VOICE: usize = 6;
pub(super) const PAGE_MISC: usize = 7;
pub(super) const OPTION_TABS: usize = 2800;
pub(super) const OPTION_TAB_LAST: usize = OPTION_TABS + PAGES.len() - 1;
pub(super) const CONTROLS: usize = 3000;
pub(super) const EDIT_KEY: usize = 2900;
pub(super) const ALTERNATE: usize = 2901;
/// Per-row hit ids for the ALTERNATE column (`ALTERNATE_ROWS + line`).
pub(super) const ALTERNATE_ROWS: usize = 2400;
pub(super) const CLEAR_KEY: usize = 2902;
pub(super) const DEFAULTS: usize = 2903;
pub(super) const NAME: usize = 2904;
pub(super) const PASSWORD: usize = 2905;
pub(super) const CROSSHAIR: usize = 2906;
pub(super) const RADAR: usize = 2907;
pub(super) const ADVANCED: usize = 2908;
pub(super) const BACK: usize = 2909;
pub(super) const LOGO: usize = 2910;
pub(super) const MIC_TEST: usize = 2911;

const GOLD: Color = [196, 181, 80, 255];
const GRAY: Color = [216, 216, 216, 255];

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
);
use Control::{Choice, Range, Toggle};

const MOUSE: &[OptionRow] = &[
    OptionRow(
        "m_reverse",
        "Reverse mouse",
        "Invert vertical mouse motion",
        Toggle,
    ),
    OptionRow(
        "mlook",
        "Mouse look",
        "Turn the view with the mouse",
        Toggle,
    ),
    OptionRow(
        "m_filter",
        "Mouse filter",
        "Average consecutive motion samples",
        Toggle,
    ),
    OptionRow("joystick", "Joystick", "Enable the joystick", Toggle),
    OptionRow(
        "jlook",
        "Joystick look",
        "Turn the view with the joystick",
        Toggle,
    ),
    OptionRow("sv_aim", "Auto-aim", "Automatically aim at enemies", Toggle),
    OptionRow(
        "m_rawinput",
        "Raw mouse input",
        "Read motion from the input device",
        Toggle,
    ),
    OptionRow(
        "sensitivity",
        "Mouse sensitivity",
        "",
        Range(0.2, 20.0, 0.05),
    ),
];
const AUDIO: &[OptionRow] = &[
    OptionRow(
        "volume",
        "Sound effects volume",
        "SFX Slider",
        Range(0.0, 1.0, 0.01),
    ),
    OptionRow(
        "mp3volume",
        "MP3 volume *",
        "MP3 Volume",
        Range(0.0, 1.0, 0.01),
    ),
    OptionRow(
        "hisound",
        "Sound quality",
        "Sound Quality",
        Choice(&["0", "1"]),
    ),
];
const VIDEO: &[OptionRow] = &[
    // Left column: dropdowns + sliders (retail OptionsSubVideo).
    OptionRow(
        "vid_resolution",
        "Resolution",
        "Resolution",
        Choice(&[
            "auto",
            "800x600",
            "1024x768",
            "1280x720",
            "1600x900",
            "1920x1080",
        ]),
    ),
    OptionRow(
        "vid_aspect",
        "Display Mode",
        "AspectRatio",
        Choice(&["auto", "4:3", "16:9"]),
    ),
    OptionRow(
        "vid_renderer",
        "Anti-aliasing (MSAA)",
        "Renderer",
        Choice(&["wgpu", "OpenGL", "Software"]),
    ),
    OptionRow("gamma", "Gamma", "Gamma", Range(1.0, 3.0, 0.05)),
    OptionRow(
        "brightness",
        "Brightness",
        "Brightness",
        Range(0.0, 2.0, 0.05),
    ),
    // Right column: checkboxes.
    OptionRow("vid_windowed", "Run in a window", "Windowed", Toggle),
    OptionRow("vsync", "Wait for vertical sync", "VSync", Toggle),
    OptionRow(
        "cl_widescreen_fov",
        "Stretch aspect",
        "WidescreenFOV",
        Toggle,
    ),
    OptionRow(
        "gl_texture_filter",
        "Low video quality",
        "TextureFiltering",
        Toggle,
    ),
    OptionRow("gl_use_shaders", "Shader rendering", "UseShaders", Toggle),
];
const VOICE: &[OptionRow] = &[
    OptionRow(
        "voice_enable",
        "Enable voice in this game",
        "voice_modenable",
        Toggle,
    ),
    OptionRow(
        "voice_boost",
        "Boost microphone gain",
        "MicBoost",
        Toggle,
    ),
    OptionRow(
        "voice_volume",
        "Voice transmit volume",
        "VoiceVolume",
        Range(0.0, 1.0, 0.01),
    ),
    OptionRow(
        "voice_scale",
        "Voice receive volume *",
        "VoiceReceive",
        Range(0.0, 1.0, 0.01),
    ),
];
const MISC: &[OptionRow] = &[
    OptionRow(
        "ui_color_scheme",
        "Color scheme",
        "ColorScheme",
        Choice(&["Classic", "Dark", "Light"]),
    ),
    OptionRow(
        "ui_server_tab",
        "Initial browser tab",
        "ServerBrowserInitTab",
        Choice(&["Internet", "Favorites", "History", "LAN"]),
    ),
    OptionRow(
        "ui_disable_auto_browser",
        "Disable auto-open",
        "DisableAutoOpenServerBrowser",
        Toggle,
    ),
];
const MULTIPLAYER: &[OptionRow] = &[OptionRow(
    "cl_logocolor",
    "Spray color",
    "",
    Choice(&["Orange", "Yellow", "Red", "Green", "Blue", "White"]),
)];
const GAME: &[OptionRow] = &[
    OptionRow(
        "cl_dynamiccrosshair",
        "Dynamic crosshair",
        "",
        Toggle,
    ),
    OptionRow(
        "hud_fastswitch",
        "Fast weapon switch",
        "",
        Toggle,
    ),
    OptionRow(
        "cl_righthand",
        "Right hand models",
        "",
        Toggle,
    ),
    OptionRow(
        "cl_minmodels",
        "Use minimum player models",
        "",
        Toggle,
    ),
    OptionRow(
        "cl_autowepswitch",
        "Auto-switch to picked up weapons",
        "",
        Toggle,
    ),
    OptionRow("fov", "Field of view", "", Range(75.0, 120.0, 1.0)),
];
const CROSSHAIR_ROWS: &[OptionRow] = &[
    OptionRow(
        "crosshair_size",
        "Crosshair size",
        "",
        Range(0.5, 3.0, 0.05),
    ),
    OptionRow(
        "crosshair_color",
        "Crosshair color",
        "",
        Choice(&[
            "50 250 50",
            "250 50 50",
            "50 100 250",
            "250 250 50",
            "255 255 255",
        ]),
    ),
    OptionRow("cl_dynamiccrosshair", "Dynamic crosshair", "", Toggle),
];
const RADAR_ROWS: &[OptionRow] = &[OptionRow("hud_radar", "Show radar", "", Toggle)];
const ADVANCED_ROWS: &[OptionRow] = &[
    OptionRow("cl_minmodels", "Use minimum player models", "", Toggle),
    OptionRow(
        "cl_autowepswitch",
        "Automatically switch to picked-up weapons",
        "",
        Toggle,
    ),
    OptionRow("rate", "Network rate", "", Range(1000.0, 100000.0, 1000.0)),
    OptionRow("fov", "Field of view", "", Range(60.0, 120.0, 1.0)),
];

pub(super) fn controls(page: usize, detail: usize) -> &'static [OptionRow] {
    match (page, detail) {
        (PAGE_MULTIPLAYER, CROSSHAIR) => CROSSHAIR_ROWS,
        (PAGE_MULTIPLAYER, RADAR) => RADAR_ROWS,
        (PAGE_MULTIPLAYER, ADVANCED) => ADVANCED_ROWS,
        (PAGE_MULTIPLAYER, _) => MULTIPLAYER,
        (PAGE_GAME, _) => GAME,
        (PAGE_MOUSE, _) => MOUSE,
        (PAGE_AUDIO, _) => AUDIO,
        (PAGE_VIDEO, _) => VIDEO,
        (PAGE_VOICE, _) => VOICE,
        (PAGE_MISC, _) => MISC,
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

pub(super) fn frame(ui: &mut Widgets<'_>, r: Rect, page: usize, focus: f32) -> Rect {
    // Retail Options has no title-bar close; PropertySheet matches CS tab strip.
    let client = ui.frame(r, "Options", (DRAG, None, None), focus);
    let sheet = rect(client.x, client.y, client.w, (client.h - 36.0).max(0.0));
    ui.property_sheet(sheet, OPTION_TABS, PAGES, page)
}

pub(super) fn draw_control(
    ui: &mut Widgets<'_>,
    id: usize,
    r: Rect,
    spec: &OptionRow,
    settings: &Settings,
    inline_label: bool,
) {
    let OptionRow(key, label, _, kind) = spec;
    match kind {
        Toggle => {
            let enabled = settings.get(key) == "1";
            ui.hit(id, r, true, "");
            let mark = rect(r.x + 2.0, r.y + (r.h - 12.0) * 0.5, 12.0, 12.0);
            ui.inset(mark);
            if enabled {
                ui.fill(rect(mark.x + 3.0, mark.y + 3.0, 6.0, 6.0), GOLD);
            }
            let color = if enabled || ui.input.focus == Some(id) {
                GOLD
            } else {
                GRAY
            };
            caption(ui, rect(r.x + 21.0, r.y, r.w - 21.0, r.h), label, color);
        }
        Range(min, max, _) => {
            if inline_label {
                caption(ui, rect(r.x, r.y - 22.0, r.w, 21.0), label, GRAY);
            }
            let track = rect(r.x, r.y, (r.w - 59.0).max(24.0), r.h.min(19.0));
            ui.slider(id, track, (settings.number(key) - min) / (max - min), label);
            for i in 0..=10 {
                let x = track.x + 6.0 + (track.w - 12.0) * i as f32 / 10.0;
                ui.fill(rect(x, track.y + track.h, 1.0, 4.0), GRAY);
            }
            let value = rect(track.x + track.w + 8.0, r.y, 51.0, 23.0);
            ui.inset(value);
            caption(
                ui,
                rect(value.x + 3.0, value.y, value.w - 4.0, value.h),
                &format!("{:.2}", settings.number(key)),
                GRAY,
            );
        }
        Choice(_) => {
            if inline_label {
                caption(ui, rect(r.x, r.y - 21.0, r.w, 20.0), label, GRAY);
            }
            let value = match (key.as_ref(), settings.get(key)) {
                ("hisound", "1") => "High",
                ("hisound", _) => "Low",
                ("vid_aspect", "16:9") => "Widescreen",
                ("vid_aspect", "4:3") => "Normal",
                ("vid_aspect", "auto") => "Engine default",
                ("vid_renderer", _) => "Engine default",
                ("vid_resolution", "1920x1080") => "1920 x 1080",
                ("vid_resolution", "1600x900") => "1600 x 900",
                ("vid_resolution", "1280x720") => "1280 x 720",
                ("vid_resolution", "1024x768") => "1024 x 768",
                ("vid_resolution", "800x600") => "800 x 600",
                (_, "50 250 50") => "Green",
                (_, "250 50 50") => "Red",
                (_, "50 100 250") => "Blue",
                (_, "250 250 50") => "Yellow",
                (_, "255 255 255") => "White",
                (_, value) => value,
            };
            // Retail combo: sunken field; focused/selected value uses gold plate + dark text.
            ui.hit(id, r, true, "Select next value");
            ui.inset(r);
            let selected = ui.input.focus == Some(id);
            if selected {
                ui.fill(
                    rect(r.x + 2.0, r.y + 2.0, (r.w - 4.0).max(0.0), (r.h - 4.0).max(0.0)),
                    GOLD,
                );
            }
            caption(
                ui,
                rect(r.x + 5.0, r.y, r.w - 10.0, r.h),
                value,
                if selected { [24, 28, 20, 255] } else { GRAY },
            );
        }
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

pub(super) fn key_label(key: &str) -> String {
    match key {
        "arrowup" => "UPARROW",
        "arrowdown" => "DOWNARROW",
        "arrowleft" => "LEFTARROW",
        "arrowright" => "RIGHTARROW",
        "wheelup" => "MWHEELUP",
        "wheeldown" => "MWHEELDOWN",
        "space" => "SPACE",
        "shiftleft" | "shiftright" => "SHIFT",
        "controlleft" | "controlright" => "CTRL",
        key => key
            .strip_prefix("key")
            .or_else(|| key.strip_prefix("digit"))
            .unwrap_or(key),
    }
    .to_owned()
}

pub(super) fn keyboard(
    ui: &mut Widgets<'_>,
    area: Rect,
    data: &Settings,
    actions: &[(String, String)],
    scroll: usize,
    selected: usize,
) -> usize {
    // Retail OptionsSubKeyboard: gold column headers + bright gold selected row.
    const SELECT_BG: Color = [214, 197, 64, 255];
    const SELECT_FG: Color = [24, 28, 20, 255];
    let header_h = 20.0;
    let list = rect(area.x, area.y + header_h, area.w, (area.h - header_h).max(0.0));
    for (x, w, heading) in [
        (6.0, 230.0, "MOVEMENT"),
        (237.0, 130.0, "KEY/BUTTON"),
        (373.0, 130.0, "ALTERNATE"),
    ] {
        caption(ui, rect(area.x + x, area.y, w, header_h), heading, GOLD);
    }
    ui.list_panel(list);
    let row = 20.0;
    let count = actions.len();
    let visible = ((list.h - 2.0) / row).max(1.0) as usize;
    let maximum = count.saturating_sub(visible);
    let start = scroll.min(maximum);
    for (line, (command, label)) in actions.iter().enumerate().skip(start).take(visible) {
        let y = list.y + 1.0 + row * (line - start) as f32;
        let r = rect(list.x + 2.0, y, list.w - 19.0, row);
        if command == "blank" {
            caption(
                ui,
                rect(r.x + 6.0, y, 360.0, row),
                &label.to_ascii_uppercase(),
                GOLD,
            );
            continue;
        }
        ui.hit(ROWS + line, r, true, "");
        // Clicking the ALTERNATE column starts secondary bind (no separate button in retail).
        let alt = rect(r.x + 373.0, y, 130.0, row);
        ui.hit(ALTERNATE_ROWS + line, alt, true, "Edit alternate");
        let hot = line == selected
            || ui.input.focus == Some(ROWS + line)
            || ui.input.focus == Some(ALTERNATE_ROWS + line);
        if hot {
            ui.fill(r, SELECT_BG);
        }
        let color = if hot { SELECT_FG } else { GRAY };
        caption(ui, rect(r.x + 6.0, y, 226.0, row), label, color);
        for (column, key) in data.keys_for(command).take(2).enumerate() {
            caption(
                ui,
                rect(r.x + 237.0 + column as f32 * 136.0, y, 130.0, row),
                &key_label(key),
                color,
            );
        }
    }
    ui.scroll_bar(
        SCROLL_IDS,
        rect(list.x + list.w - 16.0, list.y + 1.0, 15.0, list.h - 2.0),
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
        "Red" => [245, 55, 45],
        "Green" => [60, 220, 78],
        "Blue" => [80, 140, 255],
        "White" => [255; 3],
        _ => [255, 130, 37],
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
