mod game_ui;
mod utility;
pub use utility::Kind as UtilityKind;
pub use game_ui::Team as GameTeam;

use std::{collections::HashMap, fs, path::PathBuf, process::Command, sync::Arc};

use ab_glyph::FontArc;
use gui::{
    input::{Input, Target},
    keyvalues::{self, Value},
    layout::{Align, Rect},
    scheme::{Color, Font as SchemeFont, Localization, Scheme},
};
use winit::{
    event::{ElementState, MouseButton, WindowEvent},
    keyboard::{Key, KeyCode, PhysicalKey},
};

use crate::{
    game_files::GameFiles,
    gui_renderer::{Draw, Face, Paint},
    tga::Tga,
};

const FLAGS: &[&str] = &["LINUX", "POSIX"];
const MUTED: Color = [151, 173, 190, 255];
#[derive(Clone, Copy, Default)]
pub struct Session {
    pub active: bool,
}

pub enum Action {
    Resume,
    Disconnect,
    CancelLoading,
    CloseGameUi,
    Command(crate::settings::Effect),
    Quit,
}

#[derive(Clone, Copy)]
enum Route {
    Resume,
    Disconnect,
    Utility(UtilityKind),
}

struct Entry {
    label: String,
    hotkey: Option<char>,
    route: Option<Route>,
    only_in_game: bool,
}

use UtilityKind::{Create, Options, Players, Quit, Servers};

impl Entry {
    fn new(label: &str, hotkey: char, route: Route, only_in_game: bool) -> Self {
        Self {
            label: label.into(),
            hotkey: Some(hotkey),
            route: Some(route),
            only_in_game,
        }
    }

    fn blank(only_in_game: bool) -> Self {
        Self {
            label: String::new(),
            hotkey: None,
            route: None,
            only_in_game,
        }
    }
}

fn default_entries() -> Vec<Entry> {
    vec![
        Entry::new("Resume game", 'r', Route::Resume, true),
        Entry::new("Disconnect", 'd', Route::Disconnect, true),
        Entry::new("Player list", 'p', Route::Utility(Players), true),
        Entry::blank(true),
        Entry::new("New game", 'n', Route::Utility(Create), false),
        Entry::new("Find servers", 'f', Route::Utility(Servers), false),
        Entry::new("Options", 'o', Route::Utility(Options), false),
        Entry::new("Quit", 'q', Route::Utility(Quit), false),
    ]
}

fn parse_label(text: &str) -> (String, Option<char>) {
    let mut label = String::new();
    let mut hotkey = None;
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch == '&' {
            if let Some(next) = chars.next() {
                if next != '&' {
                    hotkey.get_or_insert(next);
                }
                label.push(next);
            }
        } else {
            label.push(ch);
        }
    }
    if hotkey.is_none() {
        hotkey = label.chars().find(char::is_ascii_alphabetic);
    }
    (
        label,
        hotkey.map(|ch| ch.to_ascii_lowercase()),
    )
}

fn load_entries(files: &GameFiles) -> Vec<Entry> {
    let mut language = Localization::default();
    for name in [
        "gameui_english.txt",
        "valve_english.txt",
        "cstrike_english.txt",
    ] {
        if let Some(value) = resource(files, name) {
            language.import(&value);
        }
    }
    let Some(menu) = resource(files, "GameMenu.res") else {
        return default_entries();
    };
    let mut items: Vec<(u32, &Value)> = menu
        .root()
        .entries()
        .iter()
        .filter_map(|(key, value)| Some((key.parse().ok()?, value)))
        .collect();
    items.sort_by_key(|(order, _)| *order);
    let entries: Vec<_> = items
        .into_iter()
        .map(|(_, value)| {
            let only_in_game = value.text("OnlyInGame") == Some("1");
            let command = value.text("command").unwrap_or_default();
            let (label, hotkey) = parse_label(language.resolve(value.text("label").unwrap_or("")));
            let route = match command {
                "ResumeGame" => Some(Route::Resume),
                "Disconnect" => Some(Route::Disconnect),
                "OpenPlayerListDialog" => Some(Route::Utility(Players)),
                "OpenCreateMultiplayerGameDialog" => Some(Route::Utility(Create)),
                "OpenServerBrowser" => Some(Route::Utility(Servers)),
                "OpenOptionsDialog" => Some(Route::Utility(Options)),
                "Quit" => Some(Route::Utility(Quit)),
                _ => None,
            };
            Entry {
                label,
                hotkey: route.and(hotkey),
                route,
                only_in_game,
            }
        })
        .collect();
    if entries
        .iter()
        .any(|entry| entry.route.is_some() && !entry.only_in_game)
    {
        entries
    } else {
        default_entries()
    }
}

pub fn options_tab(value: &str) -> Option<usize> {
    utility::options_tab(value)
}

struct Artwork {
    background: Option<Arc<Tga>>,
    logo: Option<Arc<Tga>>,
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

fn image(files: &GameFiles, path: &str) -> Option<Tga> {
    Tga::parse(&fs::read(files.find(path)?).ok()?).ok()
}

fn cover(area: Rect, [width, height]: [f32; 2]) -> Rect {
    let scale = (area.w / width).max(area.h / height);
    let (w, h) = (width * scale, height * scale);
    rect(
        area.x + (area.w - w) * 0.5,
        area.y + (area.h - h) * 0.5,
        w,
        h,
    )
}

impl Artwork {
    fn load(files: &GameFiles) -> Self {
        Self {
            background: files
                .find("resource/BackgroundLayout.txt")
                .and_then(|path| fs::read(path).ok())
                .and_then(|layout| Self::compose(files, &keyvalues::decode(&layout)))
                .or_else(|| {
                    ["resource/background.tga", "gfx/vgui/background.tga"]
                        .into_iter()
                        .find_map(|path| image(files, path))
                })
                .filter(|image| image.width > 0 && image.height > 0)
                .map(Arc::new),
            logo: ["resource/logo_game.tga", "resource/game_menu.tga"]
                .into_iter()
                .find_map(|path| image(files, path))
                .filter(|image| image.width > 0 && image.height > 0)
                .map(Arc::new),
        }
    }

    fn compose(files: &GameFiles, layout: &str) -> Option<Tga> {
        let mut lines = layout.lines().map(|line| {
            line.split("//")
                .next()
                .unwrap_or("")
                .split_ascii_whitespace()
        });
        let (width, height) = lines.find_map(|mut words| {
            if words.next()? != "resolution" {
                return None;
            }
            Some((
                words.next()?.parse::<u16>().ok()?,
                words.next()?.parse::<u16>().ok()?,
            ))
        })?;
        if width == 0 || height == 0 {
            return None;
        }
        let (width, height) = (usize::from(width), usize::from(height));
        let mut tiles = Vec::new();
        for mut words in lines {
            let (Some(path), Some("fit"), Some(x), Some(y)) =
                (words.next(), words.next(), words.next(), words.next())
            else {
                continue;
            };
            let tile = image(files, &path.replace('\\', "/"))?;
            tiles.push((tile, x.parse::<usize>().ok()?, y.parse::<usize>().ok()?));
        }
        if tiles.is_empty()
            || width >= crate::gui_renderer::ATLAS_SIZE as usize
            || height >= crate::gui_renderer::ATLAS_SIZE as usize
        {
            return None;
        }
        // Assemble source pixels before scaling so tile boundaries share one texture.
        let mut rgba = vec![0; width * height * 4];
        for (tile, x, y) in tiles {
            if x >= width || y >= height || tile.width == 0 {
                continue;
            }
            let stride = tile.width as usize * 4;
            let bytes = stride.min((width - x) * 4);
            for (row, source) in tile.rgba.chunks_exact(stride).take(height - y).enumerate() {
                let start = ((y + row) * width + x) * 4;
                rgba[start..start + bytes].copy_from_slice(&source[..bytes]);
            }
        }
        Some(Tga {
            width: width as u32,
            height: height as u32,
            rgba,
        })
    }

    fn paint(&self, area: Rect, out: &mut Vec<Draw>) {
        if let Some(image) = &self.background {
            out.push(Draw {
                clip: area,
                paint: Paint::Image(
                    cover(area, [image.width as f32, image.height as f32]),
                    "menu background".into(),
                    image.clone(),
                ),
            });
        }
    }

    fn paint_logo(&self, bounds: Rect, out: &mut Vec<Draw>) {
        if let Some(image) = &self.logo {
            out.push(Draw {
                clip: bounds,
                paint: Paint::Image(bounds, "menu logo".into(), image.clone()),
            });
        }
    }
}

/// Valve proportional scale: values in .res / scheme are for 640×480.
fn proportional(size: [f32; 2], value: f32) -> f32 {
    value * (size[1] / 480.0).max(0.5)
}

pub(crate) fn fit_scale(size: [f32; 2], dpi: f32, minimum: [f32; 2]) -> f32 {
    dpi.min(size[0] / minimum[0]).min(size[1] / minimum[1])
}

pub(crate) fn scaled_pixels(pixels: u16, scale: f32) -> u16 {
    (f32::from(pixels) * scale).round().max(1.0) as u16
}

fn menu_metrics(size: [f32; 2], scheme: &Scheme, count: usize) -> (f32, f32, f32, f32) {
    let item_h = scheme
        .base_settings
        .get("mainmenu.menuitemheight")
        .or_else(|| scheme.base_settings.get("ingamedesktop.menuitemheight"))
        .and_then(|v| v.parse().ok())
        .unwrap_or(30.0);
    let inset = scheme
        .base_settings
        .get("mainmenu.inset")
        .or_else(|| scheme.base_settings.get("ingamedesktop.gamemenuinset"))
        .and_then(|v| v.parse().ok())
        .unwrap_or(32.0);
    let item_h = proportional(size, item_h);
    let inset = proportional(size, inset);
    let x = proportional(size, 15.0);
    let menu_h = count as f32 * item_h;
    let y = (size[1] - menu_h - inset).max(proportional(size, 240.0));
    (x, y, item_h, inset)
}

fn row_bounds(size: [f32; 2], x: f32, y: f32, item_h: f32, index: usize) -> Rect {
    rect(
        x,
        y + index as f32 * item_h,
        proportional(size, 220.0),
        item_h,
    )
}

fn resource(files: &GameFiles, name: &str) -> Option<Value> {
    load_resource(files.find(&format!("resource/{name}"))?)
}

fn load_resource(path: PathBuf) -> Option<Value> {
    match keyvalues::load(&path, FLAGS) {
        Ok(value) => Some(value),
        Err(error) => {
            eprintln!("menu: {}: {error}", path.display());
            None
        }
    }
}

fn load_scheme_text(text: &str) -> Option<Value> {
    keyvalues::parse(text, FLAGS).ok()
}

pub(crate) fn bundled_resource(name: &str) -> Option<Value> {
    let text = match name {
        "OptionsSubMultiplayer.res" => {
            Some(include_str!("../assets/schemes/OptionsSubMultiplayer.res"))
        }
        "OptionsSubKeyboard.res" => {
            Some(include_str!("../assets/schemes/OptionsSubKeyboard.res"))
        }
        "OptionsSubMouse.res" => Some(include_str!("../assets/schemes/OptionsSubMouse.res")),
        _ => None,
    }?;
    load_scheme_text(text)
}

/// GameUI chrome: platform TrackerScheme, then installed overrides, then
/// bundled ClassicPlus (NextClient default) so Steam installs match CS look.
pub(crate) fn gameui_scheme(files: &GameFiles) -> Scheme {
    let mut scheme = Scheme::default();
    for path in [
        files.platform_resource("resource/TrackerScheme.res"),
        files.valve_fallback().find("resource/TrackerScheme.res"),
        files.find("resource/TrackerScheme.res"),
        files.find("resource/schemes/TrackerScheme_ClassicPlus.res"),
        files.find("resource/schemes/TrackerScheme_ClassicPlusTahoma.res"),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(value) = load_resource(path) {
            scheme.import(&value);
        }
    }
    if let Some(value) =
        load_scheme_text(include_str!("../assets/schemes/TrackerScheme_ClassicPlus.res"))
    {
        scheme.import(&value);
    }
    scheme
}

#[derive(Default)]
pub(crate) struct Fonts {
    custom: HashMap<String, PathBuf>,
    system: HashMap<(String, u16), Option<PathBuf>>,
}

impl Fonts {
    fn custom(files: &GameFiles, scheme: &Scheme) -> Self {
        let mut fonts = Self::default();
        let mut register = |path: PathBuf| {
            let Some(stem) = path.file_stem() else {
                return;
            };
            let name = stem.to_string_lossy().to_ascii_lowercase().replace([' ', '_'], "");
            if fs::read(&path)
                .ok()
                .and_then(|bytes| FontArc::try_from_vec(bytes).ok())
                .is_some()
            {
                fonts.custom.insert(name, path);
            }
        };
        for path in scheme
            .custom_fonts
            .iter()
            .filter_map(|path| files.find(path))
            .chain(files.find("resource/marlett.ttf"))
        {
            register(path);
        }
        // Steam / NextClient ship these as Tahoma/Verdana stand-ins on Linux.
        for relative in [
            "resource/linux_fonts/DejaVuSans.ttf",
            "resource/linux_fonts/DejaVuSans-Bold.ttf",
            "resource/linux_fonts/LiberationSans-Regular.ttf",
            "resource/linux_fonts/LiberationSans-Bold.ttf",
            "resource/linux_fonts/FiraSans-Regular.ttf",
            "resource/linux_fonts/FiraSans-Medium.ttf",
            "resource/fonts/DejaVuSans.ttf",
            "resource/fonts/DejaVuSans-Bold.ttf",
        ] {
            if let Some(path) = files
                .platform_resource(relative)
                .or_else(|| files.find(relative))
            {
                register(path);
            }
        }
        // Alias Microsoft faces → DejaVu so scheme Default/MenuLarge resolve crisply.
        if let Some(regular) = fonts
            .custom
            .get("dejavusans")
            .cloned()
            .or_else(|| fonts.custom.get("liberationsans-regular").cloned())
        {
            for alias in ["tahoma", "verdana", "arial", "trebuchetms"] {
                fonts.custom.entry(alias.into()).or_insert_with(|| regular.clone());
            }
            fonts
                .custom
                .entry("dejavusans-regular".into())
                .or_insert_with(|| regular.clone());
        }
        if let Some(bold) = fonts
            .custom
            .get("dejavusans-bold")
            .cloned()
            .or_else(|| fonts.custom.get("liberationsans-bold").cloned())
            .or_else(|| fonts.custom.get("firasans-medium").cloned())
        {
            for alias in ["tahoma-bold", "verdana-bold", "arial-bold", "dejavusans-bold"] {
                fonts.custom.entry(alias.into()).or_insert_with(|| bold.clone());
            }
        }
        fonts
    }

    fn system(&mut self, family: &str, weight: u16) -> Option<PathBuf> {
        let name = family.to_ascii_lowercase().replace([' ', '-'], "");
        let bold = weight >= 600;
        let styled = format!("{name}-{}", if bold { "bold" } else { "regular" });
        if let Some(path) = self
            .custom
            .get(&styled)
            .or_else(|| bold.then(|| self.custom.get(&format!("{name}-bold"))).flatten())
            .or_else(|| self.custom.get(&name))
        {
            return Some(path.clone());
        }
        // Preferred CS-like stack when the named face is missing (no Tahoma on Linux).
        let preferred = match name.as_str() {
            "tahoma" | "verdana" | "arial" | "trebuchetms" | "dejavusans" => {
                if bold {
                    &["DejaVu Sans", "Liberation Sans", "Noto Sans"][..]
                } else {
                    &["DejaVu Sans", "Liberation Sans", "Noto Sans"][..]
                }
            }
            "lucidaconsole" | "couriernew" | "consolas" => &["Liberation Mono", "DejaVu Sans Mono"][..],
            _ => &[][..],
        };
        for family in preferred {
            if let Some(path) = self.fc_match(family, weight) {
                return Some(path);
            }
        }
        self.fc_match(family, weight)
            .or_else(|| self.fc_match("DejaVu Sans", weight))
            .or_else(|| self.fc_match("sans-serif", weight))
    }

    fn fc_match(&mut self, family: &str, weight: u16) -> Option<PathBuf> {
        self.system
            .entry((family.to_owned(), weight))
            .or_insert_with(|| {
                let weight = if weight >= 600 { "bold" } else { "regular" };
                let result = Command::new("fc-match")
                    .args([
                        "-f",
                        "%{family}\n%{file}",
                        &format!("{family}:weight={weight}"),
                    ])
                    .output()
                    .ok()?;
                let text = std::str::from_utf8(&result.stdout).ok()?;
                let (matched, path) = text.split_once('\n')?;
                let ok = result.status.success()
                    && !path.is_empty()
                    && (family == "sans-serif"
                        || matched
                            .split(',')
                            .any(|m| m.eq_ignore_ascii_case(family)));
                ok.then(|| PathBuf::from(path))
            })
            .clone()
    }

    pub(crate) fn scheme(&mut self, scheme: &Scheme, name: &str, height: u32) -> Option<Face> {
        let mut candidates = scheme.font_candidates(name, height).peekable();
        let first = candidates.peek().copied();
        for candidate in candidates {
            if let Some(path) = self.system(&candidate.family, candidate.weight) {
                return Some(face(path, candidate));
            }
        }
        let candidate = first?;
        self.system("DejaVu Sans", candidate.weight)
            .or_else(|| self.system("sans-serif", candidate.weight))
            .map(|path| face(path, candidate))
    }

    pub(crate) fn interface(&mut self, pixels: u16, weight: u16) -> Option<Face> {
        self.system("DejaVu Sans", weight)
            .or_else(|| self.system("Liberation Sans", weight))
            .or_else(|| self.system("sans-serif", weight))
            .map(|path| Face {
                path,
                pixels: pixels.max(11),
                antialias: true,
            })
    }

    fn menu(&mut self, scheme: &Scheme, height: u32) -> Option<Face> {
        let face = self.scheme(scheme, "MenuLarge", height).or_else(|| {
            self.system("DejaVu Sans", 600).map(|path| Face {
                path,
                pixels: 16,
                antialias: true,
            })
        })?;
        Some(Face {
            // Slightly heavier than raw scheme tall so menu stays readable at 720p+.
            pixels: proportional_font(height, face.pixels.max(16)),
            antialias: true,
            ..face
        })
    }
}

fn proportional_font(screen_h: u32, tall: u16) -> u16 {
    ((tall as f32) * (screen_h as f32 / 480.0))
        .round()
        .clamp(13.0, 34.0) as u16
}

fn face(path: PathBuf, font: &SchemeFont) -> Face {
    Face {
        path,
        pixels: font.height.clamp(11, 128),
        // ClassicPlus Default/Tahoma is aliased; keep scheme antialias as-is for
        // the crisp retail Options look (AA only where the .res opts in).
        antialias: font.antialias,
    }
}

pub struct Menu {
    files: GameFiles,
    entries: Vec<Entry>,
    utility: utility::Utility,
    game_ui: Option<game_ui::GameUi>,
    team: game_ui::Team,
    fonts: Fonts,
    scheme: Scheme,
    artwork: Artwork,
    input: Input,
    targets: Vec<Target>,
    shift: bool,
    modified: bool,
    synthetic_hover: Option<usize>,
    status: Option<String>,
}

impl Menu {
    pub fn load(files: GameFiles, hover: Option<usize>, settings: crate::settings::Client) -> Self {
        let files = files.installed();
        let scheme = gameui_scheme(&files);
        Self {
            entries: load_entries(&files),
            utility: utility::Utility::new(&files, settings),
            game_ui: None,
            team: game_ui::Team::Terrorist,
            fonts: Fonts::custom(&files, &scheme),
            scheme,
            artwork: Artwork::load(&files),
            files,
            input: Input::default(),
            targets: Vec::new(),
            shift: false,
            modified: false,
            synthetic_hover: hover,
            status: None,
        }
    }

    pub fn status(&mut self, message: Option<String>) {
        self.status = message;
    }

    pub fn utility_open(&self) -> bool {
        self.utility.kind.is_some()
    }

    pub fn showing_players(&self) -> bool {
        matches!(self.utility.kind, Some(UtilityKind::Players))
    }

    pub fn game_ui_open(&self) -> bool {
        self.game_ui.is_some()
    }

    pub fn set_team(&mut self, team: GameTeam) {
        self.team = team;
        if let Some(ui) = &mut self.game_ui {
            ui.set_team(team);
        }
    }

    pub fn open_buy_menu(&mut self) {
        self.utility.close();
        self.game_ui = Some(game_ui::GameUi::open_buy(
            &self.files,
            self.team,
            &mut self.fonts,
        ));
    }

    pub fn open_team_menu(&mut self) {
        self.utility.close();
        self.game_ui = Some(game_ui::GameUi::open_team(&self.files, &mut self.fonts));
    }

    pub fn open_motd(&mut self, title: &str, body: &str) {
        self.utility.close();
        self.game_ui = Some(game_ui::GameUi::open_motd(
            &self.files,
            title,
            body,
            &mut self.fonts,
        ));
    }

    pub fn open_spectator(&mut self) {
        self.utility.close();
        self.game_ui = Some(game_ui::GameUi::open_spectator(
            &self.files,
            &mut self.fonts,
        ));
    }

    pub fn binding_key(&self) -> bool {
        self.utility.binding_key()
    }

    pub fn toggle_console(&mut self) {
        if matches!(self.utility.kind, Some(UtilityKind::Console)) {
            self.utility.close();
        } else {
            self.open_utility(UtilityKind::Console);
        }
    }

    pub fn show_options_tab(&mut self, page: usize) {
        self.open_utility(UtilityKind::Options);
        self.utility.options_page(page);
    }

    pub fn open_utility(&mut self, kind: UtilityKind) {
        self.reset();
        self.utility.open(kind);
    }

    pub fn set_players(&mut self, players: Vec<(String, String, i16, i16)>) {
        self.utility.set_players(players);
    }

    pub fn loading(&mut self, progress: crate::live::Loading) {
        if !matches!(self.utility.kind, Some(UtilityKind::Loading)) {
            self.open_utility(UtilityKind::Loading);
        }
        self.utility.loading = progress;
    }

    pub fn notice(&mut self, message: String) {
        self.utility.notice(message);
    }

    pub fn reset(&mut self) {
        self.utility.close();
        self.game_ui = None;
        self.input = Input::default();
        self.status = None;
    }

    fn activate(&mut self, id: usize) -> Option<Action> {
        match self.entries.get(id)?.route? {
            Route::Resume => return Some(Action::Resume),
            Route::Disconnect => return Some(Action::Disconnect),
            Route::Utility(kind) => {
                self.open_utility(kind);
                if matches!(kind, Servers) {
                    self.utility.refresh();
                }
            }
        }
        None
    }

    fn visible(&self, session: Session) -> Vec<(usize, &Entry)> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| session.active || !entry.only_in_game)
            .collect()
    }

    pub fn event(&mut self, event: &WindowEvent, session: Session) -> Option<Action> {
        self.utility.track(event);
        if let Some(ui) = &mut self.game_ui {
            return match ui.event(event) {
                Some(Action::CloseGameUi) => {
                    self.game_ui = None;
                    None
                }
                action => action,
            };
        }
        if self.utility_open() {
            return self.utility.event(event);
        }
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.synthetic_hover = None;
                self.input
                    .motion([position.x as f32, position.y as f32], &self.targets);
            }
            WindowEvent::CursorLeft { .. } | WindowEvent::Focused(false) => {
                self.input.leave();
            }
            WindowEvent::ModifiersChanged(state) => {
                let state = state.state();
                self.shift = state.shift_key();
                self.modified = state.control_key() || state.alt_key() || state.super_key();
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(id) = self.input.button(*state == ElementState::Pressed) {
                    return self.activate(id);
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                match event.physical_key {
                    PhysicalKey::Code(KeyCode::Escape) if !event.repeat => {
                        if session.active {
                            return Some(Action::Resume);
                        }
                    }
                    PhysicalKey::Code(KeyCode::Tab | KeyCode::ArrowDown | KeyCode::ArrowUp) => {
                        self.input.cycle(
                            &self.targets,
                            self.shift || event.physical_key == PhysicalKey::Code(KeyCode::ArrowUp),
                        );
                    }
                    PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter) if !event.repeat => {
                        return self.input.focus.and_then(|id| self.activate(id));
                    }
                    _ if !event.repeat && !self.modified => {
                        if let Key::Character(key) = &event.logical_key
                            && let Some(id) = self.hotkey(key, session)
                        {
                            return self.activate(id);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        None
    }

    fn hotkey(&self, key: &str, session: Session) -> Option<usize> {
        let ch = key.chars().next()?.to_ascii_lowercase();
        self.visible(session)
            .into_iter()
            .find(|(_, entry)| entry.hotkey == Some(ch))
            .map(|(id, _)| id)
    }

    pub fn paint_overlay(
        &mut self,
        size: [f32; 2],
        dpi: f32,
        session: Session,
        show_menu: bool,
    ) -> Vec<Draw> {
        let mut out = if show_menu {
            self.paint(size, dpi, session)
        } else {
            Vec::new()
        };
        if let Some(ui) = &mut self.game_ui {
            ui.paint(size, &mut out);
        } else {
            self.utility.paint(size, dpi, &mut out);
        }
        out
    }

    fn paint(&mut self, size: [f32; 2], _dpi: f32, session: Session) -> Vec<Draw> {
        let screen = rect(0.0, 0.0, size[0], size[1]);
        let mut out = Vec::new();
        let backdrop = self
            .scheme
            .resolve_color("MainMenu.Backdrop")
            .unwrap_or([0, 0, 0, 156]);
        if session.active {
            solid(&mut out, screen, screen, backdrop);
        } else {
            solid(&mut out, screen, screen, [0, 0, 0, 255]);
            self.artwork.paint(screen, &mut out);
        }
        let menu_enabled = !self.utility_open();
        let visible = self.visible(session);
        let count = visible.len().max(1);
        let (x, y, item_h, _inset) = menu_metrics(size, &self.scheme, count);
        if !session.active {
            if let Some(logo) = &self.artwork.logo {
                let logo_h = proportional(size, logo.height as f32);
                let logo_w = logo_h * (logo.width as f32 / logo.height as f32);
                // BasePanel: logo sits just above the menu column.
                self.artwork.paint_logo(
                    rect(x, (y - logo_h).max(0.0), logo_w, logo_h),
                    &mut out,
                );
            }
        }
        let rows: Vec<(usize, String, bool, Rect)> = visible
            .into_iter()
            .enumerate()
            .map(|(index, (id, entry))| {
                (
                    id,
                    entry.label.clone(),
                    entry.route.is_some(),
                    row_bounds(size, x, y, item_h, index),
                )
            })
            .collect();
        self.targets.clear();
        if menu_enabled {
            self.targets.extend(rows.iter().filter_map(|(id, _, active, bounds)| {
                active.then_some(Target {
                    id: *id,
                    clip: screen.intersect(*bounds),
                    tab: (*id + 1) as i32,
                    enabled: true,
                })
            }));
        }
        self.input.sync(&self.targets);
        let highlighted = self.input.hover.or(self.input.focus).or(self
            .synthetic_hover
            .and_then(|index| self.targets.get(index).map(|target| target.id)));
        let idle = self
            .scheme
            .resolve_color("MainMenu.TextColor")
            .or_else(|| self.scheme.resolve_color("InGameDesktop.MenuColor"))
            .unwrap_or([182, 182, 182, 255]);
        let armed = self
            .scheme
            .resolve_color("MainMenu.ArmedTextColor")
            .or_else(|| self.scheme.resolve_color("InGameDesktop.ArmedMenuColor"))
            .unwrap_or([255, 255, 255, 255]);
        let depressed = self
            .scheme
            .resolve_color("MainMenu.DepressedTextColor")
            .or_else(|| self.scheme.resolve_color("InGameDesktop.DepressedMenuColor"))
            .unwrap_or([192, 186, 80, 255]);
        let face = self.fonts.menu(&self.scheme, size[1] as u32);
        let face_hot = self
            .fonts
            .system("DejaVu Sans", 700)
            .map(|path| Face {
                path,
                pixels: face.as_ref().map_or(24, |f| f.pixels),
                antialias: true,
            })
            .or_else(|| face.clone());
        for (id, label, _, bounds) in &rows {
            if label.is_empty() {
                continue;
            }
            let hot = menu_enabled && highlighted == Some(*id);
            let color = if menu_enabled && self.input.pressed == Some(*id) {
                depressed
            } else if hot {
                armed
            } else {
                idle
            };
            let row_face = if hot {
                face_hot.clone()
            } else {
                face.clone()
            };
            let underline = self
                .entries
                .get(*id)
                .and_then(|entry| entry.hotkey)
                .and_then(|hotkey| {
                    label
                        .char_indices()
                        .find(|(_, ch)| ch.eq_ignore_ascii_case(&hotkey))
                        .map(|(index, _)| label[..index].chars().count())
                });
            text_underlined(
                &mut out,
                screen,
                *bounds,
                label,
                row_face,
                color,
                Align::Left,
                underline,
            );
        }
        let footer = self.fonts.interface(proportional_font(size[1] as u32, 12), 400);
        let footer_bounds = rect(x, size[1] - proportional(size, 24.0), size[0] - 2.0 * x, proportional(size, 16.0));
        if let Some(status) = &self.status {
            text(
                &mut out,
                screen,
                footer_bounds,
                status,
                footer,
                MUTED,
                Align::Left,
            );
        }
        out
    }
}

fn solid(out: &mut Vec<Draw>, clip: Rect, bounds: Rect, color: Color) {
    if color[3] != 0 {
        out.push(Draw {
            clip,
            paint: Paint::Rect(bounds, color),
        });
    }
}

fn text(
    out: &mut Vec<Draw>,
    clip: Rect,
    bounds: Rect,
    value: &str,
    face: Option<Face>,
    color: Color,
    align: Align,
) {
    text_underlined(out, clip, bounds, value, face, color, align, None);
}

fn text_underlined(
    out: &mut Vec<Draw>,
    clip: Rect,
    bounds: Rect,
    value: &str,
    face: Option<Face>,
    color: Color,
    align: Align,
    underline: Option<usize>,
) {
    if let Some(face) = face
        && !value.is_empty()
    {
        out.push(Draw {
            clip,
            paint: Paint::Text(bounds, value.to_owned(), face, color, align, None, underline),
        });
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn background_cover_is_uniform_centered_and_fills_viewport() {
        for [width, height] in [
            [640.0, 480.0],
            [1280.0, 720.0],
            [1920.0, 1080.0],
            [2560.0, 1080.0],
            [1024.0, 1280.0],
        ] {
            let area = rect(13.0, 17.0, width, height);
            let image = cover(area, [800.0, 600.0]);
            assert!((image.w / 800.0 - image.h / 600.0).abs() < 0.001);
            assert!((image.x + image.w * 0.5 - (area.x + width * 0.5)).abs() < 0.001);
            assert!((image.y + image.h * 0.5 - (area.y + height * 0.5)).abs() < 0.001);
            assert!(image.w >= width - 0.001 && image.h >= height - 0.001);
            assert!((image.w - width).abs() < 0.001 || (image.h - height).abs() < 0.001);
        }
    }

    #[test]
    fn menu_hit_testing_tracks_proportional_resize() {
        let files = GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-gui-tests/cstrike"));
        let mut menu = Menu::load(files, None, Default::default());
        let session = Session::default();
        let find = menu.hotkey("f", session).unwrap();
        menu.paint_overlay([1280.0, 720.0], 1.0, session, true);
        let bounds = menu.targets[1].clip;
        // 720/480 * 30 = 45 item height from TrackerScheme defaults.
        assert!((bounds.h - 45.0).abs() < 0.01);
        let point = [bounds.x + 20.0, bounds.y + bounds.h * 0.4];
        menu.input.motion(point, &menu.targets);
        assert_eq!(menu.input.hover, Some(find));

        // DPI alone must not change Valve proportional layout.
        menu.paint_overlay([1280.0, 720.0], 2.0, session, true);
        assert_eq!(menu.targets[1].clip.h, bounds.h);
        menu.input.motion(point, &menu.targets);
        menu.input.button(true);
        assert_eq!(menu.input.button(false), Some(find));

        menu.paint_overlay([2560.0, 1440.0], 1.0, session, true);
        assert!((menu.targets[1].clip.h - bounds.h * 2.0).abs() < 0.01);
        assert_eq!(menu.input.hover, None);

        menu.paint_overlay([640.0, 480.0], 1.0, session, true);
        assert!((menu.targets[1].clip.h - 30.0).abs() < 0.01);
    }

    #[test]
    fn menu_routes_create_resume_player_list_and_disconnect() {
        let files = GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-gui-tests/cstrike"));
        let mut menu = Menu::load(files, None, Default::default());
        menu.paint([1280.0, 720.0], 1.0, Session::default());
        assert_eq!(menu.targets.len(), 4);
        assert_eq!(menu.hotkey("r", Session::default()), None);
        let new_game = menu.hotkey("N", Session::default()).unwrap();
        menu.activate(new_game);
        assert!(matches!(menu.utility.kind, Some(UtilityKind::Create)));
        menu.reset();
        menu.activate(menu.hotkey("f", Session::default()).unwrap());
        assert!(matches!(menu.utility.kind, Some(UtilityKind::Servers)));
        menu.reset();
        let active = Session { active: true };
        menu.paint([1280.0, 720.0], 1.0, active);
        assert_eq!(menu.targets.len(), 7);
        assert_eq!(menu.hotkey("r", active), Some(menu.targets[0].id));
        assert_eq!(menu.hotkey("d", active), Some(menu.targets[1].id));
        assert_eq!(menu.hotkey("p", active), Some(menu.targets[2].id));
        assert!(matches!(
            menu.activate(menu.targets[0].id),
            Some(Action::Resume)
        ));
        assert!(matches!(
            menu.activate(menu.targets[1].id),
            Some(Action::Disconnect)
        ));
        menu.activate(menu.hotkey("p", active).unwrap());
        assert!(matches!(menu.utility.kind, Some(UtilityKind::Players)));
        menu.reset();
        menu.activate(menu.hotkey("q", active).unwrap());
        assert!(matches!(menu.utility.kind, Some(UtilityKind::Quit)));
    }

    #[test]
    fn game_menu_resource_drives_labels_and_player_list() {
        let files = GameFiles::for_game_dir(Path::new(
            "/home/kotyarakryt/.steam/debian-installation/steamapps/common/Half-Life/cstrike",
        ));
        if files.find("resource/GameMenu.res").is_none() {
            return;
        }
        let menu = Menu::load(files, None, Default::default());
        assert!(
            menu.entries
                .iter()
                .any(|entry| matches!(entry.route, Some(Route::Utility(UtilityKind::Players))))
        );
        assert!(
            menu.entries
                .iter()
                .any(|entry| entry.label.eq_ignore_ascii_case("New game"))
        );
    }
}
