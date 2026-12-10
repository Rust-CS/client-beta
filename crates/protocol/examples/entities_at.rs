//! Prints the entities a demo shows at a moment of its playback, with
//! where the recording player stood.

use demo::FrameData;
use protocol::client::Client;

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(path), Some(seconds)) = (args.next(), args.next()) else {
        eprintln!("usage: entities_at <demo> <seconds>");
        std::process::exit(2);
    };
    let seconds: f32 = seconds.parse().expect("seconds");

    let data = std::fs::read(&path).expect("demo file");
    let demo = demo::parse(&data).expect("demo");
    let mut client = Client::default();

    let frames = demo.segments.iter().flat_map(|segment| &segment.frames);
    for frame in frames {
        let FrameData::Message {
            info,
            incoming_sequence,
            message,
        } = &frame.data
        else {
            continue;
        };
        client
            .read_message(message, *incoming_sequence)
            .expect("message");

        if frame.time >= seconds {
            println!(
                "at {:.2}s: view {:.1?} angles {:.1?}, sim origin {:.1?}, player {}, view entity {}, spectator {}",
                frame.time,
                info.view_origin,
                info.view_angles,
                info.sim_origin,
                info.player_number,
                info.view_entity,
                info.spectator
            );
            break;
        }
    }

    for entity in client.entities() {
        let model = client.model_name(entity.model_index).unwrap_or("-");
        println!(
            "{:4} {:3} {:28} origin {:8.1?} angles {:6.1?} seq {:3} frame {:5.1} render {}/{}",
            entity.number,
            entity.model_index,
            model,
            entity.origin,
            entity.angles,
            entity.sequence,
            entity.frame,
            entity.render_mode,
            entity.render_amount,
        );
    }
}
