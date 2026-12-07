use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket},
    time::{Duration, Instant},
};

const QUERY: &[u8] = b"\xff\xff\xff\xffTSource Engine Query\0";
const LAN_PORTS: &[u16] = &[27015, 27016, 27017, 27018, 27019, 27020, 27999];
/// Community GoldSrc masters (Valve's hl1master DNS is gone).
const MASTERS: &[(&str, u16)] = &[
    ("ms.tsarvar.com", 27010),
    ("rubitnet.ru", 27010),
    ("ms.gs4u.net", 27010),
    ("194.87.101.97", 27010),
];
const MASTER_FILTER: &[u8] = br"\gamedir\cstrike";
const MASTER_REGION_ALL: u8 = 0xFF;
const MAX_SERVERS: usize = 512;
const MAX_MASTER_PAGES: usize = 8;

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Favourites,
    Lan,
    Internet,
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

fn master_query(seed: &str) -> Vec<u8> {
    let mut packet = vec![0x31, MASTER_REGION_ALL];
    packet.extend(seed.as_bytes());
    packet.push(0);
    packet.extend(MASTER_FILTER);
    packet.push(0);
    packet
}

fn parse_master_addresses(packet: &[u8]) -> Option<(Vec<SocketAddr>, bool)> {
    let body = packet.strip_prefix(&[255, 255, 255, 255, b'f', 0x0a])?;
    let mut addresses = Vec::new();
    let mut complete = false;
    for chunk in body.chunks_exact(6) {
        let ip = Ipv4Addr::new(chunk[0], chunk[1], chunk[2], chunk[3]);
        let port = u16::from_be_bytes([chunk[4], chunk[5]]);
        if ip.is_unspecified() && port == 0 {
            complete = true;
            break;
        }
        if port != 0 {
            addresses.push(SocketAddr::V4(SocketAddrV4::new(ip, port)));
        }
    }
    Some((addresses, complete))
}

fn query_masters(socket: &UdpSocket) -> io::Result<BTreeSet<SocketAddr>> {
    let mut masters = Vec::new();
    for &(host, port) in MASTERS {
        match (host, port).to_socket_addrs() {
            Ok(addrs) => masters.extend(addrs.filter(SocketAddr::is_ipv4)),
            Err(_) => continue,
        }
    }
    if masters.is_empty() {
        return Err(io::Error::other("no master servers resolved"));
    }

    let mut found = BTreeSet::new();
    let mut buffer = [0u8; 4096];
    for master in masters {
        let mut seed = String::from("0.0.0.0:0");
        for _ in 0..MAX_MASTER_PAGES {
            if found.len() >= MAX_SERVERS {
                break;
            }
            socket.send_to(&master_query(&seed), master)?;
            socket.set_read_timeout(Some(Duration::from_millis(1200)))?;
            let Ok((size, from)) = socket.recv_from(&mut buffer) else {
                break;
            };
            if from != master {
                continue;
            }
            let Some((batch, complete)) = parse_master_addresses(&buffer[..size]) else {
                break;
            };
            if batch.is_empty() {
                break;
            }
            let last = batch.last().copied();
            for address in batch {
                if found.len() >= MAX_SERVERS {
                    break;
                }
                found.insert(address);
            }
            if complete {
                break;
            }
            let Some(last) = last else { break };
            seed = last.to_string();
        }
        if found.len() >= MAX_SERVERS / 4 {
            // One healthy master is enough for a usable first pass.
            break;
        }
    }
    let _ = socket.set_read_timeout(None);
    socket.set_nonblocking(true)?;
    Ok(found)
}

#[derive(Default)]
pub struct Browser {
    ipv4: Option<UdpSocket>,
    ipv6: Option<UdpSocket>,
    started: Option<Instant>,
    mode: Option<Mode>,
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
        self.mode = Some(if lan { Mode::Lan } else { Mode::Favourites });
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

    /// Query community GoldSrc masters for `cstrike`, then A2S_INFO each address.
    pub fn refresh_internet(&mut self) -> io::Result<()> {
        let socket = socket("0.0.0.0:0", false)?;
        // Master replies need a blocking receive; restore non-blocking for A2S.
        let addresses = {
            socket.set_nonblocking(false)?;
            let found = query_masters(&socket)?;
            socket.set_nonblocking(true)?;
            found
        };
        self.ipv4 = Some(socket);
        self.ipv6 = None;
        self.challenged.clear();
        self.servers.clear();
        self.requested = addresses;
        self.mode = Some(Mode::Internet);
        self.started = Some(Instant::now());
        let mut error = None;
        if let Some(socket) = &self.ipv4 {
            for &address in &self.requested {
                if let Err(failure) = socket.send_to(QUERY, address) {
                    error = Some(failure);
                }
            }
        }
        error.map_or(Ok(()), Err)
    }

    pub fn refreshing(&self) -> bool {
        let Some(mode) = self.mode else {
            return false;
        };
        let limit = match mode {
            Mode::Internet => Duration::from_secs(12),
            Mode::Favourites | Mode::Lan => Duration::from_secs(2),
        };
        self.started
            .is_some_and(|time| time.elapsed() < limit)
    }

    pub fn poll(&mut self) {
        let Some(started) = self.started else { return };
        if !self.refreshing() {
            self.ipv4 = None;
            self.ipv6 = None;
            self.started = None;
            self.mode = None;
            return;
        }
        let mut buffer = [0; 4096];
        for socket in [&self.ipv4, &self.ipv6].into_iter().flatten() {
            for _ in 0..128 {
                let Ok((size, address)) = socket.recv_from(&mut buffer) else {
                    break;
                };
                let lan_ok = self.mode == Some(Mode::Lan)
                    && matches!(address.ip(), std::net::IpAddr::V4(ip)
                        if LAN_PORTS.contains(&address.port())
                        && (ip.is_private() || ip.is_link_local() || ip.is_loopback()));
                if !self.requested.contains(&address) && !lan_ok {
                    continue;
                }
                match parse(&buffer[..size]) {
                    Some(Reply::Challenge(bytes))
                        if self.challenged.len() < MAX_SERVERS && self.challenged.insert(address) =>
                    {
                        let mut query = QUERY.to_vec();
                        query.extend(bytes);
                        let _ = socket.send_to(&query, address);
                    }
                    Some(Reply::Info(info))
                        if self.servers.len() < MAX_SERVERS || self.servers.contains_key(&address) =>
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
    fn parses_master_address_list() {
        let mut packet = vec![255, 255, 255, 255, b'f', 0x0a];
        packet.extend([46, 174, 50, 220, 0x69, 0x87]); // 27015
        packet.extend([0, 0, 0, 0, 0, 0]);
        let (addresses, complete) = parse_master_addresses(&packet).unwrap();
        assert!(complete);
        assert_eq!(
            addresses,
            [SocketAddr::from(([46, 174, 50, 220], 27015))]
        );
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
