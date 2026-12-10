//! Prints the resource list of a demo.

use demo::FrameData;
use protocol::client::Client;

fn main() {
    let path = std::env::args().nth(1).expect("usage: resources <demo>");
    let demo = demo::parse(&std::fs::read(path).expect("demo file")).expect("demo");
    let mut client = Client::default();
    for frame in &demo.segments[0].frames {
        if let FrameData::Message {
            incoming_sequence,
            message,
            ..
        } = &frame.data
        {
            client
                .read_message(message, *incoming_sequence)
                .expect("message");
        }
    }
    for resource in &client.resources {
        println!(
            "{:?} {} {} {}",
            resource.kind, resource.index, resource.name, resource.size
        );
    }
}
