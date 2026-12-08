mod game_ui;
mod utility;
pub use game_ui::Team as GameTeam;
pub use utility::Kind as UtilityKind;

use std::{collections::HashMap, fs, path::PathBuf, process::Command, sync::Arc};

use ab_glyph::FontArc;
use gui::{
    input::{Input, Target},
    keyvalues::{self, Value},
    layout::{Align, Rect},
    scheme::{Color, Font as SchemeFont, Scheme},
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

fn default_entries() -> Vec<Entry> {
    // NextClient gameui_english Title Case for the always-visible column.
    vec![
        Entry::new("Resume game", 'r', Route::Resume, true),
        Entry::new("Disconnect", 'd', Route::Disconnect, true),
        Entry::new("Player list", 'p', Route::Utility(Players), true),
        Entry::blank(true),
        Entry::new("New Game", 'n', Route::Utility(Create), false),
        Entry::new("Find Servers", 'f', Route::Utility(Servers), false),
        Entry::new("Options", 'o', Route::Utility(Options), false),
        Entry::new("Quit", 'q', Route::Utility(Quit), false),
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

fn load_entries(files: &GameFiles) -> Vec<Entry> {
    let language = crate::localization::load_game_tokens(files);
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
                hotkey: route.and(hotkey),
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
        default_entries()
    }
}

pub fn options_tab(value: &str) -> Option<usize> {
    utility::options_tab(value)
}

struct Artwork {
    /// Native layout image (800×600 tiles or fallback TGA).
    source: Option<Arc<Tga>>,
    /// Screen-sized bilinear soft copy for NextClient-like filtering.
    soft: Option<(u32, u32, Arc<Tga>)>,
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
            soft: None,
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
        let tw = area.w.round().max(1.0) as u32;
        let th = area.h.round().max(1.0) as u32;
        // Keep baked copy inside the GUI atlas; GPU linear finishes the last stretch.
        let max = crate::gui_renderer::ATLAS_SIZE - 1;
        let (bw, bh) = if tw < max && th < max {
            (tw, th)
        } else {
            let scale = (max as f32 / tw as f32).min(max as f32 / th as f32);
            (
                (tw as f32 * scale).round().max(1.0) as u32,
                (th as f32 * scale).round().max(1.0) as u32,
            )
        };
        // NextClient stretches tiles with GL_LINEAR — bake bilinear to near-screen size.
        let image = match &self.soft {
            Some((w, h, image)) if *w == bw && *h == bh => image.clone(),
            _ => {
                let image = Arc::new(resize_bilinear(source, bw, bh));
                self.soft = Some((bw, bh, image.clone()));
                image
            }
        };
        out.push(Draw {
            clip: area,
            paint: Paint::Image(area, format!("menu background {bw}x{bh}"), image),
        });
    }
}

fn resize_bilinear(image: &Tga, tw: u32, th: u32) -> Tga {
    let (sw, sh) = (image.width as usize, image.height as usize);
    let (tw, th) = (tw as usize, th as usize);
    if sw == 0 || sh == 0 || tw == 0 || th == 0 {
        return Tga {
            width: 0,
            height: 0,
            rgba: Vec::new(),
        };
    }
    if sw == tw && sh == th {
        return Tga {
            width: image.width,
            height: image.height,
            rgba: image.rgba.clone(),
        };
    }
    let mut rgba = vec![0_u8; tw * th * 4];
    let x_ratio = if tw == 1 {
        0.0
    } else {
        (sw - 1) as f32 / (tw - 1) as f32
    };
    let y_ratio = if th == 1 {
        0.0
    } else {
        (sh - 1) as f32 / (th - 1) as f32
    };
    for y in 0..th {
        let fy = y as f32 * y_ratio;
        let y0 = fy as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let ty = fy - y0 as f32;
        for x in 0..tw {
            let fx = x as f32 * x_ratio;
            let x0 = fx as usize;
            let x1 = (x0 + 1).min(sw - 1);
            let tx = fx - x0 as f32;
            let mut pixel = [0_u8; 4];
            for c in 0..4 {
                let p00 = image.rgba[(y0 * sw + x0) * 4 + c] as f32;
                let p10 = image.rgba[(y0 * sw + x1) * 4 + c] as f32;
                let p01 = image.rgba[(y1 * sw + x0) * 4 + c] as f32;
                let p11 = image.rgba[(y1 * sw + x1) * 4 + c] as f32;
                let top = p00 + (p10 - p00) * tx;
                let bot = p01 + (p11 - p01) * tx;
                pixel[c] = (top + (bot - top) * ty).round().clamp(0.0, 255.0) as u8;
            }
            let o = (y * tw + x) * 4;
            rgba[o..o + 4].copy_from_slice(&pixel);
        }
    }
    Tga {
        width: tw as u32,
        height: th as u32,
        rgba,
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

fn face(path: PathBuf, font: &SchemeFont) -> Face {
    Face {
        path,
        pixels: font.height.clamp(11, 128),
        // Honor ClientScheme / TrackerScheme `"antialias" "0|1"` (NextClient retail).
        antialias: font.antialias,
        em: false,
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

    pub fn set_players(&mut self, players: Vec<(u8, String, String, i16, i16, bool)>) {
        self.utility.set_players(players);
    }

    pub fn loading(&mut self, progress: crate::live::Loading) {
        if !matches!(self.utility.kind, Some(UtilityKind::Loading)) {
            self.open_utility(UtilityKind::Loading);
        }
        self.utility.loading = progress;
    }

    pub fn poll(&mut self) -> Option<Action> {
        self.utility.poll()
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

    pub fn cursor(&self) -> winit::window::CursorIcon {
        if self.game_ui.is_none() && self.utility_open() {
            self.utility.cursor()
        } else {
            winit::window::CursorIcon::Default
        }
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
        let menu_enabled = !self.utility_open();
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
}
