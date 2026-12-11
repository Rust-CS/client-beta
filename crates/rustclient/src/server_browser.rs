use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

const QUERY: &[u8] = b"\xff\xff\xff\xffTSource Engine Query\0";
const LAN_PORTS: &[u16] = &[27015, 27016, 27017, 27018, 27019, 27020, 27999];
/// Community GoldSrc masters (Valve's hl1master DNS is gone).
pub const DEFAULT_MASTERS: &[&str] = &[
    "ms.tsarvar.com:27010",
    "rubitnet.ru:27010",
    "ms.gs4u.net:27010",
    "194.87.101.97:27010",
];
const MASTER_FILTER: &[u8] = br"\gamedir\cstrike";
const MASTER_REGION_ALL: u8 = 0xFF;
/// Only stops a master that never ends its list; real ones need a few dozen pages.
const MAX_MASTER_PAGES: usize = 512;
/// A2S_INFO packets issued per `poll()` to avoid filling the send buffer.
const SENDS_PER_POLL: usize = 48;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    pub name: String,
    pub map: String,
    pub game: String,
    pub players: u8,
    pub capacity: u8,
    pub bots: u8,
    pub password: bool,
    pub vac: bool,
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

enum MasterEvent {
    /// One page of addresses, delivered as soon as it arrives.
    Batch {
        generation: u64,
        addresses: Vec<SocketAddr>,
    },
    Done {
        generation: u64,
    },
    Failed {
        generation: u64,
        error: String,
    },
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
        b'I' => {
            body = body.get(1..)?; // protocol
            let name = string(&mut body)?;
            let map = string(&mut body)?;
            string(&mut body)?; // folder
            let game = string(&mut body)?;
            let header = body.get(..9)?;
            let mut tail = body.get(9..)?;
            // appid(2) players max bots type env visibility vac
            let players = header[2];
            let capacity = header[3];
            let bots = header[4];
            let password = header[7] != 0;
            let vac = header[8] != 0;
            if header[..2] == 2400_u16.to_le_bytes() {
                // GoldSrc appid path still has a version string after the header.
                let _ = string(&mut tail);
            } else {
                let _ = string(&mut tail);
            }
            Some(Reply::Info(Info {
                name,
                map,
                game,
                players,
                capacity,
                bots,
                password,
                vac,
            }))
        }
        b'm' => {
            string(&mut body)?; // address
            let name = string(&mut body)?;
            let map = string(&mut body)?;
            string(&mut body)?; // folder
            let game = string(&mut body)?;
            let header = body.get(..7)?;
            let mut tail = body.get(7..)?;
            let players = header[0];
            let capacity = header[1];
            // protocol, type, env, visibility
            let password = header.get(5).copied().unwrap_or(0) != 0;
            // Older replies may omit VAC / bots; treat missing as false/0.
            let vac = if header[6] != 0 {
                // Mod info block before the rest.
                string(&mut tail)?;
                string(&mut tail)?;
                tail = tail.get(11..)?;
                tail.first().copied().unwrap_or(0) != 0
            } else {
                tail.first().copied().unwrap_or(0) != 0
            };
            Some(Reply::Info(Info {
                name,
                map,
                game,
                players,
                capacity,
                bots: 0,
                password,
                vac,
            }))
        }
        _ => None,
    }
}

/// One-shot A2S_INFO for a server's hostname, read off the UI thread.
/// Plugins that rewrite the in-game `ServerName` (ads, map timers) do not touch it.
pub fn query_hostname(address: SocketAddr, timeout: Duration) -> Option<String> {
    let bind = if address.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let socket = UdpSocket::bind(bind).ok()?;
    let deadline = Instant::now() + timeout;
    socket.send_to(QUERY, address).ok()?;
    let mut buffer = [0; 1400];
    let mut challenged = false;
    loop {
        let remaining = deadline.checked_duration_since(Instant::now())?;
        socket.set_read_timeout(Some(remaining)).ok()?;
        let (size, from) = socket.recv_from(&mut buffer).ok()?;
        if from != address {
            continue;
        }
        match parse(&buffer[..size]) {
            Some(Reply::Info(info)) => {
                return Some(info.name.trim().to_owned()).filter(|name| !name.is_empty());
            }
            Some(Reply::Challenge(bytes)) if !challenged => {
                challenged = true;
                let mut packet = QUERY.to_vec();
                packet.extend(bytes);
                socket.send_to(&packet, address).ok()?;
            }
            _ => {}
        }
    }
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

/// Asks every master, handing each page of new addresses to `deliver` until it
/// returns false.
fn query_masters(
    socket: &UdpSocket,
    hosts: &[String],
    mut deliver: impl FnMut(Vec<SocketAddr>) -> bool,
) -> io::Result<()> {
    let mut masters = Vec::new();
    for host in hosts {
        match host.to_socket_addrs() {
            Ok(addrs) => masters.extend(addrs.filter(SocketAddr::is_ipv4)),
            Err(_) => continue,
        }
    }
    if masters.is_empty() {
        return Err(io::Error::other("no master servers resolved"));
    }

    let mut found = BTreeSet::new();
    let mut buffer = [0u8; 4096];
    socket.set_read_timeout(Some(Duration::from_millis(1200)))?;
    for master in masters {
        let mut seed = String::from("0.0.0.0:0");
        let mut listed = BTreeSet::new();
        for _ in 0..MAX_MASTER_PAGES {
            socket.send_to(&master_query(&seed), master)?;
            let Ok((size, from)) = socket.recv_from(&mut buffer) else {
                break;
            };
            if from != master {
                continue;
            }
            let Some((batch, complete)) = parse_master_addresses(&buffer[..size]) else {
                break;
            };
            let Some(last) = batch.last().copied() else {
                break;
            };
            // A page with nothing new from this master means it is going round.
            let mut progressed = false;
            let mut fresh = Vec::new();
            for address in batch {
                progressed |= listed.insert(address);
                if found.insert(address) {
                    fresh.push(address);
                }
            }
            if !fresh.is_empty() && !deliver(fresh) {
                return Ok(());
            }
            if complete || !progressed {
                break;
            }
            seed = last.to_string();
        }
    }
    Ok(())
}

fn socket(bind: &str, broadcast: bool) -> io::Result<UdpSocket> {
    let socket = UdpSocket::bind(bind)?;
    socket.set_nonblocking(true)?;
    if broadcast {
        socket.set_broadcast(true)?;
    }
    Ok(socket)
}

fn is_would_block(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

/// A datagram stamped the moment it left the socket.
struct Packet {
    from: SocketAddr,
    data: Vec<u8>,
    at: Instant,
}

/// Receives off the UI thread, so latency does not depend on the frame rate.
/// Dropping it stops the workers.
struct Listener {
    packets: Receiver<Packet>,
    stop: Arc<AtomicBool>,
}

impl Listener {
    fn new<'a>(sockets: impl IntoIterator<Item = &'a UdpSocket>) -> io::Result<Self> {
        let (tx, packets) = mpsc::sync_channel(4096);
        let listener = Self {
            packets,
            stop: Arc::default(),
        };
        for socket in sockets {
            let socket = socket.try_clone()?;
            let stop = listener.stop.clone();
            let tx = tx.clone();
            thread::spawn(move || {
                let mut buffer = [0; 4096];
                while !stop.load(Ordering::Relaxed) {
                    // The socket stays non-blocking: its clone sends from the UI thread.
                    let Ok((size, from)) = socket.recv_from(&mut buffer) else {
                        thread::sleep(Duration::from_millis(1));
                        continue;
                    };
                    let packet = Packet {
                        from,
                        data: buffer[..size].to_vec(),
                        at: Instant::now(),
                    };
                    if tx.send(packet).is_err() {
                        break;
                    }
                }
            });
        }
        Ok(listener)
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Player {
    pub name: String,
    pub score: i32,
    pub seconds: u32,
}

/// An A2S_PLAYER reply, best score first.
fn parse_players(packet: &[u8]) -> Option<Vec<Player>> {
    let (&count, mut body) = packet.strip_prefix(b"\xff\xff\xff\xffD")?.split_first()?;
    let mut players = Vec::new();
    for _ in 0..count {
        // Servers may announce more players than the packet holds.
        let Some((_index, rest)) = body.split_first() else {
            break;
        };
        body = rest;
        let name = string(&mut body)?;
        let score = i32::from_le_bytes(body.get(..4)?.try_into().ok()?);
        let seconds = f32::from_le_bytes(body.get(4..8)?.try_into().ok()?);
        body = &body[8..];
        players.push(Player {
            name,
            score,
            seconds: seconds.max(0.0) as u32,
        });
    }
    players.sort_by_key(|player| std::cmp::Reverse(player.score));
    Some(players)
}

/// Follows one server: its info, ping and player list.
pub struct Watch {
    pub address: SocketAddr,
    pub info: Option<(Info, u128)>,
    pub players: Vec<Player>,
    socket: UdpSocket,
    listener: Listener,
    sent: Instant,
    challenged: bool,
}

impl Watch {
    pub fn new(address: SocketAddr) -> io::Result<Self> {
        let bind = if address.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        };
        let socket = socket(bind, false)?;
        let listener = Listener::new([&socket])?;
        let mut watch = Self {
            address,
            info: None,
            players: Vec::new(),
            socket,
            listener,
            sent: Instant::now(),
            challenged: false,
        };
        watch.request();
        Ok(watch)
    }

    pub fn request(&mut self) {
        self.challenged = false;
        self.send(None);
    }

    fn send(&mut self, challenge: Option<[u8; 4]>) {
        let mut info = QUERY.to_vec();
        info.extend(challenge.iter().flatten());
        let mut players = b"\xff\xff\xff\xffU".to_vec();
        players.extend(challenge.unwrap_or([255; 4]));
        self.sent = Instant::now();
        // UDP is lossy anyway; Refresh and Auto-Retry ask again.
        let _ = self.socket.send_to(&info, self.address);
        let _ = self.socket.send_to(&players, self.address);
    }

    /// Reads replies; true when fresh server info arrived.
    pub fn poll(&mut self) -> bool {
        let mut answered = false;
        let packets: Vec<_> = self.listener.packets.try_iter().take(32).collect();
        for packet in packets {
            if packet.from != self.address {
                continue;
            }
            if let Some(players) = parse_players(&packet.data) {
                self.players = players;
                continue;
            }
            match parse(&packet.data) {
                Some(Reply::Challenge(bytes)) if !self.challenged => {
                    self.challenged = true;
                    self.send(Some(bytes));
                }
                Some(Reply::Info(info)) => {
                    let ping = packet.at.saturating_duration_since(self.sent).as_millis();
                    self.info = Some((info, ping));
                    answered = true;
                }
                _ => {}
            }
        }
        answered
    }
}

#[derive(Default)]
pub struct Browser {
    listener: Option<Listener>,
    ipv4: Option<UdpSocket>,
    ipv6: Option<UdpSocket>,
    started: Option<Instant>,
    mode: Option<Mode>,
    challenged: BTreeSet<SocketAddr>,
    requested: BTreeSet<SocketAddr>,
    /// Addresses waiting for an A2S_INFO send (batched in `poll`).
    pending_sends: Vec<SocketAddr>,
    /// When each address was last queried; latency is measured from this.
    sent_at: BTreeMap<SocketAddr, Instant>,
    generation: u64,
    master_rx: Option<Receiver<MasterEvent>>,
    master_pending: bool,
    pub servers: BTreeMap<SocketAddr, (Info, u128)>,
    pub last_error: Option<String>,
}

impl Browser {
    pub fn cancel(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.master_rx = None;
        self.master_pending = false;
        self.pending_sends.clear();
        self.listener = None;
        self.ipv4 = None;
        self.ipv6 = None;
        self.started = None;
        self.mode = None;
        self.challenged.clear();
        self.requested.clear();
    }

    fn begin(
        &mut self,
        mode: Mode,
        ipv4: Option<UdpSocket>,
        ipv6: Option<UdpSocket>,
        addresses: impl IntoIterator<Item = SocketAddr>,
    ) -> io::Result<()> {
        self.generation = self.generation.wrapping_add(1);
        self.master_rx = None;
        self.master_pending = false;
        self.listener = Some(Listener::new(ipv4.iter().chain(&ipv6))?);
        self.ipv4 = ipv4;
        self.ipv6 = ipv6;
        self.challenged.clear();
        self.sent_at.clear();
        self.servers.clear();
        self.last_error = None;
        self.requested = addresses.into_iter().collect();
        self.pending_sends = self.requested.iter().copied().collect();
        self.mode = Some(mode);
        self.started = Some(Instant::now());
        Ok(())
    }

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
        self.begin(
            if lan { Mode::Lan } else { Mode::Favourites },
            ipv4,
            ipv6,
            favourites.iter().copied(),
        )?;
        if lan {
            // Broadcast queries go out immediately — a handful of ports.
            if let Some(socket) = &self.ipv4 {
                for &port in LAN_PORTS {
                    if let Err(failure) = socket.send_to(QUERY, (Ipv4Addr::BROADCAST, port))
                        && !is_would_block(&failure)
                    {
                        self.last_error = Some(failure.to_string());
                    }
                }
            }
        }
        Ok(())
    }

    /// Re-query one server, keeping the rest of the list.
    pub fn refresh_server(&mut self, address: SocketAddr) -> io::Result<()> {
        let open = if address.is_ipv4() {
            self.ipv4.is_some()
        } else {
            self.ipv6.is_some()
        };
        if open {
            // A refresh is running: queue it there instead of cancelling.
            self.challenged.remove(&address);
            self.requested.insert(address);
            self.pending_sends.push(address);
            return Ok(());
        }
        self.requery(vec![address], Mode::Favourites)
    }

    /// Re-query already known addresses without asking the masters again.
    pub fn quick_refresh(&mut self) -> io::Result<()> {
        let addresses: Vec<_> = self.servers.keys().copied().collect();
        let mode = self.mode.unwrap_or(Mode::Internet);
        self.requery(addresses, mode)
    }

    fn requery(&mut self, addresses: Vec<SocketAddr>, mode: Mode) -> io::Result<()> {
        if addresses.is_empty() {
            return Ok(());
        }
        let need_v4 = addresses.iter().any(SocketAddr::is_ipv4);
        let need_v6 = addresses.iter().any(SocketAddr::is_ipv6);
        let ipv4 = if need_v4 {
            Some(socket("0.0.0.0:0", false)?)
        } else {
            None
        };
        let ipv6 = if need_v6 {
            Some(socket("[::]:0", false)?)
        } else {
            None
        };
        self.generation = self.generation.wrapping_add(1);
        self.master_rx = None;
        self.master_pending = false;
        self.listener = Some(Listener::new(ipv4.iter().chain(&ipv6))?);
        self.ipv4 = ipv4;
        self.ipv6 = ipv6;
        self.challenged.clear();
        self.sent_at.clear();
        self.last_error = None;
        // Keep existing rows; just refresh latency / info.
        self.requested = addresses.iter().copied().collect();
        self.pending_sends = addresses;
        self.mode = Some(mode);
        self.started = Some(Instant::now());
        Ok(())
    }

    /// Query community GoldSrc masters for `cstrike` on a worker thread, then
    /// A2S_INFO each address in batches from [`poll`].
    pub fn refresh_internet(&mut self, masters: Vec<String>) -> io::Result<()> {
        let listener = socket("0.0.0.0:0", false)?;
        self.begin(Mode::Internet, Some(listener), None, std::iter::empty())?;
        self.pending_sends.clear();
        self.master_pending = true;
        let generation = self.generation;
        let (tx, rx) = mpsc::channel();
        self.master_rx = Some(rx);
        thread::spawn(move || {
            let probe = match socket("0.0.0.0:0", false) {
                Ok(bound) => bound,
                Err(error) => {
                    let _ = tx.send(MasterEvent::Failed {
                        generation,
                        error: error.to_string(),
                    });
                    return;
                }
            };
            if let Err(error) = probe.set_nonblocking(false) {
                let _ = tx.send(MasterEvent::Failed {
                    generation,
                    error: error.to_string(),
                });
                return;
            }
            let result = query_masters(&probe, &masters, |addresses| {
                tx.send(MasterEvent::Batch {
                    generation,
                    addresses,
                })
                .is_ok()
            });
            let _ = tx.send(match result {
                Ok(()) => MasterEvent::Done { generation },
                Err(error) => MasterEvent::Failed {
                    generation,
                    error: error.to_string(),
                },
            });
        });
        Ok(())
    }

    #[cfg(test)]
    fn generation(&self) -> u64 {
        self.generation
    }

    /// Test hook: feed addresses as if a master reply arrived (no network).
    #[cfg(test)]
    fn inject_internet_addresses(&mut self, addresses: impl IntoIterator<Item = SocketAddr>) {
        let addresses: Vec<_> = addresses.into_iter().collect();
        self.requested.extend(addresses.iter().copied());
        self.pending_sends.extend(addresses);
        self.master_pending = false;
    }

    pub fn refreshing(&self) -> bool {
        if self.master_pending {
            return true;
        }
        let Some(mode) = self.mode else {
            return false;
        };
        if !self.pending_sends.is_empty() {
            return true;
        }
        // Favourites/history with nothing to query finish immediately.
        if self.requested.is_empty() && mode != Mode::Lan {
            return false;
        }
        let limit = match mode {
            Mode::Internet => Duration::from_secs(12),
            Mode::Favourites | Mode::Lan => Duration::from_secs(2),
        };
        self.started.is_some_and(|time| time.elapsed() < limit)
    }

    fn take_master_events(&mut self) {
        let Some(rx) = &self.master_rx else {
            return;
        };
        loop {
            match rx.try_recv() {
                Ok(MasterEvent::Done { generation }) => {
                    if generation == self.generation {
                        self.master_pending = false;
                        // The reply window starts now, however long the masters took.
                        self.started = Some(Instant::now());
                    }
                }
                Ok(MasterEvent::Batch {
                    generation,
                    addresses,
                }) => {
                    if generation != self.generation {
                        continue;
                    }
                    for address in addresses {
                        if self.requested.insert(address) {
                            self.pending_sends.push(address);
                        }
                    }
                }
                Ok(MasterEvent::Failed { generation, error }) => {
                    if generation != self.generation {
                        continue;
                    }
                    self.master_pending = false;
                    self.last_error = Some(error);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.master_pending = false;
                    self.master_rx = None;
                    break;
                }
            }
        }
        if !self.master_pending {
            self.master_rx = None;
        }
    }

    fn flush_sends(&mut self) {
        // A long list takes many frames to send; wait for replies after the last.
        if self.mode == Some(Mode::Internet) && !self.pending_sends.is_empty() {
            self.started = Some(Instant::now());
        }
        let mut sent = 0;
        while sent < SENDS_PER_POLL && !self.pending_sends.is_empty() {
            let address = self.pending_sends[0];
            let socket = if address.is_ipv4() {
                self.ipv4.as_ref()
            } else {
                self.ipv6.as_ref()
            };
            let Some(socket) = socket else {
                self.pending_sends.remove(0);
                continue;
            };
            match socket.send_to(QUERY, address) {
                Ok(_) => {
                    self.sent_at.insert(address, Instant::now());
                    self.pending_sends.remove(0);
                    sent += 1;
                }
                Err(error) if is_would_block(&error) => break,
                Err(error) => {
                    // Drop this target and keep going; surface non-transient errors once.
                    self.pending_sends.remove(0);
                    self.last_error = Some(error.to_string());
                    sent += 1;
                }
            }
        }
    }

    pub fn poll(&mut self) {
        self.take_master_events();
        if self.started.is_none() {
            return;
        }
        self.flush_sends();
        self.receive();
        if !self.refreshing() {
            self.listener = None;
            self.ipv4 = None;
            self.ipv6 = None;
            self.started = None;
            self.mode = None;
            self.pending_sends.clear();
        }
    }

    fn receive(&mut self) {
        let (Some(listener), Some(started)) = (&self.listener, self.started) else {
            return;
        };
        for packet in listener.packets.try_iter().take(1024) {
            let address = packet.from;
            let socket = if address.is_ipv4() {
                self.ipv4.as_ref()
            } else {
                self.ipv6.as_ref()
            };
            let Some(socket) = socket else { continue };
            let lan_ok = self.mode == Some(Mode::Lan)
                && matches!(address.ip(), std::net::IpAddr::V4(ip)
                    if LAN_PORTS.contains(&address.port())
                    && (ip.is_private() || ip.is_link_local() || ip.is_loopback()));
            if !self.requested.contains(&address) && !lan_ok {
                continue;
            }
            match parse(&packet.data) {
                Some(Reply::Challenge(bytes)) if self.challenged.insert(address) => {
                    let mut query = QUERY.to_vec();
                    query.extend(bytes);
                    // Time the answered query, not the challenge round before it.
                    self.sent_at.insert(address, Instant::now());
                    if let Err(error) = socket.send_to(&query, address)
                        && is_would_block(&error)
                    {
                        // Allow a later challenge reply to retry the send.
                        self.challenged.remove(&address);
                    }
                }
                Some(Reply::Info(info)) => {
                    // LAN broadcasts have no per-address send time.
                    let sent = self.sent_at.get(&address).copied().unwrap_or(started);
                    let latency = packet.at.saturating_duration_since(sent).as_millis();
                    self.servers.insert(address, (info, latency));
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_info() -> Info {
        Info {
            name: "Test".into(),
            map: "dust".into(),
            game: "CS".into(),
            players: 2,
            capacity: 16,
            bots: 0,
            password: false,
            vac: true,
        }
    }

    /// Polls until the worker thread has delivered what the test waits for.
    fn poll_until(browser: &mut Browser, done: impl Fn(&Browser) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(1);
        while !done(browser) && Instant::now() < deadline {
            browser.poll();
            thread::sleep(Duration::from_millis(1));
        }
        assert!(done(browser));
    }

    #[test]
    fn parses_challenge_and_both_info_formats() {
        let info = || Some(Reply::Info(sample_info()));
        assert_eq!(
            parse(b"\xff\xff\xff\xffA\x80\x01\x02\xff"),
            Some(Reply::Challenge([128, 1, 2, 255]))
        );
        // Source-style 'I': protocol, name, map, folder, game, appid, players, max, bots, type, env, vis, vac, version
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
    fn hostname_query_reads_a2s_info_and_answers_challenges() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let address = server.local_addr().unwrap();
        let thread = std::thread::spawn(move || {
            let reply = |to: SocketAddr, body: &[u8]| {
                let mut packet = b"\xff\xff\xff\xff".to_vec();
                packet.extend_from_slice(body);
                server.send_to(&packet, to).unwrap();
            };
            let mut buffer = [0; 512];
            let (_, client) = server.recv_from(&mut buffer).unwrap();
            reply(client, b"A\x01\x02\x03\x04");
            let (size, _) = server.recv_from(&mut buffer).unwrap();
            assert_eq!(&buffer[size - 4..size], b"\x01\x02\x03\x04");
            let mut info = b"I".to_vec();
            info.push(48);
            info.extend_from_slice(b"Classic Public #1\0de_dust2\0cstrike\0Counter-Strike\0");
            // appid(2) players max bots type env visibility vac
            info.extend_from_slice(&[0, 0, 10, 32, 0, b'd', b'l', 0, 0]);
            reply(client, &info);
        });
        let name = query_hostname(address, Duration::from_secs(2));
        thread.join().unwrap();
        assert_eq!(name.as_deref(), Some("Classic Public #1"));

        assert_eq!(
            query_hostname(
                "127.0.0.1:9".parse().unwrap(),
                Duration::from_millis(50)
            ),
            None
        );
    }

    #[test]
    fn parses_player_list_best_score_first() {
        let mut packet = b"\xff\xff\xff\xffD\x02\x00Dean\0".to_vec();
        packet.extend(1i32.to_le_bytes());
        packet.extend(641.5f32.to_le_bytes());
        packet.extend(b"\x00Ku-Do\0");
        packet.extend(16i32.to_le_bytes());
        packet.extend(9f32.to_le_bytes());
        let players = parse_players(&packet).unwrap();
        assert_eq!(players[0].name, "Ku-Do");
        assert_eq!((players[1].score, players[1].seconds), (1, 641));
        assert_eq!(parse_players(&packet[..12]), None);
    }

    #[test]
    fn watch_answers_the_challenge_and_lists_players() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        server
            .set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        let mut watch = Watch::new(server.local_addr().unwrap()).unwrap();
        let mut bytes = [0; 100];
        let (_, client) = server.recv_from(&mut bytes).unwrap();
        server.recv_from(&mut bytes).unwrap();
        server.send_to(b"\xff\xff\xff\xffA1234", client).unwrap();
        thread::sleep(Duration::from_millis(50));
        assert!(!watch.poll());
        let (size, _) = server.recv_from(&mut bytes).unwrap();
        assert_eq!(&bytes[..size], [QUERY, b"1234"].concat());
        let (size, _) = server.recv_from(&mut bytes).unwrap();
        assert_eq!(&bytes[..size], b"\xff\xff\xff\xffU1234");
        server
            .send_to(
                b"\xff\xff\xff\xffD\x01\x00Dean\0\x02\0\0\0\0\0\x20\x41",
                client,
            )
            .unwrap();
        server
            .send_to(
                b"\xff\xff\xff\xffI\x30Test\0dust\0cstrike\0CS\0\x0a\0\x02\x10\0dl\0\x011.1\0",
                client,
            )
            .unwrap();
        thread::sleep(Duration::from_millis(50));
        assert!(watch.poll());
        assert_eq!(watch.players[0].name, "Dean");
        assert_eq!((watch.players[0].score, watch.players[0].seconds), (2, 10));
        assert_eq!(watch.info.unwrap().0.name, "Test");
    }

    #[test]
    fn parses_master_address_list() {
        let mut packet = vec![255, 255, 255, 255, b'f', 0x0a];
        packet.extend([46, 174, 50, 220, 0x69, 0x87]); // 27015
        packet.extend([0, 0, 0, 0, 0, 0]);
        let (addresses, complete) = parse_master_addresses(&packet).unwrap();
        assert!(complete);
        assert_eq!(addresses, [SocketAddr::from(([46, 174, 50, 220], 27015))]);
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
        browser.poll();
        let mut bytes = [0; 100];
        let (size, client) = server.recv_from(&mut bytes).unwrap();
        assert_eq!(&bytes[..size], QUERY);
        server.send_to(b"\xff\xff\xff\xffA1234", client).unwrap();
        poll_until(&mut browser, |browser| {
            browser.challenged.contains(&address)
        });
        let (size, _) = server.recv_from(&mut bytes).unwrap();
        assert_eq!(&bytes[..size], [QUERY, b"1234"].concat());
        server
            .send_to(
                b"\xff\xff\xff\xffI\x30Test\0dust\0cstrike\0CS\0\x0a\0\x02\x10\0dl\0\x011.1\0",
                client,
            )
            .unwrap();
        // A slow frame must not count towards the ping.
        thread::sleep(Duration::from_millis(300));
        poll_until(&mut browser, |browser| {
            browser.servers.contains_key(&address)
        });
        assert!(browser.servers[&address].1 < 200);
        assert_eq!(browser.servers[&address].0.map, "dust");
    }

    #[test]
    fn internet_refresh_batches_sends_and_ignores_stale_generation() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        server
            .set_read_timeout(Some(Duration::from_millis(250)))
            .unwrap();
        let address = server.local_addr().unwrap();
        let mut browser = Browser::default();
        browser.refresh_internet(Vec::new()).unwrap();
        // Cancel the real master worker, then inject a local address.
        let before = browser.generation();
        browser.cancel();
        assert_ne!(browser.generation(), before);
        assert!(!browser.refreshing());

        browser.refresh_internet(Vec::new()).unwrap();
        browser.master_rx = None;
        browser.master_pending = false;
        browser.inject_internet_addresses([address]);
        assert!(browser.refreshing());
        browser.poll();
        let mut bytes = [0; 100];
        let (size, client) = server.recv_from(&mut bytes).unwrap();
        assert_eq!(&bytes[..size], QUERY);
        server
            .send_to(
                b"\xff\xff\xff\xffI\x30Test\0dust\0cstrike\0CS\0\x0a\0\x02\x10\0dl\0\x011.1\0",
                client,
            )
            .unwrap();
        poll_until(&mut browser, |browser| {
            browser.servers.contains_key(&address)
        });
        assert_eq!(browser.servers[&address].0.name, "Test");

        // A second refresh invalidates in-flight replies for the old generation.
        let old_gen = browser.generation();
        browser.refresh_internet(Vec::new()).unwrap();
        assert_ne!(browser.generation(), old_gen);
        assert!(browser.servers.is_empty());
    }

    #[test]
    fn would_block_on_send_is_retried_without_error() {
        let mut browser = Browser::default();
        let socket = socket("0.0.0.0:0", false).unwrap();
        browser
            .begin(Mode::Internet, Some(socket), None, std::iter::empty())
            .unwrap();
        // Flood pending sends; flush must not report WouldBlock as last_error.
        for port in 1..400u16 {
            let address = SocketAddr::from(([127, 0, 0, 1], port));
            browser.requested.insert(address);
            browser.pending_sends.push(address);
        }
        browser.last_error = None;
        for _ in 0..20 {
            browser.poll();
        }
        assert!(
            browser
                .last_error
                .as_deref()
                .is_none_or(|error| !error.contains("os error 11"))
        );
        assert!(browser.refreshing() || browser.pending_sends.is_empty());
    }
}
