mod utility;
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
const GOLD: Color = [239, 214, 151, 255];
const HIGHLIGHT: Color = [255, 237, 177, 255];
const CLOSE: usize = usize::MAX;
const MINIMIZE: usize = CLOSE - 1;
const VERSION: &str = concat!(
    "RustClient ",
    env!("CARGO_PKG_VERSION"),
    " ",
    env!("RUSTCLIENT_REVISION")
);

#[derive(Clone, Copy, Default)]
pub struct Session {
    pub active: bool,
}

pub enum Action {
    Resume,
    Disconnect,
    CancelLoading,
    Command(crate::settings::Effect),
    Minimize,
    Quit,
}

#[derive(Clone, Copy)]
enum Route {
    Resume,
    Disconnect,
    Utility(UtilityKind),
}

struct Entry {
    label: &'static str,
    description: &'static str,
    hotkey: char,
    route: Route,
}

use Route::Utility;
use UtilityKind::{About, Console, Create, Options, Quit, Servers};

const ENTRIES: [Entry; 8] = [
    Entry::new(
        "Resume game",
        "Return to the current game",
        'r',
        Route::Resume,
    ),
    Entry::new(
        "Disconnect",
        "Leave the current game",
        'd',
        Route::Disconnect,
    ),
    Entry::new(
        "Console",
        "Open the developer console",
        'c',
        Utility(Console),
    ),
    Entry::new(
        "Create game",
        "Choose a map and server settings",
        'g',
        Utility(Create),
    ),
    Entry::new(
        "Configuration",
        "Change game settings and controls",
        'f',
        Utility(Options),
    ),
    Entry::new(
        "Multiplayer",
        "Browse and join game servers",
        'm',
        Utility(Servers),
    ),
    Entry::new(
        "About",
        "View version and license information",
        'a',
        Utility(About),
    ),
    Entry::new("Quit", "Exit RustClient", 'q', Utility(Quit)),
];

impl Entry {
    const fn new(
        label: &'static str,
        description: &'static str,
        hotkey: char,
        route: Route,
    ) -> Self {
        Self {
            label,
            description,
            hotkey,
            route,
        }
    }

    fn underline(&self) -> Option<usize> {
        self.label
            .find(|ch: char| ch.eq_ignore_ascii_case(&self.hotkey))
    }
}

struct Tile {
    path: String,
    image: Arc<Tga>,
    x: f32,
    y: f32,
}

struct Artwork {
    extent: [f32; 2],
    tiles: Vec<Tile>,
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

fn image(files: &GameFiles, path: &str) -> Option<Arc<Tga>> {
    Some(Arc::new(
        Tga::parse(&fs::read(files.find(path)?).ok()?).ok()?,
    ))
}

impl Artwork {
    fn load(files: &GameFiles) -> Self {
        let mut extent = [800.0, 600.0];
        let mut tiles = Vec::new();
        if let Some(layout) = files
            .find("resource/BackgroundLayout.txt")
            .and_then(|path| fs::read(path).ok())
        {
            for line in keyvalues::decode(&layout).lines() {
                let words: Vec<_> = line
                    .split("//")
                    .next()
                    .unwrap_or("")
                    .split_ascii_whitespace()
                    .collect();
                match words.as_slice() {
                    ["resolution", w, h] => {
                        if let (Ok(w), Ok(h)) = (w.parse::<u16>(), h.parse::<u16>())
                            && w != 0
                            && h != 0
                        {
                            extent = [f32::from(w), f32::from(h)];
                        }
                    }
                    [path, _, x, y] => {
                        let path = path.replace('\\', "/");
                        if let (Some(image), Ok(x), Ok(y)) =
                            (image(files, &path), x.parse(), y.parse())
                        {
                            tiles.push(Tile { path, image, x, y });
                        }
                    }
                    _ => {}
                }
            }
        }
        if tiles.is_empty() {
            for path in ["resource/background.tga", "gfx/vgui/background.tga"] {
                if let Some(image) = image(files, path) {
                    extent = [image.width as f32, image.height as f32];
                    tiles.push(Tile {
                        path: path.into(),
                        image,
                        x: 0.0,
                        y: 0.0,
                    });
                    break;
                }
            }
        }
        Self { extent, tiles }
    }

    fn paint(&self, area: Rect, out: &mut Vec<Draw>) {
        let scale = (area.w / self.extent[0]).max(area.h / self.extent[1]);
        let left = area.x + (area.w - self.extent[0] * scale) * 0.5;
        for tile in &self.tiles {
            out.push(Draw {
                clip: area,
                paint: Paint::Image(
                    rect(
                        left + tile.x * scale,
                        area.y + tile.y * scale,
                        tile.image.width as f32 * scale,
                        tile.image.height as f32 * scale,
                    ),
                    tile.path.clone(),
                    tile.image.clone(),
                ),
            });
        }
    }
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

#[derive(Default)]
struct Fonts {
    custom: HashMap<String, PathBuf>,
    system: HashMap<(String, u16), Option<PathBuf>>,
}

impl Fonts {
    fn custom(files: &GameFiles, scheme: &Scheme) -> Self {
        let mut fonts = Self::default();
        let paths = scheme
            .custom_fonts
            .iter()
            .filter_map(|path| files.find(path))
            .chain(files.find("resource/marlett.ttf"));
        for path in paths {
            let Some(stem) = path.file_stem() else {
                continue;
            };
            let name = stem.to_string_lossy().to_ascii_lowercase();
            if fs::read(&path)
                .ok()
                .and_then(|bytes| FontArc::try_from_vec(bytes).ok())
                .is_some()
            {
                fonts.custom.insert(name, path);
            }
        }
        fonts
    }

    fn system(&mut self, family: &str, weight: u16) -> Option<PathBuf> {
        let name = family.to_ascii_lowercase().replace(' ', "");
        let styled = format!("{name}-{}", if weight >= 600 { "bold" } else { "regular" });
        if let Some(path) = self.custom.get(&styled).or_else(|| self.custom.get(&name)) {
            return Some(path.clone());
        }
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
                (result.status.success()
                    && !path.is_empty()
                    && (family == "sans-serif"
                        || matched.split(',').any(|m| m.eq_ignore_ascii_case(family))))
                .then(|| PathBuf::from(path))
            })
            .clone()
    }

    fn scheme(&mut self, scheme: &Scheme, name: &str, height: u32) -> Option<Face> {
        let mut candidates = scheme.font_candidates(name, height).peekable();
        let first = candidates.peek().copied();
        for candidate in candidates {
            if let Some(path) = self.system(&candidate.family, candidate.weight) {
                return Some(face(path, candidate));
            }
        }
        let candidate = first?;
        let family = candidate.family.to_ascii_lowercase();
        let substitute = if family.contains("courier") {
            "Liberation Mono"
        } else if family.contains("verdana") || family.contains("tahoma") {
            "DejaVu Sans"
        } else {
            "Liberation Sans"
        };
        self.system(substitute, candidate.weight)
            .or_else(|| self.system("sans-serif", candidate.weight))
            .map(|path| face(path, candidate))
    }

    fn interface(&mut self, pixels: u16, weight: u16) -> Option<Face> {
        self.system("Liberation Sans", weight)
            .or_else(|| self.system("sans-serif", weight))
            .map(|path| Face {
                path,
                pixels,
                antialias: true,
            })
    }

    fn menu(&mut self, pixels: u16, weight: u16) -> Option<Face> {
        ["Trebuchet MS", "Noto Sans", "DejaVu Sans", "sans-serif"]
            .into_iter()
            .find_map(|family| self.system(family, weight))
            .map(|path| Face {
                path,
                pixels,
                antialias: true,
            })
    }
}

fn face(path: PathBuf, font: &SchemeFont) -> Face {
    Face {
        path,
        pixels: font.height.clamp(1, 128),
        antialias: font.antialias,
    }
}

pub struct Menu {
    utility: utility::Utility,
    fonts: Fonts,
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
        let valve = files.valve_fallback();
        let mut scheme = Scheme::default();
        for files in [&valve, &files] {
            if let Some(value) = resource(files, "ClientScheme.res") {
                scheme.import(&value);
            }
        }
        Self {
            utility: utility::Utility::new(&files, settings),
            fonts: Fonts::custom(&files, &scheme),
            artwork: Artwork::load(&files),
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

    pub fn open_utility(&mut self, kind: UtilityKind) {
        self.reset();
        self.utility.open(kind);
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
        self.input = Input::default();
        self.status = None;
    }

    fn activate(&mut self, id: usize) -> Option<Action> {
        match id {
            MINIMIZE => return Some(Action::Minimize),
            CLOSE => self.open_utility(Quit),
            _ => match ENTRIES.get(id)?.route {
                Route::Resume => return Some(Action::Resume),
                Route::Disconnect => return Some(Action::Disconnect),
                Utility(kind) => {
                    self.open_utility(kind);
                    if matches!(kind, Servers) {
                        self.utility.refresh();
                    }
                }
            },
        }
        None
    }

    pub fn event(&mut self, event: &WindowEvent, session: Session) -> Option<Action> {
        self.utility.track(event);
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
                            && let Some(id) = Self::hotkey(key, session)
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

    fn first_entry(session: Session) -> usize {
        if session.active { 0 } else { 2 }
    }

    fn hotkey(key: &str, session: Session) -> Option<usize> {
        let first = Self::first_entry(session);
        ENTRIES[first..]
            .iter()
            .position(|entry| key.eq_ignore_ascii_case(entry.hotkey.encode_utf8(&mut [0; 4])))
            .map(|index| index + first)
    }

    pub fn paint_overlay(
        &mut self,
        size: [f32; 2],
        session: Session,
        show_menu: bool,
    ) -> Vec<Draw> {
        let mut out = if show_menu {
            self.paint(size, session)
        } else {
            Vec::new()
        };
        self.utility
            .paint(rect(0.0, 0.0, size[0], size[1]), &mut out);
        out
    }

    fn paint(&mut self, size: [f32; 2], session: Session) -> Vec<Draw> {
        let screen = rect(0.0, 0.0, size[0], size[1]);
        let mut out = Vec::new();
        if session.active {
            solid(&mut out, screen, screen, [0, 0, 0, 150]);
        } else {
            solid(&mut out, screen, screen, [29, 35, 29, 255]);
            self.artwork.paint(screen, &mut out);
        }
        let scale = (size[0] / 1280.0).min(size[1] / 720.0);
        let x = size[0] * 0.055;
        let description_x = size[0] * 0.264;
        let row_height = size[1] * 0.065;
        let console_y = size[1] * 0.52;
        let first = Self::first_entry(session);
        let menu_enabled = !self.utility_open();
        let button_size = 28.0 * scale;
        let buttons = [
            (
                MINIMIZE,
                rect(
                    size[0] - 65.0 * scale,
                    12.0 * scale,
                    button_size,
                    button_size,
                ),
            ),
            (
                CLOSE,
                rect(
                    size[0] - 32.0 * scale,
                    12.0 * scale,
                    button_size,
                    button_size,
                ),
            ),
        ];
        let rows = ENTRIES.iter().enumerate().skip(first).map(|(id, entry)| {
            let center = console_y + (id as f32 - 2.0) * row_height;
            let bounds = rect(x, center - row_height * 0.5, description_x - x, row_height);
            (id, entry, bounds)
        });
        self.targets.clear();
        if menu_enabled {
            self.targets
                .extend(rows.clone().map(|(id, _, bounds)| Target {
                    id,
                    clip: screen.intersect(bounds),
                    tab: (id + 1) as i32,
                    enabled: true,
                }));
            self.targets.extend(buttons.map(|(id, bounds)| Target {
                id,
                clip: screen.intersect(bounds),
                tab: 0,
                enabled: true,
            }));
        }
        self.input.sync(&self.targets);
        let highlighted = self.input.hover.or(self.input.focus).or(self
            .synthetic_hover
            .filter(|index| *index < ENTRIES.len() - first)
            .map(|index| first + index));
        let regular = self.fonts.menu((32.0 * scale).round().max(1.0) as u16, 700);
        let description = self.fonts.menu((27.0 * scale).round().max(1.0) as u16, 700);
        let footer = self.fonts.menu((21.0 * scale).round().max(1.0) as u16, 700);
        for (id, entry, bounds) in rows {
            let active = menu_enabled && highlighted == Some(id);
            shadowed_text(
                &mut out,
                bounds,
                entry.label,
                regular.clone(),
                if active { HIGHLIGHT } else { GOLD },
                Align::Left,
                entry.underline(),
            );
            let hint = rect(
                description_x,
                bounds.y,
                size[0] - description_x - x,
                bounds.h,
            );
            let color = if active {
                HIGHLIGHT
            } else {
                [194, 176, 131, 140]
            };
            shadowed_text(
                &mut out,
                hint,
                entry.description,
                description.clone(),
                color,
                Align::Left,
                None,
            );
        }
        for (id, bounds) in buttons {
            let active = menu_enabled && highlighted == Some(id);
            let edge = if active {
                [222, 169, 87, 255]
            } else {
                [136, 123, 94, 255]
            };
            solid(&mut out, screen, bounds, edge);
            let inset = 2.0 * scale;
            solid(
                &mut out,
                screen,
                rect(
                    bounds.x + inset,
                    bounds.y + inset,
                    bounds.w - 2.0 * inset,
                    bounds.h - 2.0 * inset,
                ),
                [16, 15, 14, 255],
            );
            let orange = [255, 187, 77, 255];
            if id == CLOSE {
                text(
                    &mut out,
                    screen,
                    bounds,
                    "×",
                    regular.clone(),
                    orange,
                    Align::Center,
                );
            } else {
                solid(
                    &mut out,
                    screen,
                    rect(
                        bounds.x + 7.0 * scale,
                        bounds.y + 17.0 * scale,
                        14.0 * scale,
                        3.0 * scale,
                    ),
                    orange,
                );
            }
        }
        let footer_bounds = rect(
            x,
            size[1] - 24.0 * scale,
            size[0] - x - 14.0 * scale,
            22.0 * scale,
        );
        shadowed_text(
            &mut out,
            footer_bounds,
            VERSION,
            footer.clone(),
            GOLD,
            Align::Right,
            None,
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

fn shadowed_text(
    out: &mut Vec<Draw>,
    bounds: Rect,
    label: &str,
    face: Option<Face>,
    color: Color,
    align: Align,
    underline: Option<usize>,
) {
    if let Some(face) = face {
        let offset = f32::from(face.pixels) / 24.0;
        let shadow = rect(bounds.x + offset, bounds.y + offset, bounds.w, bounds.h);
        for (area, color) in [(shadow, [0, 0, 0, 190]), (bounds, color)] {
            out.push(Draw {
                clip: bounds,
                paint: Paint::Text(
                    area,
                    label.to_owned(),
                    face.clone(),
                    color,
                    align,
                    None,
                    underline,
                ),
            });
        }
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
    if let Some(face) = face
        && !value.is_empty()
    {
        out.push(Draw {
            clip,
            paint: Paint::Text(bounds, value.to_owned(), face, color, align, None, None),
        });
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn menu_routes_create_resume_and_disconnect() {
        let files = GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-gui-tests/cstrike"));
        let mut menu = Menu::load(files, None, Default::default());
        menu.paint([1280.0, 720.0], Session::default());
        assert_eq!(menu.targets.len(), 8);
        assert_eq!(Menu::hotkey("r", Session::default()), None);
        let new_game = Menu::hotkey("G", Session::default()).unwrap();
        menu.activate(new_game);
        assert!(matches!(menu.utility.kind, Some(UtilityKind::Create)));
        menu.reset();
        let active = Session { active: true };
        menu.paint([1280.0, 720.0], active);
        assert_eq!(menu.targets.len(), 10);
        assert_eq!(Menu::hotkey("r", active), Some(menu.targets[0].id));
        assert_eq!(Menu::hotkey("d", active), Some(menu.targets[1].id));
        assert!(matches!(
            menu.activate(menu.targets[0].id),
            Some(Action::Resume)
        ));
        assert!(matches!(
            menu.activate(menu.targets[1].id),
            Some(Action::Disconnect)
        ));
        assert!(matches!(menu.activate(MINIMIZE), Some(Action::Minimize)));
        menu.activate(CLOSE);
        assert!(matches!(menu.utility.kind, Some(UtilityKind::Quit)));
    }
}
