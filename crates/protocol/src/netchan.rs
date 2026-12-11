//! GoldSrc's sequenced UDP channel and its two reliable fragment streams.

use std::collections::VecDeque;
use std::io::Read;

use crate::{ProtocolError, bits::BitReader, wire::Munge};

const RELIABLE: u32 = 1 << 31;
const FRAGMENTS: u32 = 1 << 30;
const SEQUENCE_MASK: u32 = FRAGMENTS - 1;
const MAX_MESSAGE: usize = 131072;
const MAX_FRAGMENTS: usize = 1024;
const MAX_FILE_BYTES: usize = 128 * 1024 * 1024;
const RELIABLE_CHUNK: usize = 1024;
const SPLIT_PAYLOAD: usize = 1391;

struct OutgoingFragment {
    id: u16,
    count: u16,
    bytes: Vec<u8>,
}

#[derive(Default)]
struct SplitPacket {
    sequence: Option<u32>,
    parts: Vec<Option<Vec<u8>>>,
}

impl SplitPacket {
    fn receive(&mut self, packet: &[u8]) -> Result<Option<Vec<u8>>, ProtocolError> {
        let mut reader = BitReader::new(packet);
        let sequence = reader.bits(32)?;
        let descriptor = reader.u8()?;
        let index = usize::from(descriptor >> 4);
        let count = usize::from(descriptor & 15);
        let payload = &packet[5..];
        if !(2..=5).contains(&count)
            || index >= count
            || payload.is_empty()
            || payload.len() > SPLIT_PAYLOAD
            || index + 1 < count && payload.len() != SPLIT_PAYLOAD
        {
            return Err(ProtocolError::Bad("split packet header"));
        }
        if self.sequence != Some(sequence) {
            self.sequence = Some(sequence);
            self.parts = vec![None; count];
        }
        if self.parts.len() != count {
            return Err(ProtocolError::Bad("split packet count"));
        }
        self.parts[index] = Some(payload.to_vec());
        if !self.parts.iter().all(Option::is_some) {
            return Ok(None);
        }
        self.sequence = None;
        Ok(Some(
            std::mem::take(&mut self.parts)
                .into_iter()
                .flatten()
                .flatten()
                .collect(),
        ))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Download {
    pub name: String,
    pub bytes: Vec<u8>,
}

impl Download {
    fn parse(message: &[u8]) -> Result<Self, ProtocolError> {
        let mut fields = message.splitn(3, |&byte| byte == 0);
        let name = fields
            .next()
            .filter(|name| !name.is_empty() && name.len() <= 255)
            .and_then(|name| std::str::from_utf8(name).ok())
            .ok_or(ProtocolError::Bad("download name"))?;
        let encoding = fields
            .next()
            .ok_or(ProtocolError::Bad("download encoding"))?;
        let (size, payload) = fields
            .next()
            .and_then(|rest| rest.split_first_chunk::<4>())
            .ok_or(ProtocolError::Bad("download size"))?;
        let size = u32::from_le_bytes(*size) as usize;
        if size > MAX_FILE_BYTES {
            return Err(ProtocolError::Bad("download size"));
        }
        let bytes = match encoding {
            b"uncompressed" if payload.len() == size => payload.to_vec(),
            b"bz2" => {
                let mut bytes = Vec::new();
                bzip2::read::BzDecoder::new(payload)
                    .take(size as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| ProtocolError::Bad("compressed download"))?;
                if bytes.len() != size {
                    return Err(ProtocolError::Bad("download size mismatch"));
                }
                bytes
            }
            _ => return Err(ProtocolError::Bad("download encoding or size")),
        };
        Ok(Self {
            name: name.to_owned(),
            bytes,
        })
    }
}

#[derive(Default)]
struct Fragments {
    parts: Vec<Option<Vec<u8>>>,
    size: usize,
}

impl Fragments {
    fn push(
        &mut self,
        id: usize,
        count: usize,
        bytes: &[u8],
        limit: usize,
    ) -> Result<Option<Vec<u8>>, ProtocolError> {
        if id == 0 || id > count || bytes.is_empty() || bytes.len() > 1400 {
            return Err(ProtocolError::Bad("fragment size"));
        }
        if self.parts.is_empty() {
            self.parts.resize(count, None);
        }
        if self.parts.len() != count {
            return Err(ProtocolError::Bad("fragment count"));
        }
        let part = &mut self.parts[id - 1];
        if part.is_none() {
            self.size += bytes.len();
            if self.size > limit {
                return Err(ProtocolError::Bad("reassembled stream size"));
            }
            *part = Some(bytes.to_vec());
        }
        if self.parts.iter().any(Option::is_none) {
            return Ok(None);
        }
        let stream = std::mem::take(self);
        let mut result = Vec::with_capacity(stream.size);
        for part in stream.parts.into_iter().flatten() {
            result.extend(part);
        }
        Ok(Some(result))
    }
}

pub struct Received {
    pub sequence: i32,
    pub acknowledged: u32,
    pub message: Vec<u8>,
    pub assembled: Option<Vec<u8>>,
    pub download: Option<Download>,
    pub file_fragment: bool,
}

pub struct Channel {
    outgoing: u32,
    incoming: u32,
    peer_ack: u32,
    peer_reliable: bool,
    incoming_reliable: bool,
    outgoing_reliable: bool,
    last_reliable: u32,
    pending: Vec<u8>,
    queued: Vec<u8>,
    fragments: Fragments,
    file_fragments: Fragments,
    outgoing_fragments: VecDeque<OutgoingFragment>,
    outgoing_file_fragments: VecDeque<OutgoingFragment>,
    /// Fragment header for the pending reliable payload: (stream, id, count).
    pending_fragment: Option<(u8, u16, u16)>,
    split: SplitPacket,
    /// Accepted packets (for net_graph loss %).
    incoming_ok: u32,
    /// Sequence gaps counted as dropped packets.
    incoming_drop: u32,
}

impl Default for Channel {
    fn default() -> Self {
        Self {
            outgoing: 1,
            incoming: 0,
            peer_ack: 0,
            peer_reliable: false,
            incoming_reliable: false,
            outgoing_reliable: false,
            last_reliable: 0,
            pending: Vec::new(),
            queued: Vec::new(),
            fragments: Fragments::default(),
            file_fragments: Fragments::default(),
            outgoing_fragments: VecDeque::new(),
            outgoing_file_fragments: VecDeque::new(),
            pending_fragment: None,
            split: SplitPacket::default(),
            incoming_ok: 0,
            incoming_drop: 0,
        }
    }
}

impl Channel {
    /// Progress of an active incoming netchan file transfer (`0.0..=1.0`).
    pub fn file_progress(&self) -> f32 {
        if self.file_fragments.parts.is_empty() {
            return 0.0;
        }
        let received = self
            .file_fragments
            .parts
            .iter()
            .filter(|part| part.is_some())
            .count();
        received as f32 / self.file_fragments.parts.len() as f32
    }

    /// Queue one complete reliable message for the next available packet.
    pub fn queue(&mut self, bytes: &[u8]) -> Result<(), ProtocolError> {
        if self.queued.len() + bytes.len() > MAX_MESSAGE {
            return Err(ProtocolError::Bad("reliable send queue overflow"));
        }
        self.queued.extend_from_slice(bytes);
        Ok(())
    }

    /// Queue a netchan file-stream upload (`Netchan_CreateFileFragmentsFromBuffer`).
    /// `name` is the transfer name (customizations use `!MD5` + hex digest).
    pub fn queue_file(&mut self, name: &str, bytes: &[u8]) -> Result<(), ProtocolError> {
        if name.is_empty() || name.len() > 255 || bytes.len() > MAX_FILE_BYTES {
            return Err(ProtocolError::Bad("file upload size"));
        }
        let mut message = Vec::with_capacity(name.len() + 20 + bytes.len());
        message.extend_from_slice(name.as_bytes());
        message.push(0);
        message.extend_from_slice(b"uncompressed\0");
        message.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        message.extend_from_slice(bytes);
        let count = message.len().div_ceil(RELIABLE_CHUNK) as u16;
        if count as usize > MAX_FRAGMENTS {
            return Err(ProtocolError::Bad("file upload fragments"));
        }
        self.outgoing_file_fragments
            .extend(
                message
                    .chunks(RELIABLE_CHUNK)
                    .enumerate()
                    .map(|(index, chunk)| OutgoingFragment {
                        id: index as u16 + 1,
                        count,
                        bytes: chunk.to_vec(),
                    }),
            );
        Ok(())
    }

    pub fn outgoing_sequence(&self) -> u32 {
        self.outgoing
    }

    /// Packets accepted vs sequence gaps, for `net_graph` loss.
    pub fn incoming_stats(&self) -> (u32, u32) {
        (self.incoming_ok, self.incoming_drop)
    }

    /// True while reliable fragments are still waiting to go out (choke signal).
    pub fn outgoing_backlog(&self) -> bool {
        !self.outgoing_fragments.is_empty()
            || !self.outgoing_file_fragments.is_empty()
            || !self.pending.is_empty()
            || !self.queued.is_empty()
    }

    pub fn encode(&mut self, unreliable: &[u8]) -> Vec<u8> {
        let mut send =
            self.peer_ack > self.last_reliable && self.peer_reliable != self.outgoing_reliable;
        if self.pending.is_empty() {
            if self.outgoing_fragments.is_empty() && self.queued.len() > RELIABLE_CHUNK {
                let queued = std::mem::take(&mut self.queued);
                let count = queued.len().div_ceil(RELIABLE_CHUNK) as u16;
                self.outgoing_fragments
                    .extend(
                        queued
                            .chunks(RELIABLE_CHUNK)
                            .enumerate()
                            .map(|(index, bytes)| OutgoingFragment {
                                id: index as u16 + 1,
                                count,
                                bytes: bytes.to_vec(),
                            }),
                    );
            }
            if let Some(fragment) = self.outgoing_fragments.pop_front() {
                self.pending_fragment = Some((0, fragment.id, fragment.count));
                self.pending = fragment.bytes;
            } else if let Some(fragment) = self.outgoing_file_fragments.pop_front() {
                self.pending_fragment = Some((1, fragment.id, fragment.count));
                self.pending = fragment.bytes;
            } else {
                self.pending_fragment = None;
                self.pending = std::mem::take(&mut self.queued);
            }
            if !self.pending.is_empty() {
                self.outgoing_reliable = !self.outgoing_reliable;
                send = true;
            }
        }

        let mut packet = Vec::new();
        let sequence = self.outgoing;
        let mut header = sequence;
        if send {
            header |= RELIABLE;
            if self.pending_fragment.is_some() {
                header |= FRAGMENTS;
            }
        }
        packet.extend(header.to_le_bytes());
        packet.extend(
            (self.incoming | if self.incoming_reliable { RELIABLE } else { 0 }).to_le_bytes(),
        );
        if send {
            if let Some((stream, id, count)) = self.pending_fragment {
                for index in 0..2u8 {
                    if index == stream {
                        packet.push(1);
                        packet.extend(count.to_le_bytes());
                        packet.extend(id.to_le_bytes());
                        packet.extend(0u16.to_le_bytes());
                        packet.extend((self.pending.len() as u16).to_le_bytes());
                    } else {
                        packet.push(0);
                    }
                }
            }
            packet.extend(&self.pending);
            self.last_reliable = sequence;
        }
        packet.extend(unreliable);
        packet.resize(packet.len().max(16), 1);
        Munge::Channel.encode(&mut packet[8..], sequence & 255);
        self.outgoing += 1;
        packet
    }

    /// Accept a fresh packet, strip both fragment streams and return any
    /// completed normal stream after the packet's ordinary messages.
    pub fn receive(&mut self, packet: &mut [u8]) -> Result<Option<Received>, ProtocolError> {
        if let Some(split) = packet.strip_prefix(&[254, 255, 255, 255]) {
            return match self.split.receive(split)? {
                Some(mut whole) => self.receive_packet(&mut whole),
                None => Ok(None),
            };
        }
        self.receive_packet(packet)
    }

    fn receive_packet(&mut self, packet: &mut [u8]) -> Result<Option<Received>, ProtocolError> {
        let mut header = BitReader::new(packet);
        let word = header.bits(32)?;
        let ack = header.bits(32)?;
        let sequence = word & SEQUENCE_MASK;
        let acknowledged = ack & SEQUENCE_MASK;
        if sequence <= self.incoming || acknowledged >= self.outgoing {
            return Ok(None);
        }
        if self.incoming > 0 && sequence > self.incoming + 1 {
            self.incoming_drop = self
                .incoming_drop
                .saturating_add(sequence - self.incoming - 1);
        }
        self.incoming_ok = self.incoming_ok.saturating_add(1);

        let payload = &mut packet[8..];
        Munge::Channel.decode(payload, sequence & 255);
        let mut reader = BitReader::new(payload);
        let mut streams = [const { None }; 2];
        if word & FRAGMENTS != 0 {
            for stream in &mut streams {
                if reader.u8()? != 0 {
                    let count = usize::from(reader.u16()?);
                    let id = usize::from(reader.u16()?);
                    let offset = usize::from(reader.u16()?);
                    let length = usize::from(reader.u16()?);
                    *stream = Some((id, count, offset..offset + length));
                }
            }
        }
        let body = &payload[reader.position() / 8..];
        let mut end = 0;
        let mut message = Vec::new();
        let mut assembled = None;
        let mut download = None;
        let mut file_fragment = false;
        for (stream, fragment) in streams.into_iter().enumerate() {
            let Some((id, count, range)) = fragment else {
                continue;
            };
            if range.start < end || range.end > body.len() || id == 0 || id > count {
                return Err(ProtocolError::Bad("fragment header"));
            }
            message.extend(&body[end..range.start]);
            end = range.end;
            if stream == 0 {
                assembled = self.add_fragment(id, count, &body[range])?;
            } else {
                file_fragment = true;
                download = self
                    .file_fragments
                    .push(id, count, &body[range], MAX_FILE_BYTES + 300)?
                    .as_deref()
                    .map(Download::parse)
                    .transpose()?;
            }
        }
        message.extend(&body[end..]);

        self.incoming = sequence;
        self.peer_ack = acknowledged;
        self.peer_reliable = ack & RELIABLE != 0;
        if self.peer_reliable == self.outgoing_reliable && acknowledged >= self.last_reliable {
            self.pending.clear();
        }
        self.incoming_reliable ^= word & RELIABLE != 0;
        Ok(Some(Received {
            sequence: sequence as i32,
            acknowledged,
            message,
            assembled,
            download,
            file_fragment,
        }))
    }

    fn add_fragment(
        &mut self,
        id: usize,
        count: usize,
        bytes: &[u8],
    ) -> Result<Option<Vec<u8>>, ProtocolError> {
        if count > MAX_FRAGMENTS {
            return Err(ProtocolError::Bad("fragment count"));
        }
        let Some(message) = self.fragments.push(id, count, bytes, MAX_MESSAGE + 4)? else {
            return Ok(None);
        };
        let decoded = if let Some(compressed) = message.strip_prefix(b"BZ2\0") {
            let mut decoded = Vec::new();
            bzip2::read::BzDecoder::new(compressed)
                .take((MAX_MESSAGE + 1) as u64)
                .read_to_end(&mut decoded)
                .map_err(|_| ProtocolError::Bad("compressed fragments"))?;
            decoded
        } else {
            message
        };
        if decoded.len() > MAX_MESSAGE {
            return Err(ProtocolError::Bad("reassembled message size"));
        }
        Ok(Some(decoded))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lost_reliable_message_is_retried_and_acknowledged() {
        let mut client = Channel::default();
        let mut server = Channel::default();
        client.queue(b"hello").unwrap();
        client.encode(&[]);
        server.receive(&mut client.encode(&[])).unwrap();
        client.receive(&mut server.encode(&[])).unwrap();
        let mut resent = client.encode(&[42]);
        let message = server
            .receive(&mut resent.clone())
            .unwrap()
            .unwrap()
            .message;
        assert_eq!(&message[..6], b"hello*");
        assert!(server.receive(&mut resent).unwrap().is_none());
        client.receive(&mut server.encode(&[])).unwrap();
        assert!(client.pending.is_empty());
    }

    #[test]
    fn large_reliable_messages_span_multiple_packets() {
        let mut client = Channel::default();
        let mut server = Channel::default();
        let message = vec![6; 2300];
        client.queue(&message).unwrap();
        for index in 0..3 {
            let mut packet = client.encode(&[42]);
            let received = server.receive(&mut packet).unwrap().unwrap();
            assert_eq!(received.message, [42]);
            assert_eq!(
                received.assembled.as_deref(),
                (index == 2).then_some(message.as_slice())
            );
            client.receive(&mut server.encode(&[])).unwrap();
        }
    }

    #[test]
    fn normal_fragment_can_carry_a_bzip2_message() {
        use std::io::Write;
        let message = b"compressed server message";
        let mut encoder =
            bzip2::write::BzEncoder::new(b"BZ2\0".to_vec(), bzip2::Compression::fast());
        encoder.write_all(message).unwrap();
        let bytes = encoder.finish().unwrap();

        let mut channel = Channel::default();
        assert!(channel.add_fragment(1, 2, &bytes[..7]).unwrap().is_none());
        assert_eq!(
            channel.add_fragment(2, 2, &bytes[7..]).unwrap().unwrap(),
            message
        );
    }

    #[test]
    fn receives_split_datagrams_in_either_order() {
        let mut client = Channel::default();
        let mut server = Channel::default();
        let message = vec![17; 1500];
        let packet = server.encode(&message);
        for index in [1, 0] {
            let mut split = vec![254, 255, 255, 255];
            split.extend(123u32.to_le_bytes());
            split.push(index << 4 | 2);
            let start = usize::from(index) * SPLIT_PAYLOAD;
            split.extend(&packet[start..(start + SPLIT_PAYLOAD).min(packet.len())]);
            let received = client.receive(&mut split).unwrap();
            if index == 0 {
                assert_eq!(received.unwrap().message, message);
            } else {
                assert!(received.is_none());
            }
        }
    }

    #[test]
    fn reassembles_file_and_normal_streams_independently() {
        use std::io::Write;

        let file = b"test BSP data";
        for encoding in ["uncompressed", "bz2"] {
            let mut bytes = format!("maps/test.bsp\0{encoding}\0").into_bytes();
            bytes.extend((file.len() as u32).to_le_bytes());
            if encoding == "bz2" {
                let mut encoder = bzip2::write::BzEncoder::new(bytes, bzip2::Compression::fast());
                encoder.write_all(file).unwrap();
                bytes = encoder.finish().unwrap();
            } else {
                bytes.extend(file);
            }
            let mut channel = Channel::default();
            for (sequence, file_id, chunk, normal) in [
                (1u32, 2u32, &bytes[7..], b"ab"),
                (2, 2, &bytes[7..], b"ab"),
                (3, 1, &bytes[..7], b"cd"),
            ] {
                let normal_id = if sequence == 3 { 2 } else { 1 };
                let mut packet = (sequence | RELIABLE | FRAGMENTS).to_le_bytes().to_vec();
                packet.extend(0u32.to_le_bytes());
                for (id, offset, len) in [(normal_id, 1u16, 2u16), (file_id, 3, chunk.len() as u16)]
                {
                    packet.push(1);
                    packet.extend(((id << 16) | 2).to_le_bytes());
                    packet.extend(offset.to_le_bytes());
                    packet.extend(len.to_le_bytes());
                }
                packet.push(1);
                packet.extend(normal);
                packet.extend(chunk);
                packet.push(1);
                Munge::Channel.encode(&mut packet[8..], sequence);
                let received = channel.receive(&mut packet).unwrap().unwrap();
                assert_eq!(received.message, [1, 1]);
                assert_eq!(
                    received.assembled.as_deref(),
                    (sequence == 3).then_some(&b"abcd"[..])
                );
                assert_eq!(
                    received.download,
                    (sequence == 3).then(|| Download {
                        name: "maps/test.bsp".to_owned(),
                        bytes: file.to_vec(),
                    })
                );
            }
        }
        assert!(Download::parse(b"maps/test.bsp\0uncompressed\0\x01\0\0\0").is_err());
    }
}
