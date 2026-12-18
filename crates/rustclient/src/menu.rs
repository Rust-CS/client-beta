mod chooser;
mod game_ui;
mod motd;
mod utility;
pub use game_ui::Team as GameTeam;
pub use utility::{DisplayInfo, Kind as UtilityKind};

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
    /// A line a web page asked to send to the server.
    PageCommand(String),
    TestPlayback {
        device: String,
        volume: f32,
    },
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
    /// Underline only when the localization string used `&` (NextClient/Steam VGUI).
    underline_hotkey: bool,
    route: Option<Route>,
    only_in_game: bool,
}

use UtilityKind::{Create, Options, Players, Quit, Servers};

impl Entry {
    fn new(label: &str, hotkey: char, route: Route, only_in_game: bool) -> Self {
        Self {
            label: label.into(),
            hotkey: Some(hotkey),
            underline_hotkey: false,
            route: Some(route),
            only_in_game,
        }
    }

    fn blank(only_in_game: bool) -> Self {
        Self {
            label: String::new(),
            hotkey: None,
            underline_hotkey: false,
            route: None,
            only_in_game,
        }
    }
}

fn default_entries(catalog: &i18n::Catalog) -> Vec<Entry> {
    // NextClient gameui_english Title Case for the always-visible column.
    vec![
        Entry::new(
            catalog.t(i18n::Key::MenuResumeGame),
            'r',
            Route::Resume,
            true,
        ),
        Entry::new(
            catalog.t(i18n::Key::MenuDisconnect),
            'd',
            Route::Disconnect,
            true,
        ),
        Entry::new(
            catalog.t(i18n::Key::MenuPlayerList),
            'p',
            Route::Utility(Players),
            true,
        ),
        Entry::blank(true),
        Entry::new(
            catalog.t(i18n::Key::MenuNewGame),
            'n',
            Route::Utility(Create),
            false,
        ),
        Entry::new(
            catalog.t(i18n::Key::MenuFindServers),
            'f',
            Route::Utility(Servers),
            false,
        ),
        Entry::new(
            catalog.t(i18n::Key::MenuOptions),
            'o',
            Route::Utility(Options),
            false,
        ),
        Entry::new(
            catalog.t(i18n::Key::MenuQuit),
            'q',
            Route::Utility(Quit),
            false,
        ),
    ]
}

fn parse_label(text: &str) -> (String, Option<char>, bool) {
    let mut label = String::new();
    let mut marked = None;
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch == '&' {
            if let Some(next) = chars.next() {
                if next != '&' {
                    marked.get_or_insert(next);
                }
                label.push(next);
            }
        } else {
            label.push(ch);
        }
    }
    let underline = marked.is_some();
    let hotkey = marked
        .or_else(|| label.chars().find(char::is_ascii_alphabetic))
        .map(|ch| ch.to_ascii_lowercase());
    (label, hotkey, underline)
}

/// Steam ships sentence case; NextClient gameui_english uses Title Case for these.
fn nextclient_menu_label(label: String) -> String {
    match label.as_str() {
        "New game" => "New Game".into(),
        "Find servers" => "Find Servers".into(),
        _ => label,
    }
}

fn load_entries(files: &GameFiles, catalog: &i18n::Catalog) -> Vec<Entry> {
    let language = crate::localization::load_menu_tokens(files, catalog);
    let Some(menu) = resource(files, "GameMenu.res") else {
        return default_entries(catalog);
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
            let (label, hotkey, underline_hotkey) =
                parse_label(language.resolve(value.text("label").unwrap_or("")));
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
                label: nextclient_menu_label(label),
                hotkey: route.and_then(|route| {
                    hotkey.or(match route {
                        Route::Resume => Some('r'),
                        Route::Disconnect => Some('d'),
                        Route::Utility(Players) => Some('p'),
                        Route::Utility(Create) => Some('n'),
                        Route::Utility(Servers) => Some('f'),
                        Route::Utility(Options) => Some('o'),
                        Route::Utility(Quit) => Some('q'),
                        _ => None,
                    })
                }),
                underline_hotkey: route.is_some() && underline_hotkey,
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
        default_entries(catalog)
    }
}

pub fn options_tab(value: &str) -> Option<usize> {
    utility::options_tab(value)
}

struct Artwork {
    /// Native layout image (800×600 tiles or fallback TGA).
    source: Option<Arc<Tga>>,
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

fn image(files: &GameFiles, path: &str) -> Option<Tga> {
    Tga::parse(&fs::read(files.find(path)?).ok()?).ok()
}

#[cfg_attr(not(test), allow(dead_code))]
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
            source: files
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
            let (Some(path), Some(mode), Some(x), Some(y)) =
                (words.next(), words.next(), words.next(), words.next())
            else {
                continue;
            };
            if mode != "fit" && mode != "scaled" {
                continue;
            }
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

    fn paint(&mut self, area: Rect, out: &mut Vec<Draw>) {
        let Some(source) = &self.source else {
            return;
        };
        // Upload the native background once; GuiRenderer samples Paint::Image with linear filtering.
        out.push(Draw {
            clip: area,
            paint: Paint::Image(area, "menu background".into(), source.clone()),
        });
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
    // NextClient CGameMenu::SetMenuItemHeight(atoi("30")) and never calls Menu::SetFont,
    // so the row height stays 30px even at 1080p (FHD windowed). Inset/X stay proportional.
    let item_h: f32 = scheme
        .base_settings
        .get("mainmenu.menuitemheight")
        .or_else(|| scheme.base_settings.get("ingamedesktop.menuitemheight"))
        .and_then(|v| v.parse().ok())
        .unwrap_or(30.0);
    let inset = proportional(
        size,
        scheme
            .base_settings
            .get("mainmenu.inset")
            .or_else(|| scheme.base_settings.get("ingamedesktop.gamemenuinset"))
            .and_then(|v| v.parse().ok())
            .unwrap_or(32.0),
    );
    let x = proportional(size, 15.0);
    let menu_h = count as f32 * item_h;
    // BasePanel::PerformLayout: idealMenuY = tall - menuTall - inset.
    let y = (size[1] - menu_h - inset).max(0.0);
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
        "OptionsSubKeyboard.res" => Some(include_str!("../assets/schemes/OptionsSubKeyboard.res")),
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
    if let Some(value) = load_scheme_text(include_str!(
        "../assets/schemes/TrackerScheme_ClassicPlus.res"
    )) {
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
            let name = stem
                .to_string_lossy()
                .to_ascii_lowercase()
                .replace([' ', '_'], "");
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
            .chain(
                [
                    files.platform_resource("resource/marlett.ttf"),
                    files.valve_fallback().find("resource/marlett.ttf"),
                    files.find("resource/marlett.ttf"),
                ]
                .into_iter()
                .flatten(),
            )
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
                fonts
                    .custom
                    .entry(alias.into())
                    .or_insert_with(|| regular.clone());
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
            for alias in [
                "tahoma-bold",
                "verdana-bold",
                "arial-bold",
                "dejavusans-bold",
            ] {
                fonts
                    .custom
                    .entry(alias.into())
                    .or_insert_with(|| bold.clone());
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
            .or_else(|| {
                bold.then(|| self.custom.get(&format!("{name}-bold")))
                    .flatten()
            })
            .or_else(|| self.custom.get(&name))
        {
            return Some(path.clone());
        }
        // On Windows, resolve standard system fonts directly from %WINDIR%\Fonts.
        #[cfg(windows)]
        if let Some(path) = windows_font(&name, bold) {
            return Some(path);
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
            "lucidaconsole" | "couriernew" | "consolas" => {
                &["Liberation Mono", "DejaVu Sans Mono"][..]
            }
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
        #[cfg(windows)]
        {
            let _ = (family, weight);
            None
        }
        #[cfg(not(windows))]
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
                        || matched.split(',').any(|m| m.eq_ignore_ascii_case(family)));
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
                em: false,
            })
    }

    fn menu(&mut self, scheme: &Scheme, height: u32) -> Option<Face> {
        // ClassicPlus MenuLarge: DejaVu Sans tall 16 weight 600 AA.
        // Prefer the bolder FHD look (scheme weight → DejaVu Bold) over exact NC thinness.
        let candidate = scheme.font_candidates("MenuLarge", height).next();
        let tall = candidate.map(|font| font.height).unwrap_or(16);
        let weight = candidate.map(|font| font.weight).unwrap_or(600);
        let path = self
            .system("DejaVu Sans", weight)
            .or_else(|| self.system("Liberation Sans", weight))
            .or_else(|| self.system("sans-serif", weight))?;
        Some(Face {
            path,
            pixels: menu_font_pixels(height, tall.max(16)),
            antialias: true,
            em: false,
        })
    }
}

fn menu_font_pixels(screen_h: u32, tall: u16) -> u16 {
    // Same sizing as the preferred w600 compare shot (~17px Bold at FHD).
    let cell = f32::from(tall) * (screen_h as f32 / 480.0).min(1.15);
    (cell * 0.95).round().clamp(11.0, 22.0) as u16
}

fn proportional_font(screen_h: u32, tall: u16) -> u16 {
    let cell = f32::from(tall) * (screen_h as f32 / 480.0);
    (cell * 0.88).round().clamp(11.0, 40.0) as u16
}

#[cfg(windows)]
fn windows_font(name: &str, bold: bool) -> Option<PathBuf> {
    let windir = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let fonts = windir.join("Fonts");
    let candidates: &[&str] = match (name, bold) {
        ("tahoma", true) => &["tahomabd.ttf", "tahoma.ttf"],
        ("tahoma", false) => &["tahoma.ttf"],
        ("verdana", true) => &["verdanab.ttf", "verdana.ttf"],
        ("verdana", false) => &["verdana.ttf"],
        ("arial", true) => &["arialbd.ttf", "arial.ttf"],
        ("arial", false) => &["arial.ttf"],
        ("trebuchetms", true) => &["trebucbd.ttf", "trebuc.ttf"],
        ("trebuchetms", false) => &["trebuc.ttf"],
        ("segoeui", true) => &["segoeuib.ttf", "segoeui.ttf"],
        ("segoeui", false) => &["segoeui.ttf"],
        ("marlett", _) => &["marlett.ttf"],
        ("lucidaconsole", _) => &["lucon.ttf", "consola.ttf", "cour.ttf"],
        ("couriernew", true) => &["courbd.ttf", "cour.ttf", "consolab.ttf"],
        ("couriernew", false) => &["cour.ttf", "consola.ttf", "lucon.ttf"],
        ("consolas", true) => &["consolab.ttf", "consola.ttf", "courbd.ttf"],
        ("consolas", false) => &["consola.ttf", "lucon.ttf", "cour.ttf"],
        (_, true) => &[
            "tahomabd.ttf",
            "verdanab.ttf",
            "segoeuib.ttf",
            "arialbd.ttf",
        ],
        (_, false) => &["tahoma.ttf", "verdana.ttf", "segoeui.ttf", "arial.ttf"],
    };
    for file in candidates {
        let path = fonts.join(file);
        if path.is_file() {
            return Some(path);
        }
    }
    let fallback: &[&str] = if bold {
        &[
            "tahomabd.ttf",
            "verdanab.ttf",
            "segoeuib.ttf",
            "arialbd.ttf",
            "tahoma.ttf",
            "arial.ttf",
        ]
    } else {
        &["tahoma.ttf", "verdana.ttf", "segoeui.ttf", "arial.ttf"]
    };
    for file in fallback {
        let path = fonts.join(file);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

fn face(path: PathBuf, font: &SchemeFont) -> Face {
    Face {
        path,
        pixels: font.height.clamp(11, 128),
        // Honor ClientScheme / TrackerScheme `"antialias" "0|1"` (NextClient retail).
        antialias: font.antialias,
        em: false,
    }
}

/// Where downloaded page files stay between runs.
fn web_cache() -> Option<std::path::PathBuf> {
    // Tests leave nothing behind.
    if cfg!(test) {
        return None;
    }
    let directory = |name| std::env::var_os(name).map(std::path::PathBuf::from);
    let base = if cfg!(windows) {
        directory("LOCALAPPDATA")?
    } else {
        directory("XDG_CACHE_HOME").or_else(|| Some(directory("HOME")?.join(".cache")))?
    };
    Some(base.join("rustclient").join("web-cache"))
}

pub struct Menu {
    settings: crate::settings::Client,
    language: Localization,
    language_revision: u64,
    files: GameFiles,
    entries: Vec<Entry>,
    utility: utility::Utility,
    game_ui: Option<game_ui::GameUi>,
    /// The browser behind web pages; it runs only around the times it is used.
    web: webview::Engine,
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
        let (entries, language, language_revision) = {
            let state = settings.borrow();
            (
                load_entries(&files, state.i18n.active()),
                crate::localization::load_game_tokens(&files, state.i18n.active()),
                state.i18n.revision(),
            )
        };
        let menu = Self {
            entries,
            utility: utility::Utility::new(&files, settings.clone()),
            settings,
            language,
            language_revision,
            game_ui: None,
            web: webview::Engine::new(web_cache()),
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
        };
        menu.sync_web();
        menu
    }

    /// Applies `cl_html_browser` to the browser behind web pages.
    fn sync_web(&self) {
        let mode = match self.settings.borrow().get("cl_html_browser") {
            "always" => webview::Mode::Always,
            "off" => webview::Mode::Off,
            _ => webview::Mode::OnDemand,
        };
        self.web.set_mode(mode);
    }

    fn sync_language(&mut self) {
        let settings = self.settings.borrow();
        let i18n = &settings.i18n;
        if self.language_revision == i18n.revision() {
            return;
        }
        self.language_revision = i18n.revision();
        self.language = crate::localization::load_game_tokens(&self.files, i18n.active());
        self.entries = load_entries(&self.files, i18n.active());
        self.utility
            .reload_key_actions(&self.files, &self.language, i18n.active());
        if let Some(ui) = &mut self.game_ui {
            ui.set_language(&self.language);
        }
    }

    pub fn status(&mut self, message: Option<String>) {
        self.status = message;
    }

    pub fn utility_open(&self) -> bool {
        self.utility.any_visible()
    }

    /// Whether the message of the day still waits for its first frame.
    pub fn motd_loading(&self) -> bool {
        self.game_ui
            .as_ref()
            .is_some_and(game_ui::GameUi::motd_loading)
    }

    /// Drops the in-game page (MOTD, team or buy menu) with its session.
    pub fn close_game_ui(&mut self) {
        if self.game_ui.take().is_some() {
            self.input = Input::default();
        }
    }

    pub fn hide_windows(&mut self) {
        self.game_ui = None;
        self.input = Input::default();
        self.utility.set_hidden(true);
    }

    pub fn show_windows(&mut self) {
        self.utility.set_hidden(false);
    }

    pub fn options_open(&self) -> bool {
        self.utility.is_open(UtilityKind::Options)
    }

    pub fn showing_players(&self) -> bool {
        self.utility.is_open(UtilityKind::Players)
    }

    pub fn game_ui_open(&self) -> bool {
        self.game_ui.is_some()
    }

    pub fn has_modal_utility(&self) -> bool {
        self.utility.has_modal()
    }

    pub fn set_team(&mut self, team: GameTeam) {
        self.team = team;
        if let Some(ui) = &mut self.game_ui {
            ui.set_team(team);
        }
    }

    pub fn open_buy_menu(&mut self) {
        self.utility.close_all();
        self.game_ui = Some(game_ui::GameUi::open_buy(
            &self.files,
            self.team,
            &mut self.fonts,
            &self.language,
        ));
    }

    /// Opens the game menu the server asked for; 0 closes a buy menu.
    pub fn server_menu(&mut self, menu: u8, keys: u16, map: &str) {
        if menu == 0 {
            if self.game_ui.as_ref().is_some_and(game_ui::GameUi::is_buy) {
                self.close_game_ui();
            }
            return;
        }
        // Class pictures come with the models in use; maps bring their text.
        let hd = self.settings.borrow().get("cl_hdmodels") == "1";
        let art = self.files.with_content_flags(hd, false);
        if let Some(ui) = game_ui::GameUi::open_server(
            menu,
            keys,
            map,
            &self.files,
            &art,
            self.team,
            &mut self.fonts,
            &self.language,
        ) {
            self.utility.close_all();
            self.input = Input::default();
            self.game_ui = Some(ui);
        }
    }

    /// Starts the browser ahead of a message of the day that is about to come.
    pub fn warm_web(&self) {
        self.sync_web();
        self.web.warm();
    }

    /// Whether the in-game page is the message of the day.
    pub fn motd_open(&self) -> bool {
        self.game_ui.as_ref().is_some_and(game_ui::GameUi::is_motd)
    }

    pub fn set_page_game(&mut self, game: String) {
        if let Some(ui) = &mut self.game_ui {
            ui.set_game(game);
        }
    }

    pub fn open_motd(&mut self, title: &str, body: &str, map: &str) {
        self.utility.close_all();
        self.sync_web();
        let info = vec![
            ("server", title.to_owned()),
            ("map", map.to_owned()),
            (
                "language",
                self.utility.client.borrow().i18n.active().code().to_owned(),
            ),
        ];
        self.game_ui = Some(game_ui::GameUi::open_motd(
            &self.files,
            title,
            body,
            info,
            self.web.handle(),
            &mut self.fonts,
            &self.language,
        ));
    }

    pub fn open_spectator(&mut self) {
        self.utility.close_all();
        self.game_ui = Some(game_ui::GameUi::open_spectator(
            &self.files,
            &mut self.fonts,
            &self.language,
        ));
    }

    pub fn binding_key(&self) -> bool {
        self.utility.binding_key()
    }

    pub fn toggle_console(&mut self) {
        if self.utility.has_modal() {
            return;
        }
        if self.utility.active() == Some(UtilityKind::Console) {
            self.utility.close_kind(UtilityKind::Console);
        } else if self.utility.is_open(UtilityKind::Console) {
            self.utility.bring_to_front(UtilityKind::Console);
        } else {
            self.open_utility(UtilityKind::Console);
        }
    }

    pub fn show_options_tab(&mut self, page: usize) {
        self.open_utility(UtilityKind::Options);
        self.utility
            .with_window(UtilityKind::Options, |u| u.preview_options_page(page));
    }

    pub(crate) fn hud_preview_loading(&self) -> bool {
        self.utility.hud_preview_loading()
    }

    pub fn open_utility(&mut self, kind: UtilityKind) {
        self.game_ui = None;
        self.input = Input::default();
        self.status = None;
        self.utility.open(kind);
    }

    pub fn close_utility(&mut self, kind: UtilityKind) {
        self.utility.close_kind(kind);
    }

    pub fn set_players(&mut self, players: Vec<(u8, String, String, i16, i16, bool)>) {
        self.utility.set_players(players);
    }

    pub fn set_displays(&mut self, displays: Vec<DisplayInfo>) {
        self.utility.set_displays(displays);
    }

    /// A server turned the connection down for its password: asks for it over
    /// the server's Game Info.
    pub fn ask_password(&mut self, address: std::net::SocketAddr, wrong: bool) {
        self.close_utility(UtilityKind::Loading);
        self.open_utility(UtilityKind::Servers);
        self.utility
            .with_window(UtilityKind::Servers, |u| u.ask_password(address, wrong));
    }

    pub fn loading(&mut self, progress: crate::live::Loading) {
        if !self.utility.is_open(UtilityKind::Loading) {
            self.open_utility(UtilityKind::Loading);
        } else {
            self.utility.bring_to_front(UtilityKind::Loading);
        }
        self.utility.loading = progress;
    }

    pub fn poll(&mut self) -> Option<Action> {
        if let Some(action) = self.game_ui.as_mut().and_then(game_ui::GameUi::poll) {
            return Some(action);
        }
        self.utility.poll()
    }

    pub fn notice(&mut self, message: String) {
        self.utility.notice(message);
    }

    pub fn reset(&mut self) {
        self.utility.close_all();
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

    pub fn cursor(&self) -> winit::window::CursorIcon {
        if let Some(ui) = &self.game_ui {
            ui.cursor()
        } else if self.utility_open() {
            self.utility.cursor()
        } else {
            winit::window::CursorIcon::Default
        }
    }

    pub fn event(&mut self, event: &WindowEvent, session: Session) -> Option<Action> {
        // Mouse click investigation: enable with RUSTCLIENT_DEBUG_MOUSE=1.
        if crate::menu_shell::debug_mouse()
            && matches!(
                event,
                WindowEvent::MouseInput { .. }
                    | WindowEvent::Focused(_)
                    | WindowEvent::CursorLeft { .. }
                    | WindowEvent::CursorEntered { .. }
            )
        {
            eprintln!(
                "[debug-mouse] menu.event {event:?} hover={:?} pressed={:?} focus={:?} targets={} utility_open={} game_ui={}",
                self.input.hover,
                self.input.pressed,
                self.input.focus,
                self.targets.len(),
                self.utility_open(),
                self.game_ui.is_some(),
            );
        }
        self.utility.track(event);
        if let Some(ui) = &mut self.game_ui {
            return match ui.event(event) {
                Some(Action::CloseGameUi) => {
                    self.game_ui = None;
                    None
                }
                action @ Some(Action::Command(crate::settings::Effect::Forward(_)))
                    if ui.closes_on_command() =>
                {
                    self.game_ui = None;
                    action
                }
                action => action,
            };
        }
        if self.utility_open() {
            let menu_interactive = !self.utility.has_modal() && !self.utility.binding_key();
            match event {
                WindowEvent::CursorMoved { position, .. } if menu_interactive => {
                    if self.utility.point_hits_any_window() {
                        self.input.leave();
                        return self.utility.event(event);
                    }
                    self.utility.leave();
                    self.synthetic_hover = None;
                    self.input
                        .motion([position.x as f32, position.y as f32], &self.targets);
                    return None;
                }
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } if menu_interactive && !self.utility.point_hits_any_window() => {
                    if let Some(id) = self.input.button(true) {
                        return self.activate(id);
                    }
                    return None;
                }
                WindowEvent::MouseInput {
                    state: ElementState::Released,
                    button: MouseButton::Left,
                    ..
                } if menu_interactive && self.input.pressed.is_some() => {
                    if let Some(id) = self.input.button(false) {
                        return self.activate(id);
                    }
                    return None;
                }
                _ => return self.utility.event(event),
            }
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
        self.sync_language();
        self.sync_web();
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
        match self
            .utility
            .client
            .borrow()
            .get("ui_color_scheme")
            .to_ascii_lowercase()
            .as_str()
        {
            "dark" => solid(&mut out, screen, screen, [0, 0, 0, 90]),
            "light" => solid(&mut out, screen, screen, [220, 220, 210, 50]),
            _ => {}
        }
        if self.utility.is_open(UtilityKind::Loading) {
            self.targets.clear();
            self.input.sync(&self.targets);
            return out;
        }
        let menu_enabled = !self.utility.has_modal() && !self.utility.binding_key();
        let visible = self.visible(session);
        let count = visible.len().max(1);
        let (x, y, item_h, _inset) = menu_metrics(size, &self.scheme, count);
        // NextClient BasePanel leaves CreateGameLogo() commented out — no logo_game.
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
            self.targets
                .extend(rows.iter().filter_map(|(id, _, active, bounds)| {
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
            .or_else(|| {
                self.scheme
                    .resolve_color("InGameDesktop.DepressedMenuColor")
            })
            .unwrap_or([192, 186, 80, 255]);
        // MenuLarge only — hover is ArmedTextColor, not a bold face swap (NextClient).
        let face = self.fonts.menu(&self.scheme, size[1] as u32);
        for (id, label, _, bounds) in &rows {
            if label.is_empty() {
                continue;
            }
            let hot = menu_enabled && highlighted == Some(*id);
            let pressed = menu_enabled && self.input.pressed == Some(*id);
            // NextClient CGameMenuItem uses PaintBackgroundType(2) → DrawBox, which
            // no-ops without corner textures — hover is ArmedTextColor only.
            let color = if pressed {
                depressed
            } else if hot {
                armed
            } else {
                idle
            };
            let underline = self.entries.get(*id).and_then(|entry| {
                if !entry.underline_hotkey {
                    return None;
                }
                let hotkey = entry.hotkey?;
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
                face.clone(),
                color,
                Align::Left,
                underline,
            );
        }
        let footer = self
            .fonts
            .interface(proportional_font(size[1] as u32, 12), 400);
        let footer_bounds = rect(
            x,
            size[1] - proportional(size, 24.0),
            size[0] - 2.0 * x,
            proportional(size, 16.0),
        );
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
            paint: Paint::Text(
                bounds,
                value.to_owned(),
                face,
                color,
                align,
                None,
                underline,
            ),
        });
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn active_game_menu_rebuilds_when_language_changes() {
        let settings = crate::settings::Client::default();
        settings.borrow_mut().set("ui_language", "en").unwrap();
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-menu-locale/cstrike"));
        let mut menu = Menu::load(files, None, settings.clone());
        assert!(
            menu.entries
                .iter()
                .any(|entry| entry.label == "Resume game")
        );
        settings.borrow_mut().user_command("ui_language ru");
        menu.paint_overlay([1280.0, 720.0], 1.0, Session { active: true }, true);
        assert!(
            menu.entries
                .iter()
                .any(|entry| entry.label == "Продолжить игру")
        );
        assert!(menu.hotkey("r", Session { active: true }).is_some());
    }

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
        // NextClient keeps MenuItemHeight at scheme 30px (no Menu::SetFont bump).
        assert!((bounds.h - 30.0).abs() < 0.01);
        let point = [bounds.x + 20.0, bounds.y + bounds.h * 0.4];
        menu.input.motion(point, &menu.targets);
        assert_eq!(menu.input.hover, Some(find));

        // DPI alone must not change layout when size is unchanged.
        menu.paint_overlay([1280.0, 720.0], 2.0, session, true);
        assert_eq!(menu.targets[1].clip.h, bounds.h);
        menu.input.motion(point, &menu.targets);
        menu.input.button(true);
        assert_eq!(menu.input.button(false), Some(find));

        // FHD windowed: still 30px rows, matching NextClient screenshots.
        menu.paint_overlay([1920.0, 1080.0], 1.0, session, true);
        assert!((menu.targets[1].clip.h - 30.0).abs() < 0.01);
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
                .any(|entry| entry.label == "New Game"
                    || entry.label.eq_ignore_ascii_case("New game"))
        );
        assert!(
            menu.entries.iter().any(|entry| entry.label == "New Game"),
            "Steam sentence case should map to NextClient Title Case"
        );
    }

    #[test]
    fn console_toggle_preserves_open_windows_and_focus_order() {
        let files = GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-gui-tests/cstrike"));
        let mut menu = Menu::load(files, None, Default::default());

        // Scenario 1: Open Create / Servers / Options -> toggle console -> toggle console again.
        for kind in [
            UtilityKind::Create,
            UtilityKind::Servers,
            UtilityKind::Options,
        ] {
            menu.reset();
            menu.open_utility(kind);
            assert_eq!(menu.utility.active(), Some(kind));

            menu.toggle_console();
            assert_eq!(menu.utility.z_order(), &[kind, UtilityKind::Console]);
            assert_eq!(menu.utility.active(), Some(UtilityKind::Console));

            menu.toggle_console();
            assert_eq!(menu.utility.z_order(), &[kind]);
            assert_eq!(menu.utility.active(), Some(kind));
        }

        // Scenario 2: Console behind Options -> first ~ raises Console, second ~ closes Console.
        menu.reset();
        menu.toggle_console();
        menu.open_utility(UtilityKind::Options);
        menu.open_utility(UtilityKind::Players);
        assert!(menu.showing_players());
        assert_eq!(
            menu.utility.z_order(),
            &[
                UtilityKind::Console,
                UtilityKind::Options,
                UtilityKind::Players
            ]
        );

        menu.toggle_console();
        assert_eq!(
            menu.utility.z_order(),
            &[
                UtilityKind::Options,
                UtilityKind::Players,
                UtilityKind::Console
            ]
        );
        assert!(menu.showing_players());

        menu.toggle_console();
        assert_eq!(
            menu.utility.z_order(),
            &[UtilityKind::Options, UtilityKind::Players]
        );
        assert_eq!(menu.utility.active(), Some(UtilityKind::Players));

        // Closing windows one by one unwinds z_order from top to bottom.
        menu.utility.close();
        assert_eq!(menu.utility.active(), Some(UtilityKind::Options));
        assert!(!menu.showing_players());
        menu.utility.close();
        assert!(!menu.utility_open());

        // Scenario 3: Modal Quit blocks toggle_console from mutating background stack.
        menu.open_utility(UtilityKind::Options);
        menu.open_utility(UtilityKind::Quit);
        menu.toggle_console();
        assert_eq!(
            menu.utility.z_order(),
            &[UtilityKind::Options, UtilityKind::Quit]
        );
        assert!(!menu.utility.is_open(UtilityKind::Console));
    }
}
