use super::*;
use crate::binds;

pub(super) const PAGES: &[&str] = &[
    "Multiplayer",
    "Keyboard",
    "Mouse",
    "Audio",
    "Video",
    "Voice",
    "Other",
];
pub(super) const PAGE_MULTIPLAYER: usize = 0;
pub(super) const PAGE_KEYBOARD: usize = 1;
pub(super) const PAGE_MOUSE: usize = 2;
pub(super) const PAGE_AUDIO: usize = 3;
pub(super) const PAGE_VIDEO: usize = 4;
pub(super) const PAGE_VOICE: usize = 5;
pub(super) const PAGE_OTHER: usize = 6;
pub(super) const PREVIEW_ADVANCED: usize = PAGE_OTHER + 5;
pub(super) const PAGE_GAME: usize = PREVIEW_ADVANCED + 1;
pub(super) const PREVIEW_CROSSHAIR: usize = PAGE_GAME + 1;
pub(super) const PAGE_NETWORK: usize = PREVIEW_CROSSHAIR + 1;
pub(super) const OPTION_TABS: usize = 2800;
pub(super) const MAIN_PAGES: [usize; 7] = [
    PAGE_MULTIPLAYER,
    PAGE_GAME,
    PAGE_KEYBOARD,
    PAGE_AUDIO,
    PAGE_VIDEO,
    PAGE_NETWORK,
    PAGE_OTHER,
];
const TAB_WIDTHS: &[f32] = &[92.0, 56.0, 92.0, 56.0, 56.0, 56.0, 56.0];
pub(super) const OPTION_TAB_LAST: usize = OPTION_TABS + MAIN_PAGES.len() - 1;
pub(super) const CONTROLS_KEYBOARD_TAB: usize = OPTION_TAB_LAST + 1;
pub(super) const CONTROLS_MOUSE_TAB: usize = CONTROLS_KEYBOARD_TAB + 1;
pub(super) const AUDIO_MIXER_TAB: usize = CONTROLS_MOUSE_TAB + 1;
pub(super) const AUDIO_DEVICES_TAB: usize = AUDIO_MIXER_TAB + 1;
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
pub(super) const VOICE_INPUT: usize = 2917;
pub(super) const AUDIO_OUTPUT: usize = 2989;
pub(super) const PLAYBACK_TEST: usize = 2905;
pub(super) const VOICE_ROWS: usize = CONTROLS + AUDIO.len();
pub(super) const VIDEO_DISPLAY: usize = 2918;
pub(super) const VIDEO_DISPLAY_MODE: usize = 2919;
pub(super) const VIDEO_TEXTURES: usize = 2907;
/// The values of `gl_hd_textures`, in the order the Video page lists them.
pub(super) const TEXTURE_SCALES: [&str; 3] = ["0", "2", "4"];
pub(super) const OTHER_CAT_BASE: usize = 2920;
pub(super) const OTHER_STARTUP_COMBO: usize = 2925;
pub(super) const OTHER_CFG_LOAD: usize = 2926;
pub(super) const OTHER_CFG_REFRESH: usize = 2927;
pub(super) const OTHER_DISCORD_ELAPSED_COMBO: usize = 2928;
pub(super) const OTHER_CFG_SET_DEFAULT: usize = 2929;
pub(super) const OTHER_CFG_ROW_BASE: usize = 2930;
pub(super) const OTHER_CFG_ROW_LAST: usize = 2979;
pub(super) const OTHER_CFG_SET_KEY: usize = 2980;
pub(super) const OTHER_CFG_CLEAR_KEY: usize = 2981;
pub(super) const OTHER_CFG_CONFLICT_OK: usize = 2982;
pub(super) const OTHER_CFG_CONFLICT_CANCEL: usize = 2983;
pub(super) const OTHER_CFG_INFO_CLOSE: usize = 2984;
pub(super) const OTHER_WIN_RESET: usize = 2985;
pub(super) const OTHER_LANGUAGE_COMBO: usize = 2986;
pub(super) const OTHER_LANGUAGE_RELOAD: usize = 2987;
pub(super) const OTHER_DISCORD_LOCALIZE: usize = 2988;
pub(super) const OTHER_CFG_TRIGGER_COMBO: usize = 2990;
pub(super) const OTHER_CFG_KEY_COMBO: usize = 2991;
pub(super) const OTHER_CFG_IMPORT_FAVS: usize = 2992;
pub(super) const OTHER_CFG_REMOVE_SRV: usize = 2993;
pub(super) const OTHER_CFG_SRV_BASE: usize = 2994;
pub(super) const OTHER_CFG_SRV_LAST: usize = 2999;
pub(super) const OTHER_BROWSER_COMBO: usize = 3000;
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
pub(super) const DISABLED: Color = [117, 128, 111, 255];

#[derive(Clone, Copy)]
pub(super) enum Control {
    Toggle,
    Range(f32, f32, f32),
    Choice(&'static [&'static str]),
}

pub(super) struct OptionRow(
    pub &'static str,
    pub i18n::Key,
    pub Option<i18n::Key>,
    pub Control,
    /// When false the control is shown greyed out (no runtime effect).
    pub bool,
);
use Control::{Choice, Range, Toggle};

const fn row(
    key: &'static str,
    label: i18n::Key,
    tip: Option<i18n::Key>,
    kind: Control,
) -> OptionRow {
    OptionRow(key, label, tip, kind, true)
}
const fn row_off(
    key: &'static str,
    label: i18n::Key,
    tip: Option<i18n::Key>,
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
        i18n::Key::OptionsRowMReverse,
        Some(i18n::Key::OptionsTipMReverse),
        Toggle,
    ),
    row(
        "mlook",
        i18n::Key::OptionsRowMlook,
        Some(i18n::Key::OptionsTipMlook),
        Toggle,
    ),
    row(
        "m_filter",
        i18n::Key::OptionsRowMFilter,
        Some(i18n::Key::OptionsTipMFilter),
        Toggle,
    ),
    row_off(
        "joystick",
        i18n::Key::OptionsRowJoystick,
        Some(i18n::Key::OptionsTipJoystick),
        Toggle,
    ),
    row_off(
        "jlook",
        i18n::Key::OptionsRowJlook,
        Some(i18n::Key::OptionsTipJlook),
        Toggle,
    ),
    row_off(
        "sv_aim",
        i18n::Key::OptionsRowSvAim,
        Some(i18n::Key::OptionsTipSvAim),
        Toggle,
    ),
    row(
        "m_rawinput",
        i18n::Key::OptionsRowMRawinput,
        Some(i18n::Key::OptionsTipMRawinput),
        Toggle,
    ),
    row(
        "sensitivity",
        i18n::Key::OptionsRowSensitivity,
        None,
        Range(0.2, 20.0, 0.05),
    ),
    row(
        "zoom_sensitivity_ratio",
        i18n::Key::OptionsRowZoomSensitivity,
        None,
        Range(0.1, 3.0, 0.05),
    ),
];
const AUDIO: &[OptionRow] = &[
    row(
        "volume",
        i18n::Key::OptionsRowVolume,
        Some(i18n::Key::OptionsTipVolume),
        Range(0.0, 1.0, 0.01),
    ),
    row(
        "mp3volume",
        i18n::Key::OptionsRowMp3volume,
        Some(i18n::Key::OptionsTipMp3volume),
        Range(0.0, 1.0, 0.01),
    ),
    row(
        "hisound",
        i18n::Key::OptionsRowHisound,
        Some(i18n::Key::OptionsTipHisound),
        Choice(&["1", "0"]),
    ),
    row(
        "snd_weapons",
        i18n::Key::OptionsRowSndWeapons,
        Some(i18n::Key::OptionsTipSndWeapons),
        Range(0.0, 2.0, 0.01),
    ),
    row(
        "snd_footsteps",
        i18n::Key::OptionsRowSndFootsteps,
        Some(i18n::Key::OptionsTipSndFootsteps),
        Range(0.0, 2.0, 0.01),
    ),
    row(
        "snd_radio",
        i18n::Key::OptionsRowSndRadio,
        Some(i18n::Key::OptionsTipSndRadio),
        Range(0.0, 2.0, 0.01),
    ),
    row(
        "snd_server",
        i18n::Key::OptionsRowSndServer,
        Some(i18n::Key::OptionsTipSndServer),
        Range(0.0, 2.0, 0.01),
    ),
    row(
        "snd_other",
        i18n::Key::OptionsRowSndOther,
        Some(i18n::Key::OptionsTipSndOther),
        Range(0.0, 2.0, 0.01),
    ),
];
const VIDEO: &[OptionRow] = &[
    row_off(
        "vid_renderer",
        i18n::Key::OptionsRowVidRenderer,
        Some(i18n::Key::OptionsTipVidRenderer),
        Choice(crate::renderer::BACKEND_CHOICES),
    ),
    row(
        "vid_resolution",
        i18n::Key::OptionsRowVidResolution,
        Some(i18n::Key::OptionsTipVidResolution),
        Choice(&["auto"]), // real list comes from Utility::video_modes
    ),
    row(
        "vid_aspect",
        i18n::Key::OptionsRowVidAspect,
        Some(i18n::Key::OptionsTipVidAspect),
        Choice(&["4:3", "16:9"]),
    ),
    row(
        "vid_windowed",
        i18n::Key::OptionsRowVidWindowed,
        Some(i18n::Key::OptionsTipVidWindowed),
        Toggle,
    ),
    row(
        "vsync",
        i18n::Key::OptionsRowVsync,
        Some(i18n::Key::OptionsTipVsync),
        Toggle,
    ),
    row(
        "cl_hdmodels",
        i18n::Key::OptionsRowClHdmodels,
        Some(i18n::Key::OptionsTipClHdmodels),
        Toggle,
    ),
    row(
        "cl_allowdownload",
        i18n::Key::OptionsRowClAllowdownload,
        Some(i18n::Key::OptionsTipClAllowdownload),
        Toggle,
    ),
    row(
        "gl_msaa",
        i18n::Key::OptionsRowGlMsaa,
        Some(i18n::Key::OptionsTipGlMsaa),
        Toggle,
    ),
];
const VOICE: &[OptionRow] = &[
    row(
        "voice_enable",
        i18n::Key::OptionsRowVoiceEnable,
        Some(i18n::Key::OptionsTipVoiceEnable),
        Toggle,
    ),
    row(
        "voice_volume",
        i18n::Key::OptionsRowVoiceVolume,
        Some(i18n::Key::OptionsTipVoiceVolume),
        Range(0.0, 1.0, 0.01),
    ),
    row(
        "voice_scale",
        i18n::Key::OptionsRowVoiceScale,
        Some(i18n::Key::OptionsTipVoiceScale),
        Range(0.0, 1.0, 0.01),
    ),
    row(
        "voice_boost",
        i18n::Key::OptionsRowVoiceBoost,
        Some(i18n::Key::OptionsTipVoiceBoost),
        Toggle,
    ),
];

pub(super) const OTHER_CATEGORIES: &[&str] =
    &["Discord RPC", "Startup", "Language", "Configs", "Windows"];
pub(super) const OTHER_CAT_DISCORD: usize = 0;
pub(super) const OTHER_CAT_STARTUP: usize = 1;
pub(super) const OTHER_CAT_LANGUAGE: usize = 2;
pub(super) const OTHER_CAT_CONFIGS: usize = 3;
pub(super) const OTHER_CAT_WINDOWS: usize = 4;

pub(super) const STARTUP_DIALOGS: &[&str] = &["none", "servers", "console", "options"];
pub(super) const STARTUP_DIALOG_LABELS: &[&str] =
    &["None (Main Menu)", "Find Servers", "Console", "Options"];

pub(super) const BROWSER_MODES: &[&str] = &["auto", "always", "off"];
pub(super) const BROWSER_MODE_LABELS: &[&str] = &["On demand", "Always running", "Turned off"];

pub(super) fn startup_dialog_label(value: &str) -> &'static str {
    STARTUP_DIALOGS
        .iter()
        .position(|v| *v == value)
        .and_then(|i| STARTUP_DIALOG_LABELS.get(i).copied())
        .unwrap_or("None (Main Menu)")
}

pub(super) const CFG_TRIGGER_LABELS: &[&str] = &["Manual", "On Server Connect", "On Keybind"];
pub(super) const CFG_BIND_KEYS: &[&str] = &[
    "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
];

pub(super) const DISCORD_ELAPSED_MODES: &[&str] = &["0", "1", "2"];
pub(super) const DISCORD_ELAPSED_LABELS: &[&str] =
    &["Off", "Reset on map change", "Total client session"];

pub(super) fn discord_elapsed_label(value: &str) -> &'static str {
    DISCORD_ELAPSED_MODES
        .iter()
        .position(|v| *v == value)
        .and_then(|i| DISCORD_ELAPSED_LABELS.get(i).copied())
        .unwrap_or("Reset on map change")
}

const OTHER: &[OptionRow] = &[
    row(
        "discord_rpc",
        i18n::Key::OptionsRowDiscordRpc,
        Some(i18n::Key::OptionsTipDiscordRpc),
        Toggle,
    ),
    row(
        "cl_widescreen_fov",
        i18n::Key::OptionsRowClWidescreenFov,
        Some(i18n::Key::OptionsTipClWidescreenFov),
        Toggle,
    ),
    row(
        "discord_rpc_show_server",
        i18n::Key::OptionsRowDiscordRpcShowServer,
        Some(i18n::Key::OptionsTipDiscordRpcShowServer),
        Toggle,
    ),
    row(
        "discord_rpc_show_score",
        i18n::Key::OptionsRowDiscordRpcShowScore,
        Some(i18n::Key::OptionsTipDiscordRpcShowScore),
        Toggle,
    ),
    row(
        "discord_rpc_show_players",
        i18n::Key::OptionsRowDiscordRpcShowPlayers,
        Some(i18n::Key::OptionsTipDiscordRpcShowPlayers),
        Toggle,
    ),
    row(
        "ui_remember_windows",
        i18n::Key::OptionsRowUiRememberWindows,
        Some(i18n::Key::OptionsTipUiRememberWindows),
        Toggle,
    ),
];

/// Multiplayer Advanced rows. `enabled` marks runtime support.
pub(super) const ADVANCED_ROWS: &[OptionRow] = &[
    row(
        "cl_corpsestay",
        i18n::Key::OptionsRowClCorpsestay,
        None,
        Range(0.0, 600.0, 1.0),
    ),
    row(
        "mp_decals",
        i18n::Key::OptionsRowMpDecals,
        None,
        Range(0.0, 4096.0, 1.0),
    ),
    row(
        "max_shells",
        i18n::Key::OptionsRowMaxShells,
        None,
        Range(0.0, 500.0, 1.0),
    ),
    row(
        "max_smokepuffs",
        i18n::Key::OptionsRowMaxSmokepuffs,
        None,
        Range(0.0, 500.0, 1.0),
    ),
    row_off(
        "cl_smoke_quality",
        i18n::Key::OptionsRowClSmokeQuality,
        None,
        Choice(&["0", "1", "2"]),
    ),
    row(
        "cl_righthand",
        i18n::Key::OptionsRowClRighthand,
        None,
        Choice(&["0", "1"]),
    ),
    row_off(
        "cl_buymenu",
        i18n::Key::OptionsRowClBuymenu,
        None,
        Choice(&["0", "1"]),
    ),
    row(
        "cl_autowepswitch",
        i18n::Key::OptionsRowClAutowepswitch,
        None,
        Toggle,
    ),
    row(
        "cl_minmodels",
        i18n::Key::OptionsRowClMinmodels,
        None,
        Toggle,
    ),
    row(
        "hud_centerid",
        i18n::Key::OptionsRowClCentername,
        None,
        Toggle,
    ),
    row("cl_autohelp", i18n::Key::OptionsRowClAutohelp, None, Toggle),
    row(
        "cl_endgamescreenshot",
        i18n::Key::OptionsRowClEndgamescreenshot,
        None,
        Toggle,
    ),
    row(
        "cl_observercrosshair",
        i18n::Key::OptionsRowClObservercrosshair,
        None,
        Toggle,
    ),
    row(
        "cl_radartype",
        i18n::Key::OptionsRowClRadartype,
        None,
        Choice(&["0", "1"]),
    ),
    row("hud_radar", i18n::Key::OptionsRowHudRadar, None, Toggle),
    row(
        "cl_dynamiccrosshair",
        i18n::Key::OptionsRowClDynamiccrosshair,
        None,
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
pub(super) fn other_rows() -> &'static [OptionRow] {
    OTHER
}

pub(super) fn controls(page: usize) -> &'static [OptionRow] {
    match page {
        PAGE_MOUSE => MOUSE,
        PAGE_AUDIO => AUDIO,
        PAGE_VIDEO => VIDEO,
        PAGE_OTHER => OTHER,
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

/// Options window frame and primary tabs. Returns the page client area.
pub(super) fn frame(
    ui: &mut Widgets<'_>,
    r: Rect,
    page: usize,
    focus: f32,
    catalog: &i18n::Catalog,
) -> (Rect, Option<Rect>) {
    let (client, icon) = ui.frame_ex(
        r,
        catalog.t(i18n::Key::MenuOptions),
        (DRAG, Some(CLOSE), Some(RESIZE)),
        focus,
        true,
    );
    // Tabs measured at window y≈34; frame_ex client starts at y+30.
    let sheet = rect(client.x, r.y + 34.0, client.w, r.h - 72.0);
    let labels = MAIN_PAGES.map(|page| match page {
        PAGE_KEYBOARD => catalog.t(i18n::Key::OptionsChoiceControls),
        PAGE_GAME => catalog.t(i18n::Key::OptionsChoiceGame),
        PAGE_NETWORK => catalog.t(i18n::Key::NetworkTab),
        _ => translated_choice(catalog, PAGES[page]),
    });
    let active_page = if page == PAGE_MOUSE {
        PAGE_KEYBOARD
    } else {
        page
    };
    let selected = MAIN_PAGES
        .iter()
        .position(|&page| page == active_page)
        .unwrap_or(0);
    let page_r = ui.property_sheet_tabs(
        sheet,
        OPTION_TABS,
        &labels,
        selected,
        &tab_widths(&labels, sheet.w, TAB_WIDTHS),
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
        .unwrap_or("Custom")
}

pub(super) fn hisound_label(value: &str) -> &str {
    if value == "1" { "High" } else { "Low" }
}

pub(super) fn aspect_label(value: &str) -> &str {
    match value {
        "16:9" => "Widescreen (16:9)",
        "16:10" => "Widescreen (16:10)",
        "21:9" => "Ultrawide (21:9)",
        _ => "Normal (4:3)",
    }
}

pub(super) fn display_mode_label(value: &str) -> &str {
    match value {
        "fullscreen" => "Fullscreen",
        "borderless" => "Fullscreen Windowed",
        _ => "Windowed",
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
    if value == "1" { "Solid" } else { "Transparent" }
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
        caption(ui, rect(r.x + 24.0, r.y, r.w - 24.0, r.h), label, DISABLED);
    }
}

pub(super) fn draw_slider(
    ui: &mut Widgets<'_>,
    id: usize,
    r: Rect,
    fraction: f32,
    tip: &str,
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
    catalog: &i18n::Catalog,
) {
    let OptionRow(key, label, tip, kind, enabled) = spec;
    let label = catalog.t(*label);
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
            draw_slider(
                ui,
                id,
                track,
                fraction,
                tip.map_or(label, |key| catalog.t(key)),
                *enabled,
            );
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
            let value = translated_choice(catalog, display_choice(key, settings.get(key)));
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

pub(super) fn actions(
    files: &GameFiles,
    language: &Localization,
    catalog: &i18n::Catalog,
) -> Vec<(String, String)> {
    let translated = (catalog.code() != "en")
        .then(|| crate::localization::load_translated_tokens(files, catalog));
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
            use i18n::Key;
            let key = match label {
                "#Valve_Movement_Title" => Some(Key::OptionsFeedbackMovement),
                "#Valve_Communication_Title" => Some(Key::OptionsKeyboardCommunication),
                "#Cstrike_Menu_Title" => Some(Key::OptionsKeyboardMenus),
                "#Cstrike_Combat_Title" => Some(Key::OptionsKeyboardCombat),
                "#Valve_Miscellaneous_Title" => Some(Key::OptionsKeyboardMiscellaneous),
                _ if command == "quit" => Some(Key::BindsQuit),
                _ => BINDS
                    .iter()
                    .find(|(_, bound, _)| *bound == command)
                    .map(|&(_, _, key)| key),
            };
            let localized = translated.as_ref().and_then(|tokens| {
                let text = tokens.resolve(label);
                (text != label).then_some(text)
            });
            let resolved = localized
                .or_else(|| translated.as_ref().and(key).map(|key| catalog.t(key)))
                .unwrap_or_else(|| language.resolve(label));
            let label = if let Some((_, fallback)) = resolved
                .strip_prefix('#')
                .and_then(|token| token.split_once('_'))
            {
                key.map_or_else(
                    || fallback.trim_end_matches("_Title").replace('_', " "),
                    |key| catalog.t(key).to_owned(),
                )
            } else {
                resolved.to_owned()
            };
            entries.push((command.into(), label));
        }
    }
    if entries.is_empty() {
        entries.push((
            "blank".into(),
            catalog.t(i18n::Key::OptionsFeedbackMovement).into(),
        ));
    }
    for &(_, command, label) in BINDS {
        if !entries.iter().any(|(bound, _)| bound == command) {
            entries.push((command.into(), catalog.t(label).into()));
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
    catalog: &i18n::Catalog,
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
        .map_or_else(String::new, |&line| table.actions[line].1.to_uppercase());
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
        catalog.t(i18n::Key::OptionsKeyboardKeys),
        GOLD,
    );
    let first = start + usize::from(table.rows.get(start).is_some_and(|&line| blank(line)));
    for (n, &line) in table.rows.iter().skip(first).take(visible).enumerate() {
        let y = list.y + header + row * n as f32;
        let r = rect(list.x + 7.0, y, list.w - 28.0, row);
        let (command, label) = &table.actions[line];
        if blank(line) {
            caption_small(ui, r, &label.to_uppercase(), GOLD);
            continue;
        }
        let selected = line == table.selected;
        ui.hit(ROWS + line, r, true, "");
        if selected {
            ui.fill(r, PLATE);
        }
        caption(ui, rect(r.x + 6.0, y, keys_x - 19.0, row), label, WHITE);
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
                caption(
                    ui,
                    rect(x, y, 34.0, row),
                    &format!("+{}", total - index),
                    WHITE,
                );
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
            catalog.t(i18n::Key::OptionsKeyboardNoResults),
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
pub(super) fn crosshair_preview(ui: &mut Widgets<'_>, r: Rect, settings: &Settings) {
    ui.inset(r);
    ui.fill(
        rect(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0),
        [92, 78, 58, 255],
    );
    for i in 0..(r.h / 14.0) as usize {
        let y = r.y + 8.0 + i as f32 * 14.0;
        ui.fill(rect(r.x + 2.0, y, r.w - 4.0, 1.0), [70, 58, 42, 255]);
    }
    for part in crate::hud::crosshair([r.w, r.h], 6.0, settings.crosshair_style(1024.0)) {
        let x = part.min[0].max(1.0);
        let y = part.min[1].max(1.0);
        let w = (part.max[0].min(r.w - 1.0) - x).max(0.0);
        let h = (part.max[1].min(r.h - 1.0) - y).max(0.0);
        ui.fill(
            rect(r.x + x, r.y + y, w, h),
            part.color.map(|c| (c * 255.0).round() as u8),
        );
    }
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
pub(super) mod game;
pub(super) mod network;
pub(super) use advanced::Advanced;

pub(super) fn tab_widths(labels: &[&str], width: f32, nominal: &[f32]) -> Vec<f32> {
    let mut widths: Vec<_> = labels
        .iter()
        .zip(nominal)
        .map(|(label, &base)| base.max(label.chars().count() as f32 * 9.1 + 17.0))
        .collect();
    let available = (width - labels.len().saturating_sub(1) as f32).max(1.0);
    let total: f32 = widths.iter().sum();
    if total > available {
        for width in &mut widths {
            *width *= available / total;
        }
    }
    widths
}

pub(super) fn translated_choice<'a>(catalog: &'a i18n::Catalog, label: &'a str) -> &'a str {
    match label {
        "On demand" => catalog.t(i18n::Key::OptionsChoiceOnDemand),
        "Always running" => catalog.t(i18n::Key::OptionsChoiceAlwaysRunning),
        "Turned off" => catalog.t(i18n::Key::OptionsChoiceTurnedOff),
        "Multiplayer" => catalog.t(i18n::Key::OptionsChoiceMultiplayer),
        "Keyboard" => catalog.t(i18n::Key::OptionsChoiceKeyboard),
        "Mouse" => catalog.t(i18n::Key::OptionsChoiceMouse),
        "Audio" => catalog.t(i18n::Key::OptionsChoiceAudio),
        "Video" => catalog.t(i18n::Key::OptionsChoiceVideo),
        "Voice" => catalog.t(i18n::Key::OptionsChoiceVoice),
        "Other" => catalog.t(i18n::Key::OptionsChoiceOther),
        "Options" => catalog.t(i18n::Key::OptionsChoiceOptions),
        "Windowed" => catalog.t(i18n::Key::OptionsChoiceWindowed),
        "Auto-size" => catalog.t(i18n::Key::OptionsChoiceAutoSize),
        "Small" => catalog.t(i18n::Key::OptionsChoiceSmall),
        "Medium" => catalog.t(i18n::Key::OptionsChoiceMedium),
        "Large" => catalog.t(i18n::Key::OptionsChoiceLarge),
        "Custom" => catalog.t(i18n::Key::OptionsCrosshairCustomColor),
        "Green" => catalog.t(i18n::Key::OptionsChoiceGreen),
        "Red" => catalog.t(i18n::Key::OptionsChoiceRed),
        "Blue" => catalog.t(i18n::Key::OptionsChoiceBlue),
        "Yellow" => catalog.t(i18n::Key::OptionsChoiceYellow),
        "Ltblue" => catalog.t(i18n::Key::OptionsChoiceLtblue),
        "Orange" => catalog.t(i18n::Key::OptionsChoiceOrange),
        "Brown" => catalog.t(i18n::Key::OptionsChoiceBrown),
        "Ltgray" => catalog.t(i18n::Key::OptionsChoiceLtgray),
        "Dkgray" => catalog.t(i18n::Key::OptionsChoiceDkgray),
        "Startup" => catalog.t(i18n::Key::OptionsChoiceStartup),
        "Configs" => catalog.t(i18n::Key::OptionsChoiceConfigs),
        "Windows" => catalog.t(i18n::Key::OptionsChoiceWindows),
        "None (Main Menu)" => catalog.t(i18n::Key::OptionsChoiceNoneMainMenu),
        "Find Servers" => catalog.t(i18n::Key::OptionsChoiceFindServers),
        "Console" => catalog.t(i18n::Key::OptionsChoiceConsole),
        "Manual" => catalog.t(i18n::Key::OptionsChoiceManual),
        "On Server Connect" => catalog.t(i18n::Key::OptionsChoiceOnServerConnect),
        "On Keybind" => catalog.t(i18n::Key::OptionsChoiceOnKeybind),
        "Off" => catalog.t(i18n::Key::OptionsChoiceOff),
        "Reset on map change" => catalog.t(i18n::Key::OptionsChoiceResetOnMapChange),
        "Total client session" => catalog.t(i18n::Key::OptionsChoiceTotalClientSession),
        "High" => catalog.t(i18n::Key::OptionsChoiceHigh),
        "Low" => catalog.t(i18n::Key::OptionsChoiceLow),
        "Widescreen (16:9)" => catalog.t(i18n::Key::OptionsChoiceWidescreen169),
        "Widescreen (16:10)" => catalog.t(i18n::Key::OptionsChoiceWidescreen1610),
        "Ultrawide (21:9)" => catalog.t(i18n::Key::OptionsChoiceUltrawide219),
        "Normal (4:3)" => catalog.t(i18n::Key::OptionsChoiceNormal43),
        "Fullscreen" => catalog.t(i18n::Key::OptionsChoiceFullscreen),
        "Fullscreen Windowed" => catalog.t(i18n::Key::OptionsChoiceFullscreenWindowed),
        "Medium quality" => catalog.t(i18n::Key::OptionsChoiceMediumQuality),
        "Worst looking, fastest" => catalog.t(i18n::Key::OptionsChoiceWorstLookingFastest),
        "Best looking, slowest" => catalog.t(i18n::Key::OptionsChoiceBestLookingSlowest),
        "Left handed" => catalog.t(i18n::Key::OptionsChoiceLeftHanded),
        "Right handed" => catalog.t(i18n::Key::OptionsChoiceRightHanded),
        "Solid" => catalog.t(i18n::Key::OptionsChoiceSolid),
        "Transparent" => catalog.t(i18n::Key::OptionsChoiceTransparent),
        "VGUI menus" => catalog.t(i18n::Key::OptionsFeedbackVguiMenus),
        "Old style menus" => catalog.t(i18n::Key::OptionsFeedbackOldStyleMenus),
        _ => label,
    }
}

pub(super) fn translated_choices<'a>(
    catalog: &'a i18n::Catalog,
    labels: &[&'a str],
) -> Vec<&'a str> {
    labels
        .iter()
        .map(|label| translated_choice(catalog, label))
        .collect()
}
