use std::fmt;

use crate::read_i32;
use crate::texture::{MipTexture, TextureProblem, name_from_bytes};

const MAGIC: &[u8; 4] = b"WAD3";
const HEADER_SIZE: usize = 12;
const ENTRY_SIZE: usize = 32;
const MIP_TEXTURE_TYPE: u8 = 0x43;
/// What the engine writes a player's logo as, though it is a texture too.
const LOGO_TYPE: u8 = 0x40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WadError {
    TooShort,
    BadMagic,
    DirectoryOutOfBounds,
    EntryOutOfBounds(String),
    Compressed(String),
    BadTexture {
        name: String,
        problem: TextureProblem,
    },
}

impl fmt::Display for WadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WadError::TooShort => write!(f, "file is shorter than a WAD header"),
            WadError::BadMagic => write!(f, "not a WAD3 file"),
            WadError::DirectoryOutOfBounds => {
                write!(f, "directory points past the end of the file")
            }
            WadError::EntryOutOfBounds(name) => write!(f, "{name} points past the end of the file"),
            WadError::Compressed(name) => write!(f, "{name} is compressed, which WAD3 never uses"),
            WadError::BadTexture { name, problem } => write!(f, "{name}: {problem}"),
        }
    }
}

impl std::error::Error for WadError {}

#[derive(Debug, Clone)]
struct Entry {
    name: String,
    offset: usize,
    size: usize,
    kind: u8,
    compression: u8,
}

/// A WAD3 texture archive that borrows the file bytes.
pub struct Wad<'a> {
    data: &'a [u8],
    entries: Vec<Entry>,
}

impl<'a> Wad<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self, WadError> {
        if data.len() < HEADER_SIZE {
            return Err(WadError::TooShort);
        }
        if &data[..4] != MAGIC {
            return Err(WadError::BadMagic);
        }

        let count =
            usize::try_from(read_i32(data, 4)).map_err(|_| WadError::DirectoryOutOfBounds)?;
        let start =
            usize::try_from(read_i32(data, 8)).map_err(|_| WadError::DirectoryOutOfBounds)?;
        let directory = count
            .checked_mul(ENTRY_SIZE)
            .and_then(|len| data.get(start..start.checked_add(len)?))
            .ok_or(WadError::DirectoryOutOfBounds)?;

        let entries = directory
            .as_chunks::<ENTRY_SIZE>()
            .0
            .iter()
            .map(|r| Entry {
                // A negative value turns into a huge one that the range
                // check in `texture` rejects.
                offset: read_i32(r, 0) as u32 as usize,
                size: read_i32(r, 4) as u32 as usize,
                kind: r[12],
                compression: r[13],
                name: name_from_bytes(&r[16..32]),
            })
            .collect();

        Ok(Wad { data, entries })
    }

    pub fn texture_names(&self) -> impl Iterator<Item = &str> {
        self.entries
            .iter()
            .filter(|entry| entry.kind == MIP_TEXTURE_TYPE)
            .map(|entry| entry.name.as_str())
    }

    /// Finds a texture by name, ignoring ASCII case as the engine does.
    /// `None` when the WAD does not have it.
    pub fn texture(&self, name: &str) -> Option<Result<MipTexture, WadError>> {
        let entry = self.entries.iter().find(|entry| {
            entry.kind == MIP_TEXTURE_TYPE && entry.name.eq_ignore_ascii_case(name)
        })?;

        Some(self.read_texture(entry))
    }

    /// The picture of a player's logo, in a WAD made by a game client.
    pub fn logo(&self) -> Option<Result<MipTexture, WadError>> {
        let entry = self
            .entries
            .iter()
            .find(|entry| matches!(entry.kind, LOGO_TYPE | MIP_TEXTURE_TYPE))?;

        Some(self.read_texture(entry))
    }

    fn read_texture(&self, entry: &Entry) -> Result<MipTexture, WadError> {
        if entry.compression != 0 {
            return Err(WadError::Compressed(entry.name.clone()));
        }

        let bytes = entry
            .offset
            .checked_add(entry.size)
            .and_then(|end| self.data.get(entry.offset..end))
            .ok_or_else(|| WadError::EntryOutOfBounds(entry.name.clone()))?;

        MipTexture::parse(bytes).map_err(|problem| WadError::BadTexture {
            name: entry.name.clone(),
            problem,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::texture::tests::texture_bytes;

    fn wad_with(textures: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut data = MAGIC.to_vec();
        data.extend_from_slice(&(textures.len() as i32).to_le_bytes());
        data.extend_from_slice(&0i32.to_le_bytes());

        let mut directory = Vec::new();
        for (name, bytes) in textures {
            let offset = data.len() as i32;
            data.extend_from_slice(bytes);

            directory.extend_from_slice(&offset.to_le_bytes());
            directory.extend_from_slice(&(bytes.len() as i32).to_le_bytes());
            directory.extend_from_slice(&(bytes.len() as i32).to_le_bytes());
            directory.extend_from_slice(&[MIP_TEXTURE_TYPE, 0, 0, 0]);
            let mut name_bytes = [0u8; 16];
            name_bytes[..name.len()].copy_from_slice(name.as_bytes());
            directory.extend_from_slice(&name_bytes);
        }

        let directory_at = data.len() as i32;
        data[8..12].copy_from_slice(&directory_at.to_le_bytes());
        data.extend_from_slice(&directory);
        data
    }

    #[test]
    fn finds_texture_ignoring_case() {
        let data = wad_with(&[("CRATE01", texture_bytes("CRATE01", 3))]);
        let wad = Wad::parse(&data).unwrap();

        let texture = wad.texture("crate01").unwrap().unwrap();

        assert_eq!(texture.name, "CRATE01");
        assert!(texture.pixels.is_some());
        assert!(wad.texture("missing").is_none());
    }

    #[test]
    fn reads_a_logo_that_is_no_texture_entry() {
        let mut data = wad_with(&[("tempdecal", texture_bytes("{LOGO", 3))]);
        let kind_at = data.len() - ENTRY_SIZE + 12;
        data[kind_at] = LOGO_TYPE;
        let wad = Wad::parse(&data).unwrap();

        assert_eq!(wad.texture_names().count(), 0);
        assert_eq!(wad.logo().unwrap().unwrap().name, "{LOGO");
    }

    #[test]
    fn rejects_other_magic() {
        let mut data = wad_with(&[]);
        data[3] = b'2';

        assert_eq!(Wad::parse(&data).err(), Some(WadError::BadMagic));
    }

    #[test]
    fn rejects_directory_past_end() {
        let mut data = wad_with(&[]);
        data[4..8].copy_from_slice(&5i32.to_le_bytes());

        assert_eq!(
            Wad::parse(&data).err(),
            Some(WadError::DirectoryOutOfBounds)
        );
    }

    #[test]
    fn reports_entry_past_end() {
        let mut data = wad_with(&[("WALL", texture_bytes("WALL", 0))]);
        let size_at = data.len() - ENTRY_SIZE + 4;
        data[size_at..size_at + 4].copy_from_slice(&100_000i32.to_le_bytes());

        let wad = Wad::parse(&data).unwrap();

        assert_eq!(
            wad.texture("wall"),
            Some(Err(WadError::EntryOutOfBounds("WALL".into())))
        );
    }
}
