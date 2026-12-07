//! Packet transformations and checksums used by protocol 48.

const MOVE_TABLE: [u8; 16] = [
    0x7a, 0x64, 0x05, 0xf1, 0x1b, 0x9b, 0xa0, 0xb5, 0xca, 0xed, 0x61, 0x0d, 0x4a, 0xdf, 0x8e, 0xc7,
];
const CHANNEL_TABLE: [u8; 16] = [
    0x05, 0x61, 0x7a, 0xed, 0x1b, 0xca, 0x0d, 0x9b, 0x4a, 0xf1, 0x64, 0xc7, 0xb5, 0x8e, 0xdf, 0xa0,
];

const SERVER_INFO_TABLE: [u8; 16] = [
    0x20, 0x07, 0x13, 0x61, 0x03, 0x45, 0x17, 0x72, 0x0a, 0x2d, 0x48, 0x0c, 0x4a, 0x12, 0xa9, 0xb5,
];

#[derive(Clone, Copy)]
pub enum Munge {
    Move,
    Channel,
    ServerInfo,
}

impl Munge {
    pub fn encode(self, bytes: &mut [u8], sequence: u32) {
        self.transform(bytes, !sequence, sequence, false);
    }

    pub fn decode(self, bytes: &mut [u8], sequence: u32) {
        self.transform(bytes, sequence, !sequence, true);
    }

    fn transform(self, bytes: &mut [u8], before: u32, after: u32, decoding: bool) {
        let table = match self {
            Self::Move => MOVE_TABLE,
            Self::Channel => CHANNEL_TABLE,
            Self::ServerInfo => SERVER_INFO_TABLE,
        };
        // Each operation is its own inverse. The decoder swaps the outer
        // masks and applies the table before reversing the byte order.
        for (i, word) in bytes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let mask = u32::from_le_bytes(std::array::from_fn(|j| {
                0xa5 | ((j << j) | j) as u8 | table[(i + j) % table.len()]
            }));
            let value = u32::from_le_bytes(*word) ^ before;
            let value = if decoding {
                (value ^ mask).swap_bytes()
            } else {
                value.swap_bytes() ^ mask
            };
            *word = (value ^ after).to_le_bytes();
        }
    }
}

const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut index = 0;
    while index < table.len() {
        let mut word = index as u32;
        let mut bit = 0;
        while bit < 8 {
            word = (word >> 1) ^ ((word & 1) * 0xedb8_8320);
            bit += 1;
        }
        table[index] = word;
        index += 1;
    }
    table
}

const CRC_TABLE: [u32; 256] = crc_table();

/// CRC32 over the concatenation of the input slices.
pub fn crc32<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> u32 {
    let mut crc = !0u32;
    for bytes in parts {
        for &byte in bytes {
            crc = (crc >> 8) ^ CRC_TABLE[((crc as u8) ^ byte) as usize];
        }
    }
    !crc
}

/// The low CRC byte of at most 60 command bytes and four bytes drawn
/// from the little-endian CRC lookup table at a sequence-dependent offset.
pub fn move_checksum(bytes: &[u8], sequence: u32) -> u8 {
    let offset = sequence as usize % 1020;
    let salt: [u8; 4] = std::array::from_fn(|i| {
        let index = offset + i;
        CRC_TABLE[index / 4].to_le_bytes()[index % 4]
    });
    crc32([&bytes[..bytes.len().min(60)], &salt]) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn munging_round_trips_and_preserves_partial_words() {
        let original = *b"GoldSrc wire!";
        for method in [Munge::Move, Munge::Channel, Munge::ServerInfo] {
            for sequence in [0, 255, 1024] {
                let mut bytes = original;
                method.encode(&mut bytes, sequence);
                assert_ne!(bytes, original);
                assert_eq!(bytes[12], original[12]);
                method.decode(&mut bytes, sequence);
                assert_eq!(bytes, original);
            }
        }
    }

    #[test]
    fn crc_vectors() {
        assert_eq!(crc32([&b"123"[..], &b"456789"[..]]), 0xcbf4_3926);
        for (sequence, expected) in [
            (0, 0x60),
            (1, 0x11),
            (255, 0x6d),
            (1019, 0x7a),
            (1020, 0x60),
        ] {
            assert_eq!(move_checksum(b"123456789", sequence), expected);
        }
    }
}
