//! Plays a demo back: reads its messages as their time comes, shows the
//! view the recording client drew, and places what the server sent.

use std::collections::HashMap;
use std::error::Error;

use demo::{Frame, FrameData, SegmentKind};
use glam::Vec3;
use protocol::client::{Client, Event, ResourceKind};
use protocol::state::{ENTITY_BEAM, EntityState, Fields};
use protocol::temp_entity::{TempEntity, kind};

use crate::beams::Beams;
use crate::brush_entities::BrushEntities;
use crate::camera::Camera;
use crate::effects::Effects;
use crate::entity_tracks::{EntityTracks, INTERPOLATION_DELAY, model_lerps};
use crate::game_files::GameFiles;
use crate::live_hud::LiveHud;
use crate::player_animation::PlayerAnimation;
use crate::render_fx::{Render, RenderMode};
use crate::sprites::{SpriteDraw, SpriteEntity, SpriteScene, View};
use crate::studio_models::{Attachments, ModelEntity, StudioScene, Worn};
use crate::temp_entities::TempEntities;
use crate::weapon_events::{EventArgs, PlayerBox};
use crate::world_trace::WorldTrace;
use studio::pose::{AnimationState, Transition, sequence_frame};

const MOVETYPE_FOLLOW: i32 = 12;
const KNIFE_ID: i32 = 29;
const OBSERVER_CHASE_LOCKED: i32 = 1;
const OBSERVER_CHASE_FREE: i32 = 2;
const EF_NODRAW: i32 = 128;
/// The entity jumps to where it is rather than gliding there.
const EF_NOINTERP: i32 = 32;
/// A light all around the entity.
const EF_BRIGHTLIGHT: i32 = 4;
/// A player's flashlight.
const EF_DIMLIGHT: i32 = 8;

/// `OBS_IN_EYE`: a spectator looking through the eyes of the player
/// `iuser2` of its client data.
const OBSERVER_IN_EYE: i32 = 4;

/// How long a model takes to fade from its old sequence into a new one.
const SEQUENCE_BLEND_TIME: f32 = 0.2;

/// `sv_maxvelocity` when the server has not said.
const DEFAULT_MAX_VELOCITY: f32 = 2000.0;
/// `sv_gravity` when the server has not said.
const DEFAULT_GRAVITY: f32 = 800.0;
/// An event played this much after its time was passed over by a jump.
const LATE_EVENT: f32 = 0.5;
/// The span a player's speed is measured over.
const VELOCITY_SPAN: f32 = 0.05;

/// What a model index of the server stands for here.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NetModel {
    Missing,
    /// An index into `BrushEntities::list`.
    Brush(usize),
    Studio(usize),
    Sprite(usize),
}

/// The view of one message frame.
#[derive(Clone, Copy)]
struct ViewSample {
    time: f32,
    origin: Vec3,
    angles: Vec3,
}

const SOUND_SENTENCE: u32 = 1 << 4;
const SOUND_STOP: u32 = 1 << 5;
const SOUND_CHANGE_VOLUME: u32 = 1 << 6;
const SOUND_CHANGE_PITCH: u32 = 1 << 7;

/// A sound the demo plays.
struct HeardSound {
    name: String,
    entity: usize,
    channel: i32,
    /// `None` for the recording client's own, heard where it was.
    origin: Option<Vec3>,
    volume: f32,
    attenuation: f32,
    pitch: i32,
    flags: u32,
}

pub struct DemoPlayer {
    /// `ex_interp`: entities are drawn this many seconds in the past.
    pub interp: f32,
    /// The frames after loading, played by their time.
    frames: Vec<Frame>,
    next: usize,
    client: Client,
    models: Vec<NetModel>,
    /// Viewmodels built right handed, where the others are left handed.
    right_handed: Vec<usize>,
    /// For each carried `p_` model, by network index, the `v_` model that
    /// shows the same weapon in the hands.
    view_of_carried: HashMap<usize, usize>,
    /// The server time of the last message, and the demo time it came at.
    server_time: f32,
    message_time: f32,
    view: Option<ViewSample>,
    /// Set when a message could not be read; playback stops there.
    stopped: bool,
    /// Player models by the name in the player's info, such as `urban`.
    player_models: HashMap<String, usize>,
    players: HashMap<usize, PlayerAnimation>,
    tracks: EntityTracks,
    /// The frame each model showed last, the one a new sequence fades
    /// in from.
    shown_frames: HashMap<u16, f32>,
    /// Light style patterns received and not yet taken.
    light_styles: Vec<(u8, String)>,
    /// The client time of the last placement, for advancing the players.
    placed_at: Option<f32>,
    /// Temp entities received and not yet started, with the server time
    /// they came at.
    new_temp_entities: Vec<(f32, TempEntity)>,
    /// Sounds heard since the last placement.
    new_sounds: Vec<HeardSound>,
    /// Sound precache indices to their names.
    sound_names: HashMap<u16, String>,
    temp_entities: TempEntities,
    beams: Beams,
    /// The entities of the last packet that are beams, not models.
    beam_entities: Vec<EntityState>,
    /// Where each entity of the last packet was placed, which beams
    /// start and end at.
    origins: HashMap<usize, Vec3>,
    /// Event scripts by event index, such as `events/ak47.sc`.
    event_scripts: HashMap<u16, String>,
    /// Events received and not yet played.
    events: Vec<QueuedEvent>,
    /// User messages of the loading segment, until a HUD reads them.
    startup_messages: Vec<Event>,
    /// The local player's latest shot, until the view takes it.
    pub local_shot: Option<crate::weapon_events::LocalShot>,
}

/// An event waiting for its time to play.
struct QueuedEvent {
    fire_time: f32,
    index: u16,
    args: EventArgs,
}

/// A demo opened: its player, and the map it was recorded on.
pub struct OpenDemo {
    pub player: DemoPlayer,
    /// As the demo header names it, such as `de_dust2`.
    pub map: String,
    pub game_dir: String,
}

impl DemoPlayer {
    /// Reads the demo and the messages of its loading segment, which hold
    /// what the client got before the game started.
    pub fn open(data: &[u8]) -> Result<OpenDemo, Box<dyn Error>> {
        let demo = demo::parse(data)?;
        let mut client = Client::default();
        let mut frames = Vec::new();
        let mut light_styles = Vec::new();
        let mut startup_messages = Vec::new();

        for segment in demo.segments {
            match segment.kind {
                SegmentKind::Startup => {
                    for frame in &segment.frames {
                        if let FrameData::Message {
                            incoming_sequence,
                            message,
                            ..
                        } = &frame.data
                        {
                            for event in client.read_message(message, *incoming_sequence)? {
                                match event {
                                    Event::LightStyle { index, pattern } => {
                                        light_styles.push((index, pattern));
                                    }
                                    Event::UserMessage { .. } => startup_messages.push(event),
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                SegmentKind::Normal => frames.extend(segment.frames),
            }
        }

        let mut player = Self::new(frames, client, light_styles);
        player.startup_messages = startup_messages;
        Ok(OpenDemo {
            player,
            map: demo.header.map_name,
            game_dir: demo.header.game_dir,
        })
    }

    /// Creates the shared scene state for a stream of server messages.
    pub fn live() -> Self {
        Self::new(Vec::new(), Client::default(), Vec::new())
    }

    fn new(frames: Vec<Frame>, client: Client, light_styles: Vec<(u8, String)>) -> Self {
        Self {
            interp: INTERPOLATION_DELAY,
            frames,
            next: 0,
            client,
            models: Vec::new(),
            right_handed: Vec::new(),
            view_of_carried: HashMap::new(),
            server_time: 0.0,
            message_time: 0.0,
            view: None,
            stopped: false,
            player_models: HashMap::new(),
            players: HashMap::new(),
            tracks: EntityTracks::default(),
            shown_frames: HashMap::new(),
            light_styles,
            placed_at: None,
            new_temp_entities: Vec::new(),
            new_sounds: Vec::new(),
            sound_names: HashMap::new(),
            temp_entities: TempEntities::default(),
            beams: Beams::default(),
            beam_entities: Vec::new(),
            origins: HashMap::new(),
            event_scripts: HashMap::new(),
            events: Vec::new(),
            startup_messages: Vec::new(),
            local_shot: None,
        }
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    /// Parse an incoming message, placing its effects on the same clock as demo playback.
    pub fn receive(
        &mut self,
        message: &[u8],
        sequence: i32,
        seconds: f32,
    ) -> Result<Vec<Event>, protocol::ProtocolError> {
        let events = self.client.read_message(message, sequence)?;
        self.apply_events(&events, seconds);
        Ok(events)
    }

    /// Seconds of playback.
    pub fn duration(&self) -> f32 {
        self.frames.last().map_or(0.0, |frame| frame.time)
    }

    /// Loads every model and sprite the server precached and finds the
    /// brush entity of each inline model, before the renderer uploads them.
    pub fn load_models(
        &mut self,
        files: &GameFiles,
        brushes: &BrushEntities,
        studio: &mut StudioScene,
        sprites: &mut SpriteScene,
    ) {
        for resource in &self.client.resources {
            if resource.kind == ResourceKind::Sound {
                self.sound_names
                    .insert(resource.index, resource.name.clone());
            }
            if resource.kind == ResourceKind::EventScript {
                self.event_scripts
                    .insert(resource.index, resource.name.to_ascii_lowercase());
            }
            if !matches!(resource.kind, ResourceKind::Model | ResourceKind::World) {
                continue;
            }
            let name = resource.name.to_ascii_lowercase();
            let model = if let Some(number) = name.strip_prefix('*') {
                let number: Option<usize> = number.parse().ok();
                brushes
                    .list
                    .iter()
                    .position(|entity| Some(entity.model) == number)
                    .map(NetModel::Brush)
            } else if name.ends_with(".mdl") {
                studio.load(files, &name).map(NetModel::Studio)
            } else if name.ends_with(".spr") {
                sprites.load(files, &name).map(NetModel::Sprite)
            } else {
                None
            };

            if let Some(NetModel::Studio(model)) = model
                && built_right_handed(&name)
            {
                self.right_handed.push(model);
            }

            let index = usize::from(resource.index);
            if self.models.len() <= index {
                self.models.resize(index + 1, NetModel::Missing);
            }
            self.models[index] = model.unwrap_or(NetModel::Missing);

            // `models/p_usp.mdl`, or a server's own, has its `v_` twin.
            if let Some((folder, file)) = name.rsplit_once('/')
                && let Some(weapon) = file.strip_prefix("p_")
            {
                let twin = format!("{folder}/v_{weapon}");
                if let Some(model) = studio.load(files, &twin) {
                    if built_right_handed(&twin) {
                        self.right_handed.push(model);
                    }
                    self.view_of_carried.insert(index, model);
                }
            }
        }

        // A player is drawn with the model its info names, which the
        // server need not have precached.
        let names: Vec<String> = self
            .client
            .resources
            .iter()
            .filter_map(|resource| player_model_name(&resource.name.to_ascii_lowercase()))
            .chain(
                self.client
                    .user_info
                    .values()
                    .filter_map(|info| info_value(info, "model"))
                    .map(str::to_ascii_lowercase),
            )
            .collect();
        for name in names {
            if self.player_models.contains_key(&name) {
                continue;
            }
            if let Some(model) = studio.load(files, &player_model_path(&name)) {
                self.player_models.insert(name, model);
            }
        }
    }

    pub fn studio_model(&self, index: i32) -> Option<usize> {
        match self.models.get(usize::try_from(index).ok()?)? {
            NetModel::Studio(model) => Some(*model),
            _ => None,
        }
    }

    /// The player whose eyes the view is in, when observing.
    pub fn watched_in_eye(&self) -> Option<usize> {
        self.client
            .client_data()
            .filter(|data| data.i32("iuser1") == OBSERVER_IN_EYE)
            .and_then(|data| usize::try_from(data.i32("iuser2")).ok())
    }

    pub fn set_hltv_view(&mut self, mode: i32, target: u16, origin: Vec3) {
        self.client.set_hltv_view(mode, target, origin.to_array());
    }

    /// The living players of the latest packet, for an HLTV observer.
    pub fn living_players(&self) -> Vec<(u16, String)> {
        self.client
            .entities()
            .filter(|state| (1..=32).contains(&state.number) && state.solid != 0)
            .map(|state| {
                let name = self
                    .client
                    .user_info
                    .get(&((state.number - 1) as u8))
                    .and_then(|info| info_value(info, "name"))
                    .unwrap_or_default();
                (state.number, name.to_owned())
            })
            .collect()
    }

    /// The hands to show while looking through another player's eyes: the
    /// server names only the weapon they carry.
    pub fn watched_view_model(&self) -> Option<usize> {
        let watched = self.watched_in_eye()?;
        let state = self
            .client
            .entities()
            .find(|state| usize::from(state.number) == watched)?;
        let carried = usize::try_from(state.weapon_model).ok()?;
        self.view_of_carried.get(&carried).copied()
    }

    /// Whether viewmodel `model` is flipped to sit in the wanted hand.
    pub fn mirrors_view(&self, model: usize, right_hand: bool) -> bool {
        // The knife's models are built for the right hand, a server's own
        // too, wherever it keeps them.
        let knife = self
            .client
            .client_data()
            .is_some_and(|data| data.i32("m_iId") == KNIFE_ID);
        right_hand != (knife || self.right_handed.contains(&model))
    }

    /// The animation the server says the hands in view play: the watched
    /// player's when looking through their eyes.
    pub fn server_weapon_anim(&self) -> u8 {
        self.client
            .client_data()
            .and_then(|data| u8::try_from(data.i32("weaponanim")).ok())
            .unwrap_or(0)
    }

    /// Whether the body of the player watched in eye is reloading.
    pub fn watched_reloading(&self, models: &[studio::StudioModel], min_models: bool) -> bool {
        let Some(watched) = self.watched_in_eye() else {
            return false;
        };
        let Some(state) = self
            .client
            .entities()
            .find(|state| usize::from(state.number) == watched)
        else {
            return false;
        };
        watched
            .checked_sub(1)
            .and_then(|slot| self.player_model_for(slot, min_models))
            .and_then(|model| models.get(model))
            .zip(usize::try_from(state.sequence).ok())
            .and_then(|(model, sequence)| model.sequences.get(sequence))
            .is_some_and(|sequence| sequence.label.contains("reload"))
    }

    /// The boxes bullets and blades can strike.
    pub fn player_boxes(&self) -> Vec<PlayerBox> {
        let max_clients = self.client.max_clients();
        self.client
            .entities()
            // Shots pass through a player the server made not solid.
            .filter(|state| {
                (1..=max_clients).contains(&usize::from(state.number)) && state.solid != 0
            })
            .map(|state| {
                let number = usize::from(state.number);
                let origin = self.origins.get(&number).copied();
                PlayerBox::at(
                    number,
                    origin.unwrap_or(Vec3::from_array(state.origin)),
                    state.use_hull == 1,
                )
            })
            .collect()
    }

    pub fn is_local_weapon_event(
        &self,
        index: u16,
        packet: Option<u16>,
        args: Option<&Fields>,
    ) -> bool {
        let Some(script) = self.event_scripts.get(&index) else {
            return false;
        };
        let Some(server) = &self.client.server else {
            return false;
        };
        crate::weapon_events::is_weapon(script)
            && self
                .complete_event(packet, args)
                .is_some_and(|event| event.entity == usize::from(server.player_number) + 1)
    }

    /// Reads the messages due by `seconds` of playback, into `hud` too
    /// when there is one.
    pub fn advance(&mut self, seconds: f32, mut hud: Option<&mut LiveHud>) {
        if let Some(hud) = hud.as_deref_mut() {
            for event in self.startup_messages.drain(..) {
                crate::bench::feed_hud(hud, &event, &self.client);
            }
        }
        while !self.stopped
            && self.next < self.frames.len()
            && self.frames[self.next].time <= seconds
        {
            let frame = &self.frames[self.next];
            self.next += 1;
            // The recording client's own sounds, heard where it was.
            if let FrameData::Sound {
                channel,
                sample,
                attenuation,
                volume,
                pitch,
                flags,
            } = &frame.data
            {
                self.new_sounds.push(HeardSound {
                    name: sample.clone(),
                    entity: 0,
                    channel: *channel,
                    origin: None,
                    volume: *volume,
                    attenuation: *attenuation,
                    pitch: *pitch,
                    flags: *flags as u32,
                });
            }
            // The recording client's own events, which it predicted
            // instead of getting them from the server.
            if let FrameData::Event {
                index, delay, args, ..
            } = &frame.data
            {
                if let Ok(index) = u16::try_from(*index) {
                    self.events.push(QueuedEvent {
                        fire_time: self.server_time + delay.max(0.0),
                        index,
                        args: EventArgs {
                            entity: usize::try_from(args.entity).unwrap_or(0),
                            origin: Vec3::from_array(args.origin),
                            angles: Vec3::from_array(args.angles),
                            velocity: Vec3::from_array(args.velocity),
                            ducking: args.ducking == 1,
                            float_params: args.float_params,
                            int_params: args.int_params,
                            bool_params: args.bool_params.map(|value| value != 0),
                        },
                    });
                }
                continue;
            }
            let FrameData::Message {
                info,
                incoming_sequence,
                message,
            } = &frame.data
            else {
                continue;
            };

            let seconds = frame.time;
            let view = ViewSample {
                time: seconds,
                origin: Vec3::from_array(info.view_origin),
                angles: Vec3::from_array(info.view_angles),
            };
            match self.client.read_message(message, *incoming_sequence) {
                Ok(events) => {
                    if let Some(hud) = hud.as_deref_mut() {
                        for event in &events {
                            crate::bench::feed_hud(hud, event, &self.client);
                        }
                    }
                    self.apply_events(&events, seconds);
                }
                Err(error) => {
                    eprintln!("demo: message at {seconds:.2} s: {error}; playback stops");
                    self.stopped = true;
                }
            }
            self.view = Some(view);
        }
    }

    fn apply_events(&mut self, events: &[Event], seconds: f32) {
        for event in events.iter().cloned() {
            match event {
                Event::Time(time) => {
                    self.server_time = time;
                    self.message_time = seconds;
                }
                Event::LightStyle { index, pattern } => {
                    self.light_styles.push((index, pattern));
                }
                Event::TempEntity(te) => {
                    self.new_temp_entities.push((self.server_time, te));
                }
                Event::Sound(sound) if sound.flags & SOUND_SENTENCE == 0 => {
                    if let Some(name) = self.sound_names.get(&sound.index) {
                        self.new_sounds.push(HeardSound {
                            name: name.clone(),
                            entity: usize::from(sound.entity),
                            channel: i32::from(sound.channel),
                            origin: Some(Vec3::from_array(sound.origin)),
                            volume: sound.volume,
                            attenuation: sound.attenuation,
                            pitch: i32::from(sound.pitch),
                            flags: sound.flags,
                        });
                    }
                }
                Event::PlaybackEvent {
                    index,
                    packet_index,
                    args,
                    delay,
                } => {
                    if let Some(args) = self.complete_event(packet_index, args.as_ref()) {
                        self.events.push(QueuedEvent {
                            fire_time: self.server_time + delay,
                            index,
                            args,
                        });
                    }
                }
                Event::ReliableEvent { index, args, delay } => {
                    let args = self.complete_event(None, Some(&args));
                    if let Some(args) = args {
                        self.events.push(QueuedEvent {
                            fire_time: self.server_time + delay,
                            index,
                            args,
                        });
                    }
                }
                Event::PacketEntities => {
                    let max_velocity = match self.client.move_vars.max_velocity {
                        0.0 => DEFAULT_MAX_VELOCITY,
                        value => value,
                    };
                    let models = &self.models;
                    self.tracks.update(
                        self.client.entities(),
                        self.server_time,
                        max_velocity,
                        |state| matches!(net_model(models, state), NetModel::Brush(_)),
                    );
                }
                _ => {}
            }
        }
    }

    /// The light style patterns the server set since the last call.
    pub fn take_light_styles(&mut self) -> Vec<(u8, String)> {
        std::mem::take(&mut self.light_styles)
    }

    /// The server's clock at `seconds` of playback: entity animations run
    /// on it.
    pub fn client_time(&self, seconds: f32) -> f32 {
        self.server_time + (seconds - self.message_time).max(0.0)
    }

    /// Where player `number` was a moment ago (`ex_interp`), for a camera
    /// that should track the same pose the model is drawn at.
    pub fn player_pose(&self, number: u16, seconds: f32) -> Option<(Vec3, Vec3)> {
        let time = self.client_time(seconds) - self.interp;
        self.tracks.player(number, time)
    }

    /// The view the recording client drew at `seconds`, blended between
    /// the frames on either side so it moves smoothly at any frame rate.
    pub fn camera(&self, seconds: f32) -> Option<Camera> {
        let last = self.view?;
        let next = self.frames[self.next..]
            .iter()
            .take(16)
            .find_map(|frame| match &frame.data {
                FrameData::Message { info, .. } => Some(ViewSample {
                    time: frame.time,
                    origin: Vec3::from_array(info.view_origin),
                    angles: Vec3::from_array(info.view_angles),
                }),
                _ => None,
            });

        let (origin, angles) = match next {
            Some(next) => blend_views(&last, &next, seconds),
            None => (last.origin, last.angles),
        };

        Some(Camera {
            origin,
            pitch: angles.x,
            yaw: angles.y,
            roll: 0.0,
        })
    }

    /// Puts the entities of the last packet into the scene, in place of
    /// what it showed before.
    pub fn place_entities(
        &mut self,
        time: f32,
        world: &WorldTrace,
        effects: &mut Effects,
        brushes: &mut BrushEntities,
        studio: &mut StudioScene,
        sprites: &mut SpriteScene,
        min_models: bool,
    ) {
        for sound in self.new_sounds.drain(..) {
            let stop = sound.flags & SOUND_STOP != 0;
            let volume = (sound.flags & SOUND_CHANGE_VOLUME != 0).then_some(sound.volume);
            let pitch = (sound.flags & SOUND_CHANGE_PITCH != 0).then_some(sound.pitch);
            if (stop || volume.is_some() || pitch.is_some())
                && let Some(mixer) = &mut effects.sound
                && mixer.alter(
                    &sound.name,
                    sound.entity,
                    sound.channel,
                    stop,
                    volume,
                    pitch,
                )
            {
                continue;
            }
            if stop {
                continue;
            }
            effects.play(
                &sound.name,
                sound.entity,
                sound.channel,
                sound.origin,
                sound.volume,
                sound.attenuation,
                sound.pitch,
            );
        }
        for entity in &mut brushes.list {
            entity.hidden = true;
        }
        studio.entities.clear();
        sprites.entities.clear();
        self.origins.clear();
        self.beam_entities.clear();
        let elapsed = self.placed_at.map_or(0.0, |placed_at| time - placed_at);
        let lerp_time = time - self.interp;
        self.placed_at = Some(time);

        let local_player = self
            .client
            .server
            .as_ref()
            .map(|server| usize::from(server.player_number) + 1);
        // The view is the eyes of the local player, or of the player it
        // watches; the game library leaves that player out.
        let watched = self.watched_in_eye();
        // Where one's own body lies while the death view looks at it. Its
        // entity carries no origin; the client data does.
        let own_body = self
            .client
            .client_data()
            .filter(|data| {
                matches!(
                    data.i32("iuser1"),
                    OBSERVER_CHASE_LOCKED | OBSERVER_CHASE_FREE
                ) && usize::try_from(data.i32("iuser2")).ok() == local_player
            })
            .map(|data| Vec3::from_array(data.vec3("origin")));
        // What follows another entity is put on it once all are placed.
        let mut following = Vec::new();
        // Static entities have no number and never move.
        let statics: Vec<EntityState> = self
            .client
            .statics()
            .iter()
            .map(|state| EntityState {
                effects: state.effects | EF_NOINTERP,
                ..state.clone()
            })
            .collect();
        for state in self.client.entities().chain(&statics) {
            let number = usize::from(state.number);
            if state.move_type == MOVETYPE_FOLLOW
                && let Ok(wearer) = usize::try_from(state.aim_entity)
                && wearer != 0
            {
                if let NetModel::Studio(model) = net_model(&self.models, state) {
                    let worn = Worn {
                        model,
                        skin: i32::from(state.skin).max(0),
                        body: state.body,
                    };
                    following.push((wearer, worn));
                    continue;
                }
            }
            // Others' flashlights and plugins' glows.
            if Some(number) != local_player {
                let at = Vec3::from_array(state.origin);
                let key = i32::from(state.number);
                if state.effects & EF_BRIGHTLIGHT != 0 {
                    let above = at + Vec3::Z * 16.0;
                    effects
                        .dlights
                        .alloc_dynamic(key, above, 400.0, [250; 3], time + 0.001, 0.0);
                } else if state.effects & EF_DIMLIGHT != 0 {
                    // A player's body pitches a third as far as the eyes, the
                    // other way.
                    let pitch = (-state.angles[0] * 3.0).to_radians();
                    let yaw = state.angles[1].to_radians();
                    let forward = Vec3::new(
                        pitch.cos() * yaw.cos(),
                        pitch.cos() * yaw.sin(),
                        -pitch.sin(),
                    );
                    effects.dlights.update_flashlight(
                        key,
                        at + Vec3::Z * 17.0,
                        forward,
                        time,
                        world,
                    );
                }
            }
            // The server sends one's own entity whether or not it is drawn:
            // seen only while dying, not once watching as an observer.
            let own = Some(number) == local_player;
            let own_hidden =
                own && (own_body.is_none() || state.effects & EF_NODRAW != 0 || state.solid != 0);
            if own_hidden || Some(number) == watched {
                self.origins.insert(number, Vec3::from_array(state.origin));
                continue;
            }
            // A laser's angles are its far end: no model to stand up.
            if state.entity_type & ENTITY_BEAM != 0 {
                self.origins.insert(number, Vec3::from_array(state.origin));
                self.beam_entities.push(state.clone());
                continue;
            }
            let model = net_model(&self.models, state);
            // A server hides a thing from one player by this flag, as
            // `AddToFullPack` hooks do. A brush stays in the way all the same.
            let nodraw = state.effects & EF_NODRAW != 0;
            if nodraw && !matches!(model, NetModel::Brush(_)) {
                self.origins.insert(number, Vec3::from_array(state.origin));
                continue;
            }
            let mut origin = Vec3::from_array(state.origin);
            let mut angles = Vec3::from_array(state.angles);
            angles = angles.map(|angle| {
                if angle > 180.0 {
                    angle - 360.0
                } else if angle < -180.0 {
                    angle + 360.0
                } else {
                    angle
                }
            });
            let render = render(state);
            let is_player = (1..=self.client.max_clients()).contains(&number);
            let model = match model {
                NetModel::Studio(_) | NetModel::Missing if is_player => self
                    .player_model_for(number - 1, min_models)
                    .map_or(model, NetModel::Studio),
                _ => model,
            };

            // Smoothing is for games with more than one player.
            if self.client.max_clients() > 1 {
                let lerped = if is_player {
                    self.tracks.player(state.number, lerp_time)
                } else {
                    self.tracks.model(state.number, lerp_time)
                };
                let smoothed = state.effects & EF_NOINTERP == 0
                    && (is_player
                        || matches!(model, NetModel::Brush(_))
                        || model_lerps(state.move_type));
                match lerped {
                    Some((at, facing)) if smoothed => {
                        origin = at;
                        angles = facing;
                    }
                    // A model with no positions around the time yet is
                    // not drawn; a brush is drawn where it is.
                    None if smoothed && !is_player && !matches!(model, NetModel::Brush(_)) => {
                        continue;
                    }
                    _ => {}
                }
            }

            if own && let Some(body) = own_body {
                origin = body;
            }
            self.origins.insert(number, origin);
            match model {
                NetModel::Missing => {}
                NetModel::Brush(index) => {
                    let entity = &mut brushes.list[index];
                    entity.origin = origin;
                    entity.collision_origin = Vec3::from_array(state.origin);
                    entity.push_velocity = if state.move_type == 7 {
                        self.tracks.velocity(state.number)
                    } else {
                        Vec3::ZERO
                    };
                    entity.angles = angles;
                    entity.render = render;
                    entity.frame = state.frame;
                    // The game sends the wave height of `func_water` as
                    // its scale.
                    entity.wave_height = state.scale;
                    entity.number = number;
                    entity.nodraw = nodraw;
                    entity.hidden =
                        matches!(entity.classname.as_str(), "func_ladder" | "func_friction");
                    entity.solid = state.solid == 4;
                }
                NetModel::Studio(model) => {
                    let mut entity = ModelEntity {
                        model,
                        origin,
                        angles,
                        skin: i32::from(state.skin).max(0),
                        body: state.body,
                        state: AnimationState {
                            sequence: usize::try_from(state.sequence).unwrap_or(0),
                            frame: state.frame,
                            anim_time: self
                                .tracks
                                .anim_time(state.number)
                                .unwrap_or(state.anim_time),
                            frame_rate: state.frame_rate,
                            controllers: state.controller,
                            blending: [state.blending[0], state.blending[1]],
                            ..AnimationState::default()
                        },
                        gait: None,
                        carried: None,
                        worn: Vec::new(),
                        transition: None,
                        number: Some(number),
                        starts: Some(self.tracks.starts(state.number)),
                        view_model: false,
                        mirror_view: false,
                        render,
                    };
                    if is_player {
                        let animation = self.players.entry(number).or_default();
                        pose_player(animation, &self.models, state, &mut entity, studio, elapsed);
                    }
                    entity.transition = transition(
                        &self.tracks,
                        &mut self.shown_frames,
                        state.number,
                        &entity,
                        studio,
                        time,
                    );
                    studio.entities.push(entity);
                }
                NetModel::Sprite(model) => sprites.entities.push(SpriteEntity::network(
                    number,
                    model,
                    origin,
                    angles,
                    state.scale,
                    render,
                    state.frame,
                )),
            }
        }

        for (wearer, worn) in following {
            if let Some(entity) = studio
                .entities
                .iter_mut()
                .find(|entity| entity.number == Some(wearer))
            {
                entity.worn.push(worn);
            }
        }

        let models = &self.models;
        let sprite = |index: i32| match usize::try_from(index)
            .ok()
            .and_then(|index| models.get(index))
        {
            Some(NetModel::Sprite(model)) => Some(*model),
            _ => None,
        };
        let studio_model = |index: i32| match usize::try_from(index)
            .ok()
            .and_then(|index| models.get(index))
        {
            Some(NetModel::Studio(model)) => Some(*model),
            _ => None,
        };
        for (at, mut te) in self.new_temp_entities.drain(..) {
            match te.kind {
                // A projectile flies straight: it ends where it hits.
                kind::PROJECTILE => {
                    let start = Vec3::from_array(te.origin);
                    let end = start + Vec3::from_array(te.end) * te.life;
                    te.life *= world.trace(start, end).fraction;
                }
                kind::PLAYER_SPRITES => {
                    let player = usize::try_from(te.start_entity).unwrap_or(0);
                    if let Some(origin) = self.origins.get(&player) {
                        te.origin = origin.to_array();
                    }
                }
                kind::ARMOR_RICOCHET => {
                    let origin = Vec3::from_array(te.origin);
                    if let Some(model) = effects.ricochet {
                        self.temp_entities.ricochet(origin, te.scale, model, at);
                    }
                    effects.ricochet_sound(origin);
                }
                _ => {}
            }
            if te.kind == kind::EXPLODE_MODEL
                && let Some(model) = studio_model(te.model)
            {
                effects.explode_model(&te, model, studio, at);
            }
            if te.kind == kind::PROJECTILE
                && let Some(model) = studio_model(te.model)
            {
                effects.projectile(&te, model, at);
            }
            if te.kind == kind::SMOKE {
                effects.note_smoke(Vec3::from_array(te.origin), te.scale, at);
            }
            effects.blood(&te, at);
            if matches!(
                te.kind,
                kind::DECAL
                    | kind::DECAL_HIGH
                    | kind::WORLD_DECAL
                    | kind::WORLD_DECAL_HIGH
                    | kind::GUNSHOT_DECAL
                    | kind::BSP_DECAL
            ) && let Ok(index) = u16::try_from(te.decal)
                && let Some(name) = self.client.decal_names.get(&index).or_else(|| {
                    self.client
                        .resources
                        .iter()
                        .find(|r| r.kind == ResourceKind::Decal && r.index == index)
                        .map(|r| &r.name)
                })
            {
                effects.decals.network(
                    name,
                    Vec3::from_array(te.origin),
                    te.start_entity,
                    world,
                    brushes,
                );
            }
            if te.kind == kind::PLAYER_DECAL {
                effects.decals.player(
                    Vec3::from_array(te.origin),
                    te.start_entity,
                    te.color[0],
                    world,
                    brushes,
                );
            }
            if te.kind == kind::MODEL
                && let Some(model) = studio_model(te.model)
            {
                effects.temp_model(
                    model,
                    Vec3::from_array(te.origin),
                    Vec3::from_array(te.end),
                    te.angles[1],
                    te.life,
                    te.flags,
                    at,
                );
            }
            if te.kind == kind::BREAK_MODEL
                && let Some(model) = studio_model(te.model)
            {
                effects.shatter(&te, model, studio, at);
            }
            effects.temp_lights(&te, at);
            effects.temp_particles(&te, at);
            self.temp_entities
                .spawn(&te, at, sprite, sprites, effects.palette());
            self.beams.spawn(&te, at, sprite);
        }
        self.temp_entities.place(time, sprites);
        self.temp_entities
            .place_attached(time, &self.origins, sprites);

        self.play_events(time, world, effects, local_player, watched, sprites);
        let gravity = match self.client.move_vars.gravity {
            0.0 => DEFAULT_GRAVITY,
            value => value,
        };
        effects.place(time, gravity, world, studio, sprites);
    }

    /// `CL_ParseEvent`: fills in what the server left out of an event's
    /// arguments from the entity of the packet that fired it. The server
    /// sends a player's model angles, whose pitch is a third of the
    /// view's and turned the other way.
    fn complete_event(
        &self,
        packet_index: Option<u16>,
        args: Option<&Fields>,
    ) -> Option<EventArgs> {
        let fields = |name: &str| args.map_or(0.0, |args| args.f32(name));
        let vector = |name: &str| args.map_or(Vec3::ZERO, |args| Vec3::from_array(args.vec3(name)));
        let mut event = EventArgs {
            entity: args.map_or(0, |args| usize::try_from(args.i32("entindex")).unwrap_or(0)),
            origin: vector("origin"),
            angles: vector("angles"),
            velocity: vector("velocity"),
            ducking: args.is_some_and(|args| args.i32("ducking") == 1),
            float_params: [fields("fparam1"), fields("fparam2")],
            int_params: [
                args.map_or(0, |args| args.i32("iparam1")),
                args.map_or(0, |args| args.i32("iparam2")),
            ],
            bool_params: [
                args.is_some_and(|args| args.i32("bparam1") != 0),
                args.is_some_and(|args| args.i32("bparam2") != 0),
            ],
        };

        // A packet index past the packet's end names an entity the client
        // was not sent; the arguments then carry all.
        let state = packet_index.and_then(|index| self.client.entities().nth(usize::from(index)));
        if let Some(state) = state {
            event.entity = usize::from(state.number);
            if event.origin == Vec3::ZERO {
                event.origin = Vec3::from_array(state.origin);
            }
            if event.angles == Vec3::ZERO {
                event.angles = Vec3::from_array(state.angles);
            }
            event.ducking = state.use_hull == 1;
        }
        // Player deltas omit the receiving player's origin. The matching
        // clientdata snapshot carries it even when the event has no origin.
        let local_data = self
            .client
            .server
            .as_ref()
            .filter(|server| event.entity == usize::from(server.player_number) + 1)
            .and_then(|_| self.client.client_data());
        if let Some(data) = local_data {
            if vector("origin") == Vec3::ZERO {
                event.origin = Vec3::from_array(data.vec3("origin"));
            }
            event.ducking = data.i32("flags") & (1 << 14) != 0;
        }
        event.angles = event
            .angles
            .map(|angle| (angle + 180.0).rem_euclid(360.0) - 180.0);
        if (1..=self.client.max_clients()).contains(&event.entity) {
            event.angles.x *= -3.0;
            event.velocity = local_data
                .map(|data| Vec3::from_array(data.vec3("velocity")))
                .or_else(|| self.player_velocity(event.entity))
                .unwrap_or(event.velocity);
        }
        Some(event)
    }

    /// A player's speed over the last moment of its track.
    fn player_velocity(&self, number: usize) -> Option<Vec3> {
        let number = u16::try_from(number).ok()?;
        let (now, _) = self.tracks.player(number, self.server_time)?;
        let (before, _) = self
            .tracks
            .player(number, self.server_time - VELOCITY_SPAN)?;
        Some((now - before) / VELOCITY_SPAN)
    }

    /// Plays the events whose time has come.
    fn play_events(
        &mut self,
        time: f32,
        world: &WorldTrace,
        effects: &mut Effects,
        local_player: Option<usize>,
        watched: Option<usize>,
        sprites: &SpriteScene,
    ) {
        let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.events)
            .into_iter()
            .partition(|event| event.fire_time <= time);
        self.events = waiting;
        if due.is_empty() {
            return;
        }

        let players = self.player_boxes();

        for event in due {
            let Some(script) = self.event_scripts.get(&event.index) else {
                continue;
            };
            let local =
                Some(event.args.entity) == local_player || Some(event.args.entity) == watched;
            // What a jump in time passed over ended back then: it leaves
            // its marks, but not minutes of shells in one frame.
            let at = if time - event.fire_time > LATE_EVENT {
                event.fire_time
            } else {
                time
            };
            if effects.fire(script, &event.args, local, world, &players, at, sprites)
                && (Some(event.args.entity) == local_player
                    || Some(event.args.entity) == self.watched_in_eye())
            {
                let flags = crate::weapon_events::ShotFlags::from_event(script, &event.args);
                self.local_shot = Some(crate::weapon_events::LocalShot {
                    script: script.clone(),
                    empty: flags.empty,
                    silenced: flags.silenced,
                });
            }
        }
    }
}

impl DemoPlayer {
    /// The quads of the beams at `time`, their ends on the entities placed
    /// last and the `attachments` of their models.
    pub fn beam_draws(
        &mut self,
        time: f32,
        view: &View,
        sprites: &SpriteScene,
        attachments: &[Attachments],
    ) -> Vec<SpriteDraw> {
        let origins = &self.origins;
        let local_player = self
            .client
            .server
            .as_ref()
            .map(|server| usize::from(server.player_number) + 1);
        let local_origin = self
            .client
            .client_data()
            .map(|data| Vec3::from_array(data.vec3("origin")));

        let point = |index: i32| {
            // The low 12 bits name the entity, the next 4 an attachment
            // counted from one; user entities, below zero, are not kept.
            let index = usize::try_from(index).ok()?;
            let number = index & 0xfff;
            let attachment = (index >> 12) & 0xf;
            if attachment > 0
                && let Some(point) = attachments
                    .iter()
                    .find(|entity| entity.number == Some(number))
                    .and_then(|entity| entity.points.get(attachment - 1))
            {
                return Some(*point);
            }
            if Some(number) == local_player
                && let Some(origin) = local_origin
            {
                return Some(origin);
            }
            origins.get(&number).copied()
        };
        let mut draws = self.beams.draws(time, view, &sprites.models, point);
        const EF_NODRAW: i32 = 128;
        for state in &self.beam_entities {
            let sprite = usize::try_from(state.model_index)
                .ok()
                .and_then(|index| self.models.get(index));
            let Some(&NetModel::Sprite(model)) = sprite else {
                continue;
            };
            if state.effects & EF_NODRAW != 0 {
                continue;
            }
            let blend = render(state).blend(
                usize::from(state.number),
                Vec3::from_array(state.origin),
                time,
                view.eye,
                view.forward,
                0,
            );
            self.beams.draw_entity(
                state,
                model,
                blend.clamp(0, 255) as f32 / 255.0,
                time,
                view,
                &sprites.models,
                point,
                &mut draws,
            );
        }
        draws
    }

    /// The model of player `slot` by its info, if loaded.
    fn player_model(&self, slot: usize) -> Option<usize> {
        let info = self.client.user_info.get(&u8::try_from(slot).ok()?)?;
        let name = info_value(info, "model")?.to_ascii_lowercase();
        self.player_models.get(&name).copied()
    }

    /// Prefer stock CT/T skins when `cl_minmodels` is on.
    pub fn player_model_for(&self, slot: usize, min_models: bool) -> Option<usize> {
        if !min_models {
            return self.player_model(slot);
        }
        let info = self.client.user_info.get(&u8::try_from(slot).ok()?)?;
        let team = info_value(info, "model")
            .map(|m| m.to_ascii_lowercase())
            .unwrap_or_default();
        // Classic CS min models: urban (CT) / leet (T).
        let preferred = if team.contains("urban")
            || team.contains("gign")
            || team.contains("gsg9")
            || team.contains("sas")
            || team.contains("spetsnaz")
        {
            "urban"
        } else {
            "leet"
        };
        self.player_models
            .get(preferred)
            .or_else(|| self.player_models.get("urban"))
            .or_else(|| self.player_models.get("leet"))
            .copied()
            .or_else(|| self.player_model(slot))
    }
}

/// `R_StudioSetupBones`' sequence lerp: for a moment after its sequence
/// changes, a model still shows some of the old one, at the frame it was
/// left at. Otherwise the frame shown is kept for that.
fn transition(
    tracks: &EntityTracks,
    shown_frames: &mut HashMap<u16, f32>,
    number: u16,
    entity: &ModelEntity,
    studio: &StudioScene,
    time: f32,
) -> Option<Transition> {
    let model = &studio.models[entity.model];
    let change = tracks
        .sequence_change(number)
        .filter(|change| change.time != 0.0 && change.time + SEQUENCE_BLEND_TIME > time)
        .and_then(|change| {
            let sequence = usize::try_from(change.sequence).ok()?;
            (sequence < model.sequences.len()).then_some((sequence, change))
        });

    match change {
        Some((sequence, change)) => Some(Transition {
            sequence,
            frame: shown_frames.get(&number).copied().unwrap_or(0.0),
            blending: change.blending,
            weight: 1.0 - (time - change.time) / SEQUENCE_BLEND_TIME,
        }),
        None => {
            shown_frames.insert(number, sequence_frame(model, &entity.state, time));
            None
        }
    }
}

/// Turns the legs and aims the upper body of a player the way
/// Counter-Strike's client does, and gives it its weapon.
fn pose_player(
    animation: &mut PlayerAnimation,
    models: &[NetModel],
    state: &EntityState,
    entity: &mut ModelEntity,
    studio: &StudioScene,
    elapsed: f32,
) {
    let model = &studio.models[entity.model];
    let gait_sequence = usize::try_from(state.gait_sequence)
        .ok()
        .filter(|&index| index < model.sequences.len())
        .unwrap_or(0);
    let gait = (gait_sequence != 0).then(|| (gait_sequence, &model.sequences[gait_sequence]));

    let pose = animation.update(
        entity.origin,
        entity.angles,
        entity.state.controllers,
        gait,
        &model.sequences,
        state.frame_rate,
        elapsed,
    );
    entity.angles = pose.angles;
    entity.state.blending = pose.blending;
    entity.state.controllers = pose.controllers;
    entity.gait = Some(pose.gait);

    entity.carried = usize::try_from(state.weapon_model)
        .ok()
        .and_then(|index| models.get(index))
        .and_then(|model| match model {
            NetModel::Studio(model) => Some(*model),
            _ => None,
        });
}

fn net_model(models: &[NetModel], state: &EntityState) -> NetModel {
    usize::try_from(state.model_index)
        .ok()
        .and_then(|index| models.get(index))
        .copied()
        .unwrap_or(NetModel::Missing)
}

/// `models/player/<name>/<name>.mdl` as its name.
fn player_model_name(path: &str) -> Option<String> {
    let rest = path.strip_prefix("models/player/")?;
    let (name, file) = rest.split_once('/')?;
    (file == format!("{name}.mdl")).then(|| name.to_owned())
}

pub fn built_right_handed(path: &str) -> bool {
    path == "models/v_knife.mdl"
}

fn player_model_path(name: &str) -> String {
    format!("models/player/{name}/{name}.mdl")
}

/// A value of an info string, `\key\value\key\value`.
pub(crate) fn info_value<'a>(info: &'a str, key: &str) -> Option<&'a str> {
    let mut parts = info.trim_start_matches('\\').split('\\');
    while let (Some(name), Some(value)) = (parts.next(), parts.next()) {
        if name.eq_ignore_ascii_case(key) {
            return Some(value);
        }
    }
    None
}

/// The view between two frames at `seconds`; angles turn the short way.
fn blend_views(last: &ViewSample, next: &ViewSample, seconds: f32) -> (Vec3, Vec3) {
    if next.time <= last.time {
        return (last.origin, last.angles);
    }

    let t = ((seconds - last.time) / (next.time - last.time)).clamp(0.0, 1.0);
    let turn = (next.angles - last.angles).map(|delta| (delta + 180.0).rem_euclid(360.0) - 180.0);
    (last.origin.lerp(next.origin, t), last.angles + turn * t)
}

fn render(state: &EntityState) -> Render {
    Render {
        mode: RenderMode::from_key(state.render_mode),
        amount: state.render_amount.clamp(0, 255),
        color: state.render_color,
        fx: state.render_fx,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_blend_and_turn_the_short_way() {
        let last = ViewSample {
            time: 1.0,
            origin: Vec3::ZERO,
            angles: Vec3::new(0.0, 350.0, 0.0),
        };
        let next = ViewSample {
            time: 1.5,
            origin: Vec3::new(10.0, 0.0, 0.0),
            angles: Vec3::new(10.0, 10.0, 0.0),
        };

        let (origin, angles) = blend_views(&last, &next, 1.25);
        assert_eq!(origin, Vec3::new(5.0, 0.0, 0.0));
        assert_eq!(angles, Vec3::new(5.0, 360.0, 0.0));

        // Past the next frame the view waits there.
        assert_eq!(blend_views(&last, &next, 2.0).0, next.origin);
    }

    #[test]
    fn player_models_come_from_info_strings() {
        let info = "\\name\\Kotyara\\model\\Urban\\topcolor\\1";
        assert_eq!(info_value(info, "model"), Some("Urban"));
        assert_eq!(info_value(info, "skin"), None);
        assert_eq!(
            player_model_name("models/player/urban/urban.mdl").as_deref(),
            Some("urban")
        );
        assert_eq!(player_model_name("models/player.mdl"), None);
    }
}
