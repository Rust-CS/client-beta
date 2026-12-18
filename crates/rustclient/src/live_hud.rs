//! Text notifications, chat, scoreboard and the classic CS 1.6 play HUD.

use crate::render_fx::FxRandom;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant};

use protocol::client::Client;
use protocol::temp_entity::TextMessage;

use crate::camera::Camera;
use crate::demo_player::info_value;
use crate::game_files::GameFiles;
use crate::hud::{
    HudRect, chat_font_height, chat_text, chat_text_width, glow_text, message_font_height, number,
    text, text_width,
};
use crate::hud_sprites::HudSprites;
use crate::kill_feed::{
    self, CustomIcon, DeathNotice, MAX_NOTICES, NOTICE_SECONDS, parse_death, rarity,
};
use crate::live::WeaponSlot;
use crate::overview::Overview;
use crate::weapon_menu::{WeaponMenu, sprite_key};
use glam::Vec3;

/// How often the Geiger counter may click; the stock HUD tries each frame.
const GEIGER_TICK: Duration = Duration::from_millis(10);
/// For a range above the first number: the chance in 128 of each of two
/// throws, the loudness and how many samples are picked from.
const GEIGER: [(u16, i32, f32, u8); 12] = [
    (800, 0, 0.0, 2),
    (600, 2, 0.4, 2),
    (500, 4, 0.5, 2),
    (400, 8, 0.6, 3),
    (300, 8, 0.7, 3),
    (200, 28, 0.78, 3),
    (150, 40, 0.8, 3),
    (100, 60, 0.85, 3),
    (75, 80, 0.9, 3),
    (50, 90, 0.95, 2),
    (25, 95, 1.0, 2),
    (0, 95, 1.0, 2),
];
const HIDE_WEAPONS: u8 = 1 << 0;
const HIDE_ALL: u8 = 1 << 2;
const HIDE_HEALTH: u8 = 1 << 3;
const HIDE_TIMER: u8 = 1 << 4;
const HIDE_MONEY: u8 = 1 << 5;
const HIDE_CROSSHAIR: u8 = 1 << 6;
/// Scout, SG 550, AWP and G3SG1: no crosshair without the scope either.
const SNIPER_RIFLES: [u8; 4] = [3, 13, 18, 24];

const ITEM_NIGHTVISION: u8 = 1 << 0;
const ITEM_DEFUSER: u8 = 1 << 1;

/// The play HUD is drawn pixel for pixel, as the 640 sprites are on any
/// screen at least that wide.
const SPRITE_SCALE: f32 = 1.0;
/// How far under the middle of the screen the plant/defuse bar starts, in
/// pixels at any resolution.
const BAR_BELOW_CENTER: f32 = 64.0;
const BAR_FRAME_ALPHA: f32 = 0.32;
/// `text` scale for messages and menus over the play HUD (14 px).
const TEXT_SCALE: f32 = 1.3;
/// `hud_drawhistory_time`.
const HISTORY_TIME: Duration = Duration::from_secs(5);

/// A picked up weapon or ammo, shown on the right (`CHudAmmoHistory`).
struct Pickup {
    sprite: String,
    count: Option<u8>,
    expires: Instant,
}

/// NextClient / CS 1.6 `con_color "255 180 30"` default chat text color (`\x01`).
const CHAT_COLOR_DEFAULT: [f32; 4] = [1.0, 180.0 / 255.0, 30.0 / 255.0, 1.0];
/// NextClient / CS 1.6 `g_LocationColor` (`{ 0.0, 0.8, 0.0 }` / `0 204 0`) for `\x04`.
const CHAT_COLOR_GREEN: [f32; 4] = [0.0, 0.8, 0.0, 1.0];
/// `ClientScheme.res` `"team1"` Terrorist red (`\x03`).
const CHAT_COLOR_TEAM_T: [f32; 4] = [1.0, 64.0 / 255.0, 64.0 / 255.0, 1.0];
/// `ClientScheme.res` `"team2"` Counter-Terrorist blue (`\x03`).
const CHAT_COLOR_TEAM_CT: [f32; 4] = [153.0 / 255.0, 204.0 / 255.0, 1.0, 1.0];
/// `ClientScheme.res` `"team0"` Spectator / unassigned gray (`\x03`).
const CHAT_COLOR_TEAM_SPEC: [f32; 4] = [204.0 / 255.0, 204.0 / 255.0, 204.0 / 255.0, 1.0];
/// `LINE_START` in CS 1.6 `CHudSayText`.
const CHAT_MARGIN_X: f32 = 10.0;
/// `MAX_LINES` in CS 1.6 `CHudSayText`.
const CHAT_MAX_LINES: usize = 5;
/// `MAX_STATUSBAR_LINES` and `MAX_STATUSBAR_VALUES`.
const STATUS_LINES: usize = 2;
const STATUS_VALUES: usize = 8;

/// Where the status bar's first line starts: `YRES(36)` and 4 above the bottom.
fn status_bar_top(height: f32) -> f32 {
    height - height * (36.0 / 480.0) - 4.0 - chat_font_height(height)
}

#[derive(Clone, Debug, PartialEq)]
struct ChatSegment {
    text: String,
    color: [f32; 4],
}

struct Notice {
    text: String,
    segments: Vec<ChatSegment>,
    expires: Instant,
}

/// Draws a GoldSrc `client_textmessage` the way the stock `CHudMessage` does, with the
/// engine font and additive blending: effect 0 fades in, holds and fades out; effect 1
/// is the same with an occasional whole-message flicker in the second color; effect 2
/// writes the text out one character per `fade_in` seconds, each character cooling from
/// the second color to the first over `effect_time`.
fn draw_text_message(
    rects: &mut Vec<HudRect>,
    message: &TextMessage,
    text: &str,
    size: [f32; 2],
    px: f32,
    t: f32,
    flicker: bool,
) {
    let base = message.color.map(|n| f32::from(n) / 255.0);
    let high = message.highlight.map(|n| f32::from(n) / 255.0);
    let lines: Vec<&str> = text.lines().collect();
    let widths: Vec<f32> = lines.iter().map(|l| chat_text_width(l, px)).collect();
    let total_width = widths.iter().copied().fold(0.0, f32::max);
    let total_height = lines.len() as f32 * px;
    let [mx, my] = message.position;

    let y0 = if my == -1.0 {
        (size[1] - total_height) * 0.5
    } else if my < 0.0 {
        (1.0 + my) * size[1] - total_height
    } else {
        my * size[1]
    }
    .min(size[1] - total_height)
    .max(0.0);

    let chars = text.chars().count() as f32;
    let (fade_time, blend_all) = match message.effect {
        2 => {
            let fade_time = message.fade_in * chars + message.hold;
            let blend = if t > fade_time && message.fade_out > 0.0 {
                (t - fade_time) / message.fade_out
            } else {
                0.0
            };
            (fade_time, blend)
        }
        _ => {
            let fade_time = message.fade_in + message.hold;
            let blend = if t < message.fade_in {
                (message.fade_in - t) / message.fade_in
            } else if t > fade_time {
                if message.fade_out > 0.0 {
                    (t - fade_time) / message.fade_out
                } else {
                    1.0
                }
            } else {
                0.0
            };
            (fade_time, blend)
        }
    };
    let scale = |color: [f32; 4], blend: f32| {
        let k = 1.0 - blend.clamp(0.0, 1.0);
        [color[0] * k, color[1] * k, color[2] * k, 1.0]
    };

    let mut char_time = 0.0f32;
    for (row, line) in lines.iter().enumerate() {
        let width = widths[row];
        let x = if mx == -1.0 {
            (size[0] - width) * 0.5
        } else if mx < 0.0 {
            (1.0 + mx) * size[0] - total_width
        } else {
            mx * size[0]
        };
        let mut pen = x.min(size[0] - width).max(0.0);
        let y = (y0 + row as f32 * px).round();
        for ch in line.chars() {
            let mut buf = [0u8; 4];
            let glyph = ch.encode_utf8(&mut buf);
            let advance = chat_text_width(glyph, px);
            let color = match message.effect {
                2 => {
                    char_time += message.fade_in;
                    if char_time > t {
                        None
                    } else if t > fade_time {
                        Some(scale(base, blend_all))
                    } else {
                        let delta = t - char_time;
                        if delta > message.effect_time {
                            Some(base)
                        } else {
                            // Second color cooling into the first.
                            let k = if message.effect_time > 0.0 {
                                (delta / message.effect_time).clamp(0.0, 1.0)
                            } else {
                                1.0
                            };
                            Some([
                                high[0] * (1.0 - k) + base[0] * k,
                                high[1] * (1.0 - k) + base[1] * k,
                                high[2] * (1.0 - k) + base[2] * k,
                                1.0,
                            ])
                        }
                    }
                }
                _ => Some(scale(base, blend_all)),
            };
            let start = rects.len();
            if let Some(color) = color {
                glow_text(rects, glyph, [pen, y], px, color);
            }
            if message.effect == 1 && flicker {
                glow_text(rects, glyph, [pen, y], px, [high[0], high[1], high[2], 1.0]);
            }
            for rect in &mut rects[start..] {
                rect.additive = true;
            }
            pen += advance;
        }
    }
}

fn parse_chat_segments(raw: &str, team_color: [f32; 4]) -> (String, Vec<ChatSegment>) {
    let mut color = CHAT_COLOR_DEFAULT;
    let mut segments: Vec<ChatSegment> = Vec::new();
    let mut current = String::new();
    let mut plain = String::new();
    let mut count = 0usize;

    for ch in raw.chars() {
        match ch {
            '\x01' => {
                if !current.is_empty() {
                    segments.push(ChatSegment {
                        text: std::mem::take(&mut current),
                        color,
                    });
                }
                color = CHAT_COLOR_DEFAULT;
            }
            '\x03' => {
                if !current.is_empty() {
                    segments.push(ChatSegment {
                        text: std::mem::take(&mut current),
                        color,
                    });
                }
                color = team_color;
            }
            '\x04' => {
                if !current.is_empty() {
                    segments.push(ChatSegment {
                        text: std::mem::take(&mut current),
                        color,
                    });
                }
                color = CHAT_COLOR_GREEN;
            }
            c if c.is_control() && c != '\n' => {}
            c => {
                if count >= 512 {
                    break;
                }
                count += 1;
                current.push(c);
                plain.push(c);
            }
        }
    }
    if !current.is_empty() {
        segments.push(ChatSegment {
            text: current,
            color,
        });
    }
    (plain, segments)
}

const SCORE_DEAD: u8 = 1 << 0;
const SCORE_BOMB: u8 = 1 << 1;
const SCORE_VIP: u8 = 1 << 2;

#[derive(Default)]
struct Score {
    team: String,
    frags: i16,
    deaths: i16,
    attrib: u8,
    /// `HealthInfo` / `Account`, which servers send for teammates.
    health: Option<i32>,
    money: Option<i32>,
}

/// Where the map views show the watched player's world: left, top, width
/// and height, in whole pixels.
pub fn spectator_inset_rect(size: [f32; 2]) -> [f32; 4] {
    let height = (size[1] * 0.32).round();
    [
        (size[1] * 0.02).round(),
        (size[1] * 0.16).round(),
        (height * 4.0 / 3.0).round().min(size[0] * 0.5),
        height,
    ]
}

/// A mark on the spectator's map.
pub struct OverviewBlip {
    pub position: [f32; 2],
    /// 0 terrorist, 1 counter-terrorist, 2 the bomb, 3 a hostage.
    pub kind: u8,
    pub is_target: bool,
    /// Written under a player with `spec_drawnames`.
    pub name: Option<String>,
}

impl OverviewBlip {
    /// The bomb or a hostage.
    pub fn object(position: [f32; 2], kind: u8) -> Self {
        Self {
            position,
            kind,
            is_target: false,
            name: None,
        }
    }
}

/// Classic GoldSrc center/left text menu from `ShowMenu`.
#[derive(Clone)]
pub struct ServerMenu {
    pub slots: u16,
    pub body: String,
    expires: Option<Instant>,
}

pub struct PlayerStatus {
    pub health: i32,
    pub playable: bool,
    pub spectator_mode: i32,
    pub spectator_target: String,
    /// 1-based entity / score slot of the watched player (`iuser2`).
    pub spectator_target_id: u8,
    pub fov: f32,
    /// When health last changed — flash the number briefly.
    pub health_flash_until: Option<Instant>,
}

impl Default for PlayerStatus {
    fn default() -> Self {
        Self {
            health: 100,
            playable: false,
            spectator_mode: 0,
            spectator_target: String::new(),
            spectator_target_id: 0,
            fov: 90.0,
            health_flash_until: None,
        }
    }
}

struct ScreenFade {
    started: Instant,
    duration: Duration,
    hold: Duration,
    color: [f32; 4],
    fade_out: bool,
    stay: bool,
    /// `FFADE_MODULATE` (bit 1): multiply-ish darken instead of alpha blend.
    modulate: bool,
}

struct ScreenShake {
    started: Instant,
    duration: Duration,
    /// Max world-unit offset at the start of the shake.
    amplitude: f32,
    /// Oscillations per second.
    frequency: f32,
}

/// Temporary switch: hides the live HUD radar disc. Set to `false` to restore it.
const RADAR_TEMP_DISABLED: bool = true;

/// A radar blip in player-local space (forward/right meters approx.).
#[derive(Clone, Copy)]
pub struct RadarBlip {
    pub forward: f32,
    pub right: f32,
    pub friendly: bool,
    /// Bomb / C4 marker (yellow on the classic radar).
    pub bomb: bool,
    /// Hostage marker.
    pub hostage: bool,
}

pub struct LiveHud {
    titles: HashMap<String, String>,
    language_revision: Option<u64>,
    catalog: Option<i18n::Catalog>,
    sentences: HashMap<String, String>,
    feed: VecDeque<Notice>,
    center: Option<Notice>,
    channels: BTreeMap<u8, (TextMessage, Notice, Instant)>,
    /// Next DHUD slot; director messages carry no channel, so they rotate over several.
    dhud_next: u8,
    scores: BTreeMap<u8, Score>,
    pub chat: Option<String>,
    /// When true, Enter sends `say_team` instead of `say`.
    pub chat_team: bool,
    /// The command the typed line is for, when it is not chat.
    pub chat_to: Option<String>,
    /// The server named that command, so the line stays out of the console.
    pub chat_from_server: bool,
    pub scoreboard: bool,
    avatars: AvatarAtlas,
    money: i32,
    money_blink_until: Option<Instant>,
    /// Last money delta for the +/- popup (`CHudMoney::m_iDelta`).
    money_delta: i32,
    money_delta_until: Option<Instant>,
    armor: i16,
    /// 0 = kevlar, 1 = vest+helm.
    armor_type: u8,
    hide: u8,
    clip: i8,
    ammo_types: [u8; 32],
    ammo_type: Option<u8>,
    weapon_id: u8,
    weapon_name: String,
    /// Bare weapon stem for ammo icon lookup (`ak47` → `ammo_ak47`).
    weapon_key: String,
    /// `WeaponList` by id: bare name and ammo type.
    pub weapon_menu: WeaponMenu,
    /// A weapon was named whose sprites are not in the atlas yet.
    sprites_stale: bool,
    history: Vec<Pickup>,
    round_deadline: Option<Instant>,
    show_timer: bool,
    menu: Option<ServerMenu>,
    menu_chunks: Vec<u8>,
    pub status: PlayerStatus,
    buy_zone: bool,
    icons: BTreeMap<String, [u8; 3]>,
    team_score: (i16, i16),
    fade: Option<ScreenFade>,
    /// How hard each arc of the damage indicator still shows: ahead, right,
    /// behind, left, as of `pain_at`.
    pain: [f32; 4],
    pain_at: Instant,
    pending_damage: Option<[f32; 3]>,
    radar: Vec<RadarBlip>,
    /// `hud_radar` cvar — Options → Multiplayer.
    pub radar_enabled: bool,
    hud_scale: std::cell::Cell<f32>,
    /// `hud_centerid` 1 writes the aimed-at name under the crosshair.
    name_centered: std::cell::Cell<bool>,
    /// `cl_radartype` 1 → solid/opaque radar sprite.
    pub radar_solid: bool,
    /// Plant/defuse progress: (deadline, total duration).
    bar: Option<(Instant, Duration)>,
    /// Bot / objective caption progress (0–100) from `BotProgress`.
    bot_progress: Option<(u8, String)>,
    nightvision: bool,
    /// The game menu the server last asked for, until the shell opens it;
    /// 0 closes the buy menu.
    vgui_menu: Option<(u8, u16)>,
    flash_battery: u8,
    spec_health: i32,
    /// Strip map title for SpectatorGUI (`Map: de_inferno`).
    map_label: String,
    item_status: u8,
    location: String,
    locations: BTreeMap<u8, String>,
    scenario: Option<String>,
    server_name: String,
    /// Raw bytes: a chunk boundary may fall inside a UTF-8 character.
    motd_chunks: Vec<u8>,
    /// Completed MOTD ready for the VGUI page: (title, body).
    pub pending_motd: Option<(String, String)>,
    /// Radio / round sounds as `(sound/<path>.wav, pitch, volume)`.
    pub pending_sounds: VecDeque<(String, i32, f32)>,
    train: u8,
    /// Distance to the nearest radiation, as `Geiger` says; 0 for none.
    geiger_range: u16,
    geiger_at: Instant,
    geiger_random: FxRandom,
    /// Lines echoed to the client console (`HUD_PRINTCONSOLE`, `HUD_PRINTNOTIFY`, `SayText`).
    pub pending_console: VecDeque<String>,
    /// The status bar as the server filled it: templates and their values.
    status_lines: [String; STATUS_LINES],
    status_values: [i16; STATUS_VALUES],
    /// World origin of dropped/planted C4 for the radar.
    bomb_origin: Option<[f32; 3]>,
    bomb_planted: bool,
    /// Forced crosshair from the `Crosshair` usermsg (overrides hide briefly).
    force_crosshair: bool,
    /// Hostage world positions keyed by hostage id.
    hostages: BTreeMap<u8, [f32; 3]>,
    shake: Option<ScreenShake>,
    flashlight_on: bool,
    flashlight_battery: u8,
    allow_spec: bool,
    /// 0 = clear, 1 = rain, 2 = snow (`ReceiveW`).
    weather: u8,
    /// Players currently marked as talking via `BotVoice` or `svc_voicedata`.
    talking: BTreeMap<u8, Instant>,
    /// True while the local player is holding `+voicerecord` with voice enabled.
    pub local_talking: bool,
    /// Client-side corpses from `ClCorpse`.
    corpses: Vec<ClientCorpse>,
    /// Optional fog tint from the `Fog` usermsg (rgb + density).
    fog: Option<([f32; 3], f32)>,
    /// Classic `sprites/hud.txt` chrome (digits, cross, dollar, …).
    sprites: Option<HudSprites>,
    /// Top-right kill feed with weapon sprites (`CHudDeathNotice`).
    death_notices: VecDeque<DeathNotice>,
    /// The server's own weapon icon for the next death message.
    next_death_icon: Option<CustomIcon>,
    /// Where server sprites are found.
    files: GameFiles,
    /// `net_graph` samples: inbound bytes + latency ms.
    pub net_graph: Vec<(u16, u16)>,
    /// 0 off, 1 compact+text, 2 text+bars, 3 text+loss/choke.
    pub net_graph_mode: u8,
    pub net_latency_ms: u16,
    pub net_fps: f32,
    pub net_in_bytes: u16,
    pub net_out_bytes: u16,
    pub net_in_kbs: f32,
    pub net_out_kbs: f32,
    pub net_updaterate: f32,
    pub net_cmdrate: f32,
    pub net_loss: f32,
    pub net_choke: f32,
    /// Client-side spectator options panel (duck / `spec_menu`).
    pub spec_menu_open: bool,
    /// Currently expanded dropdown in the bottom spectator bar.
    pub spec_popup: SpecPopup,
    /// Physical cursor position while the spectator bar is open.
    pub spec_cursor: [f32; 2],
    /// Picture-in-picture overview inset (`spec_mode` PIP / Options).
    pub spec_pip: bool,
    /// `spec_autodirector`: the server picks targets and the chase views
    /// frame them.
    pub spec_auto_director: bool,
    /// The camera of a map view, which the overview is drawn through.
    map_view: Option<Camera>,
    /// Loaded `overviews/<map>` layer for map / inset modes.
    overview: Option<Overview>,
    /// The map it was looked for, found or not.
    overview_map: Option<String>,
    /// Bumps when the overview BMP is replaced (GPU upload gate).
    overview_gen: u64,
    /// World positions for overview blips: (x, y, kind, is_target).
    /// kind: 0 = T, 1 = CT, 2 = bomb, 3 = hostage.
    overview_blips: Vec<OverviewBlip>,
    /// Watched player facing cone: world (x, y, yaw_degrees).
    overview_focus: Option<(f32, f32, f32)>,
}

/// Active dropdown popup inside the bottom spectator bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpecPopup {
    #[default]
    None,
    Options,
    Players,
    Modes,
}

/// Action emitted by clicking inside the interactive spectator menu bar/popups.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpecAction {
    Close,
    TogglePip,
    ToggleScores,
    ToggleDirector,
    PrevPlayer,
    NextPlayer,
    SelectPlayer(String),
    SelectMode(i32),
}

/// A body left behind after a player dies (ClCorpse usermsg).
#[derive(Clone)]
pub struct ClientCorpse {
    pub model: String,
    pub origin: [f32; 3],
    pub angles: [f32; 3],
    pub sequence: u8,
    pub body: u8,
    pub anim_started: Instant,
}

/// The longest `ShowMenu` text kept, in bytes. Stock keeps 511.
const MENU_MAX_BYTES: usize = 1024;
const MENU_WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

/// The colour a menu's `\\x` switches to: stock's `w`, `y`, `r` and `d`, and our
/// own `g`, `b`, `c`, `o` and `p`.
fn menu_color(code: char) -> Option<[f32; 4]> {
    let [r, g, b] = match code {
        'w' => return Some(MENU_WHITE),
        'y' => [255, 190, 60],
        'r' => [255, 32, 8],
        'd' => [106, 106, 106],
        'g' => [100, 255, 100],
        'b' => [110, 160, 255],
        'c' => [100, 230, 255],
        'o' => [255, 160, 0],
        'p' => [200, 130, 255],
        _ => return None,
    };
    Some(rgb_color([r, g, b]))
}

fn rgb_color(rgb: [u8; 3]) -> [f32; 4] {
    let [r, g, b] = rgb.map(|value| f32::from(value) / 255.0);
    [r, g, b, 1.0]
}

/// The colour of `\\#RRGGBB`, taking the six digits only if all are there.
fn menu_hex_color(chars: &mut std::str::Chars<'_>) -> Option<[f32; 4]> {
    let digits = chars.as_str().get(..6)?;
    if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    chars.nth(5);
    let [_, r, g, b] = value.to_be_bytes();
    Some(rgb_color([r, g, b]))
}

/// The stock plant/defuse bar: half the screen wide, a thin frame with nothing
/// behind it, and a solid strip inside. Sizes are pixels at HUD scale 1. It
/// takes the HUD colour but not its opacity: stock does not dim the bar.
fn progress_bar(
    screen_width: f32,
    y: f32,
    scale: f32,
    fraction: f32,
    color: [f32; 4],
    rects: &mut Vec<HudRect>,
) {
    let x = (screen_width * 0.25).floor();
    let width = (screen_width * 0.5).floor();
    let line = scale.round().max(1.0);
    let height = (10.0 * scale).round();
    let inset = (2.0 * scale).round();
    let mut glow = |min: [f32; 2], max: [f32; 2], alpha: f32| {
        rects.push(HudRect {
            additive: true,
            ..HudRect::solid(min, max, [color[0], color[1], color[2], alpha])
        });
    };
    let (right, bottom) = (x + width, y + height);
    glow([x, y], [right, y + line], BAR_FRAME_ALPHA);
    glow([x, bottom - line], [right, bottom], BAR_FRAME_ALPHA);
    glow([x, y + line], [x + line, bottom - line], BAR_FRAME_ALPHA);
    glow(
        [right - line, y + line],
        [right, bottom - line],
        BAR_FRAME_ALPHA,
    );
    let filled = (fraction.clamp(0.0, 1.0) * (width - inset * 2.0)).floor();
    if filled > 0.0 {
        glow(
            [x + inset, y + inset],
            [x + inset + filled, bottom - inset],
            1.0,
        );
    }
}

impl LiveHud {
    fn base_titles(files: &GameFiles) -> HashMap<String, String> {
        let mut titles = HashMap::new();
        if let Some(bytes) = files.find("titles.txt").and_then(|p| std::fs::read(p).ok()) {
            let source = String::from_utf8_lossy(&bytes);
            let mut key = "";
            let mut body = None::<String>;
            for line in source.lines().map(str::trim) {
                match line {
                    "{" => body = Some(String::new()),
                    "}" => {
                        if let Some(body) = body.take() {
                            titles.insert(
                                key.trim_start_matches('#').to_ascii_lowercase(),
                                body.trim_end().to_owned(),
                            );
                        }
                    }
                    line if body.is_some() => {
                        let body = body.as_mut().unwrap();
                        body.push_str(line);
                        body.push('\n');
                    }
                    line if !line.is_empty() && !line.starts_with(['/', '$']) => key = line,
                    _ => {}
                }
            }
        }
        titles
    }

    pub fn sync_language(&mut self, files: &GameFiles, i18n: &i18n::I18n) {
        if self.language_revision == Some(i18n.revision()) {
            return;
        }
        self.language_revision = Some(i18n.revision());
        self.catalog = Some(i18n.active().clone());
        self.titles = Self::base_titles(files);
        crate::localization::load_titles(files, i18n.active(), &mut self.titles);
    }

    fn catalog(&self) -> &i18n::Catalog {
        static ENGLISH: std::sync::OnceLock<i18n::Catalog> = std::sync::OnceLock::new();
        self.catalog.as_ref().unwrap_or_else(|| {
            ENGLISH.get_or_init(|| i18n::I18n::load("en", None).active().clone())
        })
    }

    pub fn new(files: &GameFiles) -> Self {
        let titles = Self::base_titles(files);
        let mut sentences = HashMap::new();
        if let Some(path) = files.find("sound/sentences.txt")
            && let Ok(bytes) = std::fs::read(path)
        {
            for line in String::from_utf8_lossy(&bytes).lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with("//") || line.starts_with('#') {
                    continue;
                }
                let mut parts = line.split_whitespace();
                if let (Some(key), Some(sample)) = (parts.next(), parts.next()) {
                    sentences.insert(key.to_ascii_uppercase(), sample.to_owned());
                }
            }
        }
        Self {
            titles,
            language_revision: None,
            catalog: None,
            sentences,
            feed: VecDeque::new(),
            center: None,
            channels: BTreeMap::new(),
            dhud_next: 0,
            scores: BTreeMap::new(),
            chat: None,
            chat_team: false,
            chat_to: None,
            chat_from_server: false,
            scoreboard: false,
            avatars: AvatarAtlas::default(),
            money: 0,
            money_blink_until: None,
            money_delta: 0,
            money_delta_until: None,
            armor: 0,
            armor_type: 0,
            hide: 0,
            clip: -1,
            ammo_types: [0; 32],
            ammo_type: None,
            weapon_id: 0,
            weapon_name: String::new(),
            weapon_key: String::new(),
            weapon_menu: WeaponMenu::default(),
            sprites_stale: false,
            history: Vec::new(),
            round_deadline: None,
            show_timer: true,
            menu: None,
            menu_chunks: Vec::new(),
            status: PlayerStatus::default(),
            buy_zone: false,
            icons: BTreeMap::new(),
            team_score: (0, 0),
            fade: None,
            pain: [0.0; 4],
            pain_at: Instant::now(),
            pending_damage: None,
            radar: Vec::new(),
            radar_enabled: true,
            hud_scale: std::cell::Cell::new(1.0),
            name_centered: Default::default(),
            radar_solid: false,
            bar: None,
            bot_progress: None,
            nightvision: false,
            vgui_menu: None,
            flash_battery: 99,
            spec_health: 0,
            map_label: String::new(),
            item_status: 0,
            location: String::new(),
            locations: BTreeMap::new(),
            scenario: None,
            server_name: String::new(),
            motd_chunks: Vec::new(),
            pending_motd: None,
            pending_sounds: VecDeque::new(),
            train: 0,
            geiger_range: 0,
            geiger_at: Instant::now(),
            geiger_random: FxRandom::default(),
            pending_console: VecDeque::new(),
            status_lines: Default::default(),
            status_values: [0; STATUS_VALUES],
            bomb_origin: None,
            bomb_planted: false,
            force_crosshair: false,
            hostages: BTreeMap::new(),
            shake: None,
            flashlight_on: false,
            flashlight_battery: 100,
            allow_spec: true,
            weather: 0,
            talking: BTreeMap::new(),
            local_talking: false,
            corpses: Vec::new(),
            fog: None,
            sprites: HudSprites::load(files),
            death_notices: VecDeque::new(),
            next_death_icon: None,
            files: files.clone(),
            net_graph: Vec::new(),
            net_graph_mode: 0,
            net_fps: 0.0,
            net_in_bytes: 0,
            net_out_bytes: 0,
            net_in_kbs: 0.0,
            net_out_kbs: 0.0,
            net_updaterate: 0.0,
            net_cmdrate: 0.0,
            net_loss: 0.0,
            net_choke: 0.0,
            net_latency_ms: 0,
            spec_menu_open: false,
            spec_popup: SpecPopup::None,
            spec_cursor: [0.0, 0.0],
            // CS inset overview is on by default while observing.
            spec_pip: true,
            spec_auto_director: true,
            map_view: None,
            overview: None,
            overview_map: None,
            overview_gen: 0,
            overview_blips: Vec::new(),
            overview_focus: None,
        }
    }

    /// Packed HUD sprite atlas for the wgpu HUD pass, when `hud.txt` loaded.
    pub(crate) fn preview(files: &GameFiles) -> Self {
        let mut hud = Self::new(files);
        hud.status.playable = true;
        hud.armor = 100;
        hud.armor_type = 2;
        hud.money = 4600;
        hud.clip = 30;
        hud.ammo_type = Some(2);
        hud.ammo_types[2] = 90;
        hud.weapon_key = "ak47".into();
        hud.buy_zone = true;
        hud.flashlight_battery = 80;
        hud
    }

    pub fn set_center_names(&self, center: bool) {
        self.name_centered.set(center);
    }

    pub fn set_hud_scale(&self, scale: f32) {
        self.hud_scale.set(scale.clamp(0.75, 1.5));
    }

    pub(crate) fn draw_preview(&mut self, size: [f32; 2], color: [f32; 4]) -> Vec<HudRect> {
        let client = Client::default();
        self.round_deadline = Some(Instant::now() + Duration::from_secs(104));
        self.user_message("TextMsg", b"\x04Hello, World!\0", &client);
        let mut rects = Vec::new();
        self.draw(size, &client, &mut rects, color);
        rects
    }

    pub fn sprite_atlas(&self) -> Option<(&[u8], [u32; 2], u64)> {
        self.sprites.as_ref().map(|sprites| {
            (
                sprites.atlas.as_slice(),
                sprites.atlas_size,
                sprites.revision,
            )
        })
    }

    /// Drops the bodies that have lain for `cl_corpsestay` seconds.
    pub fn prune_corpses(&mut self, stay: f32) {
        self.corpses
            .retain(|corpse| corpse.anim_started.elapsed().as_secs_f32() < stay);
    }

    pub fn corpses(&self) -> impl Iterator<Item = &ClientCorpse> {
        self.corpses.iter()
    }

    /// Decaying GoldSrc view shake: (origin offset xyz, pitch/yaw/roll add).
    pub fn shake_offset(&self) -> ([f32; 3], [f32; 3]) {
        let Some(shake) = &self.shake else {
            return ([0.0; 3], [0.0; 3]);
        };
        let elapsed = shake.started.elapsed().as_secs_f32();
        let total = shake.duration.as_secs_f32().max(0.001);
        if elapsed >= total || shake.amplitude <= 0.0 {
            return ([0.0; 3], [0.0; 3]);
        }
        let falloff = 1.0 - elapsed / total;
        let amp = shake.amplitude * falloff;
        let phase = elapsed * shake.frequency * std::f32::consts::TAU;
        let x = phase.sin() * amp;
        let y = (phase * 1.3).cos() * amp;
        let z = (phase * 0.7).sin() * amp * 0.35;
        let pitch = (phase * 1.1).sin() * amp * 0.15;
        let yaw = (phase * 0.9).cos() * amp * 0.12;
        let roll = (phase * 1.7).sin() * amp * 0.08;
        ([x, y, z], [pitch, yaw, roll])
    }

    /// The menu asked for and the slots it allows.
    pub fn take_vgui_menu(&mut self) -> Option<(u8, u16)> {
        self.vgui_menu.take()
    }

    /// Whether the player stands where the buy menu opens.
    pub fn can_buy(&self) -> bool {
        self.buy_zone && self.status.playable && self.status.health > 0
    }

    pub fn nightvision(&self) -> bool {
        self.nightvision
    }

    /// `ReceiveW` precipitation: 0 clear, 1 rain, 2 snow.
    pub fn weather(&self) -> u8 {
        self.weather
    }

    fn title<'a>(&'a self, text: &'a str) -> &'a str {
        let find = |text: &'a str| {
            text.strip_prefix('#')
                .and_then(|key| {
                    self.titles
                        .get(&key.to_ascii_lowercase())
                        .map(String::as_str)
                })
                .unwrap_or(text)
        };
        find(find(text))
    }

    /// A server message's template, or its `#` title, with `%s` and `%s1`
    /// to `%s4` replaced by the arguments.
    fn filled(&self, template: &str, args: &[std::borrow::Cow<str>]) -> String {
        let mut message = String::new();
        for (index, part) in self.title(template).split("%s").enumerate() {
            let (argument, part) = match part.as_bytes().first() {
                Some(digit @ b'1'..=b'4') if index > 0 => (usize::from(*digit - b'1'), &part[1..]),
                _ => (index.saturating_sub(1), part),
            };
            if index > 0
                && let Some(value) = args.get(argument)
            {
                message.push_str(self.title(value.trim()));
            }
            message.push_str(part);
        }
        message
    }

    pub fn print(&mut self, message: &str, center: bool) {
        let message = self.title(message.trim());
        let (text, segments) = parse_chat_segments(&message, CHAT_COLOR_TEAM_SPEC);
        if text.is_empty() {
            return;
        }
        let notice = Notice {
            text,
            segments,
            expires: Instant::now() + Duration::from_secs(if center { 5 } else { 10 }),
        };
        if center {
            self.center = Some(notice);
        } else {
            self.feed.push_back(notice);
            if self.feed.len() > CHAT_MAX_LINES {
                self.feed.pop_front();
            }
        }
    }

    fn team_color(&self, player_id: u8) -> [f32; 4] {
        match self.team_of(player_id) {
            Some("TERRORIST") => CHAT_COLOR_TEAM_T,
            Some("CT") => CHAT_COLOR_TEAM_CT,
            _ => CHAT_COLOR_TEAM_SPEC,
        }
    }

    pub fn print_chat(&mut self, message: &str, sender_id: u8) {
        let team_color = self.team_color(sender_id);
        let message = self.title(message.trim_end_matches(['\r', '\n']));
        let (text, segments) = parse_chat_segments(&message, team_color);
        if text.is_empty() {
            return;
        }
        self.pending_console.push_back(text.clone());
        let notice = Notice {
            text,
            segments,
            expires: Instant::now() + Duration::from_secs(10),
        };
        self.feed.push_back(notice);
        if self.feed.len() > CHAT_MAX_LINES {
            self.feed.pop_front();
        }
    }

    /// Shows a DHUD message on one of `DHUD_CHANNELS` rotating slots, so several can coexist.
    pub fn director_text(&mut self, mut message: TextMessage) {
        const DHUD_CHANNELS: u8 = 8;
        message.channel = protocol::client::DIRECTOR_TEXT_CHANNEL + self.dhud_next % DHUD_CHANNELS;
        self.dhud_next = self.dhud_next.wrapping_add(1) % DHUD_CHANNELS;
        self.timed_text(message);
    }

    pub fn timed_text(&mut self, message: TextMessage) {
        // Effect 2 spends `fade_in` seconds per character writing the text out.
        let fade_in = if message.effect == 2 {
            message.text.chars().count() as f32 * message.fade_in
        } else {
            message.fade_in
        };
        let expires = Instant::now()
            + Duration::from_secs_f32((fade_in + message.hold + message.fade_out).max(0.1));
        let notice = Notice {
            text: message.text.clone(),
            segments: Vec::new(),
            expires,
        };
        self.channels
            .insert(message.channel, (message, notice, Instant::now()));
    }

    pub fn set_status(&mut self, status: PlayerStatus) {
        if status.health != self.status.health {
            self.status.health_flash_until = Some(Instant::now() + Duration::from_millis(800));
        }
        let flash = self.status.health_flash_until;
        self.status = status;
        self.status.health_flash_until = flash;
    }

    pub fn set_radar(&mut self, blips: Vec<RadarBlip>) {
        self.radar = blips;
    }

    /// `maps/de_inferno.bsp` → `Map: de_inferno` for the spectator top bar.
    pub fn set_map_label(&mut self, path: &str) {
        let stem = path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(path)
            .trim_end_matches(".bsp")
            .trim_end_matches(".BSP");
        if stem.is_empty() {
            return;
        }
        self.map_label = format!("Map: {stem}");
    }

    /// Load / refresh overview assets for `map_path` (once per map).
    pub fn load_overview(&mut self, files: &GameFiles, map_path: &str) {
        if self.overview_map.as_deref() == Some(map_path) {
            return;
        }
        self.overview_map = Some(map_path.to_owned());
        self.overview = Overview::load(files, map_path);
        self.overview_gen = self.overview_gen.wrapping_add(1);
    }

    pub fn overview_atlas(&self) -> Option<(&[u8], [u32; 2], u64)> {
        self.overview
            .as_ref()
            .map(|ov| (ov.rgba.as_slice(), ov.size, self.overview_gen))
    }

    pub fn avatar_atlas(&self) -> Option<(&[u8], [u32; 2], u64)> {
        self.avatars.atlas()
    }

    /// Polls Steam avatars for players currently on the scoreboard.
    pub fn sync_avatars(&mut self, client: &Client) {
        if !self.scoreboard {
            return;
        }
        for &id in self.scores.keys() {
            let Some(steam_id) = player_steam_id(client, id) else {
                continue;
            };
            if self.avatars.contains(steam_id) {
                continue;
            }
            if let Some(image) = crate::steam::player_avatar(steam_id) {
                self.avatars.insert(steam_id, &image);
            }
        }
    }

    /// The overview's origin and zoom, for the map cameras.
    pub fn overview_view(&self) -> Option<(Vec3, f32)> {
        self.overview
            .as_ref()
            .map(|ov| (Vec3::from_array(ov.origin), ov.zoom))
    }

    pub fn set_map_view(&mut self, view: Option<Camera>) {
        self.map_view = view;
    }

    /// Free chase means looking around oneself, without the director.
    pub fn choose_spectator_mode(&mut self, mode: i32) {
        if mode == 2 {
            self.spec_auto_director = false;
        }
    }

    pub fn set_overview_blips(&mut self, blips: Vec<OverviewBlip>) {
        self.overview_blips = blips;
    }

    pub fn set_overview_focus(&mut self, focus: Option<(f32, f32, f32)>) {
        self.overview_focus = focus;
    }

    /// Turns a hit's place in the world into the arcs it lights.
    pub fn resolve_damage(&mut self, view_origin: [f32; 3], view_yaw: f32) {
        let Some(origin) = self.pending_damage.take() else {
            return;
        };
        let now = Instant::now();
        let faded = self.pain_left(now);
        self.pain = hit_arcs(origin, view_origin, view_yaw)
            .map(|arcs| std::array::from_fn(|side| arcs[side].max(faded[side])))
            .unwrap_or(faded);
        self.pain_at = now;
    }

    fn pain_left(&self, now: Instant) -> [f32; 4] {
        let gone = now.duration_since(self.pain_at).as_secs_f32() * PAIN_FADE;
        self.pain.map(|strength| (strength - gone).max(0.0))
    }

    pub fn team_of(&self, player_id: u8) -> Option<&str> {
        self.scores
            .get(&player_id)
            .map(|score| score.team.as_str())
            .filter(|team| !team.is_empty())
    }

    /// What an HTML page reads as `rustclient.game`.
    pub fn page_state(&self, client: &Client) -> serde_json::Value {
        let own = client
            .server
            .as_ref()
            .map_or(0, |server| server.player_number + 1);
        let players: Vec<_> = self
            .scores
            .iter()
            .filter_map(|(&id, score)| {
                Some(serde_json::json!({
                    "name": player_name(client, id)?,
                    "team": score.team,
                    "frags": score.frags,
                    "deaths": score.deaths,
                    "dead": score.attrib & SCORE_DEAD != 0,
                    "self": id == own,
                }))
            })
            .collect();
        let playable = self.status.playable;
        let reserve = self
            .ammo_type
            .and_then(|kind| self.ammo_types.get(usize::from(kind)).copied());
        serde_json::json!({
            "name": player_name(client, own),
            "team": self.team_of(own),
            "alive": playable,
            "health": playable.then_some(self.status.health),
            "armor": playable.then_some(self.armor),
            "money": self.money,
            "weapon": (playable && !self.weapon_key.is_empty()).then_some(&self.weapon_key),
            "clip": (playable && self.clip >= 0).then_some(self.clip),
            "ammo": playable.then_some(reserve).flatten(),
            "score": { "t": self.team_score.0, "ct": self.team_score.1 },
            "roundSeconds": self.round_deadline.map(|deadline| {
                deadline.saturating_duration_since(Instant::now()).as_secs()
            }),
            "bombPlanted": self.bomb_planted,
            "players": players,
        })
    }

    pub fn server_name(&self) -> &str {
        &self.server_name
    }

    pub fn player_count(&self) -> usize {
        self.scores.len()
    }

    pub fn carries_bomb(&self, player_id: u8) -> bool {
        self.scores
            .get(&player_id)
            .is_some_and(|score| score.attrib & SCORE_BOMB != 0)
    }

    pub fn money(&self) -> i32 {
        self.money
    }

    pub fn buy_zone(&self) -> bool {
        self.buy_zone
    }

    pub fn menu(&self) -> Option<&ServerMenu> {
        self.menu
            .as_ref()
            .filter(|menu| menu.expires.is_none_or(|expires| expires > Instant::now()))
    }

    pub fn clear_menu(&mut self) {
        self.menu = None;
        self.menu_chunks.clear();
    }

    /// True when a digit should go to `menuselect` instead of weapon slots.
    pub fn menu_accepts(&self, digit: u8) -> bool {
        let Some(menu) = self.menu() else {
            return false;
        };
        let bit = if digit == 0 { 1 << 9 } else { 1 << (digit - 1) };
        menu.slots & bit != 0
    }

    /// True while the `Flashlight` usermsg reports the beam is on.
    /// Depth fog for the world pass (`Fog` usermsg), when active.
    pub fn world_fog(&self) -> Option<([f32; 3], f32)> {
        self.fog
    }

    pub fn flashlight_on(&self) -> bool {
        self.flashlight_on
    }

    pub fn hide_crosshair(&self) -> bool {
        if self.force_crosshair && self.status.playable {
            return false;
        }
        self.hide & (HIDE_CROSSHAIR | HIDE_ALL) != 0
            // Observers aim through another's eyes and in free flight.
            || (!self.status.playable
                && !matches!(
                    self.status.spectator_mode,
                    crate::app::OBS_IN_EYE | crate::app::OBS_ROAMING
                ))
            || self.status.fov < 55.0
            || SNIPER_RIFLES.contains(&self.weapon_id)
    }

    /// A new round clears the bodies of the last.
    pub fn clear_corpses(&mut self) {
        self.corpses.clear();
    }

    pub fn take_sounds(&mut self) -> Vec<(String, i32, f32)> {
        if self.geiger_at.elapsed() >= GEIGER_TICK {
            self.geiger_at = Instant::now();
            self.geiger_click();
        }
        self.pending_sounds.drain(..).collect()
    }

    /// World-space bomb / hostage markers for the classic radar.
    pub fn objective_origins(&self) -> (Option<[f32; 3]>, Vec<[f32; 3]>) {
        (self.bomb_origin, self.hostages.values().copied().collect())
    }

    pub fn take_motd(&mut self) -> Option<(String, String)> {
        self.pending_motd.take()
    }

    pub fn user_message(&mut self, name: &str, data: &[u8], client: &Client) {
        match name {
            "Money" => {
                if let [a, b, c, d, rest @ ..] = data {
                    let next = i32::from_le_bytes([*a, *b, *c, *d]);
                    let track = rest.first().copied().unwrap_or(0) != 0;
                    let delta = next - self.money;
                    if track && delta != 0 {
                        self.money_delta = delta;
                        self.money_delta_until = Some(Instant::now() + Duration::from_millis(5000));
                    }
                    self.money = next;
                }
            }
            "HealthInfo" | "Account" => {
                if let [id, a, b, c, d] = data
                    && *id > 0
                {
                    let raw = i32::from_le_bytes([*a, *b, *c, *d]);
                    // ReGameDLL sends -1 to hide enemy/disabled scoreboard HP & money.
                    let value = (raw >= 0).then_some(raw);
                    let score = self.scores.entry(*id).or_default();
                    if name == "Account" {
                        score.money = value;
                    } else {
                        score.health = value;
                    }
                }
            }
            "InitHUD" => {
                self.hide = 0;
                self.feed.clear();
                self.death_notices.clear();
                self.center = None;
                self.channels.clear();
                self.icons.clear();
                self.status_lines = Default::default();
                self.status_values = [0; STATUS_VALUES];
                self.bar = None;
                self.bot_progress = None;
                self.bomb_origin = None;
                self.bomb_planted = false;
                self.hostages.clear();
                self.scenario = None;
                self.force_crosshair = false;
                self.shake = None;
                for score in self.scores.values_mut() {
                    score.attrib &= !(SCORE_DEAD | SCORE_BOMB);
                }
                self.corpses.clear();
                self.fog = None;
                self.talking.clear();
                self.local_talking = false;
                self.weather = 0;
                self.flashlight_on = false;
            }
            "GameMode" => {
                // 0 = casual / standard CS; kept for completeness.
            }
            "Fog" => {
                if data.len() >= 7 {
                    let density = f32::from_le_bytes([data[3], data[4], data[5], data[6]]);
                    self.fog = Some((
                        [
                            f32::from(data[0]) / 255.0,
                            f32::from(data[1]) / 255.0,
                            f32::from(data[2]) / 255.0,
                        ],
                        density.clamp(0.0, 1.0),
                    ));
                } else if data.iter().all(|&b| b == 0) {
                    self.fog = None;
                }
            }
            "BlinkAcct" => {
                let blinks = data.first().copied().unwrap_or(2);
                self.money_blink_until =
                    Some(Instant::now() + Duration::from_millis(350 * u64::from(blinks.max(1))));
            }
            "Battery" => {
                if let [a, b, ..] = data {
                    self.armor = i16::from_le_bytes([*a, *b]);
                }
            }
            "ArmorType" => {
                if let Some(&kind) = data.first() {
                    self.armor_type = kind;
                }
            }
            "ItemStatus" => {
                if let Some(&status) = data.first() {
                    self.item_status = status;
                }
            }
            "FlashBat" => {
                if let Some(&battery) = data.first() {
                    self.flash_battery = battery;
                }
            }
            "SpecHealth" => {
                if let Some(&health) = data.first() {
                    self.spec_health = i32::from(health);
                }
            }
            "SpecHealth2" => {
                // health byte + target player index
                if let [health, target, ..] = data {
                    self.spec_health = i32::from(*health);
                    if *target > 0 {
                        self.status.spectator_target_id = *target;
                        if let Some(name) = player_name(client, *target) {
                            self.status.spectator_target = name.to_owned();
                        }
                    }
                } else if let [health, ..] = data {
                    self.spec_health = i32::from(*health);
                }
            }
            "RoundTime" => {
                if let [a, b, ..] = data {
                    let seconds = u16::from_le_bytes([*a, *b]) as u64;
                    self.round_deadline = Some(Instant::now() + Duration::from_secs(seconds));
                    self.show_timer = true;
                }
            }
            "ShowTimer" => {
                self.show_timer = true;
            }
            // A driven `func_vehicle`: 0 for none, else which frame.
            "Train" => self.train = data.first().copied().unwrap_or(0),
            "Geiger" => {
                self.geiger_range = data.first().map_or(0, |&range| u16::from(range) << 2);
            }
            "HideWeapon" => {
                if let Some(&flags) = data.first() {
                    self.hide = flags;
                }
            }
            "ResetHUD" => {
                self.hide = 0;
                self.train = 0;
                self.geiger_range = 0;
                self.clip = -1;
                self.ammo_type = None;
                self.round_deadline = None;
                self.bar = None;
                self.bomb_origin = None;
                self.bomb_planted = false;
                self.hostages.clear();
                self.force_crosshair = false;
                self.scenario = None;
            }
            "SetFOV" => {
                if let Some(&fov) = data.first() {
                    self.status.fov = if fov == 0 { 90.0 } else { f32::from(fov) };
                }
            }
            "ServerName" => {
                let name = data
                    .split(|&byte| byte == 0)
                    .next()
                    .map(String::from_utf8_lossy)
                    .unwrap_or_default();
                self.server_name = name.into_owned();
            }
            "MOTD" => self.motd_chunk(data),
            "Location" => self.location_msg(data),
            "Scenario" => self.scenario_msg(data),
            "SendAudio" => self.send_audio(data),
            "AmmoPickup" => {
                if let [ammo, amount] = data {
                    let sprite = self
                        .weapon_menu
                        .weapons()
                        .find(|weapon| weapon.ammo_type == Some(*ammo))
                        .map(|weapon| format!("ammo_{}", sprite_key(&weapon.name)));
                    if let Some(sprite) = sprite {
                        self.picked_up(sprite, Some(*amount));
                    }
                    self.pending_sounds
                        .push_back(("items/9mmclip1.wav".into(), 100, 1.0));
                }
            }
            "WeapPickup" => {
                if let Some(&id) = data.first() {
                    if let Some(weapon) = self.weapon_menu.get(id) {
                        self.picked_up(format!("weapon_{}", sprite_key(&weapon.name)), None);
                    }
                    self.pending_sounds
                        .push_back(("items/gunpickup2.wav".into(), 100, 1.0));
                }
            }
            "ItemPickup" => {
                let name = data
                    .split(|&byte| byte == 0)
                    .next()
                    .map(String::from_utf8_lossy)
                    .unwrap_or_default();
                if !name.is_empty() {
                    self.picked_up(name.to_string(), None);
                    let sound = match name.strip_prefix("item_").unwrap_or(&name) {
                        "kevlar" | "assaultsuit" | "thighpack" | "defuser" => "items/kevlar.wav",
                        "longjump" => "items/cliprelease1.wav",
                        _ => "items/gunpickup2.wav",
                    };
                    self.pending_sounds.push_back((sound.into(), 100, 1.0));
                }
            }
            "BotProgress" => self.bot_progress_msg(data),
            "StatusText" => {
                if let Some((&line, template)) = data.split_first()
                    && let Some(kept) = self.status_lines.get_mut(usize::from(line))
                {
                    let template = template.split(|&b| b == 0).next().unwrap_or_default();
                    *kept = String::from_utf8_lossy(template).into_owned();
                }
            }
            "StatusValue" => {
                if let [index, a, b] = data
                    && let Some(value) = self.status_values.get_mut(usize::from(*index))
                {
                    *value = i16::from_le_bytes([*a, *b]);
                }
            }
            "ReloadSound" => {
                // GoldSrc: volume (0–255 by distance), then 0=shotgun / 1=other.
                let volume = data.first().copied().unwrap_or(255) as f32 / 255.0;
                let shotgun = data.get(1).copied().unwrap_or(1) == 0;
                let path = if shotgun {
                    "weapons/generic_shot_reload.wav"
                } else {
                    "weapons/generic_reload.wav"
                };
                self.pending_sounds
                    .push_back((path.into(), 100, volume.clamp(0.05, 1.0)));
            }
            "BombDrop" => self.bomb_drop(data),
            "BombPickup" => {
                self.bomb_origin = None;
                self.bomb_planted = false;
            }
            "HostagePos" => self.hostage_pos(data),
            "HostageK" => {
                if let Some(&id) = data.first() {
                    self.hostages.remove(&id);
                }
            }
            "NVGToggle" => {
                self.nightvision = data.first().copied().unwrap_or(0) != 0;
            }
            "Crosshair" => {
                self.force_crosshair = data.first().copied().unwrap_or(0) != 0;
            }
            "ScoreAttrib" => {
                if let [id, flags] = data
                    && *id > 0
                {
                    self.scores.entry(*id).or_default().attrib = *flags;
                }
            }
            "Health" => {
                if let Some(&health) = data.first() {
                    let health = i32::from(health);
                    if health != self.status.health {
                        self.status.health_flash_until =
                            Some(Instant::now() + Duration::from_millis(800));
                    }
                    self.status.health = health;
                }
            }
            "ScreenShake" => self.screen_shake(data),
            "Flashlight" => {
                if let [on, battery] = data {
                    self.flashlight_on = *on != 0;
                    self.flashlight_battery = *battery;
                }
            }
            "BuyClose" => {
                self.clear_menu();
                self.vgui_menu = Some((0, 0));
            }
            "ReceiveW" => {
                // Weather mode for the map (0 clear, 1 rain, 2 snow).
                self.weather = data.first().copied().unwrap_or(0);
            }
            "AllowSpec" => {
                self.allow_spec = data.first().copied().unwrap_or(1) != 0;
            }
            "VGUIMenu" => {
                // Classic team / class / buy VGUI. Clear leftover ShowMenu text.
                self.clear_menu();
                // The menu, then the slots it allows.
                let keys = match data {
                    [_, low, high, ..] => u16::from_le_bytes([*low, *high]),
                    _ => 0,
                };
                self.vgui_menu = data
                    .first()
                    .filter(|&&menu| menu != 0)
                    .map(|&menu| (menu, keys));
            }
            "BotVoice" => {
                // on/off byte + player index
                if let [on, id] = data {
                    if *on != 0 {
                        self.talking
                            .insert(*id, Instant::now() + Duration::from_secs(2));
                    } else {
                        self.talking.remove(id);
                    }
                }
            }
            "ClCorpse" => self.cl_corpse(data),
            "ForceCam" | "ADStop" | "Radar" => {
                // Acknowledged for protocol completeness; radar blips come from entities.
            }
            "CurWeapon" => {
                if let [state, id, clip] = data {
                    self.weapon_menu.current_weapon(*state, *id, *clip as i8);
                    if *state != 0 {
                        self.weapon_id = *id;
                        self.clip = *clip as i8;
                    } else if *id == self.weapon_id {
                        self.clip = -1;
                        self.ammo_type = None;
                    }
                }
            }
            "AmmoX" => {
                if let [ammo_type, count] = data
                    && (*ammo_type as usize) < self.ammo_types.len()
                {
                    self.ammo_types[*ammo_type as usize] = *count;
                }
            }
            "StatusIcon" => self.status_icon(data),
            "TeamScore" => self.team_score_msg(data),
            "ScreenFade" => self.screen_fade(data),
            "Damage" => self.damage_msg(data),
            "BarTime" => {
                if let [a, b] = data {
                    let secs = u16::from_le_bytes([*a, *b]);
                    self.bar = if secs == 0 {
                        None
                    } else {
                        let total = Duration::from_secs(u64::from(secs));
                        Some((Instant::now() + total, total))
                    };
                }
            }
            "BarTime2" => {
                if let [a, b, c, d] = data {
                    let total_secs = u16::from_le_bytes([*a, *b]);
                    let elapsed = u16::from_le_bytes([*c, *d]);
                    self.bar = if total_secs == 0 {
                        None
                    } else {
                        let total = Duration::from_secs(u64::from(total_secs));
                        let left = total.saturating_sub(Duration::from_secs(u64::from(elapsed)));
                        Some((Instant::now() + left, total))
                    };
                }
            }
            "ShowMenu" => self.show_menu(data),
            "DeathMsg" => self.death_msg(data, client),
            "DeathMsgWpn" => self.next_death_icon = CustomIcon::from_message(data, &self.files),
            _ => {}
        }

        let Some((&first, rest)) = data.split_first() else {
            return;
        };
        let strings = || rest.split(|&byte| byte == 0).map(String::from_utf8_lossy);
        match name {
            "TextMsg" => {
                // HUD_PRINTNOTIFY=1, HUD_PRINTCONSOLE=2, HUD_PRINTTALK=3,
                // HUD_PRINTCENTER=4, HUD_PRINTRADIO=5.
                let mut fields = strings();
                // A radio line names its sender's slot ahead of the template.
                let sender = (first == 5)
                    .then(|| {
                        fields
                            .next()
                            .and_then(|slot| slot.trim().parse::<u8>().ok())
                    })
                    .flatten();
                if let Some(template) = fields.next() {
                    let args: Vec<_> = fields.take(4).collect();
                    let message = self.filled(&template, &args);
                    match first {
                        1 | 2 => {
                            let (plain, _) = parse_chat_segments(
                                self.title(message.trim()),
                                CHAT_COLOR_TEAM_SPEC,
                            );
                            if !plain.is_empty() {
                                self.pending_console.push_back(plain);
                            }
                        }
                        5 => {
                            // The sender's name takes the color of the team.
                            let line = match args.first().map(|name| name.trim()) {
                                Some(name) if !name.is_empty() => {
                                    message.replacen(name, &format!("\x03{name}\x01"), 1)
                                }
                                _ => message,
                            };
                            self.print_chat(&line, sender.unwrap_or(0));
                        }
                        3 => {
                            let (plain, _) = parse_chat_segments(
                                self.title(message.trim()),
                                CHAT_COLOR_TEAM_SPEC,
                            );
                            if !plain.is_empty() {
                                self.pending_console.push_back(plain);
                            }
                            self.print(&message, false);
                        }
                        4 => self.print(&message, true),
                        _ => {}
                    }
                }
            }
            "SayText" => {
                let mut fields = strings();
                if let Some(format) = fields.next() {
                    if format.starts_with("#Cstrike_Chat_") {
                        let supplied = fields.next().unwrap_or_default();
                        let sender = if supplied.is_empty() {
                            player_name(client, first)
                                .unwrap_or(self.catalog().t(i18n::Key::HudPlayer))
                        } else {
                            &supplied
                        };
                        let message = fields.next().unwrap_or_default();
                        let location = fields.next().unwrap_or_default();
                        let formatted = match format.as_ref() {
                            "#Cstrike_Chat_AllDead" => {
                                format!("\x01*DEAD* \x03{sender}\x01 :  {message}")
                            }
                            "#Cstrike_Chat_AllSpec" => {
                                format!("\x01*SPEC* \x03{sender}\x01 :  {message}")
                            }
                            "#Cstrike_Chat_T" => {
                                format!("\x01(Terrorist) \x03{sender}\x01 :  {message}")
                            }
                            "#Cstrike_Chat_CT" => {
                                format!("\x01(Counter-Terrorist) \x03{sender}\x01 :  {message}")
                            }
                            "#Cstrike_Chat_T_Dead" => {
                                format!("\x01*DEAD*(Terrorist) \x03{sender}\x01 :  {message}")
                            }
                            "#Cstrike_Chat_CT_Dead" => {
                                format!(
                                    "\x01*DEAD*(Counter-Terrorist) \x03{sender}\x01 :  {message}"
                                )
                            }
                            "#Cstrike_Chat_Spec" => {
                                format!("\x01(Spectator) \x03{sender}\x01 :  {message}")
                            }
                            "#Cstrike_Chat_T_Loc" if !location.is_empty() => format!(
                                "\x01(Terrorist) \x03{sender}\x01 @ \x04{location}\x01 :  {message}"
                            ),
                            "#Cstrike_Chat_CT_Loc" if !location.is_empty() => format!(
                                "\x01(Counter-Terrorist) \x03{sender}\x01 @ \x04{location}\x01 :  {message}"
                            ),
                            _ => format!("\x03{sender}\x01 :  {message}"),
                        };
                        self.print_chat(&formatted, first);
                    } else {
                        // Plugins send `%s1` with the text as its argument.
                        let args: Vec<_> = fields.take(4).collect();
                        let message = self.filled(&format, &args);
                        self.print_chat(&message, first);
                    }
                }
            }
            "HudText" | "HudTextPro" => {
                let text = data.split(|&byte| byte == 0).next().unwrap_or_default();
                self.print(&String::from_utf8_lossy(text), true);
            }
            "ScoreInfo" if first > 0 => {
                if let [f0, f1, d0, d1, _, _, t0, t1] = rest {
                    let score = self.scores.entry(first).or_default();
                    score.frags = i16::from_le_bytes([*f0, *f1]);
                    score.deaths = i16::from_le_bytes([*d0, *d1]);
                    if score.team.is_empty() {
                        score.team = match i16::from_le_bytes([*t0, *t1]) {
                            1 => "TERRORIST",
                            2 => "CT",
                            3 => "SPECTATOR",
                            _ => "",
                        }
                        .to_owned();
                    }
                }
            }
            "TeamInfo" if first > 0 => {
                self.scores.entry(first).or_default().team =
                    strings().next().unwrap_or_default().into_owned();
            }
            _ => {}
        }
    }

    /// One throw of the dice of `CHudGeiger`: the nearer the radiation,
    /// the likelier and louder a click.
    fn geiger_click(&mut self) {
        let range = self.geiger_range;
        if range == 0 || range >= 1000 {
            return;
        }
        let Some(&(_, chance, volume, samples)) = GEIGER.iter().find(|&&(above, ..)| range > above)
        else {
            return;
        };
        let random = &mut self.geiger_random;
        let volume = volume * random.long(0, 127) as f32 / 255.0 + 0.25;
        if random.long(0, 127) >= chance && random.long(0, 127) >= chance {
            return;
        }
        let mut sample = 1 + random.long(0, 1);
        if samples > 2 {
            sample += random.long(0, 1);
        }
        self.pending_sounds
            .push_back((format!("player/geiger{sample}.wav"), 100, volume));
    }

    /// The speed dial of the vehicle being driven, right of the armor.
    fn draw_train(&self, size: [f32; 2], rects: &mut Vec<HudRect>, hud_color: [f32; 4]) {
        let Some(sprites) = &self.sprites else {
            return;
        };
        if self.train == 0 {
            return;
        }
        let name = format!("train_{}", self.train - 1);
        let Some([width, height]) = sprites.size_of(&name) else {
            return;
        };
        let position = [
            size[0] / 3.0 + width / 4.0,
            size[1] - (height + 25.0) * SPRITE_SCALE,
        ];
        rects.extend(sprites.blit(&name, position, SPRITE_SCALE, hud_color));
    }

    pub fn register_weapon(&mut self, id: u8, weapon: &WeaponSlot) {
        let picture = format!("weapon_{}", sprite_key(&weapon.name));
        self.sprites_stale |= self
            .sprites
            .as_ref()
            .is_some_and(|sprites| !sprites.contains(&picture));
        self.weapon_menu.register(id, weapon.clone());
    }

    /// Loads the sprites of weapons a server named by their own files.
    pub fn refresh_sprites(&mut self) {
        if std::mem::take(&mut self.sprites_stale) {
            let names: Vec<&str> = self
                .weapon_menu
                .weapons()
                .map(|weapon| weapon.name.as_str())
                .collect();
            self.sprites = HudSprites::load_with(&self.files, &names);
        }
    }

    pub fn queue_sound(&mut self, name: &str) {
        self.pending_sounds.push_back((name.into(), 100, 1.0));
    }

    pub fn press_slot(&mut self, slot: u8, fast: bool) -> crate::weapon_menu::Press {
        if self.hide & (HIDE_WEAPONS | HIDE_ALL) != 0 || !self.status.playable {
            return Default::default();
        }
        self.weapon_menu.press_slot(slot, &self.ammo_types, fast)
    }

    pub fn step_weapon(&mut self, next: bool) {
        if self.hide & (HIDE_WEAPONS | HIDE_ALL) == 0 && self.status.playable {
            self.weapon_menu.step(next, &self.ammo_types);
        }
    }

    fn draw_weapon_menu(&self, rects: &mut Vec<HudRect>, hud_color: [f32; 4]) {
        let Some(sprites) = &self.sprites else {
            return;
        };
        if !self.status.playable || self.hide & HIDE_WEAPONS != 0 {
            return;
        }
        let scale = SPRITE_SCALE * self.hud_scale.get();
        // Beside the radar, which has the corner.
        let radar = sprites
            .size_of("radar")
            .filter(|_| self.radar_enabled)
            .map_or(0.0, |size| size[0]);
        let left = (radar + 10.0) * scale;
        self.weapon_menu
            .draw(sprites, left, scale, hud_color, &self.ammo_types, rects);
    }

    fn picked_up(&mut self, sprite: String, count: Option<u8>) {
        let now = Instant::now();
        if self.history.len() >= 8 || self.history.iter().all(|item| item.expires <= now) {
            self.history.clear();
        }
        self.history.push(Pickup {
            sprite,
            count,
            expires: now + HISTORY_TIME,
        });
    }

    /// Pickups stack upwards from above the ammo, fading out.
    fn draw_history(&self, size: [f32; 2], rects: &mut Vec<HudRect>, hud_color: [f32; 4]) {
        let Some(sprites) = &self.sprites else {
            return;
        };
        let now = Instant::now();
        for (index, item) in self.history.iter().enumerate() {
            let left = item.expires.saturating_duration_since(now).as_secs_f32();
            let Some([width, _]) = sprites.size_of(&item.sprite) else {
                continue;
            };
            if left <= 0.0 {
                continue;
            }
            let mut color = hud_color;
            color[3] = (left * 80.0 / 255.0).min(1.0);
            let position = [size[0] - width, size[1] - 162.0 - 50.0 * index as f32];
            rects.extend(sprites.blit(&item.sprite, position, SPRITE_SCALE, color));
            if let Some(count) = item.count {
                let count = count.to_string();
                let x = position[0] - text_width(&count, TEXT_SCALE) - 6.0;
                text(rects, &count, [x, position[1] + 4.0], TEXT_SCALE, color);
            }
        }
    }

    /// Keep ammo type / display name in sync with the live weapon table.
    pub fn set_weapon_meta(&mut self, id: u8, name: &str, ammo_type: Option<u8>) {
        if id == self.weapon_id || self.weapon_id == 0 {
            self.weapon_id = id;
            // A knife has none, and must not keep the last weapon's.
            self.ammo_type = ammo_type;
            let bare = name.strip_prefix("weapon_").unwrap_or(name);
            self.weapon_key = bare.to_ascii_lowercase();
            let labeled = bare.to_ascii_uppercase();
            let title = self
                .titles
                .get(&self.weapon_key)
                .cloned()
                .unwrap_or(labeled);
            self.weapon_name = self.title(&title).to_owned();
        }
    }

    fn motd_chunk(&mut self, data: &[u8]) {
        let Some((&done, rest)) = data.split_first() else {
            return;
        };
        let chunk = rest.split(|&b| b == 0).next().unwrap_or_default();
        // The engine cuts MOTDs at 1536 bytes; this only stops a server that
        // never sends the final chunk.
        if self.motd_chunks.len() < 64 * 1024 {
            self.motd_chunks.extend_from_slice(chunk);
        }
        if done != 0 {
            let body = std::mem::take(&mut self.motd_chunks);
            let body = String::from_utf8_lossy(&body).into_owned();
            let title = if self.server_name.is_empty() {
                self.catalog().t(i18n::Key::HudMessageOfTheDay).into()
            } else {
                self.server_name.clone()
            };
            self.pending_motd = Some((title, body));
        }
    }

    fn location_msg(&mut self, data: &[u8]) {
        let Some((&id, rest)) = data.split_first() else {
            return;
        };
        let place = String::from_utf8_lossy(rest.split(|&b| b == 0).next().unwrap_or_default())
            .into_owned();
        if id == 0 {
            self.location = place;
            return;
        }
        if place.is_empty() {
            self.locations.remove(&id);
        } else {
            self.locations.insert(id, place);
        }
    }

    pub fn set_local_location(&mut self, player_id: u8) {
        if let Some(place) = self.locations.get(&player_id).cloned() {
            self.location = place;
        }
    }

    fn scenario_msg(&mut self, data: &[u8]) {
        let Some((&active, rest)) = data.split_first() else {
            return;
        };
        if active == 0 {
            self.scenario = None;
            return;
        }
        let name = String::from_utf8_lossy(rest.split(|&b| b == 0).next().unwrap_or_default())
            .into_owned();
        self.scenario = (!name.is_empty()).then_some(name);
    }

    fn send_audio(&mut self, data: &[u8]) {
        // sender byte, sentence string, pitch short
        if data.len() < 2 {
            return;
        }
        // Only the sound: the radio line, when the server wants one shown,
        // comes as a `TextMsg`.
        let end = data[1..]
            .iter()
            .position(|&b| b == 0)
            .map(|i| i + 1)
            .unwrap_or(data.len());
        let sentence = String::from_utf8_lossy(&data[1..end]).into_owned();
        let pitch = data
            .get(end + 1..end + 3)
            .and_then(|bytes| bytes.try_into().ok())
            .map(i16::from_le_bytes)
            .unwrap_or(100);
        let path = self.radio_path(&sentence);
        self.pending_sounds
            .push_back((path, i32::from(pitch.max(1)), 1.0));
    }

    fn cl_corpse(&mut self, data: &[u8]) {
        // model\0 + 3×long(origin*128) + 3×coord + long(anim Δ*100) + seq + body + team + id
        let Some(end) = data.iter().position(|&b| b == 0) else {
            return;
        };
        let model = String::from_utf8_lossy(&data[..end]).into_owned();
        let rest = &data[end + 1..];
        // 12 origin + 6 angles + 4 anim + 4 bytes
        if rest.len() < 26 {
            return;
        }
        let read_long = |at: usize| i32::from_le_bytes(rest[at..at + 4].try_into().unwrap());
        let read_coord =
            |at: usize| i16::from_le_bytes(rest[at..at + 2].try_into().unwrap()) as f32 / 8.0;
        let origin = [
            read_long(0) as f32 / 128.0,
            read_long(4) as f32 / 128.0,
            read_long(8) as f32 / 128.0,
        ];
        let angles = [read_coord(12), read_coord(14), read_coord(16)];
        let sequence = rest[22];
        let body = rest[23];
        let now = Instant::now();
        self.corpses.push(ClientCorpse {
            model,
            origin,
            angles,
            sequence,
            body,
            anim_started: now,
        });
        if self.corpses.len() > 32 {
            self.corpses.remove(0);
        }
    }

    fn bot_progress_msg(&mut self, data: &[u8]) {
        // flag: 0 hide, 1 show %, 2 show without %; then percent; optional caption.
        let Some((&flag, rest)) = data.split_first() else {
            return;
        };
        if flag == 0 {
            self.bot_progress = None;
            return;
        }
        let percent = rest.first().copied().unwrap_or(0).min(100);
        let caption = rest
            .get(1..)
            .map(|bytes| {
                String::from_utf8_lossy(bytes.split(|&b| b == 0).next().unwrap_or_default())
                    .into_owned()
            })
            .unwrap_or_default();
        self.bot_progress = Some((percent, caption));
    }

    fn bomb_drop(&mut self, data: &[u8]) {
        // 3×coord + flag (0=dropped, 1=planted). Coords may be float or fixed i16*⅛.
        let (origin, flag) = if data.len() >= 13 {
            let read = |at: usize| {
                f32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
            };
            ([read(0), read(4), read(8)], data[12])
        } else if data.len() >= 7 {
            let read = |at: usize| i16::from_le_bytes([data[at], data[at + 1]]) as f32 / 8.0;
            ([read(0), read(2), read(4)], data[6])
        } else {
            return;
        };
        self.bomb_planted = flag != 0;
        self.bomb_origin = Some(origin);
    }

    fn hostage_pos(&mut self, data: &[u8]) {
        // flag, id, 3×coord
        if data.len() < 3 {
            return;
        }
        let id = data[1];
        let rest = &data[2..];
        let origin = if rest.len() >= 12 {
            let read = |at: usize| {
                f32::from_le_bytes([rest[at], rest[at + 1], rest[at + 2], rest[at + 3]])
            };
            [read(0), read(4), read(8)]
        } else if rest.len() >= 6 {
            let read = |at: usize| i16::from_le_bytes([rest[at], rest[at + 1]]) as f32 / 8.0;
            [read(0), read(2), read(4)]
        } else {
            return;
        };
        self.hostages.insert(id, origin);
    }

    fn radio_path(&self, sentence: &str) -> String {
        let key = sentence
            .trim_start_matches("%!")
            .trim_start_matches('!')
            .to_ascii_uppercase();
        if let Some(sample) = self.sentences.get(&key) {
            let sample = sample.trim_start_matches('!');
            return if sample.ends_with(".wav") {
                sample.to_owned()
            } else {
                format!("{sample}.wav")
            };
        }
        // Fallback: %!MRAD_COVERME -> radio/coverme.wav
        let short = key
            .strip_prefix("MRAD_")
            .unwrap_or(&key)
            .to_ascii_lowercase();
        format!("radio/{short}.wav")
    }

    fn status_icon(&mut self, data: &[u8]) {
        let Some((&status, rest)) = data.split_first() else {
            return;
        };
        let name = rest
            .split(|&byte| byte == 0)
            .next()
            .map(String::from_utf8_lossy)
            .unwrap_or_default()
            .into_owned();
        if name.is_empty() {
            return;
        }
        if name == "buyzone" {
            self.buy_zone = status != 0;
        }
        if status == 0 {
            self.icons.remove(&name);
            return;
        }
        let color_at = name.len() + 1;
        let color = rest
            .get(color_at..color_at + 3)
            .map(|rgb| [rgb[0], rgb[1], rgb[2]])
            .unwrap_or([0, 160, 0]);
        self.icons.insert(name, color);
    }

    fn team_score_msg(&mut self, data: &[u8]) {
        let Some(end) = data.iter().position(|&byte| byte == 0) else {
            return;
        };
        let Some([a, b]) = data.get(end + 1..end + 3) else {
            return;
        };
        let score = i16::from_le_bytes([*a, *b]);
        match &data[..end] {
            b"CT" => self.team_score.1 = score,
            b"TERRORIST" => self.team_score.0 = score,
            _ => {}
        }
    }

    fn damage_msg(&mut self, data: &[u8]) {
        // armor, damage, bits, then either 3×float or 3×coord-as-i16.
        if data.len() < 6 {
            return;
        }
        // Neither health nor armor taken: only an icon to show.
        if data[0] == 0 && data[1] == 0 {
            return;
        }
        let origin = if data.len() >= 18 {
            let read = |at: usize| {
                f32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
            };
            [read(6), read(10), read(14)]
        } else if data.len() >= 12 {
            // `WRITE_COORD`: eighths of a unit.
            let read = |at: usize| f32::from(i16::from_le_bytes([data[at], data[at + 1]])) / 8.0;
            [read(6), read(8), read(10)]
        } else {
            return;
        };
        self.pending_damage = Some(origin);
    }

    fn screen_shake(&mut self, data: &[u8]) {
        // short amplitude/4096, short duration/4096, short frequency/256
        if data.len() < 6 {
            return;
        }
        let amp = i16::from_le_bytes([data[0], data[1]]) as f32 / 4096.0;
        let duration = i16::from_le_bytes([data[2], data[3]]) as f32 / 4096.0;
        let frequency = i16::from_le_bytes([data[4], data[5]]) as f32 / 256.0;
        if amp <= 0.0 || duration <= 0.0 {
            self.shake = None;
            return;
        }
        self.shake = Some(ScreenShake {
            started: Instant::now(),
            duration: Duration::from_secs_f32(duration.max(0.05)),
            amplitude: amp.clamp(0.0, 64.0),
            frequency: frequency.max(0.1),
        });
    }

    fn screen_fade(&mut self, data: &[u8]) {
        if data.len() < 10 {
            return;
        }
        let duration = u16::from_le_bytes([data[0], data[1]]);
        let hold = u16::from_le_bytes([data[2], data[3]]);
        let flags = u16::from_le_bytes([data[4], data[5]]);
        let [r, g, b, a] = [data[6], data[7], data[8], data[9]];
        let to_secs = |fixed: u16| Duration::from_secs_f32(f32::from(fixed) / 4096.0);
        self.fade = Some(ScreenFade {
            started: Instant::now(),
            duration: to_secs(duration),
            hold: to_secs(hold),
            color: [
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                f32::from(a) / 255.0,
            ],
            fade_out: flags & 1 != 0,
            stay: flags & 4 != 0,
            modulate: flags & 2 != 0,
        });
    }

    fn show_menu(&mut self, data: &[u8]) {
        if data.len() < 5 {
            return;
        }
        let slots = u16::from_le_bytes([data[0], data[1]]);
        let hold = data[2] as i8;
        let more = data[3] != 0;
        // Chunks may split a multi-byte UTF-8 character, so decode only after reassembly.
        let bytes = &data[4..];
        let bytes = bytes.split(|&b| b == 0).next().unwrap_or_default();
        let room = MENU_MAX_BYTES.saturating_sub(self.menu_chunks.len());
        self.menu_chunks
            .extend_from_slice(&bytes[..bytes.len().min(room)]);
        if more {
            return;
        }
        let mut text = std::mem::take(&mut self.menu_chunks);
        // The limit may fall inside a letter.
        if let Err(error) = std::str::from_utf8(&text)
            && error.error_len().is_none()
        {
            text.truncate(error.valid_up_to());
        }
        let raw = String::from_utf8_lossy(&text).into_owned();
        if slots == 0 {
            self.clear_menu();
            return;
        }
        let body = self.title(&raw).to_owned();
        let expires = (hold > 0).then(|| Instant::now() + Duration::from_secs(hold as u64));
        self.menu = Some(ServerMenu {
            slots,
            body,
            expires,
        });
    }

    fn death_msg(&mut self, data: &[u8], client: &Client) {
        if data.len() < 4 {
            return;
        }
        let killer = data[0];
        let victim = data[1];
        let headshot = data[2] != 0;
        let (weapon, assistant, mut kill) = parse_death(&data[3..]);
        if headshot {
            kill |= rarity::HEADSHOT;
        }
        if victim > 0 {
            let score = self.scores.entry(victim).or_default();
            score.attrib |= SCORE_DEAD;
            score.attrib &= !SCORE_BOMB;
        }
        if killer > 0 && killer != victim {
            let score = self.scores.entry(killer).or_default();
            score.attrib &= !SCORE_DEAD;
        }
        let local = client
            .server
            .as_ref()
            .map(|server| server.player_number + 1);
        let own_death = local == Some(victim);
        // A victim hears of a domination only when it starts.
        if own_death && kill & rarity::DOMINATION_BEGAN == 0 {
            kill &= !rarity::DOMINATION;
        }
        let custom = self.next_death_icon.take();
        let name = |id: u8| player_name(client, id).unwrap_or_default().to_owned();
        let color = |id: u8| notice_color(self.team_of(id));
        let notice = DeathNotice {
            killer: if killer == victim {
                String::new()
            } else {
                name(killer)
            },
            victim: name(victim),
            assistant: name(assistant),
            // CS maps the DeathMsg weapon string to `d_*` sprites.
            weapon: death_weapon_sprite(&weapon),
            custom,
            rarity: kill,
            killer_color: color(killer),
            victim_color: color(victim),
            assistant_color: color(assistant),
            own_kill: local.is_some_and(|local| local == killer || local == assistant),
            own_death,
            expires: Instant::now() + Duration::from_secs(NOTICE_SECONDS),
        };
        self.death_notices.push_back(notice);
        while self.death_notices.len() > MAX_NOTICES {
            self.death_notices.pop_front();
        }
    }

    /// Mark a 1-based score slot as currently talking (scoreboard / player list).
    pub fn mark_talking(&mut self, score_id: u8) {
        self.talking
            .insert(score_id, Instant::now() + Duration::from_secs(1));
    }

    /// Score slot, name, team, frags and deaths for the Current Players dialog.
    /// Slot is 1-based (`ScoreInfo` / entity index).
    pub fn roster(&self, client: &Client) -> Vec<(u8, String, String, i16, i16)> {
        let mut rows: Vec<_> = self
            .scores
            .iter()
            .filter_map(|(&id, score)| {
                Some((
                    id,
                    player_name(client, id)?.to_owned(),
                    score.team.clone(),
                    score.frags,
                    score.deaths,
                ))
            })
            .collect();
        rows.sort_by(|a, b| {
            (&a.2, std::cmp::Reverse(a.3), &a.1).cmp(&(&b.2, std::cmp::Reverse(b.3), &b.1))
        });
        rows
    }

    pub fn draw(
        &self,
        size: [f32; 2],
        client: &Client,
        rects: &mut Vec<HudRect>,
        hud_color: [f32; 4],
    ) {
        let now = Instant::now();
        // Continuous YRES factor (GoldSrc: y * ScreenHeight/480); do not round the factor.
        let scale = (size[1] / 480.0).max(1.0);
        let margin = 25.0;
        let columns = ((size[0] - 2.0 * margin) / (6.0 * TEXT_SCALE)).max(1.0) as usize;

        // The map views show the overview in place of the world.
        if !self.status.playable && matches!(self.status.spectator_mode, 5 | 6) {
            self.draw_map_view(size, rects);
        }
        if self.hide & HIDE_ALL == 0 {
            self.draw_game_hud(size, TEXT_SCALE, rects, hud_color);
            self.draw_history(size, rects, hud_color);
            self.draw_weapon_menu(rects, hud_color);
            self.draw_train(size, rects, hud_color);
            self.draw_death_notices(size, rects);
        }
        self.draw_scope(size, rects);
        self.draw_status_bar(size, client, rects);
        if self.nightvision && self.status.playable {
            rects.push(HudRect {
                min: [0.0, 0.0],
                max: size,
                color: [0.15, 0.85, 0.2, 0.22],
                uv: None,
                overview: false,
                avatar: false,
                additive: false,
                glyph: false,
                disc: None,
                quad: None,
            });
            self.draw_nvg_battery(size, TEXT_SCALE, rects);
        }
        if let Some((rgb, density)) = self.world_fog() {
            let alpha = (0.08 + density * 0.35).clamp(0.05, 0.45);
            rects.push(HudRect {
                min: [0.0, 0.0],
                max: size,
                color: [rgb[0], rgb[1], rgb[2], alpha],
                uv: None,
                overview: false,
                avatar: false,
                additive: false,
                glyph: false,
                disc: None,
                quad: None,
            });
        }
        self.draw_fade(size, rects);
        self.draw_damage(size, rects);
        self.draw_bar(size, TEXT_SCALE, rects, hud_color);
        if self.status.playable && self.hide & HIDE_ALL == 0 {
            self.draw_radar(size, TEXT_SCALE, rects);
        }
        self.draw_net_graph(size, TEXT_SCALE, rects);
        if let Some(menu) = self.menu() {
            self.draw_menu(size, TEXT_SCALE, menu, rects);
        }

        let chat_px = chat_font_height(size[1]);
        let chat_line = chat_px + 3.0;
        let chat_bottom = if !self.status.playable && self.status.spectator_mode != 0 {
            let bar = (size[1] * (66.0 / 480.0)).round().max(40.0);
            size[1] - bar - chat_line - 12.0
        } else {
            (size[1] - 60.0).min(status_bar_top(size[1]) - 2.0) - chat_line
        };
        let visible_feed: Vec<&Notice> = self.feed.iter().filter(|msg| msg.expires > now).collect();
        let mut row = 0usize;
        'feed: for notice in visible_feed.iter().rev() {
            // Split segments into visual lines on '\n' while preserving colors.
            let mut lines_segs: Vec<Vec<(&str, [f32; 4])>> = vec![Vec::new()];
            for seg in &notice.segments {
                for (i, part) in seg.text.split('\n').enumerate() {
                    if i > 0 {
                        lines_segs.push(Vec::new());
                    }
                    if !part.is_empty() {
                        lines_segs.last_mut().unwrap().push((part, seg.color));
                    }
                }
            }
            for segs in lines_segs.into_iter().rev() {
                if row >= CHAT_MAX_LINES {
                    break 'feed;
                }
                let y = chat_bottom - (row + 1) as f32 * chat_line;
                let mut pen_x = CHAT_MARGIN_X;
                for (part, color) in segs {
                    pen_x += chat_text(rects, part, [pen_x, y], chat_px, color);
                }
                row += 1;
            }
        }
        if let Some(chat) = &self.chat {
            let tail: String = chat
                .chars()
                .rev()
                .take(columns.saturating_sub(6))
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            let prompt = if let Some(command) = &self.chat_to {
                command.as_str()
            } else if self.chat_team {
                self.catalog().t(i18n::Key::HudSayTeam)
            } else {
                self.catalog().t(i18n::Key::HudSay)
            };
            chat_text(
                rects,
                &format!("{prompt} : {tail}_"),
                [CHAT_MARGIN_X, chat_bottom],
                chat_px,
                CHAT_COLOR_DEFAULT,
            );
        }
        if let Some(msg) = self.center.as_ref().filter(|msg| msg.expires > now) {
            for (row, value) in msg.text.lines().enumerate() {
                let value: String = value.chars().take(columns).collect();
                let px = message_font_height(size[1]);
                let x = (size[0] - chat_text_width(&value, px)) * 0.5;
                chat_text(
                    rects,
                    &value,
                    [x, size[1] * 0.34 + row as f32 * (px + 2.0)],
                    px,
                    [hud_color[0], hud_color[1], hud_color[2], 1.0],
                );
            }
        }
        for (message, notice, started) in self.channels.values().filter(|(_, n, _)| n.expires > now)
        {
            let t = now.saturating_duration_since(*started).as_secs_f32();
            let px = message_font_height(size[1]);
            // ~10% of frames flicker (effect 1), decided once per message per frame.
            let tick = (t * 60.0) as u32;
            let flicker = tick.wrapping_mul(2_654_435_761).rotate_left(11) % 100 < 10;
            draw_text_message(rects, message, &notice.text, size, px, t, flicker);
        }
        if !self.status.playable {
            if self.status.spectator_mode != 0 {
                self.draw_spectator_gui(size, scale, client, rects);
            } else if self.status.health <= 0 {
                // Pre-observer deathcam: thin bars + prompt.
                let bar = (size[1] * (66.0 / 480.0)).round().max(40.0);
                rects.push(HudRect::solid(
                    [0.0, 0.0],
                    [size[0], bar * 0.55],
                    [0.0, 0.0, 0.0, 0.6],
                ));
                rects.push(HudRect::solid(
                    [0.0, size[1] - bar * 0.55],
                    [size[0], size[1]],
                    [0.0, 0.0, 0.0, 0.6],
                ));
                text(
                    rects,
                    self.catalog().t(i18n::Key::HudYouAreDead),
                    [size[0] * 0.5 - 48.0 * scale, size[1] - bar * 0.35],
                    scale * 1.1,
                    [1.0, 0.35, 0.3, 1.0],
                );
                text(
                    rects,
                    self.catalog().t(i18n::Key::HudFireToRespawnWhenReady),
                    [size[0] * 0.5 - 90.0 * scale, size[1] - bar * 0.18],
                    scale,
                    [0.85, 0.85, 0.85, 0.9],
                );
            }
        }
        if self.hide & HIDE_ALL == 0 {
            self.draw_voice_status(size, client, rects);
        }
        if self.scoreboard {
            self.draw_scores(size, client, rects);
        }
    }

    fn draw_game_hud(
        &self,
        size: [f32; 2],
        scale: f32,
        rects: &mut Vec<HudRect>,
        hud_color: [f32; 4],
    ) {
        // CS 1.6 layout (640×480 design space via YRES = height/480):
        //   bottom row: HP (left) · AP (ScreenWidth/5) · timer (center) · ammo (right)
        //   money row:  $ + digits at bottom-right, one font-height above ammo
        //   top-left:   radar; top-right: flashlight
        let hud_scale = SPRITE_SCALE * self.hud_scale.get();
        let font_h = self
            .sprites
            .as_ref()
            .and_then(|s| s.size_of("number_0"))
            .map(|[_, h]| (h * hud_scale).round())
            .unwrap_or((25.0 * hud_scale).round());
        let digit_w = self
            .sprites
            .as_ref()
            .and_then(|s| s.size_of("number_0"))
            .map(|[w, _]| (w * hud_scale).round())
            .unwrap_or((20.0 * hud_scale).round());
        // y = ScreenHeight - FontHeight - FontHeight/2
        let bottom = (size[1] - font_h - font_h * 0.5).round();
        let money_y = (size[1] - 3.0 * font_h).round();

        // ── Health (bottom-left) ──────────────────────────────────────────
        if self.status.playable && self.hide & HIDE_HEALTH == 0 {
            let mut hp_color = health_color(self.status.health, hud_color);
            if self
                .status
                .health_flash_until
                .is_some_and(|until| until > Instant::now())
            {
                hp_color = [1.0, 0.35, 0.25, 1.0];
            }
            if let Some(sprites) = &self.sprites {
                let cross_w = sprites
                    .size_of("cross")
                    .map(|[w, _]| w * hud_scale)
                    .unwrap_or(24.0 * hud_scale);
                let x0 = (cross_w * 0.5).round();
                // Cross uses the same pain tint as the digits (GetPainColor).
                if let Some(cross) = sprites.blit("cross", [x0, bottom], hud_scale, hp_color) {
                    rects.push(cross);
                }
                // x = CrossWidth + HealthWidth/2, then DHN_3DIGITS|DHN_DRAWZERO
                let num_x = (cross_w + digit_w * 0.5).round();
                let (digits, _) = sprites.number_field(
                    self.status.health.max(0) as u32,
                    num_x,
                    bottom,
                    hud_scale,
                    hp_color,
                    3,
                    true,
                );
                rects.extend(digits);
            } else {
                text(rects, "HP", [8.0 * scale, bottom], scale, hud_color);
                rects.extend(number(
                    self.status.health.max(0) as u32,
                    8.0 * scale + font_h * 3.2,
                    bottom,
                    font_h,
                    hp_color,
                ));
            }
        }

        // ── Armor (ScreenWidth/5) with empty overlay ─────────────────────
        if self.status.playable && self.hide & HIDE_HEALTH == 0 {
            if let Some(sprites) = &self.sprites {
                let (full, empty) = if self.armor_type != 0 {
                    ("suithelmet_full", "suithelmet_empty")
                } else {
                    ("suit_full", "suit_empty")
                };
                let x = (size[0] / 5.0).round();
                if let Some(icon) = sprites.blit(full, [x, bottom], hud_scale, hud_color) {
                    rects.push(icon);
                }
                let missing = (100.0 - f32::from(self.armor.max(0)).min(100.0)) / 100.0;
                if missing > 0.0
                    && let Some(drain) =
                        sprites.blit_top_drain(empty, [x, bottom], hud_scale, missing, hud_color)
                {
                    rects.push(drain);
                }
                let suit_w = sprites
                    .size_of(full)
                    .map(|[w, _]| w * hud_scale)
                    .unwrap_or(24.0 * hud_scale);
                let (digits, _) = sprites.number_field(
                    self.armor.max(0) as u32,
                    x + suit_w,
                    bottom,
                    hud_scale,
                    hud_color,
                    3,
                    true,
                );
                rects.extend(digits);
            } else {
                let ap_label = if self.armor_type != 0 { "HELM" } else { "AP" };
                text(rects, ap_label, [size[0] / 5.0, bottom], scale, hud_color);
                rects.extend(number(
                    self.armor.max(0) as u32,
                    size[0] / 5.0 + font_h * 3.2,
                    bottom,
                    font_h,
                    hud_color,
                ));
            }
        }

        // ── Round timer + scenario (bottom center) ───────────────────────
        let mut timer_right = size[0] * 0.5;
        if self.hide & HIDE_TIMER == 0
            && (self.status.playable || self.status.spectator_mode == 0)
            && self.show_timer
            && !self.bomb_planted
            && let Some(deadline) = self.round_deadline
        {
            let left_secs = deadline.saturating_duration_since(Instant::now()).as_secs();
            let mins = left_secs / 60;
            let secs = left_secs % 60;
            // Panic blink under 20s (cs16-client timer.cpp).
            let critical = left_secs <= 20
                && Instant::now().elapsed().as_millis() / ((secs.max(1) as u128) * 25 + 100) % 2
                    == 0;
            let color = if critical {
                [1.0, 0.2, 0.15, 1.0]
            } else {
                hud_color
            };
            if let Some(sprites) = &self.sprites {
                let watch_w = sprites
                    .size_of("stopwatch")
                    .map(|[w, _]| (w * hud_scale).round())
                    .unwrap_or((24.0 * hud_scale).round());
                let colon_w = (digit_w * 0.5).round();
                // Always reserve 2+2 digits so the block doesn't jump.
                let total = watch_w + 2.0 * digit_w + colon_w + 2.0 * digit_w;
                let mut x = ((size[0] - total) * 0.5).round();
                if let Some(watch) = sprites.blit("stopwatch", [x, bottom], hud_scale, color) {
                    x = watch.max[0];
                    rects.push(watch);
                }
                // Minutes: skip leading zero visually but keep slot (DrawHudNumber2).
                if mins < 10 {
                    x += digit_w;
                    let (r, after) =
                        sprites.number_ltr(mins as u32, x, bottom, hud_scale, color, 1);
                    rects.extend(r);
                    x = after;
                } else {
                    let (r, after) =
                        sprites.number_ltr(mins as u32, x, bottom, hud_scale, color, 2);
                    rects.extend(r);
                    x = after;
                }
                // Colon = two FillRGBA 2×2 dots (stock client, not scaled).
                let dot = 2.0_f32;
                let cx = x + (colon_w * 0.5 - dot * 0.5).round();
                for y in [
                    bottom + (font_h * 0.25).round(),
                    bottom + font_h - (font_h * 0.25).round() - dot,
                ] {
                    rects.push(HudRect {
                        additive: true,
                        glyph: false,
                        disc: None,
                        quad: None,
                        ..HudRect::solid([cx, y], [cx + dot, y + dot], color)
                    });
                }
                x += colon_w;
                let (r, after) = sprites.number_ltr(secs as u32, x, bottom, hud_scale, color, 2);
                rects.extend(r);
                timer_right = after;
            } else {
                let timer = format!("{mins}:{secs:02}");
                let width = timer.chars().count() as f32 * 6.5 * scale;
                text(
                    rects,
                    &timer,
                    [(size[0] - width) * 0.5, bottom],
                    scale * 1.2,
                    color,
                );
                timer_right = (size[0] + width) * 0.5;
            }
        }

        // Scenario icon sits to the right of the timer (CHudScenario).
        if let Some(name) = self.scenario.as_deref() {
            let flash = Instant::now().elapsed().as_millis() / 400 % 2 == 0;
            if flash || name != "bombticking" {
                if let Some(sprites) = &self.sprites {
                    let sh = sprites
                        .size_of(name)
                        .map(|[_, h]| h * hud_scale)
                        .unwrap_or(font_h);
                    let y = bottom - ((sh - font_h) * 0.5).round();
                    let x = timer_right + digit_w * 1.5;
                    if let Some(icon) = sprites.blit(name, [x, y], hud_scale, hud_color) {
                        rects.push(icon);
                    }
                }
            }
        }

        // ── Money (bottom-right, above ammo) ─────────────────────────────
        if self.status.playable && self.hide & HIDE_MONEY == 0 {
            let blinking = self.money_blink_until.is_some_and(|until| {
                until > Instant::now() && (until - Instant::now()).as_millis() / 500 % 2 == 0
            });
            let color = if blinking {
                [1.0, 0.2, 0.15, 1.0]
            } else {
                hud_color
            };
            if let Some(sprites) = &self.sprites {
                let dollar_w = sprites
                    .size_of("dollar")
                    .map(|[w, _]| (w * hud_scale).round())
                    .unwrap_or((18.0 * hud_scale).round());
                // x = ScreenWidth - DollarWidth * 7
                let x = (size[0] - dollar_w * 7.0).round();
                if let Some(dollar) = sprites.blit("dollar", [x, money_y], hud_scale, color) {
                    rects.push(dollar);
                }
                // Tiny account bar under the dollar (FillRGBA 2×2 in stock client).
                let bar = 2.0_f32;
                rects.push(HudRect::solid(
                    [x + dollar_w * 0.25, money_y + font_h * 0.25],
                    [x + dollar_w * 0.25 + bar, money_y + font_h * 0.25 + bar],
                    color,
                ));
                let (digits, _) = sprites.number_field(
                    self.money.max(0) as u32,
                    x + dollar_w,
                    money_y,
                    hud_scale,
                    color,
                    5,
                    false,
                );
                rects.extend(digits);

                // +/- delta popup above the balance.
                if let Some(until) = self.money_delta_until.filter(|u| *u > Instant::now()) {
                    let remain = (until - Instant::now()).as_secs_f32() / 5.0;
                    let alpha = remain.clamp(0.0, 1.0);
                    let delta = self.money_delta;
                    let (sign_spr, dcolor) = if delta >= 0 {
                        ("plus", [0.35, 1.0, 0.45, alpha])
                    } else {
                        ("minus", [1.0, 0.25, 0.2, alpha])
                    };
                    let dy = money_y - dollar_w * 1.5;
                    if let Some(sign) = sprites.blit(sign_spr, [x, dy], hud_scale, dcolor) {
                        rects.push(sign);
                    }
                    let (d_rects, _) = sprites.number_field(
                        delta.unsigned_abs(),
                        x + dollar_w,
                        dy,
                        hud_scale,
                        dcolor,
                        5,
                        false,
                    );
                    rects.extend(d_rects);
                }
            } else {
                text(
                    rects,
                    &format!("${}", self.money.max(0)),
                    [size[0] - 80.0 * scale, money_y],
                    scale * 1.15,
                    color,
                );
            }
        }

        // ── Ammo (bottom-right) ──────────────────────────────────────────
        if self.status.playable && self.hide & HIDE_WEAPONS == 0 {
            let reserve = self
                .ammo_type
                .and_then(|ammo| self.ammo_types.get(ammo as usize).copied())
                .unwrap_or(0);
            if let Some(sprites) = &self.sprites {
                let ammo_key = format!("ammo_{}", self.weapon_key);
                let icon_w = sprites
                    .size_of(&ammo_key)
                    .map(|[w, _]| w * hud_scale)
                    .unwrap_or(24.0 * hud_scale);
                let icon_h = sprites
                    .size_of(&ammo_key)
                    .map(|[_, h]| h * hud_scale)
                    .unwrap_or(24.0 * hud_scale);
                if self.clip >= 0 {
                    // CHudAmmo: ScreenWidth - 8*AmmoWidth - iIconWidth
                    let x0 = (size[0] - 8.0 * digit_w - icon_w).round();
                    let (clip_rects, mut x) = sprites.number_field(
                        self.clip as u32,
                        x0,
                        bottom,
                        hud_scale,
                        hud_color,
                        3,
                        true,
                    );
                    rects.extend(clip_rects);
                    // Vertical bar separator.
                    x += digit_w * 0.5;
                    let bar_w = (digit_w / 10.0).round().max(2.0);
                    rects.push(HudRect::solid(
                        [x, bottom],
                        [x + bar_w, bottom + font_h],
                        hud_color,
                    ));
                    x += bar_w + digit_w * 0.5;
                    let (res_rects, after) = sprites.number_field(
                        u32::from(reserve),
                        x,
                        bottom,
                        hud_scale,
                        hud_color,
                        3,
                        true,
                    );
                    rects.extend(res_rects);
                    let icon_x = after;
                    let icon_y = bottom - (icon_h / 8.0).round();
                    if let Some(icon) =
                        sprites.blit(&ammo_key, [icon_x, icon_y], hud_scale, hud_color)
                    {
                        rects.push(icon);
                    }
                } else if reserve > 0 {
                    // No clip: ScreenWidth - 4*AmmoWidth - iIconWidth
                    let x0 = (size[0] - 4.0 * digit_w - icon_w).round();
                    let (res_rects, after) = sprites.number_field(
                        u32::from(reserve),
                        x0,
                        bottom,
                        hud_scale,
                        hud_color,
                        3,
                        true,
                    );
                    rects.extend(res_rects);
                    let icon_y = bottom - (icon_h / 8.0).round();
                    if let Some(icon) =
                        sprites.blit(&ammo_key, [after, icon_y], hud_scale, hud_color)
                    {
                        rects.push(icon);
                    }
                }
            } else if self.clip >= 0 {
                text(
                    rects,
                    &format!("{} | {reserve}", self.clip),
                    [size[0] - 90.0 * scale, bottom],
                    scale * 1.1,
                    hud_color,
                );
            }
        }

        // ── Flashlight (top-right) ───────────────────────────────────────
        if (self.flashlight_on || self.flashlight_battery < 100)
            && let Some(sprites) = &self.sprites
        {
            if let Some([fw, fh]) = sprites.size_of("flash_empty") {
                let x = size[0] - fw * hud_scale - fw * hud_scale * 0.5;
                let y = fh * hud_scale * 0.5;
                let bat = (self.flashlight_battery as f32 / 100.0).clamp(0.0, 1.0);
                if let Some(empty) = sprites.blit("flash_empty", [x, y], hud_scale, hud_color) {
                    rects.push(empty);
                }
                if bat > 0.0
                    && let Some(full) =
                        sprites.blit_fill("flash_full", [x, y], hud_scale, bat, hud_color)
                {
                    rects.push(full);
                }
                if self.flashlight_on
                    && let Some(beam) = sprites.blit(
                        "flash_beam",
                        [size[0] - fw * hud_scale * 0.5, y],
                        hud_scale,
                        [1.0, 1.0, 0.85, 0.95],
                    )
                {
                    rects.push(beam);
                }
            }
        }

        // ── Status icons (mid-left, upward) ──────────────────────────────
        let mut icon_y = size[1] * 0.5;
        let icon_x = 5.0 * hud_scale;
        let mut status_icons: Vec<(&str, [f32; 4])> = Vec::new();
        if self.item_status & ITEM_DEFUSER != 0 {
            status_icons.push(("defuser", [0.35, 0.85, 1.0, 1.0]));
        }
        if self.item_status & ITEM_NIGHTVISION != 0 {
            status_icons.push(("nvg", [0.35, 1.0, 0.45, 1.0]));
        }
        if self.buy_zone {
            status_icons.push(("buyzone", [0.35, 1.0, 0.45, 1.0]));
        }
        for (name, rgb) in &self.icons {
            if name == "buyzone" || status_icons.len() >= 5 {
                continue;
            }
            status_icons.push((
                name.as_str(),
                [
                    f32::from(rgb[0]) / 255.0,
                    f32::from(rgb[1]) / 255.0,
                    f32::from(rgb[2]) / 255.0,
                    1.0,
                ],
            ));
        }
        for (name, color) in status_icons.into_iter().take(5) {
            if name == "nvg" {
                text(rects, "NVG", [icon_x, icon_y], scale, color);
                icon_y -= 14.0 * scale;
                continue;
            }
            if let Some(sprites) = &self.sprites
                && let Some(icon) = sprites.blit(name, [icon_x, icon_y], hud_scale, color)
            {
                icon_y -= icon.max[1] - icon.min[1] + 2.0 * hud_scale;
                rects.push(icon);
                continue;
            }
            text(
                rects,
                &name.to_ascii_uppercase(),
                [icon_x, icon_y],
                scale,
                color,
            );
            icon_y -= 14.0 * scale;
        }

        // Location under the radar (CHudRadar::DrawPlayerLocation).
        if !self.location.is_empty() && self.status.playable {
            let radar_h = 128.0 * hud_scale;
            let label = &self.location;
            let width = label.chars().count() as f32 * 6.0 * scale;
            let x = ((radar_h * 0.5) - width * 0.5).max(0.0);
            text(
                rects,
                label,
                [x, radar_h + 10.0 * hud_scale],
                scale,
                [0.2, 0.85, 0.25, 0.95],
            );
        }
    }

    /// The words of one status bar line and their color. A part that starts
    /// with a number is left out while that value is zero.
    fn status_line(&self, template: &str, client: &Client) -> (String, [f32; 4]) {
        let value = |slot: usize| self.status_values.get(slot).copied().unwrap_or(0);
        let word = |key: &'static str| {
            self.titles
                .get(&key.to_ascii_lowercase())
                .map_or(key, |title| title.trim())
        };
        let mut out = String::new();
        let mut color = CHAT_COLOR_DEFAULT;
        for part in self.title(template.trim_end()).split('\n') {
            let rest = part.trim_start_matches(|c: char| c.is_ascii_digit());
            let slot: usize = part[..part.len() - rest.len()].parse().unwrap_or(0);
            if slot != 0 && value(slot) == 0 {
                continue;
            }
            let mut chars = if rest.len() < part.len() {
                rest.strip_prefix(' ').unwrap_or(rest).chars().peekable()
            } else {
                part.chars().peekable()
            };
            while let Some(c) = chars.next() {
                if c != '%' {
                    out.push(c);
                    continue;
                }
                let Some(kind) = chars.next() else { break };
                if kind == '%' {
                    out.push('%');
                    continue;
                }
                let mut argument = 0;
                while let Some(digit) = chars.peek().and_then(|c| c.to_digit(10)) {
                    argument = argument * 10 + digit as usize;
                    chars.next();
                }
                match kind {
                    'p' => {
                        let id = u8::try_from(value(argument)).unwrap_or(0);
                        if let Some(name) = player_name(client, id) {
                            out.push_str(name);
                            color = self.team_color(id);
                        } else {
                            out.push_str("******");
                        }
                    }
                    'i' => out.push_str(&value(argument).to_string()),
                    'h' => out.push_str(word("Health")),
                    'c' => out.push_str(match value(argument) {
                        1 => word("Friend"),
                        2 => word("Enemy"),
                        3 => word("Hostage"),
                        _ => "",
                    }),
                    _ => {}
                }
            }
        }
        (out.trim().to_owned(), color)
    }

    /// Who is aimed at, as long as the server says so: at the bottom left, or
    /// under the crosshair with `hud_centerid`.
    fn draw_status_bar(&self, size: [f32; 2], client: &Client, rects: &mut Vec<HudRect>) {
        let watching = !self.status.playable && self.status.spectator_mode != 0;
        if watching || self.hide & HIDE_ALL != 0 {
            return;
        }
        let px = chat_font_height(size[1]);
        for (row, template) in self.status_lines.iter().enumerate() {
            let (line, color) = self.status_line(template, client);
            if line.is_empty() {
                continue;
            }
            let position = if row == 0 && self.name_centered.get() {
                let x = (size[0] - chat_text_width(&line, px)) * 0.5;
                [x.max(0.0), size[1] * 0.5 + px]
            } else {
                [CHAT_MARGIN_X, status_bar_top(size[1]) - row as f32 * px]
            };
            chat_text(rects, &line, position, px, color);
        }
    }

    fn draw_bar(&self, size: [f32; 2], scale: f32, rects: &mut Vec<HudRect>, hud_color: [f32; 4]) {
        let y = (size[1] * 0.5).floor() + BAR_BELOW_CENTER;
        if let Some((deadline, total)) = self.bar {
            let left = deadline.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                let fraction = 1.0 - left.as_secs_f32() / total.as_secs_f32().max(0.001);
                progress_bar(size[0], y, self.hud_scale.get(), fraction, hud_color, rects);
                return;
            }
        }
        if let Some((percent, caption)) = &self.bot_progress {
            let fraction = f32::from(*percent) / 100.0;
            let bar_y = if caption.is_empty() {
                y
            } else {
                let hy = size[1] * 0.5;
                let text_w = caption.chars().count() as f32 * 6.0 * scale;
                text(
                    rects,
                    caption,
                    [(size[0] - text_w) * 0.5, hy],
                    scale,
                    hud_color,
                );
                hy + 16.0 * scale
            };
            progress_bar(
                size[0],
                bar_y,
                self.hud_scale.get(),
                fraction,
                hud_color,
                rects,
            );
        }
    }

    fn draw_scope(&self, size: [f32; 2], rects: &mut Vec<HudRect>) {
        // CS sniper scope activates at FOV ≤ 40.
        if !self.status.playable || self.status.fov > 40.0 {
            return;
        }
        let [w, h] = size;
        let [cx, cy] = [w * 0.5, h * 0.5];
        let side = h.min(w);
        let left = cx - side * 0.5;
        let top = cy - side * 0.5;
        let right = left + side;
        let bottom = top + side;
        // Letterbox bars outside the square viewport.
        let black = [0.0, 0.0, 0.0, 1.0];
        if left > 0.0 {
            rects.push(HudRect::solid([0.0, 0.0], [left, h], black));
            rects.push(HudRect::solid([right, 0.0], [w, h], black));
        }
        if top > 0.0 {
            rects.push(HudRect::solid([left, 0.0], [right, top], black));
            rects.push(HudRect::solid([left, bottom], [right, h], black));
        }
        let half = side * 0.5;
        if let Some(sprites) = &self.sprites {
            let white = [1.0, 1.0, 1.0, 1.0];
            // Arc TGAs are quarter-circles; scale each to half the viewport.
            let scale = half
                / sprites
                    .size_of("scope_nw")
                    .map(|s| s[0].max(1.0))
                    .unwrap_or(256.0);
            for (name, pos) in [
                ("scope_nw", [left, top]),
                ("scope_ne", [cx, top]),
                ("scope_sw", [left, cy]),
                ("scope_se", [cx, cy]),
            ] {
                if let Some(arc) = sprites.blit(name, pos, scale, white) {
                    rects.push(arc);
                }
            }
        } else {
            // Fallback black panels if arcs failed to load.
            rects.push(HudRect::solid([left, top], [cx, cy], black));
            rects.push(HudRect::solid([cx, top], [right, cy], black));
            rects.push(HudRect::solid([left, cy], [cx, bottom], black));
            rects.push(HudRect::solid([cx, cy], [right, bottom], black));
        }
        // 1px crosshair through the scope centre.
        rects.push(HudRect::solid(
            [left, cy],
            [right, cy + 1.0],
            [0.0, 0.0, 0.0, 0.9],
        ));
        rects.push(HudRect::solid(
            [cx, top],
            [cx + 1.0, bottom],
            [0.0, 0.0, 0.0, 0.9],
        ));
    }

    /// The arcs round the crosshair on the sides the player was hit from.
    fn draw_damage(&self, size: [f32; 2], rects: &mut Vec<HudRect>) {
        // Part of the stock health display: gone with it, and for spectators.
        if !self.status.playable || self.hide & (HIDE_HEALTH | HIDE_ALL) != 0 {
            return;
        }
        let Some(sprites) = &self.sprites else {
            return;
        };
        let scale = SPRITE_SCALE * self.hud_scale.get();
        for (side, strength) in self.pain_left(Instant::now()).into_iter().enumerate() {
            let name = format!("pain_{side}");
            let Some([w, h]) = sprites.size_of(&name) else {
                continue;
            };
            if strength <= PAIN_SEEN {
                continue;
            }
            let (w, h) = (w * scale, h * scale);
            let [x, y] = [size[0] * 0.5, size[1] * 0.5];
            let at = [
                [x - w * 0.5, y - h * 3.0],
                [x + w * 2.0, y - h * 0.5],
                [x - w * 0.5, y + h * 2.0],
                [x - w * 3.0, y - h * 0.5],
            ][side];
            let shade = strength.max(0.5);
            rects.extend(sprites.blit(&name, at, scale, [shade, shade, shade, 1.0]));
        }
    }

    fn draw_nvg_battery(&self, size: [f32; 2], scale: f32, rects: &mut Vec<HudRect>) {
        let hud_scale = SPRITE_SCALE * self.hud_scale.get();
        let bat = (self.flash_battery as f32 / 100.0).clamp(0.0, 1.0);
        let green = [0.25, 1.0, 0.35, 0.95];
        if let Some(sprites) = &self.sprites {
            if let Some([fw, fh]) = sprites.size_of("flash_empty") {
                let x = size[0] - fw * hud_scale - fw * hud_scale * 0.5;
                let y = fh * hud_scale * 0.5 + fh * hud_scale * 1.15;
                if let Some(empty) = sprites.blit("flash_empty", [x, y], hud_scale, green) {
                    rects.push(empty);
                }
                if bat > 0.0
                    && let Some(full) =
                        sprites.blit_fill("flash_full", [x, y], hud_scale, bat, green)
                {
                    rects.push(full);
                }
                return;
            }
        }
        text(
            rects,
            &format!("NVG {}", self.flash_battery),
            [size[0] - 72.0 * scale, size[1] * 0.14],
            scale,
            green,
        );
    }

    fn draw_death_notices(&self, size: [f32; 2], rects: &mut Vec<HudRect>) {
        let now = Instant::now();
        // Below the spectator's top bar when observing.
        let observing = !self.status.playable && self.status.spectator_mode != 0;
        let units = if observing { 32.0 + 64.0 } else { 32.0 };
        let top = (units * size[1] / 480.0).round();
        let live = self.death_notices.iter().filter(|n| n.expires > now);
        kill_feed::draw(live, self.sprites.as_ref(), size[0], top, rects);
    }

    /// Classic CS 1.6 `CVoiceStatus` HUD:
    ///   - local speaking indicator (`icntlk_pl.tga`, 32×32) at bottom-right above money;
    ///   - up to 5 remote speaker pills along the right-middle edge (`y = height / 2`),
    ///     stacking downward, sized per name, flat team-colored background (CT blue,
    ///     T red, Spectator grey/white), white `640_speaker4.tga` icon, white name.
    fn draw_voice_status(&self, size: [f32; 2], client: &Client, rects: &mut Vec<HudRect>) {
        const MAX_SPEAKERS: usize = 5;
        const RIGHT_MARGIN: f32 = 10.0;
        const ROW_H: f32 = 22.0;
        const ROW_GAP: f32 = 18.0;
        const PAD_LEFT: f32 = 3.0;
        const ICON_GAP: f32 = 5.0;
        const PAD_RIGHT: f32 = 16.0;
        const MAX_BOX_W: f32 = 286.0;
        const VOICE_ALPHA: f32 = 0.72;
        const ICON_SCALE: f32 = 1.0;
        let voice_text_scale = TEXT_SCALE * 1.1;

        let now = Instant::now();
        let local_id = client.server.as_ref().map(|s| s.player_number + 1);
        let speakers: Vec<(&str, &str)> = self
            .talking
            .iter()
            .filter(|&(&id, &until)| until > now && Some(id) != local_id)
            .filter_map(|(&id, _)| {
                let name = player_name(client, id)?;
                let team = self.scores.get(&id).map(|s| s.team.as_str()).unwrap_or("");
                Some((name, team))
            })
            .take(MAX_SPEAKERS)
            .collect();

        if speakers.is_empty() && !self.local_talking {
            return;
        }

        // ── Local player speaking icon (`icntlk_pl.tga`) at bottom-right ──
        if self.local_talking {
            let font_h = self
                .sprites
                .as_ref()
                .and_then(|s| s.size_of("number_0"))
                .map(|[_, h]| (h * SPRITE_SCALE).round())
                .unwrap_or((25.0 * SPRITE_SCALE).round());
            let observing = !self.status.playable && self.status.spectator_mode != 0;
            let anchor_y = if observing {
                (size[1] - (size[1] * (66.0 / 480.0)).round().max(48.0) - 12.0).round()
            } else {
                (size[1] - 3.0 * font_h - 8.0).round()
            };
            let [local_w, local_h] = self
                .sprites
                .as_ref()
                .and_then(|s| s.size_of("voice_local"))
                .map(|[w, h]| [w.round(), h.round()])
                .unwrap_or([32.0, 32.0]);
            let x = (size[0] - RIGHT_MARGIN - local_w).round();
            let y = (anchor_y - local_h).round();
            if let Some(icon) = self
                .sprites
                .as_ref()
                .and_then(|s| s.blit("voice_local", [x, y], 1.0, [1.0, 1.0, 1.0, 1.0]))
            {
                rects.push(icon);
            } else {
                rects.push(HudRect::solid(
                    [x, y],
                    [x + local_w, y + local_h],
                    [0.0, 0.0, 0.0, 0.55],
                ));
                text(
                    rects,
                    "MIC",
                    [x + 4.0, y + (local_h - 10.0) * 0.5],
                    TEXT_SCALE,
                    [1.0, 0.75, 0.15, 1.0],
                );
            }
        }

        if speakers.is_empty() {
            return;
        }

        // ── Remote speaker pills (right-middle, stacking downward) ────────
        let [raw_icon_w, raw_icon_h] = self
            .sprites
            .as_ref()
            .and_then(|s| s.size_of("voice_speaker"))
            .unwrap_or([16.0, 16.0]);
        let icon_w = (raw_icon_w * ICON_SCALE).round();
        let icon_h = (raw_icon_h * ICON_SCALE).round();
        let start_y = (size[1] * 0.5).round();
        let white = [1.0, 1.0, 1.0, 1.0];

        for (idx, (name, team)) in speakers.iter().enumerate() {
            let y0 = start_y + idx as f32 * (ROW_H + ROW_GAP);
            let y1 = y0 + ROW_H;
            if y1 > size[1] {
                break;
            }

            let max_text_w = (MAX_BOX_W - PAD_LEFT - icon_w - ICON_GAP - PAD_RIGHT).max(16.0);
            let mut label = String::new();
            for ch in name.chars() {
                label.push(ch);
                if text_width(&label, voice_text_scale) > max_text_w {
                    label.pop();
                    break;
                }
            }
            let name_w = text_width(&label, voice_text_scale);
            let box_w = (PAD_LEFT + icon_w + ICON_GAP + name_w + PAD_RIGHT)
                .ceil()
                .min(MAX_BOX_W);
            let x1 = (size[0] - RIGHT_MARGIN).round();
            let x0 = (x1 - box_w).round();

            // Classic CS 1.6 team colors: CT blue, T red, Spectator grey/white.
            let bg = match *team {
                "CT" => [153.0 / 255.0, 204.0 / 255.0, 1.0, VOICE_ALPHA],
                "TERRORIST" => [1.0, 64.0 / 255.0, 64.0 / 255.0, VOICE_ALPHA],
                _ => [204.0 / 255.0, 204.0 / 255.0, 204.0 / 255.0, VOICE_ALPHA],
            };
            rects.push(HudRect::solid([x0, y0], [x1, y1], bg));

            let icon_x = (x0 + PAD_LEFT).round();
            let icon_y = (y0 + (ROW_H - icon_h) * 0.5).round();
            if let Some(icon) = self
                .sprites
                .as_ref()
                .and_then(|s| s.blit("voice_speaker", [icon_x, icon_y], ICON_SCALE, white))
            {
                rects.push(icon);
            } else {
                text(
                    rects,
                    "(",
                    [icon_x + 4.0, (y0 + 4.0).round()],
                    voice_text_scale,
                    white,
                );
            }

            let text_x = (icon_x + icon_w + ICON_GAP).round();
            let text_y = (y0 + (ROW_H - 9.0 * voice_text_scale) * 0.5).round();
            text(rects, &label, [text_x, text_y], voice_text_scale, white);
        }
    }

    fn draw_radar(&self, _size: [f32; 2], scale: f32, rects: &mut Vec<HudRect>) {
        if RADAR_TEMP_DISABLED || !self.radar_enabled {
            return;
        }
        if self.radar.is_empty() && !self.status.playable {
            return;
        }
        let hud_scale = SPRITE_SCALE * self.hud_scale.get();
        // Stock CS draws radar at (0,0); opaque when cl_radartype≠0.
        let (cx, cy, radius) = if let Some(sprites) = &self.sprites {
            // cl_radartype 0 = transparent, 1 = solid/opaque.
            let solid = self.radar_solid;
            let sheet = if solid && sprites.contains("radaropaque") {
                "radaropaque"
            } else {
                "radar"
            };
            // SPR_Set(…, 25,75,25) drawn additively, or 200 grey with holes.
            let tint = if sheet == "radaropaque" {
                [200.0 / 255.0, 200.0 / 255.0, 200.0 / 255.0, 1.0]
            } else {
                [25.0 / 255.0, 75.0 / 255.0, 25.0 / 255.0, 1.0]
            };
            if let Some(bg) = sprites.blit(sheet, [0.0, 0.0], hud_scale, tint) {
                let radius = (bg.max[0] - bg.min[0]) * 0.5;
                let cx = bg.min[0] + radius;
                let cy = bg.min[1] + radius;
                rects.push(bg);
                (cx, cy, radius)
            } else {
                let radius = 64.0 * hud_scale;
                rects.push(HudRect::solid(
                    [0.0, 0.0],
                    [radius * 2.0, radius * 2.0],
                    [0.02, 0.05, 0.02, 0.55],
                ));
                (radius, radius, radius)
            }
        } else {
            let radius = 36.0 * scale;
            rects.push(HudRect::solid(
                [0.0, 0.0],
                [radius * 2.0, radius * 2.0],
                [0.02, 0.05, 0.02, 0.55],
            ));
            (radius, radius, radius)
        };
        let range = 800.0;
        for blip in &self.radar {
            let x = cx + (blip.right / range).clamp(-1.0, 1.0) * radius * 0.9;
            let y = cy - (blip.forward / range).clamp(-1.0, 1.0) * radius * 0.9;
            let (color, size_px) = if blip.bomb {
                ([1.0, 0.85, 0.15, 1.0], 3.0)
            } else if blip.hostage {
                ([0.35, 1.0, 0.45, 0.95], 2.0)
            } else if blip.friendly {
                ([0.35, 0.85, 1.0, 0.95], 2.0)
            } else {
                ([1.0, 0.35, 0.25, 0.95], 2.0)
            };
            rects.push(HudRect {
                min: [x - size_px * scale, y - size_px * scale],
                max: [x + size_px * scale, y + size_px * scale],
                color,
                uv: None,
                overview: false,
                avatar: false,
                additive: false,
                glyph: false,
                disc: None,
                quad: None,
            });
        }
    }

    fn draw_net_graph(&self, size: [f32; 2], scale: f32, rects: &mut Vec<HudRect>) {
        // Modes match stock CS: 1 compact, 2 + traffic bars, 3 text + loss/choke.
        let mode = self.net_graph_mode;
        if mode == 0 {
            return;
        }
        let line = 11.0 * scale;
        let show_bars = mode == 2 && !self.net_graph.is_empty();
        let lines = if mode == 3 { 5 } else { 4 };
        let text_h = line * lines as f32 + 6.0 * scale;
        let bar_h = if show_bars { 48.0 * scale } else { 0.0 };
        let width = (220.0 * scale).min(size[0] * 0.45);
        let height = text_h + bar_h;
        let x0 = size[0] - width - 8.0 * scale;
        let y0 = size[1] - height - 8.0 * scale;
        rects.push(HudRect::solid(
            [x0, y0],
            [x0 + width, y0 + height],
            [0.0, 0.0, 0.0, 0.5],
        ));
        if show_bars {
            let n = self.net_graph.len().max(1) as f32;
            let bar_w = (width / n).max(1.0);
            for (i, &(bytes, latency)) in self.net_graph.iter().enumerate() {
                let h = ((bytes as f32 / 1400.0).clamp(0.05, 1.0)) * (bar_h - 4.0 * scale);
                let x = x0 + i as f32 * bar_w;
                rects.push(HudRect::solid(
                    [x, y0 + bar_h - h],
                    [x + bar_w.max(1.0), y0 + bar_h],
                    [0.2, 0.85, 0.3, 0.85],
                ));
                let lh = ((latency as f32 / 200.0).clamp(0.0, 1.0)) * 8.0 * scale;
                rects.push(HudRect::solid(
                    [x, y0],
                    [x + bar_w.max(1.0), y0 + lh.max(1.0)],
                    [0.95, 0.75, 0.15, 0.9],
                ));
            }
        }
        let catalog = self.catalog();
        let white = [1.0, 1.0, 1.0, 0.92];
        let mut y = y0 + bar_h + 3.0 * scale;
        let fps = if self.net_fps > 0.0 {
            self.net_fps
        } else {
            0.0
        };
        text(
            rects,
            &i18n::tr!(
                catalog,
                i18n::Key::HudNetFps,
                fps = format_args!("{fps:.0}"),
                latency = self.net_latency_ms,
                rate = format_args!("{:.0}", self.net_updaterate)
            ),
            [x0 + 4.0 * scale, y],
            scale,
            white,
        );
        y += line;
        text(
            rects,
            &i18n::tr!(
                catalog,
                i18n::Key::HudNetReceived,
                bytes = format_args!("{:4}", self.net_in_bytes),
                rate = format_args!("{:.2}", self.net_in_kbs)
            ),
            [x0 + 4.0 * scale, y],
            scale,
            white,
        );
        y += line;
        text(
            rects,
            &i18n::tr!(
                catalog,
                i18n::Key::HudNetSent,
                bytes = format_args!("{:4}", self.net_out_bytes),
                rate = format_args!("{:.2}", self.net_out_kbs)
            ),
            [x0 + 4.0 * scale, y],
            scale,
            white,
        );
        y += line;
        if mode == 3 {
            text(
                rects,
                &i18n::tr!(
                    catalog,
                    i18n::Key::HudNetLoss,
                    loss = format_args!("{:4.1}", self.net_loss),
                    choke = format_args!("{:4.1}", self.net_choke)
                ),
                [x0 + 4.0 * scale, y],
                scale,
                white,
            );
        } else {
            // Mode 1/2: the command rate.
            text(
                rects,
                &i18n::tr!(
                    catalog,
                    i18n::Key::HudNetCommands,
                    rate = format_args!("{:.0}", self.net_cmdrate)
                ),
                [x0 + 4.0 * scale, y],
                scale,
                [0.85, 0.85, 0.85, 0.85],
            );
        }
    }

    fn draw_fade(&self, size: [f32; 2], rects: &mut Vec<HudRect>) {
        let Some(fade) = &self.fade else {
            return;
        };
        let elapsed = fade.started.elapsed();
        let alpha = if fade.stay && elapsed >= fade.duration {
            fade.color[3]
        } else if elapsed < fade.duration {
            let t =
                (elapsed.as_secs_f32() / fade.duration.as_secs_f32().max(0.001)).clamp(0.0, 1.0);
            if fade.fade_out {
                fade.color[3] * t
            } else {
                fade.color[3] * (1.0 - t)
            }
        } else if elapsed < fade.duration + fade.hold {
            if fade.fade_out { fade.color[3] } else { 0.0 }
        } else {
            0.0
        };
        if alpha < 0.02 {
            return;
        }
        let color = if fade.modulate {
            // Approximate FFADE_MODULATE (dst * mix(1, colour, alpha)): darker cover.
            let [r, g, b, _] = fade.color;
            let factor = [
                r * alpha + (1.0 - alpha),
                g * alpha + (1.0 - alpha),
                b * alpha + (1.0 - alpha),
            ];
            let cover = (1.0 - factor[0].min(factor[1]).min(factor[2])).clamp(0.05, 0.95);
            [
                (1.0 - factor[0]).clamp(0.0, 1.0),
                (1.0 - factor[1]).clamp(0.0, 1.0),
                (1.0 - factor[2]).clamp(0.0, 1.0),
                cover,
            ]
        } else {
            [fade.color[0], fade.color[1], fade.color[2], alpha]
        };
        rects.push(HudRect {
            min: [0.0, 0.0],
            max: size,
            color,
            uv: None,
            overview: false,
            avatar: false,
            additive: false,
            glyph: false,
            disc: None,
            quad: None,
        });
    }

    /// CS Steam / NextClient SpectatorGUI: letterbox bars + scores/timer/map + target strip.
    fn draw_spectator_gui(
        &self,
        size: [f32; 2],
        scale: f32,
        client: &Client,
        rects: &mut Vec<HudRect>,
    ) {
        let hud_scale = (size[1] / 480.0).max(1.0);
        let bar = (size[1] * 54.0 / 480.0).round();
        let orange = [1.0, 176.0 / 255.0, 0.0, 1.0];
        let muted = [1.0, 176.0 / 255.0, 0.0, 0.72];
        let bar_alpha = [0.0, 0.0, 0.0, 175.0 / 255.0];
        let char_w = 6.0 * hud_scale;
        let xres = |x: f32| (x * size[0] / 640.0).round();

        rects.push(HudRect::solid([0.0, 0.0], [size[0], bar], bar_alpha));
        rects.push(HudRect::solid(
            [0.0, size[1] - bar],
            [size[0], size[1]],
            bar_alpha,
        ));

        // Top right: team scores, amber divider, money or map above round timer.
        // Scaled proportionally to `bar` so it stays centered at every resolution.
        let top_font = (hud_scale * 0.9).max(1.0);
        let (t_wins, ct_wins) = self.team_score;
        let line1 = (bar * 0.20).round();
        let line2 = (bar * 0.56).round();
        let on_team = matches!(
            self.team_of(client.server.as_ref().map_or(0, |s| s.player_number + 1)),
            Some("CT" | "TERRORIST")
        );
        let info = if on_team {
            format!("${}", self.money)
        } else {
            self.map_label.clone()
        };
        // A planted bomb takes the round clock away, as in the game.
        let timer = if let Some(deadline) = self.round_deadline.filter(|_| !self.bomb_planted) {
            let secs = deadline.saturating_duration_since(Instant::now()).as_secs();
            format!("{}:{:02}", secs / 60, secs % 60)
        } else {
            String::new()
        };
        let watch = (12.0 * top_font).round();
        let gap = (4.0 * top_font).round();
        let column = text_width(&info, top_font)
            .max(watch + gap + text_width(&timer, top_font))
            .ceil();
        let pad = (10.0 * hud_scale).round();
        let info_x = size[0] - column - pad;
        let divider = info_x - (10.0 * hud_scale).round();
        for (key, fallback, wins, y) in [
            (
                "Cstrike_Spec_CT_Score",
                self.catalog().t(i18n::Key::HudCounterTerroristsScore),
                ct_wins,
                line1,
            ),
            (
                "Cstrike_Spec_Ter_Score",
                self.catalog().t(i18n::Key::HudTerroristsScore),
                t_wins,
                line2,
            ),
        ] {
            let label = self
                .titles
                .get(&key.to_ascii_lowercase())
                .map(String::as_str)
                .unwrap_or(fallback);
            let value = format!("{} {wins}", label.trim_end());
            let x = divider - (12.0 * hud_scale).round() - text_width(&value, top_font);
            text(rects, &value, [x, y], top_font, orange);
        }
        rects.push(HudRect::solid(
            [divider, (bar * 0.16).round()],
            [divider + 1.0, (bar * 0.86).round()],
            [188.0 / 255.0, 112.0 / 255.0, 0.0, 160.0 / 255.0],
        ));
        text(rects, &info, [info_x, line1], top_font, orange);
        if !timer.is_empty() {
            if let Some(sprites) = &self.sprites {
                let native = sprites.size_of("stopwatch").map_or(watch, |[w, _]| w);
                let at = [info_x, line2];
                rects.extend(sprites.blit("stopwatch", at, watch / native.max(1.0), orange));
            }
            text(
                rects,
                &timer,
                [info_x + watch + gap, line2],
                top_font,
                orange,
            );
        }

        // Without the options menu: watched player's name centered + subtle mode & hint.
        let mode_label = spectator_mode_name(self.status.spectator_mode, self.catalog());
        if !self.spec_menu_open {
            let caption = if matches!(self.status.spectator_mode, 3 | 5)
                && self.status.spectator_target.is_empty()
            {
                mode_label.to_owned()
            } else {
                self.spectator_caption()
            };
            let name_font = (hud_scale * 1.15).max(1.2);
            let color = if matches!(self.status.spectator_mode, 3 | 5)
                && self.status.spectator_target.is_empty()
            {
                orange
            } else {
                notice_color(self.team_of(self.status.spectator_target_id))
            };
            let x = (size[0] - text_width(&caption, name_font)) * 0.5;
            let y = (size[1] - bar * 0.62).round();
            text(rects, &caption, [x, y], name_font, color);
            let _ = muted;

            self.draw_spectator_map(size, rects);
            return;
        }

        // ── Bottom bar: Options ▾ | < name (hp) ▾ > | camera mode ▾ ─────
        let btn_h = (22.0 * hud_scale).round();
        let btn_y = size[1] - bar + ((bar - btn_h) * 0.5).round();
        let border_col = [188.0 / 255.0, 112.0 / 255.0, 0.0, 0.85];
        let box_fill = [0.0, 0.0, 0.0, 0.72];
        let hover_fill = [196.0 / 255.0, 130.0 / 255.0, 0.0, 0.45];
        let [cx, cy] = self.spec_cursor;
        let hit = |x: f32, y: f32, w: f32, h: f32| cx >= x && cx <= x + w && cy >= y && cy <= y + h;
        let draw_box = |rects: &mut Vec<HudRect>, x: f32, y: f32, w: f32, h: f32, active: bool| {
            let thick = (1.0 * hud_scale).max(1.0);
            rects.push(HudRect::solid(
                [x, y],
                [x + w, y + h],
                if active { hover_fill } else { box_fill },
            ));
            rects.push(HudRect::solid([x, y], [x + w, y + thick], border_col));
            rects.push(HudRect::solid(
                [x, y + h - thick],
                [x + w, y + h],
                border_col,
            ));
            rects.push(HudRect::solid([x, y], [x + thick, y + h], border_col));
            rects.push(HudRect::solid(
                [x + w - thick, y],
                [x + w, y + h],
                border_col,
            ));
        };
        let draw_caret = |rects: &mut Vec<HudRect>, right_x: f32, mid_y: f32| {
            // Small downward triangle on the right edge of combo boxes.
            let rows = (3.0 * hud_scale).round().max(3.0) as i32;
            let cx = right_x - (8.0 * hud_scale).round();
            let top_y = mid_y - (rows as f32) * 0.5;
            for r in 0..rows {
                let half = (rows - 1 - r) as f32;
                rects.push(HudRect::solid(
                    [cx - half, top_y + r as f32],
                    [cx + half + 1.0, top_y + r as f32 + 1.0],
                    orange,
                ));
            }
        };

        let btn_font = (hud_scale * 0.9).max(1.0);
        let text_y = btn_y + ((btn_h - 9.0 * btn_font) * 0.5).max(2.0);
        let opt_x = (5.0 * hud_scale).round();
        let opt_w = xres(135.0);
        let mid_w = xres(300.0);
        let mid_x = (size[0] * 0.5 - xres(150.0)).round();
        let arrow_w = xres(20.0);
        let prev_x = (size[0] * 0.5 - xres(175.0)).round();
        let next_x = (size[0] * 0.5 + xres(155.0)).round();
        let view_w = xres(135.0);
        let view_x = (size[0] - xres(140.0)).round();

        // Options (left)
        draw_box(
            rects,
            opt_x,
            btn_y,
            opt_w,
            btn_h,
            self.spec_popup == SpecPopup::Options || hit(opt_x, btn_y, opt_w, btn_h),
        );
        text(
            rects,
            self.catalog().t(i18n::Key::HudOptions),
            [opt_x + 8.0 * hud_scale, text_y],
            btn_font,
            orange,
        );
        draw_caret(rects, opt_x + opt_w, btn_y + btn_h * 0.5);

        // Prev / Player combo / Next (center)
        draw_box(
            rects,
            prev_x,
            btn_y,
            arrow_w,
            btn_h,
            hit(prev_x, btn_y, arrow_w, btn_h),
        );
        text(
            rects,
            "<",
            [prev_x + (arrow_w - text_width("<", btn_font)) * 0.5, text_y],
            btn_font,
            orange,
        );

        let name = self.spectator_caption();
        let name_color = if self.status.spectator_target.is_empty() {
            orange
        } else {
            team_hud_color(self.team_of(self.status.spectator_target_id))
        };
        draw_box(
            rects,
            mid_x,
            btn_y,
            mid_w,
            btn_h,
            self.spec_popup == SpecPopup::Players || hit(mid_x, btn_y, mid_w, btn_h),
        );
        text(
            rects,
            &name,
            [mid_x + 8.0 * hud_scale, text_y],
            btn_font,
            name_color,
        );
        draw_caret(rects, mid_x + mid_w, btn_y + btn_h * 0.5);

        draw_box(
            rects,
            next_x,
            btn_y,
            arrow_w,
            btn_h,
            hit(next_x, btn_y, arrow_w, btn_h),
        );
        text(
            rects,
            ">",
            [next_x + (arrow_w - text_width(">", btn_font)) * 0.5, text_y],
            btn_font,
            orange,
        );

        // Camera mode combo (right)
        let mode = spectator_mode_name(self.status.spectator_mode, self.catalog());
        draw_box(
            rects,
            view_x,
            btn_y,
            view_w,
            btn_h,
            self.spec_popup == SpecPopup::Modes || hit(view_x, btn_y, view_w, btn_h),
        );
        text(
            rects,
            mode,
            [view_x + 8.0 * hud_scale, text_y],
            btn_font,
            orange,
        );
        draw_caret(rects, view_x + view_w, btn_y + btn_h * 0.5);

        let _ = char_w;
        self.draw_spectator_map(size, rects);
        self.draw_spectator_popup(size, hud_scale, bar, client, rects);
        let _ = scale;
    }

    /// The watched player's name and health. `SpecHealth2` comes only on
    /// a change, so `HealthInfo` fills in.
    fn spectator_caption(&self) -> String {
        let name = &self.status.spectator_target;
        if name.is_empty() {
            return self.catalog().t(i18n::Key::HudNoTarget).to_owned();
        }
        let health = self
            .scores
            .get(&self.status.spectator_target_id)
            .and_then(|score| score.health)
            .unwrap_or(self.spec_health);
        if health > 0 {
            format!("{name} ({health})")
        } else {
            name.clone()
        }
    }

    /// The inset map outside the map modes, which draw it whole.
    fn draw_spectator_map(&self, size: [f32; 2], rects: &mut Vec<HudRect>) {
        if !matches!(self.status.spectator_mode, 5 | 6) && self.spec_pip {
            self.draw_round_radar(size, rects);
        }
    }

    /// The overview lying in the world, seen through the map camera: its
    /// layer at `HEIGHT`, the players marked on it.
    fn draw_map_view(&self, size: [f32; 2], rects: &mut Vec<HudRect>) {
        self.draw_map_layer(size, rects);
        // The frame of the inset, which the renderer fills.
        if self.spec_pip && !self.status.spectator_target.is_empty() {
            let [x, y, width, height] = spectator_inset_rect(size);
            rects.push(HudRect::solid(
                [x - 2.0, y - 2.0],
                [x + width + 2.0, y + height + 2.0],
                [1.0, 0.63, 0.0, 0.8],
            ));
        }
    }

    fn draw_map_layer(&self, size: [f32; 2], rects: &mut Vec<HudRect>) {
        rects.push(HudRect::solid([0.0, 0.0], size, [0.0, 0.0, 0.0, 1.0]));
        let (Some(ov), Some(view)) = (&self.overview, &self.map_view) else {
            return;
        };
        let (forward, right) = (view.forward(), view.right());
        let up = right.cross(forward);
        // A 90 degree view; a wide window keeps the whole 4:3 picture.
        let focal = (size[0] * 0.5).min(size[1] * (2.0 / 3.0));
        let project = |point: Vec3| {
            let to = point - view.origin;
            let depth = to.dot(forward).max(1.0);
            [
                size[0] * 0.5 + to.dot(right) / depth * focal,
                size[1] * 0.5 - to.dot(up) / depth * focal,
            ]
        };
        // The layer and everything on it sink as the view tips over.
        let level = ov.height * (90.0 - view.pitch) / 90.0;
        // Small flat pieces keep the perspective close enough.
        const COLUMNS: usize = 32;
        const ROWS: usize = 24;
        for row in 0..ROWS {
            for column in 0..COLUMNS {
                let uvs = [[0, 0], [1, 0], [1, 1], [0, 1]].map(|[x, y]| {
                    [
                        (column + x) as f32 / COLUMNS as f32,
                        (row + y) as f32 / ROWS as f32,
                    ]
                });
                let corners = uvs.map(|uv| {
                    let [x, y] = ov.uv_to_world(uv);
                    project(Vec3::new(x, y, level))
                });
                rects.push(HudRect::overview_quad(corners, uvs));
            }
        }
        let radius = (size[1] / 100.0).max(4.0);
        for blip in &self.overview_blips {
            let [x, y] = blip.position;
            let color = match blip.kind {
                2 => [1.0, 0.2, 0.15, 1.0],  // bomb
                3 => [1.0, 0.85, 0.35, 1.0], // hostage
                1 => [0.35, 0.65, 1.0, 1.0],
                _ => [1.0, 0.55, 0.15, 1.0],
            };
            let at = project(Vec3::new(x, y, level));
            if blip.is_target {
                rects.push(HudRect::circle(at, radius * 1.5, [1.0, 1.0, 0.2, 1.0]));
            }
            rects.push(HudRect::circle(at, radius, color));
            if let Some(name) = &blip.name {
                let px = (size[1] / 54.0).round().max(11.0);
                let left = at[0] - chat_text_width(name, px) * 0.5;
                chat_text(rects, name, [left, at[1] + radius + 2.0], px, color);
            }
        }
        // Which way the watched player faces.
        if let Some((x, y, yaw)) = self.overview_focus {
            let (sin, cos) = yaw.to_radians().sin_cos();
            for step in 2..=6 {
                let reach = step as f32 * 30.0;
                let at = project(Vec3::new(x + cos * reach, y + sin * reach, level));
                rects.push(HudRect::circle(at, radius * 0.35, [1.0, 1.0, 0.35, 0.9]));
            }
        }
    }

    /// NextClient's observer radar: the map turning under the watched
    /// player, who is the only one marked.
    fn draw_round_radar(&self, size: [f32; 2], rects: &mut Vec<HudRect>) {
        let (Some(ov), Some((fx, fy, yaw))) = (&self.overview, self.overview_focus) else {
            return;
        };
        // 0.2 of the height times `hud_radar_scale` 1.15.
        let radius = (size[1] * 0.2 * 1.15 * 0.5).round();
        let center = [
            (size[1] * 0.02).round() + radius,
            (size[1] * 0.16).round() + radius,
        ];
        // World units a screen pixel covers, at `hud_radar_map_scale` 0.8.
        let units = 25.0 * 216.0 / (radius * 2.0);
        let (sin, cos) = yaw.to_radians().sin_cos();
        // Corners clockwise from the top left; the view direction is up.
        let corners = [[-1.0, 1.0], [1.0, 1.0], [1.0, -1.0], [-1.0, -1.0]].map(|[r, u]| {
            let (right, up) = (r * radius * units, u * radius * units);
            ov.world_to_uv(fx + up * cos + right * sin, fy + up * sin - right * cos)
        });
        let rim = [190.0 / 255.0, 160.0 / 255.0, 60.0 / 255.0, 0.9];
        rects.push(HudRect::circle(center, radius + 1.5, rim));
        rects.push(HudRect::circle(center, radius, [0.0, 0.0, 0.0, 1.0]));
        let mut map = HudRect::overview_image(
            [center[0] - radius, center[1] - radius],
            [center[0] + radius, center[1] + radius],
            [0.0, 0.0, 1.0, 1.0],
            [1.0; 4],
        );
        map.disc = Some(corners);
        rects.push(map);
        // The view arrow, then the dot over its tail.
        let [x, y] = center;
        for row in 0..9 {
            let half = row as f32 * 0.5;
            let top = y - 13.0 + row as f32;
            rects.push(HudRect::solid(
                [x - half, top],
                [x + half + 1.0, top + 1.0],
                [1.0; 4],
            ));
        }
        rects.push(HudRect::circle(center, 5.5, [0.1, 0.9, 0.2, 1.0]));
    }

    /// Living / active players for the center spectator player dropdown.
    fn spec_player_entries(&self, client: &Client) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for &id in self.scores.keys() {
            let Some(raw) = player_name(client, id) else {
                continue;
            };
            let name = raw.trim();
            if name.is_empty() {
                continue;
            }
            let team = self.team_of(id).unwrap_or("");
            if team.eq_ignore_ascii_case("SPECTATOR") {
                continue;
            }
            let label = if team.eq_ignore_ascii_case("CT") {
                format!("{name} (CT)")
            } else if team.eq_ignore_ascii_case("TERRORIST") {
                format!("{name} (TERRORIST)")
            } else {
                name.to_owned()
            };
            out.push((name.to_owned(), label));
        }
        out
    }

    /// Popup menu rising upward from the active bottom-bar dropdown (CS 1.6 / NextClient).
    fn draw_spectator_popup(
        &self,
        size: [f32; 2],
        hud_scale: f32,
        bar: f32,
        client: &Client,
        rects: &mut Vec<HudRect>,
    ) {
        if self.spec_popup == SpecPopup::None {
            return;
        }
        let orange = [1.0, 176.0 / 255.0, 0.0, 1.0];
        let border = [188.0 / 255.0, 112.0 / 255.0, 0.0, 0.85];
        let panel_bg = [0.0, 0.0, 0.0, 0.82];
        let active_bg = [196.0 / 255.0, 130.0 / 255.0, 0.0, 0.50];
        let xres = |x: f32| (x * size[0] / 640.0).round();
        let row_h = (28.0 * hud_scale).round();
        let font = (hud_scale * 0.9).max(1.0);
        let [cx, cy] = self.spec_cursor;
        let hit = |x: f32, y: f32, w: f32, h: f32| cx >= x && cx <= x + w && cy >= y && cy <= y + h;

        let (x, w, rows): (f32, f32, Vec<(String, bool)>) = match self.spec_popup {
            SpecPopup::None => return,
            SpecPopup::Options => {
                let opt_x = (5.0 * hud_scale).round();
                let opt_w = xres(135.0);
                let pip = if self.spec_pip {
                    self.catalog().t(i18n::Key::HudPipOOn)
                } else {
                    self.catalog().t(i18n::Key::HudPipOOff)
                };
                let director = self.catalog().t(if self.spec_auto_director {
                    i18n::Key::HudAutoDirectorOn
                } else {
                    i18n::Key::HudAutoDirectorOff
                });
                (
                    opt_x,
                    opt_w,
                    vec![
                        (self.catalog().t(i18n::Key::HudCloseDuck).to_owned(), false),
                        (pip.to_owned(), self.spec_pip),
                        (
                            self.catalog().t(i18n::Key::HudShowScoresTab).to_owned(),
                            self.scoreboard,
                        ),
                        (director.to_owned(), self.spec_auto_director),
                    ],
                )
            }
            SpecPopup::Players => {
                let mid_w = xres(300.0);
                let mid_x = (size[0] * 0.5 - xres(150.0)).round();
                let max_rows = (((size[1] - bar * 2.0 - 8.0) / row_h).floor() as usize).max(1);
                let list = self
                    .spec_player_entries(client)
                    .into_iter()
                    .take(max_rows)
                    .map(|(raw, label)| {
                        let selected = raw.eq_ignore_ascii_case(&self.status.spectator_target);
                        (label, selected)
                    })
                    .collect();
                (mid_x, mid_w, list)
            }
            SpecPopup::Modes => {
                let view_w = xres(135.0);
                let view_x = (size[0] - xres(140.0)).round();
                let modes: [(&str, i32); 6] = [
                    (self.catalog().t(i18n::Key::HudChaseMapOverview), 6),
                    (self.catalog().t(i18n::Key::HudFreeMapOverview), 5),
                    (self.catalog().t(i18n::Key::HudFirstPerson), 4),
                    (self.catalog().t(i18n::Key::HudFreeLook), 3),
                    (self.catalog().t(i18n::Key::HudFreeChaseCamera), 2),
                    (self.catalog().t(i18n::Key::HudLockedChaseCamera), 1),
                ];
                let list = modes
                    .into_iter()
                    .map(|(label, mode)| (label.to_owned(), self.status.spectator_mode == mode))
                    .collect();
                (view_x, view_w, list)
            }
        };

        if rows.is_empty() {
            return;
        }
        let panel_h = rows.len() as f32 * row_h;
        let top_y = (size[1] - bar - panel_h).max(bar + 2.0);
        let thick = (1.0 * hud_scale).max(1.0);
        rects.push(HudRect::solid(
            [x, top_y],
            [x + w, top_y + panel_h],
            panel_bg,
        ));
        rects.push(HudRect::solid([x, top_y], [x + w, top_y + thick], border));
        rects.push(HudRect::solid(
            [x, top_y + panel_h - thick],
            [x + w, top_y + panel_h],
            border,
        ));
        rects.push(HudRect::solid(
            [x, top_y],
            [x + thick, top_y + panel_h],
            border,
        ));
        rects.push(HudRect::solid(
            [x + w - thick, top_y],
            [x + w, top_y + panel_h],
            border,
        ));

        for (index, (label, selected)) in rows.into_iter().enumerate() {
            let ry = top_y + index as f32 * row_h;
            let hovered = hit(x, ry, w, row_h);
            if selected || hovered {
                rects.push(HudRect::solid(
                    [x + thick, ry],
                    [x + w - thick, ry + row_h],
                    active_bg,
                ));
            }
            let ty = ry + ((row_h - 9.0 * font) * 0.5).max(2.0);
            text(rects, &label, [x + 8.0 * hud_scale, ty], font, orange);
        }
    }

    /// Handle a left-click while the bottom spectator bar is open.
    pub fn click_spectator_menu(
        &mut self,
        size: [f32; 2],
        cursor: [f32; 2],
        client: &Client,
    ) -> Option<SpecAction> {
        self.spec_cursor = cursor;
        let [cx, cy] = cursor;
        let hud_scale = (size[1] / 480.0).max(1.0);
        let bar = (size[1] * 54.0 / 480.0).round();
        let btn_h = (22.0 * hud_scale).round();
        let btn_y = size[1] - bar + ((bar - btn_h) * 0.5).round();
        let xres = |x: f32| (x * size[0] / 640.0).round();
        let row_h = (28.0 * hud_scale).round();
        let hit = |x: f32, y: f32, w: f32, h: f32| cx >= x && cx <= x + w && cy >= y && cy <= y + h;

        let opt_x = (5.0 * hud_scale).round();
        let opt_w = xres(135.0);
        let mid_w = xres(300.0);
        let mid_x = (size[0] * 0.5 - xres(150.0)).round();
        let arrow_w = xres(20.0);
        let prev_x = (size[0] * 0.5 - xres(175.0)).round();
        let next_x = (size[0] * 0.5 + xres(155.0)).round();
        let view_w = xres(135.0);
        let view_x = (size[0] - xres(140.0)).round();

        // 1. Check active popup rows first.
        match self.spec_popup {
            SpecPopup::Options => {
                let count = 4usize;
                let panel_h = count as f32 * row_h;
                let top_y = (size[1] - bar - panel_h).max(bar + 2.0);
                if hit(opt_x, top_y, opt_w, panel_h) {
                    let idx = ((cy - top_y) / row_h).floor() as usize;
                    self.spec_popup = SpecPopup::None;
                    return match idx {
                        0 => Some(SpecAction::Close),
                        1 => Some(SpecAction::TogglePip),
                        2 => Some(SpecAction::ToggleScores),
                        3 => Some(SpecAction::ToggleDirector),
                        _ => None,
                    };
                }
            }
            SpecPopup::Players => {
                let max_rows = (((size[1] - bar * 2.0 - 8.0) / row_h).floor() as usize).max(1);
                let players: Vec<String> = self
                    .spec_player_entries(client)
                    .into_iter()
                    .take(max_rows)
                    .map(|(raw, _)| raw)
                    .collect();
                if !players.is_empty() {
                    let panel_h = players.len() as f32 * row_h;
                    let top_y = (size[1] - bar - panel_h).max(bar + 2.0);
                    if hit(mid_x, top_y, mid_w, panel_h) {
                        let idx = ((cy - top_y) / row_h).floor() as usize;
                        self.spec_popup = SpecPopup::None;
                        return players.get(idx).cloned().map(SpecAction::SelectPlayer);
                    }
                }
            }
            SpecPopup::Modes => {
                let modes = [6, 5, 4, 3, 2, 1];
                let panel_h = modes.len() as f32 * row_h;
                let top_y = (size[1] - bar - panel_h).max(bar + 2.0);
                if hit(view_x, top_y, view_w, panel_h) {
                    let idx = ((cy - top_y) / row_h).floor() as usize;
                    self.spec_popup = SpecPopup::None;
                    return modes.get(idx).copied().map(SpecAction::SelectMode);
                }
            }
            SpecPopup::None => {}
        }

        // 2. Check bottom bar buttons.
        if hit(opt_x, btn_y, opt_w, btn_h) {
            self.spec_popup = if self.spec_popup == SpecPopup::Options {
                SpecPopup::None
            } else {
                SpecPopup::Options
            };
            return None;
        }
        if hit(prev_x, btn_y, arrow_w, btn_h) {
            self.spec_popup = SpecPopup::None;
            return Some(SpecAction::PrevPlayer);
        }
        if hit(mid_x, btn_y, mid_w, btn_h) {
            self.spec_popup = if self.spec_popup == SpecPopup::Players {
                SpecPopup::None
            } else {
                SpecPopup::Players
            };
            return None;
        }
        if hit(next_x, btn_y, arrow_w, btn_h) {
            self.spec_popup = SpecPopup::None;
            return Some(SpecAction::NextPlayer);
        }
        if hit(view_x, btn_y, view_w, btn_h) {
            self.spec_popup = if self.spec_popup == SpecPopup::Modes {
                SpecPopup::None
            } else {
                SpecPopup::Modes
            };
            return None;
        }

        self.spec_popup = SpecPopup::None;
        None
    }

    fn draw_menu(&self, size: [f32; 2], _scale: f32, menu: &ServerMenu, rects: &mut Vec<HudRect>) {
        // Classic GoldSrc / CS 1.6 / NextClient CHudMenu:
        // EngineFont, added to the view, on the left around the vertical middle,
        // no background box, with \w/\r/\y/\d color codes and \R right-alignment.
        let trimmed = menu.body.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            return;
        }
        let lines: Vec<&str> = trimmed
            .split('\n')
            .map(|l| l.trim_end_matches('\r'))
            .collect();

        let px = message_font_height(size[1]);
        let line_height = px + 2.0;
        let left_x = 20.0;
        let right_edge = size[0] * 0.5;
        // Stock `CHudMenu` counts 12 px a line here whatever the font.
        let start_y = (size[1] * 0.5 - (lines.len() / 2) as f32 * 12.0 - 40.0).max(16.0);

        let mut color = MENU_WHITE;
        for (index, line) in lines.iter().enumerate() {
            let y = start_y + index as f32 * line_height;
            let mut left_runs: Vec<(String, [f32; 4])> = Vec::new();
            let mut right_runs: Vec<(String, [f32; 4])> = Vec::new();
            let mut right_aligned = false;
            let mut buf = String::new();

            let flush = |buf: &mut String,
                         color: [f32; 4],
                         right_aligned: bool,
                         left_runs: &mut Vec<(String, [f32; 4])>,
                         right_runs: &mut Vec<(String, [f32; 4])>| {
                if !buf.is_empty() {
                    let run = (std::mem::take(buf), color);
                    if right_aligned {
                        right_runs.push(run);
                    } else {
                        left_runs.push(run);
                    }
                }
            };

            let mut chars = line.chars();
            while let Some(ch) = chars.next() {
                if ch != '\\' {
                    buf.push(ch);
                    continue;
                }
                let code = chars.next();
                let next = match code {
                    Some('R') => None,
                    Some('#') => menu_hex_color(&mut chars),
                    Some('\\') => {
                        buf.push('\\');
                        continue;
                    }
                    Some(code) => menu_color(code),
                    None => None,
                };
                if next.is_none() && code != Some('R') {
                    continue;
                }
                flush(
                    &mut buf,
                    color,
                    right_aligned,
                    &mut left_runs,
                    &mut right_runs,
                );
                match next {
                    Some(next) => color = next,
                    None => right_aligned = true,
                }
            }
            flush(
                &mut buf,
                color,
                right_aligned,
                &mut left_runs,
                &mut right_runs,
            );

            let mut pen_x = left_x;
            for (segment, seg_color) in &left_runs {
                pen_x += glow_text(rects, segment, [pen_x, y], px, *seg_color);
            }

            if !right_runs.is_empty() {
                let right_w: f32 = right_runs
                    .iter()
                    .map(|(segment, _)| chat_text_width(segment, px))
                    .sum();
                let mut rx = (right_edge - right_w).max(pen_x + 12.0);
                for (segment, seg_color) in &right_runs {
                    rx += glow_text(rects, segment, [rx, y], px, *seg_color);
                }
            }
        }
    }

    /// The VGUI2 scoreboard, in pixels of a 1011 high screen.
    /// Dynamically grows to fit all players up to 92% of the viewport height,
    /// and compacts row spacing when a full server (e.g. 18–32 players) needs more room.
    fn draw_scores(&self, size: [f32; 2], client: &Client, rects: &mut Vec<HudRect>) {
        const WIDTH: f32 = 1169.0;
        const MIN_HEIGHT: f32 = 320.0;
        const BODY_TOP: f32 = 56.0;
        // From a team's header to its first player, then between rows.
        const FIRST_ROW: f32 = 37.0;
        const ROW: f32 = 44.0;
        // Right edges of the columns.
        const STATE: f32 = 504.0;
        const HP: f32 = 652.0;
        const MONEY: f32 = 772.0;
        const SCORE: f32 = 865.0;
        const DEATHS: f32 = 961.0;
        const LATENCY: f32 = 1066.0;
        const ORANGE: [f32; 4] = [1.0, 176.0 / 255.0, 0.0, 1.0];

        // `svc_pings` slots are 0 based, score ids 1 based.
        let ping = |id: u8| client.pings.get(&(id - 1)).copied().unwrap_or(0);
        let local = client.server.as_ref().map(|s| s.player_number + 1);
        let fallback_score = Score::default();
        let mut rows: Vec<_> = self
            .scores
            .iter()
            .filter_map(|(&id, score)| Some((id, player_name(client, id)?, score)))
            .collect();
        if let Some(local_id) = local
            && !self.scores.contains_key(&local_id)
            && let Some(name) = player_name(client, local_id)
        {
            rows.push((local_id, name, &fallback_score));
        }
        rows.sort_by_key(|(id, _, score)| (std::cmp::Reverse(score.frags), score.deaths, *id));

        let is_playing_team = |team: &str| team == "TERRORIST" || team == "CT";
        let show_hp = rows.iter().any(|(_, _, score)| {
            is_playing_team(&score.team)
                && score.attrib & SCORE_DEAD == 0
                && score.health.is_some_and(|h| h > 0)
        });
        let show_money = rows
            .iter()
            .any(|(_, _, score)| is_playing_team(&score.team) && score.money.is_some());

        let (t_score, ct_score) = self.team_score;
        let mut teams = [
            (
                "TERRORIST",
                self.catalog().t(i18n::Key::HudTerrorists),
                Some(t_score),
                [1.0, 0.25, 0.25, 1.0],
            ),
            (
                "CT",
                self.catalog().t(i18n::Key::HudCounterTerrorists),
                Some(ct_score),
                [0.6, 0.8, 1.0, 1.0],
            ),
            (
                "SPECTATOR",
                self.catalog().t(i18n::Key::HudSpectators),
                None,
                [0.8, 0.8, 0.8, 1.0],
            ),
        ];
        if ct_score > t_score {
            teams.swap(0, 1);
        }

        let team_groups: Vec<_> = teams
            .into_iter()
            .filter_map(|(team, label, wins, color)| {
                let members: Vec<_> = rows
                    .iter()
                    .filter(|(_, _, score)| {
                        if wins.is_some() {
                            score.team == team
                        } else {
                            !is_playing_team(&score.team)
                        }
                    })
                    .collect();
                (!members.is_empty()).then_some((label, wins, color, members))
            })
            .collect();

        let u = (size[1] / 1011.0).min(size[0] / 1200.0);
        let max_height = (size[1] * 0.92 / u).max(MIN_HEIGHT);
        let total_players: usize = team_groups.iter().map(|(_, _, _, m)| m.len()).sum();
        let natural_body = team_groups.len() as f32 * FIRST_ROW + total_players as f32 * ROW;
        let natural_height = BODY_TOP + natural_body;
        let height = natural_height.clamp(MIN_HEIGHT, max_height);
        let fit = if natural_body > 0.0 && natural_height > max_height {
            ((height - BODY_TOP) / natural_body).clamp(0.45, 1.0)
        } else {
            1.0
        };
        let first_row = FIRST_ROW * fit;
        let row = ROW * fit;
        let avatar_half = (16.0 * fit).clamp(8.0, 16.0);

        let left = ((size[0] - WIDTH * u) * 0.5).round();
        let top = ((size[1] - height * u) * 0.5).round();
        let scale = 2.0 * u;
        let row_scale = scale * fit.sqrt().clamp(0.72, 1.0);
        let fill = |rects: &mut Vec<HudRect>, [x0, y0, x1, y1]: [f32; 4], color| {
            let min = [(left + x0 * u).round(), (top + y0 * u).round()];
            let max = [
                (left + x1 * u).round().max(min[0] + 1.0),
                (top + y1 * u).round().max(min[1] + 1.0),
            ];
            rects.push(HudRect::solid(min, max, color));
        };
        // `y` is the middle of the line.
        let write_scaled =
            |rects: &mut Vec<HudRect>, value: &str, x: f32, y: f32, s: f32, color| {
                let position = [left + x * u, top + y * u - 6.5 * s];
                text(rects, value, position, s, color);
            };
        let write_right_scaled =
            |rects: &mut Vec<HudRect>, value: &str, x: f32, y: f32, s: f32, color| {
                write_scaled(rects, value, x - text_width(value, s) / u, y, s, color);
            };

        // Panel with clipped corners and a dim orange edge.
        let back = [0.0, 0.0, 0.0, 0.5];
        let edge = [1.0, 176.0 / 255.0, 0.0, 0.3];
        fill(rects, [4.0, 0.0, WIDTH - 4.0, 4.0], back);
        fill(rects, [0.0, 4.0, WIDTH, height - 4.0], back);
        fill(rects, [4.0, height - 4.0, WIDTH - 4.0, height], back);
        fill(rects, [6.0, 0.0, WIDTH - 6.0, 1.0], edge);
        fill(rects, [6.0, height - 1.0, WIDTH - 6.0, height], edge);
        fill(rects, [0.0, 6.0, 1.0, height - 6.0], edge);
        fill(rects, [WIDTH - 1.0, 6.0, WIDTH, height - 6.0], edge);
        for (x, dx) in [(0.0, 1.0), (WIDTH - 1.0, -1.0)] {
            for (y, dy) in [(0.0, 1.0), (height - 1.0, -1.0)] {
                for (step_x, step_y) in [(1.0, 4.0), (2.0, 2.0), (4.0, 1.0)] {
                    let [x, y] = [x + dx * step_x, y + dy * step_y];
                    fill(rects, [x, y, x + 1.0, y + 1.0], edge);
                }
            }
        }

        let title = if self.server_name.is_empty() {
            "Counter-Strike"
        } else {
            self.server_name.as_str()
        };
        write_scaled(rects, title, 11.0, 15.0, scale, ORANGE);
        if show_hp {
            write_right_scaled(rects, "HP", HP, 19.0, scale, ORANGE);
        }
        if show_money {
            write_right_scaled(
                rects,
                self.catalog().t(i18n::Key::HudMoney),
                MONEY,
                19.0,
                scale,
                ORANGE,
            );
        }
        for (label, x) in [
            (self.catalog().t(i18n::Key::HudScore), SCORE),
            (self.catalog().t(i18n::Key::HudDeaths), DEATHS),
            (self.catalog().t(i18n::Key::HudLatency), LATENCY),
        ] {
            write_right_scaled(rects, label, x, 19.0, scale, ORANGE);
        }
        fill(rects, [5.0, 32.0, WIDTH - 7.0, 33.0], edge);

        let mut y = BODY_TOP;
        let line_offset = (13.0 * fit).max(8.0);
        for (label, wins, color, members) in team_groups {
            if y + line_offset + first_row > height + 1.0 {
                continue;
            }
            write_scaled(rects, label, 60.0, y, row_scale, color);
            let count = members.len();
            let x = 60.0 + text_width(label, row_scale) / u;
            write_scaled(
                rects,
                &self
                    .catalog()
                    .plural_n(i18n::Key::HudPlayerCount, count as u64),
                x,
                y,
                row_scale,
                color,
            );
            if let Some(wins) = wins {
                write_right_scaled(rects, &wins.to_string(), SCORE, y, row_scale, color);
                let pings: Vec<u32> = members
                    .iter()
                    .map(|(id, ..)| u32::from(ping(*id)))
                    .filter(|&ping| ping > 0)
                    .collect();
                if !pings.is_empty() {
                    let mean = pings.iter().sum::<u32>() / pings.len() as u32;
                    write_right_scaled(rects, &mean.to_string(), LATENCY, y, row_scale, color);
                }
            }
            fill(
                rects,
                [5.0, y + line_offset, WIDTH - 7.0, y + line_offset + 1.0],
                color,
            );
            y += first_row;

            for &&(id, name, score) in &members {
                if y + row * 0.45 > height + 1.0 {
                    break;
                }
                let own = local == Some(id);
                if own {
                    fill(
                        rects,
                        [5.0, y - row * 0.5, WIDTH - 5.0, y + row * 0.5],
                        [1.0, 1.0, 1.0, 0.1],
                    );
                }
                if let Some(uv) = player_steam_id(client, id).and_then(|sid| self.avatars.uv(sid)) {
                    let min = [
                        (left + (50.0 - avatar_half) * u).round(),
                        (top + (y - avatar_half) * u).round(),
                    ];
                    let max = [
                        (left + (50.0 + avatar_half) * u).round().max(min[0] + 1.0),
                        (top + (y + avatar_half) * u).round().max(min[1] + 1.0),
                    ];
                    rects.push(HudRect::avatar_image(min, max, uv, [1.0, 1.0, 1.0, 1.0]));
                }
                write_scaled(rects, name, 76.0, y, row_scale, color);
                if wins.is_some() {
                    let state = if score.attrib & SCORE_DEAD != 0 {
                        self.catalog().t(i18n::Key::HudDead)
                    } else if score.attrib & SCORE_BOMB != 0 {
                        self.catalog().t(i18n::Key::HudBomb)
                    } else if score.attrib & SCORE_VIP != 0 {
                        "VIP"
                    } else {
                        ""
                    };
                    if !state.is_empty() {
                        write_right_scaled(rects, state, STATE, y, row_scale, color);
                    }
                    if show_hp {
                        let alive = score.attrib & SCORE_DEAD == 0;
                        let health = if own && self.status.playable {
                            Some(self.status.health)
                        } else {
                            score.health.filter(|_| alive)
                        };
                        if let Some(health) = health.filter(|&health| health > 0) {
                            write_right_scaled(rects, &health.to_string(), HP, y, row_scale, color);
                        }
                    }
                    if show_money {
                        let money = if own { Some(self.money) } else { score.money };
                        if let Some(money) = money.filter(|&m| m >= 0) {
                            write_right_scaled(
                                rects,
                                &format!("${money}"),
                                MONEY,
                                y,
                                row_scale,
                                color,
                            );
                        }
                    }
                    write_right_scaled(rects, &score.frags.to_string(), SCORE, y, row_scale, color);
                    write_right_scaled(
                        rects,
                        &score.deaths.to_string(),
                        DEATHS,
                        y,
                        row_scale,
                        color,
                    );
                }
                let bot = client
                    .user_info
                    .get(&(id - 1))
                    .is_some_and(|info| info_value(info, "*bot") == Some("1"));
                if bot {
                    write_right_scaled(
                        rects,
                        self.catalog().t(i18n::Key::HudBot),
                        LATENCY,
                        y,
                        row_scale,
                        color,
                    );
                } else if ping(id) > 0 {
                    write_right_scaled(rects, &ping(id).to_string(), LATENCY, y, row_scale, color);
                }
                y += row;
            }
        }
    }
}

/// Maps a DeathMsg weapon string to a `hud.txt` `d_*` sprite name.
fn death_weapon_sprite(weapon: &str) -> String {
    let key = match weapon {
        "" | "world" => return "d_skull".into(),
        "hegrenade" => "grenade",
        "mp5n" => "mp5navy",
        other => other,
    };
    let name = format!("d_{key}");
    name
}

/// The damage arcs lose this much of their strength a second, and are no
/// longer drawn below the second value.
const PAIN_FADE: f32 = 2.0;
const PAIN_SEEN: f32 = 0.4;

/// How strongly a hit from `origin` lights the arcs ahead, right, behind and
/// left of a player at `eye` looking along `yaw` degrees; `None` when the
/// damage came from nowhere, as a fall does.
fn hit_arcs(origin: [f32; 3], eye: [f32; 3], yaw: f32) -> Option<[f32; 4]> {
    if origin == [0.0; 3] {
        return None;
    }
    let [x, y, z]: [f32; 3] = std::array::from_fn(|axis| origin[axis] - eye[axis]);
    let distance = (x * x + y * y + z * z).sqrt();
    // At the player's own feet, as a grenade may be: every side.
    if distance <= 50.0 {
        return Some([1.0; 4]);
    }
    let (sin, cos) = yaw.to_radians().sin_cos();
    let ahead = (x * cos + y * sin) / distance;
    let right = (x * sin - y * cos) / distance;
    let felt = |amount: f32| if amount > 0.3 { amount } else { 0.0 };
    Some([felt(ahead), felt(right), felt(-ahead), felt(-right)])
}

fn health_color(health: i32, hud_color: [f32; 4]) -> [f32; 4] {
    // cs16-client GetPainColor: default HUD until ≤25, then red.
    if health <= 25 {
        [250.0 / 255.0, 0.0, 0.0, hud_color[3]]
    } else {
        hud_color
    }
}

/// NextClient's name colours in the kill feed and under the spectator.
fn notice_color(team: Option<&str>) -> [f32; 4] {
    match team {
        Some("CT") => [0.6, 0.8, 1.0, 1.0],
        Some("TERRORIST") => [1.0, 0.25, 0.25, 1.0],
        _ => [0.8, 0.8, 0.8, 1.0],
    }
}

/// Console/death-notice team tint (`GetClientColor`).
fn team_hud_color(team: Option<&str>) -> [f32; 4] {
    match team.map(|t| t.to_ascii_uppercase()).as_deref() {
        Some("CT") => [0.55, 0.78, 1.0, 1.0],
        Some("TERRORIST") | Some("T") => [1.0, 0.65, 0.2, 1.0],
        Some("SPECTATOR") => [0.7, 0.7, 0.7, 1.0],
        _ => [1.0, 1.0, 1.0, 1.0],
    }
}

fn spectator_mode_name(mode: i32, catalog: &i18n::Catalog) -> &str {
    // Labels match Spectate Options in CHudSpectatorGui.
    match mode {
        1 => catalog.t(i18n::Key::HudLockedChase),
        2 => catalog.t(i18n::Key::HudFreeChase),
        3 => catalog.t(i18n::Key::HudFreeLook),
        4 => catalog.t(i18n::Key::HudFirstPerson),
        5 => catalog.t(i18n::Key::HudFreeOverview),
        6 => catalog.t(i18n::Key::HudChaseOverview),
        _ => catalog.t(i18n::Key::HudSpectator),
    }
}

fn player_name(client: &Client, id: u8) -> Option<&str> {
    let info = client.user_info.get(&id.checked_sub(1)?)?;
    info_value(info, "name").filter(|name| !name.is_empty())
}

fn userinfo_steam_id(info: &str) -> Option<u64> {
    let sid = info_value(info, "*sid")?.parse::<u64>().ok()?;
    crate::steam::is_individual_steam_id(sid).then_some(sid)
}

fn player_steam_id(client: &Client, id: u8) -> Option<u64> {
    let info = client.user_info.get(&id.checked_sub(1)?)?;
    userinfo_steam_id(info)
}

const AVATAR_CELL: u32 = 32;
const AVATAR_GRID: u32 = 8;
const AVATAR_ATLAS_SIZE: u32 = AVATAR_CELL * AVATAR_GRID;

struct AvatarAtlas {
    rgba: Vec<u8>,
    slots: std::collections::HashMap<u64, u32>,
    next_slot: u32,
    revision: u64,
}

impl Default for AvatarAtlas {
    fn default() -> Self {
        Self {
            rgba: Vec::new(),
            slots: std::collections::HashMap::new(),
            next_slot: 0,
            revision: 0,
        }
    }
}

impl AvatarAtlas {
    fn contains(&self, steam_id: u64) -> bool {
        self.slots.contains_key(&steam_id)
    }

    fn uv(&self, steam_id: u64) -> Option<[f32; 4]> {
        let slot = *self.slots.get(&steam_id)?;
        let col = slot % AVATAR_GRID;
        let row = slot / AVATAR_GRID;
        let step = 1.0 / AVATAR_GRID as f32;
        Some([
            col as f32 * step,
            row as f32 * step,
            (col + 1) as f32 * step,
            (row + 1) as f32 * step,
        ])
    }

    fn insert(&mut self, steam_id: u64, image: &crate::steam::AvatarImage) {
        if self.slots.contains_key(&steam_id) || image.width == 0 || image.height == 0 {
            return;
        }
        let capacity = AVATAR_GRID * AVATAR_GRID;
        let slot = self.next_slot % capacity;
        self.next_slot = self.next_slot.wrapping_add(1);
        self.slots.retain(|_, existing| *existing != slot);

        let total_bytes = (AVATAR_ATLAS_SIZE * AVATAR_ATLAS_SIZE * 4) as usize;
        if self.rgba.len() != total_bytes {
            self.rgba.resize(total_bytes, 0);
        }

        let dst_x0 = (slot % AVATAR_GRID) * AVATAR_CELL;
        let dst_y0 = (slot / AVATAR_GRID) * AVATAR_CELL;
        let src_w = image.width as usize;
        let src_h = image.height as usize;
        let atlas_w = AVATAR_ATLAS_SIZE as usize;

        for y in 0..AVATAR_CELL as usize {
            let sy = (y * src_h) / AVATAR_CELL as usize;
            let dst_row = ((dst_y0 as usize + y) * atlas_w + dst_x0 as usize) * 4;
            if src_w == AVATAR_CELL as usize {
                let src_row = (sy * src_w) * 4;
                if src_row + AVATAR_CELL as usize * 4 <= image.rgba.len() {
                    self.rgba[dst_row..dst_row + AVATAR_CELL as usize * 4]
                        .copy_from_slice(&image.rgba[src_row..src_row + AVATAR_CELL as usize * 4]);
                }
            } else {
                for x in 0..AVATAR_CELL as usize {
                    let sx = (x * src_w) / AVATAR_CELL as usize;
                    let src_px = (sy * src_w + sx) * 4;
                    let dst_px = dst_row + x * 4;
                    if src_px + 4 <= image.rgba.len() {
                        self.rgba[dst_px..dst_px + 4]
                            .copy_from_slice(&image.rgba[src_px..src_px + 4]);
                    }
                }
            }
        }

        self.slots.insert(steam_id, slot);
        self.revision = self.revision.wrapping_add(1).max(1);
    }

    fn atlas(&self) -> Option<(&[u8], [u32; 2], u64)> {
        (self.revision > 0).then_some((
            self.rgba.as_slice(),
            [AVATAR_ATLAS_SIZE, AVATAR_ATLAS_SIZE],
            self.revision,
        ))
    }
}

/// The line typed for `messagemode <command>`.
pub fn typed_command(command: &str, input: &str) -> Option<String> {
    say_like(command, input)
}

pub fn say_command(input: &str) -> Option<String> {
    say_like("say", input)
}

pub fn say_team_command(input: &str) -> Option<String> {
    say_like("say_team", input)
}

fn say_like(command: &str, input: &str) -> Option<String> {
    let clean: String = input
        .chars()
        .filter(|&c| !c.is_control() && !matches!(c, '"' | '\\' | ';'))
        .collect();
    let clean = clean.trim();
    (!clean.is_empty()).then(|| format!("{command} \"{clean}\""))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_hit_points_where_it_came_from_in_world_units() {
        let mut hud = LiveHud::new(&GameFiles::for_game_dir(Path::new("missing/cstrike")));
        // 10 damage from 800 units along +y, sent in eighths.
        let mut message = vec![0, 10, 0, 0, 0, 0];
        for coord in [800.0_f32, 1600.0, 0.0] {
            message.extend(((coord * 8.0) as i16).to_le_bytes());
        }
        hud.damage_msg(&message);
        assert_eq!(hud.pending_damage, Some([800.0, 1600.0, 0.0]));
        // Looking along +x from x = 800, that is the left.
        hud.resolve_damage([800.0, 800.0, 0.0], 0.0);
        assert_eq!(hud.pain, [0.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn the_geiger_counter_clicks_only_near_radiation() {
        let mut hud = LiveHud::new(&GameFiles::for_game_dir(Path::new("missing/cstrike")));
        for _ in 0..100 {
            hud.geiger_click();
        }
        assert!(hud.pending_sounds.is_empty());
        hud.geiger_range = 40;
        for _ in 0..100 {
            hud.geiger_click();
        }
        assert!(hud.pending_sounds.len() > 50);
        assert!(hud.pending_sounds[0].0.starts_with("player/geiger"));
    }

    use std::path::Path;

    use super::*;

    #[test]
    fn overview_is_looked_for_once_a_map() {
        let files = GameFiles::for_game_dir(std::path::Path::new(""));
        let mut hud = LiveHud::new(&files);
        let mut looked_for = |map: &str| {
            let before = hud.overview_gen;
            hud.set_map_label(map);
            hud.load_overview(&files, map);
            hud.overview_gen != before
        };

        assert!(looked_for("maps/de_one.bsp"));
        assert!(!looked_for("maps/de_one.bsp"));
        assert!(looked_for("maps/de_two.bsp"));
    }

    #[test]
    fn knife_after_c4_has_no_ammo() {
        let mut hud = LiveHud::new(&GameFiles::for_game_dir(std::path::Path::new("")));
        let client = Client::default();
        hud.user_message("CurWeapon", &[1, 6, 0xFF], &client);
        hud.set_weapon_meta(6, "weapon_c4", Some(14));
        hud.user_message("CurWeapon", &[1, 29, 0xFF], &client);
        hud.set_weapon_meta(29, "weapon_knife", None);
        assert_eq!(hud.ammo_type, None);
    }

    #[test]
    fn active_hud_refreshes_client_strings_on_language_switch() {
        let files = GameFiles::for_game_dir(Path::new("missing/cstrike"));
        let mut hud = LiveHud::new(&files);
        let mut i18n = i18n::I18n::load("en", None);
        hud.sync_language(&files, &i18n);
        assert_eq!(hud.spectator_caption(), "No target");
        i18n.set_language("ru");
        hud.sync_language(&files, &i18n);
        assert_eq!(hud.spectator_caption(), "Нет цели");
        i18n.set_language("en");
        hud.sync_language(&files, &i18n);
        assert_eq!(hud.spectator_caption(), "No target");
    }

    #[test]
    fn roster_lists_scored_players_by_team() {
        let mut hud = LiveHud::new(&GameFiles::for_game_dir(Path::new("missing/cstrike")));
        let mut client = Client::default();
        client.user_info.insert(0, r"\name\Alice".to_owned());
        client.user_info.insert(1, r"\name\Bob".to_owned());
        hud.scores.insert(
            1,
            Score {
                team: "CT".into(),
                frags: 3,
                deaths: 1,
                attrib: 0,
                ..Score::default()
            },
        );
        hud.scores.insert(
            2,
            Score {
                team: "TERRORIST".into(),
                frags: 5,
                deaths: 2,
                attrib: 0,
                ..Score::default()
            },
        );
        let roster = hud.roster(&client);
        assert_eq!(
            roster,
            [
                (1, "Alice".into(), "CT".into(), 3, 1),
                (2, "Bob".into(), "TERRORIST".into(), 5, 2),
            ]
        );
    }

    #[test]
    fn formats_server_text_and_chat() {
        let mut hud = LiveHud::new(&GameFiles::for_game_dir(Path::new("missing/cstrike")));
        hud.titles
            .insert("notice".to_owned(), "%s2: %s1".to_owned());
        let mut client = Client::default();
        client.user_info.insert(0, r"\name\RustPlayer".to_owned());

        hud.user_message("TeamInfo", b"\x01CT\0", &client);
        hud.user_message("TextMsg", b"\x04#Notice\0Now\0Round\0", &client);
        assert_eq!(hud.center.as_ref().unwrap().text, "Round: Now");
        hud.user_message("SayText", b"\x01#Cstrike_Chat_All\0\0Hello!\n\0", &client);
        hud.user_message("SayText", b"\x01%s1\0\x04VIP\x01 ready\n\0", &client);
        let plugin_msg = hud.feed.pop_back().unwrap();
        assert_eq!(plugin_msg.text, "VIP ready");
        assert_eq!(
            plugin_msg.segments,
            vec![
                ChatSegment {
                    text: "VIP".into(),
                    color: CHAT_COLOR_GREEN,
                },
                ChatSegment {
                    text: " ready".into(),
                    color: CHAT_COLOR_DEFAULT,
                },
            ]
        );
        let chat_msg = hud.feed.pop_back().unwrap();
        assert_eq!(chat_msg.text, "RustPlayer :  Hello!");
        assert_eq!(
            chat_msg.segments,
            vec![
                ChatSegment {
                    text: "RustPlayer".into(),
                    color: CHAT_COLOR_TEAM_CT,
                },
                ChatSegment {
                    text: " :  Hello!".into(),
                    color: CHAT_COLOR_DEFAULT,
                },
            ]
        );
        hud.user_message("HudText", b"Find cover\0\x01", &client);
        assert_eq!(hud.center.as_ref().unwrap().text, "Find cover");
        assert_eq!(
            say_command(" hello; \"there\" "),
            Some("say \"hello there\"".into())
        );
        assert_eq!(say_team_command("stack"), Some("say_team \"stack\"".into()));
    }

    #[test]
    fn score_numbers_are_signed_and_team_info_sets_the_team() {
        let mut hud = LiveHud::new(&GameFiles::for_game_dir(Path::new("missing/cstrike")));
        let client = Client::default();
        hud.user_message("ScoreInfo", b"\x01\xff\xff\x02\0\0\0\x02\0", &client);
        hud.user_message("TeamInfo", b"\x01TERRORIST\0", &client);
        let score = &hud.scores[&1];
        assert_eq!(
            (&*score.team, score.frags, score.deaths),
            ("TERRORIST", -1, 2)
        );
    }

    #[test]
    fn tracks_money_armor_timer_ammo_and_menu() {
        let mut hud = LiveHud::new(&GameFiles::for_game_dir(Path::new("missing/cstrike")));
        let client = Client::default();
        hud.user_message("Money", &16000u32.to_le_bytes(), &client);
        let mut paid = 16000i32.to_le_bytes().to_vec();
        paid.push(1); // track change → toast delta
        hud.user_message("Money", &paid, &client);
        // No toast when amount unchanged with track=1.
        paid = 16800i32.to_le_bytes().to_vec();
        paid.push(1);
        hud.user_message("Money", &paid, &client);
        assert_eq!(hud.money_delta, 800);
        assert!(hud.money_delta_until.is_some());
        hud.user_message("Battery", &100i16.to_le_bytes(), &client);
        hud.user_message("RoundTime", &125u16.to_le_bytes(), &client);
        hud.user_message("CurWeapon", &[1, 28, 30], &client);
        hud.user_message("AmmoX", &[2, 90], &client);
        hud.ammo_type = Some(2);
        hud.set_weapon_meta(28, "weapon_ak47", Some(2));
        assert_eq!(hud.money, 16800);
        assert_eq!(hud.armor, 100);
        assert!(hud.round_deadline.is_some());
        assert_eq!(hud.clip, 30);
        assert_eq!(hud.ammo_types[2], 90);
        assert!(hud.weapon_name.to_ascii_uppercase().contains("AK47"));

        hud.titles.insert(
            "team_select".into(),
            "Select a team\n1. Terrorist\n2. CT\n".into(),
        );
        // slots 1|2|5 = bits 0,1,4 = 0b10011 = 19
        let mut payload = Vec::from(19u16.to_le_bytes());
        payload.push(0xFF); // hold forever as unsigned, interpreted as i8 -1
        payload.push(0);
        payload.extend_from_slice(b"#Team_Select\0");
        hud.user_message("ShowMenu", &payload, &client);
        assert!(hud.menu_accepts(1));
        assert!(hud.menu_accepts(2));
        assert!(hud.menu_accepts(5));
        assert!(!hud.menu_accepts(3));
        assert!(hud.menu().unwrap().body.contains("Terrorist"));
    }

    #[test]
    fn a_long_menu_is_cut_at_the_limit_between_letters() {
        let mut hud = LiveHud::new(&GameFiles::for_game_dir(Path::new("missing/cstrike")));
        let client = Client::default();
        // One byte, then two-byte letters, so that the limit falls inside one.
        let text = format!("a{}", "я".repeat(600));
        let parts: Vec<&[u8]> = text.as_bytes().chunks(175).collect();
        for (index, part) in parts.iter().enumerate() {
            let more = u8::from(index + 1 < parts.len());
            let mut payload = vec![1, 0, 0xFF, more];
            payload.extend_from_slice(part);
            payload.push(0);
            hud.user_message("ShowMenu", &payload, &client);
        }
        let body = &hud.menu().unwrap().body;
        assert_eq!(body.len(), MENU_MAX_BYTES - 1);
        assert!(body.ends_with('я'));
    }

    #[test]
    fn death_message_builds_kill_feed() {
        let mut hud = LiveHud::new(&GameFiles::for_game_dir(Path::new("missing/cstrike")));
        let mut client = Client::default();
        client.user_info.insert(0, r"\name\Alice".to_owned());
        client.user_info.insert(1, r"\name\Bob".to_owned());
        hud.user_message("DeathMsg", b"\x01\x02\x01ak47\0", &client);
        let notice = hud.death_notices.back().unwrap();
        assert_eq!(notice.killer, "Alice");
        assert_eq!(notice.victim, "Bob");
        assert_eq!(notice.weapon, "d_ak47");
        assert_ne!(notice.rarity & rarity::HEADSHOT, 0);
        assert_eq!(
            hud.scores.get(&2).map(|s| s.attrib & SCORE_DEAD),
            Some(SCORE_DEAD)
        );
    }

    #[test]
    fn status_bar_names_who_the_server_points_at() {
        let mut hud = LiveHud::new(&GameFiles::for_game_dir(Path::new("missing/cstrike")));
        let mut client = Client::default();
        client.user_info.insert(1, r"\name\Bob".to_owned());
        hud.user_message("StatusText", b"\x001 %c1: %p2\n2  %h: %i3%%\0", &client);
        let line = |hud: &LiveHud| hud.status_line(&hud.status_lines[0], &client).0;
        assert_eq!(line(&hud), "");
        for (slot, value) in [(1u8, 1u8), (2, 2), (3, 80)] {
            hud.user_message("StatusValue", &[slot, value, 0], &client);
        }
        assert_eq!(line(&hud), "Friend: Bob Health: 80%");
        // An enemy gets no health line.
        hud.user_message("StatusText", b"\x001 %c1: %p2\0", &client);
        hud.user_message("StatusValue", &[1, 2, 0], &client);
        assert_eq!(line(&hud), "Enemy: Bob");
        hud.user_message("StatusValue", &[1, 0, 0], &client);
        assert_eq!(line(&hud), "");
    }

    #[test]
    fn team_score_icons_and_screen_fade() {
        let mut hud = LiveHud::new(&GameFiles::for_game_dir(Path::new("missing/cstrike")));
        let client = Client::default();
        hud.user_message("TeamScore", b"CT\0\x03\0", &client);
        hud.user_message("TeamScore", b"TERRORIST\0\x05\0", &client);
        assert_eq!(hud.team_score, (5, 3));
        hud.user_message("StatusIcon", b"\x01c4\0\0\xA0\0", &client);
        assert!(hud.icons.contains_key("c4"));
        hud.user_message("StatusIcon", b"\0c4\0", &client);
        assert!(!hud.icons.contains_key("c4"));
        let mut fade = Vec::new();
        fade.extend_from_slice(&4096u16.to_le_bytes()); // 1s duration
        fade.extend_from_slice(&0u16.to_le_bytes());
        fade.extend_from_slice(&0u16.to_le_bytes()); // fade in
        fade.extend_from_slice(&[255, 255, 255, 200]);
        hud.user_message("ScreenFade", &fade, &client);
        assert!(hud.fade.is_some());
    }

    #[test]
    fn motd_chunks_may_split_a_character() {
        let mut hud = LiveHud::new(&GameFiles::for_game_dir(Path::new("missing/cstrike")));
        let client = Client::default();
        let text = "Привет".as_bytes();
        hud.user_message("MOTD", &[&[0], &text[..3], &[0]].concat(), &client);
        hud.user_message("MOTD", &[&[1], &text[3..], &[0]].concat(), &client);
        assert_eq!(hud.take_motd().expect("motd").1, "Привет");
    }

    #[test]
    fn item_status_motd_scenario_and_radio() {
        let mut hud = LiveHud::new(&GameFiles::for_game_dir(Path::new("missing/cstrike")));
        let mut client = Client::default();
        client.user_info.insert(0, r"\name\Alice".to_owned());
        hud.sentences
            .insert("MRAD_COVERME".into(), "radio/ct_coverme".into());
        hud.user_message("ItemStatus", &[ITEM_DEFUSER | ITEM_NIGHTVISION], &client);
        assert_eq!(hud.item_status & ITEM_DEFUSER, ITEM_DEFUSER);
        hud.user_message("ArmorType", &[1], &client);
        assert_eq!(hud.armor_type, 1);
        hud.user_message("Scenario", b"\x01bombticking\0", &client);
        assert_eq!(hud.scenario.as_deref(), Some("bombticking"));
        hud.user_message("Scenario", &[0], &client);
        assert!(hud.scenario.is_none());
        hud.user_message("ServerName", b"Dust2 Pub\0", &client);
        hud.user_message("MOTD", b"\0Welcome to \0", &client);
        hud.user_message("MOTD", b"\x01the server.\0", &client);
        let motd = hud.take_motd().expect("motd");
        assert_eq!(motd.0, "Dust2 Pub");
        assert!(motd.1.contains("Welcome"));
        let mut audio = vec![1];
        audio.extend_from_slice(b"%!MRAD_COVERME\0");
        audio.extend_from_slice(&100i16.to_le_bytes());
        hud.user_message("SendAudio", &audio, &client);
        let sounds = hud.take_sounds();
        assert_eq!(sounds[0].0, "radio/ct_coverme.wav");
        assert!((sounds[0].2 - 1.0).abs() < f32::EPSILON);
        assert!(hud.feed.is_empty());
        hud.titles
            .insert("game_radio".into(), "%s (RADIO): %s".into());
        hud.titles
            .insert("fire_in_the_hole".into(), "Fire in the hole!".into());
        hud.user_message(
            "TextMsg",
            b"\x051\0#Game_radio\0Alice\0#Fire_in_the_hole\0",
            &client,
        );
        assert_eq!(
            hud.feed.back().unwrap().text,
            "Alice (RADIO): Fire in the hole!"
        );
        hud.user_message("BlinkAcct", &[4], &client);
        assert!(hud.money_blink_until.is_some());

        // ReloadSound: volume + shotgun/non-shotgun.
        hud.user_message("ReloadSound", &[128, 1], &client);
        let reload = hud.take_sounds();
        assert_eq!(reload[0].0, "weapons/generic_reload.wav");
        assert!((reload[0].2 - 128.0 / 255.0).abs() < 0.01);
        hud.user_message("ReloadSound", &[200, 0], &client);
        assert_eq!(hud.take_sounds()[0].0, "weapons/generic_shot_reload.wav");

        // Bomb radar + NVG / crosshair / score attribs.
        let mut drop = Vec::new();
        drop.extend_from_slice(&100.0f32.to_le_bytes());
        drop.extend_from_slice(&200.0f32.to_le_bytes());
        drop.extend_from_slice(&0.0f32.to_le_bytes());
        drop.push(1); // planted
        hud.user_message("BombDrop", &drop, &client);
        assert_eq!(hud.bomb_origin, Some([100.0, 200.0, 0.0]));
        assert!(hud.bomb_planted);
        hud.user_message("BombPickup", &[], &client);
        assert!(hud.bomb_origin.is_none());
        hud.user_message("NVGToggle", &[1], &client);
        assert!(hud.nightvision);
        hud.user_message("Crosshair", &[1], &client);
        assert!(hud.force_crosshair);
        hud.user_message("ScoreAttrib", &[1, SCORE_BOMB | SCORE_VIP], &client);
        assert_eq!(
            hud.scores.get(&1).map(|s| s.attrib),
            Some(SCORE_BOMB | SCORE_VIP)
        );
        let mut hostage = vec![0, 3];
        hostage.extend_from_slice(&50.0f32.to_le_bytes());
        hostage.extend_from_slice(&60.0f32.to_le_bytes());
        hostage.extend_from_slice(&10.0f32.to_le_bytes());
        hud.user_message("HostagePos", &hostage, &client);
        assert_eq!(hud.hostages.get(&3), Some(&[50.0, 60.0, 10.0]));
        hud.user_message("HostageK", &[3], &client);
        assert!(!hud.hostages.contains_key(&3));

        let mut shake = Vec::new();
        shake.extend_from_slice(&4096i16.to_le_bytes()); // amplitude 1.0
        shake.extend_from_slice(&8192i16.to_le_bytes()); // 2s
        shake.extend_from_slice(&256i16.to_le_bytes()); // 1 Hz
        hud.user_message("ScreenShake", &shake, &client);
        assert!(hud.shake.is_some());
        hud.user_message("Flashlight", &[1, 80], &client);
        assert!(hud.flashlight_on);
        assert_eq!(hud.flashlight_battery, 80);
        hud.user_message("ReceiveW", &[1], &client);
        assert_eq!(hud.weather, 1);
        hud.user_message("BuyClose", &[], &client);
        hud.user_message("AmmoPickup", &[2, 30], &client);
        assert!(
            hud.take_sounds()
                .iter()
                .any(|(path, _, _)| path.contains("9mmclip"))
        );
        hud.user_message("BotProgress", b"\x01\x40Planting\0", &client);
        assert_eq!(
            hud.bot_progress.as_ref().map(|(p, c)| (*p, c.as_str())),
            Some((64, "Planting"))
        );
        hud.user_message("BotProgress", &[0], &client);
        assert!(hud.bot_progress.is_none());

        let mut corpse = Vec::new();
        corpse.extend_from_slice(b"leet\0");
        corpse.extend_from_slice(&(100i32 * 128).to_le_bytes());
        corpse.extend_from_slice(&(200i32 * 128).to_le_bytes());
        corpse.extend_from_slice(&(0i32 * 128).to_le_bytes());
        corpse.extend_from_slice(&(90i16 * 8).to_le_bytes()); // yaw
        corpse.extend_from_slice(&0i16.to_le_bytes());
        corpse.extend_from_slice(&0i16.to_le_bytes());
        corpse.extend_from_slice(&0i32.to_le_bytes()); // anim delta
        corpse.extend_from_slice(&[3, 0, 1, 2]); // seq, body, team, id
        hud.user_message("ClCorpse", &corpse, &client);
        let spawned = hud.corpses().next().expect("corpse");
        assert_eq!(spawned.model, "leet");
        assert_eq!(spawned.origin, [100.0, 200.0, 0.0]);
        assert_eq!(spawned.sequence, 3);
    }

    #[test]
    fn parses_steam_id_from_userinfo() {
        assert_eq!(
            userinfo_steam_id(r"\name\Player\*sid\76561197960287930\model\urban"),
            Some(76561197960287930)
        );
        assert_eq!(userinfo_steam_id(r"\name\Bot\*bot\1"), None);
        assert_eq!(userinfo_steam_id(r"\name\Fake\*sid\0"), None);
        assert_eq!(userinfo_steam_id(r"\name\Bad\*sid\notanumber"), None);
    }

    #[test]
    fn packs_avatars_into_atlas_slots() {
        let mut atlas = AvatarAtlas::default();
        assert!(atlas.atlas().is_none());

        let img = crate::steam::AvatarImage {
            width: 32,
            height: 32,
            rgba: vec![255; 32 * 32 * 4],
        };
        let sid = 76561197960287930;
        atlas.insert(sid, &img);
        let (rgba, size, rev) = atlas.atlas().expect("atlas ready");
        assert_eq!(size, [AVATAR_ATLAS_SIZE, AVATAR_ATLAS_SIZE]);
        assert_eq!(rev, 1);
        assert_eq!(&rgba[0..4], &[255, 255, 255, 255]);
        assert_eq!(atlas.uv(sid), Some([0.0, 0.0, 0.125, 0.125]));

        // Inserting the same SteamID again is a no-op.
        atlas.insert(sid, &img);
        assert_eq!(atlas.atlas().unwrap().2, 1);
    }

    #[test]
    fn voice_status_draws_remote_boxes_and_local_indicator() {
        let mut hud = LiveHud::new(&GameFiles::for_game_dir(Path::new("missing/cstrike")));
        let mut client = Client::default();
        for idx in 0..7u8 {
            client
                .user_info
                .insert(idx, format!(r"\name\Player{}", idx + 1));
            let team = match idx % 3 {
                0 => "CT",
                1 => "TERRORIST",
                _ => "SPECTATOR",
            };
            let mut msg = vec![idx + 1];
            msg.extend_from_slice(team.as_bytes());
            msg.push(0);
            hud.user_message("TeamInfo", &msg, &client);
            hud.mark_talking(idx + 1);
        }

        let mut rects = Vec::new();
        hud.draw_voice_status([1280.0, 720.0], &client, &mut rects);
        // 5 speaker pills max, starting at y = 360 (screen mid-height) stacking downward.
        let boxes: Vec<&HudRect> = rects
            .iter()
            .filter(|r| {
                r.uv.is_none()
                    && (r.max[0] - r.min[0]) >= 50.0
                    && (r.max[1] - r.min[1]) >= 18.0
                    && (r.color[3] - 0.72).abs() < 1e-4
            })
            .collect();
        assert_eq!(boxes.len(), 5);
        assert_eq!(boxes[0].min[1], 360.0);
        assert!(boxes[1].min[1] > boxes[0].max[1]);
        // Team colors: CT blue, T red, Spectator grey/white.
        assert!(boxes[0].color[2] > boxes[0].color[0]); // CT: blue > red
        assert!(boxes[1].color[0] > boxes[1].color[2]); // T: red > blue
        assert!((boxes[2].color[0] - boxes[2].color[2]).abs() < 1e-4); // Spec: grey

        // Local talking indicator draws even with no remote speakers.
        hud.talking.clear();
        hud.local_talking = true;
        let mut local_rects = Vec::new();
        hud.draw_voice_status([1280.0, 720.0], &client, &mut local_rects);
        assert!(!local_rects.is_empty());
    }

    #[test]
    fn a_hit_lights_the_side_it_came_from() {
        let eye = [10.0, 20.0, 0.0];
        // Looking along +y: ahead is +y and the right hand points to +x.
        let from = |x: f32, y: f32| hit_arcs([10.0 + x, 20.0 + y, 0.0], eye, 90.0).unwrap();
        for (hit, side) in [(from(0.0, 500.0), 0), (from(500.0, 0.0), 1)]
            .into_iter()
            .chain([(from(0.0, -500.0), 2), (from(-500.0, 0.0), 3)])
        {
            assert!(hit[side] > 0.99, "{hit:?}");
            assert_eq!(hit.iter().filter(|&&s| s > 0.0).count(), 1, "{hit:?}");
        }
        assert_eq!(from(20.0, 0.0), [1.0; 4]);
        assert_eq!(hit_arcs([0.0; 3], eye, 90.0), None);
    }

    #[test]
    fn menu_color_codes_cover_stock_ours_and_hex() {
        assert_eq!(menu_color('w'), Some(MENU_WHITE));
        assert!(
            ['y', 'r', 'd', 'g', 'b', 'c', 'o', 'p']
                .map(menu_color)
                .iter()
                .all(Option::is_some)
        );
        assert_eq!(menu_color('R'), None);

        let mut chars = "FF8000tail".chars();
        assert_eq!(menu_hex_color(&mut chars), Some(rgb_color([255, 128, 0])));
        assert_eq!(chars.as_str(), "tail");
        for broken in ["12345", "+12345", "zz0000", "Привет"] {
            let mut chars = broken.chars();
            assert_eq!(menu_hex_color(&mut chars), None);
            assert_eq!(chars.as_str(), broken);
        }
    }
}
