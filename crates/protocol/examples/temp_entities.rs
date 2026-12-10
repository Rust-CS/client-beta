//! Counts the temp entities of the given demos by kind.

use std::collections::BTreeMap;

use demo::FrameData;
use protocol::client::{Client, Event};

fn main() {
    let mut counts: BTreeMap<u8, usize> = BTreeMap::new();
    let mut events: BTreeMap<u16, usize> = BTreeMap::new();
    for path in std::env::args().skip(1) {
        let Ok(demo) = demo::parse(&std::fs::read(&path).expect("demo file")) else {
            continue;
        };
        let mut client = Client::default();
        for frame in demo.segments.iter().flat_map(|segment| &segment.frames) {
            let FrameData::Message {
                incoming_sequence,
                message,
                ..
            } = &frame.data
            else {
                continue;
            };
            let Ok(read) = client.read_message(message, *incoming_sequence) else {
                break;
            };
            for event in read {
                match event {
                    Event::TempEntity(te) => *counts.entry(te.kind).or_default() += 1,
                    Event::PlaybackEvent { index, .. } | Event::ReliableEvent { index, .. } => {
                        *events.entry(index).or_default() += 1
                    }
                    _ => {}
                }
            }
        }
    }
    let mut sorted: Vec<_> = counts.into_iter().collect();
    sorted.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
    println!("temp entities by kind: {sorted:?}");
    println!("playback events by index: {events:?}");
}
