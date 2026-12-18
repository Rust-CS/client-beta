//! Steam auth tickets for protocol-48 connect packets.
//!
//! GoldSrc servers (and ReUnion with `cid_NoSteam48` set to reject) require a
//! real `InitiateGameConnection` blob after the connect string. The Half-Life
//! install ships a 32-bit `libsteam_api.so`; this loads a 64-bit copy from a
//! Steamworks redistributable or another Steam game when available. The Windows
//! client carries its own copy.

use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use libloading::Library;

const APP_ID: &str = "10";
/// ReHLDS copies at most 1023 ticket bytes from the connect packet.
const MAX_TICKET: usize = 1023;
const TICKET_BUFFER: usize = 2048;

type SteamApiInit = unsafe extern "C" fn() -> bool;
type SteamApiShutdown = unsafe extern "C" fn();
type SteamApiRunCallbacks = unsafe extern "C" fn();
type SteamUserFn = unsafe extern "C" fn() -> *mut c_void;
type FindUserInterface =
    unsafe extern "C" fn(h_steam_user: i32, version: *const c_char) -> *mut c_void;
type GetHSteamUser = unsafe extern "C" fn() -> i32;
type UserBool = unsafe extern "C" fn(*mut c_void) -> bool;
type UserSteamId = unsafe extern "C" fn(*mut c_void) -> u64;
type InitiateGameConnection =
    unsafe extern "C" fn(*mut c_void, *mut u8, i32, u64, u32, u16, bool) -> i32;
type TerminateGameConnection = unsafe extern "C" fn(*mut c_void, u32, u16);
type FriendsGetSmallAvatar = unsafe extern "C" fn(*mut c_void, u64) -> i32;
type FriendsRequestUserInfo = unsafe extern "C" fn(*mut c_void, u64, bool) -> bool;
type UtilsGetImageSize = unsafe extern "C" fn(*mut c_void, i32, *mut u32, *mut u32) -> bool;
type UtilsGetImageRgba = unsafe extern "C" fn(*mut c_void, i32, *mut u8, i32) -> bool;
type DecompressVoice =
    unsafe extern "C" fn(*mut c_void, *const u8, u32, *mut i16, u32, *mut u32, u32) -> i32;

/// Decoded RGBA Steam avatar image (typically 32x32 for small avatars).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvatarImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

enum AvatarState {
    Pending { last_poll: Instant, retries: u8 },
    Ready(Arc<AvatarImage>),
    Missing,
}

struct AvatarApi {
    friends: *mut c_void,
    utils: *mut c_void,
    get_small_avatar: FriendsGetSmallAvatar,
    request_user_info: Option<FriendsRequestUserInfo>,
    get_image_size: UtilsGetImageSize,
    get_image_rgba: UtilsGetImageRgba,
    run_callbacks: Option<SteamApiRunCallbacks>,
    last_callbacks: Instant,
    cache: HashMap<u64, AvatarState>,
}

struct Api {
    _library: Library,
    user: *mut c_void,
    initiate: InitiateGameConnection,
    terminate: TerminateGameConnection,
    logged_on: UserBool,
    get_steam_id: Option<UserSteamId>,
    run_callbacks: Option<SteamApiRunCallbacks>,
    last_callbacks: Instant,
    avatars: Option<AvatarApi>,
    decompress_voice: Option<DecompressVoice>,
}

// libsteam_api handles are process-global; the Mutex serialises our use.
unsafe impl Send for Api {}

static API: Mutex<Option<Api>> = Mutex::new(None);

#[cfg(windows)]
const STEAM_API_NAME: &str = "steam_api64.dll";
#[cfg(not(windows))]
const STEAM_API_NAME: &str = "libsteam_api.so";

/// Steam installs, most likely first.
fn steam_installs() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        use winreg::{RegKey, enums};
        // Where Steam says it is, then where it goes by default.
        [
            (
                enums::HKEY_CURRENT_USER,
                r"Software\Valve\Steam",
                "SteamPath",
            ),
            (
                enums::HKEY_LOCAL_MACHINE,
                r"SOFTWARE\WOW6432Node\Valve\Steam",
                "InstallPath",
            ),
        ]
        .into_iter()
        .filter_map(|(hive, key, value)| {
            let key = RegKey::predef(hive).open_subkey(key).ok()?;
            key.get_value::<std::ffi::OsString, _>(value).ok()
        })
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .chain(
            ["ProgramFiles(x86)", "ProgramFiles"]
                .into_iter()
                .filter_map(std::env::var_os)
                .map(|dir| PathBuf::from(dir).join("Steam")),
        )
        .collect()
    }
    #[cfg(not(windows))]
    {
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
            return Vec::new();
        };
        [
            ".steam/steam",
            ".steam/debian-installation",
            ".local/share/Steam",
        ]
        .into_iter()
        .map(|root| home.join(root))
        .collect()
    }
}

/// The folders that hold a `steamapps`: the installs, then the game libraries
/// they list, which may be on other drives.
fn steam_roots() -> Vec<PathBuf> {
    let mut roots = steam_installs();
    for index in 0..roots.len() {
        let list = roots[index].join("steamapps/libraryfolders.vdf");
        if let Ok(text) = std::fs::read(list) {
            roots.extend(library_folders(&String::from_utf8_lossy(&text)));
        }
    }
    let mut seen = std::collections::HashSet::new();
    roots.retain(|root| seen.insert(root.clone()));
    roots
}

/// The `"path"` values of a `libraryfolders.vdf`.
fn library_folders(text: &str) -> Vec<PathBuf> {
    text.lines()
        .filter_map(|line| {
            let value = line.trim().strip_prefix("\"path\"")?.trim();
            let value = value.strip_prefix('"')?.strip_suffix('"')?;
            Some(PathBuf::from(value.replace(r"\\", r"\")))
        })
        .collect()
}

/// `steamapps/common/Half-Life/cstrike` in the first Steam library that has it.
pub fn default_game_dir() -> Option<PathBuf> {
    let relative = Path::new("steamapps/common/Half-Life/cstrike");
    let roots = steam_roots();
    roots
        .iter()
        .map(|root| root.join(relative))
        .find(|dir| dir.is_dir())
        .or_else(|| {
            let dir = roots.first()?.join(relative);
            eprintln!(
                "Counter-Strike 1.6 is in none of the Steam libraries, expected {}; install it or pass --game-dir",
                dir.display()
            );
            Some(dir)
        })
}

/// Valve's signed redistributable, see `assets/steam/README.md`.
#[cfg(windows)]
static BUNDLED_LIBRARY: &[u8] = include_bytes!("../assets/steam/steam_api64.dll");

/// Writes the embedded library to the cache, as Windows loads only from disk.
#[cfg(windows)]
fn unpack_bundled_library() -> std::io::Result<PathBuf> {
    let cache = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(std::env::temp_dir);
    unpack_library(BUNDLED_LIBRARY, &cache.join("rustclient").join("steam"))
}

/// Puts `bytes` into `dir` as the Steam library, unless it is there already (a
/// running client keeps the file locked).
#[cfg(any(windows, test))]
fn unpack_library(bytes: &[u8], dir: &Path) -> std::io::Result<PathBuf> {
    let path = dir.join(STEAM_API_NAME);
    if std::fs::read(&path).is_ok_and(|current| current == bytes) {
        return Ok(path);
    }
    std::fs::create_dir_all(dir)?;
    // Renamed into place, so that no other client loads half a file.
    let partial = dir.join(format!("{STEAM_API_NAME}.{}", std::process::id()));
    let result = std::fs::write(&partial, bytes).and_then(|()| std::fs::rename(&partial, &path));
    if result.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    result.map(|()| path)
}

fn library_candidates(game_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(path) = std::env::var("RUSTCLIENT_STEAM_API") {
        paths.push(PathBuf::from(path));
    }
    // The bundled copy is known to work; other games' copies may be too old or
    // too new, so they only stand in when it cannot be written.
    #[cfg(windows)]
    match unpack_bundled_library() {
        Ok(path) => {
            paths.push(path);
            return paths;
        }
        Err(error) => eprintln!("cannot unpack {STEAM_API_NAME}: {error}"),
    }
    #[cfg(windows)]
    let relative_libraries: &[&str] = &[
        "Counter-Strike Source/bin/win64/steam_api64.dll",
        "Half-Life 2/bin/win64/steam_api64.dll",
    ];
    #[cfg(not(windows))]
    let relative_libraries: &[&str] = &[
        "Counter-Strike Source/bin/linux64/libsteam_api.so",
        "Half-Life 2/bin/linux64/libsteam_api.so",
        "Steamworks SDK Redist/lib/linux64/libsteam_api.so",
    ];
    // A copy placed next to the executable (or in the working directory) wins.
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        paths.push(dir.join(STEAM_API_NAME));
    }
    paths.push(PathBuf::from(STEAM_API_NAME));
    if let Some(game_dir) = game_dir {
        // <common>/<game>/cstrike → <common>
        if let Some(common) = game_dir.parent().and_then(Path::parent) {
            for relative in relative_libraries {
                paths.push(common.join(relative));
            }
            // Also try the 32-bit HL copy last (fails to load on x86_64).
            #[cfg(not(windows))]
            paths.push(common.join("Half-Life/libsteam_api.so"));
        }
    }
    for root in steam_roots() {
        let common = root.join("steamapps/common");
        for relative in relative_libraries {
            paths.push(common.join(relative));
        }
        // Any installed Steam game ships a copy: look through them as a last resort.
        scan_for_library(&common, 3, &mut paths);
    }
    paths
}

/// Collects `STEAM_API_NAME` files below `dir` (at most `depth` levels, bounded work).
fn scan_for_library(dir: &Path, depth: u32, found: &mut Vec<PathBuf>) {
    if depth == 0 || found.len() > 64 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten().take(400) {
        let path = entry.path();
        if path.is_dir() {
            let candidate = path.join(STEAM_API_NAME);
            if candidate.is_file() {
                found.push(candidate);
            }
            scan_for_library(&path, depth - 1, found);
        }
    }
}

fn load_interface(
    library: &Library,
    direct_symbols: &[&[u8]],
    versions: &[&std::ffi::CStr],
) -> Option<*mut c_void> {
    unsafe {
        for symbol in direct_symbols {
            if let Ok(func) = library.get::<SteamUserFn>(symbol) {
                let ptr = func();
                if !ptr.is_null() {
                    return Some(ptr);
                }
            }
        }
        let find: libloading::Symbol<FindUserInterface> = library
            .get(b"SteamInternal_FindOrCreateUserInterface\0")
            .ok()?;
        let get_user: libloading::Symbol<GetHSteamUser> =
            library.get(b"SteamAPI_GetHSteamUser\0").ok()?;
        let h_user = get_user();
        for version in versions {
            let ptr = find(h_user, version.as_ptr());
            if !ptr.is_null() {
                return Some(ptr);
            }
        }
    }
    None
}

fn load_user(library: &Library) -> Result<*mut c_void, String> {
    load_interface(
        library,
        &[b"SteamAPI_SteamUser_v023\0", b"SteamAPI_SteamUser_v021\0"],
        &[
            c"SteamUser023",
            c"SteamUser021",
            c"SteamUser017",
            c"SteamUser016",
        ],
    )
    .ok_or_else(|| "SteamUser interface is unavailable".into())
}

fn load_avatar_api(library: &Library) -> Option<AvatarApi> {
    let friends = load_interface(
        library,
        &[
            b"SteamAPI_SteamFriends_v017\0",
            b"SteamAPI_SteamFriends_v015\0",
        ],
        &[c"SteamFriends017", c"SteamFriends015"],
    )?;
    let utils = load_interface(
        library,
        &[b"SteamAPI_SteamUtils_v010\0", b"SteamAPI_SteamUtils_v009\0"],
        &[c"SteamUtils010", c"SteamUtils009"],
    )?;
    unsafe {
        let get_small_avatar = *library
            .get::<FriendsGetSmallAvatar>(b"SteamAPI_ISteamFriends_GetSmallFriendAvatar\0")
            .ok()?;
        let request_user_info = library
            .get::<FriendsRequestUserInfo>(b"SteamAPI_ISteamFriends_RequestUserInformation\0")
            .ok()
            .map(|f| *f);
        let get_image_size = *library
            .get::<UtilsGetImageSize>(b"SteamAPI_ISteamUtils_GetImageSize\0")
            .ok()?;
        let get_image_rgba = *library
            .get::<UtilsGetImageRgba>(b"SteamAPI_ISteamUtils_GetImageRGBA\0")
            .ok()?;
        let run_callbacks = library
            .get::<SteamApiRunCallbacks>(b"SteamAPI_RunCallbacks\0")
            .ok()
            .map(|f| *f);
        Some(AvatarApi {
            friends,
            utils,
            get_small_avatar,
            request_user_info,
            get_image_size,
            get_image_rgba,
            run_callbacks,
            last_callbacks: Instant::now() - Duration::from_secs(1),
            cache: HashMap::new(),
        })
    }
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

    let mut last_error = format!("no {STEAM_API_NAME} found");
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
                let get_steam_id = unsafe {
                    library
                        .get::<UserSteamId>(b"SteamAPI_ISteamUser_GetSteamID\0")
                        .ok()
                        .map(|f| *f)
                };
                let run_callbacks = unsafe {
                    library
                        .get::<SteamApiRunCallbacks>(b"SteamAPI_RunCallbacks\0")
                        .ok()
                        .map(|f| *f)
                };
                let avatars = load_avatar_api(&library);
                let decompress_voice = unsafe {
                    library
                        .get::<DecompressVoice>(b"SteamAPI_ISteamUser_DecompressVoice\0")
                        .ok()
                        .map(|f| *f)
                };
                println!("Steam auth ready ({})", path.display());
                *slot = Some(Api {
                    _library: library,
                    user,
                    initiate,
                    terminate,
                    logged_on,
                    get_steam_id,
                    run_callbacks,
                    last_callbacks: Instant::now() - Duration::from_secs(1),
                    avatars,
                    decompress_voice,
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

/// Initialize Steamworks when the interactive client starts, not only after a
/// server asks for an auth ticket. Steam then gets an app session while the
/// user is in the menu as well as during live play.
pub fn initialize_for_client(game_dir: Option<&Path>) -> Result<(), String> {
    ensure_api(game_dir)?;
    let id = current_steam_id().ok_or("Steamworks initialized without a logged-in user")?;
    println!("Steam client session active for AppID {APP_ID} (SteamID {id})");
    Ok(())
}

fn ipv4_parts(address: SocketAddr) -> Result<(u32, u16), String> {
    match address {
        SocketAddr::V4(address) => Ok((u32::from(*address.ip()), address.port())),
        SocketAddr::V6(_) => Err("Steam auth needs an IPv4 server address".into()),
    }
}

/// Steam sentinel GS ids from `steamclientpublic.h` (universe Invalid).
/// Pass these through to `InitiateGameConnection` — official HL does the same.
const STEAM_ID_NOT_INIT_YET_GS: u64 = 1;
const STEAM_ID_NON_STEAM_GS: u64 = 2;

/// Game-server SteamIDs sit in account-type GameServer / AnonGameServer.
/// Challenge replies may also carry Steam's sentinel values (`k_steamIDNotInitYetGS`
/// = 1, `k_steamIDNonSteamGS` = 2) when the GS has not finished Steam logon —
/// those must be forwarded as-is. Other junk becomes `k_steamIDNil` (0).
fn usable_game_server_id(id: u64) -> u64 {
    if id == 0 || id == STEAM_ID_NOT_INIT_YET_GS || id == STEAM_ID_NON_STEAM_GS {
        return id;
    }
    // Bits 52..55 are the account type; 3 = GameServer, 4 = AnonGameServer.
    let account_type = (id >> 52) & 0xF;
    if account_type == 3 || account_type == 4 {
        id
    } else {
        0
    }
}

/// Returns true when `id` is a valid public Individual SteamID64.
pub fn is_individual_steam_id(id: u64) -> bool {
    let universe = (id >> 56) & 0xFF;
    let account_type = (id >> 52) & 0xF;
    let account_id = id & 0xFFFF_FFFF;
    universe == 1 && account_type == 1 && account_id != 0
}

impl AvatarApi {
    const POLL_INTERVAL: Duration = Duration::from_millis(250);
    const CALLBACK_INTERVAL: Duration = Duration::from_millis(100);
    const MAX_RETRIES: u8 = 20;

    fn pump_callbacks(&mut self, now: Instant) {
        if let Some(run) = self.run_callbacks
            && now.duration_since(self.last_callbacks) >= Self::CALLBACK_INTERVAL
        {
            self.last_callbacks = now;
            unsafe { run() };
        }
    }

    fn read_image(&self, handle: i32) -> Option<AvatarImage> {
        if handle <= 0 {
            return None;
        }
        let mut width = 0u32;
        let mut height = 0u32;
        if !unsafe { (self.get_image_size)(self.utils, handle, &mut width, &mut height) } {
            return None;
        }
        if width == 0 || height == 0 || width > 256 || height > 256 {
            return None;
        }
        let len = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        let len_i32 = i32::try_from(len).ok()?;
        let mut rgba = vec![0u8; len];
        if !unsafe { (self.get_image_rgba)(self.utils, handle, rgba.as_mut_ptr(), len_i32) } {
            return None;
        }
        Some(AvatarImage {
            width,
            height,
            rgba,
        })
    }

    fn fetch(&mut self, steam_id: u64) -> Option<Arc<AvatarImage>> {
        if !is_individual_steam_id(steam_id) {
            return None;
        }
        let now = Instant::now();
        match self.cache.get(&steam_id) {
            Some(AvatarState::Ready(image)) => return Some(Arc::clone(image)),
            Some(AvatarState::Missing) => return None,
            Some(AvatarState::Pending { last_poll, .. })
                if now.duration_since(*last_poll) < Self::POLL_INTERVAL =>
            {
                return None;
            }
            _ => {}
        }

        self.pump_callbacks(now);
        let handle = unsafe { (self.get_small_avatar)(self.friends, steam_id) };
        if handle > 0 {
            if let Some(image) = self.read_image(handle) {
                let image = Arc::new(image);
                self.cache
                    .insert(steam_id, AvatarState::Ready(Arc::clone(&image)));
                return Some(image);
            }
            self.cache.insert(steam_id, AvatarState::Missing);
            return None;
        }

        match self.cache.get_mut(&steam_id) {
            Some(AvatarState::Pending { last_poll, retries }) => {
                *last_poll = now;
                *retries = retries.saturating_add(1);
                if *retries >= Self::MAX_RETRIES {
                    self.cache.insert(steam_id, AvatarState::Missing);
                }
            }
            _ => {
                if let Some(request) = self.request_user_info {
                    unsafe { request(self.friends, steam_id, false) };
                }
                self.cache.insert(
                    steam_id,
                    AvatarState::Pending {
                        last_poll: now,
                        retries: 0,
                    },
                );
            }
        }
        None
    }
}

/// Returns the cached 32x32 RGBA Steam avatar for `steam_id`, requesting it
/// asynchronously from the local Steam client when not yet cached.
pub fn player_avatar(steam_id: u64) -> Option<Arc<AvatarImage>> {
    let mut slot = API.lock().ok()?;
    let api = slot.as_mut()?;
    api.avatars.as_mut()?.fetch(steam_id)
}

/// Returns the logged-in SteamID64 if Steam auth has been initialized.
pub fn current_steam_id() -> Option<u64> {
    let slot = API.lock().ok()?;
    let api = slot.as_ref()?;
    let func = api.get_steam_id?;
    let id = unsafe { func(api.user) };
    (id != 0).then_some(id)
}

/// Whether [`decompress_voice`] works: Steam runs and can decode every
/// codec its voice packets carry.
pub fn voice_ready() -> bool {
    API.lock().is_ok_and(|slot| {
        slot.as_ref()
            .is_some_and(|api| api.decompress_voice.is_some())
    })
}

/// Decodes a Steam voice packet, SILK ones too, as mono samples at `rate`
/// (11025 to 48000 Hz).
pub fn decompress_voice(data: &[u8], rate: u32) -> Option<Vec<i16>> {
    let slot = API.lock().ok()?;
    let api = slot.as_ref()?;
    let decompress = api.decompress_voice?;
    // Two seconds, far more than one packet holds.
    let mut samples = vec![0i16; rate as usize * 2];
    let mut bytes = 0u32;
    // SAFETY: the lengths passed are those of the two buffers, and Steam
    // reports how many bytes it wrote.
    let result = unsafe {
        decompress(
            api.user,
            data.as_ptr(),
            u32::try_from(data.len()).ok()?,
            samples.as_mut_ptr(),
            u32::try_from(samples.len() * 2).ok()?,
            &mut bytes,
            rate,
        )
    };
    samples.truncate(bytes as usize / 2);
    (result == 0 && !samples.is_empty()).then_some(samples)
}

/// Pumps Steam client callbacks (auth handshake, deny notices, avatars).
/// Official HL calls this every frame via `CSteam3Client::RunFrame`.
pub fn run_callbacks() {
    let Ok(mut slot) = API.lock() else {
        return;
    };
    let Some(api) = slot.as_mut() else {
        return;
    };
    let Some(run) = api.run_callbacks else {
        return;
    };
    let now = Instant::now();
    // Steam docs ask for frequent pumps; throttle slightly so a busy redraw
    // loop does not spam the IPC pipe harder than needed.
    if now.duration_since(api.last_callbacks) < Duration::from_millis(16) {
        return;
    }
    api.last_callbacks = now;
    unsafe { run() };
    if let Some(avatars) = api.avatars.as_mut() {
        avatars.last_callbacks = now;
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
    } else if gs_id == STEAM_ID_NOT_INIT_YET_GS {
        println!(
            "Steam GS id is NotInitYetGS (1) — server Steam logon incomplete; ticket may be rejected later"
        );
    } else if gs_id == STEAM_ID_NON_STEAM_GS {
        println!("Steam GS id is NonSteamGS (2)");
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
        let auth = parts
            .next()
            .and_then(|value| value.parse().ok())
            .unwrap_or(2);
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
    fn reads_the_steam_library_folders() {
        let text = concat!(
            "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n",
            "\t\t\"path\"\t\t\"D:\\\\Steam\"\r\n\t\t\"label\"\t\t\"\"\n\t}\n",
            "\t\"1\"\n\t{\n\t\t\"path\"\t\t\"/mnt/My Games\"\n\t}\n}\n",
        );
        assert_eq!(
            library_folders(text),
            [PathBuf::from(r"D:\Steam"), PathBuf::from("/mnt/My Games")]
        );
    }

    #[test]
    fn unpacks_the_library_and_replaces_a_damaged_one() {
        let dir = std::env::temp_dir().join(format!("rustclient-steam-{}", std::process::id()));
        let path = unpack_library(b"library", &dir).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"library");
        std::fs::write(&path, b"lib").unwrap();
        assert_eq!(unpack_library(b"library", &dir).unwrap(), path);
        assert_eq!(std::fs::read(&path).unwrap(), b"library");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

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
    fn keeps_steam_sentinel_and_real_game_server_ids() {
        assert_eq!(usable_game_server_id(0), 0);
        // k_steamIDNotInitYetGS / k_steamIDNonSteamGS — pass through.
        assert_eq!(usable_game_server_id(1), 1);
        assert_eq!(usable_game_server_id(2), 2);
        // Random junk account type → nil.
        assert_eq!(usable_game_server_id(42), 0);
        // Real anon game server id sample (universe public, type anon GS).
        let sample = (1u64 << 56) | (4u64 << 52) | 12345;
        assert_eq!(usable_game_server_id(sample), sample);
    }

    #[test]
    fn validates_individual_steam_ids() {
        assert!(!is_individual_steam_id(0));
        assert!(!is_individual_steam_id(1));
        // GameServer id is not an individual account.
        let gs = (1u64 << 56) | (4u64 << 52) | 12345;
        assert!(!is_individual_steam_id(gs));
        // Standard public individual SteamID64 (76561197960287930).
        assert!(is_individual_steam_id(76561197960287930));
    }
}
