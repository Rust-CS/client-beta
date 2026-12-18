//! GoldSrc / CS 1.6 voice chat: Steam Voice (Opus PLC) framing, dynamic
//! `libopus` decode/encode, per-player PLC state, mute/`vban` tracking, and
//! raw PCM fallback.

use std::collections::hash_map::Entry;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::ffi::{c_int, c_void};
#[cfg(not(windows))]
use std::io::Read;
#[cfg(not(windows))]
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use libloading::Library;

/// Default Steam Voice sample rate (24 kHz mono).
pub const STEAM_VOICE_RATE: u32 = 24_000;
/// Standard 20 ms Opus frame at 24 kHz.
pub const STEAM_VOICE_FRAME_SAMPLES: usize = 480;
/// Valid public individual SteamID64 used on LAN when Steam API is unavailable.
pub const FALLBACK_STEAM_ID: u64 = 0x0110_0001_0000_0001;
/// Default VOIP bitrate for Opus transmit (24 kbps).
const TRANSMIT_BITRATE: i32 = 24_000;
/// GoldSrc legacy `voice_speex` narrowband sample rate (8 kHz mono).
pub const SPEEX_VOICE_RATE: u32 = 8_000;
/// GoldSrc legacy `voice_speex` frame size (20 ms @ 8 kHz = 160 samples).
pub const SPEEX_FRAME_SAMPLES: usize = 160;
const SPEEX_MODEID_NB: c_int = 0;
const SPEEX_SET_ENH: c_int = 0;
const SPEEX_SET_QUALITY: c_int = 4;
const SPEEX_SET_SAMPLING_RATE: c_int = 24;
/// Max captured samples kept in the mic ring buffer (~500 ms @ 24 kHz).
const MAX_MIC_BUFFER_SAMPLES: usize = STEAM_VOICE_RATE as usize / 2;
/// Max 20 ms Opus frames packed into a single `clc_voicedata` packet.
const MAX_FRAMES_PER_PACKET: usize = 4;
/// Maximum Opus frame size (120 ms at 48 kHz).
const MAX_OPUS_FRAME_SAMPLES: usize = 5760;
/// `OPUS_APPLICATION_VOIP`
pub const OPUS_APPLICATION_VOIP: c_int = 2048;
/// `OPUS_RESET_STATE`
const OPUS_RESET_STATE: c_int = 4028;
/// `OPUS_SET_BITRATE_REQUEST`
const OPUS_SET_BITRATE_REQUEST: c_int = 4002;
/// `OPUS_SET_INBAND_FEC_REQUEST`
const OPUS_SET_INBAND_FEC_REQUEST: c_int = 4012;
/// Maximum number of consecutive PLC frames synthesized on a sequence gap.
const MAX_PLC_FRAMES: u16 = 10;
/// Maximum silence samples accepted from a single TLV chunk (1 second @ 48 kHz).
const MAX_SILENCE_SAMPLES: usize = 48_000;

/// Payload TLV tags inside a Steam Voice packet.
pub mod tag {
    pub const SILENCE: u8 = 0x00;
    pub const OPUS_PLC: u8 = 0x06;
    pub const SAMPLE_RATE: u8 = 0x0B;
}

/// Sentinel frame size inside an `OPUS_PLC` chunk meaning end-of-transmission / reset.
pub const OPUS_PLC_RESET: u16 = 0xFFFF;

type OpusDecoderCreateFn =
    unsafe extern "C" fn(fs: i32, channels: c_int, error: *mut c_int) -> *mut c_void;
type OpusDecodeFn = unsafe extern "C" fn(
    st: *mut c_void,
    data: *const u8,
    len: i32,
    pcm: *mut i16,
    frame_size: c_int,
    decode_fec: c_int,
) -> c_int;
type OpusDecoderCtlFn = unsafe extern "C" fn(st: *mut c_void, request: c_int, ...) -> c_int;
type OpusDecoderDestroyFn = unsafe extern "C" fn(st: *mut c_void);

type OpusEncoderCreateFn = unsafe extern "C" fn(
    fs: i32,
    channels: c_int,
    application: c_int,
    error: *mut c_int,
) -> *mut c_void;
type OpusEncodeFn = unsafe extern "C" fn(
    st: *mut c_void,
    pcm: *const i16,
    frame_size: c_int,
    data: *mut u8,
    max_data_bytes: i32,
) -> i32;
type OpusEncoderCtlFn = unsafe extern "C" fn(st: *mut c_void, request: c_int, ...) -> c_int;
type OpusEncoderDestroyFn = unsafe extern "C" fn(st: *mut c_void);

struct OpusLib {
    /// None for the codec built into the client.
    _lib: Option<Library>,
    decoder_create: OpusDecoderCreateFn,
    decode: OpusDecodeFn,
    /// None for the built-in one, which has no C varargs.
    decoder_ctl: Option<OpusDecoderCtlFn>,
    decoder_destroy: OpusDecoderDestroyFn,
    encoder_create: OpusEncoderCreateFn,
    encode: OpusEncodeFn,
    encoder_ctl: Option<OpusEncoderCtlFn>,
    encoder_destroy: OpusEncoderDestroyFn,
}

// SAFETY: libopus function pointers are process-global and thread-safe to invoke
// on distinct encoder/decoder instances.
unsafe impl Send for OpusLib {}
unsafe impl Sync for OpusLib {}

impl OpusLib {
    /// # Safety
    /// `decoder` must come from this library's `decoder_create`.
    unsafe fn reset_decoder(&self, decoder: *mut c_void) {
        unsafe {
            match self.decoder_ctl {
                Some(ctl) => ctl(decoder, OPUS_RESET_STATE),
                None => unsafe_libopus::opus_decoder_ctl!(decoder.cast(), OPUS_RESET_STATE,),
            };
        }
    }

    /// # Safety
    /// `encoder` must come from this library's `encoder_create`, and `request`
    /// must take one integer.
    unsafe fn set_encoder(&self, encoder: *mut c_void, request: c_int, value: c_int) {
        unsafe {
            match self.encoder_ctl {
                Some(ctl) => ctl(encoder, request, value),
                None => unsafe_libopus::opus_encoder_ctl!(encoder.cast(), request, value),
            };
        }
    }
}

/// libopus 1.3.1 in Rust, for systems that come without the library.
mod built_in_opus {
    use super::{OpusLib, c_int, c_void};

    unsafe extern "C" fn decoder_create(
        rate: i32,
        channels: c_int,
        error: *mut c_int,
    ) -> *mut c_void {
        unsafe { unsafe_libopus::opus_decoder_create(rate, channels, error).cast() }
    }

    unsafe extern "C" fn decode(
        decoder: *mut c_void,
        data: *const u8,
        len: i32,
        pcm: *mut i16,
        frame_size: c_int,
        fec: c_int,
    ) -> c_int {
        unsafe { unsafe_libopus::opus_decode(decoder.cast(), data, len, pcm, frame_size, fec) }
    }

    unsafe extern "C" fn decoder_destroy(decoder: *mut c_void) {
        unsafe { unsafe_libopus::opus_decoder_destroy(decoder.cast()) }
    }

    unsafe extern "C" fn encoder_create(
        rate: i32,
        channels: c_int,
        application: c_int,
        error: *mut c_int,
    ) -> *mut c_void {
        unsafe { unsafe_libopus::opus_encoder_create(rate, channels, application, error).cast() }
    }

    unsafe extern "C" fn encode(
        encoder: *mut c_void,
        pcm: *const i16,
        frame_size: c_int,
        data: *mut u8,
        max_len: i32,
    ) -> i32 {
        unsafe { unsafe_libopus::opus_encode(encoder.cast(), pcm, frame_size, data, max_len) }
    }

    unsafe extern "C" fn encoder_destroy(encoder: *mut c_void) {
        unsafe { unsafe_libopus::opus_encoder_destroy(encoder.cast()) }
    }

    pub static LIB: OpusLib = OpusLib {
        _lib: None,
        decoder_create,
        decode,
        decoder_ctl: None,
        decoder_destroy,
        encoder_create,
        encode,
        encoder_ctl: None,
        encoder_destroy,
    };
}

/// The system's libopus, or the built-in one without it.
fn opus_lib() -> &'static OpusLib {
    static LIB: OnceLock<Option<OpusLib>> = OnceLock::new();
    LIB.get_or_init(|| {
        let candidates = [
            "libopus.so.0",
            "libopus.so",
            "libopus.0.dylib",
            "opus.dll",
            "libopus-0.dll",
        ];
        for name in candidates {
            // SAFETY: loading the system libopus shared library and resolving standard C symbols.
            let Ok(lib) = (unsafe { Library::new(name) }) else {
                continue;
            };
            let loaded = unsafe {
                (|| -> Result<OpusLib, libloading::Error> {
                    let decoder_create =
                        *lib.get::<OpusDecoderCreateFn>(b"opus_decoder_create\0")?;
                    let decode = *lib.get::<OpusDecodeFn>(b"opus_decode\0")?;
                    let decoder_ctl = *lib.get::<OpusDecoderCtlFn>(b"opus_decoder_ctl\0")?;
                    let decoder_destroy =
                        *lib.get::<OpusDecoderDestroyFn>(b"opus_decoder_destroy\0")?;
                    let encoder_create =
                        *lib.get::<OpusEncoderCreateFn>(b"opus_encoder_create\0")?;
                    let encode = *lib.get::<OpusEncodeFn>(b"opus_encode\0")?;
                    let encoder_ctl = *lib.get::<OpusEncoderCtlFn>(b"opus_encoder_ctl\0")?;
                    let encoder_destroy =
                        *lib.get::<OpusEncoderDestroyFn>(b"opus_encoder_destroy\0")?;
                    Ok(OpusLib {
                        _lib: Some(lib),
                        decoder_create,
                        decode,
                        decoder_ctl: Some(decoder_ctl),
                        decoder_destroy,
                        encoder_create,
                        encode,
                        encoder_ctl: Some(encoder_ctl),
                        encoder_destroy,
                    })
                })()
            };
            if let Ok(opus) = loaded {
                return Some(opus);
            }
        }
        None
    })
    .as_ref()
    .unwrap_or(&built_in_opus::LIB)
}

/// Safe wrapper around an `OpusDecoder*` (mono).
pub struct OpusDecoder {
    lib: &'static OpusLib,
    raw: *mut c_void,
}

// SAFETY: `OpusDecoder` owns its opaque libopus handle exclusively.
unsafe impl Send for OpusDecoder {}

impl OpusDecoder {
    pub fn new(sample_rate: u32) -> Option<Self> {
        Self::with(opus_lib(), sample_rate)
    }

    fn with(lib: &'static OpusLib, sample_rate: u32) -> Option<Self> {
        let mut err: c_int = 0;
        // SAFETY: valid sample rate and mono channel count.
        let raw = unsafe { (lib.decoder_create)(sample_rate as i32, 1, &mut err) };
        if raw.is_null() || err != 0 {
            return None;
        }
        Some(Self { lib, raw })
    }

    pub fn reset(&mut self) {
        // SAFETY: `raw` was created by this library.
        unsafe { self.lib.reset_decoder(self.raw) };
    }

    /// Decodes one Opus packet, or synthesizes `plc_samples` via PLC when `data` is `None`.
    pub fn decode(&mut self, data: Option<&[u8]>, out: &mut Vec<i16>, plc_samples: usize) -> usize {
        let frame_size = match data {
            Some(_) => MAX_OPUS_FRAME_SAMPLES,
            None => plc_samples.clamp(1, MAX_OPUS_FRAME_SAMPLES),
        };
        let mut buf = vec![0i16; frame_size];
        let (ptr, len) = match data {
            Some(bytes) => (bytes.as_ptr(), bytes.len() as i32),
            None => (std::ptr::null(), 0),
        };
        // SAFETY: `raw` is a live OpusDecoder and `buf` holds `frame_size` mono i16 samples.
        let decoded = unsafe {
            (self.lib.decode)(self.raw, ptr, len, buf.as_mut_ptr(), frame_size as c_int, 0)
        };
        if decoded > 0 {
            out.extend_from_slice(&buf[..decoded as usize]);
            decoded as usize
        } else {
            0
        }
    }
}

impl Drop for OpusDecoder {
    fn drop(&mut self) {
        // SAFETY: `raw` was created by `opus_decoder_create`.
        unsafe { (self.lib.decoder_destroy)(self.raw) };
    }
}

/// Safe wrapper around an `OpusEncoder*` (mono VOIP).
#[allow(dead_code)]
pub struct OpusEncoder {
    lib: &'static OpusLib,
    raw: *mut c_void,
    sample_rate: u32,
}

// SAFETY: `OpusEncoder` owns its opaque libopus handle exclusively.
unsafe impl Send for OpusEncoder {}

#[allow(dead_code)]
impl OpusEncoder {
    pub fn new(sample_rate: u32, bitrate: i32) -> Option<Self> {
        Self::with(opus_lib(), sample_rate, bitrate)
    }

    fn with(lib: &'static OpusLib, sample_rate: u32, bitrate: i32) -> Option<Self> {
        let mut err: c_int = 0;
        // SAFETY: valid sample rate, mono, VOIP application.
        let raw =
            unsafe { (lib.encoder_create)(sample_rate as i32, 1, OPUS_APPLICATION_VOIP, &mut err) };
        if raw.is_null() || err != 0 {
            return None;
        }
        unsafe {
            lib.set_encoder(raw, OPUS_SET_BITRATE_REQUEST, bitrate);
            lib.set_encoder(raw, OPUS_SET_INBAND_FEC_REQUEST, 1);
        }
        Some(Self {
            lib,
            raw,
            sample_rate,
        })
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn encode(&mut self, pcm: &[i16], out: &mut [u8]) -> Option<usize> {
        // SAFETY: `raw` is a live OpusEncoder and buffers are valid.
        let written = unsafe {
            (self.lib.encode)(
                self.raw,
                pcm.as_ptr(),
                pcm.len() as c_int,
                out.as_mut_ptr(),
                out.len() as i32,
            )
        };
        (written > 0).then_some(written as usize)
    }
}

impl Drop for OpusEncoder {
    fn drop(&mut self) {
        // SAFETY: `raw` was created by `opus_encoder_create`.
        unsafe { (self.lib.encoder_destroy)(self.raw) };
    }
}

/// Maps GoldSrc `sv_voicequality` (1..=5) to `(speex_quality, encoded_frame_bytes)`.
pub fn speex_quality_params(goldsrc_quality: u8) -> (c_int, usize) {
    match goldsrc_quality {
        1 => (0, 6),
        2 => (2, 15),
        3 => (4, 20),
        4 => (6, 28),
        5 => (8, 38),
        _ => (4, 20),
    }
}

/// The size of each frame of a GoldSrc Speex packet, read from the frames
/// themselves: a narrowband frame opens with a zero bit and its submode, which
/// sets its length. `None` when `data` is not such a packet.
pub fn speex_frame_bytes(data: &[u8]) -> Option<usize> {
    let header = data.first()? >> 3;
    let size = match header {
        1 => 6,
        2 => 15,
        3 => 20,
        4 => 28,
        5 => 38,
        6 => 46,
        7 => 62,
        8 => 10,
        _ => return None,
    };
    (data.len() % size == 0 && data.chunks(size).all(|frame| frame[0] >> 3 == header))
        .then_some(size)
}

#[repr(C)]
struct SpeexBits {
    chars: *mut u8,
    nb_bits: c_int,
    char_ptr: c_int,
    bit_ptr: c_int,
    owner: c_int,
    overflow: c_int,
    buf_size: c_int,
    reserved1: c_int,
    reserved2: *mut c_void,
    _pad: [usize; 4],
}

impl Default for SpeexBits {
    fn default() -> Self {
        Self {
            chars: std::ptr::null_mut(),
            nb_bits: 0,
            char_ptr: 0,
            bit_ptr: 0,
            owner: 0,
            overflow: 0,
            buf_size: 0,
            reserved1: 0,
            reserved2: std::ptr::null_mut(),
            _pad: [0; 4],
        }
    }
}

type SpeexLibGetModeFn = unsafe extern "C" fn(mode: c_int) -> *const c_void;
type SpeexBitsInitFn = unsafe extern "C" fn(bits: *mut SpeexBits);
type SpeexBitsDestroyFn = unsafe extern "C" fn(bits: *mut SpeexBits);
type SpeexBitsResetFn = unsafe extern "C" fn(bits: *mut SpeexBits);
type SpeexBitsReadFromFn = unsafe extern "C" fn(bits: *mut SpeexBits, bytes: *const u8, len: c_int);
type SpeexBitsWriteFn =
    unsafe extern "C" fn(bits: *mut SpeexBits, bytes: *mut u8, max_len: c_int) -> c_int;
type SpeexInitFn = unsafe extern "C" fn(mode: *const c_void) -> *mut c_void;
type SpeexCtlFn =
    unsafe extern "C" fn(state: *mut c_void, request: c_int, ptr: *mut c_void) -> c_int;
type SpeexDestroyFn = unsafe extern "C" fn(state: *mut c_void);
type SpeexDecodeIntFn =
    unsafe extern "C" fn(state: *mut c_void, bits: *mut SpeexBits, out: *mut i16) -> c_int;
type SpeexEncodeIntFn =
    unsafe extern "C" fn(state: *mut c_void, input: *mut i16, bits: *mut SpeexBits) -> c_int;

struct SpeexLib {
    _lib: Library,
    get_mode: SpeexLibGetModeFn,
    bits_init: SpeexBitsInitFn,
    bits_destroy: SpeexBitsDestroyFn,
    bits_reset: SpeexBitsResetFn,
    bits_read_from: SpeexBitsReadFromFn,
    bits_write: SpeexBitsWriteFn,
    decoder_init: SpeexInitFn,
    decoder_ctl: SpeexCtlFn,
    decoder_destroy: SpeexDestroyFn,
    decode_int: SpeexDecodeIntFn,
    encoder_init: SpeexInitFn,
    encoder_ctl: SpeexCtlFn,
    encoder_destroy: SpeexDestroyFn,
    encode_int: SpeexEncodeIntFn,
}

// SAFETY: libspeex function pointers are process-global and thread-safe on distinct states.
unsafe impl Send for SpeexLib {}
unsafe impl Sync for SpeexLib {}

fn speex_lib() -> Option<&'static SpeexLib> {
    static LIB: OnceLock<Option<SpeexLib>> = OnceLock::new();
    LIB.get_or_init(|| {
        let candidates = [
            "libspeex.so.1",
            "libspeex.so",
            "libspeex.1.dylib",
            "libspeex.dll",
        ];
        for name in candidates {
            let Ok(lib) = (unsafe { Library::new(name) }) else {
                continue;
            };
            let loaded = unsafe {
                (|| -> Result<SpeexLib, libloading::Error> {
                    let get_mode = *lib.get::<SpeexLibGetModeFn>(b"speex_lib_get_mode\0")?;
                    let bits_init = *lib.get::<SpeexBitsInitFn>(b"speex_bits_init\0")?;
                    let bits_destroy = *lib.get::<SpeexBitsDestroyFn>(b"speex_bits_destroy\0")?;
                    let bits_reset = *lib.get::<SpeexBitsResetFn>(b"speex_bits_reset\0")?;
                    let bits_read_from =
                        *lib.get::<SpeexBitsReadFromFn>(b"speex_bits_read_from\0")?;
                    let bits_write = *lib.get::<SpeexBitsWriteFn>(b"speex_bits_write\0")?;
                    let decoder_init = *lib.get::<SpeexInitFn>(b"speex_decoder_init\0")?;
                    let decoder_ctl = *lib.get::<SpeexCtlFn>(b"speex_decoder_ctl\0")?;
                    let decoder_destroy = *lib.get::<SpeexDestroyFn>(b"speex_decoder_destroy\0")?;
                    let decode_int = *lib.get::<SpeexDecodeIntFn>(b"speex_decode_int\0")?;
                    let encoder_init = *lib.get::<SpeexInitFn>(b"speex_encoder_init\0")?;
                    let encoder_ctl = *lib.get::<SpeexCtlFn>(b"speex_encoder_ctl\0")?;
                    let encoder_destroy = *lib.get::<SpeexDestroyFn>(b"speex_encoder_destroy\0")?;
                    let encode_int = *lib.get::<SpeexEncodeIntFn>(b"speex_encode_int\0")?;
                    Ok(SpeexLib {
                        _lib: lib,
                        get_mode,
                        bits_init,
                        bits_destroy,
                        bits_reset,
                        bits_read_from,
                        bits_write,
                        decoder_init,
                        decoder_ctl,
                        decoder_destroy,
                        decode_int,
                        encoder_init,
                        encoder_ctl,
                        encoder_destroy,
                        encode_int,
                    })
                })()
            };
            if let Ok(speex) = loaded {
                return Some(speex);
            }
        }
        None
    })
    .as_ref()
}

/// Returns whether system `libspeex` is available at runtime.
#[allow(dead_code)]
pub fn speex_available() -> bool {
    speex_lib().is_some()
}

/// Safe wrapper around a GoldSrc narrowband Speex decoder (8 kHz, 160 samples/frame).
pub struct SpeexDecoder {
    lib: &'static SpeexLib,
    state: *mut c_void,
    bits: SpeexBits,
}

unsafe impl Send for SpeexDecoder {}

impl SpeexDecoder {
    pub fn new() -> Option<Self> {
        let lib = speex_lib()?;
        let mode = unsafe { (lib.get_mode)(SPEEX_MODEID_NB) };
        if mode.is_null() {
            return None;
        }
        let state = unsafe { (lib.decoder_init)(mode) };
        if state.is_null() {
            return None;
        }
        let mut bits = SpeexBits::default();
        unsafe {
            (lib.bits_init)(&mut bits);
            let mut enh: c_int = 1;
            let mut rate: c_int = SPEEX_VOICE_RATE as c_int;
            let _ = (lib.decoder_ctl)(state, SPEEX_SET_ENH, (&mut enh as *mut c_int).cast());
            let _ = (lib.decoder_ctl)(
                state,
                SPEEX_SET_SAMPLING_RATE,
                (&mut rate as *mut c_int).cast(),
            );
        }
        Some(Self { lib, state, bits })
    }

    pub fn decode_frames(&mut self, data: &[u8]) -> Vec<i16> {
        let mut out = Vec::new();
        let Some(frame_bytes) = speex_frame_bytes(data) else {
            return out;
        };
        let mut frame_buf = [0i16; SPEEX_FRAME_SAMPLES];
        for chunk in data.chunks_exact(frame_bytes) {
            unsafe {
                (self.lib.bits_read_from)(&mut self.bits, chunk.as_ptr(), frame_bytes as c_int);
                if (self.lib.decode_int)(self.state, &mut self.bits, frame_buf.as_mut_ptr()) == 0 {
                    out.extend_from_slice(&frame_buf);
                }
            }
        }
        out
    }
}

impl Drop for SpeexDecoder {
    fn drop(&mut self) {
        unsafe {
            (self.lib.decoder_destroy)(self.state);
            (self.lib.bits_destroy)(&mut self.bits);
        }
    }
}

/// Safe wrapper around a GoldSrc narrowband Speex encoder (8 kHz, 160 samples/frame).
pub struct SpeexEncoder {
    lib: &'static SpeexLib,
    state: *mut c_void,
    bits: SpeexBits,
    quality: u8,
    frame_bytes: usize,
}

unsafe impl Send for SpeexEncoder {}

impl SpeexEncoder {
    pub fn new(goldsrc_quality: u8) -> Option<Self> {
        let lib = speex_lib()?;
        let (mut spx_quality, frame_bytes) = speex_quality_params(goldsrc_quality);
        let mode = unsafe { (lib.get_mode)(SPEEX_MODEID_NB) };
        if mode.is_null() {
            return None;
        }
        let state = unsafe { (lib.encoder_init)(mode) };
        if state.is_null() {
            return None;
        }
        let mut bits = SpeexBits::default();
        unsafe {
            (lib.bits_init)(&mut bits);
            let mut rate: c_int = SPEEX_VOICE_RATE as c_int;
            let _ = (lib.encoder_ctl)(
                state,
                SPEEX_SET_QUALITY,
                (&mut spx_quality as *mut c_int).cast(),
            );
            let _ = (lib.encoder_ctl)(
                state,
                SPEEX_SET_SAMPLING_RATE,
                (&mut rate as *mut c_int).cast(),
            );
        }
        Some(Self {
            lib,
            state,
            bits,
            quality: goldsrc_quality,
            frame_bytes,
        })
    }

    pub fn encode_frame(&mut self, pcm_160: &[i16], out: &mut Vec<u8>) -> bool {
        if pcm_160.len() != SPEEX_FRAME_SAMPLES {
            return false;
        }
        let mut input = [0i16; SPEEX_FRAME_SAMPLES];
        input.copy_from_slice(pcm_160);
        let mut encoded = [0u8; 64];
        let written = unsafe {
            (self.lib.bits_reset)(&mut self.bits);
            let _ = (self.lib.encode_int)(self.state, input.as_mut_ptr(), &mut self.bits);
            (self.lib.bits_write)(
                &mut self.bits,
                encoded.as_mut_ptr(),
                self.frame_bytes as c_int,
            )
        };
        if written > 0 {
            // GoldSrc expects fixed `frame_bytes` per frame; pad with zeros if short.
            let n = (written as usize).min(self.frame_bytes);
            out.extend_from_slice(&encoded[..n]);
            if n < self.frame_bytes {
                out.resize(out.len() + (self.frame_bytes - n), 0);
            }
            true
        } else {
            false
        }
    }
}

impl Drop for SpeexEncoder {
    fn drop(&mut self) {
        unsafe {
            (self.lib.encoder_destroy)(self.state);
            (self.lib.bits_destroy)(&mut self.bits);
        }
    }
}

/// IEEE 802.3 CRC32 (reflected polynomial `0xEDB88320`), used by Steam Voice packets.
pub fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// One frame inside a Steam Voice `0x06` (`OpusPlc`) chunk.
#[derive(Debug, PartialEq, Eq)]
pub enum OpusPlcFrame<'a> {
    /// End-of-transmission / reset sentinel (`frame_size == 0xFFFF`).
    Reset,
    /// Compressed Opus frame with its 16-bit sequence number.
    Data { seq: u16, payload: &'a [u8] },
}

/// One TLV item inside a Steam Voice packet.
#[derive(Debug, PartialEq, Eq)]
pub enum SteamVoiceChunk<'a> {
    SampleRate(u16),
    Silence(u16),
    OpusPlc(Vec<OpusPlcFrame<'a>>),
}

/// Parsed Steam Voice packet (CRC-verified).
#[derive(Debug, PartialEq, Eq)]
pub struct SteamVoicePacket<'a> {
    pub steam_id: u64,
    pub chunks: Vec<SteamVoiceChunk<'a>>,
}

fn is_valid_opus_rate(rate: u16) -> bool {
    matches!(rate, 8_000 | 12_000 | 16_000 | 24_000 | 48_000)
}

/// Parses and CRC-validates a Steam Voice packet (`[steam_id64][TLV...][crc32]`).
pub fn parse_steam_voice(data: &[u8]) -> Option<SteamVoicePacket<'_>> {
    if data.len() < 12 {
        return None;
    }
    let (body, crc_bytes) = data.split_at(data.len() - 4);
    let expected_crc = u32::from_le_bytes(crc_bytes.try_into().ok()?);
    if crc32_ieee(body) != expected_crc {
        return None;
    }
    let steam_id = u64::from_le_bytes(body[..8].try_into().ok()?);
    let mut rest = &body[8..];
    let mut chunks = Vec::new();
    while !rest.is_empty() {
        let kind = *rest.first()?;
        rest = &rest[1..];
        if rest.len() < 2 {
            return None;
        }
        let val = u16::from_le_bytes([rest[0], rest[1]]);
        rest = &rest[2..];
        match kind {
            tag::SILENCE => chunks.push(SteamVoiceChunk::Silence(val)),
            tag::SAMPLE_RATE => {
                if !is_valid_opus_rate(val) {
                    return None;
                }
                chunks.push(SteamVoiceChunk::SampleRate(val));
            }
            tag::OPUS_PLC => {
                let chunk_len = usize::from(val);
                if rest.len() < chunk_len {
                    return None;
                }
                let (mut chunk, tail) = rest.split_at(chunk_len);
                rest = tail;
                let mut frames = Vec::new();
                while chunk.len() >= 2 {
                    let frame_size = u16::from_le_bytes([chunk[0], chunk[1]]);
                    chunk = &chunk[2..];
                    if frame_size == OPUS_PLC_RESET {
                        frames.push(OpusPlcFrame::Reset);
                        break;
                    }
                    if chunk.len() < 2 + usize::from(frame_size) {
                        return None;
                    }
                    let seq = u16::from_le_bytes([chunk[0], chunk[1]]);
                    let (payload, next) = chunk[2..].split_at(usize::from(frame_size));
                    chunk = next;
                    frames.push(OpusPlcFrame::Data { seq, payload });
                }
                chunks.push(SteamVoiceChunk::OpusPlc(frames));
            }
            // Other legacy Steam payload types (1..=5, e.g. SILK/Speex) carry `[u16 len][bytes]`.
            1..=5 => {
                let skip = usize::from(val);
                if rest.len() < skip {
                    return None;
                }
                rest = &rest[skip..];
            }
            _ => return None,
        }
    }
    Some(SteamVoicePacket { steam_id, chunks })
}

/// Encodes one or more Opus frames into a Steam Voice packet with SampleRate TLV and CRC32.
#[allow(dead_code)]
pub fn encode_steam_voice(
    steam_id: u64,
    sample_rate: u16,
    frames: &[(u16, &[u8])],
    end_of_stream: bool,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(&steam_id.to_le_bytes());
    out.push(tag::SAMPLE_RATE);
    out.extend_from_slice(&sample_rate.to_le_bytes());

    let mut opus_chunk = Vec::new();
    for &(seq, payload) in frames {
        if let Ok(len) = u16::try_from(payload.len()) {
            opus_chunk.extend_from_slice(&len.to_le_bytes());
            opus_chunk.extend_from_slice(&seq.to_le_bytes());
            opus_chunk.extend_from_slice(payload);
        }
    }
    if end_of_stream {
        opus_chunk.extend_from_slice(&OPUS_PLC_RESET.to_le_bytes());
    }
    if let Ok(chunk_len) = u16::try_from(opus_chunk.len())
        && chunk_len > 0
    {
        out.push(tag::OPUS_PLC);
        out.extend_from_slice(&chunk_len.to_le_bytes());
        out.extend_from_slice(&opus_chunk);
    }

    let crc = crc32_ieee(&out);
    out.extend_from_slice(&crc.to_le_bytes());
    out
}

/// Per-player Opus PLC decoder state.
struct PlayerDecoder {
    sample_rate: u32,
    decoder: Option<OpusDecoder>,
    next_seq: Option<u16>,
    last_frame_samples: usize,
}

impl Default for PlayerDecoder {
    fn default() -> Self {
        Self {
            sample_rate: STEAM_VOICE_RATE,
            decoder: OpusDecoder::new(STEAM_VOICE_RATE),
            next_seq: None,
            last_frame_samples: STEAM_VOICE_FRAME_SAMPLES,
        }
    }
}

impl PlayerDecoder {
    fn set_sample_rate(&mut self, rate: u32) {
        if self.sample_rate != rate || self.decoder.is_none() {
            self.sample_rate = rate;
            self.decoder = OpusDecoder::new(rate);
            self.next_seq = None;
            // Default 20 ms frame size for the new rate.
            self.last_frame_samples = (rate as usize / 50).max(160);
        }
    }

    fn decode_steam(&mut self, packet: &SteamVoicePacket<'_>) -> Option<(Vec<i16>, u32)> {
        let mut pcm = Vec::new();
        for chunk in &packet.chunks {
            match chunk {
                SteamVoiceChunk::SampleRate(rate) => {
                    self.set_sample_rate(u32::from(*rate));
                }
                SteamVoiceChunk::Silence(samples) => {
                    let count = usize::from(*samples).min(MAX_SILENCE_SAMPLES);
                    pcm.resize(pcm.len() + count, 0);
                }
                SteamVoiceChunk::OpusPlc(frames) => {
                    let Some(decoder) = self.decoder.as_mut() else {
                        continue;
                    };
                    for frame in frames {
                        match frame {
                            OpusPlcFrame::Reset => {
                                decoder.reset();
                                self.next_seq = None;
                            }
                            OpusPlcFrame::Data { seq, payload } => {
                                if let Some(expected) = self.next_seq
                                    && *seq != expected
                                {
                                    let lost = seq.wrapping_sub(expected);
                                    if (1..=MAX_PLC_FRAMES).contains(&lost) {
                                        for _ in 0..lost {
                                            decoder.decode(None, &mut pcm, self.last_frame_samples);
                                        }
                                    }
                                }
                                let decoded = decoder.decode(
                                    Some(payload),
                                    &mut pcm,
                                    self.last_frame_samples,
                                );
                                if decoded > 0 {
                                    self.last_frame_samples = decoded;
                                }
                                self.next_seq = Some(seq.wrapping_add(1));
                            }
                        }
                    }
                }
            }
        }
        (!pcm.is_empty()).then_some((pcm, self.sample_rate))
    }
}

/// Live microphone test state shared between Options → Audio UI and `Sound`.
static MIC_TEST_STOP: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);
static MIC_TEST_LEVEL: AtomicU32 = AtomicU32::new(0);
static MIC_TEST_GAIN: AtomicU32 = AtomicU32::new(0x3F40_0000); // 0.75f32
static VOICE_INPUT_DEVICE: Mutex<String> = Mutex::new(String::new());

/// Sets the preferred microphone source name (empty string = system default).
pub fn set_input_device(device: &str) {
    if let Ok(mut slot) = VOICE_INPUT_DEVICE.lock()
        && slot.as_str() != device
    {
        slot.clear();
        slot.push_str(device);
    }
}

/// Returns the currently selected microphone source name (empty = system default).
pub fn input_device() -> String {
    VOICE_INPUT_DEVICE
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default()
}

/// Parses `pactl list sources` (preferred, with human-readable `Description:`)
/// or `pactl list short sources` output into `(label, device_name)` pairs,
/// filtering out `.monitor` loopback sources.
#[cfg(not(windows))]
pub fn parse_pactl_sources(output: &str) -> Vec<(String, String)> {
    parse_pactl_devices(output, "Source #", &["alsa_input.", "bluez_input."])
        .into_iter()
        .filter(|(_, name)| !name.ends_with(".monitor"))
        .collect()
}

#[cfg(not(windows))]
fn parse_pactl_devices(output: &str, heading: &str, prefixes: &[&str]) -> Vec<(String, String)> {
    let friendly_label = |name: &str| {
        prefixes
            .iter()
            .find_map(|prefix| name.strip_prefix(prefix))
            .unwrap_or(name)
            .to_owned()
    };
    if output.contains("Name:") {
        let mut devices = Vec::new();
        let mut cur_name: Option<String> = None;
        let mut cur_desc: Option<String> = None;
        let flush =
            |name: Option<String>, desc: Option<String>, out: &mut Vec<(String, String)>| {
                let Some(name) = name else {
                    return;
                };
                if name.is_empty() {
                    return;
                }
                let raw_label = desc
                    .filter(|d| !d.is_empty())
                    .unwrap_or_else(|| friendly_label(&name));
                out.push((truncate_label(&raw_label, 34), name));
            };
        for line in output.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with(heading) {
                flush(cur_name.take(), cur_desc.take(), &mut devices);
            } else if let Some(rest) = trimmed.strip_prefix("Name:") {
                cur_name = Some(rest.trim().to_owned());
            } else if let Some(rest) = trimmed.strip_prefix("Description:") {
                cur_desc = Some(rest.trim().to_owned());
            }
        }
        flush(cur_name, cur_desc, &mut devices);
        return devices;
    }

    let mut devices = Vec::new();
    for line in output.lines() {
        let mut cols = line.split('\t');
        let _id = cols.next();
        let Some(name) = cols.next().map(str::trim) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        let label = truncate_label(&friendly_label(name), 34);
        devices.push((label, name.to_owned()));
    }
    devices
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        let cut: String = head.chars().take(max_chars.saturating_sub(3)).collect();
        format!("{cut}...")
    } else {
        head
    }
}

/// Puts the system default ahead of Windows' devices.
#[cfg(windows)]
pub fn with_default(devices: Vec<(String, String)>) -> Vec<(String, String)> {
    std::iter::once(("Default".to_owned(), String::new()))
        .chain(
            devices
                .into_iter()
                .map(|(label, id)| (truncate_label(&label, 34), id)),
        )
        .collect()
}

/// Lists the microphones, starting with the system default.
#[cfg(windows)]
pub fn list_input_devices() -> Vec<(String, String)> {
    with_default(crate::wasapi_audio::inputs())
}

/// Lists microphone sources, starting with the system default.
#[cfg(not(windows))]
pub fn list_input_devices() -> Vec<(String, String)> {
    list_pactl_devices("sources", parse_pactl_sources)
}

/// Lists playback sinks, starting with the system default.
#[cfg(not(windows))]
pub fn list_pulse_outputs() -> Vec<(String, String)> {
    list_pactl_devices("sinks", |output| {
        parse_pactl_devices(output, "Sink #", &["alsa_output.", "bluez_output."])
    })
}

#[cfg(not(windows))]
fn list_pactl_devices(
    kind: &str,
    parse: impl Fn(&str) -> Vec<(String, String)>,
) -> Vec<(String, String)> {
    let mut list = vec![("Default".to_owned(), String::new())];
    for args in [vec!["list", kind], vec!["list", "short", kind]] {
        if let Ok(out) = Command::new("pactl")
            .args(args)
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            && out.status.success()
        {
            list.extend(parse(&String::from_utf8_lossy(&out.stdout)));
            break;
        }
    }
    list
}

/// Starts a new mic-test session, stopping any previous one, and returns its
/// running flag (becomes `false` when `stop_mic_test()` is called).
pub fn begin_mic_test_flag() -> Arc<AtomicBool> {
    stop_mic_test();
    let running = Arc::new(AtomicBool::new(true));
    if let Ok(mut slot) = MIC_TEST_STOP.lock() {
        *slot = Some(Arc::clone(&running));
    }
    running
}

/// Stops any active microphone test and resets the volume meter.
pub fn stop_mic_test() {
    if let Ok(mut slot) = MIC_TEST_STOP.lock()
        && let Some(flag) = slot.take()
    {
        flag.store(false, Ordering::Relaxed);
    }
    MIC_TEST_LEVEL.store(0.0f32.to_bits(), Ordering::Relaxed);
}

/// Current normalized microphone level (`0.0..=1.0`) for the Options → Audio meter.
pub fn mic_test_level() -> f32 {
    f32::from_bits(MIC_TEST_LEVEL.load(Ordering::Relaxed)).clamp(0.0, 1.0)
}

/// Updates the normalized microphone meter level (`0.0..=1.0`).
pub fn set_mic_test_level(level: f32) {
    MIC_TEST_LEVEL.store(level.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
}

/// Sets the live transmit gain (`voice_volume * boost`) used during mic testing.
pub fn set_mic_test_gain(gain: f32) {
    MIC_TEST_GAIN.store(gain.max(0.0).to_bits(), Ordering::Relaxed);
}

/// Reads the live transmit gain (`voice_volume * boost`) for mic testing.
pub fn mic_test_gain() -> f32 {
    f32::from_bits(MIC_TEST_GAIN.load(Ordering::Relaxed)).max(0.0)
}

/// Captures mono 16-bit PCM at `STEAM_VOICE_RATE` (24 kHz) via `pw-record`,
/// `parec`, or `arecord`, mirroring `sound.rs`'s output pipe architecture, and
/// on Windows via WASAPI.
pub struct MicCapture {
    #[cfg(not(windows))]
    child: Child,
    #[cfg(windows)]
    stop: Arc<AtomicBool>,
    samples: Arc<Mutex<VecDeque<i16>>>,
}

impl MicCapture {
    #[cfg(windows)]
    pub fn start() -> Option<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let samples = Arc::new(Mutex::new(VecDeque::new()));
        let (stopped, sink) = (Arc::clone(&stop), Arc::clone(&samples));
        let device = input_device();
        std::thread::spawn(move || {
            crate::wasapi_audio::capture(
                &device,
                STEAM_VOICE_RATE,
                &sink,
                MAX_MIC_BUFFER_SAMPLES,
                &stopped,
            );
        });
        Some(Self { stop, samples })
    }

    #[cfg(not(windows))]
    pub fn start() -> Option<Self> {
        let mut child = spawn_mic_input()?;
        let mut stdout = child.stdout.take()?;
        let samples = Arc::new(Mutex::new(VecDeque::with_capacity(
            STEAM_VOICE_FRAME_SAMPLES * 8,
        )));
        let sink = Arc::clone(&samples);
        std::thread::spawn(move || {
            let mut buf = [0u8; STEAM_VOICE_FRAME_SAMPLES * 2];
            let mut leftover: Option<u8> = None;
            let mut start = true;
            loop {
                let Ok(n) = stdout.read(&mut buf) else {
                    break;
                };
                if n == 0 {
                    break;
                }
                // `pw-record` puts an AU header ahead of the samples.
                let skip = if std::mem::take(&mut start) {
                    au_header(&buf[..n])
                } else {
                    0
                };
                let (data, n) = (&buf[skip..n], n - skip);
                if n == 0 {
                    continue;
                }
                let Ok(mut queue) = sink.lock() else {
                    break;
                };
                let mut i = 0;
                if let Some(prev) = leftover.take() {
                    queue.push_back(i16::from_le_bytes([prev, data[0]]));
                    i = 1;
                }
                while i + 1 < n {
                    queue.push_back(i16::from_le_bytes([data[i], data[i + 1]]));
                    i += 2;
                }
                if i < n {
                    leftover = Some(data[i]);
                }
                if queue.len() > MAX_MIC_BUFFER_SAMPLES {
                    let excess = queue.len() - MAX_MIC_BUFFER_SAMPLES;
                    queue.drain(..excess);
                }
            }
        });
        Some(Self { child, samples })
    }

    pub fn drain_samples(&self, out: &mut Vec<i16>) {
        if let Ok(mut queue) = self.samples.lock() {
            out.extend(queue.drain(..));
        }
    }
}

impl Drop for MicCapture {
    fn drop(&mut self) {
        #[cfg(not(windows))]
        {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        #[cfg(windows)]
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The length of the AU header a capture starts with, 0 without one.
#[cfg(not(windows))]
fn au_header(data: &[u8]) -> usize {
    match data.get(..8) {
        Some([b'd', b'n', b's', b'.', a, b, c, d]) => {
            (u32::from_le_bytes([*a, *b, *c, *d]) as usize).min(data.len())
        }
        _ => 0,
    }
}

#[cfg(not(windows))]
fn spawn_mic_input() -> Option<Child> {
    let rate = STEAM_VOICE_RATE.to_string();
    let device = input_device();
    let mut pw_args = Vec::new();
    if !device.is_empty() {
        pw_args.push("--target".to_owned());
        pw_args.push(device.clone());
    }
    pw_args.extend(
        ["--rate", &rate, "--channels", "1", "--format", "s16", "-"]
            .into_iter()
            .map(str::to_owned),
    );

    let mut pa_args = Vec::new();
    if !device.is_empty() {
        pa_args.push(format!("--device={device}"));
    }
    pa_args.extend(
        [
            "--raw",
            "--channels=1",
            "--format=s16le",
            "--rate",
            &rate,
            "--latency-msec=20",
        ]
        .into_iter()
        .map(str::to_owned),
    );

    let mut alsa_args = Vec::new();
    if !device.is_empty() {
        alsa_args.push("-D".to_owned());
        alsa_args.push(device);
    }
    alsa_args.extend(
        [
            "-q", "-t", "raw", "-f", "S16_LE", "-r", &rate, "-c", "1", "-",
        ]
        .into_iter()
        .map(str::to_owned),
    );

    let candidates: &[(&str, Vec<String>)] = &[
        ("pw-record", pw_args),
        ("parec", pa_args),
        ("arecord", alsa_args),
    ];
    for (program, args) in candidates {
        if let Ok(child) = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            return Some(child);
        }
    }
    None
}

/// Runtime voice state shared with HUD mute and the live sender.
#[derive(Default)]
pub struct VoiceChat {
    pub codec: String,
    pub quality: u8,
    /// Players muted locally (0-based slots).
    muted: BTreeSet<u8>,
    /// Players currently marked as talking.
    talking: Arc<Mutex<BTreeSet<u8>>>,
    /// Per-player Opus PLC decoders keyed by 0-based player slot.
    decoders: HashMap<u8, PlayerDecoder>,
    /// Per-player legacy Speex decoders keyed by 0-based player slot.
    speex_decoders: HashMap<u8, SpeexDecoder>,
    transmit: bool,
    mic: Option<MicCapture>,
    encoder: Option<OpusEncoder>,
    speex_encoder: Option<SpeexEncoder>,
    tx_pcm: Vec<i16>,
    tx_seq: u16,
    tx_send_reset: bool,
}

impl VoiceChat {
    pub fn init(&mut self, codec: String, quality: u8) {
        self.codec = codec;
        self.quality = quality;
    }

    pub fn set_muted(&mut self, player: u8, muted: bool) {
        if muted {
            self.muted.insert(player);
        } else {
            self.muted.remove(&player);
        }
    }

    pub fn is_muted(&self, player: u8) -> bool {
        self.muted.contains(&player)
    }

    /// Bitmask of locally muted 0-based player slots for GoldSrc `vban <hex>`.
    pub fn vban_mask(&self) -> u32 {
        let mut mask = 0u32;
        for &slot in &self.muted {
            if slot < 32 {
                mask |= 1u32 << slot;
            }
        }
        mask
    }

    pub fn set_transmit(&mut self, on: bool) {
        if on == self.transmit {
            return;
        }
        self.transmit = on;
        if on {
            self.tx_pcm.clear();
            self.tx_seq = 0;
            self.tx_send_reset = false;
            if self.encoder.is_none() {
                self.encoder = OpusEncoder::new(STEAM_VOICE_RATE, TRANSMIT_BITRATE);
            }
            if self.mic.is_none() {
                self.mic = MicCapture::start();
            }
        } else {
            // Stop microphone capture immediately and queue one final reset packet.
            self.mic = None;
            self.tx_pcm.clear();
            self.tx_send_reset = true;
        }
    }

    #[allow(dead_code)]
    pub fn transmitting(&self) -> bool {
        self.transmit
    }

    /// Returns true if `svc_voiceinit` explicitly selected legacy `voice_speex`.
    fn is_speex_codec(&self) -> bool {
        self.codec.to_ascii_lowercase().contains("speex")
    }

    fn effective_speex_quality(&self) -> u8 {
        if (1..=5).contains(&self.quality) {
            self.quality
        } else {
            3
        }
    }

    /// Scales captured PCM samples by `gain` (`voice_volume` * boost), clamped to `i16`.
    pub fn apply_transmit_gain(samples: &mut [i16], gain: f32) {
        if (gain - 1.0).abs() < f32::EPSILON {
            return;
        }
        let g = gain.max(0.0);
        for s in samples {
            let scaled = (f32::from(*s) * g).round();
            *s = scaled.clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16;
        }
    }

    /// Encodes captured microphone audio into a Steam Voice Opus PLC packet
    /// (or legacy Speex frames on non-Steam servers requesting `voice_speex`)
    /// ready for `clc_voicedata`, or emits the end-of-transmission reset packet.
    pub fn take_transmit_packet(&mut self, steam_id: Option<u64>, tx_gain: f32) -> Option<Vec<u8>> {
        let use_speex = steam_id.is_none() && self.is_speex_codec();
        if !self.transmit {
            if self.tx_send_reset {
                self.tx_send_reset = false;
                self.tx_seq = 0;
                if use_speex {
                    return None;
                }
                return Some(encode_steam_voice(
                    steam_id.unwrap_or(FALLBACK_STEAM_ID),
                    STEAM_VOICE_RATE as u16,
                    &[],
                    true,
                ));
            }
            return None;
        }
        if let Some(mic) = &self.mic {
            let before = self.tx_pcm.len();
            mic.drain_samples(&mut self.tx_pcm);
            Self::apply_transmit_gain(&mut self.tx_pcm[before..], tx_gain);
        } else {
            Self::apply_transmit_gain(&mut self.tx_pcm, tx_gain);
        }
        if use_speex {
            self.encode_tx_speex()
        } else {
            self.encode_tx_frames(steam_id.unwrap_or(FALLBACK_STEAM_ID))
        }
    }

    fn encode_tx_speex(&mut self) -> Option<Vec<u8>> {
        let quality = self.effective_speex_quality();
        if self
            .speex_encoder
            .as_ref()
            .is_none_or(|enc| enc.quality != quality)
        {
            self.speex_encoder = SpeexEncoder::new(quality);
        }
        let encoder = self.speex_encoder.as_mut()?;
        // 24 kHz -> 8 kHz exact 3:1 decimation: 480 samples -> 160 samples (20 ms).
        let available = self.tx_pcm.len() / STEAM_VOICE_FRAME_SAMPLES;
        let count = available.min(MAX_FRAMES_PER_PACKET);
        if count == 0 {
            return None;
        }
        let mut out = Vec::with_capacity(count * encoder.frame_bytes);
        let mut frame_8k = [0i16; SPEEX_FRAME_SAMPLES];
        for i in 0..count {
            let base = i * STEAM_VOICE_FRAME_SAMPLES;
            for (j, dst) in frame_8k.iter_mut().enumerate() {
                let s = base + j * 3;
                let sum = i32::from(self.tx_pcm[s])
                    + i32::from(self.tx_pcm[s + 1])
                    + i32::from(self.tx_pcm[s + 2]);
                *dst = (sum / 3) as i16;
            }
            let _ = encoder.encode_frame(&frame_8k, &mut out);
        }
        self.tx_pcm.drain(..count * STEAM_VOICE_FRAME_SAMPLES);
        (!out.is_empty()).then_some(out)
    }

    fn encode_tx_frames(&mut self, steam_id: u64) -> Option<Vec<u8>> {
        let encoder = self.encoder.as_mut()?;
        let available = self.tx_pcm.len() / STEAM_VOICE_FRAME_SAMPLES;
        let count = available.min(MAX_FRAMES_PER_PACKET);
        if count == 0 {
            return None;
        }
        let mut encoded_frames: Vec<(u16, Vec<u8>)> = Vec::with_capacity(count);
        let mut scratch = [0u8; 512];
        for i in 0..count {
            let start = i * STEAM_VOICE_FRAME_SAMPLES;
            let frame = &self.tx_pcm[start..start + STEAM_VOICE_FRAME_SAMPLES];
            if let Some(len) = encoder.encode(frame, &mut scratch) {
                let seq = self.tx_seq;
                self.tx_seq = self.tx_seq.wrapping_add(1);
                encoded_frames.push((seq, scratch[..len].to_vec()));
            }
        }
        self.tx_pcm.drain(..count * STEAM_VOICE_FRAME_SAMPLES);
        if encoded_frames.is_empty() {
            return None;
        }
        let refs: Vec<(u16, &[u8])> = encoded_frames
            .iter()
            .map(|(seq, bytes)| (*seq, bytes.as_slice()))
            .collect();
        Some(encode_steam_voice(
            steam_id,
            STEAM_VOICE_RATE as u16,
            &refs,
            false,
        ))
    }

    pub fn mark_talking(&self, player: u8) {
        if let Ok(mut set) = self.talking.lock() {
            set.insert(player);
        }
    }

    #[allow(dead_code)]
    pub fn clear_talking(&self, player: u8) {
        if let Ok(mut set) = self.talking.lock() {
            set.remove(&player);
        }
    }

    #[allow(dead_code)]
    pub fn talking_players(&self) -> Vec<u8> {
        self.talking
            .lock()
            .map(|set| set.iter().copied().collect())
            .unwrap_or_default()
    }

    pub fn toggle_muted(&mut self, player: u8) -> bool {
        let muted = !self.is_muted(player);
        self.set_muted(player, muted);
        muted
    }

    /// Decodes an incoming `svc_voicedata` payload for 0-based `player`.
    /// Supports Steam Voice (Opus PLC), legacy `voice_speex`, and raw PCM16LE.
    pub fn decode(&mut self, player: u8, data: &[u8]) -> Option<(Vec<i16>, u32)> {
        if data.is_empty() {
            return None;
        }
        if let Some(packet) = parse_steam_voice(data) {
            let opus = self
                .decoders
                .entry(player)
                .or_default()
                .decode_steam(&packet);
            // SILK, as ReVoice sends Speex players to Steam clients, is left
            // to Steam.
            return opus.or_else(|| {
                let pcm = crate::steam::decompress_voice(data, STEAM_VOICE_RATE)?;
                Some((pcm, STEAM_VOICE_RATE))
            });
        }
        // Without ReVoice the server passes on what each player's client made,
        // whatever codec and quality it announced itself. So the packet tells:
        // Speex is decoded, and anything else stays silent rather than being
        // played as noise.
        speex_frame_bytes(data)?;
        let decoder = match self.speex_decoders.entry(player) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(SpeexDecoder::new()?),
        };
        let pcm = decoder.decode_frames(data);
        (!pcm.is_empty()).then_some((pcm, SPEEX_VOICE_RATE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mute_toggles_per_player_and_builds_vban_mask() {
        let mut voice = VoiceChat::default();
        assert!(!voice.is_muted(3));
        assert_eq!(voice.vban_mask(), 0);
        assert!(voice.toggle_muted(3));
        assert!(voice.is_muted(3));
        assert_eq!(voice.vban_mask(), 1 << 3);
        assert!(voice.toggle_muted(0));
        assert_eq!(voice.vban_mask(), (1 << 3) | 1);
        assert!(!voice.toggle_muted(3));
        assert_eq!(voice.vban_mask(), 1);
    }

    #[test]
    fn transmit_flag_tracks_push_to_talk() {
        let mut voice = VoiceChat::default();
        voice.set_transmit(true);
        assert!(voice.transmitting());
        voice.set_transmit(false);
        assert!(!voice.transmitting());
    }

    #[cfg(not(windows))]
    #[test]
    fn the_capture_header_is_not_sound() {
        let mut data = b"dns.".to_vec();
        data.extend(24u32.to_le_bytes());
        data.resize(40, 0);
        assert_eq!(au_header(&data), 24);
        assert_eq!(au_header(&data[24..]), 0);
    }

    #[test]
    fn crc32_matches_ieee_check_value() {
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn steam_voice_packet_round_trip_and_crc_rejection() {
        let steam_id = 0x0110_0001_11C6_4B96;
        let payload_a = [0x68u8, 0x3E, 0xBE, 0x82];
        let payload_b = [0x68u8, 0x3D, 0xC5, 0xF6, 0x28];
        let packet =
            encode_steam_voice(steam_id, 24_000, &[(7, &payload_a), (8, &payload_b)], true);
        let parsed = parse_steam_voice(&packet).expect("valid Steam Voice packet");
        assert_eq!(parsed.steam_id, steam_id);
        assert_eq!(
            parsed.chunks,
            vec![
                SteamVoiceChunk::SampleRate(24_000),
                SteamVoiceChunk::OpusPlc(vec![
                    OpusPlcFrame::Data {
                        seq: 7,
                        payload: &payload_a
                    },
                    OpusPlcFrame::Data {
                        seq: 8,
                        payload: &payload_b
                    },
                    OpusPlcFrame::Reset,
                ]),
            ]
        );

        let mut corrupted = packet.clone();
        corrupted[10] ^= 0xFF;
        assert!(parse_steam_voice(&corrupted).is_none());
    }

    #[test]
    fn built_in_opus_talks_to_itself_and_to_the_system_library() {
        let tone = |frame: usize| -> Vec<i16> {
            (0..STEAM_VOICE_FRAME_SAMPLES)
                .map(|i| {
                    let t = (frame * STEAM_VOICE_FRAME_SAMPLES + i) as f32 / 24_000.0;
                    ((t * 440.0 * std::f32::consts::TAU).sin() * 12_000.0) as i16
                })
                .collect()
        };
        let built_in: &'static OpusLib = &built_in_opus::LIB;
        // Where the system has no library this repeats the first pair.
        let system = opus_lib();
        for (from, to) in [(built_in, built_in), (built_in, system), (system, built_in)] {
            let mut encoder = OpusEncoder::with(from, STEAM_VOICE_RATE, TRANSMIT_BITRATE).unwrap();
            let mut decoder = OpusDecoder::with(to, STEAM_VOICE_RATE).unwrap();
            let mut pcm = Vec::new();
            let mut sizes = 0;
            for frame in 0..50 {
                let mut packet = [0u8; 512];
                let size = encoder.encode(&tone(frame), &mut packet).unwrap();
                sizes += size;
                decoder.decode(Some(&packet[..size]), &mut pcm, 0);
            }
            assert_eq!(pcm.len(), 50 * STEAM_VOICE_FRAME_SAMPLES);
            // 24 kbit/s is 3000 bytes a second.
            assert!((1500..4500).contains(&sizes), "{sizes} bytes");
            // The tone comes back as loud as it went in, at its pitch.
            let end = &pcm[pcm.len() / 2..];
            let power = end.iter().map(|&s| f32::from(s).powi(2)).sum::<f32>() / end.len() as f32;
            assert!((6_000.0..11_000.0).contains(&power.sqrt()), "{power}");
            let crossings = end.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
            assert!((215..=225).contains(&crossings), "{crossings}");
            decoder.reset();
            pcm.clear();
            assert_eq!(decoder.decode(None, &mut pcm, 480), 480);
            assert!(pcm.iter().all(|&s| s == 0));
        }
    }

    #[test]
    fn opus_encode_and_steam_voice_decode_round_trip_with_plc() {
        let mut encoder = OpusEncoder::new(STEAM_VOICE_RATE, 24_000).expect("opus encoder");
        let sine: Vec<i16> = (0..STEAM_VOICE_FRAME_SAMPLES)
            .map(|i| {
                let t = i as f32 / STEAM_VOICE_RATE as f32;
                ((t * 440.0 * std::f32::consts::TAU).sin() * 12_000.0) as i16
            })
            .collect();
        let mut encoded_a = [0u8; 512];
        let len_a = encoder
            .encode(&sine, &mut encoded_a)
            .expect("encode frame 0");
        let mut encoded_c = [0u8; 512];
        let len_c = encoder
            .encode(&sine, &mut encoded_c)
            .expect("encode frame 2");

        // Send seq 0, then seq 2 (skipping seq 1 to exercise PLC).
        let pkt0 = encode_steam_voice(
            76561198000000001,
            24_000,
            &[(0, &encoded_a[..len_a])],
            false,
        );
        let pkt2 = encode_steam_voice(76561198000000001, 24_000, &[(2, &encoded_c[..len_c])], true);

        let mut voice = VoiceChat::default();
        let (pcm0, rate0) = voice.decode(1, &pkt0).expect("decode pkt0");
        assert_eq!(rate0, 24_000);
        assert_eq!(pcm0.len(), STEAM_VOICE_FRAME_SAMPLES);
        assert!(pcm0.iter().any(|&s| s.abs() > 100));

        let (pcm2, rate2) = voice.decode(1, &pkt2).expect("decode pkt2 with PLC");
        assert_eq!(rate2, 24_000);
        // 1 PLC frame + 1 real frame = 2 * 480 samples.
        assert_eq!(pcm2.len(), STEAM_VOICE_FRAME_SAMPLES * 2);
    }

    #[test]
    fn voice_chat_transmit_encodes_frames_and_emits_reset_on_release() {
        let mut voice = VoiceChat {
            transmit: true,
            encoder: OpusEncoder::new(STEAM_VOICE_RATE, TRANSMIT_BITRATE),
            ..Default::default()
        };
        // Feed 2 frames of 440 Hz tone into tx_pcm without spawning a mic subprocess.
        for i in 0..(STEAM_VOICE_FRAME_SAMPLES * 2) {
            let t = i as f32 / STEAM_VOICE_RATE as f32;
            voice
                .tx_pcm
                .push(((t * 440.0 * std::f32::consts::TAU).sin() * 10_000.0) as i16);
        }
        let pkt = voice
            .take_transmit_packet(Some(FALLBACK_STEAM_ID), 1.0)
            .expect("encoded Steam Voice packet");
        let parsed = parse_steam_voice(&pkt).expect("valid Steam Voice packet");
        assert_eq!(parsed.steam_id, FALLBACK_STEAM_ID);
        assert_eq!(voice.tx_seq, 2);

        // Releasing push-to-talk emits one reset packet, then None.
        voice.set_transmit(false);
        let reset = voice
            .take_transmit_packet(Some(FALLBACK_STEAM_ID), 1.0)
            .expect("reset packet");
        let parsed_reset = parse_steam_voice(&reset).expect("valid reset packet");
        assert!(matches!(
            parsed_reset.chunks.as_slice(),
            [
                SteamVoiceChunk::SampleRate(24_000),
                SteamVoiceChunk::OpusPlc(frames)
            ] if frames.as_slice() == [OpusPlcFrame::Reset]
        ));
        assert!(
            voice
                .take_transmit_packet(Some(FALLBACK_STEAM_ID), 1.0)
                .is_none()
        );
    }

    #[test]
    fn transmit_gain_scales_and_clamps_pcm() {
        let mut pcm = [1000i16, -1000, 20000, -20000];
        VoiceChat::apply_transmit_gain(&mut pcm, 0.5);
        assert_eq!(pcm, [500, -500, 10000, -10000]);
        VoiceChat::apply_transmit_gain(&mut pcm, 4.0);
        assert_eq!(pcm, [2000, -2000, i16::MAX, i16::MIN]);
    }

    #[test]
    fn speex_quality_mapping_matches_goldsrc() {
        assert_eq!(speex_quality_params(1), (0, 6));
        assert_eq!(speex_quality_params(2), (2, 15));
        assert_eq!(speex_quality_params(3), (4, 20));
        assert_eq!(speex_quality_params(4), (6, 28));
        assert_eq!(speex_quality_params(5), (8, 38));
    }

    #[test]
    fn speex_encode_and_decode_round_trip() {
        if !speex_available() {
            return;
        }
        let mut tx = VoiceChat {
            codec: "voice_speex".into(),
            quality: 3,
            transmit: true,
            ..Default::default()
        };
        for i in 0..(STEAM_VOICE_FRAME_SAMPLES * 2) {
            let t = i as f32 / STEAM_VOICE_RATE as f32;
            tx.tx_pcm
                .push(((t * 440.0 * std::f32::consts::TAU).sin() * 12_000.0) as i16);
        }
        // `steam_id = None` + `voice_speex` selects legacy Speex transmit.
        let payload = tx.take_transmit_packet(None, 1.0).expect("speex payload");
        assert_eq!(payload.len(), 20 * 2);

        let mut rx = VoiceChat::default();
        rx.init("voice_speex".into(), 3);
        let (pcm, rate) = rx.decode(0, &payload).expect("decoded speex");
        assert_eq!(rate, SPEEX_VOICE_RATE);
        assert_eq!(pcm.len(), SPEEX_FRAME_SAMPLES * 2);
        assert!(pcm.iter().any(|&s| s.abs() > 100));

        // The server's word about the codec and quality does not matter.
        let mut rx = VoiceChat::default();
        rx.init("voice_miles".into(), 5);
        let (pcm, _) = rx.decode(0, &payload).expect("speex by its frames");
        assert_eq!(pcm.len(), SPEEX_FRAME_SAMPLES * 2);
        // What is neither is left unplayed.
        assert_eq!(rx.decode(0, &[0xA5; 64]), None);
        rx.init(String::new(), 0);
        assert_eq!(rx.decode(0, &[0x12, 0x34, 0x56, 0x78]), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn parse_pactl_sources_filters_monitors() {
        let sample = "\
35\tvirtual_mic_source\tPipeWire\tfloat32le 2ch 48000Hz\tSUSPENDED
36\tvirtual_mic.monitor\tPipeWire\tfloat32le 2ch 48000Hz\tSUSPENDED
83\talsa_output.pci-0000.hdmi-stereo.monitor\tPipeWire\ts32le 2ch 48000Hz\tSUSPENDED
84\talsa_input.pci-0000.analog-stereo\tPipeWire\ts32le 2ch 48000Hz\tSUSPENDED
511\tbluez_input.41:AA:01:3B:F6:96\tPipeWire\tfloat32le 1ch 48000Hz\tSUSPENDED
";
        let devices = parse_pactl_sources(sample);
        assert_eq!(devices.len(), 3);
        assert_eq!(devices[0].1, "virtual_mic_source");
        assert_eq!(devices[1].1, "alsa_input.pci-0000.analog-stereo");
        assert_eq!(devices[2].1, "bluez_input.41:AA:01:3B:F6:96");
    }
}
