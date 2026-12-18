//! Playback and microphone on Windows, through WASAPI in shared mode: Windows
//! mixes the game with other programs and converts the sample rate.
//!
//! A stream follows its device: when that is unplugged, or Windows switches to
//! another default, it moves there, and back once the chosen one returns.

use std::collections::VecDeque;
use std::io::{Error, ErrorKind, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use wasapi::{
    AudioCaptureClient, AudioClient, AudioRenderClient, Device, DeviceEnumerator, DeviceState,
    Direction, SampleType, StreamMode, WasapiError, WaveFormat,
};

/// What the device may hold, in units of 100 ns.
const BUFFER: i64 = 80 * 10_000;
/// How often a stream looks whether it should be on another device.
const CHECK: Duration = Duration::from_secs(1);
const POLL: Duration = Duration::from_millis(3);
/// A device whose buffer does not move for this long is taken for lost.
const STALLED: Duration = Duration::from_secs(2);

type Result<T> = std::result::Result<T, WasapiError>;

/// `(name, id)` of the active devices.
fn list(direction: Direction) -> Vec<(String, String)> {
    // On a thread of its own, as the window's thread has another COM mode.
    std::thread::spawn(move || {
        let _ = wasapi::initialize_mta();
        let devices = DeviceEnumerator::new()?.get_device_collection(direction)?;
        let mut found = Vec::new();
        for index in 0..devices.get_nbr_devices()? {
            let device = devices.get_device_at_index(index)?;
            if let (Ok(name), Ok(id)) = (device.get_friendlyname(), device.get_id()) {
                found.push((name, id));
            }
        }
        Ok(found)
    })
    .join()
    .unwrap_or_else(|_| Ok(Vec::new()))
    .unwrap_or_else(|error: WasapiError| {
        eprintln!("sound: cannot list devices: {error}");
        Vec::new()
    })
}

pub fn outputs() -> Vec<(String, String)> {
    list(Direction::Render)
}

pub fn inputs() -> Vec<(String, String)> {
    list(Direction::Capture)
}

/// The device called `id` while it is there, or else the default one.
fn wanted(enumerator: &DeviceEnumerator, id: &str, direction: Direction) -> Result<Device> {
    if !id.is_empty()
        && let Ok(device) = enumerator.get_device(id)
        && matches!(device.get_state(), Ok(DeviceState::Active))
        && device.get_direction() == direction
    {
        return Ok(device);
    }
    enumerator.get_default_device(direction)
}

/// An open stream of 16-bit samples.
struct Stream<T> {
    device: String,
    client: AudioClient,
    service: T,
}

impl<T> Stream<T> {
    fn open(
        device: &Device,
        direction: Direction,
        rate: u32,
        channels: usize,
        service: impl Fn(&AudioClient) -> Result<T>,
    ) -> Result<Self> {
        let mut client = device.get_iaudioclient()?;
        let format = WaveFormat::new(16, 16, SampleType::Int, rate as usize, channels, None);
        let mode = StreamMode::PollingShared {
            autoconvert: true,
            buffer_duration_hns: BUFFER,
        };
        client.initialize_client(&format, direction, mode, None)?;
        let service = service(&client)?;
        client.start_stream()?;
        Ok(Self {
            device: device.get_id()?,
            client,
            service,
        })
    }
}

/// Keeps a stream on the device it should be on.
struct Follower<T> {
    enumerator: Option<DeviceEnumerator>,
    stream: Option<Stream<T>>,
    id: String,
    direction: Direction,
    checked: Option<Instant>,
    /// The last trouble told, so that it is told once.
    told: String,
}

impl<T> Follower<T> {
    /// To be made on the thread that uses it.
    fn new(id: &str, direction: Direction) -> Self {
        let _ = wasapi::initialize_mta();
        Self {
            enumerator: None,
            stream: None,
            id: id.to_owned(),
            direction,
            checked: None,
            told: String::new(),
        }
    }

    fn follow(&mut self, open: impl Fn(&Device) -> Result<Stream<T>>) {
        if self.checked.is_some_and(|at| at.elapsed() < CHECK) {
            return;
        }
        self.checked = Some(Instant::now());
        if let Err(error) = self.check(open) {
            self.stream = None;
            self.tell(&error.to_string());
        }
    }

    fn check(&mut self, open: impl Fn(&Device) -> Result<Stream<T>>) -> Result<()> {
        if self.enumerator.is_none() {
            self.enumerator = Some(DeviceEnumerator::new()?);
        }
        let Some(enumerator) = &self.enumerator else {
            return Ok(());
        };
        let device = wanted(enumerator, &self.id, self.direction)?;
        let id = device.get_id()?;
        if self
            .stream
            .as_ref()
            .is_none_or(|stream| stream.device != id)
        {
            // The old one goes first: some devices take a single stream.
            self.stream = None;
            self.stream = Some(open(&device)?);
            self.told.clear();
            let name = device.get_friendlyname().unwrap_or(id);
            println!("sound: {} {name}", self.kind());
        }
        Ok(())
    }

    fn kind(&self) -> &'static str {
        match self.direction {
            Direction::Render => "output",
            Direction::Capture => "microphone",
        }
    }

    /// Closes a stream that failed; the next check opens it again.
    fn fail(&mut self, error: &str) {
        self.stream = None;
        self.tell(error);
    }

    fn tell(&mut self, error: &str) {
        if self.told != error {
            eprintln!("sound: {}: {error}", self.kind());
            error.clone_into(&mut self.told);
        }
    }
}

/// Stereo playback. Writing waits for room, and fails only once stopped:
/// without a device the samples are dropped.
pub struct Playback {
    follower: Follower<AudioRenderClient>,
    rate: u32,
    stop: Arc<AtomicBool>,
}

const FRAME: usize = 4;

impl Playback {
    pub fn new(device: &str, rate: u32, stop: Arc<AtomicBool>) -> Self {
        Self {
            follower: Follower::new(device, Direction::Render),
            rate,
            stop,
        }
    }

    fn follow(&mut self) {
        let rate = self.rate;
        self.follower.follow(|device| {
            Stream::open(
                device,
                Direction::Render,
                rate,
                2,
                AudioClient::get_audiorenderclient,
            )
        });
    }

    /// Whether a device is open, after trying to open one.
    pub fn ready(&mut self) -> bool {
        self.follow();
        self.follower.stream.is_some()
    }

    /// Waits until everything written was heard.
    pub fn drain(&mut self) {
        let started = Instant::now();
        while let Some(stream) = &self.follower.stream
            && started.elapsed() < STALLED
            && stream
                .client
                .get_current_padding()
                .is_ok_and(|frames| frames > 0)
        {
            std::thread::sleep(POLL);
        }
        // What left the buffer is still on its way through the mixer.
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Writes what fits of `bytes`, and returns how much that was.
fn write_some(stream: &Stream<AudioRenderClient>, bytes: &[u8]) -> Result<usize> {
    let room = stream.client.get_available_space_in_frames()? as usize * FRAME;
    let length = room.min(bytes.len() / FRAME * FRAME);
    if length > 0 {
        stream.service.write_to_device(&bytes[..length], None)?;
    }
    Ok(length)
}

impl Write for Playback {
    /// Takes whole frames only.
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let started = Instant::now();
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return Err(ErrorKind::BrokenPipe.into());
            }
            if bytes.len() < FRAME {
                return Err(Error::from(ErrorKind::InvalidInput));
            }
            self.follow();
            let Some(stream) = &self.follower.stream else {
                return Ok(bytes.len());
            };
            match write_some(stream, bytes) {
                Ok(0) if started.elapsed() > STALLED => self.follower.fail("the device stalled"),
                Ok(0) => std::thread::sleep(POLL),
                Ok(written) => return Ok(written),
                Err(error) => self.follower.fail(&error.to_string()),
            }
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Puts everything the microphone has ready into `bytes`.
fn read_all(stream: &Stream<AudioCaptureClient>, bytes: &mut VecDeque<u8>) -> Result<()> {
    while stream.service.get_next_packet_size()?.unwrap_or(0) > 0 {
        stream.service.read_from_device_to_deque(bytes)?;
    }
    Ok(())
}

/// Records mono samples into `samples`, the latest `limit` of them, until
/// stopped.
pub fn capture(
    device: &str,
    rate: u32,
    samples: &Mutex<VecDeque<i16>>,
    limit: usize,
    stop: &AtomicBool,
) {
    let mut follower = Follower::new(device, Direction::Capture);
    let mut bytes = VecDeque::new();
    while !stop.load(Ordering::Relaxed) {
        follower.follow(|device| {
            Stream::open(
                device,
                Direction::Capture,
                rate,
                1,
                AudioClient::get_audiocaptureclient,
            )
        });
        if let Some(stream) = &follower.stream
            && let Err(error) = read_all(stream, &mut bytes)
        {
            follower.fail(&error.to_string());
        }
        if bytes.len() >= 2 {
            let Ok(mut queue) = samples.lock() else {
                return;
            };
            while bytes.len() >= 2
                && let (Some(low), Some(high)) = (bytes.pop_front(), bytes.pop_front())
            {
                queue.push_back(i16::from_le_bytes([low, high]));
            }
            let excess = queue.len().saturating_sub(limit);
            queue.drain(..excess);
        }
        std::thread::sleep(POLL);
    }
}
