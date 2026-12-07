//! Prints one entity's origin and animation time in every packet of a
//! stretch of a demo.

use demo::FrameData;
use protocol::client::{Client, Event};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [path, number, from, to] = &args[..] else {
        eprintln!("usage: entity_trace <demo> <entity> <from seconds> <to seconds>");
        std::process::exit(2);
    };
    let number: u16 = number.parse().expect("entity");
    let (from, to): (f32, f32) = (from.parse().expect("from"), to.parse().expect("to"));

    let demo = demo::parse(&std::fs::read(path).expect("demo file")).expect("demo");
    let mut client = Client::default();
    let mut server_time = 0.0;
    for frame in demo.segments.iter().flat_map(|segment| &segment.frames) {
        let FrameData::Message {
            incoming_sequence,
            message,
            ..
        } = &frame.data
        else {
            continue;
        };
        let events = client
            .read_message(message, *incoming_sequence)
            .expect("message");
        for event in events {
            match event {
                Event::Time(time) => server_time = time,
                Event::PacketEntities if (from..to).contains(&frame.time) => {
                    if let Some(entity) = client.entities().find(|entity| entity.number == number) {
                        println!(
                            "{:.3} server {:.3} anim {:.3} origin {:.1?} move {}",
                            frame.time,
                            server_time,
                            entity.anim_time,
                            entity.origin,
                            entity.move_type
                        );
                    }
                }
                _ => {}
            }
        }
    }
}
