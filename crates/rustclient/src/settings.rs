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
    ("mp3volume", "0.5"),
    ("hisound", "1"),
    ("vid_renderer", "wgpu"),
    ("vid_resolution", "auto"),
    ("vid_aspect", "4:3"),
    ("vid_windowed", "1"),
    ("brightness", "0"),
    ("gamma", "2.5"),
    ("cl_widescreen_fov", "0"),
    ("gl_texture_filter", "1"),
    ("gl_use_shaders", "1"),
    ("voice_enable", "1"),
    ("voice_scale", "0.75"),
    ("voice_volume", "0.75"),
    ("voice_boost", "0"),
    ("ui_color_scheme", "Classic"),
    ("ui_server_tab", "Internet"),
    ("ui_server_columns", ""),
    ("ui_disable_auto_browser", "1"),
    ("hud_radar", "1"),
    ("cl_radartype", "0"),
    ("net_graph", "0"),
    ("cl_dynamiccrosshair", "1"),
    ("cl_minmodels", "0"),
    ("cl_autowepswitch", "1"),
    ("cl_righthand", "1"),
    ("cl_crosshair_translucent", "0"),
    ("cl_corpsestay", "600"),
    ("mp_decals", "300"),
    ("max_shells", "120"),
    ("max_smokepuffs", "120"),
    ("cl_smoke_quality", "0"),
    ("cl_buymenu", "0"),
    ("cl_centername", "1"),
    ("cl_autohelp", "0"),
    ("cl_endgamescreenshot", "0"),
    ("cl_observercrosshair", "1"),
    ("cl_hdmodels", "1"),
    ("cl_allowdownload", "0"),
    ("volume", "0.7"),
    ("fov", "90"),
    ("name", "RustPlayer"),
    ("rate", "25000"),
    ("vsync", "1"),
    ("crosshair_size", "small"),
    ("crosshair_color", "50 250 50"),
];

/// Stock CS 1.6 keys (gfx/shell/kb_def.lst), under this client's command names.
pub const BINDS: &[(&str, &str, &str)] = &[
    ("ArrowUp", "+forward", "Move forward"),
    ("KeyW", "+forward", "Move forward"),
    ("ArrowDown", "+back", "Move backward"),
    ("KeyS", "+back", "Move backward"),
    ("ArrowLeft", "+left", "Turn left"),
    ("ArrowRight", "+right", "Turn right"),
    ("KeyA", "+moveleft", "Move left"),
    ("KeyD", "+moveright", "Move right"),
    ("KeyH", "+commandmenu", "Command menu"),
    ("KeyK", "+voicerecord", "Voice transmit"),
    ("KeyB", "buy", "Buy menu"),
    ("Comma", "primammo", "Buy primary ammo"),
    ("Period", "secammo", "Buy secondary ammo"),
    ("KeyO", "buyequip", "Buy equipment"),
    ("F1", "autobuy", "Auto-buy"),
    ("F2", "rebuy", "Re-buy"),
    ("KeyM", "chooseteam", "Choose team"),
    ("KeyZ", "radio1", "Radio commands"),
    ("KeyX", "radio2", "Group radio"),
    ("KeyC", "radio3", "Radio responses"),
    ("KeyG", "drop", "Drop weapon"),
    ("KeyN", "nightvision", "Night vision"),
    ("Space", "+jump", "Jump"),
    ("ControlLeft", "+duck", "Duck"),
    ("Tab", "+showscores", "Scoreboard"),
    ("KeyI", "showbriefing", "Mission briefing"),
    ("KeyE", "+use", "Use"),
    ("Quote", "+moveup", "Swim up"),
    ("Slash", "+movedown", "Swim down"),
    ("PageUp", "+lookup", "Look up"),
    ("PageDown", "+lookdown", "Look down"),
    ("End", "force_centerview", "Look straight ahead"),
    ("AltLeft", "+strafe", "Strafe modifier"),
    ("Insert", "+klook", "Keyboard look"),
    ("Semicolon", "+mlook", "Mouse look"),
    ("KeyR", "+reload", "Reload"),
    ("ShiftLeft", "+walk", "Walk"),
    ("Mouse1", "+attack", "Fire"),
    ("Enter", "+attack", "Fire"),
    ("Mouse2", "+attack2", "Secondary fire"),
    ("Backslash", "+attack2", "Secondary fire"),
    ("KeyF", "impulse 100", "Flashlight"),
    ("KeyT", "impulse 201", "Spray logo"),
    ("Digit1", "slot1", "Primary weapon"),
    ("Digit2", "slot2", "Secondary weapon"),
    ("Digit3", "slot3", "Knife"),
    ("Digit4", "slot4", "Grenades"),
    ("Digit5", "slot5", "Bomb"),
    ("Digit6", "slot6", "Slot 6"),
    ("Digit7", "slot7", "Slot 7"),
    ("Digit8", "slot8", "Slot 8"),
    ("Digit9", "slot9", "Slot 9"),
    ("Digit0", "slot10", "Slot 10"),
    ("WheelUp", "invprev", "Previous weapon"),
    ("BracketLeft", "invprev", "Previous weapon"),
    ("WheelDown", "invnext", "Next weapon"),
    ("BracketRight", "invnext", "Next weapon"),
    ("KeyQ", "lastinv", "Last weapon"),
    ("F5", "snapshot", "Screenshot"),
    ("F10", "quit", "Quit"),
    ("Escape", "togglemenu", "Toggle menu"),
    ("Backquote", "toggleconsole", "Toggle console"),
    ("KeyY", "messagemode", "Chat"),
    ("KeyU", "messagemode2", "Team chat"),
    ("KeyV", "lookat", "Look at"),
];

const COMMANDS: &[&str] = &[
    "help",
    "echo",
    "clear",
    "bind",
    "unbind",
    "unbindall",
    "exec",
    "writeconfig",
    "connect",
    "reconnect",
    "disconnect",
    "toggleconsole",
    "togglemenu",
];

pub enum Effect {
    Forward(String),
    Connect(SocketAddr),
    /// Spawn an external ReHLDS/HLDS process for `map`, then connect locally.
    CreateServer(String),
    Reconnect,
    Disconnect,
    ToggleConsole,
    ToggleMenu,
    /// Toggle local mute for a 0-based voice/player slot.
    ToggleMute(u8),
}

pub struct Settings {
    path: Option<PathBuf>,
    values: BTreeMap<&'static str, String>,
    binds: Vec<(String, String)>,
    pub favourites: BTreeSet<SocketAddr>,
    /// Master servers as `host:port`; empty means the built-in list.
    pub masters: Vec<String>,
    pub log: VecDeque<String>,
    pub log_revision: u64,
    pub no_vsync: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            path: None,
            values: CVARS
                .iter()
                .map(|&(key, value)| (key, value.into()))
                .collect(),
            binds: BINDS
                .iter()
                .map(|&(key, cmd, _)| (key.to_ascii_lowercase(), cmd.into()))
                .collect(),
            favourites: BTreeSet::new(),
            masters: Vec::new(),
            log: VecDeque::new(),
            log_revision: 0,
            no_vsync: false,
        }
    }
}

impl Settings {
    pub fn load(no_vsync: bool) -> Client {
        let mut settings = Self {
            path: config_dir().map(|path| path.join("config.cfg")),
            no_vsync,
            ..Self::default()
        };
        settings.print("RustClient console");
        settings.print("Type help to list commands and variables.");
        if let Some(path) = settings.path.clone() {
            match settings.read_config(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => settings.print(&format!("{}: {error}", path.display())),
            }
        }
        Rc::new(RefCell::new(settings))
    }

    pub fn get(&self, name: &str) -> &str {
        self.values.get(name).map_or("", String::as_str)
    }

    pub fn number(&self, name: &str) -> f32 {
        self.get(name).parse().unwrap_or_default()
    }

    pub fn vsync(&self) -> bool {
        !self.no_vsync && self.get("vsync") == "1"
    }

    pub fn color(&self) -> [f32; 4] {
        let alpha = if self.get("cl_crosshair_translucent") == "1" {
            0.55
        } else {
            0.9
        };
        let mut result = [1.0, 1.0, 1.0, alpha];
        for (target, input) in result
            .iter_mut()
            .zip(self.get("crosshair_color").split_whitespace())
            .take(3)
        {
            *target = input.parse::<f32>().unwrap_or(255.0) / 255.0;
        }
        result
    }

    pub fn crosshair_scale(&self) -> f32 {
        match self.get("crosshair_size") {
            "auto" | "0" | "0.0" => 1.0,
            "small" | "1" | "1.0" => 1.0,
            "medium" | "2" | "2.0" => 2.0,
            "large" | "3" | "3.0" => 3.0,
            other => other.parse::<f32>().unwrap_or(1.0).clamp(0.5, 3.0),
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
            "crosshair_color" => {
                let channels: Result<Vec<u8>, _> =
                    value.split_whitespace().map(str::parse).collect();
                let [r, g, b] = channels
                    .ok()
                    .and_then(|v| v.try_into().ok())
                    .ok_or("Enter three RGB values from 0 to 255.")?;
                format!("{r} {g} {b}")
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
            "_pw" | "cl_logofile" | "cl_logocolor" | "vid_renderer" | "vid_resolution"
            | "vid_aspect" | "ui_color_scheme" | "ui_server_tab" | "ui_server_columns" => {
                if value.len() > 128 || value.chars().any(char::is_control) {
                    return Err("Enter at most 128 bytes without control characters.");
                }
                value.into()
            }
            "vsync"
            | "m_reverse"
            | "mlook"
            | "m_filter"
            | "joystick"
            | "jlook"
            | "sv_aim"
            | "m_rawinput"
            | "hisound"
            | "vid_windowed"
            | "cl_widescreen_fov"
            | "gl_texture_filter"
            | "gl_use_shaders"
            | "voice_enable"
            | "voice_boost"
            | "ui_disable_auto_browser"
            | "hud_radar"
            | "cl_radartype"
            | "cl_dynamiccrosshair"
            | "cl_minmodels"
            | "cl_autowepswitch"
            | "cl_righthand"
            | "cl_crosshair_translucent"
            | "cl_centername"
            | "cl_autohelp"
            | "cl_endgamescreenshot"
            | "cl_observercrosshair"
            | "cl_hdmodels"
            | "cl_allowdownload"
            | "cl_buymenu"
            | "cl_smoke_quality" => match value {
                "1" | "true" | "on" => "1".into(),
                "0" | "false" | "off" => "0".into(),
                "2" if name == "cl_smoke_quality" => "2".into(),
                _ => return Err("Enter 0 or 1."),
            },
            "rate" => value
                .parse::<u32>()
                .map_err(|_| "Enter an integer rate.")?
                .clamp(1000, 100000)
                .to_string(),
            _ => {
                let (min, max) = match name {
                    "sensitivity" => (0.2, 20.0),
                    "volume" | "mp3volume" | "suitvolume" | "voice_scale" | "voice_volume" => {
                        (0.0, 1.0)
                    }
                    "brightness" => (0.0, 2.0),
                    "gamma" => (1.0, 3.0),
                    "fov" => (60.0, 120.0),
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
                if matches!(key, "gamma" | "brightness" | "gl_texture_filter") {
                    self.print(&format!("{key} saved (applies on the next map load)"));
                } else if !matches!(
                    key,
                    "name"
                        | "rate"
                        | "_pw"
                        | "volume"
                        | "mp3volume"
                        | "suitvolume"
                        | "hisound"
                        | "sensitivity"
                        | "fov"
                        | "vsync"
                        | "crosshair_color"
                        | "crosshair_size"
                        | "cl_crosshair_translucent"
                        | "m_reverse"
                        | "mlook"
                        | "m_rawinput"
                        | "m_filter"
                        | "vid_resolution"
                        | "vid_windowed"
                        | "vid_aspect"
                        | "cl_dynamiccrosshair"
                        | "cl_minmodels"
                        | "cl_autowepswitch"
                        | "cl_righthand"
                        | "ui_server_tab"
                        | "ui_server_columns"
                        | "ui_color_scheme"
                        | "ui_disable_auto_browser"
                        | "cl_widescreen_fov"
                        | "voice_enable"
                        | "voice_scale"
                        | "voice_volume"
                        | "voice_boost"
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

    pub fn binding(&self, key: &str) -> Option<&str> {
        let find = |key: &str| {
            self.binds
                .iter()
                .find(|(bound, _)| bound.eq_ignore_ascii_case(key))
                .map(|(_, command)| command.as_str())
        };
        // As in the engine, one SHIFT/CTRL/ALT bind covers both sides unless
        // the right key has a bind of its own.
        find(key).or_else(|| match key.to_ascii_lowercase().as_str() {
            "shiftright" => find("shiftleft"),
            "controlright" => find("controlleft"),
            "altright" => find("altleft"),
            _ => None,
        })
    }

    pub fn keys_for<'a>(&'a self, command: &'a str) -> impl Iterator<Item = &'a str> {
        self.binds
            .iter()
            .filter_map(move |(key, bound)| (bound == command).then_some(key.as_str()))
    }

    pub fn unbind_command(&mut self, command: &str) {
        self.binds.retain(|(_, bound)| bound != command);
    }

    pub fn rebind(&mut self, key: &str, command: &str, alternate: bool) {
        let key = key.to_ascii_lowercase();
        let slot = self
            .keys_for(command)
            .nth(usize::from(alternate))
            .map(str::to_owned);
        if slot.as_deref() == Some(&key) {
            return;
        }
        if let Some(previous) = slot.as_deref()
            && self.binding(&key) == Some(command)
        {
            for (bound, _) in &mut self.binds {
                if bound == previous {
                    bound.clone_from(&key);
                } else if *bound == key {
                    *bound = previous.to_owned();
                }
            }
            return;
        }
        self.remove_bind(&key);
        if let Some(entry) =
            slot.and_then(|slot| self.binds.iter_mut().find(|(bound, _)| *bound == slot))
        {
            entry.0 = key;
        } else {
            self.binds.push((key, command.into()));
        }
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
            .chain(CVARS.iter().map(|&(name, _)| name))
            .filter(|name| name.starts_with(&prefix))
            .collect()
    }

    pub fn user_command(&mut self, line: &str) -> Option<Effect> {
        let result = self.execute(line);
        match result {
            Ok(Response::Effect(effect)) => Some(effect),
            Ok(Response::Local) => None,
            Ok(Response::Changed) => {
                self.persist();
                None
            }
            Err(error) => {
                self.print(&error);
                None
            }
        }
    }

    pub fn server_text(&mut self, text: &str) -> Vec<String> {
        let mut commands = Vec::new();
        for line in text.lines() {
            self.print(&format!("[server command] {line}"));
            if let Some(command) = line
                .trim()
                .strip_prefix("cmd ")
                .filter(|s| !s.contains(['\0', ';']) && s.len() <= 512)
            {
                commands.push(command.to_owned());
            }
        }
        commands
    }

    fn execute(&mut self, line: &str) -> Result<Response, String> {
        use Response::{Changed, Local};
        let words = words(line)?;
        let [command, args @ ..] = words.as_slice() else {
            return Ok(Local);
        };
        let command = command.to_ascii_lowercase();
        match (command.as_str(), args) {
            ("echo", args) => self.print(&args.join(" ")),
            ("clear", []) => {
                self.log.clear();
                self.log_revision = self.log_revision.wrapping_add(1);
            }
            ("help", []) => self.print(&Self::complete("").join("  ")),
            ("bind", [key, cmd @ ..]) if !cmd.is_empty() => {
                let key = bind_key(key);
                self.remove_bind(&key);
                self.binds.push((key, cmd.join(" ")));
                return Ok(Changed);
            }
            ("bind", [key]) => self.print(&format!(
                "{key} = {}",
                self.binding(&bind_key(key)).unwrap_or("(unbound)")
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
                self.remove_bind(&bind_key(key));
                return Ok(Changed);
            }
            ("unbindall", []) => {
                self.binds.clear();
                return Ok(Changed);
            }
            ("writeconfig", []) => self.save().map_err(|error| error.to_string())?,
            ("exec", [file]) => {
                let path = Path::new(file);
                if !path
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_)))
                {
                    return Err("Use a path relative to the RustClient config directory.".into());
                }
                let path = self
                    .path
                    .as_ref()
                    .and_then(|path| path.parent())
                    .ok_or("No configuration directory")?
                    .join(path);
                self.read_config(&path)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
                return Ok(Changed);
            }
            ("connect", [address]) => {
                return Ok(Response::Effect(Effect::Connect(
                    parse_address(address).map_err(|error| error.to_string())?,
                )));
            }
            ("reconnect", []) => return Ok(Response::Effect(Effect::Reconnect)),
            ("disconnect", []) => return Ok(Response::Effect(Effect::Disconnect)),
            ("toggleconsole", []) => return Ok(Response::Effect(Effect::ToggleConsole)),
            ("togglemenu", []) => return Ok(Response::Effect(Effect::ToggleMenu)),
            ("_pw", []) => self.print("Admin/VIP password is hidden."),
            (name, []) if self.values.contains_key(name) => {
                self.print(&format!("{name} = {}", self.get(name)))
            }
            (name, args) if self.values.contains_key(name) => {
                self.set(name, &args.join(" "))?;
                return Ok(Changed);
            }
            (name, _) if COMMANDS.contains(&name) => {
                return Err(format!("Invalid arguments for {name}"));
            }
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
            writeln!(file, "// RustClient configuration")?;
            for (name, value) in &self.values {
                writeln!(file, "{name} {}", quote(value))?;
            }
            writeln!(file, "unbindall")?;
            for (key, cmd) in &self.binds {
                writeln!(file, "bind {} {}", quote(key), quote(cmd))?;
            }
            for master in &self.masters {
                writeln!(file, "master {master}")?;
            }
            for addr in &self.favourites {
                writeln!(file, "favourite {addr}")?;
            }
            file.sync_all()?;
            fs::rename(&temporary, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result
    }
}

enum Response {
    Local,
    Changed,
    Effect(Effect),
}

fn config_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .map(|path| path.join("rustclient"))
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

fn bind_key(key: &str) -> String {
    let key = key.to_ascii_lowercase();
    match key.as_str() {
        "`" | "~" => "backquote".into(),
        "ctrl" => "controlleft".into(),
        "alt" => "altleft".into(),
        "pgup" => "pageup".into(),
        "pgdn" => "pagedown".into(),
        "ins" => "insert".into(),
        "del" => "delete".into(),
        "'" => "quote".into(),
        "/" => "slash".into(),
        ";" => "semicolon".into(),
        "," => "comma".into(),
        "." => "period".into(),
        "[" => "bracketleft".into(),
        "]" => "bracketright".into(),
        "\\" => "backslash".into(),
        "shift" => "shiftleft".into(),
        "esc" => "escape".into(),
        "uparrow" => "arrowup".into(),
        "downarrow" => "arrowdown".into(),
        "leftarrow" => "arrowleft".into(),
        "rightarrow" => "arrowright".into(),
        "mwheelup" => "wheelup".into(),
        "mwheeldown" => "wheeldown".into(),
        _ if key.len() == 1 && key.as_bytes()[0].is_ascii_alphabetic() => format!("key{key}"),
        _ if key.len() == 1 && key.as_bytes()[0].is_ascii_digit() => format!("digit{key}"),
        _ => key,
    }
}

fn quote(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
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

    #[test]
    fn config_round_trips_unbound_keys_and_quoted_commands() {
        let dir = std::env::temp_dir().join(format!(
            "rustclient-config-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let path = dir.join("config.cfg");
        let mut original = Settings {
            path: Some(path.clone()),
            ..Settings::default()
        };
        original.user_command("unbind w");
        original.user_command(r#"bind x "say \"hi there\"""#);
        original.user_command(r#"name "Jane Doe""#);
        original
            .favourites
            .insert("127.0.0.1:27015".parse().unwrap());
        original.save().unwrap();
        let mut loaded = Settings::default();
        loaded.read_config(&path).unwrap();
        assert_eq!(loaded.binds, original.binds);
        assert_eq!(loaded.values, original.values);
        assert_eq!(loaded.favourites, original.favourites);
        fs::remove_dir_all(dir).unwrap();
    }
}
