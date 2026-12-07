//! Text notifications, chat, scoreboard and the classic CS 1.6 play HUD.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant};

use protocol::client::Client;
use protocol::temp_entity::TextMessage;

use crate::demo_player::info_value;
use crate::game_files::GameFiles;
use crate::hud::{HUD_COLOR, HudRect, number, text};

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
    armor: i16,
    /// 0 = kevlar, 1 = vest+helm.
    armor_type: u8,
    hide: u8,
    clip: i8,
    ammo_types: [u8; 32],
    ammo_type: Option<u8>,
    weapon_id: u8,
    weapon_name: String,
    round_deadline: Option<Instant>,
    show_timer: bool,
    menu: Option<ServerMenu>,
    menu_chunks: String,
    status: PlayerStatus,
    buy_zone: bool,
    icons: BTreeMap<String, [u8; 3]>,
    team_score: (i16, i16),
    fade: Option<ScreenFade>,
    damage: Vec<DamageMark>,
    pending_damage: Option<[f32; 3]>,
    radar: Vec<RadarBlip>,
    /// Plant/defuse progress: (deadline, total duration).
    bar: Option<(Instant, Duration)>,
    /// Bot / objective caption progress (0–100) from `BotProgress`.
    bot_progress: Option<(u8, String)>,
    nightvision: bool,
    flash_battery: u8,
    spec_health: i32,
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
            armor: 0,
            armor_type: 0,
            hide: 0,
            clip: -1,
            ammo_types: [0; 32],
            ammo_type: None,
            weapon_id: 0,
            weapon_name: String::new(),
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
            radar: Vec::new(),
            bar: None,
            bot_progress: None,
            nightvision: false,
            flash_battery: 99,
            spec_health: 0,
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
        }
    }

    pub fn prune_corpses(&mut self) {
        let now = Instant::now();
        self.corpses.retain(|c| c.expires > now);
    }

    pub fn corpses(&self) -> impl Iterator<Item = &ClientCorpse> {
        let now = Instant::now();
        self.corpses.iter().filter(move |c| c.expires > now)
    }

    /// Decaying GoldSrc view shake: (origin offset xyz, pitch/yaw add).
    pub fn shake_offset(&self) -> ([f32; 3], [f32; 2]) {
        let Some(shake) = &self.shake else {
            return ([0.0; 3], [0.0; 2]);
        };
        let elapsed = shake.started.elapsed().as_secs_f32();
        let total = shake.duration.as_secs_f32().max(0.001);
        if elapsed >= total || shake.amplitude <= 0.0 {
            return ([0.0; 3], [0.0; 2]);
        }
        let falloff = 1.0 - elapsed / total;
        let amp = shake.amplitude * falloff;
        let phase = elapsed * shake.frequency * std::f32::consts::TAU;
        let x = phase.sin() * amp;
        let y = (phase * 1.3).cos() * amp;
        let z = (phase * 0.7).sin() * amp * 0.35;
        let pitch = (phase * 1.1).sin() * amp * 0.15;
        let yaw = (phase * 0.9).cos() * amp * 0.12;
        ([x, y, z], [pitch, yaw])
    }

    pub fn toggle_nightvision(&mut self) {
        self.nightvision = !self.nightvision;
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
            self.status.health_flash_until =
                Some(Instant::now() + Duration::from_millis(800));
        }
        let flash = self.status.health_flash_until;
        self.status = status;
        self.status.health_flash_until = flash;
    }

    pub fn set_radar(&mut self, blips: Vec<RadarBlip>) {
        self.radar = blips;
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
        self.menu.as_ref().filter(|menu| {
            menu.expires
                .is_none_or(|expires| expires > Instant::now())
        })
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
        (
            self.bomb_origin,
            self.hostages.values().copied().collect(),
        )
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
                    if track {
                        let delta = next - self.money;
                        if delta != 0 {
                            let sign = if delta > 0 { "+" } else { "" };
                            self.print(&format!("{sign}${delta}"), false);
                        }
                    }
                    self.money = next;
                }
            }
            "InitHUD" => {
                self.hide = 0;
                self.feed.clear();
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
                if let [health, ..] = data {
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
                    self.pending_sounds
                        .push_back((sound.into(), 100, 1.0));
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
            let key = sentence
                .trim_start_matches("%!")
                .trim_start_matches('!');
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
        let read_coord = |at: usize| {
            i16::from_le_bytes(rest[at..at + 2].try_into().unwrap()) as f32 / 8.0
        };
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
            self.icons
                .entry("c4".into())
                .or_insert([255, 80, 40]);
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
        let short = key.strip_prefix("MRAD_").unwrap_or(&key).to_ascii_lowercase();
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
        );
        if victim > 0 {
            let score = self.scores.entry(victim).or_default();
            score.attrib |= SCORE_DEAD;
            score.attrib &= !SCORE_BOMB;
        }
        if killer > 0 && killer != victim {
            let score = self.scores.entry(killer).or_default();
            score.attrib &= !SCORE_DEAD;
        }
        let killer_name = player_name(client, killer).unwrap_or("World");
        let victim_name = player_name(client, victim).unwrap_or("Player");
        let weapon_label = match weapon.as_ref() {
            "knife" => "knife",
            "hegrenade" => "HE",
            "flashbang" => "flash",
            "smokegrenade" => "smoke",
            "c4" => "C4",
            "" => "world",
            other => other,
        };
        let hs = if headshot { " ★" } else { "" };
        let line = if killer == 0 || killer == victim {
            if weapon_label == "world" || weapon.is_empty() {
                format!("{victim_name} died")
            } else {
                format!("{victim_name} [{weapon_label}]")
            }
        } else {
            format!("{killer_name} [{weapon_label}]{hs} {victim_name}")
        };
        self.print(&line, false);
    }

    /// Name, team, frags and deaths for the Current Players dialog.
    pub fn roster(&self, client: &Client) -> Vec<(String, String, i16, i16)> {
        let mut rows: Vec<_> = self
            .scores
            .iter()
            .filter_map(|(&id, score)| {
                Some((
                    player_name(client, id)?.to_owned(),
                    score.team.clone(),
                    score.frags,
                    score.deaths,
                ))
            })
            .collect();
        rows.sort_by(|a, b| {
            (&a.1, std::cmp::Reverse(a.2), &a.0).cmp(&(&b.1, std::cmp::Reverse(b.2), &b.0))
        });
        rows
    }

    pub fn draw(&self, size: [f32; 2], client: &Client, rects: &mut Vec<HudRect>) {
        let now = Instant::now();
        let scale = (size[1] / 420.0).round().max(1.0);
        let margin = 12.0 * scale;
        let line = 12.0 * scale;
        let columns = ((size[0] - 2.0 * margin) / (6.0 * scale)).max(1.0) as usize;

        if self.hide & HIDE_ALL == 0 {
            self.draw_game_hud(size, scale, rects);
        }
        self.draw_scope(size, rects);
        self.draw_status_id(size, scale, client, rects);
        if self.nightvision && self.status.playable {
            rects.push(HudRect {
                min: [0.0, 0.0],
                max: size,
                color: [0.15, 0.85, 0.2, 0.22],
            });
        }
        if let Some((rgb, density)) = self.fog {
            let alpha = (0.08 + density * 0.35).clamp(0.05, 0.45);
            rects.push(HudRect {
                min: [0.0, 0.0],
                max: size,
                color: [rgb[0], rgb[1], rgb[2], alpha],
            });
        }
        self.draw_fade(size, rects);
        self.draw_damage(size, rects);
        self.draw_bar(size, scale, rects);
        if self.status.playable && self.hide & HIDE_ALL == 0 {
            self.draw_radar(size, scale, rects);
        }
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
        for (message, notice) in self.channels.values().filter(|(_, msg)| msg.expires > now) {
            let [x, y] = message.position;
            let x = (x >= 0.0).then_some(x * size[0]);
            let y = if y < 0.0 { 0.5 } else { y };
            let [r, g, b, _] = message.color.map(|n| f32::from(n) / 255.0);
            label(&notice.text, x, y * size[1], [r, g, b, 1.0]);
        }
        if !self.status.playable {
            if self.status.spectator_mode != 0 {
                let mode = spectator_mode_name(self.status.spectator_mode);
                let target = if self.status.spectator_target.is_empty() {
                    String::new()
                } else {
                    format!(" — {}", self.status.spectator_target)
                };
                let health = if self.spec_health > 0 {
                    format!("  HP {}", self.spec_health)
                } else {
                    String::new()
                };
                label(
                    &format!("SPECTATING{target}{health}  [{mode}]"),
                    None,
                    size[1] * 0.88,
                    [1.0, 0.85, 0.35, 1.0],
                );
                label(
                    "JUMP cycle cam  ·  FIRE next  ·  ALTFIRE prev",
                    None,
                    size[1] * 0.92,
                    [0.75, 0.75, 0.75, 0.9],
                );
            } else if self.status.health <= 0 {
                label(
                    "You are dead",
                    None,
                    size[1] * 0.88,
                    [1.0, 0.35, 0.3, 1.0],
                );
                label(
                    "FIRE to respawn when ready",
                    None,
                    size[1] * 0.92,
                    [0.85, 0.85, 0.85, 0.9],
                );
            }
        }
        drop(label);
        if self.scoreboard {
            self.draw_scores(size, client, rects);
        }
    }

    fn draw_game_hud(&self, size: [f32; 2], scale: f32, rects: &mut Vec<HudRect>) {
        let height = (size[1] / 18.0).round().max(18.0);
        let bottom = size[1] - height * 1.55;
        let left = height * 0.45;

        if self.status.playable && self.hide & HIDE_HEALTH == 0 {
            text(
                rects,
                "HP",
                [left, bottom - 14.0 * scale],
                scale,
                HUD_COLOR,
            );
            let mut hp_color = health_color(self.status.health);
            if self
                .status
                .health_flash_until
                .is_some_and(|until| until > Instant::now())
            {
                // Brief bright flash after taking damage / healing.
                hp_color = [1.0, 0.35, 0.25, 1.0];
            }
            rects.extend(number(
                self.status.health.max(0) as u32,
                left + height * 3.2,
                bottom,
                height,
                hp_color,
            ));
            let ap_label = if self.armor_type != 0 { "HELM" } else { "AP" };
            text(
                rects,
                ap_label,
                [left + height * 4.0, bottom - 14.0 * scale],
                scale,
                HUD_COLOR,
            );
            rects.extend(number(
                self.armor.max(0) as u32,
                left + height * 7.2,
                bottom,
                height,
                HUD_COLOR,
            ));
        }

        if self.status.playable && self.hide & HIDE_MONEY == 0 {
            let money_y = bottom - height * 1.35;
            let blinking = self.money_blink_until.is_some_and(|until| {
                until > Instant::now()
                    && (until - Instant::now()).as_millis() / 175 % 2 == 0
            });
            let color = if blinking {
                [1.0, 0.2, 0.15, 1.0]
            } else if self.buy_zone {
                [0.35, 1.0, 0.45, 1.0]
            } else {
                HUD_COLOR
            };
            text(
                rects,
                &format!("${}", self.money.max(0)),
                [left, money_y],
                scale * 1.15,
                color,
            );
            if self.buy_zone {
                text(
                    rects,
                    "BUY",
                    [left + 72.0 * scale, money_y + 2.0 * scale],
                    scale,
                    [0.35, 1.0, 0.45, 0.85],
                );
            }
        }

        if self.hide & HIDE_TIMER == 0
            && self.show_timer
            && let Some(deadline) = self.round_deadline
        {
            let left_secs = deadline
                .saturating_duration_since(Instant::now())
                .as_secs();
            let mins = left_secs / 60;
            let secs = left_secs % 60;
            let timer = format!("{mins}:{secs:02}");
            let width = timer.chars().count() as f32 * 6.5 * scale;
            let critical = left_secs <= 10
                && Instant::now().elapsed().as_millis() / 300 % 2 == 0;
            let color = if critical {
                [1.0, 0.2, 0.15, 1.0]
            } else if self.bomb_planted {
                [1.0, 0.45, 0.2, 1.0]
            } else {
                HUD_COLOR
            };
            text(
                rects,
                &timer,
                [(size[0] - width) * 0.5, 10.0 * scale],
                scale * 1.2,
                color,
            );
        }

        if self.status.playable && self.hide & HIDE_WEAPONS == 0 {
            let right = size[0] - height * 0.6;
            if self.clip >= 0 {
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
                rects.extend(number(
                    self.clip as u32,
                    right - height * 2.4,
                    bottom,
                    height,
                    clip_color,
                ));
                let reserve = self
                    .ammo_type
                    .and_then(|ammo| self.ammo_types.get(ammo as usize).copied())
                    .unwrap_or(0);
                text(
                    rects,
                    &format!("| {reserve}"),
                    [right - height * 2.1, bottom + height * 0.15],
                    scale * 1.1,
                    if reserve == 0 && empty {
                        [1.0, 0.25, 0.2, 1.0]
                    } else {
                        HUD_COLOR
                    },
                );
            }
            if !self.weapon_name.is_empty() {
                let name = &self.weapon_name;
                let width = name.chars().count() as f32 * 6.0 * scale;
                text(
                    rects,
                    name,
                    [size[0] - width - height * 0.6, bottom - 14.0 * scale],
                    scale,
                    HUD_COLOR,
                );
            }
        }

        if self.flash_battery < 99 {
            text(
                rects,
                &format!("FLASH {}", self.flash_battery),
                [left, size[1] * 0.08],
                scale,
                [1.0, 1.0, 0.55, 0.9],
            );
        }
        if self.flashlight_on {
            text(
                rects,
                &format!("LIGHT {}", self.flashlight_battery),
                [left, size[1] * 0.08 + 12.0 * scale],
                scale,
                [1.0, 1.0, 0.75, 0.95],
            );
        }
        if self.weather != 0 {
            let label = if self.weather == 2 { "SNOW" } else { "RAIN" };
            text(
                rects,
                label,
                [size[0] - 48.0 * scale, size[1] * 0.08],
                scale,
                [0.7, 0.85, 1.0, 0.7],
            );
        }

        let mut icon_x = left;
        let icon_y = 10.0 * scale + 18.0 * scale;
        let mut draw_icon = |label: &str, color: [f32; 4], icon_x: &mut f32| {
            text(rects, label, [*icon_x, icon_y], scale, color);
            *icon_x += (label.chars().count() as f32 * 7.0 + 10.0) * scale;
        };
        if self.item_status & ITEM_DEFUSER != 0 {
            draw_icon("KIT", [0.35, 0.85, 1.0, 1.0], &mut icon_x);
        }
        if self.item_status & ITEM_NIGHTVISION != 0 {
            draw_icon("NVG", [0.35, 1.0, 0.45, 1.0], &mut icon_x);
        }
        for (name, rgb) in &self.icons {
            if name == "buyzone" {
                continue;
            }
            let label = match name.as_str() {
                "c4" => "C4",
                "defuser" => "KIT",
                "rescue" => "RESCUE",
                "escape" => "ESCAPE",
                "vipsafety" => "VIP",
                other => other,
            };
            let color = [
                f32::from(rgb[0]) / 255.0,
                f32::from(rgb[1]) / 255.0,
                f32::from(rgb[2]) / 255.0,
                1.0,
            ];
            draw_icon(label, color, &mut icon_x);
        }
        if let Some(scenario) = &self.scenario {
            let label = match scenario.as_str() {
                "bombticking" => "BOMB PLANTED",
                other => other,
            };
            let flash = Instant::now().elapsed().as_millis() / 400 % 2 == 0;
            if flash {
                draw_icon(label, [1.0, 0.25, 0.15, 1.0], &mut icon_x);
            }
        }

        if !self.location.is_empty() && self.status.playable {
            text(
                rects,
                &self.location,
                [left, size[1] * 0.14],
                scale,
                [0.85, 0.85, 0.55, 0.95],
            );
        }

        let (t_wins, ct_wins) = self.team_score;
        if t_wins != 0 || ct_wins != 0 {
            let score = format!("T {t_wins}  :  {ct_wins} CT");
            let width = score.chars().count() as f32 * 6.5 * scale;
            text(
                rects,
                &score,
                [(size[0] - width) * 0.5, 28.0 * scale],
                scale,
                [0.95, 0.95, 0.95, 0.95],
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
        let value = |index: u32| {
            self.status_values
                .get(index as usize)
                .copied()
                .unwrap_or(0)
        };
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
                        out.push_str(player_name(client, value(u32::from(d)) as u8).unwrap_or("Player"));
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
        let width = 180.0 * scale;
        let height = 8.0 * scale;
        let x = (size[0] - width) * 0.5;
        let y = size[1] * 0.62;
        if let Some((deadline, total)) = self.bar {
            let left = deadline.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                let fraction =
                    1.0 - (left.as_secs_f32() / total.as_secs_f32().max(0.001)).clamp(0.0, 1.0);
                rects.push(HudRect {
                    min: [x, y],
                    max: [x + width, y + height],
                    color: [0.05, 0.05, 0.05, 0.75],
                });
                rects.push(HudRect {
                    min: [x, y],
                    max: [x + width * fraction, y + height],
                    color: [1.0, 0.75, 0.15, 0.9],
                });
                return;
            }
        }
        if let Some((percent, caption)) = &self.bot_progress {
            let fraction = f32::from(*percent) / 100.0;
            rects.push(HudRect {
                min: [x, y],
                max: [x + width, y + height],
                color: [0.05, 0.05, 0.05, 0.75],
            });
            rects.push(HudRect {
                min: [x, y],
                max: [x + width * fraction, y + height],
                color: [0.45, 0.85, 1.0, 0.9],
            });
            if !caption.is_empty() {
                let label = format!("{caption} {percent}%");
                let text_w = label.chars().count() as f32 * 6.0 * scale;
                text(
                    rects,
                    &label,
                    [(size[0] - text_w) * 0.5, y - 14.0 * scale],
                    scale,
                    [0.85, 0.95, 1.0, 0.95],
                );
            }
        }
    }

    fn draw_scope(&self, size: [f32; 2], rects: &mut Vec<HudRect>) {
        if !self.status.playable || self.status.fov >= 55.0 {
            return;
        }
        let [w, h] = size;
        let radius = h * 0.42;
        let [cx, cy] = [w * 0.5, h * 0.5];
        // Four black panels leave a circular-ish opening approximated by a cross hole.
        let inset = radius * 0.92;
        rects.push(HudRect {
            min: [0.0, 0.0],
            max: [w, cy - inset],
            color: [0.0, 0.0, 0.0, 0.92],
        });
        rects.push(HudRect {
            min: [0.0, cy + inset],
            max: [w, h],
            color: [0.0, 0.0, 0.0, 0.92],
        });
        rects.push(HudRect {
            min: [0.0, cy - inset],
            max: [cx - inset, cy + inset],
            color: [0.0, 0.0, 0.0, 0.92],
        });
        rects.push(HudRect {
            min: [cx + inset, cy - inset],
            max: [w, cy + inset],
            color: [0.0, 0.0, 0.0, 0.92],
        });
        // Crosshair inside the scope.
        let arm = radius * 0.55;
        let thick = 1.5;
        rects.push(HudRect {
            min: [cx - arm, cy - thick * 0.5],
            max: [cx + arm, cy + thick * 0.5],
            color: [0.0, 0.0, 0.0, 0.85],
        });
        rects.push(HudRect {
            min: [cx - thick * 0.5, cy - arm],
            max: [cx + thick * 0.5, cy + arm],
            color: [0.0, 0.0, 0.0, 0.85],
        });
    }

    fn draw_damage(&self, size: [f32; 2], rects: &mut Vec<HudRect>) {
        let now = Instant::now();
        let [cx, cy] = [size[0] * 0.5, size[1] * 0.5];
        let radius = size[1] * 0.28;
        for mark in self.damage.iter().filter(|mark| mark.expires > now) {
            let alpha = ((mark.expires - now).as_secs_f32() / 0.8).clamp(0.0, 1.0);
            // Screen Y is down; yaw 0 is forward (+screen up).
            let x = cx + mark.yaw.sin() * radius;
            let y = cy - mark.yaw.cos() * radius;
            let thick = 4.0;
            let len = 18.0;
            rects.push(HudRect {
                min: [x - thick * 0.5, y - len * 0.5],
                max: [x + thick * 0.5, y + len * 0.5],
                color: [1.0, 0.15, 0.1, 0.55 * alpha],
            });
            rects.push(HudRect {
                min: [x - len * 0.5, y - thick * 0.5],
                max: [x + len * 0.5, y + thick * 0.5],
                color: [1.0, 0.15, 0.1, 0.35 * alpha],
            });
        }
    }

    fn draw_radar(&self, size: [f32; 2], scale: f32, rects: &mut Vec<HudRect>) {
        if self.radar.is_empty() && !self.status.playable {
            return;
        }
        let radius = 36.0 * scale;
        let cx = size[0] - radius - 16.0 * scale;
        let cy = radius + 16.0 * scale;
        rects.push(HudRect {
            min: [cx - radius, cy - radius],
            max: [cx + radius, cy + radius],
            color: [0.02, 0.05, 0.02, 0.55],
        });
        // Player marker.
        rects.push(HudRect {
            min: [cx - 2.0 * scale, cy - 2.0 * scale],
            max: [cx + 2.0 * scale, cy + 2.0 * scale],
            color: [1.0, 0.85, 0.2, 0.95],
        });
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
            });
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
            let t = (elapsed.as_secs_f32() / fade.duration.as_secs_f32().max(0.001)).clamp(0.0, 1.0);
            if fade.fade_out {
                fade.color[3] * t
            } else {
                fade.color[3] * (1.0 - t)
            }
        } else if elapsed < fade.duration + fade.hold {
            if fade.fade_out {
                fade.color[3]
            } else {
                0.0
            }
        } else {
            0.0
        };
        if alpha < 0.02 {
            return;
        }
        rects.push(HudRect {
            min: [0.0, 0.0],
            max: size,
            color: [fade.color[0], fade.color[1], fade.color[2], alpha],
        });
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
        });
        for (index, line) in lines.into_iter().enumerate() {
            text(
                rects,
                line,
                [x + 10.0 * scale, y + 8.0 * scale + index as f32 * 12.0 * scale],
                scale,
                [1.0, 0.9, 0.55, 1.0],
            );
        }
    }

    fn draw_scores(&self, size: [f32; 2], client: &Client, rects: &mut Vec<HudRect>) {
        let scale = (size[1] / 420.0)
            .round()
            .max(1.0)
            .min((size[0] / 320.0).max(1.0));
        let width = 320.0 * scale;
        let x = (size[0] - width) * 0.5;
        let y = size[1] * 0.10;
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
        let line = 11.0 * scale;
        let header = 28.0 * scale;
        let height = header + line * (rows.len() as f32 + 4.0);
        rects.push(HudRect {
            min: [x, y],
            max: [x + width, y + height],
            color: [0.02, 0.03, 0.04, 0.94],
        });
        text(
            rects,
            &format!(
                "Counter-Terrorists  {}     Terrorists  {}",
                self.team_score.1, self.team_score.0
            ),
            [x + 10.0 * scale, y + 6.0 * scale],
            scale,
            HUD_COLOR,
        );
        text(
            rects,
            "PLAYER                        Kills  Deaths",
            [x + 10.0 * scale, y + 18.0 * scale],
            scale * 0.95,
            [0.75, 0.75, 0.75, 1.0],
        );
        let mut cursor = y + header;
        let mut last_team = "";
        for (id, name, score) in rows {
            let team = score.team.as_str();
            if team != last_team {
                let (label, color) = match team {
                    "CT" => ("— CT —", [0.55, 0.78, 1.0, 1.0]),
                    "TERRORIST" => ("— TERRORISTS —", [1.0, 0.60, 0.48, 1.0]),
                    "SPECTATOR" => ("— SPECTATORS —", [0.7, 0.7, 0.7, 1.0]),
                    _ => ("— UNASSIGNED —", [0.85, 0.85, 0.85, 1.0]),
                };
                text(rects, label, [x + 10.0 * scale, cursor], scale, color);
                cursor += line;
                last_team = team;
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
                [x + 10.0 * scale, cursor],
                scale,
                color,
            );
            cursor += line;
        }
    }
}

fn health_color(health: i32) -> [f32; 4] {
    if health <= 25 {
        [1.0, 0.25, 0.2, 0.95]
    } else if health <= 50 {
        [1.0, 0.7, 0.2, 0.9]
    } else {
        HUD_COLOR
    }
}

fn spectator_mode_name(mode: i32) -> &'static str {
    match mode {
        1 => "CHASE LOCKED",
        2 => "CHASE FREE",
        3 => "ROAMING",
        4 => "FIRST PERSON",
        5 => "MAP FREE",
        6 => "MAP CHASE",
        _ => "SPECTATOR",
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
                ("Alice".into(), "CT".into(), 3, 1),
                ("Bob".into(), "TERRORIST".into(), 5, 2),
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
        assert_eq!(
            say_team_command("stack"),
            Some("say_team \"stack\"".into())
        );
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
        assert!(
            hud.feed
                .back()
                .is_some_and(|n| n.text.contains("+$800") || n.text.contains("$800"))
        );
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
        assert_eq!(hud.feed.back().unwrap().text, "Alice [ak47] ★ Bob");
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
        assert_eq!(
            hud.take_sounds()[0].0,
            "weapons/generic_shot_reload.wav"
        );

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
