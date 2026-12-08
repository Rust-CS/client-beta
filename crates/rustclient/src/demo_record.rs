//! GoldSrc demo protocol 5 recording (`CL_WriteDemoMessage` subset).

use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

const MAGIC: &[u8; 8] = b"HLDEMO\0\0";
const DEMO_PROTOCOL: i32 = 5;
const PATH_SIZE: usize = 260;
const DESCRIPTION_SIZE: usize = 64;
const DEMO_INFO_SIZE: usize = 436;
const SEQUENCE_INFO_SIZE: usize = 28;

/// Open recorder writing a single Normal segment of network messages.
pub struct DemoRecorder {
    file: File,
    map_name: String,
    game_dir: String,
    net_protocol: i32,
    start: std::time::Instant,
    frame: i32,
    segment_offset: u64,
    frames: i32,
}

impl DemoRecorder {
    pub fn start(
        path: &Path,
        map_name: &str,
        game_dir: &str,
        net_protocol: i32,
    ) -> io::Result<Self> {
        let mut file = File::create(path)?;
        // Header; directory offset filled on finish.
        file.write_all(MAGIC)?;
        write_i32(&mut file, DEMO_PROTOCOL)?;
        write_i32(&mut file, net_protocol)?;
        write_path(&mut file, map_name)?;
        write_path(&mut file, game_dir)?;
        write_u32(&mut file, 0)?; // map CRC unknown at start
        write_i32(&mut file, 0)?; // directory offset placeholder
        // Pad header to 544 bytes.
        let written = 8 + 4 + 4 + PATH_SIZE + PATH_SIZE + 4 + 4;
        file.write_all(&vec![0; 544 - written])?;
        let segment_offset = 544u64;
        Ok(Self {
            file,
            map_name: map_name.to_owned(),
            game_dir: game_dir.to_owned(),
            net_protocol,
            start: std::time::Instant::now(),
            frame: 0,
            segment_offset,
            frames: 0,
        })
    }

    /// Append one network message frame with a minimal `demo_info_t`.
    pub fn write_message(
        &mut self,
        view_origin: [f32; 3],
        view_angles: [f32; 3],
        incoming_sequence: i32,
        message: &[u8],
    ) -> io::Result<()> {
        let time = self.start.elapsed().as_secs_f32();
        self.frame += 1;
        self.frames += 1;
        // Frame type 1 = normal network message.
        self.file.write_all(&[1])?;
        write_f32(&mut self.file, time)?;
        write_i32(&mut self.file, self.frame)?;
        let mut info = vec![0u8; DEMO_INFO_SIZE];
        // timestamp, view_origin, view_angles at the head of demo_info_t.
        info[0..4].copy_from_slice(&time.to_le_bytes());
        for (i, value) in view_origin.iter().chain(view_angles.iter()).enumerate() {
            let at = 4 + i * 4;
            info[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        self.file.write_all(&info)?;
        write_i32(&mut self.file, incoming_sequence)?;
        self.file.write_all(&[0u8; SEQUENCE_INFO_SIZE - 4])?;
        write_i32(&mut self.file, message.len() as i32)?;
        self.file.write_all(message)?;
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<()> {
        // End-of-segment marker.
        self.file.write_all(&[5])?; // NextSection
        write_f32(&mut self.file, self.start.elapsed().as_secs_f32())?;
        write_i32(&mut self.file, self.frame + 1)?;
        let directory = self.file.metadata()?.len();
        // Directory: 1 entry.
        write_i32(&mut self.file, 1)?;
        write_i32(&mut self.file, 1)?; // Normal
        write_path_n(&mut self.file, "Normal", DESCRIPTION_SIZE)?;
        write_i32(&mut self.file, 0)?; // flags
        write_i32(&mut self.file, -1)?; // cd track
        write_f32(&mut self.file, self.start.elapsed().as_secs_f32())?;
        write_i32(&mut self.file, self.frames)?;
        write_i32(&mut self.file, self.segment_offset as i32)?;
        write_i32(&mut self.file, (directory - self.segment_offset) as i32)?;
        // Patch directory offset in header.
        use std::io::{Seek, SeekFrom};
        self.file.seek(SeekFrom::Start(
            (8 + 4 + 4 + PATH_SIZE + PATH_SIZE + 4) as u64,
        ))?;
        write_i32(&mut self.file, directory as i32)?;
        let _ = (self.map_name, self.game_dir, self.net_protocol);
        Ok(())
    }
}

fn write_i32(out: &mut impl Write, value: i32) -> io::Result<()> {
    out.write_all(&value.to_le_bytes())
}

fn write_u32(out: &mut impl Write, value: u32) -> io::Result<()> {
    out.write_all(&value.to_le_bytes())
}

fn write_f32(out: &mut impl Write, value: f32) -> io::Result<()> {
    out.write_all(&value.to_le_bytes())
}

fn write_path(out: &mut impl Write, value: &str) -> io::Result<()> {
    write_path_n(out, value, PATH_SIZE)
}

fn write_path_n(out: &mut impl Write, value: &str, size: usize) -> io::Result<()> {
    let mut buf = vec![0u8; size];
    let bytes = value.as_bytes();
    let len = bytes.len().min(size.saturating_sub(1));
    buf[..len].copy_from_slice(&bytes[..len]);
    out.write_all(&buf)
}
