//! GoldSrc studio models (`.mdl`, version 10): skeleton, animations,
//! meshes and textures, read into owned structures.
//!
//! A model may keep its textures in a companion `<name>T.mdl` and some of
//! its animations in `<name>01.mdl`, `<name>02.mdl` and so on. Ask
//! [`companions`] which ones a file needs, then hand them to [`parse`].

use std::fmt;

mod animation;
mod mesh;
pub mod pose;
mod reader;

pub use animation::Animation;
pub use mesh::{Mesh, MeshVertex, SubModel};

use reader::Reader;

const STUDIO_ID: &[u8; 4] = b"IDST";
const SEQUENCE_GROUP_ID: &[u8; 4] = b"IDSQ";
const STUDIO_VERSION: i32 = 10;
const HEADER_SIZE: usize = 244;
const BONE_SIZE: usize = 112;
const CONTROLLER_SIZE: usize = 24;
const SEQUENCE_SIZE: usize = 176;
const BODY_PART_SIZE: usize = 76;
const TEXTURE_SIZE: usize = 80;
const ATTACHMENT_SIZE: usize = 88;
const PALETTE_SIZE: usize = 256 * 3;

/// `MAXSTUDIOBONES`: the most bones a model may have.
pub const MAX_BONES: usize = 128;

/// Channels of a bone: position X, Y, Z, then rotation X, Y, Z in radians.
pub const BONE_CHANNELS: usize = 6;

/// Texture flags.
pub mod texture_flags {
    pub const FLAT_SHADE: u32 = 0x0001;
    pub const CHROME: u32 = 0x0002;
    pub const FULL_BRIGHT: u32 = 0x0004;
    pub const NO_MIPS: u32 = 0x0008;
    pub const ALPHA: u32 = 0x0010;
    pub const ADDITIVE: u32 = 0x0020;
    pub const MASKED: u32 = 0x0040;
}

/// Sequence flag: the animation wraps around instead of holding its last
/// frame.
pub const SEQUENCE_LOOPING: i32 = 0x0001;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StudioError {
    TooShort,
    BadId,
    BadVersion(i32),
    /// A table or record points past the end of its file.
    OutOfBounds(&'static str),
    /// A count that cannot be right, such as a negative one.
    BadCount(&'static str),
    MissingTextures,
    MissingSequenceGroup(usize),
    BadAnimation {
        sequence: usize,
        blend: usize,
        bone: usize,
    },
    BadMesh {
        body_part: usize,
        model: usize,
        mesh: usize,
    },
}

impl fmt::Display for StudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StudioError::TooShort => write!(f, "file is shorter than a studio header"),
            StudioError::BadId => write!(f, "not a studio model"),
            StudioError::BadVersion(v) => {
                write!(f, "studio version {v}, expected {STUDIO_VERSION}")
            }
            StudioError::OutOfBounds(what) => write!(f, "{what} points past the end of the file"),
            StudioError::BadCount(what) => write!(f, "{what} has an impossible count"),
            StudioError::MissingTextures => write!(f, "the texture file is missing"),
            StudioError::MissingSequenceGroup(group) => {
                write!(f, "sequence group file {group} is missing")
            }
            StudioError::BadAnimation {
                sequence,
                blend,
                bone,
            } => write!(
                f,
                "sequence {sequence} blend {blend} bone {bone}: animation data runs out"
            ),
            StudioError::BadMesh {
                body_part,
                model,
                mesh,
            } => write!(
                f,
                "body part {body_part} model {model} mesh {mesh}: bad triangle commands"
            ),
        }
    }
}

impl std::error::Error for StudioError {}

/// What else a model file needs to be complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Companions {
    /// The textures live in `<name>T.mdl`.
    pub texture_file: bool,
    /// Sequence groups 1.. live in `<name>01.mdl` and on; group 0 is the
    /// model file itself.
    pub sequence_groups: usize,
}

pub fn companions(data: &[u8]) -> Result<Companions, StudioError> {
    let reader = header_reader(data, STUDIO_ID)?;

    Ok(Companions {
        texture_file: reader.i32(180)? == 0,
        sequence_groups: reader.count(172, "sequence groups")?.saturating_sub(1),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bone {
    pub name: String,
    /// `None` for a root bone.
    pub parent: Option<usize>,
    /// The controller that adds to each channel, if any.
    pub controllers: [Option<usize>; BONE_CHANNELS],
    /// Each channel's value when its animation stores nothing.
    pub value: [f32; BONE_CHANNELS],
    /// What one step of stored animation means in each channel.
    pub scale: [f32; BONE_CHANNELS],
}

#[derive(Debug, Clone, PartialEq)]
pub struct BoneController {
    pub bone: Option<usize>,
    /// Which channel it drives, in the low bits, with `STUDIO_RLOOP` on top.
    pub kind: i32,
    pub start: f32,
    pub end: f32,
    pub rest: i32,
    /// 0..=3 are set by the game, 4 is the mouth.
    pub index: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sequence {
    pub label: String,
    pub fps: f32,
    pub flags: i32,
    pub activity: i32,
    pub activity_weight: i32,
    pub frame_count: usize,
    pub motion_type: i32,
    pub motion_bone: usize,
    pub linear_movement: [f32; 3],
    pub bbox: [[f32; 3]; 2],
    /// One pose track per blend; most sequences have one.
    pub blends: Vec<Animation>,
    pub blend_type: [i32; 2],
    pub blend_start: [f32; 2],
    pub blend_end: [f32; 2],
    pub next_sequence: i32,
    /// Things the game does as the sequence passes frames, such as
    /// muzzle flashes and sounds.
    pub events: Vec<SequenceEvent>,
}

/// `mstudioevent_t`.
#[derive(Debug, Clone, PartialEq)]
pub struct SequenceEvent {
    pub frame: i32,
    /// 5001 and on are client effects, below 5000 the game's.
    pub event: i32,
    /// The event's text, such as a sound or a muzzle flash kind.
    pub options: String,
}

const EVENT_SIZE: usize = 76;

impl Sequence {
    pub fn is_looping(&self) -> bool {
        self.flags & SEQUENCE_LOOPING != 0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BodyPart {
    pub name: String,
    /// The body value's place value for this part: the part shows model
    /// `body / base % models.len()`.
    pub base: i32,
    pub models: Vec<SubModel>,
}

impl BodyPart {
    pub fn model_for(&self, body: i32) -> Option<&SubModel> {
        let count = self.models.len() as i32;
        if count == 0 || self.base == 0 {
            return self.models.first();
        }

        self.models
            .get(usize::try_from(body / self.base % count).ok()?)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Attachment {
    pub name: String,
    pub bone: usize,
    pub origin: [f32; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Texture {
    pub name: String,
    pub flags: u32,
    pub width: u32,
    pub height: u32,
    /// Palette indices, row by row.
    pub pixels: Vec<u8>,
    pub palette: [[u8; 3]; 256],
}

#[derive(Debug, Clone, PartialEq)]
pub struct StudioModel {
    pub name: String,
    pub eye_position: [f32; 3],
    /// The movement hull.
    pub hull: [[f32; 3]; 2],
    /// The clipping box.
    pub bbox: [[f32; 3]; 2],
    pub flags: i32,
    pub bones: Vec<Bone>,
    pub controllers: Vec<BoneController>,
    pub sequences: Vec<Sequence>,
    pub body_parts: Vec<BodyPart>,
    pub attachments: Vec<Attachment>,
    pub textures: Vec<Texture>,
    /// Per skin family, the texture each skin reference shows.
    pub skins: Vec<Vec<usize>>,
}

impl StudioModel {
    /// Bounds used by the GoldSrc file consistency check. It measures
    /// untransformed vertices and includes the centered range of local
    /// bone translations for each sequence.
    pub fn consistency_bounds(&self) -> [[f32; 3]; 2] {
        let mut bounds = None;
        for point in self
            .body_parts
            .iter()
            .flat_map(|part| &part.models)
            .flat_map(|model| &model.vertices)
        {
            include_point(&mut bounds, *point);
        }
        for sequence in &self.sequences {
            let Some(track) = sequence.blends.first() else {
                continue;
            };
            let mut motion = None;
            for bone in &self.bones {
                for frame in 0..sequence.frame_count {
                    // The consistency calculation samples the first bone's
                    // track with each bone's default translation and scale.
                    let point = std::array::from_fn(|axis| {
                        let offset =
                            f64::from(track.raw(0, axis, frame)) * f64::from(bone.scale[axis]);
                        (f64::from(bone.value[axis]) + offset) as f32
                    });
                    include_point(&mut motion, point);
                }
            }
            if let Some([low, high]) = motion {
                let extent: [f32; 3] = std::array::from_fn(|axis| (high[axis] - low[axis]) * 0.5);
                include_point(&mut bounds, extent.map(|value| -value));
                include_point(&mut bounds, extent);
            }
        }
        bounds.unwrap_or_default()
    }

    /// The texture a mesh shows in `skin`; out-of-range skins fall back to
    /// the first family, as the engine does.
    pub fn texture(&self, skin: i32, skin_ref: usize) -> Option<&Texture> {
        let family = usize::try_from(skin)
            .ok()
            .filter(|&family| family < self.skins.len())
            .unwrap_or(0);

        self.textures.get(*self.skins.get(family)?.get(skin_ref)?)
    }

    /// How many models the body parts can combine into.
    pub fn body_variations(&self) -> usize {
        self.body_parts
            .iter()
            .map(|part| part.models.len().max(1))
            .product()
    }
}

fn include_point(bounds: &mut Option<[[f32; 3]; 2]>, point: [f32; 3]) {
    let [low, high] = bounds.get_or_insert([point, point]);
    for (axis, value) in point.into_iter().enumerate() {
        low[axis] = low[axis].min(value);
        high[axis] = high[axis].max(value);
    }
}

/// Parses a model with its companions: `textures` when
/// [`Companions::texture_file`] is set, and the data of sequence groups
/// 1.. in order.
pub fn parse(
    data: &[u8],
    textures: Option<&[u8]>,
    sequence_groups: &[&[u8]],
) -> Result<StudioModel, StudioError> {
    let reader = header_reader(data, STUDIO_ID)?;
    let bones = read_bones(&reader)?;
    let groups: Vec<Reader> = std::iter::once(Ok(reader))
        .chain(
            sequence_groups
                .iter()
                .map(|group| header_reader(group, SEQUENCE_GROUP_ID)),
        )
        .collect::<Result<_, _>>()?;

    let texture_reader = if reader.i32(180)? == 0 {
        header_reader(textures.ok_or(StudioError::MissingTextures)?, STUDIO_ID)?
    } else {
        reader
    };
    let (textures, skins) = read_textures(&texture_reader)?;
    if bones.len() > MAX_BONES {
        return Err(StudioError::BadCount("bones"));
    }
    let body_parts = read_body_parts(&reader)?;
    for (part_index, part) in body_parts.iter().enumerate() {
        for (model_index, model) in part.models.iter().enumerate() {
            let bound =
                |bones_of: &[u8]| bones_of.iter().all(|&bone| usize::from(bone) < bones.len());
            if !bound(&model.vertex_bones) || !bound(&model.normal_bones) {
                return Err(StudioError::BadMesh {
                    body_part: part_index,
                    model: model_index,
                    mesh: 0,
                });
            }
        }
    }

    Ok(StudioModel {
        name: reader.name(8, 64)?,
        eye_position: reader.vec3(76)?,
        hull: [reader.vec3(88)?, reader.vec3(100)?],
        bbox: [reader.vec3(112)?, reader.vec3(124)?],
        flags: reader.i32(136)?,
        controllers: read_controllers(&reader)?,
        sequences: read_sequences(&reader, &groups, bones.len())?,
        body_parts,
        attachments: read_attachments(&reader)?,
        bones,
        textures,
        skins,
    })
}

fn header_reader<'a>(data: &'a [u8], id: &[u8; 4]) -> Result<Reader<'a>, StudioError> {
    let reader = Reader::new(data);
    if data.len() < 12 {
        return Err(StudioError::TooShort);
    }
    if &data[..4] != id {
        return Err(StudioError::BadId);
    }
    let version = reader.i32(4)?;
    if version != STUDIO_VERSION {
        return Err(StudioError::BadVersion(version));
    }
    if id == STUDIO_ID && data.len() < HEADER_SIZE {
        return Err(StudioError::TooShort);
    }

    Ok(reader)
}

fn read_bones(reader: &Reader) -> Result<Vec<Bone>, StudioError> {
    let (count, at) = reader.table(140, BONE_SIZE, "bones")?;

    (0..count)
        .map(|index| {
            let base = at + index * BONE_SIZE;
            let parent = reader.i32(base + 32)?;
            let parent = match usize::try_from(parent) {
                Ok(parent) if parent < index => Some(parent),
                // Bones are stored parents first, which the pose relies on.
                Ok(_) => return Err(StudioError::BadCount("bone parent")),
                Err(_) => None,
            };

            Ok(Bone {
                name: reader.name(base, 32)?,
                parent,
                controllers: std::array::from_fn(|channel| {
                    reader
                        .i32(base + 40 + channel * 4)
                        .ok()
                        .and_then(|controller| usize::try_from(controller).ok())
                }),
                value: reader.f32s(base + 64)?,
                scale: reader.f32s(base + 88)?,
            })
        })
        .collect()
}

fn read_controllers(reader: &Reader) -> Result<Vec<BoneController>, StudioError> {
    let (count, at) = reader.table(148, CONTROLLER_SIZE, "bone controllers")?;

    (0..count)
        .map(|index| {
            let base = at + index * CONTROLLER_SIZE;
            Ok(BoneController {
                bone: usize::try_from(reader.i32(base)?).ok(),
                kind: reader.i32(base + 4)?,
                start: reader.f32(base + 8)?,
                end: reader.f32(base + 12)?,
                rest: reader.i32(base + 16)?,
                index: reader.i32(base + 20)?,
            })
        })
        .collect()
}

fn read_sequences(
    reader: &Reader,
    groups: &[Reader],
    bone_count: usize,
) -> Result<Vec<Sequence>, StudioError> {
    let (count, at) = reader.table(164, SEQUENCE_SIZE, "sequences")?;

    (0..count)
        .map(|index| {
            let base = at + index * SEQUENCE_SIZE;
            let frame_count = reader.count(base + 56, "sequence frames")?;
            let blend_count = reader.count(base + 120, "sequence blends")?;
            let group = reader.count(base + 156, "sequence group")?;
            let group_reader = groups
                .get(group)
                .ok_or(StudioError::MissingSequenceGroup(group))?;
            let anim_at = reader.count(base + 124, "animation offset")?;

            let blends = (0..blend_count)
                .map(|blend| {
                    let track = anim_at + blend * bone_count * animation::BONE_ANIM_SIZE;
                    Animation::decode(group_reader, track, bone_count, frame_count).map_err(
                        |bone| StudioError::BadAnimation {
                            sequence: index,
                            blend,
                            bone,
                        },
                    )
                })
                .collect::<Result<_, _>>()?;

            let (event_count, events_at) =
                reader.table(base + 48, EVENT_SIZE, "sequence events")?;
            let events = (0..event_count)
                .map(|event| {
                    let at = events_at + event * EVENT_SIZE;
                    Ok(SequenceEvent {
                        frame: reader.i32(at)?,
                        event: reader.i32(at + 4)?,
                        options: reader.name(at + 12, 64)?,
                    })
                })
                .collect::<Result<_, StudioError>>()?;

            Ok(Sequence {
                label: reader.name(base, 32)?,
                fps: reader.f32(base + 32)?,
                flags: reader.i32(base + 36)?,
                activity: reader.i32(base + 40)?,
                activity_weight: reader.i32(base + 44)?,
                frame_count,
                motion_type: reader.i32(base + 68)?,
                motion_bone: reader.count(base + 72, "motion bone")?,
                linear_movement: reader.vec3(base + 76)?,
                bbox: [reader.vec3(base + 96)?, reader.vec3(base + 108)?],
                blends,
                blend_type: [reader.i32(base + 128)?, reader.i32(base + 132)?],
                blend_start: [reader.f32(base + 136)?, reader.f32(base + 140)?],
                blend_end: [reader.f32(base + 144)?, reader.f32(base + 148)?],
                next_sequence: reader.i32(base + 172)?,
                events,
            })
        })
        .collect()
}

fn read_body_parts(reader: &Reader) -> Result<Vec<BodyPart>, StudioError> {
    let (count, at) = reader.table(204, BODY_PART_SIZE, "body parts")?;

    (0..count)
        .map(|part| {
            let base = at + part * BODY_PART_SIZE;
            let model_count = reader.count(base + 64, "body part models")?;
            let models_at = reader.count(base + 72, "body part models")?;

            Ok(BodyPart {
                name: reader.name(base, 64)?,
                base: reader.i32(base + 68)?,
                models: (0..model_count)
                    .map(|model| {
                        SubModel::read(reader, models_at + model * mesh::MODEL_SIZE).map_err(
                            |problem| match problem {
                                mesh::Problem::Read(error) => error,
                                mesh::Problem::Mesh(mesh) => StudioError::BadMesh {
                                    body_part: part,
                                    model,
                                    mesh,
                                },
                            },
                        )
                    })
                    .collect::<Result<_, _>>()?,
            })
        })
        .collect()
}

fn read_attachments(reader: &Reader) -> Result<Vec<Attachment>, StudioError> {
    let (count, at) = reader.table(212, ATTACHMENT_SIZE, "attachments")?;

    (0..count)
        .map(|index| {
            let base = at + index * ATTACHMENT_SIZE;
            Ok(Attachment {
                name: reader.name(base, 32)?,
                bone: reader.count(base + 36, "attachment bone")?,
                origin: reader.vec3(base + 40)?,
            })
        })
        .collect()
}

fn read_textures(reader: &Reader) -> Result<(Vec<Texture>, Vec<Vec<usize>>), StudioError> {
    let (count, at) = reader.table(180, TEXTURE_SIZE, "textures")?;

    let textures = (0..count)
        .map(|index| {
            let base = at + index * TEXTURE_SIZE;
            let width = reader.count(base + 68, "texture width")?;
            let height = reader.count(base + 72, "texture height")?;
            let pixels_at = reader.count(base + 76, "texture pixels")?;
            let size = width * height;
            let pixels = reader.bytes(pixels_at, size, "texture pixels")?;
            let palette = reader.bytes(pixels_at + size, PALETTE_SIZE, "texture palette")?;

            Ok(Texture {
                name: reader.name(base, 64)?,
                flags: reader.i32(base + 64)? as u32,
                width: width as u32,
                height: height as u32,
                pixels: pixels.to_vec(),
                palette: std::array::from_fn(|i| {
                    [palette[i * 3], palette[i * 3 + 1], palette[i * 3 + 2]]
                }),
            })
        })
        .collect::<Result<Vec<_>, StudioError>>()?;

    let skin_refs = reader.count(192, "skin references")?;
    let families = reader.count(196, "skin families")?;
    let skins_at = reader.count(200, "skins")?;
    let skins = (0..families)
        .map(|family| {
            (0..skin_refs)
                .map(|skin_ref| {
                    let texture = reader.u16(skins_at + (family * skin_refs + skin_ref) * 2)?;
                    Ok(usize::from(texture))
                })
                .collect()
        })
        .collect::<Result<_, StudioError>>()?;

    Ok((textures, skins))
}
