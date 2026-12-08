//! A live session, from the connectionless challenge to regular player commands.

use std::collections::BTreeMap;
use std::error::Error;
use std::io::{ErrorKind, Read};
use std::net::{SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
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
const USERINFO: &str = r"\model\gsg9\topcolor\0\bottomcolor\0\cl_updaterate\60\cl_lw\0\cl_lc\0\cl_dlmax\512\_vgui_menus\0\_ah\0";
const TIMEOUT: Duration = Duration::from_secs(15);
const COMMAND_INTERVAL: Duration = Duration::from_millis(16);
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

#[derive(Default)]
pub struct Loading {
    pub label: String,
    pub fraction: f32,
}

struct WeaponSlot {
    name: String,
    slot: u8,
    position: u8,
    ammo_type: Option<u8>,
}

pub struct Live {
    settings: SettingsClient,
    userinfo: [String; 3],
    address: SocketAddr,
    socket: UdpSocket,
    channel: Channel,
    stage: Stage,
    handshake: Vec<u8>,
    /// Set once a Steam ticket was attached to the connect packet.
    steam_ticket: bool,
    received_at: Instant,
    sent_at: Option<Instant>,
    pub files: GameFiles,
    map: Option<PathBuf>,
    pub map_name: String,
    download_total: usize,
    download_queue: std::collections::VecDeque<String>,
    download_progress: Instant,
    /// FastDL base URL from `svc_resourcelocation`.
    download_url: Option<String>,
    spawn_count: Option<i32>,
    join: Join,
    backup: Vec<Fields>,
    weapons: BTreeMap<u8, WeaponSlot>,
    /// Previous weapon id for `lastinv` / Q.
    last_weapon: Option<u8>,
    /// `svc_setview` entity, when the server overrides the camera target.
    pub view_entity: Option<u16>,
    pub hud: LiveHud,
    pub angle: Option<Vec3>,
    pub data_serial: u64,
    pub shots: usize,
    pub snapshots: Vec<(u32, Fields)>,
    pub commands: std::collections::VecDeque<(u32, Input, u8)>,
    check_buy: bool,
    purchase_sent: bool,
    purchase_retried: bool,
    money: u32,
    buy_zone: bool,
    pub bought_ak: bool,
    pub weapon_anim: (u8, u8, f32),
    /// Set when the server sends a mid-session `ServerInfo` (map change).
    needs_reconnect: bool,
    /// Local spray WAD ready for `upload "!MD5…"`.
    spray: Option<crate::spray::SprayPackage>,
    /// Peer customizations waiting for a `!MD5…` file transfer: (player, md5).
    pending_custom: Vec<(u8, [u8; 16])>,
    /// Received peer spray WADs keyed by player slot (0-based).
    pub peer_sprays: BTreeMap<u8, Vec<u8>>,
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
    /// Updates received in the current second (cl_updaterate feel).
    net_updates_window: u32,
    pub net_updaterate: f32,
    /// Frames where outgoing backlog was seen (choke feel).
    net_choke_hits: u32,
    net_choke_samples: u32,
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
        Ok(Self {
            settings,
            userinfo: Default::default(),
            address,
            socket,
            channel: Channel::default(),
            stage: Stage::Challenge,
            handshake: b"getchallenge steam\n".to_vec(),
            steam_ticket: false,
            received_at: Instant::now(),
            sent_at: None,
            hud: LiveHud::new(&files),
            files,
            map: None,
            map_name: String::new(),
            download_total: 0,
            download_queue: std::collections::VecDeque::new(),
            download_progress: Instant::now(),
            download_url: None,
            spawn_count: None,
            join: Join::Briefing,
            backup: Vec::new(),
            weapons: BTreeMap::new(),
            last_weapon: None,
            view_entity: None,
            angle: None,
            data_serial: 0,
            shots: 0,
            snapshots: Vec::new(),
            commands: std::collections::VecDeque::new(),
            check_buy: false,
            purchase_sent: false,
            purchase_retried: false,
            money: 0,
            buy_zone: false,
            bought_ak: false,
            weapon_anim: (0, 0, 0.0),
            needs_reconnect: false,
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
        let loss = self.net_loss_pct();
        let choke = self.net_choke_pct();
        let last_in = self.net_samples.back().map(|(b, _)| *b).unwrap_or(0);
        self.hud.net_graph_mode = mode;
        self.hud.net_graph = self.net_samples.iter().copied().collect();
        self.hud.net_latency_ms = self.last_latency_ms;
        self.hud.net_fps = fps;
        self.hud.net_in_bytes = last_in;
        self.hud.net_out_bytes = self.last_out_bytes;
        self.hud.net_in_kbs = self.net_in_kbs;
        self.hud.net_out_kbs = self.net_out_kbs;
        self.hud.net_updaterate = self.net_updaterate;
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

    pub fn needs_reconnect(&self) -> bool {
        self.needs_reconnect
    }

    pub fn connected(&self) -> bool {
        !matches!(self.stage, Stage::Challenge | Stage::Connect)
    }

    pub fn loading(&self) -> Loading {
        let (label, fraction) = match self.stage {
            Stage::Challenge => ("Connecting to server…".into(), 0.05),
            Stage::Connect => ("Negotiating connection…".into(), 0.15),
            Stage::ServerInfo => ("Receiving server information…".into(), 0.25),
            Stage::Resources => ("Checking resources…".into(), 0.35),
            Stage::Downloading => {
                let done = self
                    .download_total
                    .saturating_sub(self.download_queue.len());
                let fraction = 0.4 + 0.4 * done as f32 / self.download_total.max(1) as f32;
                let label = self.download_queue.front().map_or_else(
                    || "Downloading resources…".into(),
                    |name| format!("Downloading {name} ({}/{})", done + 1, self.download_total),
                );
                (label, fraction)
            }
            Stage::Spawn => ("Waiting for server sign-on…".into(), 0.85),
            Stage::Joined => ("Loading map…".into(), 0.95),
        };
        Loading { label, fraction }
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

    pub fn command(&mut self, text: &str) -> Result<(), Box<dyn Error>> {
        if text.contains('\0') || text.len() > 1024 {
            return Err("invalid server command".into());
        }
        if text.eq_ignore_ascii_case("nightvision") {
            self.hud.toggle_nightvision();
        }

        let mut message = vec![3];
        message.extend_from_slice(text.as_bytes());
        message.push(0);
        self.channel.queue(&message)?;
        Ok(())
    }

    /// Resolve the HUD slot to an owned weapon's server command.
    pub fn select_slot(&mut self, slot: u8, player: &DemoPlayer) -> Result<(), Box<dyn Error>> {
        let owned = player
            .client()
            .client_data()
            .map_or(0, |data| data.i32("weapons") as u32);
        let current = player
            .client()
            .client_data()
            .map_or(0, |data| data.i32("m_iId") as u8);
        let order = |(&id, weapon): (&u8, &WeaponSlot)| (weapon.position, id);
        let active = self
            .weapons
            .get(&current)
            .filter(|weapon| weapon.slot == slot)
            .map(|weapon| (weapon.position, current));
        let available = || {
            self.weapons
                .iter()
                .filter(|&(id, weapon)| weapon.slot == slot && owned & (1 << id) != 0)
        };
        let weapon = available()
            .filter(|&entry| active.is_none_or(|active| order(entry) > active))
            .min_by_key(|&entry| order(entry))
            .or_else(|| available().min_by_key(|&entry| order(entry)));
        if let Some((&id, weapon)) = weapon {
            if id != current {
                self.last_weapon = Some(current);
            }
            self.command(&weapon.name.clone())
        } else {
            self.command(&format!("slot{}", slot + 1))
        }
    }

    /// Cycle owned weapons (`invnext` / `invprev`).
    pub fn cycle_weapon(&mut self, player: &DemoPlayer, next: bool) -> Result<(), Box<dyn Error>> {
        let owned = player
            .client()
            .client_data()
            .map_or(0, |data| data.i32("weapons") as u32);
        let current = player
            .client()
            .client_data()
            .map_or(0, |data| data.i32("m_iId") as u8);
        let mut order: Vec<(u8, u8, u8)> = self
            .weapons
            .iter()
            .filter(|&(id, _)| owned & (1 << id) != 0)
            .map(|(&id, weapon)| (weapon.slot, weapon.position, id))
            .collect();
        order.sort_unstable();
        if order.is_empty() {
            return Ok(());
        }
        let index = order
            .iter()
            .position(|&(_, _, id)| id == current)
            .unwrap_or(0);
        let pick = if next {
            (index + 1) % order.len()
        } else {
            index.checked_sub(1).unwrap_or(order.len() - 1)
        };
        let id = order[pick].2;
        if id == current {
            return Ok(());
        }
        let Some(weapon) = self.weapons.get(&id) else {
            return Ok(());
        };
        let name = weapon.name.clone();
        self.last_weapon = Some(current);
        self.command(&name)
    }

    /// Switch back to the previous weapon (`lastinv` / Q).
    pub fn last_inv(&mut self, player: &DemoPlayer) -> Result<(), Box<dyn Error>> {
        let owned = player
            .client()
            .client_data()
            .map_or(0, |data| data.i32("weapons") as u32);
        let current = player
            .client()
            .client_data()
            .map_or(0, |data| data.i32("m_iId") as u8);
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
        self.last_weapon = Some(current);
        self.command(&name)
    }

    fn weapon_list(&mut self, data: &[u8]) {
        let Some(end) = data.iter().position(|&byte| byte == 0) else {
            return;
        };
        let [ammo1, _, _, _, slot, position, id, _] = data[end + 1..] else {
            return;
        };
        let name = &data[..end];
        if id < 32
            && name.starts_with(b"weapon_")
            && name
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        {
            let ammo_type = (ammo1 != 0xFF).then_some(ammo1);
            let weapon_name = String::from_utf8_lossy(name).into_owned();
            self.hud.set_weapon_meta(id, &weapon_name, ammo_type);
            self.weapons.insert(
                id,
                WeaponSlot {
                    name: weapon_name,
                    slot,
                    position,
                    ammo_type,
                },
            );
        }
    }

    /// `menuselect N` for the active GoldSrc text menu.
    pub fn menuselect(&mut self, digit: u8) -> Result<(), Box<dyn Error>> {
        if !self.hud.menu_accepts(digit) {
            return Ok(());
        }
        self.command(&format!("menuselect {digit}"))?;
        if digit == 0 {
            self.hud.clear_menu();
        } else if self.join == Join::Briefing {
            self.join = Join::TeamRequested;
        } else if self.join == Join::TeamRequested {
            self.join = Join::ClassRequested;
        }
        Ok(())
    }

    /// Drain incoming packets, then send a command or an acknowledgement
    /// when the command-rate interval expires.
    pub fn poll(
        &mut self,
        player: &mut DemoPlayer,
        seconds: f32,
        mut input: Input,
    ) -> Result<(), Box<dyn Error>> {
        if self.stage == Stage::Joined {
            let values = self.userinfo_values();
            for (index, (key, value)) in ["name", "rate", "_pw"].into_iter().zip(values).enumerate()
            {
                if self.userinfo[index] != value {
                    self.command(&format!("setinfo \"{key}\" \"{value}\""))?;
                    self.userinfo[index] = value;
                }
            }
        }
        let now = Instant::now();
        let mut packet = [0u8; 8192];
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
                        let latency = now
                            .saturating_duration_since(self.sent_at.unwrap_or(now))
                            .as_millis()
                            .min(999) as u16;
                        self.last_latency_ms = latency;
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
        if self.stage == Stage::Downloading
            && now.saturating_duration_since(self.download_progress) > TIMEOUT
        {
            return Err(format!("LAN download timed out for {}", self.download_queue[0]).into());
        }
        if now.duration_since(self.received_at) > TIMEOUT {
            return Err("LAN server timed out".into());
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
        if elapsed < COMMAND_INTERVAL {
            return Ok(());
        }
        let msec = if self.sent_at.is_none() {
            COMMAND_INTERVAL.as_millis() as u8
        } else {
            elapsed.as_millis().clamp(1, 100) as u8
        };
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
                println!(
                    "Challenge received (auth {}, secure {})",
                    challenge.auth, challenge.secure
                );
                self.userinfo = self.userinfo_values();
                let [name, rate, pw] = &self.userinfo;
                let pw_field = if pw.is_empty() {
                    String::new()
                } else {
                    format!("\\_pw\\{pw}")
                };
                self.handshake = format!(
                    "connect 48 {} \"\\prot\\3\\unique\\-1\\raw\\steam\\cdkey\\00000000000000000000000000000000\" \"\\name\\{name}\\rate\\{rate}{pw_field}{USERINFO}\"\n",
                    challenge.number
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
                            println!("Steam ticket ready ({} bytes)", ticket.len());
                            ticket
                        }
                        Err(error) => {
                            return Err(format!(
                                "Steam auth failed: {error}. Start the Steam client, stay logged in, and ensure a 64-bit libsteam_api.so is findable (or set RUSTCLIENT_STEAM_API)."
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
            (Some(b'9' | b'l'), Stage::Challenge | Stage::Connect) => {
                if self.steam_ticket {
                    crate::steam::terminate_connection(self.address);
                    self.steam_ticket = false;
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
                Event::ResourceRequest(count) if self.stage == Stage::Resources => {
                    self.spawn_count = Some(count)
                }
                Event::ResourceLocation(url) => {
                    let url = normalize_download_url(&url);
                    println!("LAN FastDL {url}");
                    self.download_url = Some(url);
                }
                Event::Resources if self.stage == Stage::Resources => {
                    if self.download_url.is_none() {
                        self.download_url = player.client().download_url.clone();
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
                    let commands = self.settings.borrow_mut().server_text(&text);
                    for command in commands {
                        self.command(&command)?;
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
                        if let Some((samples, rate)) = self.voice.decode_pcm(&data) {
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
                    return Err(format!("LAN disconnected: {reason}").into());
                }
                Event::Print(text) => {
                    self.settings.borrow_mut().print(&text);
                    println!("LAN server: {}", text.trim());
                    self.hud.print(&text, false);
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
                Event::SetAngle(angles) => self.angle = Some(Vec3::from_array(angles)),
                Event::SetView(entity) => self.view_entity = Some(entity),
                Event::UserMessage { name, data } if name == "WeaponList" => {
                    self.weapon_list(&data)
                }
                Event::UserMessage { name, data } => {
                    // Automated LAN buy-check still auto-picks team/class.
                    let mut auto_menu = false;
                    if self.check_buy && name == "ShowMenu" {
                        match data.get(4..) {
                            Some(b"#Team_Select\0" | b"#Team_Select_Spect\0")
                                if self.join == Join::Briefing =>
                            {
                                self.command("jointeam 1")?;
                                self.join = Join::TeamRequested;
                                auto_menu = true;
                                println!("LAN requested Terrorist");
                            }
                            Some(b"#CT_Select\0" | b"#Terrorist_Select\0")
                                if self.join != Join::ClassRequested =>
                            {
                                self.command("joinclass 1")?;
                                self.join = Join::ClassRequested;
                                auto_menu = true;
                                println!("LAN requested class 1");
                            }
                            _ => {}
                        }
                    }
                    self.hud.user_message(&name, &data, player.client());
                    if auto_menu {
                        self.hud.clear_menu();
                    }
                    if name == "CurWeapon"
                        && let [1, id, ..] = data.as_slice()
                        && let Some(weapon) = self.weapons.get(id)
                    {
                        self.hud
                            .set_weapon_meta(*id, &weapon.name, weapon.ammo_type);
                    }
                    if name == "WeapPickup"
                        && self.settings.borrow().get("cl_autowepswitch") != "0"
                        && let Some(&id) = data.first()
                        && let Some(weapon) = self.weapons.get(&id)
                    {
                        let name = weapon.name.clone();
                        let current = player
                            .client()
                            .client_data()
                            .map_or(0, |data| data.i32("m_iId") as u8);
                        if id != current {
                            self.last_weapon = Some(current);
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
        if self.map.is_none() {
            self.queue_download(self.map_name.clone());
        }
        for resource in &player.client().resources {
            if let Some(name) = resource_download_name(resource) {
                self.queue_download(name);
            }
        }
        // Consistency runs at spawn; make sure those files are fetched even when
        // the resource kind would otherwise be skipped.
        for &index in &player.client().consistency {
            let Some(resource) = player.client().resources.get(index) else {
                continue;
            };
            if let Some(name) = resource_download_name(resource) {
                self.queue_download(name);
            }
        }
        self.download_total = self.download_queue.len();
        self.next_download(player)
    }

    fn queue_download(&mut self, name: String) {
        if GameFiles::downloadable(&name)
            && self.files.find(&name).is_none()
            && !self
                .download_queue
                .iter()
                .any(|queued| queued.eq_ignore_ascii_case(&name))
        {
            self.download_queue.push_back(name);
        }
    }

    fn next_download(&mut self, player: &DemoPlayer) -> Result<(), Box<dyn Error>> {
        while let Some(name) = self.download_queue.front().cloned() {
            if self.files.find(&name).is_some() {
                self.download_queue.pop_front();
                continue;
            }
            self.stage = Stage::Downloading;
            self.download_progress = Instant::now();
            if let Some(url) = self.download_url.clone() {
                if let Some(bytes) = fastdl_fetch(&url, &name)? {
                    self.download_queue.pop_front();
                    self.files.save_download(&name, &bytes)?;
                    println!("LAN FastDL downloaded {name} ({} bytes)", bytes.len());
                    continue;
                }
                // FastDL 404: skip optional resources. Consistency will send an
                // empty digest (stock MD5_Hash_File miss). Keep trying dlfile
                // only for the BSP — without it we cannot spawn.
                if !name.eq_ignore_ascii_case(&self.map_name) {
                    self.download_queue.pop_front();
                    continue;
                }
            }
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
        self.channel.queue(&resources)?;
        if !player.client().consistency.is_empty() {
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
        if let Some(index) = self
            .pending_custom
            .iter()
            .position(|(_, hash)| *hash == md5)
        {
            let (player, _) = self.pending_custom.remove(index);
            self.peer_sprays.insert(player, bytes);
            println!("LAN received peer spray for player {player}");
        }
    }

    fn userinfo_values(&self) -> [String; 3] {
        let settings = self.settings.borrow();
        ["name", "rate", "_pw"].map(|key| settings.get(key).to_owned())
    }

    /// Best-effort `clc_voicedata` while push-to-talk is held (silence stub;
    /// Speex encode still needs a native codec).
    fn append_voice_transmit(&self, datagram: &mut Vec<u8>) {
        if !self.voice.transmitting() {
            return;
        }
        if self.settings.borrow().get("voice_enable") == "0" {
            return;
        }
        // GoldSrc: clc_voicedata (8), i16 size, payload — carried in the move datagram.
        let payload = [0u8; 8];
        datagram.push(8);
        datagram.extend((payload.len() as i16).to_le_bytes());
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
        let value = if name == "_pw" {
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

fn normalize_download_url(url: &str) -> String {
    let url = url.trim();
    if url.ends_with('/') {
        url.to_string()
    } else {
        format!("{url}/")
    }
}

/// Encode a gamedir-relative path for FastDL (`$2000$.bsp` → `%242000%24.bsp`).
fn fastdl_encode_path(path: &str) -> String {
    path.split('/')
        .map(|part| {
            let mut out = String::with_capacity(part.len());
            for byte in part.bytes() {
                match byte {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                        out.push(byte as char)
                    }
                    _ => out.push_str(&format!("%{byte:02X}")),
                }
            }
            out
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Tries plain and `.bz2` FastDL URLs for a resource name.
fn fastdl_fetch(base: &str, name: &str) -> Result<Option<Vec<u8>>, Box<dyn Error>> {
    let relative = GameFiles::local_resource_path(name)
        .unwrap_or_else(|| name.replace('\\', "/").trim_start_matches('/').to_string());
    let mut candidates = vec![relative.clone()];
    let original = name.replace('\\', "/");
    if !original.eq_ignore_ascii_case(&relative) && !original.contains("..") {
        candidates.push(original.trim_start_matches('/').to_string());
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(30))
        .user_agent("Valve/Steam HTTP Client 1.0 (10)")
        .build();
    let mut last_status = None;
    for path in &candidates {
        let encoded = fastdl_encode_path(path);
        for compressed in [false, true] {
            let url = if compressed {
                format!("{base}{encoded}.bz2")
            } else {
                format!("{base}{encoded}")
            };
            match agent.get(&url).call() {
                Ok(response) if (200..300).contains(&response.status()) => {
                    let mut bytes = Vec::new();
                    response.into_reader().read_to_end(&mut bytes)?;
                    let bytes = if compressed {
                        let mut decoded = Vec::new();
                        bzip2::read::BzDecoder::new(std::io::Cursor::new(bytes))
                            .read_to_end(&mut decoded)?;
                        decoded
                    } else {
                        bytes
                    };
                    if !bytes.is_empty() {
                        return Ok(Some(bytes));
                    }
                }
                Ok(response) => last_status = Some(response.status()),
                Err(ureq::Error::Status(code, _)) => last_status = Some(code),
                Err(_) => {}
            }
        }
    }
    if let Some(status) = last_status {
        println!("LAN FastDL miss {relative} (HTTP {status})");
    } else {
        println!("LAN FastDL miss {relative}");
    }
    Ok(None)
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
            let _ = self.socket.send(&self.channel.encode(b"\x03drop\0"));
        }
        if self.steam_ticket {
            crate::steam::terminate_connection(self.address);
            self.steam_ticket = false;
        }
    }
}

#[cfg(test)]
mod tests {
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

        live.poll(&mut player, 0.0, input)?;
        let (size, address) = server.recv_from(&mut buf)?;
        assert_eq!(&buf[..size], b"\xff\xff\xff\xffgetchallenge steam\n");
        server.connect(address)?;
        server.send(b"\xff\xff\xff\xffA00000000 123 3 0 0\n")?;
        live.poll(&mut player, 0.0, input)?;
        let size = server.recv(&mut buf)?;
        assert!(buf[..size].starts_with(b"\xff\xff\xff\xffconnect 48 123 "));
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
            let size = server.recv(&mut buf)?;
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
    fn fastdl_encodes_dollar_map_names() {
        assert_eq!(fastdl_encode_path("maps/$2000$.bsp"), "maps/%242000%24.bsp");
    }
}
