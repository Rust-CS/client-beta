//! Sound: WAV files from the game, mixed in a thread of their own and
//! placed in space the way the engine's `S_SpatializeChannel` places
//! them. The mix goes out as raw samples to the system's sound server
//! through `pacat`, `pw-cat` or `aplay`, whichever is there, and on
//! Windows to WASAPI; without one the game is silent.

use std::collections::{HashMap, VecDeque};
use std::io::Write;
#[cfg(not(windows))]
use std::process::{Child, Command, Stdio};
#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use glam::Vec3;

use crate::game_files::GameFiles;

/// The rate the mix runs at; the game's sounds are 11025 or 22050 Hz.
const OUTPUT_RATE: u32 = 22050;
/// How far the mix may run ahead of the clock.
const AHEAD: std::time::Duration = std::time::Duration::from_millis(50);
/// Frames mixed at a time.
const CHUNK: usize = 256;
/// `sound_nominal_clip_dist`: the distance at which an attenuation of 1
/// fades a sound out.
const NOMINAL_CLIP_DISTANCE: f32 = 1000.0;
/// The engine's `volume`.
const MASTER_VOLUME: f32 = 0.7;
/// Cap on concurrent mix voices (≥2× stock); oldest are dropped on overflow.
const MAX_VOICES: usize = 256;
/// Stands for the `mp3` command's track among the voices.
const MUSIC: usize = usize::MAX / 2;
/// The largest MP3 file read for it, and the longest it is decoded.
const MUSIC_BYTES: u64 = 32 << 20;
const MUSIC_SECONDS: usize = 20 * 60;

/// Channels of an entity; a new sound on one stops the old, except on
/// `AUTO`.
pub mod channel {
    pub const AUTO: i32 = 0;
    pub const WEAPON: i32 = 1;
    pub const BODY: i32 = 4;
    pub const STATIC: i32 = 6;
}

/// `ATTN_NORM`: how fast most sounds fade with distance.
pub const ATTENUATION_NORMAL: f32 = 0.8;

/// A sound's samples, mono.
struct Clip {
    rate: u32,
    samples: Vec<f32>,
    loop_range: Option<std::ops::Range<usize>>,
}

/// The group a sound belongs to, each with a volume of its own on top of
/// the overall one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Other,
    Weapons,
    Footsteps,
    Radio,
    /// What the server has the player hear: `spk`, `play` and long tracks.
    Server,
    Suit,
    Music,
}

impl Group {
    /// The setting and its default for every group.
    pub const SETTINGS: [(Self, &str); 7] = [
        (Self::Other, "snd_other"),
        (Self::Weapons, "snd_weapons"),
        (Self::Footsteps, "snd_footsteps"),
        (Self::Radio, "snd_radio"),
        (Self::Server, "snd_server"),
        (Self::Suit, "suitvolume"),
        (Self::Music, "mp3volume"),
    ];
}

/// One sound playing.
struct Voice {
    group: Group,
    clip: Arc<Clip>,
    /// Where in the clip, in its own samples.
    position: f64,
    /// Clip samples a mixed frame, the pitch included.
    step: f64,
    entity: usize,
    channel: i32,
    /// `None` plays at full volume on both sides.
    origin: Option<Vec3>,
    volume: f32,
    attenuation: f32,
}

impl Voice {
    fn next_sample(&mut self) -> Option<f32> {
        if let Some(range) = &self.clip.loop_range
            && self.position >= range.end as f64
        {
            self.position = range.start as f64
                + (self.position - range.end as f64).rem_euclid(range.len() as f64);
        }
        let sample = *self.clip.samples.get(self.position as usize)?;
        self.position += self.step;
        Some(sample)
    }
}

fn sample_step(rate: u32, pitch: i32) -> f64 {
    f64::from(rate) / f64::from(OUTPUT_RATE) * f64::from(pitch.max(1)) / 100.0
}

/// One GoldSrc `room_type` preset row (delay/feedback only — feel parity).
#[derive(Clone, Copy)]
struct RoomPreset {
    delay: f32,
    feedback: f32,
    wet: f32,
}

/// Subset of Xash `rgsxpre` — delay/feedback drive a stereo comb.
const ROOM_PRESETS: [RoomPreset; 29] = [
    RoomPreset {
        delay: 0.0,
        feedback: 0.0,
        wet: 0.0,
    },
    RoomPreset {
        delay: 0.065,
        feedback: 0.1,
        wet: 0.25,
    },
    RoomPreset {
        delay: 0.02,
        feedback: 0.75,
        wet: 0.35,
    },
    RoomPreset {
        delay: 0.03,
        feedback: 0.78,
        wet: 0.35,
    },
    RoomPreset {
        delay: 0.06,
        feedback: 0.77,
        wet: 0.35,
    },
    RoomPreset {
        delay: 0.008,
        feedback: 0.96,
        wet: 0.4,
    },
    RoomPreset {
        delay: 0.01,
        feedback: 0.98,
        wet: 0.4,
    },
    RoomPreset {
        delay: 0.015,
        feedback: 0.995,
        wet: 0.45,
    },
    RoomPreset {
        delay: 0.02,
        feedback: 0.5,
        wet: 0.3,
    },
    RoomPreset {
        delay: 0.025,
        feedback: 0.55,
        wet: 0.3,
    },
    RoomPreset {
        delay: 0.03,
        feedback: 0.6,
        wet: 0.3,
    },
    RoomPreset {
        delay: 0.02,
        feedback: 0.4,
        wet: 0.25,
    },
    RoomPreset {
        delay: 0.025,
        feedback: 0.45,
        wet: 0.25,
    },
    RoomPreset {
        delay: 0.03,
        feedback: 0.5,
        wet: 0.25,
    },
    RoomPreset {
        delay: 0.04,
        feedback: 0.5,
        wet: 0.5,
    }, // water
    RoomPreset {
        delay: 0.06,
        feedback: 0.85,
        wet: 0.55,
    },
    RoomPreset {
        delay: 0.2,
        feedback: 0.6,
        wet: 0.55,
    },
    RoomPreset {
        delay: 0.15,
        feedback: 0.48,
        wet: 0.35,
    },
    RoomPreset {
        delay: 0.22,
        feedback: 0.52,
        wet: 0.35,
    },
    RoomPreset {
        delay: 0.3,
        feedback: 0.6,
        wet: 0.4,
    },
    RoomPreset {
        delay: 0.3,
        feedback: 0.42,
        wet: 0.2,
    },
    RoomPreset {
        delay: 0.35,
        feedback: 0.48,
        wet: 0.2,
    },
    RoomPreset {
        delay: 0.38,
        feedback: 0.6,
        wet: 0.25,
    },
    RoomPreset {
        delay: 0.2,
        feedback: 0.28,
        wet: 0.4,
    },
    RoomPreset {
        delay: 0.3,
        feedback: 0.4,
        wet: 0.45,
    },
    RoomPreset {
        delay: 0.35,
        feedback: 0.5,
        wet: 0.5,
    },
    RoomPreset {
        delay: 0.05,
        feedback: 0.7,
        wet: 0.45,
    },
    RoomPreset {
        delay: 0.009,
        feedback: 0.999,
        wet: 0.5,
    },
    RoomPreset {
        delay: 0.2,
        feedback: 0.8,
        wet: 0.55,
    },
];

struct Dsp {
    room: usize,
    left: Vec<f32>,
    right: Vec<f32>,
    cursor: usize,
}

impl Default for Dsp {
    fn default() -> Self {
        Self {
            room: 0,
            left: vec![0.0; (OUTPUT_RATE as usize / 2).max(1)],
            right: vec![0.0; (OUTPUT_RATE as usize / 2).max(1)],
            cursor: 0,
        }
    }
}

impl Dsp {
    fn set_room(&mut self, room: i16) {
        self.room = room.clamp(0, ROOM_PRESETS.len() as i16 - 1) as usize;
    }

    fn process(&mut self, mix: &mut [f32]) {
        let preset = ROOM_PRESETS[self.room];
        if preset.wet <= 0.0 || preset.delay <= 0.0 {
            return;
        }
        let delay = ((preset.delay * OUTPUT_RATE as f32) as usize)
            .clamp(1, self.left.len().saturating_sub(1));
        let feedback = preset.feedback.clamp(0.0, 0.98);
        let wet = preset.wet.clamp(0.0, 0.8);
        let len = self.left.len();
        for frame in 0..mix.len() / 2 {
            let read = (self.cursor + len - delay) % len;
            let delayed_l = self.left[read];
            let delayed_r = self.right[read];
            let dry_l = mix[frame * 2];
            let dry_r = mix[frame * 2 + 1];
            self.left[self.cursor] = dry_l + delayed_l * feedback;
            self.right[self.cursor] = dry_r + delayed_r * feedback;
            mix[frame * 2] = dry_l + delayed_l * wet;
            mix[frame * 2 + 1] = dry_r + delayed_r * wet;
            self.cursor = (self.cursor + 1) % len;
        }
    }
}

struct Shared {
    voices: Vec<Voice>,
    /// Continuous per-player voice chat FIFOs (already resampled to `OUTPUT_RATE`).
    voice_streams: HashMap<usize, VecDeque<f32>>,
    listener: Vec3,
    right: Vec3,
    volume: Option<f32>,
    voice_scale: f32,
    /// Indexed by [`Group`].
    groups: [f32; Group::SETTINGS.len()],
    /// Moves on whenever the track is stopped or replaced, so that one still
    /// being decoded is dropped.
    music_generation: u64,
    /// `hisound 0` applies a cheap low-pass for the Low quality option.
    high_quality: bool,
    dsp: Dsp,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            voices: Vec::new(),
            voice_streams: HashMap::new(),
            listener: Vec3::ZERO,
            right: Vec3::X,
            volume: None,
            voice_scale: 0.75,
            groups: [1.0, 1.0, 1.0, 1.0, 1.0, 0.25, 0.5],
            music_generation: 0,
            high_quality: true,
            dsp: Dsp::default(),
        }
    }
}

impl Shared {
    fn push_voice(&mut self, voice: Voice) {
        if self.voices.len() >= MAX_VOICES {
            self.voices.remove(0);
        }
        self.voices.push(voice);
    }
}

pub struct Sound {
    files: GameFiles,
    shared: Arc<Mutex<Shared>>,
    clips: HashMap<String, Option<Arc<Clip>>>,
    output: Option<Output>,
    device: String,
    next_default_backend: usize,
}

struct Output {
    #[cfg(not(windows))]
    child: Child,
    #[cfg(windows)]
    stop: Arc<AtomicBool>,
    mixer: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Output {
    fn drop(&mut self) {
        #[cfg(not(windows))]
        {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        #[cfg(windows)]
        self.stop.store(true, Ordering::Relaxed);
        if let Some(mixer) = self.mixer.take() {
            let _ = mixer.join();
        }
    }
}

impl Output {
    fn ended(&mut self) -> bool {
        #[cfg(not(windows))]
        if self.child.try_wait().ok().flatten().is_some() {
            return true;
        }
        self.mixer.as_ref().is_some_and(|mixer| mixer.is_finished())
    }
}

impl Sound {
    pub fn start(files: GameFiles, device: &str) -> Self {
        let mut sound = Self {
            files,
            shared: Arc::new(Mutex::new(Shared::default())),
            clips: HashMap::new(),
            output: None,
            device: device.to_owned(),
            next_default_backend: 0,
        };
        sound.open_output(device);
        sound.update_output(device);
        sound
    }

    /// Switches the playback stream while keeping the mix and its queued sounds.
    pub fn update_output(&mut self, device: &str) {
        if self.device != device {
            self.output = None;
            self.device = device.to_owned();
            self.next_default_backend = 0;
            self.open_output(device);
        }
        if self.output.as_mut().is_some_and(Output::ended) {
            self.output = None;
            if !device.is_empty() && self.next_default_backend == 0 {
                eprintln!("sound: output {device} unavailable, using the system default");
            }
        }
        while self.output.is_none() && self.next_default_backend < OUTPUT_BACKENDS.len() {
            let index = self.next_default_backend;
            self.next_default_backend += 1;
            self.open_backend(OUTPUT_BACKENDS[index], "");
        }
    }

    fn open_output(&mut self, device: &str) {
        if !device.is_empty() {
            let (program, target) = output_target(device);
            self.open_backend(program, target);
            if self.output.is_none() {
                eprintln!("sound: output {device} unavailable, using the system default");
            }
        }
    }

    #[cfg(windows)]
    fn open_backend(&mut self, _: &str, device: &str) {
        let stop = Arc::new(AtomicBool::new(false));
        let (shared, device) = (Arc::clone(&self.shared), device.to_owned());
        let stopped = Arc::clone(&stop);
        let mixer = std::thread::spawn(move || {
            let playback = crate::wasapi_audio::Playback::new(&device, OUTPUT_RATE, stopped);
            mix_thread(&shared, playback);
        });
        self.output = Some(Output {
            stop,
            mixer: Some(mixer),
        });
    }

    #[cfg(not(windows))]
    fn open_backend(&mut self, program: &str, device: &str) {
        if let Ok(mut child) = output_command(program, device).spawn() {
            let stdin = child.stdin.take().expect("audio output has a piped stdin");
            let shared = Arc::clone(&self.shared);
            let mixer = std::thread::spawn(move || mix_thread(&shared, stdin));
            self.output = Some(Output {
                child,
                mixer: Some(mixer),
            });
        }
    }

    /// Where the listener is and which way is right.
    pub fn set_volume(&self, volume: f32) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.volume = Some(volume);
        }
    }

    /// GoldSrc `svc_roomtype` / Xash DSP preset index.
    pub fn set_room_type(&self, room: i16) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.dsp.set_room(room);
        }
    }

    pub fn set_voice_scale(&self, scale: f32) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.voice_scale = scale.clamp(0.0, 1.0);
        }
    }

    pub fn set_high_quality(&self, high: bool) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.high_quality = high;
        }
    }

    /// Options → Audio microphone test: continuously captures from the mic,
    /// updates the live volume meter, and loops audio back until `stop_mic_test()`
    /// is called (falling back to a short tone if no capture tool is available).
    pub fn play_mic_test(&self) {
        let shared = Arc::clone(&self.shared);
        let running = crate::voice::begin_mic_test_flag();
        std::thread::spawn(move || {
            if let Some(mic) = crate::voice::MicCapture::start() {
                let mut pcm = Vec::with_capacity(crate::voice::STEAM_VOICE_FRAME_SAMPLES * 4);
                let mut smoothed = 0.0f32;
                while running.load(std::sync::atomic::Ordering::Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    pcm.clear();
                    mic.drain_samples(&mut pcm);
                    if !pcm.is_empty() {
                        let gain = crate::voice::mic_test_gain();
                        crate::voice::VoiceChat::apply_transmit_gain(&mut pcm, gain);
                        let peak = pcm
                            .iter()
                            .map(|&s| (f32::from(s) / 32768.0).abs())
                            .fold(0.0f32, f32::max);
                        smoothed = if peak > smoothed {
                            peak
                        } else {
                            smoothed * 0.82 + peak * 0.18
                        };
                        crate::voice::set_mic_test_level(smoothed);
                        append_voice_pcm(
                            &shared,
                            usize::MAX,
                            &pcm,
                            crate::voice::STEAM_VOICE_RATE,
                            (OUTPUT_RATE as usize * 35) / 100,
                        );
                    } else {
                        smoothed *= 0.85;
                        crate::voice::set_mic_test_level(smoothed);
                    }
                }
                drop(mic);
                crate::voice::set_mic_test_level(0.0);
                return;
            }
            crate::voice::stop_mic_test();
            let clip = Arc::new(test_tone());
            if let Ok(mut shared) = shared.lock() {
                shared.push_voice(Voice {
                    group: Group::Other,
                    clip,
                    position: 0.0,
                    step: 1.0,
                    entity: 0,
                    channel: -1,
                    origin: None,
                    volume: 1.0,
                    attenuation: 0.0,
                });
            }
        });
    }

    pub fn set_group_volume(&self, group: Group, volume: f32) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.groups[group as usize] = volume.clamp(0.0, 2.0);
        }
    }

    /// Every group's volume, as `setting` reads it.
    pub fn set_group_volumes(&self, setting: impl Fn(&str) -> f32) {
        for (group, name) in Group::SETTINGS {
            self.set_group_volume(group, setting(name));
        }
    }

    /// `stopmusic`: what the server plays stops, the game's sounds go on.
    pub fn stop_server_sounds(&self) {
        if let Ok(mut shared) = self.shared.lock() {
            shared
                .voices
                .retain(|voice| !matches!(voice.group, Group::Server | Group::Music));
            shared.music_generation += 1;
        }
    }

    /// `spk`: the words one after another, later ones from the folder of the
    /// first, as in `vox/access granted`.
    pub fn say(&mut self, words: &[&str]) {
        let folder = words
            .first()
            .and_then(|word| word.rsplit_once('/'))
            .map_or("", |(folder, _)| folder);
        let mut joined: Option<Clip> = None;
        for word in words {
            let word = word.trim_end_matches(".wav");
            let name = if word.contains('/') || folder.is_empty() {
                format!("{word}.wav")
            } else {
                format!("{folder}/{word}.wav")
            };
            let Some(clip) = self.clip(&name) else {
                continue;
            };
            match &mut joined {
                None => {
                    joined = Some(Clip {
                        rate: clip.rate,
                        samples: clip.samples.clone(),
                        loop_range: None,
                    });
                }
                Some(all) if all.rate == clip.rate => all.samples.extend(&clip.samples),
                Some(_) => {}
            }
        }
        if let Some(clip) = joined
            && let Ok(mut shared) = self.shared.lock()
        {
            let step = sample_step(clip.rate, 100);
            shared.push_voice(Voice {
                group: Group::Server,
                clip: Arc::new(clip),
                position: 0.0,
                step,
                entity: 0,
                channel: channel::AUTO,
                origin: None,
                volume: 1.0,
                attenuation: 0.0,
            });
        }
    }

    pub fn stop_all(&self) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.voices.clear();
            shared.music_generation += 1;
        }
    }

    /// `mp3 stop`.
    pub fn stop_music(&self) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.voices.retain(|voice| voice.entity != MUSIC);
            shared.music_generation += 1;
        }
    }

    /// `mp3 play` and `mp3 loop`: one track at a time, named from the game
    /// directory. Decoding takes a moment, so it runs beside the game.
    pub fn play_music(&mut self, name: &str, looped: bool) {
        if !name.to_ascii_lowercase().ends_with(".mp3") {
            return;
        }
        self.stop_music();
        let Some(path) = self.files.find(name) else {
            eprintln!("sound: cannot find {name}");
            return;
        };
        let shared = Arc::clone(&self.shared);
        let Ok(generation) = shared.lock().map(|shared| shared.music_generation) else {
            return;
        };
        std::thread::spawn(move || {
            let small = std::fs::metadata(&path).is_ok_and(|file| file.len() <= MUSIC_BYTES);
            let clip = small
                .then(|| std::fs::read(&path).ok())
                .flatten()
                .and_then(read_mp3);
            let Some(mut clip) = clip else {
                eprintln!("sound: cannot play {}", path.display());
                return;
            };
            if looped {
                clip.loop_range = Some(0..clip.samples.len());
            }
            let Ok(mut shared) = shared.lock() else {
                return;
            };
            if shared.music_generation != generation {
                return;
            }
            let step = sample_step(clip.rate, 100);
            shared.push_voice(Voice {
                clip: Arc::new(clip),
                position: 0.0,
                step,
                group: Group::Music,
                entity: MUSIC,
                channel: channel::STATIC,
                origin: None,
                volume: 1.0,
                attenuation: 0.0,
            });
        });
    }

    pub fn set_listener(&self, origin: Vec3, right: Vec3) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.listener = origin;
            shared.right = right;
        }
    }

    /// Appends decoded mono PCM16LE voice chat samples to the player's
    /// continuous playback queue, resampled to `OUTPUT_RATE`.
    pub fn play_voice_pcm(&self, player: usize, samples: &[i16], rate: u32) {
        // Cap live voice per player to ~350 ms to avoid unbounded lag.
        let max_queued = (OUTPUT_RATE as usize * 35) / 100;
        append_voice_pcm(&self.shared, player, samples, rate, max_queued);
    }

    /// Plays `sound/<name>`. `pitch` is in percent, 100 for the
    /// recording's own.
    #[allow(clippy::too_many_arguments)]
    pub fn play(
        &mut self,
        name: &str,
        entity: usize,
        channel: i32,
        origin: Option<Vec3>,
        volume: f32,
        attenuation: f32,
        pitch: i32,
    ) {
        let Some(clip) = self.clip(name) else {
            return;
        };
        let step = sample_step(clip.rate, pitch);
        let Ok(mut shared) = self.shared.lock() else {
            return;
        };
        let group = group_of(name, &clip);
        if channel != channel::AUTO {
            shared
                .voices
                .retain(|voice| voice.entity != entity || voice.channel != channel);
        }
        shared.push_voice(Voice {
            group,
            clip,
            position: 0.0,
            step,
            entity,
            channel,
            origin,
            volume,
            attenuation,
        });
    }

    pub fn alter(
        &mut self,
        name: &str,
        entity: usize,
        channel: i32,
        stop: bool,
        volume: Option<f32>,
        pitch: Option<i32>,
    ) -> bool {
        let Some(clip) = self.clip(name) else {
            return false;
        };
        let Ok(mut shared) = self.shared.lock() else {
            return false;
        };
        let Some(index) = shared.voices.iter().position(|voice| {
            voice.entity == entity && voice.channel == channel && Arc::ptr_eq(&voice.clip, &clip)
        }) else {
            return false;
        };
        if stop {
            shared.voices.remove(index);
        } else {
            let voice = &mut shared.voices[index];
            if let Some(volume) = volume {
                voice.volume = volume;
            }
            if let Some(pitch) = pitch {
                voice.step = sample_step(clip.rate, pitch);
            }
        }
        true
    }

    pub fn start_map_ambience(&mut self, entities: &[bsp::Entity]) {
        for (index, entity) in entities.iter().enumerate() {
            if entity.class_name() != Some("ambient_generic") {
                continue;
            }
            let flags = entity
                .get("spawnflags")
                .and_then(|flags| flags.parse::<u32>().ok())
                .unwrap_or(0);
            // Only active, looping ambient entities start as the map loads.
            if flags & ((1 << 4) | (1 << 5)) != 0 {
                continue;
            }
            let Some(name) = entity
                .get("message")
                .filter(|name| !name.is_empty() && !name.starts_with('!'))
            else {
                continue;
            };
            let attenuation = if flags & 1 != 0 {
                0.0
            } else if flags & 2 != 0 {
                2.0
            } else if flags & 4 != 0 {
                1.25
            } else if flags & 8 != 0 {
                ATTENUATION_NORMAL
            } else {
                1.25
            };
            let volume = entity
                .get("health")
                .and_then(|value| value.parse::<f32>().ok())
                .unwrap_or(0.0);
            let pitch = entity
                .get("pitch")
                .and_then(|value| value.parse::<i32>().ok())
                .filter(|pitch| *pitch > 0)
                .unwrap_or(100);
            self.play(
                name,
                usize::MAX - index,
                channel::STATIC,
                entity.origin().map(Vec3::from_array),
                (volume / 10.0).clamp(0.0, 1.0),
                attenuation,
                pitch,
            );
        }
    }

    fn clip(&mut self, name: &str) -> Option<Arc<Clip>> {
        // Names may start with marks such as `*` for streamed sounds.
        let name = name
            .trim_start_matches([
                '*', '!', '#', '@', '<', '>', '^', '(', ')', '?', '%', '}', '$',
            ])
            .replace('\\', "/")
            .to_ascii_lowercase();
        if let Some(clip) = self.clips.get(&name) {
            return clip.clone();
        }
        let clip = self
            .files
            .find(&format!("sound/{name}"))
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|data| read_wav(&data))
            .map(Arc::new);
        if clip.is_none() {
            eprintln!("sound: cannot load sound/{name}");
        }
        self.clips.insert(name, clip.clone());
        clip
    }
}

#[cfg(not(windows))]
const OUTPUT_BACKENDS: [&str; 3] = ["pacat", "pw-cat", "aplay"];
#[cfg(windows)]
const OUTPUT_BACKENDS: [&str; 1] = ["wasapi"];

#[cfg(windows)]
fn output_target(device: &str) -> (&str, &str) {
    (OUTPUT_BACKENDS[0], device)
}

#[cfg(not(windows))]
fn output_target(device: &str) -> (&str, &str) {
    if let Some(pcm) = device.strip_prefix("alsa:") {
        ("aplay", pcm)
    } else {
        ("pacat", device)
    }
}

fn test_tone() -> Clip {
    let samples = (0..OUTPUT_RATE / 4)
        .map(|i| {
            let t = i as f32 / OUTPUT_RATE as f32;
            (t * 880.0 * std::f32::consts::TAU).sin() * (1.0 - t * 4.0).clamp(0.0, 1.0) * 0.35
        })
        .collect();
    Clip {
        rate: OUTPUT_RATE,
        samples,
        loop_range: None,
    }
}

/// Plays a short sample on a separate stream so the game mix stays on its current output.
pub fn test_playback(files: &GameFiles, device: &str, volume: f32) -> bool {
    let clip = files
        .find("sound/radio/go.wav")
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|data| read_wav(&data))
        .filter(|clip| clip.rate > 0 && !clip.samples.is_empty())
        .unwrap_or_else(test_tone);

    let mut stereo = Vec::new();
    let step = f64::from(clip.rate) / f64::from(OUTPUT_RATE);
    let mut position = 0.0;
    while let Some(&sample) = clip.samples.get(position as usize) {
        let pcm = (sample * volume.clamp(0.0, 1.0) * f32::from(i16::MAX)) as i16;
        let bytes = pcm.to_le_bytes();
        stereo.extend_from_slice(&bytes);
        stereo.extend_from_slice(&bytes);
        position += step;
    }

    play_once(&stereo, device)
}

#[cfg(windows)]
fn play_once(stereo: &[u8], device: &str) -> bool {
    let mut playback = crate::wasapi_audio::Playback::new(device, OUTPUT_RATE, Arc::default());
    if !playback.ready() || playback.write_all(stereo).is_err() {
        return false;
    }
    playback.drain();
    true
}

#[cfg(not(windows))]
fn play_once(stereo: &[u8], device: &str) -> bool {
    let play = |program, target| {
        let Ok(mut child) = output_command(program, target).spawn() else {
            return false;
        };
        let written = child
            .stdin
            .take()
            .is_some_and(|mut stdin| stdin.write_all(stereo).is_ok());
        let exited = child.wait().is_ok_and(|status| status.success());
        written && exited
    };
    if device.is_empty() {
        OUTPUT_BACKENDS.into_iter().any(|program| play(program, ""))
    } else {
        let (program, target) = output_target(device);
        play(program, target)
    }
}

#[cfg(not(windows))]
fn output_command(program: &str, device: &str) -> Command {
    let rate = OUTPUT_RATE.to_string();
    let mut command = Command::new(program);
    match program {
        "pacat" => {
            command.args([
                "--raw",
                "--format=s16le",
                "--channels=2",
                "--rate",
                &rate,
                "--latency-msec=40",
                "--client-name=rustclient",
            ]);
            if !device.is_empty() {
                command.arg(format!("--device={device}"));
            }
        }
        "pw-cat" => {
            command.args([
                "--playback",
                "--format=s16",
                "--channels=2",
                "--rate",
                &rate,
                "--latency=40ms",
                "-",
            ]);
        }
        "aplay" => {
            if !device.is_empty() {
                command.args(["-D", device]);
            }
            command.args([
                "-q",
                "-t",
                "raw",
                "-f",
                "S16_LE",
                "-c",
                "2",
                "-r",
                &rate,
                "--buffer-time=60000",
            ]);
        }
        _ => unreachable!(),
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// Lists the playback devices, starting with the system default.
#[cfg(windows)]
pub fn list_output_devices() -> Vec<(String, String)> {
    crate::voice::with_default(crate::wasapi_audio::outputs())
}

/// Lists PulseAudio/PipeWire sinks, or ALSA hardware devices when no sinks are available.
#[cfg(not(windows))]
pub fn list_output_devices() -> Vec<(String, String)> {
    let mut devices = crate::voice::list_pulse_outputs();
    if devices.len() == 1
        && let Ok(out) = Command::new("aplay")
            .arg("-L")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        && out.status.success()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        let mut lines = text.lines().peekable();
        while let Some(line) = lines.next() {
            let Some(pcm) = line.strip_prefix("plughw:") else {
                continue;
            };
            let label = lines
                .peek()
                .filter(|line| line.starts_with(char::is_whitespace))
                .map_or(pcm, |line| line.trim());
            devices.push((label.to_owned(), format!("alsa:{line}")));
        }
    }
    devices
}

/// Mixes forever; the pipe's back pressure keeps the pace.
fn append_voice_pcm(
    shared: &Mutex<Shared>,
    player: usize,
    samples: &[i16],
    rate: u32,
    max_queued: usize,
) {
    if samples.is_empty() || rate == 0 {
        return;
    }
    let Ok(mut shared) = shared.lock() else {
        return;
    };
    if shared.voice_scale <= 0.0 {
        return;
    }
    let queue = shared.voice_streams.entry(player).or_default();
    if rate == OUTPUT_RATE {
        for &s in samples {
            queue.push_back(f32::from(s) / 32768.0);
        }
    } else {
        let ratio = f64::from(rate) / f64::from(OUTPUT_RATE);
        let out_len = ((samples.len() as f64) / ratio).ceil() as usize;
        for i in 0..out_len {
            let src = i as f64 * ratio;
            let idx = src as usize;
            let frac = (src - idx as f64) as f32;
            let a = f32::from(*samples.get(idx).unwrap_or(&0)) / 32768.0;
            let b =
                f32::from(*samples.get(idx + 1).unwrap_or(samples.last().unwrap_or(&0))) / 32768.0;
            queue.push_back(a + (b - a) * frac);
        }
    }
    if queue.len() > max_queued {
        let excess = queue.len() - max_queued;
        queue.drain(..excess);
    }
}

fn mix_thread(shared: &Mutex<Shared>, mut out: impl Write) {
    let mut mix = vec![0.0f32; CHUNK * 2];
    let mut bytes = vec![0u8; CHUNK * 4];
    // The pipe holds far more than a player should wait for, so the mix
    // is kept only `AHEAD` of the clock instead of filling it: a sound
    // then starts within that time of the shot that caused it.
    let start = std::time::Instant::now();
    let mut mixed = 0u64;
    loop {
        let due = std::time::Duration::from_secs_f64(mixed as f64 / f64::from(OUTPUT_RATE));
        if let Some(wait) = due.checked_sub(start.elapsed() + AHEAD) {
            std::thread::sleep(wait);
        }
        mixed += CHUNK as u64;
        mix.fill(0.0);
        if let Ok(mut shared) = shared.lock() {
            let (listener, right) = (shared.listener, shared.right);
            let volume = shared.volume.unwrap_or(MASTER_VOLUME);
            let groups = shared.groups;
            shared.voices.retain_mut(|voice| {
                let gain = volume * groups[voice.group as usize];
                let (left_gain, right_gain) = spatialize(voice, listener, right, gain);
                for frame in 0..CHUNK {
                    let Some(sample) = voice.next_sample() else {
                        return false;
                    };
                    mix[frame * 2] += sample * left_gain;
                    mix[frame * 2 + 1] += sample * right_gain;
                }
                voice.clip.loop_range.is_some()
                    || (voice.position as usize) < voice.clip.samples.len()
            });
            shared.dsp.process(&mut mix);
            // Mix voice chat after room DSP so VoIP stays dry and intelligible.
            let voice_gain = shared.voice_scale * volume;
            if voice_gain > 0.0 && !shared.voice_streams.is_empty() {
                shared.voice_streams.retain(|_, queue| {
                    for frame in 0..CHUNK {
                        let Some(sample) = queue.pop_front() else {
                            break;
                        };
                        let s = sample * voice_gain;
                        mix[frame * 2] += s;
                        mix[frame * 2 + 1] += s;
                    }
                    !queue.is_empty()
                });
            }
            if !shared.high_quality {
                // Cheap low-pass for `hisound 0`: average neighbouring frames.
                for frame in 1..CHUNK {
                    let i = frame * 2;
                    mix[i] = (mix[i] + mix[i - 2]) * 0.5;
                    mix[i + 1] = (mix[i + 1] + mix[i - 1]) * 0.5;
                }
            }
        }
        for (sample, out) in mix.iter().zip(bytes.as_chunks_mut::<2>().0) {
            let value = (sample.clamp(-1.0, 1.0) * 32767.0) as i16;
            *out = value.to_le_bytes();
        }
        if out.write_all(&bytes).is_err() {
            return;
        }
    }
}

/// The samples of an MP3 file, its channels mixed into one.
fn read_mp3(data: Vec<u8>) -> Option<Clip> {
    use symphonia::core::codecs::CodecParameters;
    use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
    use symphonia::core::formats::{FormatOptions, FormatReader};
    use symphonia::core::io::MediaSourceStream;

    let source = MediaSourceStream::new(Box::new(std::io::Cursor::new(data)), Default::default());
    let mut reader =
        symphonia::default::formats::MpaReader::try_new(source, FormatOptions::default()).ok()?;
    let Some(CodecParameters::Audio(params)) = reader.tracks().first()?.codec_params.clone() else {
        return None;
    };
    let mut decoder =
        symphonia::default::codecs::MpaDecoder::try_new(&params, &AudioDecoderOptions::default())
            .ok()?;
    let mut rate = 0;
    let mut samples = Vec::new();
    let mut frame = Vec::<f32>::new();
    while let Ok(Some(packet)) = reader.next_packet() {
        // A damaged frame is skipped.
        let Ok(decoded) = decoder.decode(&packet) else {
            continue;
        };
        rate = decoded.spec().rate();
        let channels = decoded.spec().channels().count().max(1);
        decoded.copy_to_vec_interleaved(&mut frame);
        samples.extend(
            frame
                .chunks(channels)
                .map(|channel| channel.iter().sum::<f32>() / channels as f32),
        );
        if samples.len() > MUSIC_SECONDS * rate as usize {
            break;
        }
    }
    (rate > 0 && !samples.is_empty()).then_some(Clip {
        rate,
        samples,
        loop_range: None,
    })
}

/// The footstep recordings of `player/`, by how their names start.
const FOOTSTEPS: [&str; 11] = [
    "pl_step",
    "pl_metal",
    "pl_dirt",
    "pl_duct",
    "pl_grate",
    "pl_tile",
    "pl_slosh",
    "pl_wade",
    "pl_swim",
    "pl_ladder",
    "pl_snow",
];

/// Longer than any sound of the game that does not loop: a track a server
/// plays, in seconds.
const TRACK_SECONDS: usize = 8;

fn group_of(name: &str, clip: &Clip) -> Group {
    let lower = name.to_ascii_lowercase();
    if lower.contains("fvox")
        || lower.starts_with("scientist/")
        || lower.contains("geiger")
        || lower.starts_with("plats/") && lower.contains("talk")
    {
        Group::Suit
    } else if lower.starts_with("music/")
        || lower.starts_with("media/")
        || lower.ends_with(".mp3")
        || lower.contains("/half-life")
        || lower.contains("gamestartup")
    {
        Group::Music
    } else if clip.loop_range.is_none() && clip.samples.len() > TRACK_SECONDS * clip.rate as usize {
        Group::Server
    } else if lower.starts_with("weapons/") {
        Group::Weapons
    } else if lower
        .strip_prefix("player/")
        .is_some_and(|file| FOOTSTEPS.iter().any(|start| file.starts_with(start)))
    {
        Group::Footsteps
    } else if lower.starts_with("radio/") {
        Group::Radio
    } else {
        Group::Other
    }
}

/// `S_SpatializeChannel`: fades with distance by the attenuation and
/// leans to the side the sound comes from.
fn spatialize(voice: &Voice, listener: Vec3, right: Vec3, master_volume: f32) -> (f32, f32) {
    let gain = voice.volume * master_volume;
    let Some(origin) = voice.origin else {
        return (gain, gain);
    };
    let offset = origin - listener;
    let distance = offset.length() * voice.attenuation / NOMINAL_CLIP_DISTANCE;
    let dot = right.dot(offset.normalize_or_zero());
    let (right_scale, left_scale) = if voice.attenuation == 0.0 {
        (1.0, 1.0)
    } else {
        (1.0 + dot, 1.0 - dot)
    };
    let fade = (1.0 - distance).max(0.0);
    (gain * fade * left_scale, gain * fade * right_scale)
}

/// A RIFF WAVE file of 8- or 16-bit PCM, mixed down to mono.
fn read_wav(data: &[u8]) -> Option<Clip> {
    if data.get(0..4)? != b"RIFF" || data.get(8..12)? != b"WAVE" {
        return None;
    }
    let mut at = 12;
    let mut format = None;
    let mut samples = None;
    let mut cue = None;
    let mut loop_marker = None;
    while at + 8 <= data.len() {
        let id = &data[at..at + 4];
        let size = u32::from_le_bytes(data[at + 4..at + 8].try_into().ok()?) as usize;
        let body = data.get(at + 8..(at + 8 + size).min(data.len()))?;
        match id {
            b"fmt " if body.len() >= 16 => {
                let kind = u16::from_le_bytes([body[0], body[1]]);
                let channels = u16::from_le_bytes([body[2], body[3]]).max(1);
                let rate = u32::from_le_bytes(body[4..8].try_into().ok()?);
                let bits = u16::from_le_bytes([body[14], body[15]]);
                if kind != 1 {
                    return None;
                }
                format = Some((channels, rate, bits));
            }
            b"data" => samples = Some(body),
            b"cue " if body.len() >= 28 && body[..4] != [0; 4] => {
                let id = u32::from_le_bytes(body[4..8].try_into().ok()?);
                let start = u32::from_le_bytes(body[24..28].try_into().ok()?) as usize;
                cue = Some((id, start));
            }
            b"LIST" if body.starts_with(b"adtl") => {
                let mut children = &body[4..];
                while children.len() >= 8 {
                    let len = u32::from_le_bytes(children[4..8].try_into().ok()?) as usize;
                    let Some(chunk) = children.get(8..8 + len) else {
                        break;
                    };
                    if &children[..4] == b"ltxt" && chunk.len() >= 12 && &chunk[8..12] == b"mark" {
                        let id = u32::from_le_bytes(chunk[0..4].try_into().ok()?);
                        let length = u32::from_le_bytes(chunk[4..8].try_into().ok()?) as usize;
                        loop_marker = Some((id, length));
                        break;
                    }
                    children = children.get(8 + len + len % 2..).unwrap_or_default();
                }
            }
            _ => {}
        }
        // Chunks are padded to even sizes.
        at += 8 + size + (size & 1);
    }

    let (channels, rate, bits) = format?;
    let body = samples?;
    let channels = usize::from(channels);
    let values: Vec<f32> = match bits {
        8 => body
            .iter()
            .map(|&byte| (f32::from(byte) - 128.0) / 128.0)
            .collect(),
        16 => body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| f32::from(i16::from_le_bytes(pair)) / 32768.0)
            .collect(),
        _ => return None,
    };
    let samples: Vec<f32> = values
        .chunks(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect();
    let loop_range = cue.and_then(|(id, start)| {
        let end = loop_marker
            .filter(|(marker_id, length)| *marker_id == id && *length > 0)
            .map_or(samples.len(), |(_, length)| start.saturating_add(length))
            .min(samples.len());
        (start < end).then_some(start..end)
    });
    Some(Clip {
        rate,
        samples,
        loop_range,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(bits: u16, payload: &[u8]) -> Vec<u8> {
        let mut data = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        data.extend(16u32.to_le_bytes());
        data.extend(1u16.to_le_bytes());
        data.extend(1u16.to_le_bytes());
        data.extend(11025u32.to_le_bytes());
        data.extend(0u32.to_le_bytes());
        data.extend(0u16.to_le_bytes());
        data.extend(bits.to_le_bytes());
        data.extend(b"data");
        data.extend((payload.len() as u32).to_le_bytes());
        data.extend(payload);
        data
    }

    #[test]
    fn wav_files_read_as_mono_floats() {
        let clip = read_wav(&wav(8, &[128, 255, 0])).unwrap();
        assert_eq!(clip.rate, 11025);
        assert_eq!(clip.samples[0], 0.0);
        assert!(clip.samples[1] > 0.99 && clip.samples[2] == -1.0);
        let clip = read_wav(&wav(16, &[0, 0x40])).unwrap();
        assert_eq!(clip.samples, vec![0.5]);
    }

    #[test]
    fn wav_cue_and_length_loop_without_replaying_the_intro() {
        let mut data = wav(8, &[128, 160, 192, 224]);
        data.extend_from_slice(b"cue ");
        data.extend(28u32.to_le_bytes());
        data.extend(1u32.to_le_bytes());
        data.extend(7u32.to_le_bytes());
        data.extend(1u32.to_le_bytes());
        data.extend_from_slice(b"data");
        data.extend([0; 8]);
        data.extend(1u32.to_le_bytes());
        data.extend_from_slice(b"LIST");
        data.extend(24u32.to_le_bytes());
        data.extend_from_slice(b"adtlltxt");
        data.extend(12u32.to_le_bytes());
        data.extend(7u32.to_le_bytes());
        data.extend(2u32.to_le_bytes());
        data.extend_from_slice(b"mark");

        let clip = Arc::new(read_wav(&data).unwrap());
        assert_eq!(clip.loop_range, Some(1..3));
        let mut voice = Voice {
            group: Group::Other,
            clip,
            position: 0.0,
            step: 1.0,
            entity: 3,
            channel: channel::STATIC,
            origin: None,
            volume: 1.0,
            attenuation: 0.0,
        };
        let samples = (0..6)
            .map(|_| voice.next_sample().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(samples, [0.0, 0.25, 0.5, 0.25, 0.5, 0.25]);
    }

    #[test]
    fn sounds_fall_into_their_groups() {
        let clip = |seconds: usize, looped: bool| Clip {
            rate: 100,
            samples: vec![0.0; seconds * 100],
            loop_range: looped.then_some(0..1),
        };
        let short = clip(1, false);
        assert_eq!(group_of("weapons/ak47-1.wav", &short), Group::Weapons);
        assert_eq!(group_of("player/pl_step3.wav", &short), Group::Footsteps);
        assert_eq!(group_of("player/pl_pain2.wav", &short), Group::Other);
        assert_eq!(group_of("radio/go.wav", &short), Group::Radio);
        assert_eq!(group_of("jail/song.wav", &clip(60, false)), Group::Server);
        assert_eq!(group_of("ambience/wind.wav", &clip(60, true)), Group::Other);
    }

    #[test]
    fn network_sound_changes_and_stops_only_the_matching_voice() {
        let clip = Arc::new(Clip {
            rate: OUTPUT_RATE,
            samples: vec![0.5; 12],
            loop_range: Some(4..12),
        });
        let files =
            GameFiles::for_game_dir(std::path::Path::new("/nonexistent/rustclient-sound-test"));
        let name = "ambience/loop.wav";
        let mut sound = Sound {
            files,
            shared: Arc::new(Mutex::new(Shared::default())),
            clips: HashMap::from([(name.into(), Some(clip))]),
            output: None,
            device: String::new(),
            next_default_backend: 0,
        };
        for entity in [17, 18] {
            sound.play(
                name,
                entity,
                channel::STATIC,
                None,
                1.0,
                ATTENUATION_NORMAL,
                100,
            );
        }
        sound.shared.lock().unwrap().voices[0].position = 6.0;
        assert!(sound.alter(name, 17, channel::STATIC, false, Some(0.4), Some(80)));
        {
            let shared = sound.shared.lock().unwrap();
            let [changed, untouched] = shared.voices.as_slice() else {
                panic!("expected two voices")
            };
            assert_eq!(changed.position, 6.0);
            assert_eq!(changed.volume, 0.4);
            assert_eq!(changed.step, 0.8);
            assert_eq!(untouched.volume, 1.0);
            assert_eq!(untouched.step, 1.0);
        }
        assert!(sound.alter(name, 17, channel::STATIC, true, None, None));
        assert!(!sound.alter(name, 17, channel::STATIC, true, None, None));
        assert_eq!(sound.shared.lock().unwrap().voices[0].entity, 18);
    }

    #[cfg(not(windows))]
    #[test]
    fn output_command_targets_the_selected_device() {
        let pulse = output_command("pacat", "alsa_output.usb.Headphones");
        assert!(
            pulse
                .get_args()
                .any(|arg| arg == "--device=alsa_output.usb.Headphones")
        );

        let alsa = output_command("aplay", "plughw:CARD=Device,DEV=0");
        let args: Vec<_> = alsa.get_args().collect();
        assert_eq!(&args[..2], &["-D", "plughw:CARD=Device,DEV=0"]);

        let default = output_command("pacat", "");
        assert!(
            !default
                .get_args()
                .any(|arg| arg.to_string_lossy().starts_with("--device"))
        );
    }

    /// Takes a few chunks, then hangs up.
    struct Sink(Vec<u8>);

    impl Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.0.len() >= CHUNK * 4 * 4 {
                return Err(std::io::ErrorKind::BrokenPipe.into());
            }
            self.0.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn voices_mix_into_the_output_and_end() {
        let shared = Mutex::new(Shared::default());
        shared.lock().unwrap().voices.push(Voice {
            group: Group::Other,
            clip: Arc::new(Clip {
                rate: OUTPUT_RATE,
                samples: vec![0.5; CHUNK + 10],
                loop_range: None,
            }),
            position: 0.0,
            step: 1.0,
            entity: 0,
            channel: 0,
            origin: None,
            volume: 1.0,
            attenuation: ATTENUATION_NORMAL,
        });
        let mut sink = Sink(Vec::new());
        mix_thread(&shared, &mut sink);
        let first = i16::from_le_bytes([sink.0[0], sink.0[1]]);
        assert_eq!(first, (0.5 * MASTER_VOLUME * 32767.0) as i16);
        // Past the clip's end the output is silent and the voice gone.
        let last = sink.0.len() - 2;
        assert_eq!(i16::from_le_bytes([sink.0[last], sink.0[last + 1]]), 0);
        assert!(shared.lock().unwrap().voices.is_empty());
    }

    #[test]
    fn sounds_fade_with_distance_and_lean_to_their_side() {
        let voice = |origin| Voice {
            group: Group::Other,
            clip: Arc::new(Clip {
                rate: 11025,
                samples: Vec::new(),
                loop_range: None,
            }),
            position: 0.0,
            step: 1.0,
            entity: 0,
            channel: 0,
            origin: Some(origin),
            volume: 1.0,
            attenuation: ATTENUATION_NORMAL,
        };
        let right = Vec3::new(0.0, -1.0, 0.0);
        let (left, right_gain) = spatialize(
            &voice(Vec3::new(0.0, -100.0, 0.0)),
            Vec3::ZERO,
            right,
            MASTER_VOLUME,
        );
        assert!(right_gain > left);
        let (far, _) = spatialize(
            &voice(Vec3::new(2000.0, 0.0, 0.0)),
            Vec3::ZERO,
            right,
            MASTER_VOLUME,
        );
        assert_eq!(far, 0.0);
    }
}
