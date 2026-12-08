//! CS voice receive/send helpers. Full Speex decode needs a native codec;
//! this module plays PCM when the server uses a raw path and still drives
//! mute/talk UX for Speex/Miles packets.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

/// Runtime voice state shared with HUD mute and the live sender.
#[derive(Default)]
pub struct VoiceChat {
    pub codec: String,
    pub quality: u8,
    /// Players muted locally (0-based slots).
    muted: BTreeSet<u8>,
    /// Players currently marked as talking.
    talking: Arc<Mutex<BTreeSet<u8>>>,
    #[allow(dead_code)]
    transmit: bool,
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

    pub fn set_transmit(&mut self, on: bool) {
        self.transmit = on;
    }

    pub fn transmitting(&self) -> bool {
        self.transmit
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

    /// Best-effort decode: Speex/Miles stay opaque; little-endian PCM16 is mixed.
    pub fn decode_pcm(&self, data: &[u8]) -> Option<(Vec<i16>, u32)> {
        if data.len() < 4 || data.len() % 2 != 0 {
            return None;
        }
        // Heuristic: raw PCM payloads are even-sized and not Speex framed.
        let codec = self.codec.to_ascii_lowercase();
        if codec.contains("speex") || codec.contains("silk") || codec.contains("opus") {
            return None;
        }
        let samples: Vec<i16> = data
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect();
        Some((samples, 8_000))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mute_toggles_per_player() {
        let mut voice = VoiceChat::default();
        assert!(!voice.is_muted(3));
        assert!(voice.toggle_muted(3));
        assert!(voice.is_muted(3));
        assert!(!voice.toggle_muted(3));
        assert!(!voice.is_muted(3));
    }

    #[test]
    fn transmit_flag_tracks_push_to_talk() {
        let mut voice = VoiceChat::default();
        voice.set_transmit(true);
        assert!(voice.transmitting());
        voice.set_transmit(false);
        assert!(!voice.transmitting());
    }
}
