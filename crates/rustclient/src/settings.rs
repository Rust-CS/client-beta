use crate::binds;
use crate::server_commands::ServerCommand;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    rc::Rc,
};

pub type Client = Rc<RefCell<Settings>>;

pub const CVARS: &[(&str, &str)] = &[
    ("sensitivity", "3"),
    ("zoom_sensitivity_ratio", "1.2"),
    ("fps_max", "0"),
    ("cl_forwardspeed", "400"),
    ("cl_backspeed", "400"),
    ("cl_sidespeed", "400"),
    ("cl_movespeedkey", "0.52"),
    ("cl_yawspeed", "210"),
    ("cl_pitchspeed", "225"),
    ("cl_anglespeedkey", "0.67"),
    ("m_pitch", "0.022"),
    ("m_yaw", "0.022"),
    ("lookstrafe", "0"),
    ("cl_weather", "1"),
    ("_pw", ""),
    ("cl_logofile", "lambda"),
    ("cl_logocolor", "Orange"),
    ("m_reverse", "0"),
    ("mlook", "1"),
    ("m_filter", "0"),
    ("joystick", "0"),
    ("jlook", "0"),
    ("sv_aim", "0"),
    ("m_rawinput", "1"),
    ("suitvolume", "0.25"),
    ("mp3volume", "0.8"),
    ("snd_weapons", "1"),
    ("snd_footsteps", "1"),
    ("snd_radio", "1"),
    ("snd_server", "1"),
    ("snd_other", "1"),
    ("hisound", "1"),
    ("vid_renderer", "wgpu"),
    ("vid_display", "auto"),
    ("vid_display_mode", "windowed"),
    ("vid_resolution", "auto"),
    ("vid_aspect", "4:3"),
    ("vid_windowed", "1"),
    ("brightness", "1"),
    ("gamma", "2.5"),
    ("cl_widescreen_fov", "0"),
    ("gl_texture_filter", "1"),
    ("gl_msaa", "1"),
    ("gl_hd_textures", "0"),
    ("gl_use_shaders", "1"),
    ("voice_enable", "1"),
    ("voice_scale", "0.75"),
    ("voice_volume", "0.75"),
    ("voice_boost", "0"),
    ("voice_input", ""),
    ("audio_output", ""),
    ("ui_color_scheme", "Classic"),
    ("ui_server_tab", "Internet"),
    ("ui_server_columns", ""),
    ("ui_server_column_order", ""),
    ("ui_disable_auto_browser", "1"),
    ("ui_startup_dialog", "none"),
    ("ui_default_config", "config.cfg"),
    ("cl_html_browser", "auto"),
    ("ui_config_autoexec", ""),
    ("ui_language", "auto"),
    ("ui_remember_windows", "1"),
    ("ui_window_layout", ""),
    ("discord_rpc", "0"),
    ("discord_rpc_localize", "0"),
    ("discord_rpc_show_server", "1"),
    ("discord_rpc_show_score", "1"),
    ("discord_rpc_show_players", "1"),
    ("discord_rpc_show_elapsed", "1"),
    ("hud_radar", "1"),
    ("cl_radartype", "0"),
    ("net_graph", "0"),
    ("cl_dynamiccrosshair", "1"),
    ("cl_minmodels", "0"),
    ("cl_autowepswitch", "1"),
    ("hud_fastswitch", "0"),
    ("hud_fastswitch", "0"),
    ("cl_righthand", "1"),
    ("cl_crosshair_translucent", "1"),
    ("cl_corpsestay", "600"),
    ("mp_decals", "300"),
    ("max_shells", "120"),
    ("max_smokepuffs", "120"),
    ("cl_smoke_quality", "0"),
    ("cl_buymenu", "0"),
    ("hud_centerid", "0"),
    ("cl_autohelp", "0"),
    ("cl_endgamescreenshot", "0"),
    ("cl_observercrosshair", "1"),
    ("spec_drawnames", "1"),
    ("cl_hdmodels", "1"),
    ("cl_allowdownload", "1"),
    ("cl_server_redirect", "1"),
    ("volume", "0.7"),
    ("fov", "90"),
    ("name", "RustPlayer"),
    ("password", ""),
    ("rate", "25000"),
    ("cl_updaterate", "60"),
    // The client predicts its weapons, and the server compensates its lag.
    ("cl_lw", "1"),
    ("cl_lc", "1"),
    ("cl_cmdrate", "60"),
    ("ex_interp", "0.1"),
    ("net_auto", "0"),
    ("vsync", "1"),
    ("crosshair_size", "auto"),
    ("crosshair_color", "50 250 50"),
    ("crosshair_length", "5"),
    ("crosshair_gap", "6"),
    ("crosshair_thickness", "1"),
    ("crosshair_opacity", "90"),
    ("crosshair_shadow", "0"),
    ("crosshair_outline", "0"),
    ("crosshair_t_shape", "0"),
    ("crosshair_dot", "0"),
    ("crosshair_arms", "1"),
    ("crosshair_style", "classic"),
    ("crosshair_half_outline", "0"),
    ("hud_color", "255 160 0"),
    ("hud_opacity", "40"),
    ("hud_scale", "100"),
];

/// Stock CS 1.6 keys (a fresh Steam config.cfg, plus kb_def.lst's backslash),
/// under this client's command names.
pub const BINDS: &[(&str, &str, i18n::Key)] = &[
    ("ArrowUp", "+forward", i18n::Key::BindsMoveForward),
    ("KeyW", "+forward", i18n::Key::BindsMoveForward),
    ("ArrowDown", "+back", i18n::Key::BindsMoveBackward),
    ("KeyS", "+back", i18n::Key::BindsMoveBackward),
    ("ArrowLeft", "+left", i18n::Key::BindsTurnLeft),
    ("ArrowRight", "+right", i18n::Key::BindsTurnRight),
    ("KeyA", "+moveleft", i18n::Key::BindsMoveLeft),
    ("KeyD", "+moveright", i18n::Key::BindsMoveRight),
    ("KeyH", "+commandmenu", i18n::Key::BindsCommandMenu),
    ("KeyK", "+voicerecord", i18n::Key::BindsVoiceTransmit),
    ("KeyB", "buy", i18n::Key::BindsBuyMenu),
    ("Comma", "primammo", i18n::Key::BindsBuyPrimaryAmmo),
    ("Period", "secammo", i18n::Key::BindsBuySecondaryAmmo),
    ("KeyO", "buyequip", i18n::Key::BindsBuyEquipment),
    ("F1", "autobuy", i18n::Key::BindsAutoBuy),
    ("F2", "rebuy", i18n::Key::BindsReBuy),
    ("KeyM", "chooseteam", i18n::Key::BindsChooseTeam),
    ("KeyZ", "radio1", i18n::Key::BindsRadioCommands),
    ("KeyX", "radio2", i18n::Key::BindsGroupRadio),
    ("KeyC", "radio3", i18n::Key::BindsRadioResponses),
    ("KeyG", "drop", i18n::Key::BindsDropWeapon),
    ("KeyN", "nightvision", i18n::Key::BindsNightVision),
    ("Space", "+jump", i18n::Key::BindsJump),
    ("Ctrl", "+duck", i18n::Key::BindsDuck),
    ("Tab", "+showscores", i18n::Key::BindsScoreboard),
    ("KeyI", "showbriefing", i18n::Key::BindsMissionBriefing),
    ("KeyE", "+use", i18n::Key::BindsUse),
    ("Quote", "+moveup", i18n::Key::BindsSwimUp),
    ("Slash", "+movedown", i18n::Key::BindsSwimDown),
    ("PageUp", "+lookup", i18n::Key::BindsLookUp),
    ("PageDown", "+lookdown", i18n::Key::BindsLookDown),
    ("End", "force_centerview", i18n::Key::BindsLookStraightAhead),
    ("Alt", "+strafe", i18n::Key::BindsStrafeModifier),
    ("Insert", "+klook", i18n::Key::BindsKeyboardLook),
    ("Semicolon", "+mlook", i18n::Key::BindsMouseLook),
    ("KeyR", "+reload", i18n::Key::BindsReload),
    ("Shift", "+walk", i18n::Key::BindsWalk),
    ("Mouse1", "+attack", i18n::Key::BindsFire),
    ("Enter", "+attack", i18n::Key::BindsFire),
    ("Mouse2", "+attack2", i18n::Key::BindsSecondaryFire),
    ("Backslash", "+attack2", i18n::Key::BindsSecondaryFire),
    ("KeyF", "impulse 100", i18n::Key::BindsFlashlight),
    ("KeyT", "impulse 201", i18n::Key::BindsSprayLogo),
    ("Digit1", "slot1", i18n::Key::BindsPrimaryWeapon),
    ("Digit2", "slot2", i18n::Key::BindsSecondaryWeapon),
    ("Digit3", "slot3", i18n::Key::BindsKnife),
    ("Digit4", "slot4", i18n::Key::BindsGrenades),
    ("Digit5", "slot5", i18n::Key::BindsBomb),
    ("Digit6", "slot6", i18n::Key::BindsSlot6),
    ("Digit7", "slot7", i18n::Key::BindsSlot7),
    ("Digit8", "slot8", i18n::Key::BindsSlot8),
    ("Digit9", "slot9", i18n::Key::BindsSlot9),
    ("Digit0", "slot10", i18n::Key::BindsSlot10),
    ("WheelUp", "invprev", i18n::Key::BindsPreviousWeapon),
    ("BracketLeft", "invprev", i18n::Key::BindsPreviousWeapon),
    ("WheelDown", "invnext", i18n::Key::BindsNextWeapon),
    ("BracketRight", "invnext", i18n::Key::BindsNextWeapon),
    ("KeyQ", "lastinv", i18n::Key::BindsLastWeapon),
    ("F5", "snapshot", i18n::Key::BindsScreenshot),
    ("F10", "quit prompt", i18n::Key::BindsQuit),
    ("Equal", "sizeup", i18n::Key::BindsIncreaseScreenSize),
    ("Minus", "sizedown", i18n::Key::BindsDecreaseScreenSize),
    ("Pause", "pause", i18n::Key::BindsPause),
    ("Escape", "togglemenu", i18n::Key::BindsToggleMenu),
    ("Backquote", "toggleconsole", i18n::Key::BindsToggleConsole),
    ("KeyY", "messagemode", i18n::Key::BindsChat),
    ("KeyU", "messagemode2", i18n::Key::BindsTeamChat),
];

const COMMANDS: &[&str] = &[
    "i18n_reload",
    "help",
    "cvarlist",
    "cmdlist",
    "find",
    "setinfo",
    "echo",
    "clear",
    "bind",
    "unbind",
    "unbindall",
    "exec",
    "writeconfig",
    "connect",
    "reconnect",
    "retry",
    "disconnect",
    "toggleconsole",
    "togglemenu",
    "alias",
    "wait",
    "toggle",
    "incrementvar",
    "quit",
    "exit",
];

/// Commands the running game carries out: the settings pass them on, as they
/// do a server's.
const CLIENT_COMMANDS: &[&str] = &[
    "autobuy",
    "rebuy",
    "messagemode",
    "messagemode2",
    "slot1",
    "slot2",
    "slot3",
    "slot4",
    "slot5",
    "slot6",
    "slot7",
    "slot8",
    "slot9",
    "slot10",
    "lastinv",
    "invnext",
    "invprev",
    "force_centerview",
    "impulse",
    "play",
    "spk",
    "speak",
    "stopsound",
    "stopmusic",
    "mp3",
    "snapshot",
    "playdemo",
    "viewdemo",
    "stopdemo",
    "rcon",
];

/// How many commands one go runs before an alias is taken to call itself.
const MAX_COMMANDS: usize = 10_000;

/// Config lines with these starts set a variable of the stock game; unknown
/// ones are not sent on to the server.
const ENGINE_PREFIXES: &[&str] = &[
    "cl_",
    "gl_",
    "r_",
    "s_",
    "m_",
    "hud_",
    "net_",
    "ex_",
    "vgui_",
    "voice_",
    "scr_",
    "fps_",
    "sys_",
    "joy",
    "lookspring",
    "lookstrafe",
];

/// The commands of a typed or configured line. An unquoted `bind` or `alias`
/// keeps its `;`, so that the whole rest is what it defines.
fn split_line(line: &str) -> Vec<String> {
    let mut quoted = false;
    let mut before = ' ';
    let end = line
        .char_indices()
        .find(|&(at, ch)| {
            quoted ^= ch == '"';
            let comment = !quoted && before.is_whitespace() && line[at..].starts_with("//");
            before = ch;
            comment
        })
        .map_or(line.len(), |(at, _)| at);
    let line = line[..end].trim();
    let first = line.split_whitespace().next().unwrap_or_default();
    let defines = first.eq_ignore_ascii_case("bind") || first.eq_ignore_ascii_case("alias");
    if defines && !line.contains('"') {
        vec![line.to_owned()]
    } else {
        binds::commands(line).map(str::to_owned).collect()
    }
}

pub enum Effect {
    Forward(String),
    /// A `messagemode` line from the server: what is typed goes only to it.
    ServerChat(String),
    Connect(SocketAddr),
    /// Spawn an external ReHLDS/HLDS process for `map`, then connect locally.
    CreateServer(String),
    Reconnect,
    Disconnect,
    ToggleConsole,
    ToggleMenu,
    /// Toggle local mute for a 0-based voice/player slot.
    ToggleMute(u8),
    /// Leave the game, asking first if set.
    Quit(bool),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigTrigger {
    Manual,
    ServerConnect(Vec<SocketAddr>),
    Keybind(String),
}

pub struct Settings {
    pub i18n: i18n::I18n,
    path: Option<PathBuf>,
    values: BTreeMap<&'static str, String>,
    binds: Vec<(String, String)>,
    pub favourites: BTreeSet<SocketAddr>,
    /// Master servers as `host:port`; empty means the built-in list.
    pub masters: Vec<String>,
    /// Passwords typed into the server browser, for this run only.
    server_passwords: BTreeMap<SocketAddr, String>,
    pub log: VecDeque<String>,
    pub log_revision: u64,
    /// Recent server-initiated joins, kept across connections.
    server_joins: Vec<std::time::Instant>,
    /// `alias` names and what they run, for this run only.
    aliases: BTreeMap<String, String>,
    /// Commands not run yet, and whether a `wait` holds them.
    buffer: VecDeque<String>,
    waiting: bool,
    /// What the commands asked of the shell, oldest first.
    effects: VecDeque<Effect>,
    /// `setinfo` keys that are not variables, for this run only.
    userinfo: BTreeMap<String, String>,
    /// For `rcon`; never saved.
    rcon_password: String,
    rcon_address: String,
    pub no_vsync: bool,
    /// The connection analyzer, fed by the live session; not saved.
    pub net: crate::net_analyzer::Analyzer,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            i18n: i18n::I18n::load("auto", None),
            path: None,
            values: CVARS
                .iter()
                .map(|&(key, value)| (key, value.into()))
                .collect(),
            binds: BINDS
                .iter()
                .map(|&(key, cmd, _)| (binds::normalize(key), cmd.into()))
                .collect(),
            favourites: BTreeSet::new(),
            masters: Vec::new(),
            server_passwords: BTreeMap::new(),
            log: VecDeque::new(),
            log_revision: 0,
            server_joins: Vec::new(),
            aliases: BTreeMap::new(),
            buffer: VecDeque::new(),
            waiting: false,
            effects: VecDeque::new(),
            userinfo: BTreeMap::new(),
            rcon_password: String::new(),
            rcon_address: String::new(),
            no_vsync: false,
            net: Default::default(),
        }
    }
}

impl Settings {
    pub fn load(no_vsync: bool, language: Option<&str>) -> Client {
        let mut settings = Self {
            path: config_dir().map(|path| path.join("config.toml")),
            no_vsync,
            ..Self::default()
        };
        if let Some(path) = settings.path.clone() {
            settings.open(&path);
        }
        settings.i18n = i18n::I18n::load_from_config_dir(
            language.unwrap_or_else(|| settings.get("ui_language")),
            config_dir().as_deref(),
        );
        for key in [i18n::Key::ConsoleWelcome, i18n::Key::ConsoleHelp] {
            let line = settings.i18n.t(key).to_owned();
            settings.print(&line);
        }
        settings.exec_startup();
        settings.print_locale_warnings();
        Rc::new(RefCell::new(settings))
    }

    pub fn reload_locales(&mut self) {
        self.i18n.reload();
        self.print_locale_warnings();
    }

    fn print_locale_warnings(&mut self) {
        for warning in self.i18n.warnings().to_vec() {
            self.print(&warning);
        }
    }

    /// Reads `config.toml`, importing the old `config.cfg` the first time.
    fn open(&mut self, path: &Path) {
        match fs::read_to_string(path) {
            Ok(text) => {
                if let Err(error) = self.read_toml(&text) {
                    // Keep the broken file: the next save would overwrite it.
                    let kept = path.with_extension("toml.bad");
                    self.print(&format!("{}: {error}", path.display()));
                    match fs::rename(path, &kept) {
                        Ok(()) => self.print(&format!("Kept as {}", kept.display())),
                        Err(_) => self.path = None,
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let old = path.with_extension("cfg");
                match self.read_config(&old) {
                    Ok(()) => {
                        self.print(&format!("Imported {}", old.display()));
                        self.persist();
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => self.print(&format!("{}: {error}", old.display())),
                }
            }
            Err(error) => {
                self.print(&format!("{}: {error}", path.display()));
                self.path = None;
            }
        }
    }

    /// Applies a config on top of the defaults. Bad entries are reported and
    /// skipped; only unreadable TOML fails.
    fn read_toml(&mut self, text: &str) -> Result<(), toml::de::Error> {
        let table: toml::Table = text.parse()?;
        for (section, value) in &table {
            let Some(entries) = value.as_table() else {
                self.print(&format!("config: {section} is not a section"));
                continue;
            };
            match section.as_str() {
                "binds" => self.read_binds(entries),
                "servers" => {
                    let list = |name| {
                        entries
                            .get(name)
                            .and_then(toml::Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(toml::Value::as_str)
                    };
                    self.masters = list("masters").map(str::to_owned).collect();
                    self.favourites = list("favourites")
                        .filter_map(|text| parse_address(text).ok())
                        .collect();
                }
                _ => {
                    for (name, value) in entries {
                        let value = match value {
                            toml::Value::String(text) => text.clone(),
                            toml::Value::Boolean(on) => u8::from(*on).to_string(),
                            other => other.to_string(),
                        };
                        if let Err(error) = self.set(name, &value) {
                            self.print(&format!("config: {name}: {error}"));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Each listed command gets exactly the listed chords; the rest keep their
    /// defaults.
    fn read_binds(&mut self, entries: &toml::Table) {
        for command in entries.keys() {
            self.unbind_command(command);
        }
        for (command, chords) in entries {
            let Some(chords) = chords.as_array() else {
                self.print(&format!("config: binds.{command} is not a list"));
                continue;
            };
            for chord in chords.iter().filter_map(toml::Value::as_str) {
                self.set_bind(chord, command, None);
            }
        }
    }

    /// Only what differs from the defaults, so new defaults reach old configs.
    fn to_toml(&self) -> String {
        let defaults = Self::default();
        let mut sections: BTreeMap<&str, toml::Table> = BTreeMap::new();
        for (&name, value) in &self.values {
            // As in the retail client, the server password is never saved.
            if defaults.values.get(name) == Some(value) || name == "password" {
                continue;
            }
            sections
                .entry(section(name))
                .or_default()
                .insert(name.into(), toml_value(name, value));
        }
        let commands: BTreeSet<&str> = self
            .binds
            .iter()
            .chain(&defaults.binds)
            .map(|(_, command)| command.as_str())
            .collect();
        for command in commands {
            if self.keys_for(command).eq(defaults.keys_for(command)) {
                continue;
            }
            let chords = self
                .keys_for(command)
                .map(|chord| toml::Value::String(binds::file_name(chord)))
                .collect();
            sections
                .entry("binds")
                .or_default()
                .insert(command.into(), toml::Value::Array(chords));
        }
        let strings = |list: Vec<String>| {
            toml::Value::Array(list.into_iter().map(toml::Value::String).collect())
        };
        if !self.masters.is_empty() {
            sections
                .entry("servers")
                .or_default()
                .insert("masters".into(), strings(self.masters.clone()));
        }
        if !self.favourites.is_empty() {
            let list = self.favourites.iter().map(ToString::to_string).collect();
            sections
                .entry("servers")
                .or_default()
                .insert("favourites".into(), strings(list));
        }
        let mut text = String::from(
            "# RustClient settings: only changes from the defaults are listed.\n\
             # The game rewrites this file, so comments added here are lost.\n\
             # [binds]: command = [\"key\", \"held+key\"]; an empty list unbinds.\n",
        );
        for (name, table) in sections {
            let mut wrapper = toml::Table::new();
            wrapper.insert(name.into(), toml::Value::Table(table));
            text.push('\n');
            text.push_str(&wrapper.to_string());
        }
        text
    }

    pub fn get(&self, name: &str) -> &str {
        self.values.get(name).map_or("", String::as_str)
    }

    /// What to offer `address`: the password typed for it, else `password`.
    pub fn server_password(&self, address: SocketAddr) -> &str {
        self.server_passwords
            .get(&address)
            .map_or_else(|| self.get("password"), String::as_str)
    }

    pub fn set_server_password(&mut self, address: SocketAddr, password: &str) {
        if valid_password(password) {
            self.server_passwords.insert(address, password.into());
        }
    }

    pub fn forget_server_password(&mut self, address: SocketAddr) {
        self.server_passwords.remove(&address);
    }

    /// A connection setting in force: with `net_auto`, what was measured on
    /// this server in place of the saved value, which stays as it is.
    pub fn net_value(&self, name: &str) -> f32 {
        let advice = self.net.session.filter(|_| self.get("net_auto") == "1");
        match (advice, name) {
            (Some(advice), "rate") => advice.rate as f32,
            (Some(advice), "cl_updaterate") => advice.updaterate as f32,
            (Some(advice), "cl_cmdrate") => advice.cmdrate as f32,
            (Some(advice), "ex_interp") => advice.interp,
            _ => self.number(name),
        }
    }

    pub fn number(&self, name: &str) -> f32 {
        self.get(name).parse().unwrap_or_default()
    }

    pub fn vsync(&self) -> bool {
        !self.no_vsync && self.get("vsync") == "1"
    }

    pub fn rgb(&self, key: &str) -> [u8; 3] {
        let mut channels = self.get(key).split_whitespace();
        std::array::from_fn(|_| {
            channels
                .next()
                .and_then(|value| value.parse().ok())
                .unwrap_or(255)
        })
    }

    pub fn hud_color(&self) -> [f32; 4] {
        let [r, g, b] = self.rgb("hud_color").map(|value| f32::from(value) / 255.0);
        let alpha = (self.number("hud_opacity") / 100.0).clamp(0.0, 1.0);
        [r, g, b, alpha]
    }

    pub fn hud_scale(&self) -> f32 {
        (self.number("hud_scale") / 100.0).clamp(0.75, 1.5)
    }

    pub fn crosshair_style(&self, width: f32) -> crate::hud::CrosshairStyle {
        let [r, g, b] = self
            .rgb("crosshair_color")
            .map(|value| f32::from(value) / 255.0);
        let opacity = self.number("crosshair_opacity") / 100.0;
        let alpha = if self.get("cl_crosshair_translucent") == "1" {
            opacity * (0.55 / 0.9)
        } else {
            opacity
        };
        crate::hud::CrosshairStyle {
            shape: self.crosshair_kind().0,
            half_outline: self.get("crosshair_half_outline") == "1",
            scale: width / self.crosshair_base(width),
            length: self.number("crosshair_length"),
            gap: self.number("crosshair_gap"),
            thickness: self.number("crosshair_thickness"),
            color: [r, g, b, alpha],
            shadow: self.get("crosshair_shadow") == "1",
            outline: self.number("crosshair_outline"),
            t_shape: self.get("crosshair_t_shape") == "1",
            dot: self.get("crosshair_dot") == "1",
            arms: self.get("crosshair_arms") == "1",
        }
    }

    /// The shape `crosshair_style` names and what moves it; nothing does
    /// with `cl_dynamiccrosshair` off.
    pub fn crosshair_kind(&self) -> (crate::hud::CrosshairShape, crate::hud::CrosshairDynamics) {
        let style = self.get("crosshair_style");
        let (_, shape, dynamics) = crate::hud::CROSSHAIR_STYLES
            .into_iter()
            .find(|(name, ..)| *name == style)
            .unwrap_or(crate::hud::CROSSHAIR_STYLES[0]);
        if self.get("cl_dynamiccrosshair") == "1" {
            (shape, dynamics)
        } else {
            (shape, crate::hud::CrosshairDynamics::Still)
        }
    }

    /// The screen width `crosshair_size` is drawn 1:1 at.
    pub fn crosshair_base(&self, width: f32) -> f32 {
        match self.get("crosshair_size") {
            "small" | "1" | "1.0" => 1024.0,
            "medium" | "2" | "2.0" => 800.0,
            "large" | "3" | "3.0" => 640.0,
            _ if width >= 1024.0 => 1024.0,
            _ if width >= 800.0 => 800.0,
            _ => 640.0,
        }
    }

    pub fn set(&mut self, name: &str, value: &str) -> Result<(), &'static str> {
        let Some(slot) = self.values.get_mut(name) else {
            return Err("Unknown variable");
        };
        let value = match name {
            "name"
                if !value.trim().is_empty()
                    && value.len() <= 31
                    && !value.contains(['\\', '"', ';'])
                    && !value.chars().any(char::is_control) =>
            {
                value.into()
            }
            "name" => {
                return Err(
                    "Enter a name of 1–31 bytes without quotes, backslashes or semicolons.",
                );
            }
            "password" if valid_password(value) => value.into(),
            "password" => {
                return Err("Enter a password of up to 63 bytes without quotes or backslashes.");
            }
            "crosshair_color" | "hud_color" => {
                let channels: Result<Vec<u8>, _> =
                    value.split_whitespace().map(str::parse).collect();
                let [r, g, b] = channels
                    .ok()
                    .and_then(|v| v.try_into().ok())
                    .ok_or("Enter three RGB values from 0 to 255.")?;
                format!("{r} {g} {b}")
            }
            "ui_language" => {
                let code = value.trim().replace('_', "-").to_ascii_lowercase();
                if code.len() > 64
                    || !code.split('-').all(|part| {
                        !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_alphanumeric())
                    })
                {
                    return Err("Enter auto or a valid language code.");
                }
                code
            }
            "crosshair_style" => {
                let v = value.trim().to_ascii_lowercase();
                if !crate::hud::CROSSHAIR_STYLES
                    .iter()
                    .any(|(name, ..)| *name == v)
                {
                    return Err("Unknown crosshair style.");
                }
                v
            }
            "crosshair_size" => {
                let v = value.trim().to_ascii_lowercase();
                match v.as_str() {
                    "auto" | "small" | "medium" | "large" => v,
                    "0" | "0.0" => "auto".into(),
                    "1" | "1.0" => "small".into(),
                    "2" | "2.0" => "medium".into(),
                    "3" | "3.0" => "large".into(),
                    _ => return Err("Enter auto, small, medium, or large."),
                }
            }
            "_pw"
            | "cl_logofile"
            | "cl_logocolor"
            | "vid_renderer"
            | "vid_display"
            | "vid_display_mode"
            | "vid_resolution"
            | "vid_aspect"
            | "ui_color_scheme"
            | "ui_server_tab"
            | "ui_server_columns"
            | "ui_server_column_order"
            | "voice_input"
            | "ui_startup_dialog"
            | "ui_default_config" => {
                if value.len() > 128 || value.chars().any(char::is_control) {
                    return Err("Enter at most 128 bytes without control characters.");
                }
                value.into()
            }
            "cl_html_browser" => match value {
                "auto" | "always" | "off" => value.into(),
                _ => return Err("Enter auto, always or off."),
            },
            "audio_output" => {
                if value.len() > 255 || value.chars().any(char::is_control) {
                    return Err("Enter at most 255 bytes without control characters.");
                }
                value.into()
            }
            "ui_window_layout" | "ui_config_autoexec" => {
                if value.len() > 1024 || value.chars().any(char::is_control) {
                    return Err("Enter at most 1024 bytes without control characters.");
                }
                value.into()
            }
            "vsync"
            | "m_reverse"
            | "mlook"
            | "m_filter"
            | "lookstrafe"
            | "joystick"
            | "jlook"
            | "sv_aim"
            | "m_rawinput"
            | "hisound"
            | "vid_windowed"
            | "cl_widescreen_fov"
            | "gl_texture_filter"
            | "gl_msaa"
            | "gl_use_shaders"
            | "voice_enable"
            | "voice_boost"
            | "ui_disable_auto_browser"
            | "ui_remember_windows"
            | "discord_rpc"
            | "discord_rpc_localize"
            | "discord_rpc_show_server"
            | "discord_rpc_show_score"
            | "discord_rpc_show_players"
            | "hud_radar"
            | "cl_radartype"
            | "cl_dynamiccrosshair"
            | "cl_minmodels"
            | "cl_autowepswitch"
            | "hud_fastswitch"
            | "cl_righthand"
            | "cl_crosshair_translucent"
            | "crosshair_shadow"
            | "crosshair_t_shape"
            | "crosshair_dot"
            | "crosshair_arms"
            | "crosshair_half_outline"
            | "hud_centerid"
            | "cl_autohelp"
            | "cl_endgamescreenshot"
            | "cl_observercrosshair"
            | "spec_drawnames"
            | "cl_hdmodels"
            | "cl_allowdownload"
            | "net_auto"
            | "cl_buymenu"
            | "cl_smoke_quality"
            | "discord_rpc_show_elapsed" => match value {
                "1" | "true" | "on" => "1".into(),
                "0" | "false" | "off" => "0".into(),
                "2" if matches!(name, "cl_smoke_quality" | "discord_rpc_show_elapsed") => {
                    "2".into()
                }
                _ => return Err("Enter 0 or 1."),
            },
            "rate" => value
                .parse::<u32>()
                .map_err(|_| "Enter an integer rate.")?
                .max(1000)
                .to_string(),
            _ => {
                let (min, max) = match name {
                    "sensitivity" => (0.2, 20.0),
                    "zoom_sensitivity_ratio" => (0.1, 3.0),
                    "volume" | "mp3volume" | "suitvolume" | "voice_scale" | "voice_volume" => {
                        (0.0, 1.0)
                    }
                    "brightness" | "snd_weapons" | "snd_footsteps" | "snd_radio" | "snd_server"
                    | "snd_other" => (0.0, 2.0),
                    "cl_updaterate" | "cl_cmdrate" => (10.0, 1000.0),
                    "fps_max" => (0.0, 1000.0),
                    "cl_weather" => (0.0, 3.0),
                    "gl_hd_textures" => (0.0, 4.0),
                    "cl_forwardspeed" | "cl_backspeed" | "cl_sidespeed" | "cl_yawspeed"
                    | "cl_pitchspeed" => (0.0, 2000.0),
                    "cl_movespeedkey" | "cl_anglespeedkey" => (0.0, 1.0),
                    "m_pitch" | "m_yaw" => (-1.0, 1.0),
                    "ex_interp" => (0.0, 0.5),
                    "gamma" => (1.0, 3.0),
                    "fov" => (60.0, 120.0),
                    "crosshair_length" => (1.0, 30.0),
                    "crosshair_gap" => (-15.0, 30.0),
                    "crosshair_thickness" => (1.0, 8.0),
                    "crosshair_opacity" | "hud_opacity" => (0.0, 100.0),
                    "hud_scale" => (75.0, 150.0),
                    "crosshair_outline" => (0.0, 3.0),
                    "net_graph" => (0.0, 3.0),
                    "cl_corpsestay" => (0.0, 600.0),
                    "mp_decals" | "max_shells" | "max_smokepuffs" => (0.0, 4096.0),
                    _ => (0.0, 3.0),
                };
                let n = value
                    .parse::<f32>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .ok_or("Enter a finite number.")?;
                n.clamp(min, max).to_string()
            }
        };
        *slot = value;
        if name == "ui_language" {
            let code = slot.clone();
            self.i18n.set_language(&code);
        }
        Ok(())
    }

    pub fn options_snapshot(&self) -> Self {
        Self {
            values: self.values.clone(),
            binds: self.binds.clone(),
            ..Self::default()
        }
    }

    pub fn apply_options(&mut self, before: &Self, draft: &Self) {
        for (&key, value) in &draft.values {
            if before.values.get(key) != Some(value) {
                self.values.insert(key, value.clone());
                if matches!(key, "cl_hdmodels" | "cl_allowdownload") {
                    self.print(&format!("{key} saved (applies on the next map load)"));
                } else if !matches!(
                    key,
                    "name"
                        | "rate"
                        | "cl_updaterate"
                        | "cl_cmdrate"
                        | "ex_interp"
                        | "net_auto"
                        | "_pw"
                        | "volume"
                        | "mp3volume"
                        | "suitvolume"
                        | "snd_weapons"
                        | "snd_footsteps"
                        | "snd_radio"
                        | "snd_server"
                        | "snd_other"
                        | "hisound"
                        | "sensitivity"
                        | "zoom_sensitivity_ratio"
                        | "fov"
                        | "vsync"
                        | "hud_color"
                        | "hud_opacity"
                        | "hud_scale"
                        | "crosshair_color"
                        | "crosshair_length"
                        | "crosshair_gap"
                        | "crosshair_thickness"
                        | "crosshair_opacity"
                        | "crosshair_shadow"
                        | "crosshair_outline"
                        | "crosshair_t_shape"
                        | "crosshair_dot"
                        | "crosshair_arms"
                        | "crosshair_style"
                        | "crosshair_half_outline"
                        | "crosshair_size"
                        | "cl_crosshair_translucent"
                        | "m_reverse"
                        | "mlook"
                        | "m_rawinput"
                        | "m_filter"
                        | "vid_display"
                        | "vid_display_mode"
                        | "vid_resolution"
                        | "vid_windowed"
                        | "vid_aspect"
                        | "gl_texture_filter"
                        | "gl_msaa"
                        | "gl_hd_textures"
                        | "gamma"
                        | "brightness"
                        | "cl_dynamiccrosshair"
                        | "cl_minmodels"
                        | "cl_autowepswitch"
                        | "hud_fastswitch"
                        | "cl_righthand"
                        | "ui_server_tab"
                        | "ui_server_columns"
                        | "ui_server_column_order"
                        | "ui_color_scheme"
                        | "ui_disable_auto_browser"
                        | "ui_startup_dialog"
                        | "ui_default_config"
                        | "cl_html_browser"
                        | "ui_config_autoexec"
                        | "ui_remember_windows"
                        | "ui_window_layout"
                        | "discord_rpc"
                        | "discord_rpc_localize"
                        | "discord_rpc_show_server"
                        | "discord_rpc_show_score"
                        | "discord_rpc_show_players"
                        | "discord_rpc_show_elapsed"
                        | "cl_widescreen_fov"
                        | "voice_enable"
                        | "voice_scale"
                        | "voice_volume"
                        | "voice_boost"
                        | "voice_input"
                        | "audio_output"
                        | "hud_radar"
                        | "cl_radartype"
                        | "net_graph"
                        | "cl_logofile"
                        | "cl_logocolor"
                ) {
                    self.print(&format!("{key} saved (no runtime effect)"));
                }
            }
        }
        if before.binds != draft.binds {
            self.binds.clone_from(&draft.binds);
        }
        self.persist();
    }

    pub fn same_options(&self, other: &Self) -> bool {
        self.values == other.values && self.binds == other.binds
    }

    /// The command of a key pressed on its own.
    pub fn binding(&self, key: &str) -> Option<&str> {
        let key = key.to_ascii_lowercase();
        binds::resolve(&self.binds, &key, &BTreeSet::new()).map(|(_, command)| command.as_str())
    }

    pub fn binds(&self) -> &[(String, String)] {
        &self.binds
    }

    /// The command bound to exactly this chord.
    pub fn bound_to(&self, chord: &str) -> Option<&str> {
        let chord = binds::normalize(chord);
        self.binds
            .iter()
            .find(|(bound, _)| *bound == chord)
            .map(|(_, command)| command.as_str())
    }

    /// Binds a chord, taking it from whatever had it. `replace` is a chord of
    /// the same command whose place in the list the new one takes.
    pub fn set_bind(&mut self, chord: &str, command: &str, replace: Option<&str>) {
        let chord = binds::normalize(chord);
        if replace == Some(chord.as_str()) {
            return;
        }
        self.remove_bind(&chord);
        let old = replace.and_then(|old| self.binds.iter_mut().find(|(bound, _)| bound == old));
        match old {
            Some(entry) => *entry = (chord, command.into()),
            None => self.binds.push((chord, command.into())),
        }
    }

    pub fn remove_chord(&mut self, chord: &str) {
        self.remove_bind(&binds::normalize(chord));
    }

    pub fn keys_for<'a>(&'a self, command: &'a str) -> impl Iterator<Item = &'a str> {
        self.binds
            .iter()
            .filter_map(move |(key, bound)| (bound == command).then_some(key.as_str()))
    }

    pub fn unbind_command(&mut self, command: &str) {
        self.binds.retain(|(_, bound)| bound != command);
    }

    fn remove_bind(&mut self, key: &str) {
        self.binds.retain(|(bound, _)| bound != key);
    }

    pub fn reset_binds(&mut self) {
        self.binds = Self::default().binds;
    }

    pub fn print(&mut self, text: &str) {
        self.log_revision = self.log_revision.wrapping_add(1);
        for line in text.split_terminator('\n') {
            if self.log.len() == 2048 {
                self.log.pop_front();
            }
            self.log.push_back(
                line.chars()
                    .filter(|c| !c.is_control() || *c == '\t')
                    .take(2048)
                    .collect(),
            );
        }
    }

    pub fn complete(prefix: &str) -> Vec<&'static str> {
        let prefix = prefix.to_ascii_lowercase();
        COMMANDS
            .iter()
            .copied()
            .chain(CLIENT_COMMANDS.iter().copied())
            .chain(CVARS.iter().map(|&(name, _)| name))
            .filter(|name| name.starts_with(&prefix))
            .collect()
    }

    /// Runs a line of commands. Returns the first thing it asks of the shell;
    /// [`Self::take_effect`] gives the rest.
    pub fn user_command(&mut self, line: &str) -> Option<Effect> {
        self.run(line);
        self.effects.pop_front()
    }

    /// The same, leaving all it asks for to [`Self::take_effect`].
    pub fn run(&mut self, line: &str) {
        self.buffer.extend(split_line(line));
        self.run_buffer();
    }

    pub fn take_effect(&mut self) -> Option<Effect> {
        self.effects.pop_front()
    }

    /// Goes on past a `wait`, once a frame.
    pub fn frame(&mut self) {
        if std::mem::take(&mut self.waiting) {
            self.run_buffer();
        }
    }

    /// The `rcon_password` and `rcon_address` of this run.
    pub fn rcon(&self) -> (&str, &str) {
        (&self.rcon_password, &self.rcon_address)
    }

    /// `setinfo` keys that are not variables.
    pub fn userinfo(&self) -> &BTreeMap<String, String> {
        &self.userinfo
    }

    fn run_buffer(&mut self) {
        let mut changed = false;
        let mut budget = MAX_COMMANDS;
        while !self.waiting
            && let Some(command) = self.buffer.pop_front()
        {
            if budget == 0 {
                self.buffer.clear();
                self.print("Stopped a command that keeps calling itself");
                break;
            }
            budget -= 1;
            match self.execute(&command) {
                Ok(Response::Effect(effect)) => self.effects.push_back(effect),
                Ok(Response::Local) => {}
                Ok(Response::Changed) => changed = true,
                Ok(Response::Wait) => self.waiting = true,
                Err(error) => {
                    let message = localized_error(self.i18n.active(), &error).to_owned();
                    self.print(&message);
                }
            }
        }
        if changed {
            self.persist();
        }
    }

    /// Puts the commands of a `.cfg` ahead of those waiting.
    fn exec(&mut self, path: &Path) -> std::io::Result<()> {
        let content = fs::read_to_string(path)?;
        // A profile in the settings' own format: its binds are changes from
        // the defaults, its variables apply over the current ones.
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("toml"))
        {
            self.binds = Self::default().binds;
            return self.read_toml(&content).map_err(std::io::Error::other);
        }
        let mut queued = Vec::new();
        for (number, line) in content.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with("//") || line.starts_with('#') {
                continue;
            }
            if let Some(address) = line.strip_prefix("favourite ") {
                if let Ok(address) = parse_address(address) {
                    self.favourites.insert(address);
                }
                continue;
            }
            if let Some(address) = line.strip_prefix("master ") {
                self.masters.push(address.trim().to_owned());
                continue;
            }
            for command in split_line(line) {
                let name = command
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let known = self.values.contains_key(name.as_str())
                    || COMMANDS.contains(&name.as_str())
                    || self.aliases.contains_key(&name);
                if !known && ENGINE_PREFIXES.iter().any(|p| name.starts_with(p)) {
                    self.print(&format!(
                        "{}:{}: unknown setting {name}",
                        path.display(),
                        number + 1
                    ));
                } else {
                    queued.push(command);
                }
            }
        }
        for command in queued.into_iter().rev() {
            self.buffer.push_front(command);
        }
        Ok(())
    }

    /// Runs the player's own start-up configs, where aliases live.
    fn exec_startup(&mut self) {
        let Some(dir) = self.path.as_ref().and_then(|path| path.parent()) else {
            return;
        };
        for path in ["userconfig.cfg", "autoexec.cfg"].map(|name| dir.join(name)) {
            if path.is_file() {
                if let Err(error) = self.exec(&path) {
                    self.print(&format!("{}: {error}", path.display()));
                }
                self.run_buffer();
            }
        }
    }

    /// Applies the server command policy to a `svc_stufftext` from `server`,
    /// returning what the connection has to do itself.
    pub fn server_text(&mut self, text: &str, server: SocketAddr) -> Vec<ServerCommand> {
        let mut actions = Vec::new();
        for command in crate::server_commands::parse(text) {
            let target = match &command {
                ServerCommand::Forward(forward) => {
                    self.print(&format!("[server command] cmd {forward}"));
                    actions.push(command);
                    continue;
                }
                ServerCommand::Echo(line) => {
                    self.print(line);
                    continue;
                }
                // Sounds only, and past the player's aliases.
                ServerCommand::Sound(line) => {
                    self.effects.push_back(Effect::Forward(line.clone()));
                    continue;
                }
                ServerCommand::Ignored => continue,
                ServerCommand::Chat(mode) => {
                    self.effects.push_back(Effect::ServerChat(mode.clone()));
                    continue;
                }
                ServerCommand::Blocked(line) => {
                    self.print(&format!("[blocked server command] {line}"));
                    continue;
                }
                ServerCommand::Reconnect => server,
                ServerCommand::Connect(target) => *target,
            };
            let allowed = if target != server && self.get("cl_server_redirect") == "0" {
                Err("cl_server_redirect is 0")
            } else {
                crate::server_commands::allow_join(
                    server,
                    target,
                    &mut self.server_joins,
                    std::time::Instant::now(),
                )
            };
            match allowed {
                Ok(()) => {
                    self.print(&format!("[server command] connect {target}"));
                    actions.push(ServerCommand::Connect(target));
                    // The session ends here: the rest of the batch is moot.
                    break;
                }
                Err(reason) => self.print(&format!(
                    "[blocked server command] connect {target}: {reason}"
                )),
            }
        }
        actions
    }

    /// A file of the player's inside the config directory.
    fn config_file(&self, file: &str) -> Result<PathBuf, String> {
        let path = Path::new(file);
        if !path
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            return Err("Use a path relative to the RustClient config directory.".into());
        }
        Ok(self
            .path
            .as_ref()
            .and_then(|path| path.parent())
            .ok_or("No configuration directory")?
            .join(path))
    }

    /// `writeconfig name.{cfg,toml}`: everything in effect now, as a file
    /// `exec` brings back.
    fn write_profile(&self, file: &str) -> Result<PathBuf, String> {
        let path = self.config_file(file)?;
        let kind = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        if self.path.as_deref() == Some(&path) {
            return Err("config.toml is saved by itself; pick another name.".into());
        }
        let text = match kind.as_deref() {
            Some("toml") => self.profile_toml(file),
            Some("cfg") => self.profile_cfg(file),
            _ => return Err("Name the file name.cfg or name.toml.".into()),
        };
        fs::write(&path, text).map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(path)
    }

    fn profile_cfg(&self, file: &str) -> String {
        let mut text = format!("// Apply in the console: exec {file}\n\n");
        for (name, value) in &self.values {
            if in_profile(name) && !value.contains('"') {
                text.push_str(&format!("{name} {}\n", quoted(value)));
            }
        }
        text.push_str("\nunbindall\n");
        for (key, command) in &self.binds {
            if !command.contains('"') {
                let key = quoted(&binds::file_name(key));
                text.push_str(&format!("bind {key} {}\n", quoted(command)));
            }
        }
        text
    }

    fn profile_toml(&self, file: &str) -> String {
        let mut sections: BTreeMap<&str, toml::Table> = BTreeMap::new();
        for (&name, value) in &self.values {
            if in_profile(name) {
                sections
                    .entry(section(name))
                    .or_default()
                    .insert(name.into(), toml_value(name, value));
            }
        }
        // Default commands without a key are listed empty, so they stay so.
        let defaults = Self::default();
        for (_, command) in self.binds.iter().chain(&defaults.binds) {
            let chords = self
                .keys_for(command)
                .map(|chord| toml::Value::String(binds::file_name(chord)))
                .collect();
            sections
                .entry("binds")
                .or_default()
                .insert(command.clone(), toml::Value::Array(chords));
        }
        let mut text = format!(
            "# Apply in the console: exec {file}\n\
             # [binds]: command = [\"key\", \"held+key\"]; an empty list unbinds.\n"
        );
        for (name, table) in sections {
            let section = toml::Table::from_iter([(name.to_owned(), table.into())]);
            text.push('\n');
            text.push_str(&section.to_string());
        }
        text
    }

    /// Lists the `.cfg` and `.toml` files available in the RustClient config directory for `exec`.
    pub fn available_configs(&self) -> Vec<String> {
        let Some(dir) = self.path.as_ref().and_then(|p| p.parent()) else {
            return Vec::new();
        };
        let Ok(entries) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                // config.toml is the settings themselves, not a profile.
                let is_cfg = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                    e.eq_ignore_ascii_case("cfg")
                        || e.eq_ignore_ascii_case("toml") && self.path.as_deref() != Some(&path)
                });
                if is_cfg && path.is_file() {
                    entry.file_name().into_string().ok()
                } else {
                    None
                }
            })
            .collect();
        names.sort_by_key(|name| name.to_ascii_lowercase());
        names
    }

    /// Default config filename restored when disconnecting from a server with a custom autoexec.
    pub fn default_config(&self) -> &str {
        let v = self.get("ui_default_config").trim();
        if v.is_empty() { "config.cfg" } else { v }
    }

    /// Parses the serialized `ui_config_autoexec` table into a map of `filename -> ConfigTrigger`.
    pub fn config_triggers(&self) -> BTreeMap<String, ConfigTrigger> {
        let mut map = BTreeMap::new();
        for entry in self.get("ui_config_autoexec").split(';') {
            let entry = entry.trim();
            if entry.is_empty() {
                continue;
            }
            let Some((file, spec)) = entry.split_once('=') else {
                continue;
            };
            let file = file.trim();
            if file.is_empty() {
                continue;
            }
            let trigger = if let Some(rest) = spec.strip_prefix("server:") {
                let addrs: Vec<SocketAddr> = rest
                    .split(',')
                    .filter_map(|s| s.trim().parse::<SocketAddr>().ok())
                    .collect();
                ConfigTrigger::ServerConnect(addrs)
            } else if let Some(key) = spec.strip_prefix("key:") {
                ConfigTrigger::Keybind(key.trim().to_owned())
            } else {
                ConfigTrigger::Manual
            };
            if trigger != ConfigTrigger::Manual {
                map.insert(file.to_owned(), trigger);
            }
        }
        map
    }

    pub fn config_trigger(&self, file: &str) -> ConfigTrigger {
        self.config_triggers()
            .remove(file)
            .unwrap_or(ConfigTrigger::Manual)
    }

    pub fn set_config_trigger(&mut self, file: &str, trigger: ConfigTrigger) {
        let mut map = self.config_triggers();
        // Remove any previous exec bind for this config.
        let exec_cmd = format!("exec {file}");
        self.binds
            .retain(|(_, cmd)| !cmd.eq_ignore_ascii_case(&exec_cmd));

        match &trigger {
            ConfigTrigger::Manual => {
                map.remove(file);
            }
            ConfigTrigger::ServerConnect(_) => {
                map.insert(file.to_owned(), trigger);
            }
            ConfigTrigger::Keybind(key) => {
                if !key.trim().is_empty() {
                    let norm = binds::normalize(key.trim());
                    self.binds.retain(|(k, _)| !k.eq_ignore_ascii_case(&norm));
                    self.binds.push((norm, exec_cmd));
                }
                map.insert(file.to_owned(), trigger);
            }
        }

        let encoded = map
            .into_iter()
            .filter_map(|(name, trig)| match trig {
                ConfigTrigger::Manual => None,
                ConfigTrigger::ServerConnect(addrs) => {
                    let list = addrs
                        .into_iter()
                        .map(|a| a.to_string())
                        .collect::<Vec<_>>()
                        .join(",");
                    Some(format!("{name}=server:{list}"))
                }
                ConfigTrigger::Keybind(key) => Some(format!("{name}=key:{key}")),
            })
            .collect::<Vec<_>>()
            .join(";");
        self.values.insert("ui_config_autoexec", encoded);
    }

    pub fn remember_windows(&self) -> bool {
        self.get("ui_remember_windows") != "0"
    }

    /// Returns the saved `(offset, extent)` for a named UI window if window
    /// layout persistence is enabled and an entry exists.
    pub fn window_layout(&self, name: &str) -> Option<([f32; 2], [f32; 2])> {
        if !self.remember_windows() {
            return None;
        }
        for entry in self.get("ui_window_layout").split(';') {
            let Some((key, rest)) = entry.split_once(':') else {
                continue;
            };
            if key != name {
                continue;
            }
            let mut nums = rest.split(',').filter_map(|v| v.parse::<f32>().ok());
            let (Some(ox), Some(oy), Some(ex), Some(ey)) =
                (nums.next(), nums.next(), nums.next(), nums.next())
            else {
                continue;
            };
            if ox.is_finite() && oy.is_finite() && ex.is_finite() && ey.is_finite() {
                return Some(([ox, oy], [ex, ey]));
            }
        }
        None
    }

    /// Saves `(offset, extent)` for a named UI window when `ui_remember_windows` is enabled.
    pub fn set_window_layout(&mut self, name: &str, offset: [f32; 2], extent: [f32; 2]) {
        if !self.remember_windows() {
            return;
        }
        let mut entries: Vec<(String, String)> = self
            .get("ui_window_layout")
            .split(';')
            .filter_map(|entry| {
                let (k, v) = entry.split_once(':')?;
                if k.is_empty() || v.is_empty() {
                    return None;
                }
                Some((k.to_string(), v.to_string()))
            })
            .collect();
        let val = format!(
            "{},{},{},{}",
            offset[0].round() as i32,
            offset[1].round() as i32,
            extent[0].round() as i32,
            extent[1].round() as i32
        );
        if let Some((_, existing)) = entries.iter_mut().find(|(k, _)| k == name) {
            if *existing == val {
                return;
            }
            *existing = val;
        } else {
            entries.push((name.to_string(), val));
        }
        let encoded = entries
            .into_iter()
            .map(|(k, v)| format!("{k}:{v}"))
            .collect::<Vec<_>>()
            .join(";");
        if self.set("ui_window_layout", &encoded).is_ok() && self.path.is_some() {
            self.persist();
        }
    }

    /// Clears all saved UI window positions and sizes.
    #[allow(dead_code)]
    pub fn reset_window_layouts(&mut self) {
        if self.set("ui_window_layout", "").is_ok() && self.path.is_some() {
            self.persist();
        }
    }

    /// Returns the first `.cfg` configured to auto-execute when connecting to `addr`.
    pub fn config_for_server(&self, addr: SocketAddr) -> Option<String> {
        for (file, trig) in self.config_triggers() {
            if let ConfigTrigger::ServerConnect(addrs) = trig
                && addrs.contains(&addr)
            {
                return Some(file);
            }
        }
        None
    }

    fn execute(&mut self, line: &str) -> Result<Response, String> {
        use Response::{Changed, Local};
        let words = words(line)?;
        let [command, args @ ..] = words.as_slice() else {
            return Ok(Local);
        };
        let command = command.to_ascii_lowercase();
        match (command.as_str(), args) {
            // Built-in commands come before aliases, aliases before variables.
            (name, _)
                if self.aliases.contains_key(name)
                    && !COMMANDS.contains(&name)
                    && !CLIENT_COMMANDS.contains(&name) =>
            {
                for command in split_line(&self.aliases[name]).into_iter().rev() {
                    self.buffer.push_front(command);
                }
            }
            ("alias", []) => {
                let lines: Vec<_> = self
                    .aliases
                    .iter()
                    .map(|(name, body)| format!("{name} = {body}"))
                    .collect();
                self.print(&lines.join("\n"));
            }
            ("alias", [name]) => {
                let body = self.aliases.get(&name.to_ascii_lowercase());
                let line = format!("{name} = {}", body.map_or("(none)", String::as_str));
                self.print(&line);
            }
            ("alias", [name, body @ ..]) => {
                self.aliases
                    .insert(name.to_ascii_lowercase(), body.join(" "));
            }
            ("wait", []) => return Ok(Response::Wait),
            ("toggle", [name, choices @ ..]) => {
                let name = name.to_ascii_lowercase();
                if !self.values.contains_key(name.as_str()) {
                    return Err(format!("Unknown variable: {name}"));
                }
                let current = self.get(&name);
                let next = if choices.is_empty() {
                    if current == "0" { "1" } else { "0" }.to_owned()
                } else {
                    let at = choices.iter().position(|choice| choice == current);
                    choices[at.map_or(0, |at| (at + 1) % choices.len())].clone()
                };
                self.set(&name, &next)?;
                return Ok(Changed);
            }
            ("incrementvar", [name, min, max, step]) => {
                let name = name.to_ascii_lowercase();
                let number = |text: &str| {
                    text.parse::<f32>()
                        .map_err(|_| format!("Not a number: {text}"))
                };
                let (min, max, step) = (number(min)?, number(max)?, number(step)?);
                // Past either end it comes round to the other.
                let mut value = number(self.get(&name))? + step;
                if value > max + 1e-4 {
                    value = min;
                } else if value < min - 1e-4 {
                    value = max;
                }
                let value = (value * 1000.0).round() / 1000.0;
                self.set(&name, &value.to_string())?;
                return Ok(Changed);
            }
            ("quit" | "exit", []) => return Ok(Response::Effect(Effect::Quit(false))),
            ("quit", [prompt]) if prompt.eq_ignore_ascii_case("prompt") => {
                return Ok(Response::Effect(Effect::Quit(true)));
            }
            ("setinfo", [key, value]) => {
                let key = key.to_ascii_lowercase();
                if self.values.contains_key(key.as_str()) {
                    self.set(&key, value)?;
                    return Ok(Changed);
                }
                let fits = |text: &str| {
                    text.len() <= 63
                        && !text.contains(['\\', '"'])
                        && !text.chars().any(char::is_control)
                };
                // `*` keys are the server's.
                if key.is_empty() || key.starts_with('*') || !fits(&key) || !fits(value) {
                    return Err("Invalid userinfo".into());
                }
                self.userinfo.insert(key.clone(), value.clone());
                let line = format!("setinfo \"{key}\" \"{value}\"");
                return Ok(Response::Effect(Effect::Forward(line)));
            }
            ("rcon_password", [value]) => self.rcon_password = value.clone(),
            ("rcon_address", [value]) => self.rcon_address = value.clone(),
            ("i18n_reload", []) => self.reload_locales(),
            ("echo", args) => self.print(&args.join(" ")),
            ("clear", []) => {
                self.log.clear();
                self.log_revision = self.log_revision.wrapping_add(1);
            }
            ("help", []) => self.print(&Self::complete("").join("  ")),
            ("cvarlist", args) if args.len() <= 1 => {
                let prefix = args
                    .first()
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                let mut lines: Vec<String> = self
                    .values
                    .iter()
                    .filter(|(k, _)| k.starts_with(&prefix))
                    .map(|(k, v)| format!("{k:<24} : {v}"))
                    .collect();
                let count = lines.len();
                lines.push(format!("{count} total cvars"));
                self.print(&lines.join("\n"));
            }
            ("cmdlist", args) if args.len() <= 1 => {
                let prefix = args
                    .first()
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                let mut cmds: Vec<&str> = COMMANDS
                    .iter()
                    .copied()
                    .filter(|c| c.starts_with(&prefix))
                    .collect();
                cmds.sort_unstable();
                let count = cmds.len();
                let mut lines: Vec<String> = cmds.into_iter().map(str::to_owned).collect();
                lines.push(format!("{count} total commands"));
                self.print(&lines.join("\n"));
            }
            ("find", [substr]) => {
                let needle = substr.to_ascii_lowercase();
                let mut lines = Vec::new();
                for &cmd in COMMANDS {
                    if cmd.contains(&needle) {
                        lines.push(format!("{cmd:<24} : [command]"));
                    }
                }
                for (k, v) in &self.values {
                    if k.contains(&needle) {
                        lines.push(format!("{k:<24} : {v}"));
                    }
                }
                lines.sort();
                if lines.is_empty() {
                    self.print(&format!("No commands or cvars matching '{substr}'"));
                } else {
                    self.print(&lines.join("\n"));
                }
            }
            ("setinfo", []) => {
                const USERINFO: &[&str] = &[
                    "name",
                    "rate",
                    "cl_updaterate",
                    "cl_cmdrate",
                    "cl_lc",
                    "cl_lw",
                    "cl_dlmax",
                    "model",
                    "topcolor",
                    "bottomcolor",
                ];
                let lines: Vec<String> = USERINFO
                    .iter()
                    .filter_map(|&k| self.values.get(k).map(|v| format!("{k:<20} {v}")))
                    .collect();
                self.print(&lines.join("\n"));
            }
            ("bind", [key, cmd @ ..]) if !cmd.is_empty() => {
                let key = binds::normalize(key);
                self.remove_bind(&key);
                self.binds.push((key, cmd.join(" ")));
                return Ok(Changed);
            }
            ("bind", [key]) => self.print(&format!(
                "{key} = {}",
                self.binding(&binds::normalize(key)).unwrap_or("(unbound)")
            )),
            ("bind", []) => {
                let lines: Vec<_> = self
                    .binds
                    .iter()
                    .map(|(key, cmd)| format!("{key} = {cmd}"))
                    .collect();
                self.print(&lines.join("\n"));
            }
            ("unbind", [key]) => {
                self.remove_bind(&binds::normalize(key));
                return Ok(Changed);
            }
            ("unbindall", []) => {
                self.binds.clear();
                return Ok(Changed);
            }
            ("writeconfig", []) => self.save().map_err(|error| error.to_string())?,
            ("writeconfig", [file]) => {
                let path = self.write_profile(file)?;
                self.print(&format!("Saved {}", path.display()));
            }
            ("exec", [file]) => {
                let path = self.config_file(file)?;
                self.exec(&path)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                return Ok(Changed);
            }
            ("connect", [address]) => {
                return Ok(Response::Effect(Effect::Connect(resolve_address(address)?)));
            }
            ("reconnect" | "retry", []) => return Ok(Response::Effect(Effect::Reconnect)),
            ("disconnect", []) => return Ok(Response::Effect(Effect::Disconnect)),
            ("toggleconsole", []) => return Ok(Response::Effect(Effect::ToggleConsole)),
            ("togglemenu", []) => return Ok(Response::Effect(Effect::ToggleMenu)),
            ("_pw", []) => self.print("Admin/VIP password is hidden."),
            (name, []) if self.values.contains_key(name) => {
                self.print(&format!("\"{name}\" is \"{}\"", self.get(name)))
            }
            (name, args) if self.values.contains_key(name) => {
                self.set(name, &args.join(" "))?;
                return Ok(Changed);
            }
            (name, _) if COMMANDS.contains(&name) => {
                return Err(format!("Invalid arguments for {name}"));
            }
            // The client's own commands and the server's are passed on.
            _ if line.len() <= 1024 && !line.chars().any(char::is_control) => {
                return Ok(Response::Effect(Effect::Forward(line.into())));
            }
            _ => return Err("Invalid server command".into()),
        }
        Ok(Local)
    }

    fn read_config(&mut self, path: &Path) -> std::io::Result<()> {
        let content = fs::read_to_string(path)?;
        for (i, line) in content.lines().enumerate() {
            let line = line.trim();
            let command = line
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if line.is_empty() || line.starts_with("//") || line.starts_with('#') {
                continue;
            }
            let result = if let Some(address) = line.strip_prefix("favourite ") {
                parse_address(address)
                    .map(|addr| {
                        self.favourites.insert(addr);
                    })
                    .map_err(|error| error.to_string())
            } else if let Some(address) = line.strip_prefix("master ") {
                self.masters.push(address.trim().to_owned());
                Ok(())
            } else if self.values.contains_key(command.as_str())
                || matches!(command.as_str(), "bind" | "unbind" | "unbindall")
            {
                self.execute(line).map(|_| ())
            } else {
                Err("Unsupported configuration command".into())
            };
            if let Err(error) = result {
                self.print(&format!("{}:{}: {error}", path.display(), i + 1));
            }
        }
        Ok(())
    }

    pub fn persist(&mut self) {
        if let Err(error) = self.save() {
            self.print(&format!("Could not save configuration: {error}"));
        }
    }

    fn save(&self) -> std::io::Result<()> {
        use std::io::Write;
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| std::io::Error::other("No configuration directory"))?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut options = fs::OpenOptions::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.write(true).create_new(true).open(&temporary)?;
        let result = (|| {
            file.write_all(self.to_toml().as_bytes())?;
            file.sync_all()?;
            fs::rename(&temporary, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result
    }
}

/// Fits a quoted userinfo value.
fn valid_password(value: &str) -> bool {
    value.len() <= 63 && !value.contains(['\\', '"']) && !value.chars().any(char::is_control)
}

/// The config section a variable is listed under.
/// A quoted word as `words` reads it back.
fn quoted(word: &str) -> String {
    format!("\"{}\"", word.replace('\\', "\\\\"))
}

fn toml_value(name: &str, value: &str) -> toml::Value {
    let text = || toml::Value::String(value.to_owned());
    if matches!(name, "name" | "_pw" | "crosshair_color") {
        return text();
    }
    if let Ok(number) = value.parse::<i64>() {
        return toml::Value::Integer(number);
    }
    value
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
        .map_or_else(text, toml::Value::Float)
}

/// Whether a saved profile carries `name`: not the secrets, nor what belongs
/// to this computer and its windows.
fn in_profile(name: &str) -> bool {
    !matches!(name, "_pw" | "password")
        && !["ui_", "vid_", "discord_", "audio_", "voice_input"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

fn section(name: &str) -> &'static str {
    let starts = |prefixes: &[&str]| prefixes.iter().any(|p| name.starts_with(p));
    match name {
        "name" | "rate" | "_pw" => "player",
        "cl_updaterate" | "cl_cmdrate" | "ex_interp" | "net_auto" => "network",
        "sensitivity" | "zoom_sensitivity_ratio" | "mlook" | "jlook" | "joystick" | "sv_aim" => {
            "mouse"
        }
        "volume" | "mp3volume" | "suitvolume" | "hisound" => "audio",
        _ if starts(&["snd_"]) => "audio",
        "vsync" | "gamma" | "brightness" | "fov" | "cl_widescreen_fov" => "video",
        _ if starts(&["m_"]) => "mouse",
        _ if starts(&["vid_", "gl_"]) => "video",
        _ if starts(&["voice_"]) => "voice",
        _ if starts(&["ui_"]) => "ui",
        _ => "game",
    }
}

enum Response {
    Local,
    Changed,
    /// `wait`: the rest of the commands run next frame.
    Wait,
    Effect(Effect),
}

fn config_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    base.map(|path| path.join("rustclient"))
}

pub fn mouse_key(button: winit::event::MouseButton) -> String {
    use winit::event::MouseButton;
    let number = match button {
        MouseButton::Left => 1,
        MouseButton::Right => 2,
        MouseButton::Middle => 3,
        MouseButton::Back => 4,
        MouseButton::Forward => 5,
        MouseButton::Other(number) => u32::from(number) + 6,
    };
    format!("Mouse{number}")
}

pub fn parse_address(text: &str) -> Result<SocketAddr, &'static str> {
    let text = text.trim();
    text.parse()
        .or_else(|_| {
            text.parse::<std::net::IpAddr>()
                .map(|ip| SocketAddr::new(ip, 27015))
        })
        .map_err(|_| "Enter a numeric IP address with an optional port.")
}

/// Like [`parse_address`], but also resolves a host name (`host` or `host:port`, default
/// port 27015). Blocks on DNS, so it is for explicit `connect` requests only.
pub fn resolve_address(text: &str) -> Result<SocketAddr, String> {
    use std::net::ToSocketAddrs;
    let text = text.trim();
    if let Ok(address) = parse_address(text) {
        return Ok(address);
    }
    let with_port = if text
        .rsplit_once(':')
        .is_some_and(|(_, port)| port.parse::<u16>().is_ok())
    {
        text.to_owned()
    } else {
        format!("{text}:27015")
    };
    with_port
        .to_socket_addrs()
        .map_err(|error| format!("Cannot resolve {text}: {error}"))?
        .find(SocketAddr::is_ipv4)
        .ok_or_else(|| format!("Cannot resolve {text} to an IPv4 address."))
}

fn words(line: &str) -> Result<Vec<String>, &'static str> {
    let mut result = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(first) = chars.next() {
        if first.is_whitespace() {
            continue;
        }
        if first == '/' && chars.peek() == Some(&'/') {
            break;
        }
        let mut word = String::new();
        if first == '"' {
            loop {
                match chars.next() {
                    Some('"') => break,
                    Some('\\') if matches!(chars.peek(), Some('"' | '\\')) => {
                        word.push(chars.next().unwrap())
                    }
                    Some(ch) => word.push(ch),
                    None => return Err("Unterminated quoted argument"),
                }
            }
        } else {
            word.push(first);
            while let Some(ch) = chars.next_if(|c| !c.is_whitespace()) {
                word.push(ch);
            }
        }
        result.push(word);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rustclient-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_server_password_is_never_saved() {
        let mut settings = Settings::default();
        settings.set("password", "sekret").unwrap();
        settings.set_server_password(SocketAddr::from(([127, 0, 0, 1], 9)), "other");
        assert!(!settings.to_toml().contains("sekret"));
        assert!(!settings.to_toml().contains("other"));
        assert!(settings.set("password", "a\\b").is_err());
    }

    #[test]
    fn language_command_saves_and_reload_refreshes_the_catalog() {
        let dir = temp_dir("language");
        let locales = dir.join("locales");
        fs::create_dir(&locales).unwrap();
        let locale = locales.join("ru.toml");
        fs::write(&locale, "[common]\nok = \"Принять\"").unwrap();

        let path = dir.join("config.toml");
        let mut settings = Settings {
            path: Some(path.clone()),
            i18n: i18n::I18n::load_from_config_dir("auto", Some(&dir)),
            ..Settings::default()
        };
        assert_eq!(settings.get("ui_language"), "auto");
        assert!(settings.set("ui_language", "../ru").is_err());
        settings.user_command("ui_language RU");
        assert_eq!(settings.i18n.active_code(), "ru");
        assert_eq!(settings.i18n.t(i18n::Key::CommonOk), "Принять");
        let mut restored = Settings::default();
        restored
            .read_toml(&fs::read_to_string(&path).unwrap())
            .unwrap();
        assert_eq!(restored.get("ui_language"), "ru");

        fs::write(locale, "[common]\nok = \"Хорошо\"").unwrap();
        settings.user_command("i18n_reload");
        assert_eq!(settings.i18n.t(i18n::Key::CommonOk), "Хорошо");
        fs::remove_dir_all(dir).unwrap();
    }

    fn forwarded(effect: Option<Effect>) -> Option<String> {
        match effect {
            Some(Effect::Forward(line)) => Some(line),
            _ => None,
        }
    }

    fn all_forwarded(settings: &mut Settings, line: &str) -> Vec<String> {
        settings.run(line);
        std::iter::from_fn(|| forwarded(settings.take_effect())).collect()
    }

    #[test]
    fn aliases_run_their_commands_and_wait_holds_the_rest() {
        let mut settings = Settings::default();
        settings.user_command(r#"alias +bhop "+jump; +duck""#);
        settings.user_command("alias greet say hello; say all");
        assert_eq!(all_forwarded(&mut settings, "+bhop"), ["+jump", "+duck"]);
        assert_eq!(
            all_forwarded(&mut settings, "greet"),
            ["say hello", "say all"]
        );
        settings.user_command(r#"alias throw "+jump; wait; -attack""#);
        assert_eq!(all_forwarded(&mut settings, "throw"), ["+jump"]);
        assert!(all_forwarded(&mut settings, "+use").is_empty());
        settings.frame();
        assert_eq!(forwarded(settings.take_effect()).unwrap(), "-attack");
        assert_eq!(forwarded(settings.take_effect()).unwrap(), "+use");
    }

    #[test]
    fn an_alias_calling_itself_is_stopped() {
        let mut settings = Settings::default();
        settings.user_command("alias loop loop");
        settings.user_command("loop");
        assert!(settings.log.back().unwrap().contains("calling itself"));
        assert_eq!(all_forwarded(&mut settings, "status"), ["status"]);
    }

    #[test]
    fn variables_toggle_step_and_take_setinfo() {
        let mut settings = Settings::default();
        settings.user_command("toggle cl_righthand");
        assert_eq!(settings.get("cl_righthand"), "0");
        settings.user_command("toggle sensitivity 1 2");
        settings.user_command("toggle sensitivity 1 2");
        assert_eq!(settings.get("sensitivity"), "2");
        settings.user_command("incrementvar volume 0 1 0.2");
        assert_eq!(settings.get("volume"), "0.9");
        settings.user_command("incrementvar volume 0 1 0.2");
        assert_eq!(settings.get("volume"), "0");
        let line = forwarded(settings.user_command("setinfo _vgui_menus 0")).unwrap();
        assert_eq!(line, r#"setinfo "_vgui_menus" "0""#);
        assert_eq!(settings.userinfo()["_vgui_menus"], "0");
        assert!(settings.user_command("setinfo *sid 1").is_none());
        assert!(matches!(
            settings.user_command("quit prompt"),
            Some(Effect::Quit(true))
        ));
    }

    #[test]
    fn exec_runs_any_command_but_keeps_unknown_settings_to_itself() {
        let dir = temp_dir("exec");
        let mut settings = Settings {
            path: Some(dir.join("config.toml")),
            ..Settings::default()
        };
        fs::write(
            dir.join("a.cfg"),
            "// note\ncl_bob 0.01\nalias x \"say hi\"\nx; vesthelm // buy\nexec b.cfg\n",
        )
        .unwrap();
        fs::write(dir.join("b.cfg"), "bind c +x\nsensitivity 2\n").unwrap();
        assert_eq!(
            all_forwarded(&mut settings, "exec a.cfg"),
            ["say hi", "vesthelm"]
        );
        assert_eq!(settings.get("sensitivity"), "2");
        assert_eq!(settings.binding("keyc"), Some("+x"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn config_round_trips_chords_and_unbound_commands() {
        let dir = temp_dir("toml");
        let path = dir.join("config.toml");
        let mut original = Settings {
            path: Some(path.clone()),
            ..Settings::default()
        };
        original.user_command("unbind w");
        original.user_command("unbind uparrow");
        original.user_command("bind lctrl+r drop");
        original.user_command(r#"bind x "say \"hi there\"""#);
        original.user_command(r#"name "Jane Doe""#);
        original.user_command("sensitivity 2.5");
        original.set("hud_color", "90 150 210").unwrap();
        original.set("crosshair_thickness", "3").unwrap();
        original.set("crosshair_t_shape", "1").unwrap();
        original
            .set("audio_output", "alsa_output.usb.Headphones")
            .unwrap();
        original
            .favourites
            .insert("127.0.0.1:27015".parse().unwrap());
        original.save().unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"+forward\" = []"), "{text}");
        assert!(text.contains("lctrl+r"), "{text}");
        assert!(!text.contains("+jump"), "defaults are not written: {text}");
        let mut loaded = Settings::default();
        loaded.open(&path);
        let sorted = |settings: &Settings| {
            let mut binds = settings.binds.clone();
            binds.sort();
            binds
        };
        assert_eq!(sorted(&loaded), sorted(&original));
        assert_eq!(loaded.values, original.values);
        assert_eq!(loaded.favourites, original.favourites);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn old_cfg_is_imported_once_and_a_broken_file_is_kept() {
        let dir = temp_dir("import");
        let path = dir.join("config.toml");
        fs::write(
            dir.join("config.cfg"),
            "name Old\nunbindall\nbind CTRL +duck\n",
        )
        .unwrap();
        let mut settings = Settings {
            path: Some(path.clone()),
            ..Settings::default()
        };
        settings.open(&path);
        assert_eq!(settings.get("name"), "Old");
        assert_eq!(settings.binding("controlright"), Some("+duck"));
        assert!(path.exists() && dir.join("config.cfg").exists());

        fs::write(&path, "not = [valid").unwrap();
        let mut broken = Settings {
            path: Some(path.clone()),
            ..Settings::default()
        };
        broken.open(&path);
        assert!(dir.join("config.toml.bad").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn exec_of_a_toml_profile_brings_the_default_binds_back() {
        let dir = std::env::temp_dir().join(format!("rc-profile-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let profile = dir.join("me.toml");
        fs::write(
            &profile,
            "[mouse]\nsensitivity = 2\n[binds]\ndrop = [\"j\"]\n",
        )
        .unwrap();
        let mut settings = Settings::default();
        settings.run("unbindall");
        settings.exec(&profile).unwrap();
        assert_eq!(settings.get("sensitivity"), "2");
        assert_eq!(settings.binding(&binds::normalize("j")), Some("drop"));
        assert_eq!(settings.binding(&binds::normalize("w")), Some("+forward"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn written_profiles_bring_the_same_settings_back() {
        let dir = std::env::temp_dir().join(format!("rc-write-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut saved = Settings::default();
        saved.path = Some(dir.join("config.toml"));
        saved.run("sensitivity 2; crosshair_color \"1 2 3\"; unbind w; unbind q");
        saved.run("bind j \"+a;+b\"; bind \\ +attack2; bind ; +mlook");
        for file in ["me.cfg", "me.toml"] {
            saved.run(&format!("writeconfig {file}"));
            let mut loaded = Settings::default();
            loaded.path = Some(dir.join("other.toml"));
            loaded.run("bind w drop");
            loaded.run(&format!("exec {file}"));
            assert_eq!(
                loaded.to_toml(),
                saved.to_toml(),
                "{file}: {:?}",
                loaded.log
            );
        }
        for bad in ["me", "config.toml", "../me.cfg"] {
            assert!(saved.write_profile(bad).is_err(), "{bad}");
        }
        // config.toml is there too, and is not a profile.
        assert!(dir.join("config.toml").exists());
        assert_eq!(
            saved.available_configs(),
            ["me.cfg", "me.toml", "other.toml"]
        );
        fs::remove_dir_all(dir).unwrap();
    }
}

pub fn localized_error<'a>(catalog: &'a i18n::Catalog, error: &'a str) -> &'a str {
    match error {
        "Unknown variable" => catalog.t(i18n::Key::ValidationUnknownVariable),
        "Enter a name of 1–31 bytes without quotes, backslashes or semicolons." => {
            catalog.t(i18n::Key::ValidationEnterANameOf131BytesWithoutQuotesBackslashesOrSemicolons)
        }
        "Enter three RGB values from 0 to 255." => {
            catalog.t(i18n::Key::ValidationEnterThreeRgbValuesFrom0To255)
        }
        "Enter auto or a valid language code." => {
            catalog.t(i18n::Key::ValidationEnterAutoOrAValidLanguageCode)
        }
        "Enter auto, small, medium, or large." => {
            catalog.t(i18n::Key::ValidationEnterAutoSmallMediumOrLarge)
        }
        "Enter at most 128 bytes without control characters." => {
            catalog.t(i18n::Key::ValidationEnterAtMost128BytesWithoutControlCharacters)
        }
        "Enter at most 1024 bytes without control characters." => {
            catalog.t(i18n::Key::ValidationEnterAtMost1024BytesWithoutControlCharacters)
        }
        "Enter 0 or 1." => catalog.t(i18n::Key::ValidationEnter0Or1),
        "Enter an integer rate." => catalog.t(i18n::Key::ValidationEnterAnIntegerRate),
        "Enter a finite number." => catalog.t(i18n::Key::ValidationEnterAFiniteNumber),
        "Enter a numeric IP address with an optional port." => {
            catalog.t(i18n::Key::ValidationEnterANumericIpAddressWithAnOptionalPort)
        }
        _ => error,
    }
}
