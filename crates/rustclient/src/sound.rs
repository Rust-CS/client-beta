//! Sound: WAV files from the game, mixed in a thread of their own and
//! placed in space the way the engine's `S_SpatializeChannel` places
//! them. The mix goes out as raw samples to the system's sound server
//! through `pacat`, `pw-cat` or `aplay`, whichever is there; without
//! one the game is silent.

use std::collections::HashMap;
use std::io::Write;
use std::process::{Child, Command, Stdio};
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

/// Channels of an entity; a new sound on one stops the old, except on
/// `AUTO`.
pub mod channel {
    pub const AUTO: i32 = 0;
    pub const WEAPON: i32 = 1;
    pub const BODY: i32 = 4;
}

/// `ATTN_NORM`: how fast most sounds fade with distance.
pub const ATTENUATION_NORMAL: f32 = 0.8;

/// A sound's samples, mono.
struct Clip {
    rate: u32,
    samples: Vec<f32>,
}

/// One sound playing.
struct Voice {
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

#[derive(Default)]
struct Shared {
    voices: Vec<Voice>,
    listener: Vec3,
    right: Vec3,
    volume: Option<f32>,
}

pub struct Sound {
    files: GameFiles,
    shared: Arc<Mutex<Shared>>,
    clips: HashMap<String, Option<Arc<Clip>>>,
    /// The sound server's process, kept so it lives as long as we do.
    _output: Option<Child>,
}

impl Sound {
    /// Starts the mix. Without a way out the sounds are still tracked,
    /// only nothing is heard.
    pub fn start(files: GameFiles) -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let output = spawn_output();
        let output = match output {
            Some(mut child) => {
                let stdin = child.stdin.take();
                if let Some(stdin) = stdin {
                    let shared = shared.clone();
                    std::thread::spawn(move || mix_thread(&shared, stdin));
                }
                Some(child)
            }
            None => {
                eprintln!("sound: no pacat, pw-cat or aplay found; playing silently");
                None
            }
        };
        Sound {
            files,
            shared,
            clips: HashMap::new(),
            _output: output,
        }
    }

    /// Where the listener is and which way is right.
    pub fn set_volume(&self, volume: f32) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.volume = Some(volume);
        }
    }

    pub fn set_listener(&self, origin: Vec3, right: Vec3) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.listener = origin;
            shared.right = right;
        }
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
        let step = f64::from(clip.rate) / f64::from(OUTPUT_RATE) * f64::from(pitch.max(1)) / 100.0;
        let Ok(mut shared) = self.shared.lock() else {
            return;
        };
        if channel != channel::AUTO {
            shared
                .voices
                .retain(|voice| voice.entity != entity || voice.channel != channel);
        }
        shared.voices.push(Voice {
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

/// The first player there is for raw 16-bit stereo samples.
fn spawn_output() -> Option<Child> {
    let rate = OUTPUT_RATE.to_string();
    let candidates: [(&str, Vec<&str>); 3] = [
        (
            "pacat",
            vec![
                "--raw",
                "--format=s16le",
                "--channels=2",
                "--rate",
                &rate,
                "--latency-msec=40",
                "--client-name=rustclient",
            ],
        ),
        (
            "pw-cat",
            vec![
                "--playback",
                "--format=s16",
                "--channels=2",
                "--rate",
                &rate,
                "--latency=40ms",
                "-",
            ],
        ),
        (
            "aplay",
            vec![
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
            ],
        ),
    ];
    candidates.into_iter().find_map(|(program, args)| {
        Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()
    })
}

/// Mixes forever; the pipe's back pressure keeps the pace.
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
            shared.voices.retain_mut(|voice| {
                let (left_gain, right_gain) = spatialize(voice, listener, right, volume);
                for frame in 0..CHUNK {
                    let index = voice.position as usize;
                    let Some(&sample) = voice.clip.samples.get(index) else {
                        return false;
                    };
                    mix[frame * 2] += sample * left_gain;
                    mix[frame * 2 + 1] += sample * right_gain;
                    voice.position += voice.step;
                }
                (voice.position as usize) < voice.clip.samples.len()
            });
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
    let samples = values
        .chunks(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect();
    Some(Clip { rate, samples })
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
            clip: Arc::new(Clip {
                rate: OUTPUT_RATE,
                samples: vec![0.5; CHUNK + 10],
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
            clip: Arc::new(Clip {
                rate: 11025,
                samples: Vec::new(),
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
