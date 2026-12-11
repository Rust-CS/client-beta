//! Discord Rich Presence integration via local Discord IPC.
//!
//! All IPC communication runs on a dedicated background thread so the main
//! render/input loop is never blocked by socket I/O or reconnect attempts.

use std::net::SocketAddr;
use std::sync::mpsc::{self, RecvTimeoutError, Sender, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(not(target_os = "linux"))]
use discord_rich_presence::DiscordIpcClient;
use discord_rich_presence::{DiscordIpc, activity};
#[cfg(target_os = "linux")]
mod linux_ipc;
#[cfg(target_os = "linux")]
use linux_ipc::DiscordIpcClient;

/// Default Discord Application ID for RustClient.
/// Can be overridden at runtime via `RUSTCLIENT_DISCORD_APP_ID`.
pub const DEFAULT_APP_ID: &str = "1580161090476703817";
// The logo is registered as the application icon in the Developer Portal.
const APP_ICON_URL: &str = "https://cdn.discordapp.com/app-icons/1580161090476703817/9cac8ffc522c6da0534c9a70d3bce86b.png?size=1024";
const LOGO_ASSET_KEY: &str = "rustclient";
const PROFILE_LINE_CHARS: usize = 48;

/// Coalesce frequent scoreboard updates while keeping presence responsive.
const MIN_UPDATE_INTERVAL: Duration = Duration::from_secs(5);

/// Delay between reconnect attempts when Discord is not running.
const RECONNECT_INTERVAL: Duration = Duration::from_secs(10);
const LOGO_TEXT: &str = concat!("RustClient v", env!("CARGO_PKG_VERSION"));

/// Worker wake-up tick while waiting to flush a pending update or reconnect.
const WORKER_POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Snapshot of the player's current activity sent to Discord.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PresenceSnapshot {
    pub details: Option<String>,
    pub state: Option<String>,
    pub party: Option<(i32, i32)>,
    pub join_address: Option<SocketAddr>,
    pub start_timestamp: Option<i64>,
    pub large_image: Option<String>,
    pub large_text: Option<String>,
    pub small_image: Option<String>,
    pub small_text: Option<String>,
}

/// Live server metadata used to construct a Rich Presence snapshot.
#[derive(Debug, Clone, Copy)]
pub struct LivePresence<'a> {
    pub server_name: &'a str,
    pub address: &'a str,
    pub map_name: &'a str,
    pub team_score: (i16, i16),
    pub players: usize,
    pub max_players: usize,
    pub local_team: Option<&'a str>,
    pub local_kd: Option<(i16, i16)>,
}

/// User-configurable visibility options for Discord Rich Presence.
#[derive(Debug, Clone, Copy)]
pub struct PresenceOptions {
    pub show_server: bool,
    pub show_score: bool,
    pub show_players: bool,
}

impl Default for PresenceOptions {
    fn default() -> Self {
        Self {
            show_server: true,
            show_score: true,
            show_players: true,
        }
    }
}

impl PresenceSnapshot {
    pub fn main_menu(start_timestamp: Option<i64>, catalog: &i18n::Catalog) -> Self {
        Self {
            details: Some(catalog.t(i18n::Key::DiscordMainMenu).to_owned()),
            start_timestamp,
            ..Self::default()
        }
    }

    pub fn connecting(target: &str, start_timestamp: Option<i64>, catalog: &i18n::Catalog) -> Self {
        let state = if target.trim().is_empty() {
            None
        } else {
            Some(truncate_field(target.trim(), PROFILE_LINE_CHARS))
        };
        Self {
            details: Some(catalog.t(i18n::Key::DiscordConnecting).to_owned()),
            state,
            start_timestamp,
            ..Self::default()
        }
    }

    pub fn live(
        info: &LivePresence<'_>,
        start_timestamp: Option<i64>,
        opts: PresenceOptions,
        catalog: &i18n::Catalog,
    ) -> Self {
        let map = clean_map_name(info.map_name);

        let team = info
            .local_team
            .filter(|_| opts.show_score)
            .and_then(|team| team_asset(team, catalog));

        let (small_image, small_text) = match team {
            Some((key, label)) => (Some(key.to_owned()), Some(label.to_owned())),
            None => (None, None),
        };

        let server = if opts.show_server {
            let raw = if info.server_name.trim().is_empty() {
                info.address.trim()
            } else {
                info.server_name.trim()
            };
            let clean = raw.split_whitespace().collect::<Vec<_>>().join(" ");
            (!clean.is_empty()).then_some(clean)
        } else {
            None
        };

        let party = (opts.show_players && info.players > 0 && info.max_players > 0).then(|| {
            (
                info.players.min(info.max_players) as i32,
                info.max_players as i32,
            )
        });

        let (details, state) = match server {
            Some(server) => {
                let details = match team {
                    Some(("spectator", label)) => format!("{label} • {server}"),
                    _ => server,
                };
                let state = if !map.is_empty() {
                    Some(map.clone())
                } else if party.is_some() {
                    Some(catalog.t(i18n::Key::DiscordInGame).to_owned())
                } else {
                    None
                };
                (details, state)
            }
            None => {
                let details = match (team, map.is_empty()) {
                    (Some(("spectator", label)), true) => label.to_owned(),
                    (Some(("spectator", label)), false) => format!("{label} • {map}"),
                    (_, true) => catalog.t(i18n::Key::DiscordInGame).to_owned(),
                    (_, false) => i18n::tr!(catalog, i18n::Key::DiscordPlayingMap, map = map),
                };
                let state = party
                    .is_some()
                    .then(|| catalog.t(i18n::Key::DiscordInGame).to_owned());
                (details, state)
            }
        };
        let state = state.map(|text| truncate_field(&text, PROFILE_LINE_CHARS));

        let join_address = if cfg!(target_os = "linux")
            && opts.show_server
            && party.is_some_and(|(current, max)| current < max)
        {
            info.address
                .parse()
                .ok()
                .filter(|address| public_game_address(*address))
        } else {
            None
        };

        Self {
            details: Some(truncate_field(&details, PROFILE_LINE_CHARS)),
            state,
            party,
            join_address,
            start_timestamp,
            large_image: None,
            large_text: None,
            small_image,
            small_text,
        }
    }

    pub fn demo(label: &str, start_timestamp: Option<i64>, catalog: &i18n::Catalog) -> Self {
        let clean = clean_map_name(label);
        Self {
            details: Some(catalog.t(i18n::Key::DiscordWatchingDemo).to_owned()),
            state: (!clean.is_empty()).then(|| truncate_field(&clean, PROFILE_LINE_CHARS)),
            start_timestamp,
            small_image: Some("demo".to_owned()),
            small_text: Some(catalog.t(i18n::Key::DiscordWatchingDemo).to_owned()),
            ..Self::default()
        }
    }

    pub fn local_map(
        map_name: &str,
        start_timestamp: Option<i64>,
        catalog: &i18n::Catalog,
    ) -> Self {
        let clean = clean_map_name(map_name);
        Self {
            details: Some(catalog.t(i18n::Key::DiscordExploringMap).to_owned()),
            state: (!clean.is_empty()).then(|| truncate_field(&clean, PROFILE_LINE_CHARS)),
            start_timestamp,
            ..Self::default()
        }
    }
}

/// Strips `maps/` prefix and `.bsp`/`.dem` suffix from a map or demo path.
pub fn clean_map_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let after_slash = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let stripped = after_slash
        .strip_suffix(".bsp")
        .or_else(|| after_slash.strip_suffix(".BSP"))
        .or_else(|| after_slash.strip_suffix(".dem"))
        .or_else(|| after_slash.strip_suffix(".DEM"))
        .unwrap_or(after_slash);
    stripped.trim().to_string()
}

/// Current Unix timestamp in seconds, suitable for Discord `Timestamps::start`.
pub fn unix_timestamp_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn team_asset<'a>(team: &str, catalog: &'a i18n::Catalog) -> Option<(&'static str, &'a str)> {
    match team.trim().to_ascii_uppercase().as_str() {
        "CT" => Some(("team_ct", catalog.t(i18n::Key::HudCounterTerrorists))),
        "TERRORIST" | "T" => Some(("team_t", catalog.t(i18n::Key::HudTerrorists))),
        "SPECTATOR" | "SPEC" => Some(("spectator", catalog.t(i18n::Key::DiscordSpectating))),
        _ => None,
    }
}

fn truncate_field(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn resolve_app_id() -> String {
    std::env::var("RUSTCLIENT_DISCORD_APP_ID")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| DEFAULT_APP_ID.to_string())
}

// Invites carry only a version and the public server endpoint, never credentials.
const JOIN_SECRET_PREFIX: &str = "rustclient:v1:";

fn public_game_address(address: SocketAddr) -> bool {
    if address.port() == 0 {
        return false;
    }
    match address.ip() {
        std::net::IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_documentation()
                && !matches!(
                    (a, b, c),
                    (0 | 224..=255, _, _) | (100, 64..=127, _) | (192, 0, 0) | (198, 18..=19, _)
                )
        }
        std::net::IpAddr::V6(ip) => {
            let segments = ip.segments();
            segments[0] & 0xe000 == 0x2000
                && segments[..2] != [0x2001, 0x0db8]
                && matches!(address, SocketAddr::V6(addr) if addr.scope_id() == 0 && addr.flowinfo() == 0)
        }
    }
}

#[cfg(target_os = "linux")]
fn parse_join_secret(secret: &str) -> Option<SocketAddr> {
    let address = secret.strip_prefix(JOIN_SECRET_PREFIX)?.parse().ok()?;
    public_game_address(address).then_some(address)
}

#[cfg(target_os = "linux")]
pub fn parse_client_url(url: &str) -> Option<Option<SocketAddr>> {
    let rest = url
        .strip_prefix("rustclient://")
        .or_else(|| url.strip_prefix("steam://"))?;
    let (action, target) = rest.split_once('/').unwrap_or((rest, ""));
    match action {
        "open" if target.is_empty() => Some(None),
        "connect" => {
            let target = target.strip_suffix('/').unwrap_or(target);
            if target.is_empty() || target.contains(['/', '?', '#', '@']) {
                return None;
            }
            let address = target.parse().ok()?;
            (url.starts_with("steam://") || public_game_address(address)).then_some(Some(address))
        }
        _ => None,
    }
}

#[cfg(target_os = "linux")]
pub fn is_launch_url(url: &str) -> bool {
    url.starts_with(&format!("discord-{}://", resolve_app_id()))
}

#[cfg(target_os = "linux")]
pub fn register_launch_handler() -> Result<(), Box<dyn std::error::Error>> {
    use std::{env, fs, os::unix::fs::PermissionsExt, path::PathBuf, process};

    let app_id = resolve_app_id();
    if app_id.is_empty() || !app_id.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("Invalid Discord Application ID".into());
    }
    let exe = env::current_exe()?;
    let exe = exe.to_str().ok_or("RustClient path must be UTF-8")?;
    if exe.contains(['\n', '\r', '\t']) {
        return Err("RustClient path contains a control character".into());
    }
    let mut quoted_exe = String::new();
    for ch in exe.chars() {
        match ch {
            '\\' => quoted_exe.push_str(r"\\"),
            '"' | '`' | '$' => {
                quoted_exe.push_str(r"\");
                quoted_exe.push(ch);
            }
            '%' => quoted_exe.push_str("%%"),
            _ => quoted_exe.push(ch),
        }
    }
    let data_dir = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .ok_or("Could not locate the user desktop application directory")?;
    let applications = data_dir.join("applications");
    fs::create_dir_all(&applications)?;
    let icon_dir = data_dir.join("icons/hicolor/256x256/apps");
    fs::create_dir_all(&icon_dir)?;
    let icon_file = icon_dir.join("rustclient.png");
    fs::write(&icon_file, include_bytes!("../assets/rustclient-logo.png"))?;
    let app_mime = "x-scheme-handler/rustclient";
    let steam_mime = "x-scheme-handler/steam";
    let discord_mime = format!("x-scheme-handler/discord-{app_id}");
    let mime_dir = data_dir.join("mime");
    let packages = mime_dir.join("packages");
    fs::create_dir_all(&packages)?;
    fs::write(
        packages.join("rustclient.xml"),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<mime-info xmlns=\"http://www.freedesktop.org/standards/shared-mime-info\"><mime-type type=\"{app_mime}\"><comment>RustClient link</comment></mime-type><mime-type type=\"{discord_mime}\"><comment>RustClient Discord invite</comment></mime-type></mime-info>\n"
        ),
    )?;
    let mime_status = process::Command::new("update-mime-database")
        .arg(&mime_dir)
        .status()?;
    if !mime_status.success() {
        return Err(format!("update-mime-database failed with {mime_status}").into());
    }
    let name = "rustclient.desktop";
    let desktop_file = applications.join(&name);
    let legacy_file = applications.join(format!("rustclient-discord-{app_id}.desktop"));
    if legacy_file != desktop_file {
        let _ = fs::remove_file(legacy_file);
    }
    fs::write(
        &desktop_file,
        format!(
            "[Desktop Entry]\nType=Application\nName=RustClient\nGenericName=Counter-Strike 1.6\nComment=Counter-Strike 1.6 client\nIcon={}\nExec=\"{quoted_exe}\" --rustclient-url %u\nTryExec={exe}\nTerminal=false\nCategories=Game;\nStartupWMClass=rustclient\nMimeType={app_mime};{steam_mime};{discord_mime};\n",
            icon_file.display()
        ),
    )?;
    let mut permissions = fs::metadata(&desktop_file)?.permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&desktop_file, permissions)?;
    for mime in [app_mime.to_owned(), steam_mime.to_owned(), discord_mime] {
        let status = process::Command::new("xdg-mime")
            .args(["default", name, &mime])
            .status()?;
        if !status.success() {
            return Err(format!("xdg-mime failed for {mime} with {status}").into());
        }
    }
    let desktop_status = process::Command::new("update-desktop-database")
        .arg(&applications)
        .status()?;
    if !desktop_status.success() {
        return Err(format!("update-desktop-database failed with {desktop_status}").into());
    }
    Ok(())
}

enum Command {
    Update(Option<PresenceSnapshot>),
    Shutdown,
}

struct Worker {
    tx: Sender<Command>,
    joins: mpsc::Receiver<SocketAddr>,
    _handle: JoinHandle<()>,
}

/// Non-blocking Discord Rich Presence manager owned by the main shell.
pub struct DiscordRpc {
    app_id: String,
    worker: Option<Worker>,
    last_requested: Option<PresenceSnapshot>,
}

impl DiscordRpc {
    /// Creates a new Discord RPC manager. When `enabled` is false (for example
    /// in `--check` headless mode or when `discord_rpc 0` is set), no
    /// background thread or IPC socket is created.
    pub fn new(enabled: bool) -> Self {
        let mut rpc = Self {
            app_id: resolve_app_id(),
            worker: None,
            last_requested: None,
        };
        if enabled {
            rpc.start_worker();
        }
        rpc
    }

    #[cfg(test)]
    pub fn is_enabled(&self) -> bool {
        self.worker.is_some()
    }

    /// Enables or disables Discord RPC at runtime (e.g. via `discord_rpc`).
    pub fn set_enabled(&mut self, enabled: bool) {
        if enabled && self.worker.is_none() {
            self.start_worker();
            if let (Some(worker), Some(snapshot)) = (&self.worker, &self.last_requested) {
                let _ = worker.tx.send(Command::Update(Some(snapshot.clone())));
            }
        } else if !enabled && let Some(worker) = self.worker.take() {
            self.last_requested = None;
            let _ = worker.tx.send(Command::Shutdown);
        }
    }

    /// Submits a new presence snapshot if it differs from the previous one.
    pub fn update(&mut self, snapshot: PresenceSnapshot) {
        if self.last_requested.as_ref() == Some(&snapshot) {
            return;
        }
        self.last_requested = Some(snapshot.clone());
        if let Some(worker) = &self.worker {
            let _ = worker.tx.send(Command::Update(Some(snapshot)));
        }
    }

    pub fn clear(&mut self) {
        if self.last_requested.take().is_some()
            && let Some(worker) = &self.worker
        {
            let _ = worker.tx.send(Command::Update(None));
        }
    }

    pub fn take_join(&self) -> Option<SocketAddr> {
        self.worker.as_ref()?.joins.try_iter().last()
    }

    fn start_worker(&mut self) {
        let (tx, rx) = mpsc::channel();
        let (join_tx, joins) = mpsc::sync_channel(4);
        let app_id = self.app_id.clone();
        let handle = thread::Builder::new()
            .name("discord-rpc".to_string())
            .spawn(move || worker_loop(&app_id, rx, join_tx));
        if let Ok(handle) = handle {
            self.worker = Some(Worker {
                tx,
                joins,
                _handle: handle,
            });
        }
    }
}

impl Drop for DiscordRpc {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = worker.tx.send(Command::Shutdown);
        }
    }
}

fn worker_loop(
    app_id: &str,
    rx: mpsc::Receiver<Command>,
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))] joins: SyncSender<SocketAddr>,
) {
    let mut client: Option<DiscordIpcClient> = None;
    let mut connected = false;
    let mut next_connect_attempt = Instant::now();
    let mut last_send: Option<Instant> = None;
    let mut desired: Option<PresenceSnapshot> = None;
    let mut last_sent: Option<PresenceSnapshot> = None;

    loop {
        match rx.recv_timeout(WORKER_POLL_INTERVAL) {
            Ok(Command::Update(snapshot)) => {
                desired = snapshot;
            }
            Ok(Command::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                if connected && let Some(ipc) = client.as_mut() {
                    let _ = ipc.clear_activity();
                    let _ = ipc.close();
                }
                break;
            }
            Err(RecvTimeoutError::Timeout) => {}
        }

        // Drain any burst of queued commands so we only act on the latest state.
        let mut shutting_down = false;
        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                Command::Update(snapshot) => {
                    desired = snapshot;
                }
                Command::Shutdown => {
                    shutting_down = true;
                    break;
                }
            }
        }
        if shutting_down {
            if connected && let Some(ipc) = client.as_mut() {
                let _ = ipc.clear_activity();
                let _ = ipc.close();
            }
            break;
        }

        let now = Instant::now();

        // An invite launch needs IPC even when presence publishing is disabled.
        if !connected && now >= next_connect_attempt {
            let mut ipc = DiscordIpcClient::new(app_id);
            let result = ipc.connect();
            #[cfg(target_os = "linux")]
            let result = result.and_then(|()| ipc.subscribe_to_joins());
            if result.is_ok() {
                client = Some(ipc);
                connected = true;
                last_sent = None;
            } else {
                next_connect_attempt = now + RECONNECT_INTERVAL;
            }
        }

        if !connected {
            continue;
        }

        #[cfg(target_os = "linux")]
        if let Some(ipc) = client.as_mut()
            && ipc.poll_joins(&joins).is_err()
        {
            let _ = ipc.close();
            connected = false;
            client = None;
            next_connect_attempt = now + RECONNECT_INTERVAL;
            continue;
        }

        if last_sent == desired {
            continue;
        }
        if let Some(prev) = last_send
            && now.duration_since(prev) < MIN_UPDATE_INTERVAL
        {
            continue;
        }

        if let Some(ipc) = client.as_mut() {
            let result = match desired.as_ref() {
                Some(snapshot) => send_snapshot(ipc, app_id, snapshot),
                None => ipc.clear_activity().map_err(Into::into),
            };
            if result.is_ok() {
                last_sent = desired.clone();
                last_send = Some(now);
            } else {
                let _ = ipc.close();
                connected = false;
                client = None;
                last_sent = None;
                next_connect_attempt = now + RECONNECT_INTERVAL;
            }
        }
    }
}

fn send_snapshot(
    ipc: &mut DiscordIpcClient,
    app_id: &str,
    snapshot: &PresenceSnapshot,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut act = activity::Activity::new().activity_type(activity::ActivityType::Playing);
    if let Some(details) = snapshot.details.as_deref() {
        act = act.details(details);
    }
    if let Some(state) = snapshot.state.as_deref() {
        act = act.state(state);
    }
    if let Some((current, max)) = snapshot.party {
        let mut party = activity::Party::new().size([current, max]);
        if let Some(address) = snapshot.join_address {
            let endpoint = address.to_string();
            party = party.id(format!("rustclient-{:x}", md5::compute(&endpoint)));
            act = act
                .secrets(activity::Secrets::new().join(format!("{JOIN_SECRET_PREFIX}{endpoint}")));
        }
        act = act.party(party);
    }
    if let Some(start) = snapshot.start_timestamp {
        act = act.timestamps(activity::Timestamps::new().start(start));
    }

    let logo = if app_id == DEFAULT_APP_ID {
        APP_ICON_URL
    } else {
        LOGO_ASSET_KEY
    };
    let mut assets = activity::Assets::new()
        .large_image(snapshot.large_image.as_deref().unwrap_or(logo))
        .large_text(snapshot.large_text.as_deref().unwrap_or(LOGO_TEXT));
    if let Some(img) = snapshot.small_image.as_deref() {
        assets = assets.small_image(img);
        if let Some(text) = snapshot.small_text.as_deref() {
            assets = assets.small_text(text);
        }
    }
    act = act.assets(assets);

    #[cfg(target_os = "linux")]
    if snapshot.join_address.is_some() {
        return ipc.set_join_activity(act).map_err(Into::into);
    }
    ipc.set_activity(act)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_map_name_strips_dirs_and_extensions() {
        assert_eq!(clean_map_name("maps/de_dust2.bsp"), "de_dust2");
        assert_eq!(clean_map_name("maps\\cs_office.BSP"), "cs_office");
        assert_eq!(clean_map_name("/tmp/match.dem"), "match");
        assert_eq!(clean_map_name("  de_inferno  "), "de_inferno");
        assert_eq!(clean_map_name(""), "");
    }

    #[test]
    fn live_snapshot_includes_server_map_score_kd_and_party() {
        let snap = PresenceSnapshot::live(
            &LivePresence {
                server_name: "Classic Public #1",
                address: "127.0.0.1:27015",
                map_name: "maps/de_dust2.bsp",
                team_score: (5, 7),
                players: 14,
                max_players: 32,
                local_team: Some("CT"),
                local_kd: Some((14, 6)),
            },
            Some(1_700_000_000),
            PresenceOptions::default(),
            i18n::I18n::load("en", None).active(),
        );
        assert_eq!(snap.details.as_deref(), Some("Classic Public #1"));
        assert_eq!(snap.state.as_deref(), Some("de_dust2"));
        assert_eq!(snap.party, Some((14, 32)));
        assert_eq!(snap.start_timestamp, Some(1_700_000_000));
        assert_eq!(snap.large_text, None);
        assert_eq!(snap.small_image.as_deref(), Some("team_ct"));
        assert_eq!(snap.small_text.as_deref(), Some("Counter-Terrorists"));
    }

    #[test]
    fn live_snapshot_respects_privacy_toggles() {
        let snap = PresenceSnapshot::live(
            &LivePresence {
                server_name: "Private Scrim Server",
                address: "10.0.0.5:27015",
                map_name: "maps/de_nuke.bsp",
                team_score: (8, 4),
                players: 10,
                max_players: 10,
                local_team: Some("TERRORIST"),
                local_kd: Some((9, 3)),
            },
            None,
            PresenceOptions {
                show_server: false,
                show_score: false,
                show_players: false,
            },
            i18n::I18n::load("en", None).active(),
        );
        assert_eq!(snap.details.as_deref(), Some("Playing de_nuke"));
        assert_eq!(snap.state, None);
        assert_eq!(snap.party, None);
        assert_eq!(snap.start_timestamp, None);
        assert_eq!(snap.small_image, None);
        assert_eq!(snap.small_text, None);
    }

    #[test]
    fn demo_and_live_roles_use_registered_asset_keys() {
        let i18n = i18n::I18n::load("en", None);
        let catalog = i18n.active();
        let mut info = LivePresence {
            server_name: "",
            address: "10.0.0.5:27015",
            map_name: "de_dust2",
            team_score: (0, 0),
            players: 0,
            max_players: 32,
            local_team: Some("TERRORIST"),
            local_kd: None,
        };
        let t = PresenceSnapshot::live(&info, None, PresenceOptions::default(), catalog);
        assert_eq!(t.small_image.as_deref(), Some("team_t"));
        assert_eq!(t.party, None);

        info.local_team = Some("SPECTATOR");
        let spectator = PresenceSnapshot::live(&info, None, PresenceOptions::default(), catalog);
        assert_eq!(
            spectator.details.as_deref(),
            Some("Spectating • 10.0.0.5:27015")
        );
        assert_eq!(spectator.state.as_deref(), Some("de_dust2"));
        assert_eq!(spectator.small_image.as_deref(), Some("spectator"));

        let demo = PresenceSnapshot::demo("/tmp/match.dem", None, catalog);
        assert_eq!(demo.state.as_deref(), Some("match"));
        assert_eq!(demo.small_image.as_deref(), Some("demo"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn client_url_accepts_open_and_valid_connect_targets_only() {
        assert_eq!(parse_client_url("rustclient://open"), Some(None));
        assert_eq!(
            parse_client_url("rustclient://connect/8.8.8.8:27015"),
            Some(Some("8.8.8.8:27015".parse().unwrap()))
        );
        assert_eq!(
            parse_client_url("rustclient://connect/[2001:4860:4860::8888]:27015"),
            Some(Some("[2001:4860:4860::8888]:27015".parse().unwrap()))
        );
        for url in [
            "rustclient://run",
            "rustclient://connect/",
            "rustclient://connect/127.0.0.1:27015",
            "rustclient://connect/8.8.8.8:0",
            "rustclient://connect/8.8.8.8:27015?password=x",
            "rustclient://connect/user@8.8.8.8:27015",
        ] {
            assert_eq!(parse_client_url(url), None, "{url}");
        }
        // Steam's own links are trusted for any address, LAN included.
        assert_eq!(
            parse_client_url("steam://connect/8.8.8.8:27015"),
            Some(Some("8.8.8.8:27015".parse().unwrap()))
        );
        assert_eq!(
            parse_client_url("steam://connect/192.168.1.10:27015"),
            Some(Some("192.168.1.10:27015".parse().unwrap()))
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn invite_requires_a_public_endpoint_visibility_and_an_open_slot() {
        let i18n = i18n::I18n::load("en", None);
        let catalog = i18n.active();
        let mut info = LivePresence {
            server_name: "Public test",
            address: "8.8.8.8:27015",
            map_name: "de_dust2",
            team_score: (0, 0),
            players: 15,
            max_players: 16,
            local_team: None,
            local_kd: None,
        };
        let mut opts = PresenceOptions::default();
        let snapshot =
            |info: LivePresence<'_>, opts| PresenceSnapshot::live(&info, None, opts, catalog);
        assert_eq!(snapshot(info, opts).join_address, info.address.parse().ok());
        opts.show_server = false;
        assert_eq!(snapshot(info, opts).join_address, None);
        opts.show_server = true;
        opts.show_players = false;
        assert_eq!(snapshot(info, opts).join_address, None);
        opts.show_players = true;
        info.players = 16;
        assert_eq!(snapshot(info, opts).join_address, None);
        info.players = 15;
        info.address = "192.168.1.1:27015";
        assert_eq!(snapshot(info, opts).join_address, None);

        for secret in [
            "8.8.8.8:27015",
            "rustclient:v2:8.8.8.8:27015",
            "rustclient:v1:8.8.8.8:0",
            "rustclient:v1:[::ffff:127.0.0.1]:27015",
            "rustclient:v1:8.8.8.8:27015;quit",
        ] {
            assert_eq!(parse_join_secret(secret), None);
        }
    }

    #[test]
    fn presence_uses_client_language_only_when_enabled() {
        let i18n = i18n::I18n::load("ru", None);
        let english = PresenceSnapshot::main_menu(None, i18n.catalog_for(false));
        let localized = PresenceSnapshot::main_menu(None, i18n.catalog_for(true));
        assert_eq!(english.details.as_deref(), Some("In Main Menu"));
        assert_eq!(localized.details.as_deref(), Some("В главном меню"));
    }

    #[test]
    fn disabled_rpc_does_not_spawn_worker() {
        let mut rpc = DiscordRpc::new(false);
        assert!(!rpc.is_enabled());
        rpc.update(PresenceSnapshot::main_menu(
            None,
            i18n::I18n::load("en", None).active(),
        ));
        assert!(!rpc.is_enabled());
    }
}
