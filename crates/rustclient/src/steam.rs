//! Steam auth tickets for protocol-48 connect packets.
//!
//! GoldSrc servers (and ReUnion with `cid_NoSteam48` set to reject) require a
//! real `InitiateGameConnection` blob after the connect string. The Half-Life
//! install ships a 32-bit `libsteam_api.so`; this loads a 64-bit copy from a
//! Steamworks redistributable or another Steam game when available.

use std::ffi::{c_char, c_void};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use libloading::Library;

const APP_ID: &str = "10";
/// ReHLDS copies at most 1023 ticket bytes from the connect packet.
const MAX_TICKET: usize = 1023;
const TICKET_BUFFER: usize = 2048;

type SteamApiInit = unsafe extern "C" fn() -> bool;
type SteamApiShutdown = unsafe extern "C" fn();
type SteamUserFn = unsafe extern "C" fn() -> *mut c_void;
type FindUserInterface =
    unsafe extern "C" fn(h_steam_user: i32, version: *const c_char) -> *mut c_void;
type GetHSteamUser = unsafe extern "C" fn() -> i32;
type UserBool = unsafe extern "C" fn(*mut c_void) -> bool;
type InitiateGameConnection = unsafe extern "C" fn(
    *mut c_void,
    *mut u8,
    i32,
    u64,
    u32,
    u16,
    bool,
) -> i32;
type TerminateGameConnection = unsafe extern "C" fn(*mut c_void, u32, u16);

struct Api {
    _library: Library,
    user: *mut c_void,
    initiate: InitiateGameConnection,
    terminate: TerminateGameConnection,
    logged_on: UserBool,
}

// libsteam_api handles are process-global; the Mutex serialises our use.
unsafe impl Send for Api {}

static API: Mutex<Option<Api>> = Mutex::new(None);

fn library_candidates(game_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(path) = std::env::var("RUSTCLIENT_STEAM_API") {
        paths.push(PathBuf::from(path));
    }
    if let Some(game_dir) = game_dir {
        // <common>/<game>/cstrike → <common>
        if let Some(common) = game_dir.parent().and_then(Path::parent) {
            for relative in [
                "Counter-Strike Source/bin/linux64/libsteam_api.so",
                "Half-Life 2/bin/linux64/libsteam_api.so",
                "Steamworks SDK Redist/lib/linux64/libsteam_api.so",
            ] {
                paths.push(common.join(relative));
            }
            // Also try the 32-bit HL copy last (fails to load on x86_64).
            paths.push(common.join("Half-Life/libsteam_api.so"));
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        for root in [".steam/steam", ".steam/debian-installation", ".local/share/Steam"] {
            let common = home.join(root).join("steamapps/common");
            paths.push(
                common.join("Counter-Strike Source/bin/linux64/libsteam_api.so"),
            );
            paths.push(common.join("Half-Life 2/bin/linux64/libsteam_api.so"));
        }
    }
    paths
}

fn load_user(library: &Library) -> Result<*mut c_void, String> {
    unsafe {
        for symbol in [b"SteamAPI_SteamUser_v023\0", b"SteamAPI_SteamUser_v021\0"] {
            if let Ok(func) = library.get::<SteamUserFn>(symbol) {
                let user = func();
                if !user.is_null() {
                    return Ok(user);
                }
            }
        }
        let find: libloading::Symbol<FindUserInterface> = library
            .get(b"SteamInternal_FindOrCreateUserInterface\0")
            .map_err(|error| error.to_string())?;
        let get_user: libloading::Symbol<GetHSteamUser> = library
            .get(b"SteamAPI_GetHSteamUser\0")
            .map_err(|error| error.to_string())?;
        for version in [c"SteamUser023", c"SteamUser021", c"SteamUser017", c"SteamUser016"] {
            let user = find(get_user(), version.as_ptr());
            if !user.is_null() {
                return Ok(user);
            }
        }
    }
    Err("SteamUser interface is unavailable".into())
}

fn ensure_api(game_dir: Option<&Path>) -> Result<(), String> {
    let mut slot = API.lock().map_err(|_| "steam api lock poisoned")?;
    if slot.is_some() {
        return Ok(());
    }
    // NextClient unsets SteamAppId so the engine can write steam_appid.txt (10).
    // We write the file ourselves and still set the env as a fallback.
    let _ = std::fs::write("steam_appid.txt", "10\n");
    // SAFETY: set only before we talk to Steam; single-threaded init path.
    unsafe {
        std::env::set_var("SteamAppId", APP_ID);
        std::env::set_var("SteamGameId", APP_ID);
    }

    let mut last_error = String::from("no libsteam_api.so found");
    for path in library_candidates(game_dir) {
        if !path.is_file() {
            continue;
        }
        match unsafe { Library::new(&path) } {
            Ok(library) => {
                let init: libloading::Symbol<SteamApiInit> = unsafe {
                    library
                        .get(b"SteamAPI_Init\0")
                        .map_err(|error| error.to_string())?
                };
                if !unsafe { init() } {
                    last_error = format!(
                        "SteamAPI_Init failed using {} (is Steam running and logged in?)",
                        path.display()
                    );
                    continue;
                }
                let user = match load_user(&library) {
                    Ok(user) => user,
                    Err(error) => {
                        if let Ok(shutdown) =
                            unsafe { library.get::<SteamApiShutdown>(b"SteamAPI_Shutdown\0") }
                        {
                            unsafe { shutdown() };
                        }
                        last_error = error;
                        continue;
                    }
                };
                let initiate: InitiateGameConnection = *unsafe {
                    library
                        .get(b"SteamAPI_ISteamUser_InitiateGameConnection_DEPRECATED\0")
                        .map_err(|error| error.to_string())?
                };
                let terminate: TerminateGameConnection = *unsafe {
                    library
                        .get(b"SteamAPI_ISteamUser_TerminateGameConnection_DEPRECATED\0")
                        .map_err(|error| error.to_string())?
                };
                let logged_on: UserBool = *unsafe {
                    library
                        .get(b"SteamAPI_ISteamUser_BLoggedOn\0")
                        .map_err(|error| error.to_string())?
                };
                if !unsafe { logged_on(user) } {
                    if let Ok(shutdown) =
                        unsafe { library.get::<SteamApiShutdown>(b"SteamAPI_Shutdown\0") }
                    {
                        unsafe { shutdown() };
                    }
                    last_error = "Steam reports you are not logged on".into();
                    continue;
                }
                println!("Steam auth ready ({})", path.display());
                *slot = Some(Api {
                    _library: library,
                    user,
                    initiate,
                    terminate,
                    logged_on,
                });
                return Ok(());
            }
            Err(error) => {
                last_error = format!("{}: {error}", path.display());
            }
        }
    }
    Err(last_error)
}

fn ipv4_parts(address: SocketAddr) -> Result<(u32, u16), String> {
    match address {
        SocketAddr::V4(address) => Ok((u32::from(*address.ip()), address.port())),
        SocketAddr::V6(_) => Err("Steam auth needs an IPv4 server address".into()),
    }
}

/// Game-server SteamIDs sit in account-type GameServer / AnonGameServer.
/// Challenge replies sometimes carry `1` (or other junk) when the GS is not
/// logged on to Steam — pass `k_steamIDNil` (0) like the Steamworks docs say.
fn usable_game_server_id(id: u64) -> u64 {
    // Bits 52..55 are the account type; 3 = GameServer, 4 = AnonGameServer.
    let account_type = (id >> 52) & 0xF;
    if id > 1 && (account_type == 3 || account_type == 4) {
        id
    } else {
        0
    }
}

/// Builds the auth blob appended after the connect string's newline.
pub fn game_connection_ticket(
    game_dir: Option<&Path>,
    server: SocketAddr,
    server_steam_id: u64,
    secure: bool,
) -> Result<Vec<u8>, String> {
    ensure_api(game_dir)?;
    // Match NextClient: prefer steam_appid.txt so Steam binds to CS (10), not HL (70).
    if let Err(error) = std::fs::write("steam_appid.txt", "10\n") {
        eprintln!("steam_appid.txt: {error}");
    }
    let (ip, port) = ipv4_parts(server)?;
    let gs_id = usable_game_server_id(server_steam_id);
    if gs_id != server_steam_id {
        println!(
            "Steam GS id {server_steam_id} looks invalid — using nil for InitiateGameConnection"
        );
    }
    let slot = API.lock().map_err(|_| "steam api lock poisoned")?;
    let api = slot.as_ref().ok_or("steam api not initialised")?;
    if !unsafe { (api.logged_on)(api.user) } {
        return Err("Steam reports you are not logged on".into());
    }
    let mut buffer = vec![0u8; TICKET_BUFFER];
    let length = unsafe {
        (api.initiate)(
            api.user,
            buffer.as_mut_ptr(),
            buffer.len() as i32,
            gs_id,
            ip,
            port,
            secure,
        )
    };
    if length <= 0 {
        return Err("Steam InitiateGameConnection returned no ticket".into());
    }
    let length = length as usize;
    if length > MAX_TICKET {
        return Err(format!(
            "Steam ticket is {length} bytes; servers accept at most {MAX_TICKET}"
        ));
    }
    buffer.truncate(length);
    Ok(buffer)
}

/// Matches `TerminateGameConnection` after a disconnect or failed join.
pub fn terminate_connection(server: SocketAddr) {
    let Ok(slot) = API.lock() else {
        return;
    };
    let Some(api) = slot.as_ref() else {
        return;
    };
    let Ok((ip, port)) = ipv4_parts(server) else {
        return;
    };
    unsafe {
        (api.terminate)(api.user, ip, port);
    }
}

/// Parsed fields from `A00000000 <challenge> [auth [steamid vac]]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Challenge {
    pub number: u32,
    pub auth: u32,
    pub server_steam_id: u64,
    pub secure: bool,
}

impl Challenge {
    pub fn parse(reply: &str) -> Option<Self> {
        let mut parts = reply.split_whitespace();
        let _header = parts.next()?;
        let number = parts.next()?.parse().ok()?;
        let auth = parts.next().and_then(|value| value.parse().ok()).unwrap_or(2);
        let server_steam_id = parts
            .next()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        let secure = parts
            .next()
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or(0)
            != 0;
        Some(Self {
            number,
            auth,
            server_steam_id,
            secure,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_steam_challenge_fields() {
        let challenge = Challenge::parse("A00000000 42 3 90123456789012345 1\n").unwrap();
        assert_eq!(
            challenge,
            Challenge {
                number: 42,
                auth: 3,
                server_steam_id: 90123456789012345,
                secure: true,
            }
        );
    }

    #[test]
    fn parses_legacy_challenge_without_steam_fields() {
        let challenge = Challenge::parse("A00000000 7\n").unwrap();
        assert_eq!(challenge.number, 7);
        assert_eq!(challenge.auth, 2);
        assert!(!challenge.secure);
    }

    #[test]
    fn rejects_placeholder_game_server_ids() {
        assert_eq!(usable_game_server_id(0), 0);
        assert_eq!(usable_game_server_id(1), 0);
        // Real anon game server id sample (universe public, type anon GS).
        let sample = (1u64 << 56) | (4u64 << 52) | 12345;
        assert_eq!(usable_game_server_id(sample), sample);
    }
}
