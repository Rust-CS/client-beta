//! Reads a server message the way the engine's `sizebuf_t` does: bit by
//! bit, low bit first. Byte-sized reads need not be byte aligned.

use crate::ProtocolError;

#[derive(Clone)]
pub struct BitReader<'a> {
    data: &'a [u8],
    bit: usize,
}

impl<'a> BitReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        BitReader { data, bit: 0 }
    }

    pub fn bits_left(&self) -> usize {
        self.data.len() * 8 - self.bit
    }

    pub fn position(&self) -> usize {
        self.bit
    }

    /// Moves to the next byte boundary, as the engine does when a part
    /// of a message read in bits ends.
    pub fn align(&mut self) {
        self.bit = self.bit.next_multiple_of(8);
    }

    /// Goes back `bits` bits, to read again what was peeked.
    pub fn rewind(&mut self, bits: usize) {
        self.bit -= bits;
    }

    pub fn bits(&mut self, count: u32) -> Result<u32, ProtocolError> {
        debug_assert!((1..=32).contains(&count));
        if self.bits_left() < count as usize {
            return Err(ProtocolError::Overflow);
        }

        let mut value: u64 = 0;
        let mut read = 0;
        while read < count {
            let byte = self.data[self.bit / 8];
            let offset = (self.bit % 8) as u32;
            let take = (8 - offset).min(count - read);
            let part = (u64::from(byte) >> offset) & ((1 << take) - 1);
            value |= part << read;
            read += take;
            self.bit += take as usize;
        }

        Ok(value as u32)
    }

    pub fn bit(&mut self) -> Result<bool, ProtocolError> {
        Ok(self.bits(1)? != 0)
    }

    /// A sign bit, then the magnitude in `count - 1` bits: how the engine
    /// writes signed values between its start and end of bit writing.
    pub fn signed_bits(&mut self, count: u32) -> Result<i32, ProtocolError> {
        let negative = self.bit()?;
        let magnitude = if count > 1 {
            self.bits(count - 1)? as i32
        } else {
            0
        };
        Ok(if negative { -magnitude } else { magnitude })
    }

    pub fn u8(&mut self) -> Result<u8, ProtocolError> {
        Ok(self.bits(8)? as u8)
    }

    pub fn i8(&mut self) -> Result<i8, ProtocolError> {
        Ok(self.bits(8)? as u8 as i8)
    }

    pub fn u16(&mut self) -> Result<u16, ProtocolError> {
        Ok(self.bits(16)? as u16)
    }

    pub fn i16(&mut self) -> Result<i16, ProtocolError> {
        Ok(self.bits(16)? as u16 as i16)
    }

    pub fn i32(&mut self) -> Result<i32, ProtocolError> {
        Ok(self.bits(32)? as i32)
    }

    pub fn f32(&mut self) -> Result<f32, ProtocolError> {
        Ok(f32::from_bits(self.bits(32)?))
    }

    pub fn bytes(&mut self, count: usize) -> Result<Vec<u8>, ProtocolError> {
        if self.bits_left() < count * 8 {
            return Err(ProtocolError::Overflow);
        }
        (0..count).map(|_| self.u8()).collect()
    }

    /// Up to a NUL. Like the engine, it turns `%` into `.`.
    pub fn string(&mut self) -> Result<String, ProtocolError> {
        let mut bytes = Vec::new();
        loop {
            match self.u8()? {
                0 => break,
                b'%' => bytes.push(b'.'),
                byte => bytes.push(byte),
            }
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// `MSG_ReadCoord`: a short in eighths of a unit.
    pub fn coord(&mut self) -> Result<f32, ProtocolError> {
        Ok(f32::from(self.i16()?) / 8.0)
    }

    pub fn coords(&mut self) -> Result<[f32; 3], ProtocolError> {
        Ok([self.coord()?, self.coord()?, self.coord()?])
    }

    /// `MSG_ReadAngle`: a signed byte in 256ths of a turn.
    pub fn angle8(&mut self) -> Result<f32, ProtocolError> {
        Ok(f32::from(self.i8()?) * (360.0 / 256.0))
    }

    /// An angle in `count` bits, wrapped to -180..180.
    pub fn bit_angle(&mut self, count: u32) -> Result<f32, ProtocolError> {
        let angle = self.bits(count)? as f32 * (360.0 / (1u64 << count) as f32);
        Ok(if angle > 180.0 { angle - 360.0 } else { angle })
    }

    /// A coordinate of the sound message: present bits for the integer and
    /// the fraction, a sign, 12 integer bits and 3 bits of eighths.
    pub fn bit_coord(&mut self) -> Result<f32, ProtocolError> {
        let has_integer = self.bit()?;
        let has_fraction = self.bit()?;
        if !has_integer && !has_fraction {
            return Ok(0.0);
        }

        let negative = self.bit()?;
        let integer = if has_integer { self.bits(12)? } else { 0 };
        let fraction = if has_fraction { self.bits(3)? } else { 0 };
        let value = integer as f32 + fraction as f32 / 8.0;
        Ok(if negative { -value } else { value })
    }

    pub fn bit_coords(&mut self) -> Result<[f32; 3], ProtocolError> {
        let present = [self.bit()?, self.bit()?, self.bit()?];
        let mut coords = [0.0; 3];
        for (coord, present) in coords.iter_mut().zip(present) {
            if present {
                *coord = self.bit_coord()?;
            }
        }
        Ok(coords)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_low_bits_first_across_bytes() {
        let mut reader = BitReader::new(&[0b1010_1101, 0b0000_0011]);

        assert_eq!(reader.bits(3).unwrap(), 0b101);
        assert_eq!(reader.bits(7).unwrap(), 0b11_10101);
        assert_eq!(reader.bits_left(), 6);
        reader.align();
        assert_eq!(reader.bits_left(), 0);
        assert!(reader.bit().is_err());
    }

    #[test]
    fn writes_low_bits_and_pads_to_a_byte_boundary() {
        let mut writer = BitWriter::default();
        writer.bits(0b101, 3);
        writer.bits(0b11_10101, 7);
        writer.align();
        writer.bits(0x1234, 16);
        assert_eq!(writer.into_bytes(), [0xad, 3, 0x34, 0x12]);
    }

    #[test]
    fn reads_numbers_and_strings_off_byte_boundaries() {
        // One bit of padding, then a short -2, then "a%".
        let mut packed: u64 = 1;
        packed |= u64::from(0xfffe_u16) << 1;
        packed |= u64::from(b'a') << 17;
        packed |= u64::from(b'%') << 25;
        let bytes = packed.to_le_bytes();

        let mut reader = BitReader::new(&bytes);
        assert!(reader.bit().unwrap());
        assert_eq!(reader.i16().unwrap(), -2);
        assert_eq!(reader.string().unwrap(), "a.");
    }

    #[test]
    fn signed_bits_put_the_sign_first() {
        let mut reader = BitReader::new(&[0b0000_1011]);

        assert_eq!(reader.signed_bits(4).unwrap(), -5);
    }
}

/// Writes low bits first, leaving any unused bits of the final byte zero.
#[derive(Default)]
pub struct BitWriter {
    data: Vec<u8>,
    bit: usize,
}

impl BitWriter {
    pub fn align(&mut self) {
        self.bit = self.bit.next_multiple_of(8);
    }

    pub fn bits(&mut self, mut value: u32, mut count: u32) {
        assert!(count <= 32);
        while count != 0 {
            let offset = self.bit % 8;
            if offset == 0 {
                self.data.push(0);
            }
            let take = (8 - offset).min(count as usize);
            let part = value & ((1 << take) - 1);
            self.data[self.bit / 8] |= (part as u8) << offset;
            self.bit += take;
            value >>= take;
            count -= take as u32;
        }
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.data
    }
}
