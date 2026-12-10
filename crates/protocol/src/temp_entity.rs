//! `svc_temp_entity`: short-lived effects the server asks the client to
//! make. Each kind has its own fixed layout.

use crate::ProtocolError;
use crate::bits::BitReader;

pub mod kind {
    pub const BEAM_POINTS: u8 = 0;
    pub const BEAM_ENT_POINT: u8 = 1;
    pub const GUNSHOT: u8 = 2;
    pub const EXPLOSION: u8 = 3;
    pub const TAR_EXPLOSION: u8 = 4;
    pub const SMOKE: u8 = 5;
    pub const TRACER: u8 = 6;
    pub const LIGHTNING: u8 = 7;
    pub const BEAM_ENTS: u8 = 8;
    pub const SPARKS: u8 = 9;
    pub const LAVA_SPLASH: u8 = 10;
    pub const TELEPORT: u8 = 11;
    pub const EXPLOSION_2: u8 = 12;
    pub const BSP_DECAL: u8 = 13;
    pub const IMPLOSION: u8 = 14;
    pub const SPRITE_TRAIL: u8 = 15;
    pub const BEAM: u8 = 16;
    pub const SPRITE: u8 = 17;
    pub const BEAM_SPRITE: u8 = 18;
    pub const BEAM_TORUS: u8 = 19;
    pub const BEAM_DISK: u8 = 20;
    pub const BEAM_CYLINDER: u8 = 21;
    pub const BEAM_FOLLOW: u8 = 22;
    pub const GLOW_SPRITE: u8 = 23;
    pub const BEAM_RING: u8 = 24;
    pub const STREAK_SPLASH: u8 = 25;
    pub const BEAM_HOSE: u8 = 26;
    pub const DYNAMIC_LIGHT: u8 = 27;
    pub const ENTITY_LIGHT: u8 = 28;
    pub const TEXT_MESSAGE: u8 = 29;
    pub const LINE: u8 = 30;
    pub const BOX: u8 = 31;
    pub const KILL_BEAM: u8 = 99;
    pub const LARGE_FUNNEL: u8 = 100;
    pub const BLOOD_STREAM: u8 = 101;
    pub const SHOW_LINE: u8 = 102;
    pub const BLOOD: u8 = 103;
    pub const DECAL: u8 = 104;
    pub const FIZZ: u8 = 105;
    pub const MODEL: u8 = 106;
    pub const EXPLODE_MODEL: u8 = 107;
    pub const BREAK_MODEL: u8 = 108;
    pub const GUNSHOT_DECAL: u8 = 109;
    pub const SPRITE_SPRAY: u8 = 110;
    pub const ARMOR_RICOCHET: u8 = 111;
    pub const PLAYER_DECAL: u8 = 112;
    pub const BUBBLES: u8 = 113;
    pub const BUBBLE_TRAIL: u8 = 114;
    pub const BLOOD_SPRITE: u8 = 115;
    pub const WORLD_DECAL: u8 = 116;
    pub const WORLD_DECAL_HIGH: u8 = 117;
    pub const DECAL_HIGH: u8 = 118;
    pub const PROJECTILE: u8 = 119;
    pub const SPRAY: u8 = 120;
    pub const PLAYER_SPRITES: u8 = 121;
    pub const PARTICLE_BURST: u8 = 122;
    pub const FIRE_FIELD: u8 = 123;
    pub const PLAYER_ATTACHMENT: u8 = 124;
    pub const KILL_PLAYER_ATTACHMENTS: u8 = 125;
    pub const MULTI_GUNSHOT: u8 = 126;
    pub const USER_TRACER: u8 = 127;
}

/// Decal indices of the high kinds count from here.
const HIGH_DECAL: i32 = 256;

/// A temp entity with its parameters, named after the engine's locals
/// shared by every kind; a kind leaves the ones it does not send at zero.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TempEntity {
    pub kind: u8,
    pub origin: [f32; 3],
    /// The far end, direction or velocity, depending on the kind.
    pub end: [f32; 3],
    pub angles: [f32; 3],
    pub start_entity: i32,
    pub end_entity: i32,
    pub model: i32,
    pub secondary_model: i32,
    pub decal: i32,
    pub start_frame: i32,
    pub frame_rate: f32,
    pub life: f32,
    pub width: f32,
    pub noise: f32,
    pub scale: f32,
    pub speed: f32,
    pub random: f32,
    pub count: i32,
    pub color: [u8; 4],
    pub brightness: f32,
    pub flags: i32,
    pub text: Option<TextMessage>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextMessage {
    pub channel: u8,
    /// Screen position, 0..1, or -1 to center.
    pub position: [f32; 2],
    pub effect: u8,
    pub color: [u8; 4],
    pub highlight: [u8; 4],
    pub fade_in: f32,
    pub fade_out: f32,
    pub hold: f32,
    pub effect_time: f32,
    pub text: String,
}

fn rgba(reader: &mut BitReader) -> Result<[u8; 4], ProtocolError> {
    Ok([reader.u8()?, reader.u8()?, reader.u8()?, reader.u8()?])
}

fn tenths(reader: &mut BitReader) -> Result<f32, ProtocolError> {
    Ok(f32::from(reader.u8()?) * 0.1)
}

pub fn read(reader: &mut BitReader) -> Result<TempEntity, ProtocolError> {
    use kind::*;

    let mut te = TempEntity {
        kind: reader.u8()?,
        ..TempEntity::default()
    };

    match te.kind {
        BEAM_POINTS | BEAM_ENT_POINT | BEAM_ENTS => {
            if te.kind == BEAM_ENTS {
                te.start_entity = i32::from(reader.i16()?);
                te.end_entity = i32::from(reader.i16()?);
            } else {
                if te.kind == BEAM_ENT_POINT {
                    te.start_entity = i32::from(reader.i16()?);
                } else {
                    te.origin = reader.coords()?;
                }
                te.end = reader.coords()?;
            }
            read_beam_look(reader, &mut te, 0.1)?;
        }
        LIGHTNING => {
            te.origin = reader.coords()?;
            te.end = reader.coords()?;
            te.life = tenths(reader)?;
            te.width = tenths(reader)?;
            te.noise = f32::from(reader.u8()?) * 0.01;
            te.model = i32::from(reader.i16()?);
        }
        BEAM_SPRITE => {
            te.origin = reader.coords()?;
            te.end = reader.coords()?;
            te.model = i32::from(reader.i16()?);
            te.start_frame = i32::from(reader.i16()?);
        }
        BEAM_TORUS | BEAM_DISK | BEAM_CYLINDER => {
            te.origin = reader.coords()?;
            te.end = reader.coords()?;
            read_beam_look(reader, &mut te, 1.0)?;
        }
        BEAM_FOLLOW => {
            te.start_entity = i32::from(reader.i16()?);
            te.model = i32::from(reader.i16()?);
            te.life = tenths(reader)?;
            te.width = f32::from(reader.u8()?);
            te.color = rgba(reader)?;
        }
        BEAM_RING => {
            te.start_entity = i32::from(reader.i16()?);
            te.end_entity = i32::from(reader.i16()?);
            read_beam_look(reader, &mut te, 0.1)?;
        }
        KILL_BEAM => te.start_entity = i32::from(reader.i16()?),
        GUNSHOT | SPARKS | LAVA_SPLASH | TELEPORT | TAR_EXPLOSION => te.origin = reader.coords()?,
        EXPLOSION | SMOKE => {
            te.origin = reader.coords()?;
            te.model = i32::from(reader.i16()?);
            te.scale = tenths(reader)?;
            te.frame_rate = f32::from(reader.u8()?);
            if te.kind == EXPLOSION {
                te.flags = i32::from(reader.u8()?);
            }
        }
        TRACER | SHOW_LINE => {
            te.origin = reader.coords()?;
            te.end = reader.coords()?;
        }
        EXPLOSION_2 => {
            te.origin = reader.coords()?;
            te.color[0] = reader.u8()?;
            te.count = i32::from(reader.u8()?);
        }
        BSP_DECAL => {
            te.origin = reader.coords()?;
            te.decal = i32::from(reader.i16()?);
            te.start_entity = i32::from(reader.i16()?);
            if te.start_entity != 0 {
                te.model = i32::from(reader.i16()?);
            }
        }
        DECAL | DECAL_HIGH | WORLD_DECAL | WORLD_DECAL_HIGH => {
            te.origin = reader.coords()?;
            te.decal = i32::from(reader.u8()?);
            if matches!(te.kind, DECAL_HIGH | WORLD_DECAL_HIGH) {
                te.decal += HIGH_DECAL;
            }
            if matches!(te.kind, DECAL | DECAL_HIGH) {
                te.start_entity = i32::from(reader.i16()?);
            }
        }
        IMPLOSION => {
            te.origin = reader.coords()?;
            te.scale = f32::from(reader.u8()?);
            te.count = i32::from(reader.u8()?);
            te.life = tenths(reader)?;
        }
        SPRITE_TRAIL => {
            te.origin = reader.coords()?;
            te.end = reader.coords()?;
            te.model = i32::from(reader.i16()?);
            te.count = i32::from(reader.u8()?);
            te.life = tenths(reader)?;
            te.scale = match reader.u8()? {
                0 => 1.0,
                scale => f32::from(scale) * 0.1,
            };
            te.speed = f32::from(reader.u8()?) * 10.0;
            te.random = f32::from(reader.u8()?) * 10.0;
        }
        SPRITE => {
            te.origin = reader.coords()?;
            te.model = i32::from(reader.i16()?);
            te.scale = tenths(reader)?;
            te.brightness = f32::from(reader.u8()?) / 255.0;
        }
        GLOW_SPRITE => {
            te.origin = reader.coords()?;
            te.model = i32::from(reader.i16()?);
            te.life = tenths(reader)?;
            te.scale = tenths(reader)?;
            te.brightness = f32::from(reader.u8()?) / 255.0;
        }
        STREAK_SPLASH => {
            te.origin = reader.coords()?;
            te.end = reader.coords()?;
            te.color[0] = reader.u8()?;
            te.count = i32::from(reader.i16()?);
            te.speed = f32::from(reader.i16()?);
            te.random = f32::from(reader.i16()?);
        }
        DYNAMIC_LIGHT => {
            te.origin = reader.coords()?;
            te.scale = f32::from(reader.u8()?) * 10.0;
            te.color = [reader.u8()?, reader.u8()?, reader.u8()?, 255];
            te.life = tenths(reader)?;
            te.speed = f32::from(reader.u8()?) * 10.0;
        }
        ENTITY_LIGHT => {
            te.start_entity = i32::from(reader.i16()?);
            te.origin = reader.coords()?;
            te.scale = reader.coord()?;
            te.color = [reader.u8()?, reader.u8()?, reader.u8()?, 255];
            te.life = tenths(reader)?;
            te.speed = reader.coord()?;
        }
        TEXT_MESSAGE => te.text = Some(read_text_message(reader)?),
        LINE | BOX => {
            te.origin = reader.coords()?;
            te.end = reader.coords()?;
            te.life = f32::from(reader.i16()?) * 0.1;
            te.color = [reader.u8()?, reader.u8()?, reader.u8()?, 255];
        }
        LARGE_FUNNEL => {
            te.origin = reader.coords()?;
            te.model = i32::from(reader.i16()?);
            te.flags = i32::from(reader.i16()?);
        }
        BLOOD_STREAM | BLOOD => {
            te.origin = reader.coords()?;
            te.end = reader.coords()?;
            te.color[0] = reader.u8()?;
            te.count = i32::from(reader.u8()?);
        }
        FIZZ => {
            te.start_entity = i32::from(reader.i16()?);
            te.model = i32::from(reader.i16()?);
            te.scale = f32::from(reader.u8()?);
        }
        MODEL => {
            te.origin = reader.coords()?;
            te.end = reader.coords()?;
            te.angles[1] = reader.angle8()?;
            te.model = i32::from(reader.i16()?);
            te.flags = i32::from(reader.u8()?);
            te.life = tenths(reader)?;
        }
        EXPLODE_MODEL => {
            te.origin = reader.coords()?;
            te.speed = reader.coord()?;
            te.model = i32::from(reader.i16()?);
            te.count = i32::from(reader.i16()?);
            te.life = tenths(reader)?;
        }
        BREAK_MODEL => {
            te.origin = reader.coords()?;
            te.end = reader.coords()?;
            te.angles = reader.coords()?;
            te.random = f32::from(reader.u8()?) * 10.0;
            te.model = i32::from(reader.i16()?);
            te.count = i32::from(reader.u8()?);
            te.life = tenths(reader)?;
            te.flags = i32::from(reader.u8()?);
        }
        GUNSHOT_DECAL => {
            te.origin = reader.coords()?;
            te.start_entity = i32::from(reader.i16()?);
            te.decal = i32::from(reader.u8()?);
        }
        SPRAY | SPRITE_SPRAY => {
            te.origin = reader.coords()?;
            te.end = reader.coords()?;
            te.model = i32::from(reader.i16()?);
            te.count = i32::from(reader.u8()?);
            te.speed = f32::from(reader.u8()?);
            te.random = f32::from(reader.u8()?);
            if te.kind == SPRAY {
                te.flags = i32::from(reader.u8()?);
            }
        }
        ARMOR_RICOCHET => {
            te.origin = reader.coords()?;
            te.scale = tenths(reader)?;
        }
        PLAYER_DECAL => {
            te.color[0] = reader.u8()?;
            te.origin = reader.coords()?;
            te.start_entity = i32::from(reader.i16()?);
            te.decal = i32::from(reader.u8()?);
        }
        BUBBLES | BUBBLE_TRAIL => {
            te.origin = reader.coords()?;
            te.end = reader.coords()?;
            te.scale = reader.coord()?;
            te.model = i32::from(reader.i16()?);
            te.count = i32::from(reader.u8()?);
            te.speed = reader.coord()?;
        }
        BLOOD_SPRITE => {
            te.origin = reader.coords()?;
            te.model = i32::from(reader.i16()?);
            te.secondary_model = i32::from(reader.i16()?);
            te.color[0] = reader.u8()?;
            te.scale = f32::from(reader.u8()?);
        }
        PROJECTILE => {
            te.origin = reader.coords()?;
            te.end = reader.coords()?;
            te.model = i32::from(reader.i16()?);
            te.life = f32::from(reader.u8()?);
            te.start_entity = i32::from(reader.u8()?);
        }
        PLAYER_SPRITES => {
            te.start_entity = i32::from(reader.i16()?);
            te.model = i32::from(reader.i16()?);
            te.count = i32::from(reader.u8()?);
            te.random = f32::from(reader.u8()?);
        }
        PARTICLE_BURST => {
            te.origin = reader.coords()?;
            te.scale = f32::from(reader.i16()?);
            te.color[0] = reader.u8()?;
            te.life = tenths(reader)?;
        }
        FIRE_FIELD => {
            te.origin = reader.coords()?;
            te.scale = f32::from(reader.i16()?);
            te.model = i32::from(reader.i16()?);
            te.count = i32::from(reader.u8()?);
            te.flags = i32::from(reader.u8()?);
            te.life = tenths(reader)?;
        }
        PLAYER_ATTACHMENT => {
            te.start_entity = i32::from(reader.u8()?);
            te.scale = reader.coord()?;
            te.model = i32::from(reader.i16()?);
            te.life = f32::from(reader.i16()?) * 0.1;
        }
        KILL_PLAYER_ATTACHMENTS => te.start_entity = i32::from(reader.u8()?),
        MULTI_GUNSHOT => {
            te.origin = reader.coords()?;
            te.end = reader.coords()?.map(|value| value * 0.1);
            te.angles = [reader.coord()? * 0.01, reader.coord()? * 0.01, 0.0];
            te.count = i32::from(reader.u8()?);
            te.decal = i32::from(reader.u8()?);
        }
        USER_TRACER => {
            te.origin = reader.coords()?;
            te.end = reader.coords()?;
            te.life = tenths(reader)?;
            te.color[0] = reader.u8()?;
            te.scale = tenths(reader)?;
        }
        // Obsolete kinds the engine accepts without parameters.
        BEAM | BEAM_HOSE => {}
        other => return Err(ProtocolError::UnknownTempEntity(other)),
    }

    Ok(te)
}

/// The parameters beams share after where they start and end.
fn read_beam_look(
    reader: &mut BitReader,
    te: &mut TempEntity,
    width_scale: f32,
) -> Result<(), ProtocolError> {
    te.model = i32::from(reader.i16()?);
    te.start_frame = i32::from(reader.u8()?);
    te.frame_rate = tenths(reader)?;
    te.life = tenths(reader)?;
    te.width = f32::from(reader.u8()?) * width_scale;
    te.noise = f32::from(reader.u8()?) * 0.01;
    te.color = rgba(reader)?;
    te.speed = tenths(reader)?;
    Ok(())
}

fn read_text_message(reader: &mut BitReader) -> Result<TextMessage, ProtocolError> {
    let channel = reader.u8()?;
    let position = [
        f32::from(reader.i16()?) / 8192.0,
        f32::from(reader.i16()?) / 8192.0,
    ];
    let effect = reader.u8()?;
    let color = rgba(reader)?;
    let highlight = rgba(reader)?;
    let seconds = |reader: &mut BitReader| -> Result<f32, ProtocolError> {
        Ok(f32::from(reader.u16()?) / 256.0)
    };
    let fade_in = seconds(reader)?;
    let fade_out = seconds(reader)?;
    let hold = seconds(reader)?;
    // Effect 2 writes the text out letter by letter.
    let effect_time = if effect == 2 { seconds(reader)? } else { 0.0 };

    Ok(TextMessage {
        channel,
        position,
        effect,
        color,
        highlight,
        fade_in,
        fade_out,
        hold,
        effect_time,
        text: reader.string()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blood_sprite_carries_separate_spray_and_drop_models() {
        let mut reader =
            BitReader::new(&[kind::BLOOD_SPRITE, 0, 0, 0, 0, 0, 0, 30, 0, 31, 0, 247, 8]);
        let effect = read(&mut reader).unwrap();
        assert_eq!(
            (effect.model, effect.secondary_model, effect.decal),
            (30, 31, 0)
        );
        assert_eq!((effect.color[0], effect.scale), (247, 8.0));
    }
}
