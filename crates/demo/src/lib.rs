//! GoldSrc demos (`.dem`, demo protocol 5): a header, a directory of
//! segments, and in each segment a run of frames. Most frames carry one
//! server network message as the client received it, with the view the
//! client drew that frame from.

use std::fmt;

const MAGIC: &[u8; 8] = b"HLDEMO\0\0";
pub const DEMO_PROTOCOL: i32 = 5;
const HEADER_SIZE: usize = 544;
const PATH_SIZE: usize = 260;
const DESCRIPTION_SIZE: usize = 64;
const ENTRY_SIZE: usize = 92;
/// The directory never holds more segments than this.
const MAX_ENTRIES: usize = 1024;
const COMMAND_SIZE: usize = 64;
/// `demo_info_t` and the seven netchan sequence numbers after it.
const DEMO_INFO_SIZE: usize = 436;
const SEQUENCE_INFO_SIZE: usize = 7 * 4;
/// `event_args_t`.
const EVENT_ARGS_SIZE: usize = 72;
/// The largest network message a frame may carry, `MAX_POSSIBLE_MSG`.
const MAX_MESSAGE: usize = 65536;

#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    pub demo_protocol: i32,
    pub net_protocol: i32,
    pub map_name: String,
    pub game_dir: String,
    pub map_crc: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentKind {
    /// Everything needed to spawn into the server: the signon messages.
    Startup,
    Normal,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub kind: SegmentKind,
    pub description: String,
    pub flags: i32,
    pub cd_track: i32,
    pub track_time: f32,
    pub frames: Vec<Frame>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// Seconds since the segment started playing.
    pub time: f32,
    /// The client frame it was written in.
    pub number: i32,
    pub data: FrameData,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FrameData {
    /// A server message and the view the client drew with it.
    Message {
        info: Box<DemoInfo>,
        /// The packet number the client got the message as, which delta
        /// compressed messages refer back to.
        incoming_sequence: i32,
        message: Vec<u8>,
    },
    /// Playback time starts counting here.
    StartTime,
    ConsoleCommand(String),
    ClientData {
        origin: [f32; 3],
        view_angles: [f32; 3],
        weapon_bits: i32,
        fov: f32,
    },
    /// The segment ends here.
    NextSection,
    Event {
        flags: i32,
        index: i32,
        delay: f32,
        args: EventArgs,
    },
    WeaponAnim {
        sequence: i32,
        body: i32,
    },
    Sound {
        channel: i32,
        sample: String,
        attenuation: f32,
        volume: f32,
        flags: i32,
        pitch: i32,
    },
    /// Data the client library stored for itself.
    Payload(Vec<u8>),
}

/// The parts of `ref_params_t` and the rest of `demo_info_t` the engine
/// and client library use on playback.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DemoInfo {
    pub timestamp: f32,
    pub view_origin: [f32; 3],
    pub view_angles: [f32; 3],
    pub frame_time: f32,
    pub time: f32,
    pub intermission: i32,
    pub paused: i32,
    pub spectator: i32,
    pub on_ground: i32,
    pub water_level: i32,
    pub sim_velocity: [f32; 3],
    pub sim_origin: [f32; 3],
    pub view_height: [f32; 3],
    pub ideal_pitch: f32,
    pub client_view_angles: [f32; 3],
    pub health: i32,
    pub crosshair_angle: [f32; 3],
    pub view_size: f32,
    pub punch_angle: [f32; 3],
    pub max_clients: i32,
    pub view_entity: i32,
    pub player_number: i32,
    pub max_entities: i32,
    pub command: UserCommand,
    pub sky_name: String,
    pub view: [f32; 3],
    pub view_model: i32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct UserCommand {
    pub lerp_msec: i16,
    pub msec: u8,
    pub view_angles: [f32; 3],
    pub forward_move: f32,
    pub side_move: f32,
    pub up_move: f32,
    pub light_level: u8,
    pub buttons: u16,
    pub impulse: u8,
    pub weapon_select: u8,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EventArgs {
    pub flags: i32,
    pub entity: i32,
    pub origin: [f32; 3],
    pub angles: [f32; 3],
    pub velocity: [f32; 3],
    pub ducking: i32,
    pub float_params: [f32; 2],
    pub int_params: [i32; 2],
    pub bool_params: [i32; 2],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Demo {
    pub header: Header,
    pub segments: Vec<Segment>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DemoError {
    BadMagic,
    BadProtocol(i32),
    /// The recording stopped before it wrote its directory.
    Unfinished,
    /// A record runs past the end of the file or its segment.
    Truncated(&'static str),
    Bad(&'static str),
    /// A frame type the format does not have.
    UnknownFrame {
        segment: usize,
        kind: u8,
    },
}

impl fmt::Display for DemoError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            DemoError::BadMagic => write!(f, "not a GoldSrc demo"),
            DemoError::BadProtocol(version) => write!(f, "demo protocol {version}, not 5"),
            DemoError::Unfinished => {
                write!(f, "the recording was not finished, it has no directory")
            }
            DemoError::Truncated(what) => write!(f, "{what} runs past the end of its data"),
            DemoError::Bad(what) => write!(f, "bad {what}"),
            DemoError::UnknownFrame { segment, kind } => {
                write!(f, "unknown frame type {kind} in segment {segment}")
            }
        }
    }
}

impl std::error::Error for DemoError {}

/// Little-endian reads that fail past the end of `data`.
struct Cursor<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, len: usize, what: &'static str) -> Result<&'a [u8], DemoError> {
        let end = self
            .at
            .checked_add(len)
            .filter(|&end| end <= self.data.len())
            .ok_or(DemoError::Truncated(what))?;
        let bytes = &self.data[self.at..end];
        self.at = end;
        Ok(bytes)
    }

    fn array<const N: usize>(&mut self, what: &'static str) -> Result<[u8; N], DemoError> {
        Ok(self.take(N, what)?.try_into().unwrap())
    }

    fn u8(&mut self, what: &'static str) -> Result<u8, DemoError> {
        Ok(self.array::<1>(what)?[0])
    }

    fn u16(&mut self, what: &'static str) -> Result<u16, DemoError> {
        self.array(what).map(u16::from_le_bytes)
    }

    fn i16(&mut self, what: &'static str) -> Result<i16, DemoError> {
        self.array(what).map(i16::from_le_bytes)
    }

    fn i32(&mut self, what: &'static str) -> Result<i32, DemoError> {
        self.array(what).map(i32::from_le_bytes)
    }

    fn u32(&mut self, what: &'static str) -> Result<u32, DemoError> {
        self.array(what).map(u32::from_le_bytes)
    }

    fn f32(&mut self, what: &'static str) -> Result<f32, DemoError> {
        self.array(what).map(f32::from_le_bytes)
    }

    fn vec3(&mut self, what: &'static str) -> Result<[f32; 3], DemoError> {
        Ok([self.f32(what)?, self.f32(what)?, self.f32(what)?])
    }

    fn skip(&mut self, len: usize, what: &'static str) -> Result<(), DemoError> {
        self.take(len, what).map(|_| ())
    }

    /// A NUL-padded string field.
    fn string(&mut self, len: usize, what: &'static str) -> Result<String, DemoError> {
        Ok(c_string(self.take(len, what)?))
    }

    fn length(&mut self, limit: usize, what: &'static str) -> Result<usize, DemoError> {
        usize::try_from(self.i32(what)?)
            .ok()
            .filter(|&len| len <= limit)
            .ok_or(DemoError::Bad(what))
    }
}

fn c_string(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

pub fn parse(data: &[u8]) -> Result<Demo, DemoError> {
    if data.len() < HEADER_SIZE || &data[..8] != MAGIC {
        return Err(DemoError::BadMagic);
    }

    let mut cursor = Cursor { data, at: 8 };
    let demo_protocol = cursor.i32("header")?;
    if demo_protocol != DEMO_PROTOCOL {
        return Err(DemoError::BadProtocol(demo_protocol));
    }
    let header = Header {
        demo_protocol,
        net_protocol: cursor.i32("header")?,
        map_name: cursor.string(PATH_SIZE, "header")?,
        game_dir: cursor.string(PATH_SIZE, "header")?,
        map_crc: cursor.u32("header")?,
    };
    let directory =
        usize::try_from(cursor.i32("header")?).map_err(|_| DemoError::Bad("directory offset"))?;

    if directory == 0 {
        return Err(DemoError::Unfinished);
    }
    let mut cursor = Cursor {
        data,
        at: directory,
    };
    let count = cursor.length(MAX_ENTRIES, "directory size")?;
    let mut segments = Vec::with_capacity(count);
    for index in 0..count {
        let kind = match cursor.i32("directory")? {
            0 => SegmentKind::Startup,
            _ => SegmentKind::Normal,
        };
        let description = cursor.string(DESCRIPTION_SIZE, "directory")?;
        let flags = cursor.i32("directory")?;
        let cd_track = cursor.i32("directory")?;
        let track_time = cursor.f32("directory")?;
        let _frame_count = cursor.i32("directory")?;
        let offset = usize::try_from(cursor.i32("directory")?)
            .map_err(|_| DemoError::Bad("segment offset"))?;
        let length = usize::try_from(cursor.i32("directory")?)
            .map_err(|_| DemoError::Bad("segment length"))?;

        let end = offset
            .checked_add(length)
            .filter(|&end| end <= data.len())
            .ok_or(DemoError::Truncated("segment"))?;
        let frames = read_frames(&data[..end], offset, index)?;

        segments.push(Segment {
            kind,
            description,
            flags,
            cd_track,
            track_time,
            frames,
        });
    }
    debug_assert_eq!(ENTRY_SIZE, 4 + DESCRIPTION_SIZE + 6 * 4);

    Ok(Demo { header, segments })
}

/// Frames from `start` up to and including the one that ends the segment,
/// or to the end of `data`.
fn read_frames(data: &[u8], start: usize, segment: usize) -> Result<Vec<Frame>, DemoError> {
    let mut cursor = Cursor { data, at: start };
    let mut frames = Vec::new();

    while cursor.at < data.len() {
        let kind = cursor.u8("frame header")?;
        let time = cursor.f32("frame header")?;
        let number = cursor.i32("frame header")?;

        let frame_data = match kind {
            0 | 1 => {
                let info = read_info(&mut cursor)?;
                let incoming_sequence = cursor.i32("sequence info")?;
                cursor.skip(SEQUENCE_INFO_SIZE - 4, "sequence info")?;
                let len = cursor.length(MAX_MESSAGE, "message length")?;
                FrameData::Message {
                    info: Box::new(info),
                    incoming_sequence,
                    message: cursor.take(len, "message")?.to_vec(),
                }
            }
            2 => FrameData::StartTime,
            3 => FrameData::ConsoleCommand(cursor.string(COMMAND_SIZE, "console command")?),
            4 => FrameData::ClientData {
                origin: cursor.vec3("client data")?,
                view_angles: cursor.vec3("client data")?,
                weapon_bits: cursor.i32("client data")?,
                fov: cursor.f32("client data")?,
            },
            5 => FrameData::NextSection,
            6 => FrameData::Event {
                flags: cursor.i32("event")?,
                index: cursor.i32("event")?,
                delay: cursor.f32("event")?,
                args: read_event_args(&mut cursor)?,
            },
            7 => FrameData::WeaponAnim {
                sequence: cursor.i32("weapon animation")?,
                body: cursor.i32("weapon animation")?,
            },
            8 => {
                let channel = cursor.i32("sound")?;
                let len = cursor.length(MAX_MESSAGE, "sound name length")?;
                FrameData::Sound {
                    channel,
                    sample: c_string(cursor.take(len, "sound")?),
                    attenuation: cursor.f32("sound")?,
                    volume: cursor.f32("sound")?,
                    flags: cursor.i32("sound")?,
                    pitch: cursor.i32("sound")?,
                }
            }
            9 => {
                let len = cursor.length(MAX_MESSAGE, "payload length")?;
                FrameData::Payload(cursor.take(len, "payload")?.to_vec())
            }
            _ => return Err(DemoError::UnknownFrame { segment, kind }),
        };

        let ends = frame_data == FrameData::NextSection;
        frames.push(Frame {
            time,
            number,
            data: frame_data,
        });
        if ends {
            break;
        }
    }

    Ok(frames)
}

fn read_info(cursor: &mut Cursor) -> Result<DemoInfo, DemoError> {
    let start = cursor.at;
    const WHAT: &str = "demo info";

    let timestamp = cursor.f32(WHAT)?;
    let view_origin = cursor.vec3(WHAT)?;
    let view_angles = cursor.vec3(WHAT)?;
    // forward, right, up
    cursor.skip(9 * 4, WHAT)?;
    let frame_time = cursor.f32(WHAT)?;
    let time = cursor.f32(WHAT)?;
    let intermission = cursor.i32(WHAT)?;
    let paused = cursor.i32(WHAT)?;
    let spectator = cursor.i32(WHAT)?;
    let on_ground = cursor.i32(WHAT)?;
    let water_level = cursor.i32(WHAT)?;
    let sim_velocity = cursor.vec3(WHAT)?;
    let sim_origin = cursor.vec3(WHAT)?;
    let view_height = cursor.vec3(WHAT)?;
    let ideal_pitch = cursor.f32(WHAT)?;
    let client_view_angles = cursor.vec3(WHAT)?;
    let health = cursor.i32(WHAT)?;
    let crosshair_angle = cursor.vec3(WHAT)?;
    let view_size = cursor.f32(WHAT)?;
    let punch_angle = cursor.vec3(WHAT)?;
    let max_clients = cursor.i32(WHAT)?;
    let view_entity = cursor.i32(WHAT)?;
    let player_number = cursor.i32(WHAT)?;
    let max_entities = cursor.i32(WHAT)?;
    // demoplayback, hardware, smoothing, two pointers, viewport, nextView,
    // onlyClientDraw
    cursor.skip(3 * 4 + 2 * 4 + 4 * 4 + 2 * 4, WHAT)?;

    let lerp_msec = cursor.i16(WHAT)?;
    let msec = cursor.u8(WHAT)?;
    cursor.skip(1, WHAT)?;
    let command_angles = cursor.vec3(WHAT)?;
    let forward_move = cursor.f32(WHAT)?;
    let side_move = cursor.f32(WHAT)?;
    let up_move = cursor.f32(WHAT)?;
    let light_level = cursor.u8(WHAT)?;
    cursor.skip(1, WHAT)?;
    let buttons = cursor.u16(WHAT)?;
    let impulse = cursor.u8(WHAT)?;
    let weapon_select = cursor.u8(WHAT)?;
    // padding, impact index and position
    cursor.skip(2 + 4 + 12, WHAT)?;

    // movevars: 17 numbers before the sky name, 8 after
    cursor.skip(17 * 4, WHAT)?;
    let sky_name = cursor.string(32, WHAT)?;
    cursor.skip(8 * 4, WHAT)?;

    let view = cursor.vec3(WHAT)?;
    let view_model = cursor.i32(WHAT)?;
    debug_assert_eq!(cursor.at - start, DEMO_INFO_SIZE);

    Ok(DemoInfo {
        timestamp,
        view_origin,
        view_angles,
        frame_time,
        time,
        intermission,
        paused,
        spectator,
        on_ground,
        water_level,
        sim_velocity,
        sim_origin,
        view_height,
        ideal_pitch,
        client_view_angles,
        health,
        crosshair_angle,
        view_size,
        punch_angle,
        max_clients,
        view_entity,
        player_number,
        max_entities,
        command: UserCommand {
            lerp_msec,
            msec,
            view_angles: command_angles,
            forward_move,
            side_move,
            up_move,
            light_level,
            buttons,
            impulse,
            weapon_select,
        },
        sky_name,
        view,
        view_model,
    })
}

fn read_event_args(cursor: &mut Cursor) -> Result<EventArgs, DemoError> {
    let start = cursor.at;
    const WHAT: &str = "event";

    let args = EventArgs {
        flags: cursor.i32(WHAT)?,
        entity: cursor.i32(WHAT)?,
        origin: cursor.vec3(WHAT)?,
        angles: cursor.vec3(WHAT)?,
        velocity: cursor.vec3(WHAT)?,
        ducking: cursor.i32(WHAT)?,
        float_params: [cursor.f32(WHAT)?, cursor.f32(WHAT)?],
        int_params: [cursor.i32(WHAT)?, cursor.i32(WHAT)?],
        bool_params: [cursor.i32(WHAT)?, cursor.i32(WHAT)?],
    };
    debug_assert_eq!(cursor.at - start, EVENT_ARGS_SIZE);

    Ok(args)
}
