//! A live session, from the connectionless challenge to regular player commands.

use crate::server_commands::ServerCommand;
use std::collections::BTreeMap;
use std::error::Error;
use std::io::ErrorKind;
use std::net::{SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bsp::Bsp;
use glam::Vec3;
use protocol::bits::BitWriter;
use protocol::client::{Client, Event, ResourceKind};
use protocol::delta::{DeltaTarget, Value};
use protocol::netchan::Channel;
use protocol::state::Fields;
use protocol::wire::{Munge, crc32, move_checksum};

use crate::demo_player::DemoPlayer;
use crate::game_files::GameFiles;
use crate::live_hud::LiveHud;
use crate::settings::Client as SettingsClient;

const CONNECTIONLESS: [u8; 4] = [255; 4];
/// Whether the server's reason says that Steam's own connection to the
/// player broke, which passes by itself: a game server is told so when the
/// Steam client loses its servers for a moment.
fn dropped_for_steam(reason: &str) -> bool {
    [
        "Unable to connect to Steam",
        "Steam connection lost",
        "No Steam logon",
    ]
    .iter()
    .any(|text| reason.contains(text))
}

/// The userinfo keys that follow the settings while connected, each with
/// the setting it takes its value from.
const USERINFO_KEYS: [(&str, &str); 8] = [
    ("name", "name"),
    ("rate", "rate"),
    ("cl_updaterate", "cl_updaterate"),
    ("_pw", "_pw"),
    ("_cl_autowepswitch", "cl_autowepswitch"),
    ("_ah", "cl_autohelp"),
    ("cl_lw", "cl_lw"),
    ("cl_lc", "cl_lc"),
];
/// The words of a buy list without its comments, as long as one command
/// takes.
fn buy_list(text: &str) -> String {
    let words = text
        .lines()
        .flat_map(|line| {
            line.split("//")
                .next()
                .unwrap_or_default()
                .split_whitespace()
        })
        .map(|word| word.trim_matches('"'))
        .filter(|word| !word.is_empty() && !word.eq_ignore_ascii_case("ExtraCash"));
    let mut list = String::new();
    for word in words {
        if list.len() + word.len() >= 230 {
            break;
        }
        if !list.is_empty() {
            list.push(' ');
        }
        list.push_str(word);
    }
    list
}

/// This machine or the local network.
fn local_network(address: SocketAddr) -> bool {
    match address.ip().to_canonical() {
        std::net::IpAddr::V4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        std::net::IpAddr::V6(ip) => {
            ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local()
        }
    }
}

/// The fixed userinfo keys with the player's `setinfo` ones over them, kept
/// within the engine's 256 bytes.
/// Records that `id` is now in hand.
fn note_weapon(weapon: &mut Option<u8>, last: &mut Option<u8>, id: u8) {
    if *weapon != Some(id) {
        *last = std::mem::replace(weapon, Some(id));
    }
}

fn userinfo_fields(custom: &BTreeMap<String, String>, room: usize) -> String {
    let fields: Vec<_> = USERINFO.split('\\').skip(1).collect();
    let mut pairs: BTreeMap<&str, &str> = fields
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[key, value]| (key, value))
        .collect();
    let mut text = String::new();
    for (key, value) in custom {
        if let Some(fixed) = pairs.get_mut(key.as_str()) {
            *fixed = value;
        }
    }
    for (key, value) in &pairs {
        text.push_str(&format!("\\{key}\\{value}"));
    }
    for (key, value) in custom {
        let field = format!("\\{key}\\{value}");
        if !pairs.contains_key(key.as_str()) && text.len() + field.len() <= room {
            text.push_str(&field);
        }
    }
    text
}

const USERINFO: &str =
    r"\model\gsg9\topcolor\0\bottomcolor\0\cl_lw\0\cl_lc\0\cl_dlmax\512\_vgui_menus\1\_ah\0";
const TIMEOUT: Duration = Duration::from_secs(15);
/// Sent packets remembered for timing the server's acknowledgements.
const SENT_TIMES: usize = 1024;
/// How fast the interpolation delay changes, seconds per second.
const INTERP_SLEW: f32 = 0.04;
const FL_SPECTATOR: i32 = 1 << 26;

/// The game DLL initially reports an intro camera with positive health.
pub fn player_is_playable(data: &Fields) -> bool {
    data.i32("health") > 0
        && data.i32("deadflag") == 0
        && data.i32("flags") & FL_SPECTATOR == 0
        && data.i32("iuser1") == 0
        && (data.f32("view_ofs[2]") != 0.0 || data.i32("bInDuck") != 0)
}

#[derive(Default, Clone, Copy)]
pub struct Input {
    pub angles: Vec3,
    pub forward: f32,
    pub side: f32,
    pub buttons: u16,
    /// One-shot `usercmd_t.impulse` (flashlight 100, spray 201, …).
    pub impulse: u8,
}

pub mod button {
    pub const ATTACK: u16 = 1;
    pub const JUMP: u16 = 2;
    pub const DUCK: u16 = 4;
    pub const FORWARD: u16 = 8;
    pub const BACK: u16 = 16;
    pub const USE: u16 = 32;
    pub const LEFT: u16 = 512;
    pub const RIGHT: u16 = 1024;
    pub const ATTACK2: u16 = 2048;
    pub const RELOAD: u16 = 8192;
    /// Held scoreboard; servers send pings only while it is down.
    pub const SCORE: u16 = 32768;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Challenge,
    Connect,
    ServerInfo,
    Resources,
    Downloading,
    Spawn,
    Joined,
}

#[derive(PartialEq, Eq)]
enum Join {
    Briefing,
    TeamRequested,
    ClassRequested,
}

#[derive(Clone, Debug, Default)]
pub struct SecondaryProgress {
    /// Current file path / description (e.g. `"maps/de_dust2.bsp"`).
    pub label: String,
    /// Estimated seconds until downloads complete.
    pub seconds_remaining: Option<u64>,
    /// Progress of the current file in `0.0..=1.0`.
    pub fraction: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Loading {
    pub label: String,
    pub fraction: f32,
    /// When present, switches the dialog to `LoadingDialogDualProgress.res`.
    pub secondary: Option<SecondaryProgress>,
    /// When present, switches the dialog to `LoadingDialogError.res` (`Disconnected`).
    pub error: Option<String>,
    /// When true (and no secondary/error), switches the dialog to `LoadingDialogVAC.res`.
    pub vac_secure: bool,
    /// The level is being loaded: the screen behind the dialog is black.
    pub blank: bool,
}

impl Loading {
    pub fn error(message: impl Into<String>) -> Self {
        Self {
            label: String::new(),
            fraction: 0.0,
            secondary: None,
            error: Some(message.into()),
            vac_secure: false,
            blank: false,
        }
    }
}

/// Lit segments of the retail overall bar, which has 21 of them. The values
/// are the ones the original client shows at each stage.
fn segments(lit: u8) -> f32 {
    f32::from(lit) / 21.0
}

#[derive(Debug, Clone)]
pub struct WeaponSlot {
    pub name: String,
    /// Column of the selection menu, from 0, and row in it.
    pub slot: u8,
    pub position: u8,
    pub ammo_type: Option<u8>,
    /// The most reserve ammo carried.
    pub max_ammo: Option<u8>,
    /// `ITEM_FLAG_*`.
    pub flags: u8,
}

/// The weapon id and slot a `WeaponList` user message describes.
pub fn parse_weapon_list(data: &[u8]) -> Option<(u8, WeaponSlot)> {
    let end = data.iter().position(|&byte| byte == 0)?;
    let [ammo1, max1, _, _, slot, position, id, flags] = data[end + 1..] else {
        return None;
    };
    let name = &data[..end];
    let valid = id < 32
        // A plugin's own weapon is named by the path of its HUD file, such
        // as `i18/smoke/weapon_smoke`.
        && !name.is_empty()
        && !name.starts_with(b"/")
        && name
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-/".contains(byte));
    valid.then(|| {
        let weapon = WeaponSlot {
            name: String::from_utf8_lossy(name).into_owned(),
            slot,
            position,
            ammo_type: (ammo1 != 0xFF).then_some(ammo1),
            max_ammo: (max1 != 0xFF).then_some(max1),
            flags,
        };
        (id, weapon)
    })
}

pub struct Live {
    settings: SettingsClient,
    userinfo: [String; 8],
    address: SocketAddr,
    socket: UdpSocket,
    channel: Channel,
    stage: Stage,
    handshake: Vec<u8>,
    /// Protocol sent in `connect`: 48, switched to 248 if the server demands it.
    protocol: i32,
    /// Set once a Steam ticket was attached to the connect packet.
    steam_ticket: bool,
    vac_secure: bool,
    received_at: Instant,
    sent_at: Option<Instant>,
    pub files: GameFiles,
    map: Option<PathBuf>,
    pub map_name: String,
    download_total: usize,
    download_queue: std::collections::VecDeque<String>,
    download_progress: Instant,
    /// FastDL base URL from `svc_resourcelocation` (`http://` or `https://`).
    download_url: Option<String>,
    /// Active non-blocking parallel HTTP/HTTPS FastDL downloader.
    fastdl: Option<crate::fastdl::FastDlManager>,
    /// Set if the UDP session went idle during a long FastDL download; triggers `retry` once done.
    fastdl_reconnect: bool,
    spawn_count: Option<i32>,
    join: Join,
    backup: Vec<Fields>,
    weapons: BTreeMap<u8, WeaponSlot>,
    /// The weapon in hand and the one before it, for `lastinv` / Q, as
    /// `CurWeapon` tells: without `cl_lw` the client data names neither.
    weapon: Option<u8>,
    last_weapon: Option<u8>,
    /// `svc_setview` entity, when the server overrides the camera target.
    pub view_entity: Option<u16>,
    /// The server asked for this client's resource list.
    resources_requested: bool,
    /// When the map ended, until the screenshot of it is taken.
    pub intermission: Option<Instant>,
    /// Set on an HLTV proxy.
    pub hltv: Option<crate::spectator::Hltv>,
    pub hud: LiveHud,
    pub angle: Option<Vec3>,
    pub data_serial: u64,
    pub shots: usize,
    pub snapshots: Vec<(u32, Fields)>,
    pub commands: std::collections::VecDeque<(u32, Input, u8)>,
    check_buy: bool,
    /// Buttons and the impulse seen since the last command, so that a press
    /// shorter than the time between commands still reaches the server.
    latched_buttons: u16,
    /// Sideways speed the mouse asked for since the last command.
    mouse_side: f32,
    latched_impulse: u8,
    purchase_sent: bool,
    purchase_retried: bool,
    money: u32,
    buy_zone: bool,
    pub bought_ak: bool,
    pub weapon_anim: (u8, u8, f32),
    /// Set when the server sends a mid-session `ServerInfo` (map change).
    needs_reconnect: bool,
    /// The server dropped us because Steam lost sight of this account.
    pub steam_dropped: bool,
    /// Set when the server refused the password: whether one was sent.
    bad_password: Option<bool>,
    sent_password: bool,
    /// Where an accepted server `connect` leads.
    redirect: Option<SocketAddr>,
    /// Local spray WAD ready for `upload "!MD5…"`.
    spray: Option<crate::spray::SprayPackage>,
    /// Peer customizations waiting for a `!MD5…` file transfer: (player, md5).
    pending_custom: Vec<(u8, [u8; 16])>,
    /// Received peer spray WADs keyed by player slot (0-based).
    pub peer_sprays: BTreeMap<u8, Arc<[u8]>>,
    pub voice: crate::voice::VoiceChat,
    /// Latest `svc_roomtype` for the audio DSP.
    pub room_type: i16,
    /// Decoded PCM bursts waiting for the mixer (`player`, samples, rate).
    pub pending_voice: Vec<(u8, Vec<i16>, u32)>,
    /// Optional live demo recorder (`record` console command).
    pub recorder: Option<crate::demo_record::DemoRecorder>,
    /// Rolling net_graph samples: (incoming bytes, latency ms estimate).
    pub net_samples: std::collections::VecDeque<(u16, u16)>,
    pub last_latency_ms: u16,
    /// Last outbound packet size (bytes).
    pub last_out_bytes: u16,
    /// Rolling byte totals for k/s (reset each second).
    net_byte_window_start: Instant,
    net_in_window: u32,
    net_out_window: u32,
    pub net_in_kbs: f32,
    pub net_out_kbs: f32,
    /// Hostname from a one-shot A2S_INFO, filled in by a background query.
    hostname: Arc<Mutex<Option<String>>>,
    /// Updates received in the current second (cl_updaterate feel).
    net_updates_window: u32,
    pub net_updaterate: f32,
    /// Frames where outgoing backlog was seen (choke feel).
    net_choke_hits: u32,
    net_choke_samples: u32,
    /// (sequence, time) of packets the server has not acknowledged yet.
    sent_times: std::collections::VecDeque<(u32, Instant)>,
    /// When the next command is due, at `cl_cmdrate`.
    next_command: Option<Instant>,
    /// The part of a millisecond the last command's duration left over.
    msec_carry: f32,
    /// When the interpolation delay was last moved.
    interp_at: Option<Instant>,
}

impl Live {
    pub fn connect(
        address: SocketAddr,
        files: GameFiles,
        settings: SettingsClient,
    ) -> Result<Self, Box<dyn Error>> {
        let bind = if address.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        };
        let socket = UdpSocket::bind(bind)?;
        socket.connect(address)?;
        socket.set_nonblocking(true)?;
        settings.borrow_mut().net.new_session();
        let mut hud = LiveHud::new(&files);
        hud.sync_language(&files, &settings.borrow().i18n);
        let hostname = Arc::new(Mutex::new(None));
        {
            let hostname = hostname.clone();
            std::thread::spawn(move || {
                let name = crate::server_browser::query_hostname(address, Duration::from_secs(2));
                if let Ok(mut slot) = hostname.lock() {
                    *slot = name;
                }
            });
        }
        Ok(Self {
            settings,
            hostname,
            userinfo: Default::default(),
            address,
            socket,
            channel: Channel::default(),
            stage: Stage::Challenge,
            handshake: b"getchallenge steam\n".to_vec(),
            protocol: protocol::client::PROTOCOL_VERSION,
            steam_ticket: false,
            vac_secure: false,
            received_at: Instant::now(),
            sent_at: None,
            hud,
            files,
            map: None,
            map_name: String::new(),
            download_total: 0,
            download_queue: std::collections::VecDeque::new(),
            download_progress: Instant::now(),
            download_url: None,
            fastdl: None,
            fastdl_reconnect: false,
            spawn_count: None,
            join: Join::Briefing,
            backup: Vec::new(),
            weapons: BTreeMap::new(),
            weapon: None,
            last_weapon: None,
            view_entity: None,
            hltv: None,
            intermission: None,
            resources_requested: false,
            angle: None,
            data_serial: 0,
            shots: 0,
            snapshots: Vec::new(),
            commands: std::collections::VecDeque::new(),
            check_buy: false,
            latched_buttons: 0,
            mouse_side: 0.0,
            latched_impulse: 0,
            purchase_sent: false,
            purchase_retried: false,
            money: 0,
            buy_zone: false,
            bought_ak: false,
            weapon_anim: (0, 0, 0.0),
            needs_reconnect: false,
            steam_dropped: false,
            bad_password: None,
            sent_password: false,
            redirect: None,
            spray: None,
            pending_custom: Vec::new(),
            peer_sprays: BTreeMap::new(),
            voice: crate::voice::VoiceChat::default(),
            room_type: 0,
            pending_voice: Vec::new(),
            recorder: None,
            net_samples: std::collections::VecDeque::with_capacity(128),
            last_latency_ms: 0,
            last_out_bytes: 0,
            net_byte_window_start: Instant::now(),
            net_in_window: 0,
            net_out_window: 0,
            net_in_kbs: 0.0,
            net_out_kbs: 0.0,
            net_updates_window: 0,
            net_updaterate: 0.0,
            net_choke_hits: 0,
            net_choke_samples: 0,
            sent_times: Default::default(),
            next_command: None,
            msec_carry: 0.0,
            interp_at: None,
        })
    }

    /// Packet loss percent from netchan sequence gaps.
    pub fn net_loss_pct(&self) -> f32 {
        let (ok, drop) = self.channel.incoming_stats();
        let total = ok.saturating_add(drop);
        if total == 0 {
            0.0
        } else {
            drop as f32 * 100.0 / total as f32
        }
    }

    /// Outgoing backlog fraction as a choke stand-in.
    pub fn net_choke_pct(&self) -> f32 {
        if self.net_choke_samples == 0 {
            0.0
        } else {
            self.net_choke_hits as f32 * 100.0 / self.net_choke_samples as f32
        }
    }

    /// Push live net_graph numbers into the HUD for this frame.
    pub fn sync_net_graph(&mut self, mode: u8, fps: f32) {
        self.hud.net_graph_mode = mode;
        if mode == 0 {
            return;
        }
        let loss = self.net_loss_pct();
        let choke = self.net_choke_pct();
        let last_in = self.net_samples.back().map(|(b, _)| *b).unwrap_or(0);
        self.hud.net_graph = self.net_samples.iter().copied().collect();
        self.hud.net_latency_ms = self.last_latency_ms;
        self.hud.net_fps = fps;
        self.hud.net_in_bytes = last_in;
        self.hud.net_out_bytes = self.last_out_bytes;
        self.hud.net_in_kbs = self.net_in_kbs;
        self.hud.net_out_kbs = self.net_out_kbs;
        self.hud.net_updaterate = self.net_updaterate;
        self.hud.net_cmdrate = self.settings.borrow().net_value("cl_cmdrate");
        self.hud.net_loss = loss;
        self.hud.net_choke = choke;
    }

    fn tick_net_rates(&mut self, inbound: u16, outbound: u16) {
        self.net_in_window = self.net_in_window.saturating_add(u32::from(inbound));
        self.net_out_window = self.net_out_window.saturating_add(u32::from(outbound));
        if inbound > 0 {
            self.net_updates_window = self.net_updates_window.saturating_add(1);
        }
        let elapsed = self.net_byte_window_start.elapsed();
        if elapsed >= Duration::from_secs(1) {
            let secs = elapsed.as_secs_f32().max(0.001);
            self.net_in_kbs = self.net_in_window as f32 / 1024.0 / secs;
            self.net_out_kbs = self.net_out_window as f32 / 1024.0 / secs;
            self.net_updaterate = self.net_updates_window as f32 / secs;
            self.net_in_window = 0;
            self.net_out_window = 0;
            self.net_updates_window = 0;
            self.net_byte_window_start = Instant::now();
        }
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// The server's own hostname (A2S_INFO), if it answered; `None` otherwise.
    pub fn hostname(&self) -> Option<String> {
        self.hostname.lock().ok()?.clone()
    }

    /// Buttons seen since the last command, which the next one will carry.
    pub fn latched_buttons(&self) -> u16 {
        self.latched_buttons
    }

    /// How long the command not yet sent has been running, in ms.
    pub fn unsent_msec(&self) -> u8 {
        self.sent_at.map_or(0, |at| {
            (at.elapsed().as_secs_f32() * 1000.0).min(100.0) as u8
        })
    }

    /// The server to join when [`Self::needs_reconnect`] is set.
    pub fn reconnect_target(&self) -> SocketAddr {
        self.redirect.unwrap_or(self.address)
    }

    pub fn needs_reconnect(&self) -> bool {
        self.needs_reconnect
    }

    /// Whether the server refused the password, and if one had been sent.
    pub fn bad_password(&self) -> Option<bool> {
        self.bad_password
    }

    pub fn connected(&self) -> bool {
        !matches!(self.stage, Stage::Challenge | Stage::Connect)
    }

    pub fn loading(&self) -> Loading {
        use i18n::{Key, tr};
        let settings = self.settings.borrow();
        let catalog = settings.i18n.active();
        let mut loading = match self.stage {
            Stage::Challenge => Loading {
                label: catalog.t(Key::LoadingConnecting).into(),
                fraction: segments(2),
                ..Loading::default()
            },
            Stage::Connect => Loading {
                label: catalog.t(Key::LoadingNegotiating).into(),
                fraction: segments(3),
                ..Loading::default()
            },
            Stage::ServerInfo => Loading {
                label: catalog.t(Key::LoadingServerInfo).into(),
                fraction: segments(3),
                ..Loading::default()
            },
            Stage::Resources => Loading {
                label: catalog.t(Key::LoadingCheckingResources).into(),
                fraction: segments(3),
                ..Loading::default()
            },
            Stage::Downloading => {
                if let Some(fastdl) = &self.fastdl {
                    let snap = fastdl.snapshot();
                    let secondary = snap.active_file.as_ref().map(|active| SecondaryProgress {
                        label: active.name.clone(),
                        seconds_remaining: active.seconds_remaining,
                        fraction: active.fraction,
                    });
                    // Stays in dual mode between files.
                    let secondary = Some(secondary.unwrap_or_default());
                    Loading {
                        label: crate::fastdl::format_status_line(catalog, &snap),
                        fraction: segments(3),
                        secondary,
                        ..Loading::default()
                    }
                } else {
                    let remaining = self.download_queue.len();
                    let total = self.download_total.max(1);
                    let done = self.download_total.saturating_sub(remaining);
                    let secondary = self.download_queue.front().map(|name| SecondaryProgress {
                        label: name.clone(),
                        seconds_remaining: None,
                        fraction: self.channel.file_progress(),
                    });
                    Loading {
                        label: tr!(
                            catalog,
                            Key::LoadingFilesCount,
                            count = remaining,
                            done = done,
                            total = total
                        ),
                        fraction: segments(3),
                        secondary,
                        ..Loading::default()
                    }
                }
            }
            Stage::Spawn => Loading {
                label: catalog.t(Key::LoadingValidating).into(),
                fraction: segments(7),
                ..Loading::default()
            },
            Stage::Joined => Loading {
                label: catalog.t(Key::LoadingLoadingMap).into(),
                fraction: segments(12),
                ..Loading::default()
            },
        };
        // After the downloads the retail client loads the level over a black
        // screen, and only then shows the VAC notice.
        if matches!(self.stage, Stage::Spawn | Stage::Joined) {
            loading.blank = true;
            loading.vac_secure = self.vac_secure;
        }
        loading
    }

    pub fn map(&self) -> Option<&Path> {
        self.map.as_deref().filter(|_| self.stage == Stage::Joined)
    }

    pub fn enable_check_purchase(&mut self) {
        self.check_buy = true;
    }

    pub fn quick_buy_ak(&mut self) -> Result<(), Box<dyn Error>> {
        self.command("ak47")
    }

    /// `autobuy` and `rebuy`: the server buys down the list in the game's
    /// `autobuy.txt` or `rebuy.txt`.
    pub fn auto_buy(&mut self, rebuy: bool) -> Result<(), Box<dyn Error>> {
        let (file, command) = if rebuy {
            ("rebuy.txt", "cl_setrebuy")
        } else {
            ("autobuy.txt", "cl_setautobuy")
        };
        let Some(path) = self.files.find(file) else {
            return Err(format!("{file} not found").into());
        };
        let list = buy_list(&std::fs::read_to_string(path)?);
        self.command(&format!("{command} \"{list}\""))
    }

    pub fn command(&mut self, text: &str) -> Result<(), Box<dyn Error>> {
        if text.contains('\0') || text.len() > 1024 {
            return Err("invalid server command".into());
        }
        if let Some(hltv) = &mut self.hltv
            && hltv.command(text)
        {
            return Ok(());
        }
        let mut message = vec![3];
        message.extend_from_slice(text.as_bytes());
        message.push(0);
        self.channel.queue(&message)?;
        Ok(())
    }

    /// Carries out what a key did to the weapon selection menu.
    pub fn weapon_menu(&mut self, press: crate::weapon_menu::Press) -> Result<(), Box<dyn Error>> {
        if let Some(sound) = press.sound {
            self.hud.queue_sound(sound);
        }
        match press.command {
            Some(command) => self.command(&command),
            None => Ok(()),
        }
    }

    /// Switch back to the previous weapon (`lastinv` / Q).
    pub fn last_inv(&mut self, player: &DemoPlayer) -> Result<(), Box<dyn Error>> {
        let owned = player
            .client()
            .client_data()
            .map_or(0, |data| data.i32("weapons") as u32);
        let current = self.weapon.unwrap_or(0);
        let Some(previous) = self.last_weapon.filter(|&id| id != current) else {
            return Ok(());
        };
        if owned & (1 << previous) == 0 {
            return Ok(());
        }
        let Some(weapon) = self.weapons.get(&previous) else {
            return Ok(());
        };
        let name = weapon.name.clone();
        self.command(&name)
    }

    fn weapon_list(&mut self, data: &[u8]) {
        if let Some((id, weapon)) = parse_weapon_list(data) {
            self.hud.register_weapon(id, &weapon);
            self.hud.set_weapon_meta(id, &weapon.name, weapon.ammo_type);
            self.weapons.insert(id, weapon);
        }
    }

    /// `menuselect N` for the active GoldSrc text menu, by the key pressed.
    pub fn menuselect(&mut self, digit: u8) -> Result<(), Box<dyn Error>> {
        if !self.hud.menu_accepts(digit) {
            return Ok(());
        }
        self.command(&menuselect_command(digit))?;
        // The menu goes away with the choice; the server sends the next one.
        self.hud.clear_menu();
        if digit != 0 && self.join == Join::Briefing {
            self.join = Join::TeamRequested;
        } else if digit != 0 && self.join == Join::TeamRequested {
            self.join = Join::ClassRequested;
        }
        Ok(())
    }

    /// Adds what the mouse moved under `+strafe` to the next command.
    pub fn strafe_by_mouse(&mut self, side: f32) {
        self.mouse_side += side;
    }

    /// Drain incoming packets, then send a command or an acknowledgement
    /// when the command-rate interval expires.
    pub fn poll(
        &mut self,
        player: &mut DemoPlayer,
        seconds: f32,
        mut input: Input,
    ) -> Result<(), Box<dyn Error>> {
        self.latched_buttons |= input.buttons;
        if input.impulse != 0 {
            self.latched_impulse = input.impulse;
        }
        self.hud
            .sync_language(&self.files, &self.settings.borrow().i18n);
        if self.stage == Stage::Joined {
            {
                let totals = self.channel.incoming_stats();
                let mut settings = self.settings.borrow_mut();
                let now = Instant::now();
                settings.net.frame(now, totals);
                if settings.get("net_auto") == "1" {
                    settings.net.auto(now, totals);
                }
            }
            let values = self.userinfo_values();
            for (index, ((key, _), value)) in USERINFO_KEYS.into_iter().zip(values).enumerate() {
                if self.userinfo[index] != value {
                    self.command(&format!("setinfo \"{key}\" \"{value}\""))?;
                    self.userinfo[index] = value;
                }
            }
        }
        let now = Instant::now();
        {
            let settings = self.settings.borrow();
            // The engine never interpolates less than one update.
            let wanted = settings
                .net_value("ex_interp")
                .max(1.0 / settings.net_value("cl_updaterate").max(1.0));
            // Eased, so that the players on screen do not jump.
            let step = now
                .duration_since(self.interp_at.unwrap_or(now))
                .as_secs_f32()
                * INTERP_SLEW;
            player.interp += (wanted - player.interp).clamp(-step, step);
            self.interp_at = Some(now);
        }
        // Protocol 248 servers send datagrams up to 16 KiB including the netchan header.
        let mut packet = [0u8; 17 * 1024];
        for _ in 0..128 {
            match self.socket.recv(&mut packet) {
                Ok(length) => {
                    let packet = &mut packet[..length];
                    if let Some(reply) = packet.strip_prefix(&CONNECTIONLESS) {
                        self.connectionless(reply)?;
                        self.received_at = now;
                    } else if self.stage != Stage::Challenge
                        && self.stage != Stage::Connect
                        && let Some(received) = self.channel.receive(packet)?
                    {
                        self.received_at = now;
                        let serial = self.data_serial;
                        let round_trip = self.round_trip(received.acknowledged, now);
                        if let Some(round_trip) = round_trip {
                            self.last_latency_ms = round_trip.as_millis().min(999) as u16;
                        }
                        let latency = self.last_latency_ms;
                        let chokes = player.client().choke_count;
                        let inbound = (received.message.len()
                            + received.assembled.as_ref().map_or(0, Vec::len))
                            as u16;
                        if self.net_samples.len() == 128 {
                            self.net_samples.pop_front();
                        }
                        self.net_samples.push_back((inbound, latency));
                        self.tick_net_rates(inbound, 0);
                        if let Some(recorder) = &mut self.recorder {
                            let origin = player
                                .client()
                                .client_data()
                                .map(|data| data.vec3("origin"))
                                .unwrap_or([0.0; 3]);
                            let angles = [input.angles.x, input.angles.y, input.angles.z];
                            let _ = recorder.write_message(
                                origin,
                                angles,
                                received.sequence,
                                &received.message,
                            );
                        }
                        self.message(player, &received.message, received.sequence, seconds)?;
                        if let Some(message) = received.assembled {
                            self.message(player, &message, received.sequence, seconds)?;
                        }
                        if self.stage == Stage::Joined {
                            self.settings.borrow_mut().net.packet(
                                now,
                                length,
                                round_trip,
                                player.client().choke_count != chokes,
                            );
                        }
                        if received.file_fragment && self.stage == Stage::Downloading {
                            self.download_progress = now;
                        }
                        if let Some(file) = received.download {
                            if self.stage == Stage::Downloading
                                && self
                                    .download_queue
                                    .front()
                                    .is_some_and(|name| name.eq_ignore_ascii_case(&file.name))
                            {
                                let name =
                                    self.download_queue.pop_front().expect("matched download");
                                self.files.save_download(&name, &file.bytes)?;
                                println!("LAN downloaded {name} ({} bytes)", file.bytes.len());
                                self.next_download(player)?;
                            } else if file.name.starts_with("!MD5") {
                                self.take_customization_download(&file.name, file.bytes);
                            }
                        }
                        if serial != self.data_serial
                            && let Some(data) = player.client().client_data()
                        {
                            self.snapshots.push((received.acknowledged, data.clone()));
                        }
                    }
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error)
                    if error.kind() == ErrorKind::ConnectionRefused
                        && matches!(self.stage, Stage::Challenge | Stage::Connect) =>
                {
                    break;
                }
                Err(error) => return Err(error.into()),
            }
        }
        self.poll_fastdl(player, now)?;
        if self.stage == Stage::Downloading
            && self.fastdl.is_none()
            && !self.download_queue.is_empty()
            && now.saturating_duration_since(self.download_progress) > TIMEOUT
        {
            return Err(format!("LAN download timed out for {}", self.download_queue[0]).into());
        }
        if now.duration_since(self.received_at) > TIMEOUT {
            if self.fastdl.is_some() {
                self.fastdl_reconnect = true;
            } else {
                return Err("LAN server timed out".into());
            }
        }

        let elapsed = self
            .sent_at
            .map_or(Duration::MAX, |at| now.duration_since(at));
        if matches!(self.stage, Stage::Challenge | Stage::Connect) {
            if elapsed >= Duration::from_secs(1) {
                let mut packet = CONNECTIONLESS.to_vec();
                packet.extend(&self.handshake);
                self.socket.send(&packet)?;
                self.sent_at = Some(now);
            }
            return Ok(());
        }
        let interval = {
            let settings = self.settings.borrow();
            let rate = if settings.net.probing() {
                crate::net_analyzer::PROBE_CMDRATE as f32
            } else {
                settings.net_value("cl_cmdrate")
            };
            Duration::from_secs_f32(1.0 / rate.clamp(10.0, 1000.0))
        };
        // A millisecond early is on time: frames do not land on the beat.
        if self.sent_at.is_some()
            && self
                .next_command
                .is_some_and(|due| now + Duration::from_millis(1) < due)
        {
            return Ok(());
        }
        self.next_command = Some((self.next_command.unwrap_or(now) + interval).max(now));
        let total = if self.sent_at.is_none() {
            interval.as_secs_f32() * 1000.0
        } else {
            elapsed.as_secs_f32() * 1000.0 + self.msec_carry
        };
        let msec = total.clamp(1.0, 100.0) as u8;
        self.msec_carry = (total - f32::from(msec)).clamp(0.0, 1.0);
        input.buttons |= std::mem::take(&mut self.latched_buttons);
        let speed = self.settings.borrow().number("cl_sidespeed").abs();
        let mouse_side = std::mem::take(&mut self.mouse_side);
        input.side = (input.side + mouse_side).clamp(-speed, speed);
        input.impulse = std::mem::take(&mut self.latched_impulse);
        let mut movement = Vec::new();
        if self.stage == Stage::Joined {
            if self.join == Join::Briefing && self.data_serial > 0 {
                // Dismiss the game DLL's briefing before selecting a team.
                input.buttons = if ((seconds * 8.0) as u32).is_multiple_of(2) {
                    button::JUMP
                } else {
                    0
                };
                input.forward = 0.0;
                input.side = 0.0;
            }
            if let Some(angle) = self.angle {
                input.angles = angle;
            }
            movement = self.movement(player, input, msec)?;
            if self.commands.len() == 256 {
                self.commands.pop_front();
            }
            self.commands
                .push_back((self.channel.outgoing_sequence(), input, msec));
            self.append_voice_transmit(&mut movement);
        }
        self.net_choke_samples = self.net_choke_samples.saturating_add(1);
        if self.channel.outgoing_backlog() {
            self.net_choke_hits = self.net_choke_hits.saturating_add(1);
        }
        // Soft decay so choke doesn't stick forever after a burst.
        if self.net_choke_samples >= 200 {
            self.net_choke_hits /= 2;
            self.net_choke_samples /= 2;
        }
        if self.sent_times.len() == SENT_TIMES {
            self.sent_times.pop_front();
        }
        self.sent_times
            .push_back((self.channel.outgoing_sequence(), now));
        let packet = self.channel.encode(&movement);
        self.last_out_bytes = packet.len().min(u16::MAX as usize) as u16;
        self.tick_net_rates(0, self.last_out_bytes);
        self.socket.send(&packet)?;
        self.sent_at = Some(now);
        Ok(())
    }

    fn connectionless(&mut self, reply: &[u8]) -> Result<(), Box<dyn Error>> {
        let text = String::from_utf8_lossy(reply);
        match (reply.first(), self.stage) {
            (Some(b'A'), Stage::Challenge) => {
                let challenge = crate::steam::Challenge::parse(&text).ok_or("missing challenge")?;
                self.vac_secure = challenge.secure;
                println!(
                    "Challenge received (auth {}, secure {})",
                    challenge.auth, challenge.secure
                );
                self.userinfo = self.userinfo_values();
                let [name, rate, updaterate, pw, autoswitch, autohelp, lw, lc] = &self.userinfo;
                let pw_field = if pw.is_empty() {
                    String::new()
                } else {
                    format!("\\_pw\\{pw}")
                };
                let password = self
                    .settings
                    .borrow()
                    .server_password(self.address)
                    .to_owned();
                self.sent_password = !password.is_empty();
                let password_field = if password.is_empty() {
                    String::new()
                } else {
                    format!("\\password\\{password}")
                };
                let mut custom = self.settings.borrow().userinfo().clone();
                custom.insert("_cl_autowepswitch".into(), autoswitch.clone());
                custom.insert("_ah".into(), autohelp.clone());
                custom.insert("cl_lw".into(), lw.clone());
                custom.insert("cl_lc".into(), lc.clone());
                let fields = userinfo_fields(&custom, 160);
                // The engine reads the number as a signed one; HLTV does not
                // take it back otherwise.
                self.handshake = format!(
                    "connect {} {} \"\\prot\\3\\unique\\-1\\raw\\steam\\cdkey\\00000000000000000000000000000000\" \"\\name\\{name}\\rate\\{rate}\\cl_updaterate\\{updaterate}{pw_field}{password_field}{fields}\"\n",
                    self.protocol, challenge.number as i32
                )
                .into_bytes();
                let ticket = if challenge.server_steam_id == 0 && !challenge.secure {
                    // Classic LAN / non-Steam challenge: 16 zero bytes, no Steam session.
                    vec![0; 16]
                } else {
                    match crate::steam::game_connection_ticket(
                        self.files.game_dir(),
                        self.address,
                        challenge.server_steam_id,
                        challenge.secure,
                    ) {
                        Ok(ticket) => {
                            self.steam_ticket = true;
                            // Kick the Steam auth state machine immediately.
                            crate::steam::run_callbacks();
                            println!("Steam ticket ready ({} bytes)", ticket.len());
                            ticket
                        }
                        // An id with no universe names no real server, as
                        // a LAN one behind Reunion answers: without Steam,
                        // join it as on a classic LAN. Never over the internet.
                        Err(error)
                            if !challenge.secure
                                && challenge.server_steam_id >> 56 == 0
                                && local_network(self.address) =>
                        {
                            println!("Joining without Steam: {error}");
                            vec![0; 16]
                        }
                        Err(error) => {
                            #[cfg(windows)]
                            let hint = "";
                            #[cfg(not(windows))]
                            let hint = " This server needs a Steam ticket and a 64-bit Steam API library: copy libsteam_api.so from any installed Steam game next to the RustClient executable, or set RUSTCLIENT_STEAM_API to its path.";
                            return Err(format!(
                                "Steam auth failed: {error}. Start the Steam client and stay logged in.{hint}"
                            )
                            .into());
                        }
                    }
                };
                self.handshake.extend(ticket);
                self.stage = Stage::Connect;
                self.sent_at = None;
            }
            (Some(b'B'), Stage::Connect) => {
                println!("Connection accepted");
                self.stage = Stage::ServerInfo;
                self.sent_at = None;
                self.command("new")?;
            }
            (Some(b'8' | b'9' | b'l'), Stage::Challenge | Stage::Connect) => {
                if self.steam_ticket {
                    crate::steam::terminate_connection(self.address);
                    self.steam_ticket = false;
                }
                // `8` is S2C_BADPASSWORD; some servers only say so in words.
                if reply.first() == Some(&b'8') || text.contains("BADPASSWORD") {
                    self.bad_password = Some(self.sent_password);
                    return Err("Connection rejected: bad server password".into());
                }
                // A server with more than 32 slots refuses protocol 48 and names 248: retry once.
                if self.protocol == protocol::client::PROTOCOL_VERSION
                    && text.contains(&protocol::client::EXTENDED_PROTOCOL_VERSION.to_string())
                {
                    println!("Server requires protocol 248, retrying");
                    self.protocol = protocol::client::EXTENDED_PROTOCOL_VERSION;
                    self.handshake = b"getchallenge steam\n".to_vec();
                    self.stage = Stage::Challenge;
                    self.sent_at = None;
                    return Ok(());
                }
                return Err(format!(
                    "Connection rejected: {}",
                    text[1..].trim_matches(char::from(0)).trim()
                )
                .into());
            }
            _ => {}
        }
        Ok(())
    }

    fn message(
        &mut self,
        player: &mut DemoPlayer,
        message: &[u8],
        sequence: i32,
        seconds: f32,
    ) -> Result<(), Box<dyn Error>> {
        for event in player.receive(message, sequence, seconds)? {
            match event {
                Event::ServerInfo if self.stage == Stage::ServerInfo => {
                    let server = player
                        .client()
                        .server
                        .as_ref()
                        .ok_or("missing server info")?;
                    let map = server.map.strip_prefix("maps/").unwrap_or(&server.map);
                    let name = map.strip_suffix(".bsp").unwrap_or(map);
                    // Public servers (e.g. IGRAI18) ship maps like `$2000$.bsp`.
                    if name.is_empty()
                        || name.contains('/')
                        || name.contains('\\')
                        || name.contains("..")
                        || !name
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || b"_-.%$".contains(&byte))
                    {
                        return Err(format!("invalid LAN map name {name:?}").into());
                    }
                    self.map_name = format!("maps/{name}.bsp");
                    self.map = self.files.find(&self.map_name);
                    self.spawn_count = Some(server.server_count);
                    self.command("sendres")?;
                    self.stage = Stage::Resources;
                    println!("LAN server info received on {name}");
                }
                Event::ServerInfo => {
                    let map = player
                        .client()
                        .server
                        .as_ref()
                        .map(|server| server.map.clone())
                        .unwrap_or_default();
                    println!("LAN map changed to {map} — reconnecting…");
                    self.needs_reconnect = true;
                    return Err("mapchange".into());
                }
                Event::Intermission => {
                    self.intermission.get_or_insert_with(Instant::now);
                }
                Event::ResourceRequest(count) if self.stage == Stage::Resources => {
                    self.spawn_count = Some(count);
                    self.resources_requested = true;
                }
                Event::ResourceLocation(url) => {
                    if let Some(normalized) = crate::fastdl::normalize_fastdl_url(&url) {
                        println!("LAN FastDL {normalized}");
                        self.download_url = Some(normalized);
                    } else {
                        println!("LAN FastDL ignored invalid URL: {url}");
                    }
                }
                Event::Resources if self.stage == Stage::Resources => {
                    if self.download_url.is_none() {
                        self.download_url = player
                            .client()
                            .download_url
                            .as_deref()
                            .and_then(crate::fastdl::normalize_fastdl_url);
                    }
                    self.begin_downloads(player)?;
                }
                Event::FileTransferFailed(name)
                    if self.stage == Stage::Downloading
                        && self
                            .download_queue
                            .front()
                            .is_some_and(|pending| pending.eq_ignore_ascii_case(&name)) =>
                {
                    if name.eq_ignore_ascii_case(&self.map_name) {
                        return Err(format!("LAN server refused map download for {name}").into());
                    }
                    println!("LAN server refused resource download for {name}");
                    self.download_queue.pop_front();
                    self.next_download(player)?;
                }
                Event::SignOn(number) if self.stage == Stage::Spawn => {
                    self.command("sendents")?;
                    self.stage = Stage::Joined;
                    println!("LAN sign-on {number} received, sent sendents");
                }
                Event::StuffText(text) => {
                    for line in text.lines() {
                        if let Some(name) = parse_upload_command(line) {
                            self.begin_upload(&name)?;
                        }
                    }
                    let actions = self.settings.borrow_mut().server_text(&text, self.address);
                    for action in actions {
                        match action {
                            ServerCommand::Forward(command) => self.command(&command)?,
                            ServerCommand::Connect(target) => {
                                self.redirect = Some(target);
                                self.needs_reconnect = true;
                                return Err("server redirect".into());
                            }
                            _ => {}
                        }
                    }
                }
                Event::RoomType(room) => self.room_type = room,
                Event::VoiceInit { codec, quality } => {
                    self.voice.init(codec, quality);
                }
                Event::VoiceData { player, data } => {
                    let voice_on = self.settings.borrow().get("voice_enable") != "0";
                    if voice_on && !self.voice.is_muted(player) {
                        self.voice.mark_talking(player);
                        // Scoreboard / BotVoice use 1-based slots; svc_voicedata is 0-based.
                        self.hud.mark_talking(player.saturating_add(1));
                        if let Some((samples, rate)) = self.voice.decode(player, &data) {
                            self.pending_voice.push((player, samples, rate));
                        }
                    }
                }
                Event::Customization {
                    player, kind, md5, ..
                } => {
                    // t_decal = 3. Peer logos arrive here after our upload.
                    if kind == 3
                        && let Some(md5) = md5
                    {
                        if self.spray.as_ref().is_some_and(|s| s.md5 == md5) {
                            // Our own logo echoed back — already local.
                        } else if let Some(bytes) = self
                            .peer_sprays
                            .values()
                            .find(|wad| md5::compute(wad).0 == md5)
                            .cloned()
                        {
                            self.peer_sprays.insert(player, bytes);
                        } else {
                            self.pending_custom.retain(|(p, _)| *p != player);
                            self.pending_custom.push((player, md5));
                        }
                    }
                }
                Event::CvarQuery { request, name } => self.cvar(request, &name)?,
                Event::Disconnect(reason) => {
                    self.steam_dropped = dropped_for_steam(&reason);
                    return Err(format!("LAN disconnected: {reason}").into());
                }
                Event::Print(text) => {
                    self.settings.borrow_mut().print(&text);
                    println!("LAN server: {}", text.trim());
                }
                Event::CenterPrint(text) => {
                    self.settings.borrow_mut().print(&text);
                    println!("LAN server: {}", text.trim());
                    self.hud.print(&text, true);
                }
                Event::TempEntity(te) => {
                    if let Some(text) = te.text {
                        self.hud.timed_text(text);
                    }
                }
                Event::DirectorMessage(message) => self.hud.director_text(message),
                Event::DirectorTarget(target) => {
                    if let Some(hltv) = &mut self.hltv
                        && self.hud.spec_auto_director
                    {
                        hltv.target = target;
                    }
                }
                Event::SetAngle(angles) => self.angle = Some(Vec3::from_array(angles)),
                Event::SetView(entity) => self.view_entity = Some(entity),
                Event::UserMessage { name, data } if name == "WeaponList" => {
                    self.weapon_list(&data)
                }
                Event::UserMessage { name, data } => {
                    // Automated LAN buy-check still auto-picks team/class.
                    let mut auto_menu = false;
                    if self.check_buy && name == "VGUIMenu" {
                        match data.first() {
                            Some(2) if self.join == Join::Briefing => {
                                self.command("jointeam 1")?;
                                self.join = Join::TeamRequested;
                                auto_menu = true;
                                println!("LAN requested Terrorist");
                            }
                            Some(26 | 27) if self.join != Join::ClassRequested => {
                                self.command("joinclass 1")?;
                                self.join = Join::ClassRequested;
                                auto_menu = true;
                                println!("LAN requested class 1");
                            }
                            _ => {}
                        }
                    }
                    self.hud.user_message(&name, &data, player.client());
                    while let Some(line) = self.hud.pending_console.pop_front() {
                        self.settings.borrow_mut().print(&line);
                    }
                    if auto_menu {
                        self.hud.clear_menu();
                    }
                    if name == "CurWeapon"
                        && let [1, id, ..] = data.as_slice()
                        && let Some(weapon) = self.weapons.get(id)
                    {
                        note_weapon(&mut self.weapon, &mut self.last_weapon, *id);
                        self.hud
                            .set_weapon_meta(*id, &weapon.name, weapon.ammo_type);
                    }
                    if name == "WeapPickup"
                        && self.settings.borrow().get("cl_autowepswitch") != "0"
                        && let Some(&id) = data.first()
                        && let Some(weapon) = self.weapons.get(&id)
                    {
                        let name = weapon.name.clone();
                        let current = self.weapon.unwrap_or(0);
                        if id != current {
                            let _ = self.command(&name);
                        }
                    }
                    if self.check_buy {
                        self.money = self.hud.money().max(0) as u32;
                        self.buy_zone = self.hud.buy_zone();
                        if self.buy_zone
                            && self.purchase_sent
                            && !self.purchase_retried
                            && !self.bought_ak
                        {
                            self.quick_buy_ak()?;
                            self.purchase_retried = true;
                            println!(
                                "LAN retried F3 purchase on buy-zone entry (money {})",
                                self.money
                            );
                        }
                        if name == "TextMsg" && self.purchase_sent {
                            if let Some(text) = data
                                .get(1..)
                                .and_then(|rest| rest.split(|&byte| byte == 0).next())
                                && text.starts_with(b"#")
                            {
                                println!("LAN server message: {}", String::from_utf8_lossy(text));
                            }
                        }
                    }
                }
                Event::ClientData => {
                    self.data_serial += 1;
                    if let Some(data) = player
                        .client()
                        .client_data()
                        .filter(|data| player_is_playable(data))
                    {
                        self.join = Join::ClassRequested;
                        if self.check_buy && !self.purchase_sent {
                            self.quick_buy_ak()?;
                            self.purchase_sent = true;
                            self.purchase_retried = self.buy_zone;
                            println!(
                                "LAN sent F3 purchase command ak47 on first playable clientdata (money {}, buy zone {})",
                                self.money, self.buy_zone
                            );
                        }
                        if self.purchase_sent
                            && !self.bought_ak
                            && (data.i32("m_iId") == 28 || data.i32("weapons") & (1 << 28) != 0)
                        {
                            self.bought_ak = true;
                            println!(
                                "LAN confirmed AK-47 from server clientdata (active weapon {}, model {}, weapons mask {:#010x})",
                                data.i32("m_iId"),
                                data.i32("viewmodel"),
                                data.i32("weapons")
                            );
                        }
                    }
                }
                Event::WeaponAnim { sequence, body } => {
                    self.weapon_anim = (sequence, body, player.client().time)
                }
                Event::PlaybackEvent {
                    index,
                    packet_index,
                    args,
                    ..
                } if player.is_local_weapon_event(index, packet_index, args.as_ref()) => {
                    self.shots += 1;
                }
                Event::ReliableEvent { index, args, .. }
                    if player.is_local_weapon_event(index, None, Some(&args)) =>
                {
                    self.shots += 1;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn begin_downloads(&mut self, player: &DemoPlayer) -> Result<(), Box<dyn Error>> {
        let mut items: Vec<crate::fastdl::FastDlItem> = Vec::new();
        let mut push_item = |files: &GameFiles, name: String, expected_size: u64| {
            if GameFiles::downloadable(&name)
                && files.find(&name).is_none()
                && !items
                    .iter()
                    .any(|queued| queued.name.eq_ignore_ascii_case(&name))
            {
                items.push(crate::fastdl::FastDlItem {
                    name,
                    expected_size,
                });
            }
        };

        if self.map.is_none() {
            let map_size = player
                .client()
                .resources
                .iter()
                .find(|r| r.name.eq_ignore_ascii_case(&self.map_name))
                .map_or(0, |r| u64::from(r.size));
            push_item(&self.files, self.map_name.clone(), map_size);
        }
        for resource in &player.client().resources {
            if let Some(name) = resource_download_name(resource) {
                push_item(&self.files, name, u64::from(resource.size));
            }
        }
        // Consistency runs at spawn; make sure those files are fetched even when
        // the resource kind would otherwise be skipped.
        for &index in &player.client().consistency {
            let Some(resource) = player.client().resources.get(index) else {
                continue;
            };
            if let Some(name) = resource_download_name(resource) {
                push_item(&self.files, name, u64::from(resource.size));
            }
        }

        if items.is_empty() {
            self.map = self.files.find(&self.map_name);
            self.spawn(player)?;
            return Ok(());
        }

        if let Some(url) = self.download_url.clone() {
            self.stage = Stage::Downloading;
            self.download_total = items.len();
            self.download_progress = Instant::now();
            self.fastdl = Some(crate::fastdl::FastDlManager::new(url, items));
            return Ok(());
        }

        for item in items {
            self.download_queue.push_back(item.name);
        }
        self.download_total = self.download_queue.len();
        self.next_download(player)
    }

    fn poll_fastdl(&mut self, player: &DemoPlayer, now: Instant) -> Result<(), Box<dyn Error>> {
        let Some(fastdl) = self.fastdl.as_mut() else {
            return Ok(());
        };
        let outcomes = fastdl.poll();
        let finished = fastdl.is_finished();
        for outcome in outcomes {
            self.download_progress = now;
            match outcome {
                crate::fastdl::FastDlOutcome::Downloaded { name, bytes } => {
                    self.files.save_download(&name, &bytes)?;
                    println!("LAN FastDL downloaded {name} ({} bytes)", bytes.len());
                }
                crate::fastdl::FastDlOutcome::Missing { name } => {
                    println!("LAN FastDL miss {name}");
                    // Optional resources that 404 on FastDL are skipped; only fall
                    // back to UDP dlfile for the BSP so we can still spawn.
                    if name.eq_ignore_ascii_case(&self.map_name) {
                        self.download_queue.push_back(name);
                    }
                }
                crate::fastdl::FastDlOutcome::Failed { name, reason } => {
                    println!("LAN FastDL failed {name}: {reason}");
                    if name.eq_ignore_ascii_case(&self.map_name) {
                        self.download_queue.push_back(name);
                    }
                }
            }
        }
        if finished {
            self.fastdl = None;
            if self.fastdl_reconnect {
                self.fastdl_reconnect = false;
                self.needs_reconnect = true;
                return Err("fastdl_retry".into());
            }
            self.download_total = self.download_queue.len();
            self.next_download(player)?;
        }
        Ok(())
    }

    fn next_download(&mut self, player: &DemoPlayer) -> Result<(), Box<dyn Error>> {
        while let Some(name) = self.download_queue.front().cloned() {
            if self.files.find(&name).is_some() {
                self.download_queue.pop_front();
                continue;
            }
            self.stage = Stage::Downloading;
            self.download_progress = Instant::now();
            println!("LAN requesting download {name}");
            self.command(&format!("dlfile \"{name}\""))?;
            return Ok(());
        }
        self.map = self.files.find(&self.map_name);
        self.spawn(player)?;
        Ok(())
    }

    fn spawn(&mut self, player: &DemoPlayer) -> Result<(), Box<dyn Error>> {
        let map = self
            .map
            .as_ref()
            .ok_or("resource list before server info")?;
        let bytes = std::fs::read(map)?;
        let map = Bsp::parse(&bytes)?;
        let count = self.spawn_count.ok_or("missing spawn count")?;
        let server = player
            .client()
            .server
            .as_ref()
            .ok_or("missing server info")?;
        let map_crc = crc32(map.checksum_lumps());
        let mut crc = server.map_checksum.to_le_bytes();
        Munge::ServerInfo.decode(&mut crc, u32::from(!server.player_number));
        let advertised = u32::from_le_bytes(crc);
        // GoldSrc and ReHLDS keep the BSP accumulator before CRC finalization.
        // Accept servers advertising the finalized CRC as well.
        if advertised != !map_crc && advertised != map_crc && advertised != 0 {
            return Err("local BSP checksum differs from the server map".into());
        }
        Munge::Channel.encode(&mut crc, (!count as u32) & 255);
        let (logo, color) = {
            let settings = self.settings.borrow();
            (
                settings.get("cl_logofile").to_owned(),
                settings.get("cl_logocolor").to_owned(),
            )
        };
        self.spray = crate::spray::package(&self.files, &logo, &color);
        let resources = crate::spray::resource_list(&self.files, &logo, &color);
        // A game server asks for these. An HLTV proxy does not, knows neither
        // message and would drop the `spawn` that follows in the same packet.
        let asked = self.resources_requested;
        if asked {
            self.channel.queue(&resources)?;
        }
        if asked && !player.client().consistency.is_empty() {
            let response = consistency_response(player.client(), &self.files, count)?;
            self.channel.queue(&response)?;
            println!(
                "LAN sent consistency data for {} resources",
                player.client().consistency.len()
            );
        }
        self.command(&format!("spawn {count} {}", i32::from_le_bytes(crc)))?;
        self.stage = Stage::Spawn;
        println!(
            "LAN received {} resources, sent spawn {count}",
            player.client().resources.len()
        );
        Ok(())
    }

    /// `CL_BeginUpload_f`: push the local spray onto the file fragment stream.
    fn begin_upload(&mut self, name: &str) -> Result<(), Box<dyn Error>> {
        let Some(spray) = &self.spray else {
            return Ok(());
        };
        if !name.eq_ignore_ascii_case(&spray.upload_name()) {
            println!("LAN ignoring upload request for {name}");
            return Ok(());
        }
        self.channel.queue_file(&spray.upload_name(), &spray.wad)?;
        println!(
            "LAN uploading spray {} ({} bytes)",
            spray.upload_name(),
            spray.wad.len()
        );
        Ok(())
    }

    fn take_customization_download(&mut self, name: &str, bytes: Vec<u8>) {
        let Some(hex) = name.strip_prefix("!MD5").filter(|h| h.len() == 32) else {
            return;
        };
        let mut md5 = [0u8; 16];
        for (i, slot) in md5.iter_mut().enumerate() {
            let Ok(value) = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16) else {
                return;
            };
            *slot = value;
        }
        if md5::compute(&bytes).0 != md5 {
            println!("LAN rejected spray download with MD5 mismatch");
            return;
        }
        // Players with the same logo wait for the same file.
        let wad: Arc<[u8]> = bytes.into();
        for (player, _) in self.pending_custom.extract_if(.., |(_, hash)| *hash == md5) {
            self.peer_sprays.insert(player, wad.clone());
            println!("LAN received peer spray for player {player}");
        }
    }

    /// The userinfo the server should have: the settings, or what the
    /// connection analyzer asks for while it runs.
    fn userinfo_values(&self) -> [String; 8] {
        let settings = self.settings.borrow();
        let mut values = USERINFO_KEYS.map(|(_, setting)| settings.get(setting).to_owned());
        values[1] = (settings.net_value("rate") as u32).to_string();
        values[2] = (settings.net_value("cl_updaterate") as u32).to_string();
        if settings.net.probing() {
            use crate::net_analyzer::{PROBE_RATE, PROBE_UPDATERATE};
            let rate = settings.number("rate") as u32;
            values[1] = rate.max(PROBE_RATE).to_string();
            values[2] = PROBE_UPDATERATE.to_string();
        }
        values
    }

    /// The time since the packet `acknowledged` left, the first time the
    /// server acknowledges it.
    fn round_trip(&mut self, acknowledged: u32, now: Instant) -> Option<Duration> {
        while let Some(&(sequence, sent)) = self.sent_times.front() {
            if sequence > acknowledged {
                break;
            }
            self.sent_times.pop_front();
            if sequence == acknowledged {
                return Some(now.saturating_duration_since(sent));
            }
        }
        None
    }

    /// Sends captured Opus PLC (or legacy Speex) voice frames in `clc_voicedata`
    /// while push-to-talk is held (and one final reset packet on release).
    fn append_voice_transmit(&mut self, datagram: &mut Vec<u8>) {
        let (voice_enable, tx_gain, input_dev) = {
            let settings = self.settings.borrow();
            let on = settings.get("voice_enable") != "0";
            let vol = settings.number("voice_volume").clamp(0.0, 1.0);
            let boost = if settings.get("voice_boost") == "1" {
                2.0
            } else {
                1.0
            };
            (on, vol * boost, settings.get("voice_input").to_owned())
        };
        if !voice_enable {
            return;
        }
        crate::voice::set_input_device(&input_dev);
        // Without Steam's decoder we are a Speex client to the server.
        let steam_id = crate::steam::current_steam_id().filter(|_| crate::steam::voice_ready());
        let Some(payload) = self.voice.take_transmit_packet(steam_id, tx_gain) else {
            return;
        };
        if payload.is_empty() || payload.len() > 4096 {
            return;
        }
        // GoldSrc: clc_voicedata (8), u16 LE size, payload — carried in the move datagram.
        datagram.push(8);
        datagram.extend((payload.len() as u16).to_le_bytes());
        datagram.extend(payload);
    }

    fn cvar(&mut self, request: Option<i32>, name: &str) -> Result<(), Box<dyn Error>> {
        let mut message = vec![if request.is_some() { 11 } else { 10 }];
        if let Some(request) = request {
            message.extend(request.to_le_bytes());
            message.extend(name.as_bytes());
            message.push(0);
        }
        let fields = USERINFO.split('\\').skip(1).collect::<Vec<_>>();
        let name = name.to_ascii_lowercase();
        let settings = self.settings.borrow();
        // The version decides the voice codec on ReVoice servers: one that
        // answers as the stock client gets Steam voice, which takes Steam to
        // decode; any other is taken for a Speex client and sends Speex.
        let value = if name == "sv_version"
            && crate::steam::voice_ready()
            && crate::voice::opus_available()
        {
            "1.1.2.7/Stdio,48,10211"
        } else if name == "_pw"
            || name == "password"
            || name.starts_with("rcon")
            || name.starts_with("ui_")
        {
            ""
        } else if !settings.get(&name).is_empty() {
            settings.get(&name)
        } else {
            fields
                .as_chunks::<2>()
                .0
                .iter()
                .find(|pair| pair[0].eq_ignore_ascii_case(&name))
                .map_or("Bad CVAR request", |pair| pair[1])
        };
        message.extend(value.as_bytes());
        message.push(0);
        self.channel.queue(&message)?;
        Ok(())
    }

    fn movement(
        &mut self,
        player: &DemoPlayer,
        input: Input,
        msec: u8,
    ) -> Result<Vec<u8>, Box<dyn Error>> {
        let table = player.client().table("usercmd_t")?;
        let mut current = Fields::default();
        current.set("msec", Value::Integer(i64::from(msec)));
        // What the server's lag compensation rewinds by.
        let lerp = (player.interp.min(0.1) * 1000.0).round() as i64;
        current.set("lerp_msec", Value::Integer(lerp));
        current.set("buttons", Value::Integer(i64::from(input.buttons)));
        current.set("forwardmove", Value::Float(input.forward));
        current.set("sidemove", Value::Float(input.side));
        current.set("viewangles[0]", Value::Float(input.angles.x));
        current.set("viewangles[1]", Value::Float(input.angles.y));
        if input.impulse != 0 {
            current.set("impulse", Value::Integer(i64::from(input.impulse)));
        }

        let mut writer = BitWriter::default();
        writer.bits(0, 8);
        writer.bits(self.backup.len() as u32, 8);
        writer.bits(1, 8);
        let zero = Fields::default();
        let mut from = &zero;
        for to in self.backup.iter().chain(std::iter::once(&current)) {
            table.write(&mut writer, from, to)?;
            writer.align();
            from = to;
        }
        if self.backup.len() == 2 {
            self.backup.remove(0);
        }
        self.backup.push(current);

        let mut payload = writer.into_bytes();
        let sequence = self.channel.outgoing_sequence();
        let checksum = move_checksum(&payload, sequence);
        Munge::Move.encode(&mut payload, sequence);
        let mut message = vec![2, u8::try_from(payload.len())?, checksum];
        message.extend(payload);
        Ok(message)
    }
}

fn resource_download_name(resource: &protocol::client::Resource) -> Option<String> {
    use protocol::client::ResourceKind;
    let name = match resource.kind {
        ResourceKind::Sound => format!("sound/{}", resource.name),
        ResourceKind::Model
        | ResourceKind::Skin
        | ResourceKind::Decal
        | ResourceKind::Generic
        | ResourceKind::EventScript
        | ResourceKind::World => resource.name.clone(),
        ResourceKind::Other(_) => {
            // Still fetch unknown kinds when the name looks like a game file.
            resource.name.clone()
        }
    };
    // GoldSrc advertises `../valve/…`; downloads and FastDL need the gamedir-relative form.
    // Paths with `..` also fail server-side IsSafeFileToDownload (extra dots from `..`).
    let name = GameFiles::local_resource_path(&name).unwrap_or(name);
    if !GameFiles::downloadable(&name) {
        return None;
    }
    // Anti-cheat / host binaries are consistency-checked, never FastDL targets.
    let extension = name.rsplit_once('.').map(|(_, extension)| extension)?;
    if matches!(
        extension.to_ascii_lowercase().as_str(),
        "dll" | "exe" | "so" | "dylib" | "bat" | "cmd" | "com" | "vbs"
    ) {
        return None;
    }
    Some(name)
}

/// `upload "!MD5…"` from `svc_stufftext` (`SV_CheckFile`).
fn parse_upload_command(line: &str) -> Option<String> {
    let rest = line.trim().strip_prefix("upload")?;
    let rest = rest.trim_start();
    let name = if let Some(quoted) = rest.strip_prefix('"') {
        quoted.split('"').next()?
    } else {
        rest.split_whitespace().next()?
    };
    (name.len() == 36 && name.starts_with("!MD5")).then(|| name.to_owned())
}

/// Reply using the installed game files and local model geometry.
fn consistency_response(
    client: &Client,
    files: &GameFiles,
    count: i32,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut writer = BitWriter::default();
    let mut missing = 0usize;
    for &index in &client.consistency {
        let resource = &client.resources[index];
        let name = resource.name.replace('\\', "/");
        let path = if resource.kind == ResourceKind::Sound {
            format!("sound/{name}")
        } else {
            name
        };
        writer.bits(1, 1);
        writer.bits(index as u32, 12);
        if let Some(mut rule) = resource.reserved {
            Munge::Move.decode(&mut rule, count as u32);
            let bounds = match rule[0] {
                3 if files.find(&path).is_none() => {
                    missing += 1;
                    [[-1.0; 3]; 2]
                }
                1..=3 => match crate::studio_models::read_model(files, &path) {
                    Ok(model) => model.consistency_bounds(),
                    Err(_) => {
                        missing += 1;
                        [[-1.0; 3]; 2]
                    }
                },
                _ => {
                    missing += 1;
                    [[-1.0; 3]; 2]
                }
            };
            for axis in bounds.into_iter().flatten() {
                writer.bits(axis.to_bits(), 32);
            }
        } else if let Some(path) = files.find(&path) {
            let digest = md5::compute(std::fs::read(path)?);
            for &byte in &digest.0[..4] {
                writer.bits(u32::from(byte), 8);
            }
        } else {
            // Same as a failed MD5_Hash_File on the stock client: send a zero
            // digest and let the server accept or kick (pfnInconsistentFile).
            missing += 1;
            writer.bits(0, 32);
        }
    }
    if missing > 0 {
        println!(
            "LAN consistency: {missing} of {} resources missing locally (empty digests)",
            client.consistency.len()
        );
    }
    writer.bits(0, 1);
    let mut payload = writer.into_bytes();
    Munge::Move.encode(&mut payload, count as u32);
    let mut message = vec![7];
    message.extend(u16::try_from(payload.len())?.to_le_bytes());
    message.extend(payload);
    Ok(message)
}

impl Drop for Live {
    fn drop(&mut self) {
        if !matches!(self.stage, Stage::Challenge | Stage::Connect) {
            // Without this the server keeps the player until `sv_timeout`, and
            // turns the account away if it joins again meanwhile. `drop` is
            // the game's command for throwing a weapon away. The packet is
            // unreliable, so it goes three times, as the stock client's does.
            for _ in 0..3 {
                let _ = self
                    .socket
                    .send(&self.channel.encode(b"\x03dropclient\n\0"));
            }
        }
        if self.steam_ticket {
            crate::steam::terminate_connection(self.address);
            self.steam_ticket = false;
        }
    }
}

/// The key 0 is the tenth item: the server drops `menuselect 0`, and what
/// opened the menu would never hear that it was closed.
fn menuselect_command(digit: u8) -> String {
    format!("menuselect {}", if digit == 0 { 10 } else { digit })
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_zero_key_chooses_the_tenth_item() {
        assert_eq!(super::menuselect_command(0), "menuselect 10");
        assert_eq!(super::menuselect_command(1), "menuselect 1");
    }

    #[test]
    fn the_last_weapon_is_the_one_held_before_this_one() {
        let (mut weapon, mut last) = (None, None);
        for id in [29, 17, 17] {
            super::note_weapon(&mut weapon, &mut last, id);
        }
        assert_eq!((weapon, last), (Some(17), Some(29)));
        super::note_weapon(&mut weapon, &mut last, 29);
        assert_eq!((weapon, last), (Some(29), Some(17)));
    }

    use super::*;
    use protocol::bits::BitReader;
    use protocol::delta::kind;

    const SERVER_INFO: u8 = 11;
    const DELTA_DESCRIPTION: u8 = 14;
    const SIGNON_NUM: u8 = 25;
    const RESOURCE_LIST: u8 = 43;
    const RESOURCE_REQUEST: u8 = 45;

    struct Fixture(PathBuf);

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_buy_list_is_one_command_of_words() {
        let text = "// first\nm4a1 // rifle\n\"ak47\"\nExtraCash\nprimammo\n";
        assert_eq!(buy_list(text), "m4a1 ak47 primammo");
    }

    #[test]
    fn setinfo_keys_join_the_connection_userinfo() {
        let custom = BTreeMap::from([
            ("model".to_owned(), "vip".to_owned()),
            ("_cfg".to_owned(), "1".to_owned()),
        ]);
        let fields = userinfo_fields(&custom, 160);
        assert!(fields.contains("\\model\\vip") && fields.ends_with("\\_cfg\\1"));
        assert_eq!(fields.matches("\\model\\").count(), 1);
    }

    #[test]
    fn sends_the_password_and_reports_its_refusal() -> Result<(), Box<dyn Error>> {
        let server = UdpSocket::bind("127.0.0.1:0")?;
        server.set_read_timeout(Some(Duration::from_secs(1)))?;
        let settings = SettingsClient::default();
        settings
            .borrow_mut()
            .set_server_password(server.local_addr()?, "two words");
        let mut live = Live::connect(
            server.local_addr()?,
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-password/cstrike")),
            settings,
        )?;
        let mut player = DemoPlayer::live();
        let mut buf = [0; 2048];
        let recv = |buf: &mut [u8]| -> std::io::Result<(usize, SocketAddr)> {
            loop {
                let (size, from) = server.recv_from(buf)?;
                if !buf[..size].starts_with(b"\xff\xff\xff\xffTSource Engine Query") {
                    return Ok((size, from));
                }
            }
        };
        live.poll(&mut player, 0.0, Input::default())?;
        server.connect(recv(&mut buf)?.1)?;
        server.send(b"\xff\xff\xff\xffA00000000 123 3 0 0\n")?;
        live.poll(&mut player, 0.0, Input::default())?;
        let size = recv(&mut buf)?.0;
        assert!(String::from_utf8_lossy(&buf[..size]).contains("\\password\\two words\\"));
        server.send(b"\xff\xff\xff\xff8BADPASSWORD\0")?;
        assert!(live.poll(&mut player, 0.0, Input::default()).is_err());
        assert_eq!(live.bad_password(), Some(true));
        Ok(())
    }

    #[test]
    fn only_local_addresses_count_as_the_local_network() {
        for (address, local) in [
            ("127.0.0.1:27015", true),
            ("192.168.1.5:27015", true),
            ("10.0.0.2:27015", true),
            ("172.20.0.3:27015", true),
            ("[::1]:27015", true),
            ("[::ffff:8.8.8.8]:27015", false),
            ("8.8.8.8:27015", false),
            ("172.32.0.1:27015", false),
        ] {
            assert_eq!(local_network(address.parse().unwrap()), local, "{address}");
        }
    }

    #[test]
    fn signs_on_and_sends_a_checked_move_over_udp() -> Result<(), Box<dyn Error>> {
        let fixture =
            Fixture(std::env::temp_dir().join(format!("rustclient-lan-{}", std::process::id())));
        std::fs::create_dir_all(fixture.0.join("maps"))?;
        let mut map = 30u32.to_le_bytes().to_vec();
        map.resize(124, 0);
        std::fs::write(fixture.0.join("maps/test.bsp"), &map)?;

        let server = UdpSocket::bind("127.0.0.1:0")?;
        server.set_read_timeout(Some(Duration::from_secs(1)))?;
        let mut live = Live::connect(
            server.local_addr()?,
            GameFiles::for_game_dir(&fixture.0),
            Default::default(),
        )?;
        let mut player = DemoPlayer::live();
        let input = Input {
            angles: Vec3::new(-45.0, 90.0, 0.0),
            forward: 400.0,
            buttons: button::ATTACK,
            side: 0.0,
            impulse: 0,
        };
        let mut buf = [0; 2048];
        let mut server_channel = Channel::default();

        let recv = |buf: &mut [u8]| -> std::io::Result<(usize, SocketAddr)> {
            loop {
                let (size, from) = server.recv_from(buf)?;
                // Live also asks the server for its hostname (A2S_INFO); skip those.
                if !buf[..size].starts_with(b"\xff\xff\xff\xffTSource Engine Query") {
                    return Ok((size, from));
                }
            }
        };
        live.poll(&mut player, 0.0, input)?;
        let (size, address) = recv(&mut buf)?;
        assert_eq!(&buf[..size], b"\xff\xff\xff\xffgetchallenge steam\n");
        server.connect(address)?;
        server.send(b"\xff\xff\xff\xffA00000000 123 3 0 0\n")?;
        live.poll(&mut player, 0.0, input)?;
        let size = recv(&mut buf)?.0;
        assert_eq!(
            buf[..size].split(|&byte| byte == b'\n').nth(1).unwrap(),
            [0; 16]
        );

        server.send(b"\xff\xff\xff\xffB 1\0")?;
        let mut exchange = |live: &mut Live,
                            player: &mut DemoPlayer,
                            server_channel: &mut Channel|
         -> Result<_, Box<dyn Error>> {
            live.sent_at = None;
            live.poll(player, 0.1, input)?;
            let size = recv(&mut buf)?.0;
            Ok(server_channel.receive(&mut buf[..size])?.unwrap())
        };
        assert!(
            exchange(&mut live, &mut player, &mut server_channel)?
                .message
                .starts_with(b"\x03new\0")
        );

        let mut info = vec![SERVER_INFO];
        info.extend(48i32.to_le_bytes());
        info.extend(4i32.to_le_bytes());
        let mut checksum = [255; 4];
        Munge::ServerInfo.encode(&mut checksum, 255);
        info.extend(checksum);
        info.extend([0; 16]);
        info.extend([4, 0, 1]);
        info.extend(b"cstrike\0Test server\0maps/test.bsp\0\0\0");
        server.send(&make_server_packet(&mut server_channel, &info)?)?;
        assert!(
            exchange(&mut live, &mut player, &mut server_channel)?
                .message
                .starts_with(b"\x03sendres\0")
        );

        let mut resources = vec![RESOURCE_REQUEST];
        resources.extend(4i32.to_le_bytes());
        resources.extend(0i32.to_le_bytes());
        resources.extend([RESOURCE_LIST, 0, 0]);
        server.send(&make_server_packet(&mut server_channel, &resources)?)?;
        let spawn = exchange(&mut live, &mut player, &mut server_channel)?.message;
        let mut crc = [255; 4];
        Munge::Channel.encode(&mut crc, 251);
        let expected = format!("\x05\0\0\x03spawn 4 {}\0", i32::from_le_bytes(crc));
        assert!(spawn.starts_with(expected.as_bytes()));

        let mut signon = vec![DELTA_DESCRIPTION];
        let mut description = BitWriter::default();
        for byte in b"usercmd_t\0" {
            description.bits(u32::from(*byte), 8);
        }
        let fields = [
            ("msec", kind::BYTE, 8),
            ("forwardmove", kind::FLOAT | kind::SIGNED, 12),
            ("buttons", kind::SHORT, 16),
            ("viewangles[0]", kind::ANGLE, 16),
            ("viewangles[1]", kind::ANGLE, 16),
        ];
        description.bits(fields.len() as u32, 16);
        for (name, kind, bits) in fields {
            description.bits(1, 3);
            description.bits(0b0111_0011, 8);
            description.bits(kind, 32);
            for byte in name.bytes().chain([0]) {
                description.bits(u32::from(byte), 8);
            }
            description.bits(bits, 8);
            description.bits(4000, 32);
            description.bits(4000, 32);
        }
        signon.extend(description.into_bytes());
        signon.extend([SIGNON_NUM, 1]);
        server.send(&make_server_packet(&mut server_channel, &signon)?)?;
        let received = exchange(&mut live, &mut player, &mut server_channel)?;
        let prefix = b"\x03sendents\0";
        assert!(received.message.starts_with(prefix));
        assert_eq!(live.map().unwrap(), fixture.0.join("maps/test.bsp"));
        let movement = &received.message[prefix.len()..];
        assert_eq!(movement[0], 2);
        let mut plain = movement[3..3 + usize::from(movement[1])].to_vec();
        Munge::Move.decode(&mut plain, received.sequence as u32);
        assert_eq!(move_checksum(&plain, received.sequence as u32), movement[2]);

        let mut reader = BitReader::new(&plain);
        assert_eq!(reader.bytes(3)?, [0, 0, 1]);
        let mut fields = Fields::default();
        player
            .client()
            .table("usercmd_t")?
            .read(&mut reader, &mut fields, 0.0)?;
        assert_eq!(fields.f32("forwardmove"), 400.0);
        assert_eq!(fields.i32("buttons"), i32::from(button::ATTACK));
        assert_eq!(fields.vec3("viewangles"), [315.0, 90.0, 0.0]);

        // Leaving tells the server, or it would wait for the timeout.
        drop(live);
        let size = recv(&mut buf)?.0;
        let leaving = server_channel.receive(&mut buf[..size])?.unwrap().message;
        assert!(
            leaving
                .windows(13)
                .any(|window| window == b"\x03dropclient\n\0")
        );
        Ok(())
    }

    fn make_server_packet(
        channel: &mut Channel,
        message: &[u8],
    ) -> Result<Vec<u8>, protocol::ProtocolError> {
        channel.queue(message)?;
        Ok(channel.encode(&[]))
    }

    #[test]
    fn only_a_broken_steam_connection_is_worth_coming_back_after() {
        assert!(dropped_for_steam("Unable to connect to Steam\n"));
        assert!(!dropped_for_steam("You have been banned from this server"));
        assert!(!dropped_for_steam("Kicked by Console"));
    }

    #[test]
    fn fastdl_encodes_dollar_map_names() {
        assert_eq!(
            crate::fastdl::fastdl_encode_path("maps/$2000$.bsp"),
            "maps/%242000%24.bsp"
        );
    }
}
