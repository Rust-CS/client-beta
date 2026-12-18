//! The client side of protocol 48: reads server messages command by
//! command and keeps the state later messages are relative to, as the
//! engine's `CL_ParseGoldSrcServerMessage` and its handlers do.

use std::collections::HashMap;

use crate::ProtocolError;
use crate::bits::BitReader;
use crate::delta::DeltaTable;
use crate::state::{ENTITY_BEAM, EntityState, Fields};
use crate::temp_entity::{self, TempEntity};

pub const PROTOCOL_VERSION: i32 = 48;
/// GoldRust extended-player-limit protocol (33..=100 slots).
pub const EXTENDED_PROTOCOL_VERSION: i32 = 248;
/// Largest player roster the extended protocol carries.
pub const MAX_PLAYERS: usize = 100;

fn supported_protocol(version: i32) -> bool {
    version == PROTOCOL_VERSION || version == EXTENDED_PROTOCOL_VERSION
}

/// Bits of a zero-based player slot in `svc_pings`.
fn ping_slot_bits(protocol: i32) -> u32 {
    if protocol == EXTENDED_PROTOCOL_VERSION {
        7
    } else {
        CLIENT_BITS
    }
}
/// Packets the client keeps for deltas to refer back to.
pub const UPDATE_BACKUP: usize = 64;
const UPDATE_MASK: usize = UPDATE_BACKUP - 1;
const MAX_PACKET_ENTITIES: usize = 256;
const ENTITY_RING: usize = UPDATE_BACKUP * MAX_PACKET_ENTITIES;
const ENTITY_BITS: u32 = 11;
pub const MAX_ENTITIES: usize = 1 << ENTITY_BITS;
const CLIENT_BITS: u32 = 5;
const WEAPON_BITS: u32 = 6;
const MAX_WEAPONS: usize = 1 << WEAPON_BITS;
const EVENT_BITS: u32 = 10;
const RESOURCE_BITS: u32 = 12;
const RESOURCE_INDEX_BITS: u32 = 12;
const CONSISTENCY_INDEX_BITS: u32 = 10;
/// Sound flags of the sound message.
const SOUND_VOLUME: u32 = 1 << 0;
const SOUND_ATTENUATION: u32 = 1 << 1;
const SOUND_LARGE_INDEX: u32 = 1 << 2;
const SOUND_PITCH: u32 = 1 << 3;
const RES_CUSTOM: u8 = 1 << 2;
/// The first number user messages get.
const FIRST_USER_MESSAGE: u8 = 64;
/// A user message registered with this size sends its size first.
const VARIABLE_SIZE: u8 = 255;
const HLTV_ACTIVE: u8 = 0;
const HLTV_STATUS: u8 = 1;
const HLTV_LISTEN: u8 = 2;
/// The baseline list ends with all ones in place of an entity number.
const BASELINE_END: u16 = 0xffff;

mod svc {
    pub const BAD: u8 = 0;
    pub const NOP: u8 = 1;
    pub const DISCONNECT: u8 = 2;
    pub const EVENT: u8 = 3;
    pub const VERSION: u8 = 4;
    pub const SET_VIEW: u8 = 5;
    pub const SOUND: u8 = 6;
    pub const TIME: u8 = 7;
    pub const PRINT: u8 = 8;
    pub const STUFF_TEXT: u8 = 9;
    pub const SET_ANGLE: u8 = 10;
    pub const SERVER_INFO: u8 = 11;
    pub const LIGHT_STYLE: u8 = 12;
    pub const UPDATE_USER_INFO: u8 = 13;
    pub const DELTA_DESCRIPTION: u8 = 14;
    pub const CLIENT_DATA: u8 = 15;
    pub const STOP_SOUND: u8 = 16;
    pub const PINGS: u8 = 17;
    pub const PARTICLE: u8 = 18;
    pub const DAMAGE: u8 = 19;
    pub const SPAWN_STATIC: u8 = 20;
    pub const EVENT_RELIABLE: u8 = 21;
    pub const SPAWN_BASELINE: u8 = 22;
    pub const TEMP_ENTITY: u8 = 23;
    pub const SET_PAUSE: u8 = 24;
    pub const SIGNON_NUM: u8 = 25;
    pub const CENTER_PRINT: u8 = 26;
    pub const KILLED_MONSTER: u8 = 27;
    pub const FOUND_SECRET: u8 = 28;
    pub const SPAWN_STATIC_SOUND: u8 = 29;
    pub const INTERMISSION: u8 = 30;
    pub const FINALE: u8 = 31;
    pub const CD_TRACK: u8 = 32;
    pub const RESTORE: u8 = 33;
    pub const CUTSCENE: u8 = 34;
    pub const WEAPON_ANIM: u8 = 35;
    pub const DECAL_NAME: u8 = 36;
    pub const ROOM_TYPE: u8 = 37;
    pub const ADD_ANGLE: u8 = 38;
    pub const NEW_USER_MESSAGE: u8 = 39;
    pub const PACKET_ENTITIES: u8 = 40;
    pub const DELTA_PACKET_ENTITIES: u8 = 41;
    pub const CHOKE: u8 = 42;
    pub const RESOURCE_LIST: u8 = 43;
    pub const NEW_MOVE_VARS: u8 = 44;
    pub const RESOURCE_REQUEST: u8 = 45;
    pub const CUSTOMIZATION: u8 = 46;
    pub const CROSSHAIR_ANGLE: u8 = 47;
    pub const SOUND_FADE: u8 = 48;
    pub const FILE_TRANSFER_FAILED: u8 = 49;
    pub const HLTV: u8 = 50;
    pub const DIRECTOR: u8 = 51;
    pub const VOICE_INIT: u8 = 52;
    pub const VOICE_DATA: u8 = 53;
    pub const SEND_EXTRA_INFO: u8 = 54;
    pub const TIME_SCALE: u8 = 55;
    pub const RESOURCE_LOCATION: u8 = 56;
    pub const SEND_CVAR_VALUE: u8 = 57;
    pub const SEND_CVAR_VALUE_2: u8 = 58;
    pub const EXEC: u8 = 59;
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ServerInfo {
    pub server_count: i32,
    pub map_checksum: i32,
    pub max_clients: u8,
    /// Negotiated protocol: 48, or 248 for servers with more than 32 slots.
    pub protocol: i32,
    pub player_number: u8,
    pub game_dir: String,
    pub host_name: String,
    /// As the server names it, such as `maps/de_dust2.bsp`.
    pub map: String,
    pub map_cycle: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceKind {
    Sound,
    Skin,
    Model,
    Decal,
    Generic,
    EventScript,
    World,
    Other(u8),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Resource {
    pub kind: ResourceKind,
    pub name: String,
    /// The precache index: the model index for models.
    pub index: u16,
    pub size: u32,
    pub flags: u8,
    pub reserved: Option<[u8; 32]>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MoveVars {
    pub gravity: f32,
    pub stop_speed: f32,
    pub max_speed: f32,
    pub spectator_max_speed: f32,
    pub accelerate: f32,
    pub air_accelerate: f32,
    pub water_accelerate: f32,
    pub friction: f32,
    pub edge_friction: f32,
    pub water_friction: f32,
    pub entity_gravity: f32,
    pub bounce: f32,
    pub step_size: f32,
    pub max_velocity: f32,
    pub z_max: f32,
    pub wave_height: f32,
    pub footsteps: bool,
    pub roll_angle: f32,
    pub roll_speed: f32,
    pub sky_color: [f32; 3],
    pub sky_vector: [f32; 3],
    pub sky_name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sound {
    pub entity: u16,
    pub channel: u8,
    /// A sound precache index, or a sentence number for sentences.
    pub index: u16,
    pub flags: u32,
    pub volume: f32,
    pub attenuation: f32,
    pub pitch: u8,
    pub origin: [f32; 3],
}

/// What a message told the client, beyond the state `Client` keeps.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    ServerInfo,
    FileTransferFailed(String),
    /// FastDL base URL from `svc_resourcelocation` (`sv_downloadurl`).
    ResourceLocation(String),
    Disconnect(String),
    Time(f32),
    SetView(u16),
    LightStyle {
        index: u8,
        pattern: String,
    },
    Print(String),
    CenterPrint(String),
    StuffText(String),
    SetAngle([f32; 3]),
    AddAngle(f32),
    Sound(Sound),
    StopSound {
        entity: u16,
        channel: u8,
    },
    TempEntity(TempEntity),
    /// `svc_director` `DRC_CMD_MESSAGE`, as sent by AMXX `show_dhudmessage`.
    DirectorMessage(crate::temp_entity::TextMessage),
    /// `svc_director` `DRC_CMD_EVENT`: the player worth watching.
    DirectorTarget(u16),
    /// A playback event; `packet_index` names an entity of this packet.
    PlaybackEvent {
        index: u16,
        packet_index: Option<u16>,
        args: Option<Fields>,
        delay: f32,
    },
    ReliableEvent {
        index: u16,
        args: Fields,
        delay: f32,
    },
    WeaponAnim {
        sequence: u8,
        body: u8,
    },
    UserMessage {
        name: String,
        data: Vec<u8>,
    },
    SignOn(u8),
    Pause(bool),
    Intermission,
    PacketEntities,
    ClientData,
    MoveVars,
    Resources,
    ResourceRequest(i32),
    /// Peer spray / logo customization (`svc_customization`).
    Customization {
        player: u8,
        kind: u8,
        name: String,
        index: i16,
        size: i32,
        md5: Option<[u8; 16]>,
    },
    RoomType(i16),
    VoiceInit {
        codec: String,
        quality: u8,
    },
    VoiceData {
        player: u8,
        data: Vec<u8>,
    },
    CvarQuery {
        request: Option<i32>,
        name: String,
    },
}

#[derive(Debug, Clone, Default)]
struct PacketFrame {
    valid: bool,
    /// Its entities in `Client::ring`, counted from `first` without wrap.
    first: usize,
    count: usize,
    client: Fields,
    weapons: Vec<Fields>,
}

struct UserMessage {
    name: String,
    /// `None` when every message carries its own size.
    size: Option<usize>,
}

/// Fields read from a packet entity's header.
#[derive(Default)]
struct DeltaHeader {
    remove: bool,
    custom: bool,
    instanced: Option<usize>,
    /// Copy from this many entities back instead of the baseline.
    offset: usize,
}

pub struct Client {
    pub server: Option<ServerInfo>,
    pub resources: Vec<Resource>,
    pub consistency: Vec<usize>,
    /// HTTP FastDL base from `svc_resourcelocation`, when the server sets one.
    pub download_url: Option<String>,
    pub move_vars: MoveVars,
    /// `svc_choke` messages seen: datagrams the server held back for `rate`.
    pub choke_count: u32,
    /// The last server time, which time windows in deltas count back from.
    pub time: f32,
    /// Player info strings by slot.
    pub user_info: HashMap<u8, String>,
    /// Last `svc_pings` latency in milliseconds by slot.
    pub pings: HashMap<u8, u16>,
    pub decal_names: HashMap<u16, String>,
    tables: HashMap<String, DeltaTable>,
    user_messages: HashMap<u8, UserMessage>,
    spectator: bool,
    /// What an HLTV proxy leaves to the client: how it watches and whom.
    hltv_view: Option<Fields>,
    baselines: Vec<EntityState>,
    /// What `svc_spawnstatic` placed for the length of the map.
    statics: Vec<EntityState>,
    instanced: Vec<EntityState>,
    ring: Vec<EntityState>,
    /// How many entities were ever written to `ring`.
    next_entity: usize,
    frames: Vec<PacketFrame>,
    /// The frame of the last packet with a valid entity list.
    current: Option<usize>,
    /// The frame of the last client data.
    client_frame: Option<usize>,
    incoming_sequence: i32,
}

impl Default for Client {
    fn default() -> Self {
        Client {
            choke_count: 0,
            server: None,
            resources: Vec::new(),
            consistency: Vec::new(),
            download_url: None,
            move_vars: MoveVars::default(),
            time: 0.0,
            user_info: HashMap::new(),
            pings: HashMap::new(),
            decal_names: HashMap::new(),
            tables: HashMap::new(),
            user_messages: HashMap::new(),
            spectator: false,
            hltv_view: None,
            baselines: vec![EntityState::default(); MAX_ENTITIES],
            statics: Vec::new(),
            instanced: Vec::new(),
            ring: vec![EntityState::default(); ENTITY_RING],
            next_entity: 0,
            frames: vec![PacketFrame::default(); UPDATE_BACKUP],
            current: None,
            client_frame: None,
            incoming_sequence: 0,
        }
    }
}

impl Client {
    /// The entities of the latest packet that had them, by number.
    pub fn entities(&self) -> impl Iterator<Item = &EntityState> {
        let frame = self.current.map(|index| &self.frames[index]);
        let (first, count) = frame.map_or((0, 0), |frame| (frame.first, frame.count));
        (first..first + count).map(|at| &self.ring[at % ENTITY_RING])
    }

    /// The entities `svc_spawnstatic` placed on this map.
    pub fn statics(&self) -> &[EntityState] {
        &self.statics
    }

    /// The last `clientdata_t` the server sent about this client.
    /// `weapon_data_t` by weapon id, sent while `cl_lw` is on.
    pub fn weapon_data(&self) -> Option<&[Fields]> {
        self.client_frame
            .map(|index| self.frames[index].weapons.as_slice())
    }

    pub fn client_data(&self) -> Option<&Fields> {
        if self.spectator {
            return self.hltv_view.as_ref();
        }
        self.client_frame.map(|index| &self.frames[index].client)
    }

    /// Connected to an HLTV proxy, which sends no data about this client.
    pub fn is_hltv(&self) -> bool {
        self.spectator
    }

    /// Stands in for the data a game server would send: observer `mode`,
    /// watched player and where the free camera is.
    pub fn set_hltv_view(&mut self, mode: i32, target: u16, origin: [f32; 3]) {
        let mut fields = Fields::default();
        let values = [
            ("iuser1", crate::delta::Value::Integer(i64::from(mode))),
            ("iuser2", crate::delta::Value::Integer(i64::from(target))),
            ("health", crate::delta::Value::Float(100.0)),
            ("origin[0]", crate::delta::Value::Float(origin[0])),
            ("origin[1]", crate::delta::Value::Float(origin[1])),
            ("origin[2]", crate::delta::Value::Float(origin[2])),
        ];
        for (name, value) in values {
            fields.0.insert(name.to_owned(), value);
        }
        self.hltv_view = Some(fields);
    }

    pub fn max_clients(&self) -> usize {
        self.server
            .as_ref()
            .map_or(0, |server| usize::from(server.max_clients))
    }

    /// The model precache: model names by index.
    pub fn model_name(&self, index: i32) -> Option<&str> {
        self.resources
            .iter()
            .find(|resource| {
                matches!(resource.kind, ResourceKind::Model | ResourceKind::World)
                    && i32::from(resource.index) == index
            })
            .map(|resource| resource.name.as_str())
    }

    /// Reads one server message, received as packet `incoming_sequence`.
    pub fn read_message(
        &mut self,
        data: &[u8],
        incoming_sequence: i32,
    ) -> Result<Vec<Event>, ProtocolError> {
        self.incoming_sequence = incoming_sequence;
        let mut reader = BitReader::new(data);
        let mut events = Vec::new();

        while reader.bits_left() >= 8 {
            let command = reader.u8()?;
            self.read_command(command, &mut reader, &mut events)
                .map_err(|error| ProtocolError::InCommand {
                    command,
                    error: Box::new(error),
                })?;
        }

        Ok(events)
    }

    fn read_command(
        &mut self,
        command: u8,
        reader: &mut BitReader,
        events: &mut Vec<Event>,
    ) -> Result<(), ProtocolError> {
        match command {
            svc::BAD => return Err(ProtocolError::Bad("svc_bad")),
            svc::NOP | svc::DAMAGE | svc::KILLED_MONSTER | svc::FOUND_SECRET => {}
            svc::CHOKE => self.choke_count = self.choke_count.wrapping_add(1),
            svc::DISCONNECT => events.push(Event::Disconnect(reader.string()?)),
            svc::EVENT => self.read_events(reader, events)?,
            svc::VERSION => {
                let version = reader.i32()?;
                if !supported_protocol(version) {
                    return Err(ProtocolError::BadProtocol(version));
                }
            }
            svc::SET_VIEW => events.push(Event::SetView(reader.u16()?)),
            svc::SOUND => events.push(Event::Sound(read_sound(reader)?)),
            svc::TIME => {
                self.time = reader.f32()?;
                events.push(Event::Time(self.time));
            }
            svc::PRINT => events.push(Event::Print(reader.string()?)),
            svc::STUFF_TEXT => events.push(Event::StuffText(reader.string()?)),
            svc::SET_ANGLE => {
                let angles = [
                    reader.bit_angle(16)?,
                    reader.bit_angle(16)?,
                    reader.bit_angle(16)?,
                ];
                events.push(Event::SetAngle(angles));
            }
            svc::SPAWN_STATIC => {
                let state = read_static(reader)?;
                self.statics.push(state);
            }
            svc::SERVER_INFO => {
                self.statics.clear();
                self.read_server_info(reader)?;
                events.push(Event::ServerInfo);
            }
            svc::LIGHT_STYLE => {
                let index = reader.u8()?;
                let pattern = reader.string()?;
                events.push(Event::LightStyle { index, pattern });
            }
            svc::UPDATE_USER_INFO => {
                let slot = reader.u8()?;
                let _user_id = reader.i32()?;
                let info = reader.string()?;
                let _hashed_cd_key = reader.bytes(16)?;
                self.user_info.insert(slot, info);
            }
            svc::DELTA_DESCRIPTION => {
                let name = reader.string()?;
                let count = reader.i16()?;
                let table = self.tables.entry(name).or_default();
                for _ in 0..count {
                    table.read_field_description(reader)?;
                }
                reader.align();
            }
            svc::CLIENT_DATA => {
                self.read_client_data(reader)?;
                reader.align();
                events.push(Event::ClientData);
            }
            svc::STOP_SOUND => {
                let value = reader.u16()?;
                events.push(Event::StopSound {
                    entity: value >> 3,
                    channel: (value & 7) as u8,
                });
            }
            svc::PINGS => {
                let slot_bits = ping_slot_bits(
                    self.server
                        .as_ref()
                        .map_or(PROTOCOL_VERSION, |server| server.protocol),
                );
                while reader.bit()? {
                    let slot = reader.bits(slot_bits)? as u8;
                    let ping = reader.bits(12)? as u16;
                    self.pings.insert(slot, ping);
                    let _loss = reader.bits(7)?;
                }
                reader.align();
            }
            svc::PARTICLE => {
                let _origin = reader.coords()?;
                let _direction = [reader.i8()?, reader.i8()?, reader.i8()?];
                let _count = reader.u8()?;
                let _color = reader.u8()?;
            }
            svc::EVENT_RELIABLE => {
                let index = reader.bits(EVENT_BITS)? as u16;
                let mut args = Fields::default();
                self.table("event_t")?.read(reader, &mut args, 0.0)?;
                let delay = if reader.bit()? {
                    f32::from(reader.u16()?) / 100.0
                } else {
                    0.0
                };
                reader.align();
                events.push(Event::ReliableEvent { index, args, delay });
            }
            svc::SPAWN_BASELINE => {
                self.read_baselines(reader)?;
                reader.align();
            }
            svc::TEMP_ENTITY => events.push(Event::TempEntity(temp_entity::read(reader)?)),
            svc::SET_PAUSE => events.push(Event::Pause(reader.u8()? != 0)),
            svc::SIGNON_NUM => events.push(Event::SignOn(reader.u8()?)),
            svc::CENTER_PRINT => events.push(Event::CenterPrint(reader.string()?)),
            svc::SPAWN_STATIC_SOUND => {
                let origin = reader.coords()?;
                let index = reader.i16()? as u16;
                let volume = f32::from(reader.u8()?) / 255.0;
                let attenuation = f32::from(reader.u8()?) / 64.0;
                let entity = reader.i16()? as u16;
                let pitch = reader.u8()?;
                let flags = u32::from(reader.u8()?);
                events.push(Event::Sound(Sound {
                    entity,
                    channel: 6,
                    index,
                    flags,
                    volume,
                    attenuation,
                    pitch,
                    origin,
                }));
            }
            svc::INTERMISSION => events.push(Event::Intermission),
            svc::FINALE | svc::CUTSCENE => {
                let _text = reader.string()?;
                events.push(Event::Intermission);
            }
            svc::CD_TRACK => {
                let _track = reader.u8()?;
                let _loop_track = reader.u8()?;
            }
            svc::RESTORE => {
                let _save = reader.string()?;
                for _ in 0..reader.u8()? {
                    let _map = reader.string()?;
                }
            }
            svc::WEAPON_ANIM => {
                let sequence = reader.u8()?;
                let body = reader.u8()?;
                events.push(Event::WeaponAnim { sequence, body });
            }
            svc::DECAL_NAME => {
                let index = u16::from(reader.u8()?);
                self.decal_names.insert(index, reader.string()?);
            }
            svc::ROOM_TYPE => {
                events.push(Event::RoomType(reader.i16()?));
            }
            svc::ADD_ANGLE => events.push(Event::AddAngle(reader.bit_angle(16)?)),
            svc::NEW_USER_MESSAGE => {
                let number = reader.u8()?;
                let size = reader.u8()?;
                let name = reader.bytes(16)?;
                let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
                self.user_messages.insert(
                    number,
                    UserMessage {
                        name: String::from_utf8_lossy(&name[..end]).into_owned(),
                        size: (size != VARIABLE_SIZE).then_some(usize::from(size)),
                    },
                );
            }
            svc::PACKET_ENTITIES | svc::DELTA_PACKET_ENTITIES => {
                self.read_packet_entities(reader, command == svc::DELTA_PACKET_ENTITIES)?;
                reader.align();
                events.push(Event::PacketEntities);
            }
            svc::RESOURCE_LIST => {
                self.read_resources(reader)?;
                reader.align();
                events.push(Event::Resources);
            }
            svc::NEW_MOVE_VARS => {
                self.read_move_vars(reader)?;
                events.push(Event::MoveVars);
            }
            svc::RESOURCE_REQUEST => {
                let server_count = reader.i32()?;
                let _start = reader.i32()?;
                events.push(Event::ResourceRequest(server_count));
            }
            svc::CUSTOMIZATION => {
                let player = reader.u8()?;
                let kind = reader.u8()?;
                let name = reader.string()?;
                let index = reader.i16()?;
                let size = reader.i32()?;
                let flags = reader.u8()?;
                let md5 = if flags & RES_CUSTOM != 0 {
                    let bytes = reader.bytes(16)?;
                    let mut hash = [0u8; 16];
                    hash.copy_from_slice(&bytes);
                    Some(hash)
                } else {
                    None
                };
                events.push(Event::Customization {
                    player,
                    kind,
                    name,
                    index,
                    size,
                    md5,
                });
            }
            svc::CROSSHAIR_ANGLE => {
                let _pitch = reader.i8()?;
                let _yaw = reader.i8()?;
            }
            svc::SOUND_FADE => {
                let _fade = reader.bytes(4)?;
            }
            svc::SEND_CVAR_VALUE => events.push(Event::CvarQuery {
                request: None,
                name: reader.string()?,
            }),
            svc::FILE_TRANSFER_FAILED => events.push(Event::FileTransferFailed(reader.string()?)),
            svc::RESOURCE_LOCATION => {
                let url = reader.string()?;
                if !url.is_empty() {
                    self.download_url = Some(url.clone());
                    events.push(Event::ResourceLocation(url));
                }
            }
            svc::HLTV => match reader.u8()? {
                HLTV_ACTIVE => self.spectator = true,
                HLTV_STATUS => {
                    let _ = (reader.i32()?, reader.i16()?, reader.u16()?);
                    let _ = (reader.i32()?, reader.i32()?, reader.u16()?);
                }
                HLTV_LISTEN => {
                    let _address = reader.string()?;
                }
                _ => {}
            },
            svc::DIRECTOR => {
                let size = usize::from(reader.u8()?);
                let data = reader.bytes(size)?;
                if let Some(message) = parse_director_message(&data) {
                    events.push(Event::DirectorMessage(message));
                } else if let Some(target) = parse_director_target(&data) {
                    events.push(Event::DirectorTarget(target));
                }
            }
            svc::VOICE_INIT => {
                events.push(Event::VoiceInit {
                    codec: reader.string()?,
                    quality: reader.u8()?,
                });
            }
            svc::VOICE_DATA => {
                let player = reader.u8()?;
                let size =
                    usize::try_from(reader.i16()?).map_err(|_| ProtocolError::Bad("voice size"))?;
                let data = reader.bytes(size)?.to_vec();
                events.push(Event::VoiceData { player, data });
            }
            svc::SEND_EXTRA_INFO => {
                let _fallback_dir = reader.string()?;
                let _cheats = reader.u8()?;
            }
            svc::TIME_SCALE => {
                let _scale = reader.f32()?;
            }
            svc::SEND_CVAR_VALUE_2 => {
                let request = Some(reader.i32()?);
                events.push(Event::CvarQuery {
                    request,
                    name: reader.string()?,
                });
            }
            svc::EXEC => {
                if reader.u8()? != 0 {
                    let _class = reader.u8()?;
                }
            }
            number if number >= FIRST_USER_MESSAGE => {
                let message = self
                    .user_messages
                    .get(&number)
                    .ok_or(ProtocolError::UnknownCommand(number))?;
                let size = match message.size {
                    Some(size) => size,
                    None => usize::from(reader.u8()?),
                };
                let data = reader.bytes(size)?;
                events.push(Event::UserMessage {
                    name: message.name.clone(),
                    data,
                });
            }
            number => return Err(ProtocolError::UnknownCommand(number)),
        }

        Ok(())
    }

    pub fn table(&self, name: &'static str) -> Result<&DeltaTable, ProtocolError> {
        self.tables
            .get(name)
            .ok_or(ProtocolError::MissingTable(name))
    }

    fn read_server_info(&mut self, reader: &mut BitReader) -> Result<(), ProtocolError> {
        let protocol = reader.i32()?;
        if !supported_protocol(protocol) {
            return Err(ProtocolError::BadProtocol(protocol));
        }
        let server_count = reader.i32()?;
        let map_checksum = reader.i32()?;
        let _client_dll_md5 = reader.bytes(16)?;
        let max_clients = reader.u8()?;
        let player_number = reader.u8()?;
        let _game_type = reader.u8()?;

        self.server = Some(ServerInfo {
            server_count,
            map_checksum,
            max_clients,
            protocol,
            player_number,
            game_dir: reader.string()?,
            host_name: reader.string()?,
            map: reader.string()?,
            map_cycle: reader.string()?,
        });
        let _vac = reader.u8()?;

        // A new level starts from nothing.
        let tables = std::mem::take(&mut self.tables);
        let user_messages = std::mem::take(&mut self.user_messages);
        let server = self.server.take();
        *self = Client {
            server,
            tables,
            user_messages,
            // A proxy says what it is just before it describes the server.
            spectator: self.spectator,
            ..Client::default()
        };
        Ok(())
    }

    fn read_move_vars(&mut self, reader: &mut BitReader) -> Result<(), ProtocolError> {
        let mut floats = [0.0; 16];
        for value in &mut floats {
            *value = reader.f32()?;
        }
        let footsteps = reader.u8()? != 0;
        let roll_angle = reader.f32()?;
        let roll_speed = reader.f32()?;
        let sky_color = [reader.f32()?, reader.f32()?, reader.f32()?];
        let sky_vector = [reader.f32()?, reader.f32()?, reader.f32()?];
        let sky_name = reader.string()?;
        let [
            gravity,
            stop_speed,
            max_speed,
            spectator_max_speed,
            accelerate,
            air_accelerate,
            water_accelerate,
            friction,
            edge_friction,
            water_friction,
            entity_gravity,
            bounce,
            step_size,
            max_velocity,
            z_max,
            wave_height,
        ] = floats;

        self.move_vars = MoveVars {
            gravity,
            stop_speed,
            max_speed,
            spectator_max_speed,
            accelerate,
            air_accelerate,
            water_accelerate,
            friction,
            edge_friction,
            water_friction,
            entity_gravity,
            bounce,
            step_size,
            max_velocity,
            z_max,
            wave_height,
            footsteps,
            roll_angle,
            roll_speed,
            sky_color,
            sky_vector,
            sky_name,
        };
        Ok(())
    }

    fn read_resources(&mut self, reader: &mut BitReader) -> Result<(), ProtocolError> {
        let total = reader.bits(RESOURCE_BITS)?;
        let mut resources = Vec::with_capacity(total as usize);
        for _ in 0..total {
            let kind = match reader.bits(4)? as u8 {
                0 => ResourceKind::Sound,
                1 => ResourceKind::Skin,
                2 => ResourceKind::Model,
                3 => ResourceKind::Decal,
                4 => ResourceKind::Generic,
                5 => ResourceKind::EventScript,
                6 => ResourceKind::World,
                other => ResourceKind::Other(other),
            };
            let name = reader.string()?;
            let index = reader.bits(RESOURCE_INDEX_BITS)? as u16;
            let size = reader.bits(24)?;
            let flags = reader.bits(3)? as u8;
            if flags & RES_CUSTOM != 0 {
                let _md5 = reader.bytes(16)?;
            }
            let reserved = if reader.bit()? {
                let mut bytes = [0; 32];
                for byte in &mut bytes {
                    *byte = reader.u8()?;
                }
                Some(bytes)
            } else {
                None
            };
            resources.push(Resource {
                kind,
                name,
                index,
                size,
                flags,
                reserved,
            });
        }

        // The files whose consistency the server will check.
        self.consistency.clear();
        if reader.bit()? {
            let mut index = 0;
            while reader.bit()? {
                index = if reader.bit()? {
                    index + reader.bits(5)? as usize
                } else {
                    reader.bits(CONSISTENCY_INDEX_BITS)? as usize
                };
                if index >= resources.len() {
                    return Err(ProtocolError::Bad("consistency resource index"));
                }
                self.consistency.push(index);
            }
        }

        self.resources = resources;
        Ok(())
    }

    fn read_baselines(&mut self, reader: &mut BitReader) -> Result<(), ProtocolError> {
        loop {
            if reader.u16()? == BASELINE_END {
                break;
            }
            reader.rewind(16);
            let number = reader.bits(ENTITY_BITS)? as usize;
            let entity_type = reader.bits(2)? as u8;

            let table = if entity_type & ENTITY_BEAM != 0 {
                "custom_entity_state_t"
            } else if self.is_player(number) {
                "entity_state_player_t"
            } else {
                "entity_state_t"
            };
            let mut state = EntityState::default();
            self.table(table)?.read(reader, &mut state, 1.0)?;
            state.number = number as u16;
            state.entity_type = entity_type;
            self.baselines[number] = state;
        }

        let count = reader.bits(6)? as usize;
        let mut instanced = Vec::with_capacity(count);
        for _ in 0..count {
            let mut state = EntityState::default();
            self.table("entity_state_t")?
                .read(reader, &mut state, 1.0)?;
            instanced.push(state);
        }
        self.instanced = instanced;
        Ok(())
    }

    fn read_client_data(&mut self, reader: &mut BitReader) -> Result<(), ProtocolError> {
        if self.spectator {
            return Ok(());
        }

        let (mut client, mut weapons) = if reader.bit()? {
            let from = &self.frames[usize::from(reader.u8()?) & UPDATE_MASK];
            (from.client.clone(), from.weapons.clone())
        } else {
            (Fields::default(), Vec::new())
        };
        weapons.resize(MAX_WEAPONS, Fields::default());

        self.table("clientdata_t")?
            .read(reader, &mut client, self.time)?;
        for _ in 0..MAX_WEAPONS {
            if !reader.bit()? {
                break;
            }
            let index = reader.bits(WEAPON_BITS)? as usize;
            self.table("weapon_data_t")?
                .read(reader, &mut weapons[index], self.time)?;
        }

        let frame_index = self.incoming_sequence as usize & UPDATE_MASK;
        let frame = &mut self.frames[frame_index];
        frame.client = client;
        frame.weapons = weapons;
        self.client_frame = Some(frame_index);
        Ok(())
    }

    fn read_events(
        &mut self,
        reader: &mut BitReader,
        events: &mut Vec<Event>,
    ) -> Result<(), ProtocolError> {
        let count = reader.bits(5)?;
        for _ in 0..count {
            let index = reader.bits(EVENT_BITS)? as u16;
            let (packet_index, args) = if reader.bit()? {
                let packet_index = reader.bits(ENTITY_BITS)? as u16;
                let args = if reader.bit()? {
                    let mut args = Fields::default();
                    self.table("event_t")?.read(reader, &mut args, 0.0)?;
                    Some(args)
                } else {
                    None
                };
                (Some(packet_index), args)
            } else {
                (None, None)
            };
            let delay = if reader.bit()? {
                f32::from(reader.u16()?) / 100.0
            } else {
                0.0
            };
            events.push(Event::PlaybackEvent {
                index,
                packet_index,
                args,
                delay,
            });
        }
        reader.align();
        Ok(())
    }

    fn is_player(&self, number: usize) -> bool {
        (1..=self.max_clients()).contains(&number)
    }

    fn entity_table(
        &self,
        header: &DeltaHeader,
        number: usize,
    ) -> Result<&DeltaTable, ProtocolError> {
        if header.custom {
            self.table("custom_entity_state_t")
        } else if self.is_player(number) {
            self.table("entity_state_player_t")
        } else {
            self.table("entity_state_t")
        }
    }

    fn read_delta_header(
        &self,
        reader: &mut BitReader,
        delta: bool,
        previous: usize,
    ) -> Result<(usize, DeltaHeader), ProtocolError> {
        let mut header = DeltaHeader::default();
        let mut number = previous;

        if delta {
            header.remove = reader.bit()?;
            if !reader.bit()? {
                number += reader.bits(6)? as usize;
            } else {
                number = reader.bits(ENTITY_BITS)? as usize;
            }
        } else if reader.bit()? {
            number += 1;
        } else if !reader.bit()? {
            number += reader.bits(6)? as usize;
        } else {
            number = reader.bits(ENTITY_BITS)? as usize;
        }

        if !header.remove {
            header.custom = reader.bit()?;
            if !self.instanced.is_empty() && reader.bit()? {
                header.instanced = Some(reader.bits(6)? as usize);
            }
            if !delta && header.instanced.is_none() && reader.bit()? {
                header.offset = reader.bits(6)? as usize;
            }
        }

        Ok((number, header))
    }

    fn read_packet_entities(
        &mut self,
        reader: &mut BitReader,
        delta: bool,
    ) -> Result<(), ProtocolError> {
        let _count = reader.u16()?;
        let frame_index = self.incoming_sequence as usize & UPDATE_MASK;

        let old_frame = if delta {
            let old_packet = reader.u8()?;
            let old_index = usize::from(old_packet) & UPDATE_MASK;
            let behind = (self.incoming_sequence - i32::from(old_packet)) & 0xff;
            let old = &self.frames[old_index];
            let ring_overrun = self.next_entity - old.first > ENTITY_RING - MAX_PACKET_ENTITIES;
            if behind == 0 || behind as usize >= UPDATE_MASK || !old.valid || ring_overrun {
                self.frames[frame_index].valid = false;
                return self.flush_packet_entities(reader);
            }
            Some((old.first, old.count))
        } else {
            None
        };

        let first = self.next_entity;
        let mut old_position = 0;
        let old_number = |client: &Client, position: usize| -> usize {
            match old_frame {
                Some((old_first, old_count)) if position < old_count => {
                    usize::from(client.ring[(old_first + position) % ENTITY_RING].number)
                }
                _ => usize::MAX,
            }
        };
        let mut number = 0;

        loop {
            if reader.u16()? == 0 {
                break;
            }
            reader.rewind(16);
            let header;
            (number, header) = self.read_delta_header(reader, delta, number)?;
            if number >= MAX_ENTITIES {
                return Err(ProtocolError::Bad("entity number"));
            }

            while old_number(self, old_position) < number {
                let old = self.old_entity(old_frame, old_position);
                self.push_entity(old);
                old_position += 1;
            }

            if old_number(self, old_position) == number {
                let from = self.old_entity(old_frame, old_position);
                self.delta_entity(reader, &header, number, Some(from))?;
                old_position += 1;
            } else {
                self.delta_entity(reader, &header, number, None)?;
            }
        }

        while old_number(self, old_position) != usize::MAX {
            let old = self.old_entity(old_frame, old_position);
            self.push_entity(old);
            old_position += 1;
        }

        self.frames[frame_index].valid = true;
        self.frames[frame_index].first = first;
        self.frames[frame_index].count = self.next_entity - first;
        self.current = Some(frame_index);
        Ok(())
    }

    fn old_entity(&self, old_frame: Option<(usize, usize)>, position: usize) -> EntityState {
        let (first, _) = old_frame.expect("old entities come from an old frame");
        self.ring[(first + position) % ENTITY_RING].clone()
    }

    fn push_entity(&mut self, state: EntityState) {
        self.ring[self.next_entity % ENTITY_RING] = state;
        self.next_entity += 1;
    }

    /// `CL_DeltaEntityGS`: an entity of the new packet, from its state in
    /// the old one or, when new, from a baseline.
    fn delta_entity(
        &mut self,
        reader: &mut BitReader,
        header: &DeltaHeader,
        number: usize,
        from: Option<EntityState>,
    ) -> Result<(), ProtocolError> {
        if header.remove {
            return Ok(());
        }

        let mut state = match from {
            Some(state) => state,
            None => match header.instanced {
                Some(index) => self.instanced.get(index).cloned().unwrap_or_default(),
                None if header.offset != 0 => match self.next_entity.checked_sub(header.offset) {
                    Some(at) => self.ring[at % ENTITY_RING].clone(),
                    None => EntityState::default(),
                },
                None => self.baselines[number].clone(),
            },
        };

        self.entity_table(header, number)?
            .clone()
            .read(reader, &mut state, self.time)?;
        state.entity_type = if header.custom { ENTITY_BEAM } else { 1 };
        state.number = number as u16;
        self.push_entity(state);
        Ok(())
    }

    /// Reads an entity list whose old packet is gone, keeping nothing.
    fn flush_packet_entities(&mut self, reader: &mut BitReader) -> Result<(), ProtocolError> {
        let mut number = 0;
        loop {
            if reader.u16()? == 0 {
                break;
            }
            reader.rewind(16);
            let header;
            (number, header) = self.read_delta_header(reader, true, number)?;
            if header.remove {
                continue;
            }
            let mut state = EntityState::default();
            self.entity_table(&header, number)?
                .read(reader, &mut state, self.time)?;
        }
        Ok(())
    }
}

/// `PF_makestatic_I`'s message: an entity that never changes.
fn read_static(reader: &mut BitReader) -> Result<EntityState, ProtocolError> {
    let mut state = EntityState {
        model_index: i32::from(reader.i16()?),
        sequence: i32::from(reader.u8()?),
        frame: f32::from(reader.u8()?),
        color_map: i32::from(reader.i16()?),
        skin: i16::from(reader.u8()?),
        ..EntityState::default()
    };
    for axis in 0..3 {
        state.origin[axis] = reader.coord()?;
        state.angles[axis] = reader.angle8()?;
    }
    state.render_mode = i32::from(reader.u8()?);
    if state.render_mode != 0 {
        state.render_amount = i32::from(reader.u8()?);
        state.render_color = [reader.u8()?, reader.u8()?, reader.u8()?];
        state.render_fx = i32::from(reader.u8()?);
    }
    state.frame_rate = 1.0;
    Ok(state)
}

fn read_sound(reader: &mut BitReader) -> Result<Sound, ProtocolError> {
    let flags = reader.bits(9)?;
    let volume = if flags & SOUND_VOLUME != 0 {
        f32::from(reader.u8()?) / 255.0
    } else {
        1.0
    };
    let attenuation = if flags & SOUND_ATTENUATION != 0 {
        f32::from(reader.u8()?) / 64.0
    } else {
        1.0
    };
    let channel = reader.bits(3)? as u8;
    let entity = reader.bits(ENTITY_BITS)? as u16;
    let index = if flags & SOUND_LARGE_INDEX != 0 {
        reader.u16()?
    } else {
        u16::from(reader.u8()?)
    };
    let origin = reader.bit_coords()?;
    let pitch = if flags & SOUND_PITCH != 0 {
        reader.u8()?
    } else {
        100
    };
    reader.align();

    Ok(Sound {
        entity,
        channel,
        index,
        flags: flags & !SOUND_LARGE_INDEX,
        volume,
        attenuation,
        pitch,
        origin,
    })
}

/// Channel used for director (DHUD) messages, clear of the 0..=3 `HudText` channels.
pub const DIRECTOR_TEXT_CHANNEL: u8 = 200;

/// `DRC_CMD_EVENT`: cmd, primary and secondary entity, flags.
fn parse_director_target(data: &[u8]) -> Option<u16> {
    const DRC_CMD_EVENT: u8 = 3;
    let &[DRC_CMD_EVENT, low, high, ..] = data else {
        return None;
    };
    Some(u16::from_le_bytes([low, high])).filter(|&target| target != 0 && data.len() >= 9)
}

/// Parses a `DRC_CMD_MESSAGE` payload: cmd, effect, RGB long, six floats, text.
fn parse_director_message(data: &[u8]) -> Option<crate::temp_entity::TextMessage> {
    const DRC_CMD_MESSAGE: u8 = 6;
    if data.first() != Some(&DRC_CMD_MESSAGE) || data.len() < 30 {
        return None;
    }
    let float =
        |at: usize| f32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]);
    let color = u32::from_le_bytes([data[2], data[3], data[4], data[5]]);
    let text_bytes = &data[30..];
    let text_bytes = text_bytes.split(|&b| b == 0).next().unwrap_or_default();
    let rgb = [color as u8, (color >> 8) as u8, (color >> 16) as u8, 255];
    Some(crate::temp_entity::TextMessage {
        channel: DIRECTOR_TEXT_CHANNEL,
        position: [float(6), float(10)],
        effect: data[1],
        color: rgb,
        highlight: rgb,
        fade_in: float(14),
        fade_out: float(18),
        hold: float(22),
        effect_time: float(26),
        text: String::from_utf8_lossy(text_bytes).into_owned(),
    })
}

#[cfg(test)]
mod protocol_248_tests {
    use super::*;
    use crate::bits::BitWriter;

    fn pings(slot_bits: u32, slots: &[u32]) -> Vec<u8> {
        let mut writer = BitWriter::default();
        for &slot in slots {
            writer.bits(1, 1);
            writer.bits(slot, slot_bits);
            writer.bits(40, 12);
            writer.bits(0, 7);
        }
        writer.bits(0, 1);
        let mut bytes = vec![svc::PINGS];
        bytes.extend(writer.into_bytes());
        bytes
    }

    fn client_with_protocol(protocol: i32) -> Client {
        let mut client = Client::default();
        client.server = Some(ServerInfo {
            max_clients: 100,
            protocol,
            ..ServerInfo::default()
        });
        client
    }

    #[test]
    fn extended_protocol_reads_seven_bit_ping_slots() {
        let mut client = client_with_protocol(EXTENDED_PROTOCOL_VERSION);
        client.read_message(&pings(7, &[0, 32, 99]), 1).unwrap();
        assert_eq!(client.pings.get(&99), Some(&40));
        assert_eq!(client.pings.get(&32), Some(&40));
    }

    #[test]
    fn legacy_protocol_keeps_five_bit_ping_slots() {
        let mut client = client_with_protocol(PROTOCOL_VERSION);
        client.read_message(&pings(5, &[0, 31]), 1).unwrap();
        assert_eq!(client.pings.get(&31), Some(&40));
    }

    #[test]
    fn director_message_becomes_dhud_text() {
        let mut data = vec![6u8, 0];
        data.extend(0x0033_66FFu32.to_le_bytes());
        for value in [0.25f32, -1.0, 0.5, 1.0, 5.0, 0.0] {
            data.extend(value.to_le_bytes());
        }
        data.extend(b"hello\0");
        let message = parse_director_message(&data).unwrap();
        assert_eq!(message.color, [0xFF, 0x66, 0x33, 255]);
        assert_eq!(message.position, [0.25, -1.0]);
        assert_eq!(message.hold, 5.0);
        assert_eq!(message.text, "hello");
    }
}

#[cfg(test)]
mod static_tests {
    use super::*;

    #[test]
    fn a_static_entity_is_read_whole() {
        let mut bytes = vec![7, 0, 2, 0, 0, 0, 1];
        for coord in [80i16, -16, 8] {
            bytes.extend_from_slice(&coord.to_le_bytes());
            bytes.push(64);
        }
        bytes.extend_from_slice(&[5, 128, 1, 2, 3, 0, 99]);
        let mut reader = BitReader::new(&bytes);
        let state = read_static(&mut reader).unwrap();
        assert_eq!(state.model_index, 7);
        assert_eq!(state.origin, [10.0, -2.0, 1.0]);
        assert_eq!(state.angles, [90.0; 3]);
        assert_eq!(state.render_amount, 128);
        assert_eq!(reader.u8().unwrap(), 99);
    }
}
