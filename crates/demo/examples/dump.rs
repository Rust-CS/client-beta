//! Prints the header, segments and frame statistics of each demo given.

use std::collections::BTreeMap;

use demo::FrameData;

fn main() {
    for path in std::env::args().skip(1) {
        let demo = match std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|data| demo::parse(&data).map_err(|e| e.to_string()))
        {
            Ok(demo) => demo,
            Err(error) => {
                println!("{path}: {error}");
                continue;
            }
        };
        let header = &demo.header;
        println!(
            "{path}: protocol {} map {} game {}",
            header.net_protocol, header.map_name, header.game_dir
        );
        for segment in &demo.segments {
            let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
            let mut bytes = 0;
            for frame in &segment.frames {
                let kind = match &frame.data {
                    FrameData::Message { message, .. } => {
                        bytes += message.len();
                        "message"
                    }
                    FrameData::StartTime => "start",
                    FrameData::ConsoleCommand(_) => "command",
                    FrameData::ClientData { .. } => "client data",
                    FrameData::NextSection => "end",
                    FrameData::Event { .. } => "event",
                    FrameData::WeaponAnim { .. } => "weapon anim",
                    FrameData::Sound { .. } => "sound",
                    FrameData::Payload(_) => "payload",
                };
                *kinds.entry(kind).or_default() += 1;
            }
            let last = segment.frames.last().map_or(0.0, |frame| frame.time);
            println!(
                "  {:?} {:?}: {} frames, {:.1} s, {} message bytes, {:?}",
                segment.kind,
                segment.description,
                segment.frames.len(),
                last,
                bytes,
                kinds
            );
        }
    }
}
