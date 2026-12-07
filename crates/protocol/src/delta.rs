//! Delta compression of structures: the server describes each structure
//! as a list of fields, then sends only the fields that changed. Field
//! descriptions themselves arrive delta-compressed by a fixed description.

use crate::ProtocolError;
use crate::bits::{BitReader, BitWriter};
use crate::state::Fields;

pub mod kind {
    pub const BYTE: u32 = 1 << 0;
    pub const SHORT: u32 = 1 << 1;
    pub const FLOAT: u32 = 1 << 2;
    pub const INTEGER: u32 = 1 << 3;
    pub const ANGLE: u32 = 1 << 4;
    pub const TIME_WINDOW_8: u32 = 1 << 5;
    pub const TIME_WINDOW_BIG: u32 = 1 << 6;
    pub const STRING: u32 = 1 << 7;
    pub const SIGNED: u32 = 1 << 31;
}

/// The change masks hold at most this many bytes.
const MAX_MASK_BYTES: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub name: String,
    pub kind: u32,
    pub bits: u32,
    /// The server multiplied by this before sending.
    pub pre_multiply: f32,
    /// And the client multiplies by this after.
    pub post_multiply: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Integer(i64),
    Float(f32),
    String(String),
}

impl Value {
    pub fn as_f32(&self) -> f32 {
        match self {
            Value::Integer(value) => *value as f32,
            Value::Float(value) => *value,
            Value::String(_) => 0.0,
        }
    }

    pub fn as_i32(&self) -> i32 {
        match self {
            Value::Integer(value) => *value as i32,
            Value::Float(value) => *value as i32,
            Value::String(_) => 0,
        }
    }
}

/// Something a delta can be applied to: it takes each changed field by
/// name and ignores names it does not keep.
pub trait DeltaTarget {
    fn set(&mut self, name: &str, value: Value);
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeltaTable {
    pub fields: Vec<Field>,
}

impl DeltaTable {
    /// Applies the changes in `reader` to `target`, which holds the
    /// state they are relative to. `time_base` is the server time time
    /// windows count back from.
    pub fn read(
        &self,
        reader: &mut BitReader,
        target: &mut impl DeltaTarget,
        time_base: f32,
    ) -> Result<(), ProtocolError> {
        let mask = read_mask(reader)?;

        for (index, field) in self.fields.iter().enumerate() {
            let byte = (index >> 3).min(MAX_MASK_BYTES - 1);
            if mask[byte] & (1 << (index & 7)) == 0 {
                continue;
            }
            let value = read_field(reader, field, time_base)?;
            target.set(&field.name, value);
        }

        Ok(())
    }

    /// Writes changed fields, treating absent values as zero or empty.
    pub fn write(
        &self,
        writer: &mut BitWriter,
        from: &Fields,
        to: &Fields,
    ) -> Result<(), ProtocolError> {
        let mut mask = [0u8; 7];
        for (index, field) in self.fields.iter().enumerate() {
            if from.0.get(&field.name) != to.0.get(&field.name) {
                let byte = mask
                    .get_mut(index / 8)
                    .ok_or(ProtocolError::Bad("delta mask width"))?;
                *byte |= 1 << (index % 8);
            }
        }
        let count = mask
            .iter()
            .rposition(|&byte| byte != 0)
            .map_or(0, |i| i + 1);
        writer.bits(count as u32, 3);
        for &byte in &mask[..count] {
            writer.bits(u32::from(byte), 8);
        }
        for (index, field) in self.fields.iter().enumerate() {
            if mask
                .get(index / 8)
                .is_some_and(|byte| byte & (1 << (index % 8)) != 0)
            {
                write_field(writer, field, to.0.get(&field.name))?;
            }
        }
        Ok(())
    }

    /// Reads the description of one field, sent with the fixed meta
    /// description, and adds it.
    pub fn read_field_description(&mut self, reader: &mut BitReader) -> Result<(), ProtocolError> {
        let mut description = Description::default();
        meta_table().read(reader, &mut description, 0.0)?;

        let numeric = description.kind & !(kind::STRING | kind::SIGNED) != 0;
        if description.name.is_empty() || numeric && !(1..=32).contains(&description.bits) {
            return Err(ProtocolError::BadDelta(description.name));
        }
        // The engine takes a zero multiplier for 1 rather than divide by it.
        if numeric && description.pre_multiply == 0.0 {
            description.pre_multiply = 1.0;
        }

        let field = Field {
            name: description.name,
            kind: description.kind,
            bits: description.bits,
            pre_multiply: description.pre_multiply,
            post_multiply: description.post_multiply,
        };
        // A field described again replaces the earlier description.
        match self.fields.iter_mut().find(|old| old.name == field.name) {
            Some(old) => *old = field,
            None => self.fields.push(field),
        }
        Ok(())
    }
}

fn read_mask(reader: &mut BitReader) -> Result<[u8; MAX_MASK_BYTES], ProtocolError> {
    let mut mask = [0; MAX_MASK_BYTES];
    let count = reader.bits(3)? as usize;
    for byte in &mut mask[..count] {
        *byte = reader.u8()?;
    }
    Ok(mask)
}

fn read_field(
    reader: &mut BitReader,
    field: &Field,
    time_base: f32,
) -> Result<Value, ProtocolError> {
    let signed = field.kind & kind::SIGNED != 0;
    let raw = |reader: &mut BitReader| -> Result<i64, ProtocolError> {
        Ok(if signed {
            i64::from(reader.signed_bits(field.bits)?)
        } else {
            i64::from(reader.bits(field.bits)?)
        })
    };
    let unit = |value: f32| (value - 1.0).abs() < f32::EPSILON;

    let value = if field.kind & (kind::BYTE | kind::SHORT | kind::INTEGER) != 0 {
        let value = raw(reader)?;
        if unit(field.pre_multiply) && unit(field.post_multiply) {
            Value::Integer(value)
        } else {
            let scaled =
                value as f64 / f64::from(field.pre_multiply) * f64::from(field.post_multiply);
            Value::Integer(scaled as i64)
        }
    } else if field.kind & kind::FLOAT != 0 {
        let mut value = raw(reader)? as f32;
        if !unit(field.pre_multiply) {
            value /= field.pre_multiply;
        }
        if !unit(field.post_multiply) {
            value *= field.post_multiply;
        }
        Value::Float(value)
    } else if field.kind & kind::ANGLE != 0 {
        let steps = reader.bits(field.bits)?;
        Value::Float(steps as f32 * (360.0 / (1u64 << field.bits) as f32))
    } else if field.kind & kind::TIME_WINDOW_8 != 0 {
        let back = reader.signed_bits(field.bits)?;
        Value::Float((time_base * 100.0 - back as f32) / 100.0)
    } else if field.kind & kind::TIME_WINDOW_BIG != 0 {
        let back = reader.signed_bits(field.bits)?;
        let scale = field.pre_multiply;
        Value::Float((time_base * scale - back as f32) / scale)
    } else if field.kind & kind::STRING != 0 {
        Value::String(reader.string()?)
    } else {
        return Err(ProtocolError::BadDelta(field.name.clone()));
    };

    Ok(value)
}

fn write_field(
    writer: &mut BitWriter,
    field: &Field,
    value: Option<&Value>,
) -> Result<(), ProtocolError> {
    let kind = field.kind & !kind::SIGNED;
    if kind == kind::STRING {
        if let Some(Value::String(text)) = value {
            for byte in text.bytes().take_while(|&byte| byte != 0) {
                writer.bits(u32::from(byte), 8);
            }
        }
        writer.bits(0, 8);
        return Ok(());
    }
    if !(1..=32).contains(&field.bits) {
        return Err(ProtocolError::BadDelta(field.name.clone()));
    }
    let number = match value {
        Some(Value::Integer(value)) => *value as f64,
        Some(Value::Float(value)) => f64::from(*value),
        _ => 0.0,
    };
    if kind == kind::ANGLE {
        let steps = (1u64 << field.bits) as f64;
        let angle = (number % 360.0 * steps / 360.0) as i64;
        writer.bits(angle as u32, field.bits);
    } else if matches!(kind, kind::BYTE | kind::SHORT | kind::INTEGER | kind::FLOAT) {
        let scaled = (number * f64::from(field.pre_multiply)) as i64;
        let signed = field.kind & kind::SIGNED != 0;
        let width = field.bits - u32::from(signed);
        let max = (1u64 << width) - 1;
        if signed {
            writer.bits(u32::from(scaled < 0), 1);
        }
        let magnitude = if signed {
            scaled.unsigned_abs()
        } else {
            scaled.max(0) as u64
        };
        writer.bits(magnitude.min(max) as u32, width);
    } else {
        return Err(ProtocolError::BadDelta(field.name.clone()));
    }
    Ok(())
}

/// One field description as the meta description decodes it.
#[derive(Default)]
struct Description {
    kind: u32,
    name: String,
    bits: u32,
    pre_multiply: f32,
    post_multiply: f32,
}

impl DeltaTarget for Description {
    fn set(&mut self, name: &str, value: Value) {
        match name {
            "fieldType" => self.kind = value.as_i32() as u32,
            "fieldName" => {
                if let Value::String(text) = value {
                    self.name = text;
                }
            }
            "significant_bits" => self.bits = value.as_i32() as u32,
            "premultiply" => self.pre_multiply = value.as_f32(),
            "postmultiply" => self.post_multiply = value.as_f32(),
            _ => {}
        }
    }
}

/// The fixed description field descriptions are sent with.
fn meta_table() -> DeltaTable {
    let field = |name: &str, kind, bits, pre_multiply| Field {
        name: name.into(),
        kind,
        bits,
        pre_multiply,
        post_multiply: 1.0,
    };

    DeltaTable {
        fields: vec![
            field("fieldType", kind::INTEGER, 32, 1.0),
            field("fieldName", kind::STRING, 1, 1.0),
            field("fieldOffset", kind::INTEGER, 16, 1.0),
            field("fieldSize", kind::INTEGER, 8, 1.0),
            field("significant_bits", kind::INTEGER, 8, 1.0),
            field("premultiply", kind::FLOAT, 32, 4000.0),
            field("postmultiply", kind::FLOAT, 32, 4000.0),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Pair {
        a: Option<Value>,
        b: Option<Value>,
    }

    impl DeltaTarget for Pair {
        fn set(&mut self, name: &str, value: Value) {
            match name {
                "a" => self.a = Some(value),
                "b" => self.b = Some(value),
                _ => {}
            }
        }
    }

    /// Packs `(value, bits)` low bit first.
    fn pack(parts: &[(u64, u32)]) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut bit = 0;
        for &(value, count) in parts {
            for index in 0..count {
                if bit / 8 == bytes.len() {
                    bytes.push(0);
                }
                if value >> index & 1 != 0 {
                    bytes[bit / 8] |= 1 << (bit % 8);
                }
                bit += 1;
            }
        }
        bytes
    }

    #[test]
    fn only_masked_fields_change() {
        let table = DeltaTable {
            fields: vec![
                Field {
                    name: "a".into(),
                    kind: kind::INTEGER | kind::SIGNED,
                    bits: 8,
                    pre_multiply: 1.0,
                    post_multiply: 1.0,
                },
                Field {
                    name: "b".into(),
                    kind: kind::FLOAT,
                    bits: 16,
                    pre_multiply: 8.0,
                    post_multiply: 1.0,
                },
            ],
        };
        // One mask byte with field 1 set; b = 100 / 8.
        let data = pack(&[(1, 3), (0b10, 8), (100, 16)]);

        let mut pair = Pair::default();
        table
            .read(&mut BitReader::new(&data), &mut pair, 0.0)
            .unwrap();

        assert_eq!(pair.a, None);
        assert_eq!(pair.b, Some(Value::Float(12.5)));
    }

    #[test]
    fn writes_sparse_delta_and_reads_it_back() {
        let field = |name: &str, kind, bits, pre_multiply| Field {
            name: name.into(),
            kind,
            bits,
            pre_multiply,
            post_multiply: 1.0,
        };
        let mut fields = vec![field("unchanged", kind::INTEGER, 32, 1.0); 8];
        fields.extend([
            field("move", kind::FLOAT | kind::SIGNED, 12, 8.0),
            field("buttons", kind::SHORT, 16, 1.0),
            field("yaw", kind::ANGLE, 16, 1.0),
            field("name", kind::STRING, 1, 1.0),
        ]);
        let table = DeltaTable { fields };
        let mut before = Fields::default();
        before.set("unchanged", Value::Integer(0xf123_4567));
        let mut after = before.clone();
        after.set("move", Value::Float(-12.375));
        after.set("buttons", Value::Integer(0x8201));
        after.set("yaw", Value::Float(-90.0));
        after.set("name", Value::String("RustPlayer".into()));

        let mut writer = BitWriter::default();
        writer.bits(5, 3);
        table.write(&mut writer, &before, &after).unwrap();
        let bytes = writer.into_bytes();
        let mut reader = BitReader::new(&bytes);
        assert_eq!(reader.bits(3).unwrap(), 5);
        table.read(&mut reader, &mut before, 0.0).unwrap();
        after.set("yaw", Value::Float(270.0));
        assert_eq!(before, after);
    }

    #[test]
    fn descriptions_arrive_through_the_meta_table() {
        // fieldType, fieldName, significant_bits and premultiply present.
        let mut parts = vec![
            (1, 3),
            (0b0011_0011, 8),
            ((kind::SHORT | kind::SIGNED) as u64, 32),
        ];
        parts.extend(b"origin[0]\0".iter().map(|&byte| (u64::from(byte), 8)));
        parts.extend([(16, 8), (4000 * 8, 32)]);
        let data = pack(&parts);

        let mut table = DeltaTable::default();
        table
            .read_field_description(&mut BitReader::new(&data))
            .unwrap();

        assert_eq!(
            table.fields,
            [Field {
                name: "origin[0]".into(),
                kind: kind::SHORT | kind::SIGNED,
                bits: 16,
                pre_multiply: 8.0,
                post_multiply: 0.0,
            }]
        );
    }
}
