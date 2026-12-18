//! `rcon`: a command for a server's console over connectionless packets.

use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::sync::mpsc::Sender;
use std::time::Duration;

const HEADER: [u8; 4] = [0xff; 4];

/// Sends `command` in the background; the answer comes to `lines`.
pub fn send(address: SocketAddr, password: String, command: String, lines: Sender<String>) {
    std::thread::spawn(move || {
        if let Err(error) = run(address, &password, &command, &lines) {
            let _ = lines.send(format!("rcon: {error}"));
        }
    });
}

fn run(
    address: SocketAddr,
    password: &str,
    command: &str,
    lines: &Sender<String>,
) -> io::Result<()> {
    let socket = UdpSocket::bind(if address.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    })?;
    socket.connect(address)?;
    socket.set_read_timeout(Some(Duration::from_secs(3)))?;
    socket.send(&packet("challenge rcon\n"))?;
    let mut buffer = [0; 4096];
    let size = socket.recv(&mut buffer)?;
    let challenge = challenge(&buffer[..size])
        .ok_or_else(|| io::Error::other("the server gave no challenge"))?;
    socket.send(&packet(&format!(
        "rcon {challenge} \"{password}\" {command}\n"
    )))?;
    // A long answer comes in several packets; the first may take a while.
    while let Ok(size) = socket.recv(&mut buffer) {
        if let Some(text) = reply(&buffer[..size]) {
            for line in text.lines() {
                let _ = lines.send(line.to_owned());
            }
        }
        socket.set_read_timeout(Some(Duration::from_millis(300)))?;
    }
    Ok(())
}

fn packet(text: &str) -> Vec<u8> {
    let mut packet = HEADER.to_vec();
    packet.extend_from_slice(text.as_bytes());
    packet
}

fn challenge(data: &[u8]) -> Option<u32> {
    let text = String::from_utf8_lossy(data.strip_prefix(&HEADER)?);
    text.strip_prefix("challenge rcon ")?
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

/// The text of a print packet, `l` and the line.
fn reply(data: &[u8]) -> Option<String> {
    let text = data.strip_prefix(&HEADER)?.strip_prefix(b"l")?;
    let text = text.split(|&byte| byte == 0).next()?;
    Some(String::from_utf8_lossy(text).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_challenge_and_the_answer() {
        assert_eq!(
            challenge(b"\xff\xff\xff\xffchallenge rcon 123456\n\0"),
            Some(123_456)
        );
        assert_eq!(
            reply(b"\xff\xff\xff\xfflBad rcon_password.\n\0\0").unwrap(),
            "Bad rcon_password.\n"
        );
    }
}
