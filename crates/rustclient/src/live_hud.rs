//! Text notifications, chat, scoreboard and the classic CS 1.6 play HUD.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant};

use protocol::client::Client;
use protocol::temp_entity::TextMessage;

use crate::demo_player::info_value;
use crate::game_files::GameFiles;
use crate::hud::{HUD_COLOR, HUD_COLOR_FULL, HudRect, number, text};
use crate::hud_sprites::HudSprites;
use crate::overview::Overview;

const HIDE_WEAPONS: u8 = 1 << 0;
const HIDE_ALL: u8 = 1 << 2;
const HIDE_HEALTH: u8 = 1 << 3;
const HIDE_TIMER: u8 = 1 << 4;
const HIDE_MONEY: u8 = 1 << 5;
const HIDE_CROSSHAIR: u8 = 1 << 6;

const ITEM_NIGHTVISION: u8 = 1 << 0;
const ITEM_DEFUSER: u8 = 1 << 1;

struct Notice {
    text: String,
    expires: Instant,
}

/// Classic top-right death notice with `d_*` weapon sprites.
struct DeathNotice {
    killer: String,
    victim: String,
    /// Sprite name without path, e.g. `d_ak47` / `d_skull`.
    weapon: String,
    headshot: bool,
    /// Teamkill tint (green) vs normal orange weapon.
    teamkill: bool,
    killer_color: [f32; 4],
    victim_color: [f32; 4],
    expires: Instant,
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

struct DamageMark {
    /// Direction of the hit relative to view yaw, radians in [-pi, pi].
    yaw: f32,
    expires: Instant,
}

struct ScreenShake {
    started: Instant,
    duration: Duration,
    /// Max world-unit offset at the start of the shake.
    amplitude: f32,
    /// Oscillations per second.
    frequency: f32,
}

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
    sentences: HashMap<String, String>,
    feed: VecDeque<Notice>,
    center: Option<Notice>,
    channels: BTreeMap<u8, (TextMessage, Notice)>,
    scores: BTreeMap<u8, Score>,
    pub chat: Option<String>,
    /// When true, Enter sends `say_team` instead of `say`.
    pub chat_team: bool,
    pub scoreboard: bool,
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
    round_deadline: Option<Instant>,
    show_timer: bool,
    menu: Option<ServerMenu>,
    menu_chunks: String,
    pub status: PlayerStatus,
    buy_zone: bool,
    icons: BTreeMap<String, [u8; 3]>,
    team_score: (i16, i16),
    fade: Option<ScreenFade>,
    damage: Vec<DamageMark>,
    pending_damage: Option<[f32; 3]>,
    /// Brief full-frame red flash after a Damage usermsg.
    damage_pulse_until: Option<Instant>,
    radar: Vec<RadarBlip>,
    /// `hud_radar` cvar — Options → Multiplayer.
    pub radar_enabled: bool,
    /// `cl_radartype` 1 → solid/opaque radar sprite.
    pub radar_solid: bool,
    /// Plant/defuse progress: (deadline, total duration).
    bar: Option<(Instant, Duration)>,
    /// Bot / objective caption progress (0–100) from `BotProgress`.
    bot_progress: Option<(u8, String)>,
    nightvision: bool,
    flash_battery: u8,
    spec_health: i32,
    /// Strip map title for SpectatorGUI (`Map: de_inferno`).
    map_label: String,
    item_status: u8,
    location: String,
    locations: BTreeMap<u8, String>,
    scenario: Option<String>,
    server_name: String,
    motd_chunks: String,
    /// Completed MOTD ready for the VGUI page: (title, body).
    pub pending_motd: Option<(String, String)>,
    /// Radio / round sounds as `(sound/<path>.wav, pitch, volume)`.
    pub pending_sounds: VecDeque<(String, i32, f32)>,
    status_text: String,
    status_values: [i16; 8],
    status_until: Option<Instant>,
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
    /// Players currently marked as talking via `BotVoice`.
    talking: BTreeMap<u8, Instant>,
    /// Client-side corpses from `ClCorpse`.
    corpses: Vec<ClientCorpse>,
    /// Optional fog tint from the `Fog` usermsg (rgb + density).
    fog: Option<([f32; 3], f32)>,
    /// Classic `sprites/hud.txt` chrome (digits, cross, dollar, …).
    sprites: Option<HudSprites>,
    /// Top-right kill feed with weapon sprites (`CHudDeathNotice`).
    death_notices: VecDeque<DeathNotice>,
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
    pub net_loss: f32,
    pub net_choke: f32,
    /// Client-side spectator options panel (duck / `spec_menu`).
    pub spec_menu_open: bool,
    /// Picture-in-picture overview inset (`spec_mode` PIP / Options).
    pub spec_pip: bool,
    /// Loaded `overviews/<map>` layer for map / inset modes.
    overview: Option<Overview>,
    /// Bumps when the overview BMP is replaced (GPU upload gate).
    overview_gen: u64,
    /// World positions for overview blips: (x, y, kind, is_target).
    /// kind: 0 = T, 1 = CT, 2 = bomb, 3 = hostage.
    overview_blips: Vec<(f32, f32, u8, bool)>,
    /// Watched player facing cone: world (x, y, yaw_degrees).
    overview_focus: Option<(f32, f32, f32)>,
}

/// A body left behind after a player dies (ClCorpse usermsg).
#[derive(Clone)]
pub struct ClientCorpse {
    pub model: String,
    pub origin: [f32; 3],
    pub angles: [f32; 3],
    pub sequence: u8,
    pub body: u8,
    pub expires: Instant,
    pub anim_started: Instant,
}

impl LiveHud {
    pub fn new(files: &GameFiles) -> Self {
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
                            titles.insert(key.to_owned(), body.trim_end().to_owned());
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
        crate::localization::load_titles(files, &mut titles);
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
            sentences,
            feed: VecDeque::new(),
            center: None,
            channels: BTreeMap::new(),
            scores: BTreeMap::new(),
            chat: None,
            chat_team: false,
            scoreboard: false,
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
            round_deadline: None,
            show_timer: true,
            menu: None,
            menu_chunks: String::new(),
            status: PlayerStatus::default(),
            buy_zone: false,
            icons: BTreeMap::new(),
            team_score: (0, 0),
            fade: None,
            damage: Vec::new(),
            pending_damage: None,
            damage_pulse_until: None,
            radar: Vec::new(),
            radar_enabled: true,
            radar_solid: false,
            bar: None,
            bot_progress: None,
            nightvision: false,
            flash_battery: 99,
            spec_health: 0,
            map_label: String::new(),
            item_status: 0,
            location: String::new(),
            locations: BTreeMap::new(),
            scenario: None,
            server_name: String::new(),
            motd_chunks: String::new(),
            pending_motd: None,
            pending_sounds: VecDeque::new(),
            status_text: String::new(),
            status_values: [0; 8],
            status_until: None,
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
            corpses: Vec::new(),
            fog: None,
            sprites: HudSprites::load(files),
            death_notices: VecDeque::new(),
            net_graph: Vec::new(),
            net_graph_mode: 0,
            net_fps: 0.0,
            net_in_bytes: 0,
            net_out_bytes: 0,
            net_in_kbs: 0.0,
            net_out_kbs: 0.0,
            net_updaterate: 0.0,
            net_loss: 0.0,
            net_choke: 0.0,
            net_latency_ms: 0,
            spec_menu_open: false,
            // CS inset overview is on by default while observing.
            spec_pip: true,
            overview: None,
            overview_gen: 0,
            overview_blips: Vec::new(),
            overview_focus: None,
        }
    }

    /// Packed HUD sprite atlas for the wgpu HUD pass, when `hud.txt` loaded.
    pub fn sprite_atlas(&self) -> Option<(&[u8], [u32; 2])> {
        self.sprites
            .as_ref()
            .map(|sprites| (sprites.atlas.as_slice(), sprites.atlas_size))
    }

    pub fn prune_corpses(&mut self) {
        let now = Instant::now();
        self.corpses.retain(|c| c.expires > now);
    }

    pub fn corpses(&self) -> impl Iterator<Item = &ClientCorpse> {
        let now = Instant::now();
        self.corpses.iter().filter(move |c| c.expires > now)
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

    pub fn toggle_nightvision(&mut self) {
        self.nightvision = !self.nightvision;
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
                .and_then(|key| self.titles.get(key).map(String::as_str))
                .unwrap_or(text)
        };
        find(find(text))
    }

    pub fn print(&mut self, message: &str, center: bool) {
        let message = self.title(message.trim());
        let text: String = message
            .chars()
            .filter(|&c| !c.is_control() || c == '\n')
            .take(512)
            .collect();
        if text.is_empty() {
            return;
        }
        let notice = Notice {
            text,
            expires: Instant::now() + Duration::from_secs(if center { 5 } else { 10 }),
        };
        if center {
            self.center = Some(notice);
        } else {
            self.feed.push_back(notice);
            if self.feed.len() > 5 {
                self.feed.pop_front();
            }
        }
    }

    pub fn timed_text(&mut self, message: TextMessage) {
        let expires = Instant::now()
            + Duration::from_secs_f32((message.fade_in + message.hold + message.fade_out).max(0.1));
        let notice = Notice {
            text: message.text.clone(),
            expires,
        };
        self.channels.insert(message.channel, (message, notice));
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
        let label = {
            let stem = map_path
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(map_path)
                .trim_end_matches(".bsp")
                .trim_end_matches(".BSP");
            format!("Map: {stem}")
        };
        if self.map_label == label && self.overview.is_some() {
            return;
        }
        self.map_label = label;
        self.overview = Overview::load(files, map_path);
        self.overview_gen = self.overview_gen.wrapping_add(1);
    }

    pub fn overview_atlas(&self) -> Option<(&[u8], [u32; 2], u64)> {
        self.overview
            .as_ref()
            .map(|ov| (ov.rgba.as_slice(), ov.size, self.overview_gen))
    }

    pub fn set_overview_blips(&mut self, blips: Vec<(f32, f32, u8, bool)>) {
        self.overview_blips = blips;
    }

    pub fn set_overview_focus(&mut self, focus: Option<(f32, f32, f32)>) {
        self.overview_focus = focus;
    }

    /// Convert any pending world-space damage hits into view-relative marks.
    pub fn resolve_damage(&mut self, view_origin: [f32; 3], view_yaw: f32) {
        let Some(origin) = self.pending_damage.take() else {
            return;
        };
        let dx = origin[0] - view_origin[0];
        let dy = origin[1] - view_origin[1];
        if dx * dx + dy * dy < 1.0 {
            return;
        }
        let world = dy.atan2(dx);
        let yaw = (world - view_yaw.to_radians()).rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI;
        self.damage.push(DamageMark {
            yaw,
            expires: Instant::now() + Duration::from_millis(800),
        });
        if self.damage.len() > 8 {
            self.damage.remove(0);
        }
    }

    pub fn team_of(&self, player_id: u8) -> Option<&str> {
        self.scores
            .get(&player_id)
            .map(|score| score.team.as_str())
            .filter(|team| !team.is_empty())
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
            || !self.status.playable
            || self.status.fov < 55.0
            || self.chat.is_some()
            || self.menu().is_some()
            || self.scoreboard
    }

    pub fn take_sounds(&mut self) -> Vec<(String, i32, f32)> {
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
            "InitHUD" => {
                self.hide = 0;
                self.feed.clear();
                self.death_notices.clear();
                self.center = None;
                self.channels.clear();
                self.icons.clear();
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
            "HideWeapon" => {
                if let Some(&flags) = data.first() {
                    self.hide = flags;
                }
            }
            "ResetHUD" => {
                self.hide = 0;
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
            "SendAudio" => self.send_audio(data, client),
            "AmmoPickup" => {
                if let [ammo, amount] = data {
                    self.print(&format!("Ammo +{amount} (type {ammo})"), false);
                    self.pending_sounds
                        .push_back(("items/9mmclip1.wav".into(), 100, 1.0));
                }
            }
            "WeapPickup" => {
                if let Some(&id) = data.first() {
                    self.print(&format!("Got weapon #{id}"), false);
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
                    let label = name.strip_prefix("item_").unwrap_or(&name);
                    self.print(&format!("Picked up {label}"), false);
                    let sound = match label {
                        "kevlar" | "assaultsuit" => "items/kevlar.wav",
                        "thighpack" | "defuser" => "items/kevlar.wav",
                        "longjump" => "items/cliprelease1.wav",
                        _ => "items/gunpickup2.wav",
                    };
                    self.pending_sounds.push_back((sound.into(), 100, 1.0));
                }
            }
            "BotProgress" => self.bot_progress_msg(data),
            "StatusText" => {
                // channel byte + template
                let template = data
                    .get(1..)
                    .unwrap_or(data)
                    .split(|&b| b == 0)
                    .next()
                    .map(String::from_utf8_lossy)
                    .unwrap_or_default();
                self.status_text = template.trim().to_owned();
                self.status_until = Some(Instant::now() + Duration::from_secs(2));
            }
            "StatusValue" => {
                if let [index, a, b] = data
                    && (*index as usize) < self.status_values.len()
                {
                    self.status_values[*index as usize] = i16::from_le_bytes([*a, *b]);
                    self.status_until = Some(Instant::now() + Duration::from_secs(2));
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
            "Shake" => self.screen_shake(data),
            "Flashlight" => {
                if let [on, battery] = data {
                    self.flashlight_on = *on != 0;
                    self.flashlight_battery = *battery;
                }
            }
            "BuyClose" => self.clear_menu(),
            "ReceiveW" => {
                // Weather mode for the map (0 clear, 1 rain, 2 snow).
                self.weather = data.first().copied().unwrap_or(0);
            }
            "AllowSpec" => {
                self.allow_spec = data.first().copied().unwrap_or(1) != 0;
            }
            "VGUIMenu" => {
                // Classic team / class VGUI. Clear leftover ShowMenu text.
                if data.first().copied().unwrap_or(0) == 0 {
                    self.clear_menu();
                }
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
            _ => {}
        }

        let Some((&first, rest)) = data.split_first() else {
            return;
        };
        let strings = || rest.split(|&byte| byte == 0).map(String::from_utf8_lossy);
        match name {
            "TextMsg" => {
                let mut fields = strings();
                if let Some(template) = fields.next() {
                    let template = self.title(&template);
                    let args: Vec<_> = fields.take(4).collect();
                    let mut message = String::new();
                    for (index, part) in template.split("%s").enumerate() {
                        let (argument, part) = match part.as_bytes().first() {
                            Some(digit @ b'1'..=b'4') if index > 0 => {
                                (usize::from(*digit - b'1'), &part[1..])
                            }
                            _ => (index.saturating_sub(1), part),
                        };
                        if index > 0
                            && let Some(value) = args.get(argument)
                        {
                            message.push_str(self.title(value.trim()));
                        }
                        message.push_str(part);
                    }
                    self.print(&message, first == 4);
                }
            }
            "SayText" => {
                let mut fields = strings();
                if let Some(format) = fields.next() {
                    if format.starts_with("#Cstrike_Chat_") {
                        let supplied = fields.next().unwrap_or_default();
                        let sender = if supplied.is_empty() {
                            player_name(client, first).unwrap_or("Player")
                        } else {
                            &supplied
                        };
                        let message = fields.next().unwrap_or_default();
                        let prefix = if format.contains("Dead") {
                            "*DEAD* "
                        } else if format.ends_with("Spec") {
                            "*SPEC* "
                        } else {
                            ""
                        };
                        self.print(&format!("{prefix}{sender}: {message}"), false);
                    } else {
                        self.print(&format, false);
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

    /// Keep ammo type / display name in sync with the live weapon table.
    pub fn set_weapon_meta(&mut self, id: u8, name: &str, ammo_type: Option<u8>) {
        if id == self.weapon_id || self.weapon_id == 0 {
            self.weapon_id = id;
            if let Some(ammo_type) = ammo_type {
                self.ammo_type = Some(ammo_type);
            }
            let bare = name.strip_prefix("weapon_").unwrap_or(name);
            self.weapon_key = bare.to_ascii_lowercase();
            let labeled = bare.to_ascii_uppercase();
            let title = self
                .titles
                .get(&labeled)
                .cloned()
                .or_else(|| self.titles.get(bare).cloned())
                .unwrap_or(labeled);
            self.weapon_name = self.title(&title).to_owned();
        }
    }

    fn motd_chunk(&mut self, data: &[u8]) {
        let Some((&done, rest)) = data.split_first() else {
            return;
        };
        let chunk = String::from_utf8_lossy(rest.split(|&b| b == 0).next().unwrap_or_default());
        self.motd_chunks.push_str(&chunk);
        if done != 0 {
            let body = std::mem::take(&mut self.motd_chunks);
            let title = if self.server_name.is_empty() {
                "Message of the Day".into()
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

    fn send_audio(&mut self, data: &[u8], client: &Client) {
        // sender byte, sentence string, pitch short
        if data.len() < 2 {
            return;
        }
        let sender = data[0];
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
        if sender != 0 {
            let name = player_name(client, sender).unwrap_or("Player");
            let key = sentence.trim_start_matches("%!").trim_start_matches('!');
            let label = self
                .titles
                .get(key)
                .or_else(|| self.titles.get(&format!("#{key}")))
                .map(String::as_str)
                .unwrap_or_else(|| key.trim_start_matches("MRAD_"));
            self.print(&format!("(RADIO) {name}: {label}"), false);
        }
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
            expires: now + Duration::from_secs(180),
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
        if self.bomb_planted {
            self.icons.entry("c4".into()).or_insert([255, 80, 40]);
        }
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
        if data[1] == 0 {
            return;
        }
        let origin = if data.len() >= 18 {
            let read = |at: usize| {
                f32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
            };
            [read(6), read(10), read(14)]
        } else if data.len() >= 12 {
            let read = |at: usize| i16::from_le_bytes([data[at], data[at + 1]]) as f32;
            [read(6), read(8), read(10)]
        } else {
            return;
        };
        self.pending_damage = Some(origin);
        self.damage_pulse_until = Some(Instant::now() + Duration::from_millis(120));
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
        let chunk = String::from_utf8_lossy(&data[4..])
            .trim_end_matches('\0')
            .to_owned();
        if more {
            self.menu_chunks.push_str(&chunk);
            return;
        }
        let raw = if self.menu_chunks.is_empty() {
            chunk
        } else {
            let mut body = std::mem::take(&mut self.menu_chunks);
            body.push_str(&chunk);
            body
        };
        if slots == 0 && raw.is_empty() {
            self.clear_menu();
            return;
        }
        let body = strip_menu_colors(self.title(&raw));
        let expires = (hold >= 0).then(|| Instant::now() + Duration::from_secs(hold as u64));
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
        let weapon = String::from_utf8_lossy(
            data[3..]
                .split(|&byte| byte == 0)
                .next()
                .unwrap_or_default(),
        )
        .into_owned();
        if victim > 0 {
            let score = self.scores.entry(victim).or_default();
            score.attrib |= SCORE_DEAD;
            score.attrib &= !SCORE_BOMB;
        }
        if killer > 0 && killer != victim {
            let score = self.scores.entry(killer).or_default();
            score.attrib &= !SCORE_DEAD;
        }
        let killer_name = player_name(client, killer).unwrap_or("World").to_owned();
        let victim_name = player_name(client, victim).unwrap_or("Player").to_owned();
        // CS maps the DeathMsg weapon string to `d_*` sprites.
        let sprite = death_weapon_sprite(&weapon);
        let teamkill = killer > 0
            && victim > 0
            && killer != victim
            && self.team_of(killer) == self.team_of(victim)
            && self.team_of(killer).is_some();
        self.death_notices.push_back(DeathNotice {
            killer: if killer == 0 || killer == victim {
                String::new()
            } else {
                killer_name
            },
            victim: victim_name,
            weapon: sprite,
            headshot,
            teamkill,
            killer_color: team_hud_color(self.team_of(killer)),
            victim_color: team_hud_color(self.team_of(victim)),
            expires: Instant::now() + Duration::from_secs(6),
        });
        // Stock MAX_DEATHNOTICES = 4.
        while self.death_notices.len() > 4 {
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

    pub fn draw(&self, size: [f32; 2], client: &Client, rects: &mut Vec<HudRect>) {
        let now = Instant::now();
        // Continuous YRES factor (GoldSrc: y * ScreenHeight/480); do not round the factor.
        let scale = (size[1] / 480.0).max(1.0);
        let margin = 12.0 * scale;
        let line = 12.0 * scale;
        let columns = ((size[0] - 2.0 * margin) / (6.0 * scale)).max(1.0) as usize;

        if self.hide & HIDE_ALL == 0 {
            self.draw_game_hud(size, scale, rects);
            self.draw_death_notices(size, scale, rects);
        }
        self.draw_scope(size, rects);
        self.draw_status_id(size, scale, client, rects);
        if self.nightvision && self.status.playable {
            rects.push(HudRect {
                min: [0.0, 0.0],
                max: size,
                color: [0.15, 0.85, 0.2, 0.22],
                uv: None,
                overview: false,
            });
            self.draw_nvg_battery(size, scale, rects);
        }
        if let Some((rgb, density)) = self.world_fog() {
            let alpha = (0.08 + density * 0.35).clamp(0.05, 0.45);
            rects.push(HudRect {
                min: [0.0, 0.0],
                max: size,
                color: [rgb[0], rgb[1], rgb[2], alpha],
                uv: None,
                overview: false,
            });
        }
        self.draw_fade(size, rects);
        self.draw_damage(size, rects);
        self.draw_bar(size, scale, rects);
        if self.status.playable && self.hide & HIDE_ALL == 0 {
            self.draw_radar(size, scale, rects);
        }
        self.draw_net_graph(size, scale, rects);
        if let Some(menu) = self.menu() {
            self.draw_menu(size, scale, menu, rects);
        }

        let mut label = |value: &str, x: Option<f32>, y: f32, color| {
            for (row, value) in value.lines().enumerate() {
                let value: String = value.chars().take(columns).collect();
                let x = x.unwrap_or((size[0] - value.chars().count() as f32 * 6.0 * scale) * 0.5);
                text(rects, &value, [x, y + row as f32 * line], scale, color);
            }
        };

        for (row, value) in self
            .feed
            .iter()
            .filter(|msg| msg.expires > now)
            .flat_map(|msg| msg.text.lines())
            .rev()
            .take(6)
            .enumerate()
        {
            label(
                value,
                Some(margin),
                size[1] * 0.72 - row as f32 * line,
                HUD_COLOR,
            );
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
            let prompt = if self.chat_team { "Say (TEAM)" } else { "Say" };
            label(
                &format!("{prompt}: {tail}_"),
                Some(margin),
                size[1] * 0.81,
                [1.0; 4],
            );
        }
        if let Some(msg) = self.center.as_ref().filter(|msg| msg.expires > now) {
            label(&msg.text, None, size[1] * 0.34, HUD_COLOR);
        }
        // Keep server/channel captions clear of the radar disc.
        let radar_clear_y = if self.radar_enabled && self.status.playable {
            let hud_scale = (size[1] / 480.0).max(1.0);
            4.0 * hud_scale + 128.0 * hud_scale + 6.0 * scale
        } else {
            0.0
        };
        for (message, notice) in self.channels.values().filter(|(_, msg)| msg.expires > now) {
            let [x, y] = message.position;
            let x = (x >= 0.0).then_some(x * size[0]);
            let y = if y < 0.0 { 0.5 } else { y };
            let mut py = y * size[1];
            if x.is_some_and(|px| px < size[0] * 0.35) && py < radar_clear_y {
                py = radar_clear_y;
            }
            let [r, g, b, _] = message.color.map(|n| f32::from(n) / 255.0);
            label(&notice.text, x, py, [r, g, b, 1.0]);
        }
        drop(label);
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
                    "You are dead",
                    [size[0] * 0.5 - 48.0 * scale, size[1] - bar * 0.35],
                    scale * 1.1,
                    [1.0, 0.35, 0.3, 1.0],
                );
                text(
                    rects,
                    "FIRE to respawn when ready",
                    [size[0] * 0.5 - 90.0 * scale, size[1] - bar * 0.18],
                    scale,
                    [0.85, 0.85, 0.85, 0.9],
                );
            }
        }
        if self.scoreboard {
            self.draw_scores(size, client, rects);
        }
    }

    fn draw_game_hud(&self, size: [f32; 2], scale: f32, rects: &mut Vec<HudRect>) {
        // CS 1.6 layout (640×480 design space via YRES = height/480):
        //   bottom row: HP (left) · AP (ScreenWidth/5) · timer (center) · ammo (right)
        //   money row:  $ + digits at bottom-right, one font-height above ammo
        //   top-left:   radar; top-right: flashlight
        let hud_scale = (size[1] / 480.0).max(1.0);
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
            let mut hp_color = health_color(self.status.health);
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
                text(rects, "HP", [8.0 * scale, bottom], scale, HUD_COLOR);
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
                if let Some(icon) = sprites.blit(full, [x, bottom], hud_scale, HUD_COLOR) {
                    rects.push(icon);
                }
                let missing = (100.0 - f32::from(self.armor.max(0)).min(100.0)) / 100.0;
                if missing > 0.0
                    && let Some(drain) =
                        sprites.blit_top_drain(empty, [x, bottom], hud_scale, missing, HUD_COLOR)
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
                    HUD_COLOR,
                    3,
                    true,
                );
                rects.extend(digits);
            } else {
                let ap_label = if self.armor_type != 0 { "HELM" } else { "AP" };
                text(rects, ap_label, [size[0] / 5.0, bottom], scale, HUD_COLOR);
                rects.extend(number(
                    self.armor.max(0) as u32,
                    size[0] / 5.0 + font_h * 3.2,
                    bottom,
                    font_h,
                    HUD_COLOR,
                ));
            }
        }

        // ── Round timer + scenario (bottom center) ───────────────────────
        let mut timer_right = size[0] * 0.5;
        if self.hide & HIDE_TIMER == 0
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
                HUD_COLOR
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
                rects.push(HudRect::solid(
                    [cx, bottom + font_h * 0.25],
                    [cx + dot, bottom + font_h * 0.25 + dot],
                    [color[0], color[1], color[2], 100.0 / 255.0],
                ));
                rects.push(HudRect::solid(
                    [cx, bottom + font_h - font_h * 0.25 - dot],
                    [cx + dot, bottom + font_h - font_h * 0.25],
                    [color[0], color[1], color[2], 100.0 / 255.0],
                ));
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
                    if let Some(icon) = sprites.blit(name, [x, y], hud_scale, HUD_COLOR) {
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
                HUD_COLOR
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
            let empty = self.clip == 0;
            let low = self.clip > 0 && self.clip <= 5;
            let flash = Instant::now().elapsed().as_millis() / 250 % 2 == 0;
            let clip_color = if empty && flash {
                [1.0, 0.2, 0.15, 1.0]
            } else if low {
                [1.0, 0.75, 0.25, 1.0]
            } else {
                HUD_COLOR
            };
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
                        clip_color,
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
                        HUD_COLOR,
                    ));
                    x += bar_w + digit_w * 0.5;
                    let (res_rects, after) = sprites.number_field(
                        u32::from(reserve),
                        x,
                        bottom,
                        hud_scale,
                        HUD_COLOR,
                        3,
                        true,
                    );
                    rects.extend(res_rects);
                    let icon_x = after;
                    let icon_y = bottom - (icon_h / 8.0).round();
                    if let Some(icon) =
                        sprites.blit(&ammo_key, [icon_x, icon_y], hud_scale, HUD_COLOR)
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
                        HUD_COLOR,
                        3,
                        true,
                    );
                    rects.extend(res_rects);
                    let icon_y = bottom - (icon_h / 8.0).round();
                    if let Some(icon) =
                        sprites.blit(&ammo_key, [after, icon_y], hud_scale, HUD_COLOR)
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
                    clip_color,
                );
            }
        }

        // ── Flashlight (top-right) ───────────────────────────────────────
        if let Some(sprites) = &self.sprites {
            if let Some([fw, fh]) = sprites.size_of("flash_empty") {
                let x = size[0] - fw * hud_scale - fw * hud_scale * 0.5;
                let y = fh * hud_scale * 0.5;
                let bat = (self.flashlight_battery as f32 / 100.0).clamp(0.0, 1.0);
                if let Some(empty) = sprites.blit("flash_empty", [x, y], hud_scale, HUD_COLOR) {
                    rects.push(empty);
                }
                if bat > 0.0
                    && let Some(full) =
                        sprites.blit_fill("flash_full", [x, y], hud_scale, bat, HUD_COLOR)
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

    fn draw_status_id(
        &self,
        size: [f32; 2],
        scale: f32,
        client: &Client,
        rects: &mut Vec<HudRect>,
    ) {
        if self
            .status_until
            .is_none_or(|until| until <= Instant::now())
            || self.status_text.trim().is_empty()
            || self.status_text.trim() == " "
        {
            return;
        }
        let target_type = self.status_values.get(1).copied().unwrap_or(0);
        let color = match target_type {
            1 => [0.35, 1.0, 0.45, 1.0], // teammate
            2 => [1.0, 0.35, 0.3, 1.0],  // enemy
            3 => [1.0, 0.85, 0.35, 1.0], // hostage
            _ => [0.9, 0.9, 0.9, 1.0],
        };
        let value = |index: u32| self.status_values.get(index as usize).copied().unwrap_or(0);
        let mut out = String::new();
        let bytes = self.status_text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            // Drop GoldSrc channel prefixes "1 " / "2 " at line starts.
            if (i == 0 || bytes[i - 1] == b'\n')
                && bytes[i].is_ascii_digit()
                && bytes.get(i + 1) == Some(&b' ')
            {
                i += 2;
                continue;
            }
            if bytes[i] == b'%' {
                let kind = bytes.get(i + 1).copied();
                let digit = bytes
                    .get(i + 2)
                    .copied()
                    .filter(u8::is_ascii_digit)
                    .map(|d| d - b'0');
                match (kind, digit) {
                    (Some(b'p'), Some(d)) => {
                        out.push_str(
                            player_name(client, value(u32::from(d)) as u8).unwrap_or("Player"),
                        );
                        i += 3;
                    }
                    (Some(b'i'), Some(d)) => {
                        out.push_str(&value(u32::from(d)).to_string());
                        i += 3;
                    }
                    (Some(b'c'), Some(_)) => {
                        // Color/type is applied to the whole block; omit the token.
                        i += 3;
                        if bytes.get(i) == Some(&b':') {
                            i += 1;
                        }
                        if bytes.get(i) == Some(&b' ') {
                            i += 1;
                        }
                    }
                    (Some(b'h'), _) => {
                        out.push('+');
                        i += 2;
                    }
                    (Some(b'%'), _) => {
                        out.push('%');
                        i += 2;
                    }
                    _ => {
                        out.push('%');
                        i += 1;
                    }
                }
            } else {
                out.push(bytes[i] as char);
                i += 1;
            }
        }
        let cleaned = out
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if cleaned.is_empty() {
            return;
        }
        let y = size[1] * 0.55;
        for (row, line) in cleaned.lines().enumerate() {
            let width = line.chars().count() as f32 * 6.0 * scale;
            text(
                rects,
                line,
                [(size[0] - width) * 0.5, y + row as f32 * 12.0 * scale],
                scale,
                color,
            );
        }
    }

    fn draw_bar(&self, size: [f32; 2], scale: f32, rects: &mut Vec<HudRect>) {
        // Stock CHudProgressBar: ScreenWidth/4, ScreenHeight*2/3, w=ScreenWidth/2.
        let width = size[0] * 0.5;
        let height = (10.0 * scale).round().max(8.0);
        let x = size[0] * 0.25;
        let y = size[1] * 2.0 / 3.0;
        let inset = (2.0 * scale).max(2.0);
        if let Some((deadline, total)) = self.bar {
            let left = deadline.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                let fraction =
                    (1.0 - left.as_secs_f32() / total.as_secs_f32().max(0.001)).clamp(0.0, 1.0);
                rects.push(HudRect::solid(
                    [x, y],
                    [x + width, y + height],
                    [0.05, 0.05, 0.05, 0.75],
                ));
                rects.push(HudRect::solid(
                    [x + inset, y + inset],
                    [
                        x + inset + fraction * (width - inset * 2.0),
                        y + height - inset,
                    ],
                    [1.0, 0.55, 0.0, 1.0],
                ));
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
                    HUD_COLOR,
                );
                hy + 16.0 * scale
            };
            rects.push(HudRect::solid(
                [x, bar_y],
                [x + width, bar_y + height],
                [0.05, 0.05, 0.05, 0.75],
            ));
            rects.push(HudRect::solid(
                [x + inset, bar_y + inset],
                [
                    x + inset + fraction * (width - inset * 2.0),
                    bar_y + height - inset,
                ],
                [1.0, 0.55, 0.0, 1.0],
            ));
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

    fn draw_damage(&self, size: [f32; 2], rects: &mut Vec<HudRect>) {
        let now = Instant::now();
        if self.damage_pulse_until.is_some_and(|until| until > now) {
            let remain = self
                .damage_pulse_until
                .map(|until| (until - now).as_secs_f32() / 0.12)
                .unwrap_or(0.0)
                .clamp(0.0, 1.0);
            rects.push(HudRect {
                min: [0.0, 0.0],
                max: size,
                color: [0.85, 0.05, 0.02, 0.28 * remain],
                uv: None,
                overview: false,
            });
        }
        let [cx, cy] = [size[0] * 0.5, size[1] * 0.5];
        let radius = size[1] * 0.28;
        let scale = (size[1] / 480.0).max(1.0);
        // `dmg_*` sprites in hud.txt are status icons (bio/cold/…), not
        // directional pain wedges — using them here drew a huge random glyph.
        for mark in self.damage.iter().filter(|mark| mark.expires > now) {
            let alpha = ((mark.expires - now).as_secs_f32() / 0.8).clamp(0.0, 1.0);
            // Screen Y is down; yaw 0 is forward (+screen up).
            let x = cx + mark.yaw.sin() * radius;
            let y = cy - mark.yaw.cos() * radius;
            let color = [1.0, 0.15, 0.1, 0.7 * alpha];
            let (sx, sy) = (mark.yaw.sin(), -mark.yaw.cos());
            let (px, py) = (-sy, sx);
            let tip = [x + sx * 14.0 * scale, y + sy * 14.0 * scale];
            let base = [x - sx * 6.0 * scale, y - sy * 6.0 * scale];
            let half = 7.0 * scale;
            let thick = (2.5 * scale).max(2.0);
            rects.push(HudRect {
                min: [
                    tip[0].min(base[0]) - thick * 0.5,
                    tip[1].min(base[1]) - thick * 0.5,
                ],
                max: [
                    tip[0].max(base[0]) + thick * 0.5,
                    tip[1].max(base[1]) + thick * 0.5,
                ],
                color,
                uv: None,
                overview: false,
            });
            let left = [base[0] + px * half, base[1] + py * half];
            let right = [base[0] - px * half, base[1] - py * half];
            rects.push(HudRect {
                min: [
                    left[0].min(right[0]) - thick * 0.35,
                    left[1].min(right[1]) - thick * 0.35,
                ],
                max: [
                    left[0].max(right[0]) + thick * 0.35,
                    left[1].max(right[1]) + thick * 0.35,
                ],
                color: [color[0], color[1], color[2], color[3] * 0.85],
                uv: None,
                overview: false,
            });
        }
    }

    fn draw_nvg_battery(&self, size: [f32; 2], scale: f32, rects: &mut Vec<HudRect>) {
        let hud_scale = (size[1] / 480.0).max(1.0);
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

    fn draw_death_notices(&self, size: [f32; 2], _scale: f32, rects: &mut Vec<HudRect>) {
        let now = Instant::now();
        let hud_scale = (size[1] / 480.0).max(1.0);
        // YRES(DEATHNOTICE_TOP=32); console string ~6px per char at 640.
        let char_w = 6.0 * hud_scale;
        let row_h = 20.0 * hud_scale;
        // Keep kill feed below the spectator top bar when observing.
        let top = if !self.status.playable && self.status.spectator_mode != 0 {
            66.0 * hud_scale + 4.0
        } else {
            32.0 * hud_scale + 2.0
        };
        let y = top;
        let weapon_color = |teamkill| {
            if teamkill {
                [10.0 / 255.0, 240.0 / 255.0, 10.0 / 255.0, 1.0]
            } else {
                [1.0, 80.0 / 255.0, 0.0, 1.0]
            }
        };
        for (i, notice) in self
            .death_notices
            .iter()
            .filter(|n| n.expires > now)
            .take(4)
            .enumerate()
        {
            let y = y + row_h * i as f32;
            let mut x = size[0];
            let victim_w = notice.victim.chars().count() as f32 * char_w;
            let killer_w = if notice.killer.is_empty() {
                0.0
            } else {
                notice.killer.chars().count() as f32 * char_w
            };
            let (wpn_w, hs_w) = if let Some(sprites) = &self.sprites {
                let name = if sprites.contains(&notice.weapon) {
                    notice.weapon.as_str()
                } else {
                    "d_skull"
                };
                let ww = sprites
                    .size_of(name)
                    .map(|[w, _]| w * hud_scale)
                    .unwrap_or(0.0);
                let hw = if notice.headshot {
                    sprites
                        .size_of("d_headshot")
                        .map(|[w, _]| w * hud_scale)
                        .unwrap_or(0.0)
                } else {
                    0.0
                };
                (ww, hw)
            } else {
                (0.0, 0.0)
            };
            // Right-align: … killer · weapon · [hs] · victim
            x -= victim_w;
            if hs_w > 0.0 {
                x -= hs_w;
            }
            x -= wpn_w;
            if killer_w > 0.0 {
                x -= 5.0 * hud_scale + killer_w;
            }
            if !notice.killer.is_empty() {
                text(
                    rects,
                    &notice.killer,
                    [x, y],
                    hud_scale,
                    notice.killer_color,
                );
                x += killer_w + 5.0 * hud_scale;
            }
            if let Some(sprites) = &self.sprites {
                let name = if sprites.contains(&notice.weapon) {
                    notice.weapon.as_str()
                } else {
                    "d_skull"
                };
                if let Some([_, sh]) = sprites.size_of(name) {
                    let oy = y + ((row_h - sh * hud_scale) * 0.5).max(0.0);
                    if let Some(wpn) =
                        sprites.blit(name, [x, oy], hud_scale, weapon_color(notice.teamkill))
                    {
                        rects.push(wpn);
                    }
                    x += wpn_w;
                }
                if notice.headshot
                    && let Some([_, sh]) = sprites.size_of("d_headshot")
                {
                    let oy = y + ((row_h - sh * hud_scale) * 0.5).max(0.0);
                    if let Some(hs) = sprites.blit(
                        "d_headshot",
                        [x, oy],
                        hud_scale,
                        weapon_color(notice.teamkill),
                    ) {
                        rects.push(hs);
                    }
                    x += hs_w;
                }
            }
            text(
                rects,
                &notice.victim,
                [x, y],
                hud_scale,
                notice.victim_color,
            );
        }
    }

    fn draw_radar(&self, size: [f32; 2], scale: f32, rects: &mut Vec<HudRect>) {
        if !self.radar_enabled {
            return;
        }
        if self.radar.is_empty() && !self.status.playable {
            return;
        }
        let hud_scale = (size[1] / 480.0).max(1.0);
        // Stock CS draws radar at (0,0); opaque when cl_radartype≠0.
        let (cx, cy, radius) = if let Some(sprites) = &self.sprites {
            // cl_radartype 0 = transparent, 1 = solid/opaque.
            let solid = self.radar_solid;
            let sheet = if solid && sprites.contains("radaropaque") {
                "radaropaque"
            } else {
                "radar"
            };
            // Additive green tint matches SPR_Set(…, 25,75,25) + DrawAdditive.
            let tint = if sheet == "radaropaque" {
                [0.78, 0.78, 0.78, 1.0]
            } else {
                [0.1, 0.29, 0.1, 1.0]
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
        // Player marker at centre.
        rects.push(HudRect::solid(
            [cx - 2.0 * scale, cy - 2.0 * scale],
            [cx + 2.0 * scale, cy + 2.0 * scale],
            [1.0, 0.85, 0.2, 0.95],
        ));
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
        let white = [1.0, 1.0, 1.0, 0.92];
        let mut y = y0 + bar_h + 3.0 * scale;
        let fps = if self.net_fps > 0.0 {
            self.net_fps
        } else {
            0.0
        };
        text(
            rects,
            &format!(
                "{fps:.0} fps  {} ms  {:.0}/s",
                self.net_latency_ms, self.net_updaterate
            ),
            [x0 + 4.0 * scale, y],
            scale,
            white,
        );
        y += line;
        text(
            rects,
            &format!("in : {:4}  {:.2} k/s", self.net_in_bytes, self.net_in_kbs),
            [x0 + 4.0 * scale, y],
            scale,
            white,
        );
        y += line;
        text(
            rects,
            &format!("out: {:4}  {:.2} k/s", self.net_out_bytes, self.net_out_kbs),
            [x0 + 4.0 * scale, y],
            scale,
            white,
        );
        y += line;
        if mode == 3 {
            text(
                rects,
                &format!(
                    "loss: {:4.1}    choke: {:4.1}",
                    self.net_loss, self.net_choke
                ),
                [x0 + 4.0 * scale, y],
                scale,
                white,
            );
        } else {
            // Mode 1/2: cmdrate-ish line (our ~60 Hz send).
            text(
                rects,
                "cmd:  60/s",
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
        });
    }

    /// CS Steam SpectatorGUI: letterbox bars + scores/timer/map + target strip.
    fn draw_spectator_gui(
        &self,
        size: [f32; 2],
        scale: f32,
        _client: &Client,
        rects: &mut Vec<HudRect>,
    ) {
        let hud_scale = (size[1] / 480.0).max(1.0);
        // Spectator.res TopBar/BottomBar tall = 66 @ 480.
        let bar = (66.0 * hud_scale).round().max(48.0);
        let orange = [1.0, 176.0 / 255.0, 0.0, 1.0];
        let bar_alpha = [0.0, 0.0, 0.0, 153.0 / 255.0];
        let char_w = 6.0 * hud_scale;

        // ── Letterbox ────────────────────────────────────────────────────
        rects.push(HudRect::solid([0.0, 0.0], [size[0], bar], bar_alpha));
        rects.push(HudRect::solid(
            [0.0, size[1] - bar],
            [size[0], size[1]],
            bar_alpha,
        ));

        // ── Top bar: team scores (right of center) + map/timer (far right)
        let (t_wins, ct_wins) = self.team_score;
        let top_y1 = (12.0 * hud_scale).round();
        let top_y2 = (24.0 * hud_scale).round();
        let ct_label = self
            .titles
            .get("Cstrike_Spec_CT_Score")
            .map(String::as_str)
            .unwrap_or("Counter-Terrorists :");
        let t_label = self
            .titles
            .get("Cstrike_Spec_Ter_Score")
            .map(String::as_str)
            .unwrap_or("Terrorists :");
        // Spectator.res: labels r233 (east), values r80 (west), divider r64,
        // extrainfo r56, timerimage 12×12 @ r56/y26, timerlabel r42.
        let xres = |x: f32| (x * size[0] / 640.0).round();
        let label_right = size[0] - xres(233.0) + xres(150.0); // east edge of label box
        let value_x = size[0] - xres(80.0);
        let div_x = size[0] - xres(64.0);
        let info_x = size[0] - xres(56.0);
        let timer_label_x = size[0] - xres(42.0);
        let ct_val = format!("{ct_wins}");
        let t_val = format!("{t_wins}");
        let ct_lab_w = ct_label.chars().count() as f32 * char_w;
        let t_lab_w = t_label.chars().count() as f32 * char_w;
        text(
            rects,
            ct_label,
            [label_right - ct_lab_w, top_y1],
            hud_scale,
            orange,
        );
        text(rects, &ct_val, [value_x, top_y1], hud_scale, orange);
        text(
            rects,
            t_label,
            [label_right - t_lab_w, top_y2],
            hud_scale,
            orange,
        );
        text(rects, &t_val, [value_x, top_y2], hud_scale, orange);
        // BorderBright ≈ 188 112 0 128
        rects.push(HudRect::solid(
            [div_x, top_y1],
            [div_x + 1.0, top_y1 + 30.0 * hud_scale],
            [188.0 / 255.0, 112.0 / 255.0, 0.0, 128.0 / 255.0],
        ));
        let map = if self.map_label.is_empty() {
            "Map: —"
        } else {
            self.map_label.as_str()
        };
        text(rects, map, [info_x, top_y1], hud_scale, orange);
        let timer = if self.bomb_planted {
            "BOMB".to_owned()
        } else if let Some(deadline) = self.round_deadline {
            let secs = deadline.saturating_duration_since(Instant::now()).as_secs();
            format!("{}:{:02}", secs / 60, secs % 60)
        } else {
            String::new()
        };
        if !timer.is_empty() {
            let timer_img_y = (26.0 * hud_scale).round();
            if let Some(sprites) = &self.sprites {
                // Force ~12×12 screen px (Spectator.res timerimage).
                let native = sprites.size_of("stopwatch").map(|[w, _]| w).unwrap_or(24.0);
                let img_scale = (12.0 * hud_scale) / native.max(1.0);
                if let Some(watch) =
                    sprites.blit("stopwatch", [info_x, timer_img_y], img_scale, orange)
                {
                    rects.push(watch);
                }
            }
            text(rects, &timer, [timer_label_x, top_y2], hud_scale, orange);
        }

        // ── Bottom bar: Options | ◄ name (hp) ► | camera mode ───────────
        let btn_y = size[1] - bar + (30.0 * hud_scale).round();
        let btn_h = (22.0 * hud_scale).round();
        let frame = |rects: &mut Vec<HudRect>, x: f32, w: f32| {
            // Hollow orange button outline (DrawRectangle look).
            let thick = (1.0 * hud_scale).max(1.0);
            let y = btn_y;
            let color = [orange[0], orange[1], orange[2], 0.85];
            rects.push(HudRect::solid([x, y], [x + w, y + thick], color));
            rects.push(HudRect::solid(
                [x, y + btn_h - thick],
                [x + w, y + btn_h],
                color,
            ));
            rects.push(HudRect::solid([x, y], [x + thick, y + btn_h], color));
            rects.push(HudRect::solid(
                [x + w - thick, y],
                [x + w, y + btn_h],
                color,
            ));
        };

        // Options (left) — DUCK / spec_menu
        let opt_x = 5.0 * hud_scale;
        let opt_w = 135.0 * hud_scale;
        frame(rects, opt_x, opt_w);
        text(
            rects,
            "Options",
            [opt_x + 10.0 * hud_scale, btn_y + 4.0 * hud_scale],
            hud_scale,
            orange,
        );

        // BottomSpectator.res: playerprev c-175, playercombo c-150×300, playernext c155.
        let name = if self.status.spectator_target.is_empty() {
            "No target".to_owned()
        } else if self.spec_health > 0 {
            format!("{} ({})", self.status.spectator_target, self.spec_health)
        } else {
            self.status.spectator_target.clone()
        };
        let name_color = team_hud_color(self.team_of(self.status.spectator_target_id));
        let mid_w = xres(300.0);
        let mid_x = size[0] * 0.5 - xres(150.0);
        let arrow_w = xres(20.0);
        let prev_x = size[0] * 0.5 - xres(175.0);
        let next_x = size[0] * 0.5 + xres(155.0);
        frame(rects, prev_x, arrow_w);
        text(
            rects,
            "<",
            [prev_x + 6.0 * hud_scale, btn_y + 4.0 * hud_scale],
            hud_scale,
            orange,
        );
        frame(rects, mid_x, mid_w);
        let name_x = mid_x + (mid_w - name.chars().count() as f32 * char_w) * 0.5;
        text(
            rects,
            &name,
            [name_x, btn_y + 4.0 * hud_scale],
            hud_scale,
            name_color,
        );
        frame(rects, next_x, arrow_w);
        text(
            rects,
            ">",
            [next_x + 6.0 * hud_scale, btn_y + 4.0 * hud_scale],
            hud_scale,
            orange,
        );

        // viewcombo: r140, 135×22
        let mode = spectator_mode_name(self.status.spectator_mode);
        let view_w = xres(135.0);
        let view_x = size[0] - xres(140.0);
        frame(rects, view_x, view_w);
        text(
            rects,
            mode,
            [view_x + 8.0 * hud_scale, btn_y + 4.0 * hud_scale],
            hud_scale,
            orange,
        );

        // Full-screen overview for MAP_FREE / MAP_CHASE; inset PiP otherwise.
        let map_mode = matches!(self.status.spectator_mode, 5 | 6);
        if map_mode {
            self.draw_overview_panel(size, hud_scale, true, rects);
        } else if self.spec_pip {
            self.draw_overview_panel(size, hud_scale, false, rects);
        }

        if self.spec_menu_open {
            self.draw_spectator_options(size, hud_scale, rects);
        }

        let _ = scale;
    }

    /// Draw overview BMP either full (between letterbox bars) or as inset PiP.
    fn draw_overview_panel(
        &self,
        size: [f32; 2],
        hud_scale: f32,
        fullscreen: bool,
        rects: &mut Vec<HudRect>,
    ) {
        let Some(ov) = &self.overview else {
            return;
        };
        let bar = (66.0 * hud_scale).round();
        let (x, y, w, h) = if fullscreen {
            let y = bar;
            let h = (size[1] - bar * 2.0).max(64.0);
            let aspect = ov.size[0] as f32 / (ov.size[1] as f32).max(1.0);
            let mut w = size[0];
            let mut hh = w / aspect;
            if hh > h {
                hh = h;
                w = hh * aspect;
            }
            ((size[0] - w) * 0.5, y + (h - hh) * 0.5, w, hh)
        } else {
            // XRES inset from overview txt (default 4,4,240,180), under top bar.
            let [ix, iy, iw, ih] = ov.inset;
            (
                ix * hud_scale,
                bar + iy * hud_scale,
                iw * hud_scale,
                ih * hud_scale,
            )
        };
        // Dark backing
        rects.push(HudRect::solid(
            [x - 2.0, y - 2.0],
            [x + w + 2.0, y + h + 2.0],
            [0.0, 0.0, 0.0, 0.85],
        ));
        rects.push(HudRect::overview_image(
            [x, y],
            [x + w, y + h],
            [0.0, 0.0, 1.0, 1.0],
            [1.0, 1.0, 1.0, 1.0],
        ));
        // Player / objective blips
        let dot = (3.0 * hud_scale).max(2.0);
        for &(wx, wy, kind, is_target) in &self.overview_blips {
            let [u, v] = ov.world_to_uv(wx, wy);
            if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                continue;
            }
            let px = x + u * w;
            let py = y + v * h;
            let (color, s) = match kind {
                2 => ([1.0, 0.2, 0.15, 1.0], dot * 1.4),  // bomb
                3 => ([1.0, 0.85, 0.35, 1.0], dot * 1.2), // hostage
                _ if is_target => ([1.0, 1.0, 0.2, 1.0], dot * 1.6),
                1 => ([0.35, 0.65, 1.0, 1.0], dot),
                _ => ([1.0, 0.55, 0.15, 1.0], dot),
            };
            rects.push(HudRect::solid([px - s, py - s], [px + s, py + s], color));
        }
        // Facing markers for the watched player (CS overview cone).
        if let Some((fx, fy, yaw)) = self.overview_focus {
            let [u, v] = ov.world_to_uv(fx, fy);
            if (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) {
                let px = x + u * w;
                let py = y + v * h;
                // Overview v flips world Y; yaw 0 = +X in GoldSrc.
                let mut rad = yaw.to_radians();
                if ov.rotated {
                    rad -= std::f32::consts::FRAC_PI_2;
                }
                let len = (16.0 * hud_scale).max(10.0);
                let cone = [1.0, 1.0, 0.35, 0.9];
                for i in 1..=5 {
                    let t = i as f32 / 5.0;
                    let sx = px + rad.cos() * len * t;
                    let sy = py - rad.sin() * len * t;
                    let s = if i == 5 { dot * 1.1 } else { dot * 0.55 };
                    rects.push(HudRect::solid([sx - s, sy - s], [sx + s, sy + s], cone));
                }
            }
        }
    }

    /// Spectate Options panel (right column of CHudSpectatorGui).
    fn draw_spectator_options(&self, size: [f32; 2], hud_scale: f32, rects: &mut Vec<HudRect>) {
        let orange = [1.0, 176.0 / 255.0, 0.0, 1.0];
        let entries: [(&str, i32); 6] = [
            ("Chase Map Overview", 6),
            ("Free Map Overview", 5),
            ("First Person", 4),
            ("Free Look", 3),
            ("Free Chase Camera", 2),
            ("Locked Chase Camera", 1),
        ];
        let bar = (66.0 * hud_scale).round();
        let btn_h = (size[1] / 10.0).round().max(28.0);
        let btn_w = (size[0] / 16.0 * 4.0).round();
        let x = size[0] - btn_w - (size[0] / 16.0 * 0.5);
        // Stack upward from above the bottom bar (YPOS 7.5 → 2.5 in 10-row grid).
        let mut y = size[1] - bar - btn_h - 4.0 * hud_scale;
        for (label, mode) in entries.into_iter().rev() {
            let active = self.status.spectator_mode == mode;
            let fill = if active {
                [orange[0], orange[1], orange[2], 0.22]
            } else {
                [0.0, 0.0, 0.0, 0.55]
            };
            rects.push(HudRect::solid([x, y], [x + btn_w, y + btn_h], fill));
            let thick = (1.0 * hud_scale).max(1.0);
            let border = [
                orange[0],
                orange[1],
                orange[2],
                if active { 1.0 } else { 0.7 },
            ];
            rects.push(HudRect::solid([x, y], [x + btn_w, y + thick], border));
            rects.push(HudRect::solid(
                [x, y + btn_h - thick],
                [x + btn_w, y + btn_h],
                border,
            ));
            rects.push(HudRect::solid([x, y], [x + thick, y + btn_h], border));
            rects.push(HudRect::solid(
                [x + btn_w - thick, y],
                [x + btn_w, y + btn_h],
                border,
            ));
            text(
                rects,
                label,
                [x + 8.0 * hud_scale, y + btn_h * 0.3],
                hud_scale,
                orange,
            );
            y -= btn_h + 2.0 * hud_scale;
        }
        // Left Options column shortcuts.
        let lx = size[0] / 16.0 * 0.5;
        let pip = if self.spec_pip {
            "PiP (O)  [ON]"
        } else {
            "PiP (O)  [off]"
        };
        let left_items = ["Close (DUCK)", pip, "Show Scores (TAB)"];
        let mut ly = bar + 8.0 * hud_scale;
        for label in left_items {
            let active = label.starts_with("PiP") && self.spec_pip;
            rects.push(HudRect::solid(
                [lx, ly],
                [lx + btn_w, ly + btn_h],
                if active {
                    [orange[0], orange[1], orange[2], 0.22]
                } else {
                    [0.0, 0.0, 0.0, 0.55]
                },
            ));
            text(
                rects,
                label,
                [lx + 8.0 * hud_scale, ly + btn_h * 0.3],
                hud_scale,
                orange,
            );
            ly += btn_h + 2.0 * hud_scale;
        }
    }

    fn draw_menu(&self, size: [f32; 2], scale: f32, menu: &ServerMenu, rects: &mut Vec<HudRect>) {
        let lines: Vec<_> = menu.body.lines().filter(|line| !line.is_empty()).collect();
        let width = lines
            .iter()
            .map(|line| line.chars().count())
            .max()
            .unwrap_or(20)
            .max(20) as f32
            * 6.5
            * scale
            + 24.0 * scale;
        let height = (lines.len() as f32 + 1.0) * 12.0 * scale + 16.0 * scale;
        let x = 24.0 * scale;
        let y = size[1] * 0.22;
        rects.push(HudRect {
            min: [x, y],
            max: [x + width, y + height],
            color: [0.0, 0.0, 0.0, 0.72],
            uv: None,
            overview: false,
        });
        for (index, line) in lines.into_iter().enumerate() {
            text(
                rects,
                line,
                [
                    x + 10.0 * scale,
                    y + 8.0 * scale + index as f32 * 12.0 * scale,
                ],
                scale,
                [1.0, 0.9, 0.55, 1.0],
            );
        }
    }

    fn draw_scores(&self, size: [f32; 2], client: &Client, rects: &mut Vec<HudRect>) {
        // ScoreBoard.res: c-260, ypos 48, wide 520, tall 340 @ 640×480.
        let xres = |x: f32| (x * size[0] / 640.0).round();
        let yres = |y: f32| (y * size[1] / 480.0).round();
        let scale = (size[1] / 480.0).max(1.0);
        let width = xres(520.0);
        let x = (size[0] - width) * 0.5;
        let y = yres(48.0);
        let mut rows: Vec<_> = self
            .scores
            .iter()
            .filter_map(|(&id, score)| Some((id, player_name(client, id)?, score)))
            .collect();
        rows.sort_by_key(|(id, _, score)| {
            let order = match score.team.as_str() {
                "CT" => 0,
                "TERRORIST" => 1,
                "SPECTATOR" => 2,
                _ => 3,
            };
            (order, std::cmp::Reverse(score.frags), *id)
        });
        let line = yres(13.0);
        let header = yres(28.0);
        let height = yres(340.0);
        // ClientScheme ListBG ≈ 0 0 0 128
        rects.push(HudRect::solid(
            [x, y],
            [x + width, y + height],
            [0.0, 0.0, 0.0, 128.0 / 255.0],
        ));
        let server = if self.server_name.is_empty() {
            "Scoreboard"
        } else {
            self.server_name.as_str()
        };
        text(
            rects,
            server,
            [x + xres(3.0), y + yres(2.0)],
            scale,
            [1.0, 1.0, 1.0, 1.0],
        );
        text(
            rects,
            &format!(
                "Counter-Terrorists  {}     Terrorists  {}",
                self.team_score.1, self.team_score.0
            ),
            [x + xres(10.0), y + yres(18.0)],
            scale,
            HUD_COLOR_FULL,
        );
        text(
            rects,
            "PLAYER                        Kills  Deaths",
            [x + xres(10.0), y + yres(30.0)],
            scale * 0.95,
            [0.75, 0.75, 0.75, 1.0],
        );
        let mut cursor = y + header;
        let bottom = y + height - line;
        let mut last_team = "";
        for (id, name, score) in rows {
            if cursor > bottom {
                break;
            }
            let team = score.team.as_str();
            if team != last_team {
                let (label, color) = match team {
                    "CT" => ("— CT —", [0.55, 0.78, 1.0, 1.0]),
                    "TERRORIST" => ("— TERRORISTS —", [1.0, 0.60, 0.48, 1.0]),
                    "SPECTATOR" => ("— SPECTATORS —", [0.7, 0.7, 0.7, 1.0]),
                    _ => ("— UNASSIGNED —", [0.85, 0.85, 0.85, 1.0]),
                };
                text(rects, label, [x + xres(10.0), cursor], scale, color);
                cursor += line;
                last_team = team;
            }
            if cursor > bottom {
                break;
            }
            let mut color = match team {
                "CT" => [0.55, 0.78, 1.0, 1.0],
                "TERRORIST" => [1.0, 0.60, 0.48, 1.0],
                _ => [0.85, 0.85, 0.85, 1.0],
            };
            if score.attrib & SCORE_DEAD != 0 {
                color = [0.55, 0.55, 0.55, 1.0];
            }
            let mut tag = String::new();
            if score.attrib & SCORE_BOMB != 0 {
                tag.push_str("*");
            }
            if score.attrib & SCORE_VIP != 0 {
                tag.push_str("VIP ");
            }
            if score.attrib & SCORE_DEAD != 0 {
                tag.push_str("DEAD ");
            }
            if self
                .talking
                .get(&id)
                .is_some_and(|until| *until > Instant::now())
            {
                tag.push_str("( ) ");
            }
            text(
                rects,
                &format!("{tag}{name:26.26} {:>5}  {:>6}", score.frags, score.deaths),
                [x + xres(10.0), cursor],
                scale,
                color,
            );
            cursor += line;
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

fn health_color(health: i32) -> [f32; 4] {
    // cs16-client GetPainColor: default HUD until ≤25, then red.
    if health <= 25 {
        [250.0 / 255.0, 0.0, 0.0, HUD_COLOR[3]]
    } else {
        HUD_COLOR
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

fn spectator_mode_name(mode: i32) -> &'static str {
    // Labels match Spectate Options in CHudSpectatorGui.
    match mode {
        1 => "Locked Chase",
        2 => "Free Chase",
        3 => "Free Look",
        4 => "First Person",
        5 => "Free Overview",
        6 => "Chase Overview",
        _ => "Spectator",
    }
}

fn strip_menu_colors(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            let _ = chars.next();
            continue;
        }
        out.push(ch);
    }
    out
}

fn player_name(client: &Client, id: u8) -> Option<&str> {
    let info = client.user_info.get(&id.checked_sub(1)?)?;
    info_value(info, "name").filter(|name| !name.is_empty())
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
    use std::path::Path;

    use super::*;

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
            },
        );
        hud.scores.insert(
            2,
            Score {
                team: "TERRORIST".into(),
                frags: 5,
                deaths: 2,
                attrib: 0,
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
            .insert("Notice".to_owned(), "%s2: %s1".to_owned());
        let mut client = Client::default();
        client.user_info.insert(0, r"\name\RustPlayer".to_owned());

        hud.user_message("TextMsg", b"\x04#Notice\0Now\0Round\0", &client);
        assert_eq!(hud.center.as_ref().unwrap().text, "Round: Now");
        hud.user_message("SayText", b"\x01#Cstrike_Chat_All\0\0Hello!\n\0", &client);
        assert_eq!(hud.feed.back().unwrap().text, "RustPlayer: Hello!");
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
            "Team_Select".into(),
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
        assert!(notice.headshot);
        assert_eq!(
            hud.scores.get(&2).map(|s| s.attrib & SCORE_DEAD),
            Some(SCORE_DEAD)
        );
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
        assert!(hud.feed.back().unwrap().text.contains("Alice"));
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
        hud.user_message("Shake", &shake, &client);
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
}
