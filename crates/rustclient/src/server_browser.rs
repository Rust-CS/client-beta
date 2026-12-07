use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    time::{Duration, Instant},
};

const QUERY: &[u8] = b"\xff\xff\xff\xffTSource Engine Query\0";
const LAN_PORTS: &[u16] = &[27015, 27016, 27017, 27018, 27019, 27020, 27999];

#[derive(Debug, PartialEq, Eq)]
pub struct Info {
    pub name: String,
    pub map: String,
    pub players: u8,
    pub capacity: u8,
}

#[derive(Debug, PartialEq, Eq)]
enum Reply {
    Challenge([u8; 4]),
    Info(Info),
}

fn string(input: &mut &[u8]) -> Option<String> {
    let end = input.iter().position(|&byte| byte == 0)?;
    let text = String::from_utf8_lossy(&input[..end])
        .chars()
        .filter(|ch| !ch.is_control())
        .take(160)
        .collect();
    *input = &input[end + 1..];
    Some(text)
}

fn parse(packet: &[u8]) -> Option<Reply> {
    let (&kind, mut body) = packet.strip_prefix(&[255; 4])?.split_first()?;
    if kind == b'A' {
        return Some(Reply::Challenge(body.try_into().ok()?));
    }
    match kind {
        b'I' => body = body.get(1..)?,
        b'm' => {
            string(&mut body)?;
        }
        _ => return None,
    }
    let name = string(&mut body)?;
    let map = string(&mut body)?;
    string(&mut body)?; // Game directory
    string(&mut body)?; // Game description
    let (players, capacity) = if kind == b'I' {
        let header = body.get(..9)?;
        let mut tail = body.get(9..)?;
        if header[..2] == 2400_u16.to_le_bytes() {
            tail = tail.get(3..)?;
        }
        string(&mut tail)?; // Version
        (header[2], header[3])
    } else {
        let header = body.get(..7)?;
        let mut tail = body.get(7..)?;
        if header[6] != 0 {
            string(&mut tail)?;
            string(&mut tail)?;
            tail = tail.get(11..)?;
        }
        tail.get(..2)?;
        (header[0], header[1])
    };
    Some(Reply::Info(Info {
        name,
        map,
        players,
        capacity,
    }))
}

#[derive(Default)]
pub struct Browser {
    ipv4: Option<UdpSocket>,
    ipv6: Option<UdpSocket>,
    started: Option<Instant>,
    lan: bool,
    challenged: BTreeSet<SocketAddr>,
    requested: BTreeSet<SocketAddr>,
    pub servers: BTreeMap<SocketAddr, (Info, u128)>,
}

fn socket(bind: &str, broadcast: bool) -> io::Result<UdpSocket> {
    let socket = UdpSocket::bind(bind)?;
    socket.set_nonblocking(true)?;
    if broadcast {
        socket.set_broadcast(true)?;
    }
    Ok(socket)
}

impl Browser {
    pub fn refresh(&mut self, favourites: &BTreeSet<SocketAddr>, lan: bool) -> io::Result<()> {
        let ipv4 = if lan || favourites.iter().any(SocketAddr::is_ipv4) {
            Some(socket("0.0.0.0:0", lan)?)
        } else {
            None
        };
        let ipv6 = if favourites.iter().any(SocketAddr::is_ipv6) {
            Some(socket("[::]:0", false)?)
        } else {
            None
        };
        self.ipv4 = ipv4;
        self.ipv6 = ipv6;
        self.challenged.clear();
        self.servers.clear();
        self.requested = favourites.clone();
        self.lan = lan;
        self.started = Some(Instant::now());
        let mut error = None;
        for &address in favourites {
            let socket = if address.is_ipv4() {
                &self.ipv4
            } else {
                &self.ipv6
            };
            if let Some(socket) = socket
                && let Err(failure) = socket.send_to(QUERY, address)
            {
                error = Some(failure);
            }
        }
        if lan && let Some(socket) = &self.ipv4 {
            for &port in LAN_PORTS {
                if let Err(failure) = socket.send_to(QUERY, (Ipv4Addr::BROADCAST, port)) {
                    error = Some(failure);
                }
            }
        }
        error.map_or(Ok(()), Err)
    }

    pub fn refreshing(&self) -> bool {
        self.started
            .is_some_and(|time| time.elapsed() < Duration::from_secs(2))
    }

    pub fn poll(&mut self) {
        let Some(started) = self.started else { return };
        if !self.refreshing() {
            self.ipv4 = None;
            self.ipv6 = None;
            self.started = None;
            return;
        }
        let mut buffer = [0; 4096];
        for socket in [&self.ipv4, &self.ipv6].into_iter().flatten() {
            for _ in 0..64 {
                let Ok((size, address)) = socket.recv_from(&mut buffer) else {
                    break;
                };
                if !self.requested.contains(&address)
                    && !(self.lan
                        && matches!(address.ip(), std::net::IpAddr::V4(ip)
                        if LAN_PORTS.contains(&address.port())
                        && (ip.is_private() || ip.is_link_local() || ip.is_loopback())))
                {
                    continue;
                }
                match parse(&buffer[..size]) {
                    Some(Reply::Challenge(bytes))
                        if self.challenged.len() < 512 && self.challenged.insert(address) =>
                    {
                        let mut query = QUERY.to_vec();
                        query.extend(bytes);
                        let _ = socket.send_to(&query, address);
                    }
                    Some(Reply::Info(info))
                        if self.servers.len() < 512 || self.servers.contains_key(&address) =>
                    {
                        self.servers
                            .insert(address, (info, started.elapsed().as_millis()));
                    }
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_challenge_and_both_info_formats() {
        let info = || {
            Some(Reply::Info(Info {
                name: "Test".into(),
                map: "dust".into(),
                players: 2,
                capacity: 16,
            }))
        };
        assert_eq!(
            parse(b"\xff\xff\xff\xffA\x80\x01\x02\xff"),
            Some(Reply::Challenge([128, 1, 2, 255]))
        );
        assert_eq!(
            parse(b"\xff\xff\xff\xffI\x30Test\0dust\0cstrike\0CS\0\x0a\0\x02\x10\0dl\0\x011.1\0"),
            info()
        );
        assert_eq!(
            parse(b"\xff\xff\xff\xffm127.0.0.1\0Test\0dust\0cstrike\0CS\0\x02\x10\x30dl\0\0\x01\0"),
            info()
        );
        for malformed in [
            b"\xff\xff\xff\xffA\x01".as_slice(),
            b"\xff\xff\xff\xffI\x30Test",
            b"\xfe\xff\xff\xffA\0\0\0\0",
        ] {
            assert_eq!(parse(malformed), None);
        }
    }

    #[test]
    fn refresh_retries_challenge_and_records_server() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        server
            .set_read_timeout(Some(Duration::from_millis(250)))
            .unwrap();
        let address = server.local_addr().unwrap();
        let mut browser = Browser::default();
        browser.refresh(&BTreeSet::from([address]), false).unwrap();
        let mut bytes = [0; 100];
        let (size, client) = server.recv_from(&mut bytes).unwrap();
        assert_eq!(&bytes[..size], QUERY);
        server.send_to(b"\xff\xff\xff\xffA1234", client).unwrap();
        browser.poll();
        let (size, _) = server.recv_from(&mut bytes).unwrap();
        assert_eq!(&bytes[..size], [QUERY, b"1234"].concat());
        server
            .send_to(
                b"\xff\xff\xff\xffI\x30Test\0dust\0cstrike\0CS\0\x0a\0\x02\x10\0dl\0\x011.1\0",
                client,
            )
            .unwrap();
        browser.poll();
        assert_eq!(browser.servers[&address].0.map, "dust");
    }
}
