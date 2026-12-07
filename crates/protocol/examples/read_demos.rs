//! Reads every server message of the given demos and reports where the
//! reading went wrong, if it did.

use std::collections::BTreeMap;

use demo::FrameData;
use protocol::client::{Client, Event};

fn main() {
    let mut failed = false;
    for path in std::env::args().skip(1) {
        let data = std::fs::read(&path).expect("demo file");
        let demo = match demo::parse(&data) {
            Ok(demo) => demo,
            Err(error) => {
                println!("{path}: {error}");
                continue;
            }
        };

        let mut client = Client::default();
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        let mut messages = 0;
        let mut error = None;
        'demo: for segment in &demo.segments {
            for frame in &segment.frames {
                let FrameData::Message {
                    incoming_sequence,
                    message,
                    ..
                } = &frame.data
                else {
                    continue;
                };
                messages += 1;
                match client.read_message(message, *incoming_sequence) {
                    Ok(events) => {
                        for event in events {
                            let name = match event {
                                Event::Sound(_) => "sound",
                                Event::TempEntity(_) => "temp entity",
                                Event::PlaybackEvent { .. } => "event",
                                Event::UserMessage { .. } => "user message",
                                Event::PacketEntities => "packet entities",
                                Event::ClientData => "client data",
                                _ => "other",
                            };
                            *counts.entry(name).or_default() += 1;
                        }
                    }
                    Err(reason) => {
                        error = Some(format!(
                            "message {messages} at {:.2}s: {reason}",
                            frame.time
                        ));
                        break 'demo;
                    }
                }
            }
        }

        let map = client
            .server
            .as_ref()
            .map_or("?", |server| server.map.as_str());
        let entities = client.entities().count();
        match error {
            Some(error) => {
                failed = true;
                println!("{path} ({map}): FAILED {error}");
            }
            None => println!(
                "{path} ({map}): {messages} messages, {entities} entities at the end, {counts:?}"
            ),
        }
    }
    if failed {
        std::process::exit(1);
    }
}
