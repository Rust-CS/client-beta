use std::{
    collections::HashMap, fs, net::SocketAddr, path::PathBuf, process::Command, sync::Arc,
    time::Instant,
};

use ab_glyph::FontArc;
use gui::{
    input::{Input, Target},
    keyvalues::{self, Value},
    layout::{Align, Kind, Layout, Panel, Rect},
    scheme::{Border, Color, Font as SchemeFont, Localization, Scheme},
    text_entry::{Move, TextEntry},
};
use winit::{
    event::{ElementState, MouseButton, WindowEvent},
    keyboard::{KeyCode, PhysicalKey},
};

use crate::{
    game_files::GameFiles,
    gui_renderer::{Draw, Face, Paint},
    tga::Tga,
};

const FLAGS: &[&str] = &["LINUX", "POSIX"];
const PANEL: Color = [15, 25, 37, 255];
const INK: Color = [228, 237, 243, 255];
const MUTED: Color = [151, 173, 190, 255];
const ACCENT: Color = [116, 224, 207, 255];
const EDGE: Color = [57, 83, 104, 255];

const CLOSE: usize = usize::MAX;
const SUBMIT: usize = CLOSE - 1;
const ADDRESS: usize = CLOSE - 2;
const TITLE: usize = CLOSE - 3;
const PAGE: usize = CLOSE - 20;

#[derive(Clone, Copy, Default)]
pub struct Session {
    pub active: bool,
    pub multiplayer: bool,
}

pub enum Action {
    Resume,
    Disconnect,
    Connect(SocketAddr),
    Quit,
}

struct Entry {
    panel: Panel,
    in_game: bool,
    exclude_single: bool,
    exclude_multi: bool,
    enabled: bool,
    visibility: f32,
}

impl Entry {
    fn visible(&self, session: Session) -> bool {
        self.panel.visible
            && (!self.in_game || session.active)
            && (!session.active
                || !(self.exclude_single && !session.multiplayer
                    || self.exclude_multi && session.multiplayer))
    }
}

enum Dialog {
    Address {
        text: TextEntry,
        error: Option<String>,
    },
    Options {
        page: usize,
    },
    Resource {
        title: &'static str,
        path: &'static str,
    },
    Quit,
}

const OPTIONS: &[(&str, &str)] = &[
    ("Keyboard", "OptionsSubKeyboard"),
    ("Mouse", "OptionsSubMouse"),
    ("Audio", "OptionsSubAudio"),
    ("Video", "OptionsSubVideo"),
    ("Voice", "OptionsSubVoice"),
    ("Multiplayer", "OptionsSubMultiplayer"),
];

struct Tile {
    path: String,
    image: Arc<Tga>,
    x: f32,
    y: f32,
}

struct Artwork {
    extent: [f32; 2],
    tiles: Vec<Tile>,
    logo: Option<Arc<Tga>>,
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
        Self {
            extent,
            tiles,
            logo: image(files, "resource/logo_game.tga"),
        }
    }

    fn paint(&self, area: Rect, out: &mut Vec<Draw>) {
        let scale = (area.w / self.extent[0]).max(area.h / self.extent[1]);
        let x = area.x + (area.w - self.extent[0] * scale) * 0.5;
        let y = area.y + (area.h - self.extent[1] * scale) * 0.5;
        for tile in &self.tiles {
            out.push(Draw {
                clip: area,
                paint: Paint::Image(
                    rect(
                        x + tile.x * scale,
                        y + tile.y * scale,
                        tile.image.width as f32 * scale,
                        tile.image.height as f32 * scale,
                    ),
                    tile.path.clone(),
                    tile.image.clone(),
                ),
            });
        }
        solid(out, area, area, [8, 21, 34, 125]);
        if let Some(logo) = &self.logo {
            let width = (area.w - 40.0).clamp(0.0, 400.0);
            out.push(Draw {
                clip: area,
                paint: Paint::Image(
                    rect(
                        area.x + 20.0,
                        area.y + area.h - 46.0,
                        width,
                        width * logo.height as f32 / logo.width as f32,
                    ),
                    "logo".into(),
                    logo.clone(),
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

fn fallback_entries() -> Vec<Entry> {
    [
        ("Resume Game", "ResumeGame", true, false),
        ("Disconnect", "Disconnect", true, true),
        ("New Game", "OpenCreateMultiplayerGameDialog", false, false),
        ("Find Servers", "OpenServerBrowser", false, false),
        ("Options", "OpenOptionsDialog", false, false),
        ("Quit", "Quit", false, false),
    ]
    .into_iter()
    .map(|(label, command, in_game, multiplayer)| entry(label, command, in_game, multiplayer, true))
    .collect()
}

fn entry(label: &str, command: &str, in_game: bool, multiplayer: bool, enabled: bool) -> Entry {
    let mut panel = Panel::new(
        if command.is_empty() {
            Kind::Panel
        } else {
            Kind::Button
        },
        Layout::pixels(0.0, 0.0, 0.0, 0.0),
    );
    panel.label = label.replace('&', "");
    panel.command = (!command.is_empty()).then(|| command.to_owned());
    Entry {
        panel,
        in_game,
        exclude_single: multiplayer,
        exclude_multi: false,
        enabled,
        visibility: 0.0,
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
}

fn face(path: PathBuf, font: &SchemeFont) -> Face {
    Face {
        path,
        pixels: font.height.clamp(1, 128),
        antialias: font.antialias,
    }
}

pub struct Menu {
    files: GameFiles,
    scheme: Scheme,
    language: Localization,
    fonts: Fonts,
    artwork: Artwork,
    entries: Vec<Entry>,
    address_label: Panel,
    address_field: Panel,
    images: HashMap<String, Option<Arc<Tga>>>,
    input: Input,
    targets: Vec<Target>,
    dialog: Option<Dialog>,
    pages: HashMap<&'static str, Panel>,
    cursor: [f32; 2],
    offset: [f32; 2],
    drag: Option<[f32; 2]>,
    shift: bool,
    control: bool,
    last_frame: Instant,
    synthetic_hover: Option<usize>,
    status: Option<String>,
}

impl Menu {
    pub fn load(files: GameFiles, hover: Option<usize>) -> Self {
        let files = files.installed();
        let valve = files.valve_fallback();
        let mut scheme = Scheme::default();
        let mut language = Localization::default();
        for files in [&valve, &files] {
            if let Some(value) = resource(files, "ClientScheme.res") {
                scheme.import(&value);
            }
            for name in [
                "gameui_english.txt",
                "valve_english.txt",
                "cstrike_english.txt",
            ] {
                if let Some(value) = resource(files, name) {
                    language.import(&value);
                }
            }
        }
        let entries = resource(&files, "GameMenu.res")
            .map(|value| {
                value
                    .root()
                    .entries()
                    .iter()
                    .map(|(_, item)| {
                        let label = item.text("label").unwrap_or_default();
                        let command = item.text("command").unwrap_or_default();
                        let resolved = language.resolve(label);
                        let fallback = match command {
                            "ResumeGame" => "Resume Game",
                            "Disconnect" => "Disconnect",
                            "OpenPlayerListDialog" => "Player List",
                            "OpenCreateMultiplayerGameDialog" => "New Game",
                            "OpenServerBrowser" => "Find Servers",
                            "OpenOptionsDialog" => "Options",
                            "Quit" => "Quit",
                            _ => label,
                        };
                        let mut entry = entry(
                            if resolved.starts_with('#') {
                                fallback
                            } else {
                                resolved
                            },
                            command,
                            item.text("OnlyInGame") == Some("1"),
                            item.text("notsingle") == Some("1"),
                            item.text("enabled") != Some("0"),
                        );
                        entry.exclude_multi = item.text("notmulti") == Some("1");
                        entry.panel.visible = item.text("visible") != Some("0");
                        entry
                    })
                    .collect::<Vec<_>>()
            })
            .filter(|entries| !entries.is_empty())
            .unwrap_or_else(fallback_entries);
        if let Some(value) = files
            .platform_resource("servers/serverbrowser_english.txt")
            .and_then(load_resource)
        {
            language.import(&value);
        }
        let address = files
            .platform_resource("servers/DialogAddServer.res")
            .and_then(load_resource);
        let control = |name: &str| {
            address
                .as_ref()?
                .root()
                .get(name)
                .map(|value| Panel::import(name, value, &scheme, &language))
        };
        let mut address_label = control("InfoLabel")
            .unwrap_or_else(|| Panel::new(Kind::Label, Layout::pixels(22.0, 46.0, 330.0, 20.0)));
        address_label.label = "Server IP address and port".into();
        let address_field = control("ServerNameText").unwrap_or_else(|| {
            let mut panel = Panel::new(Kind::TextEntry, Layout::pixels(20.0, 74.0, 330.0, 24.0));
            panel.tab = 1;
            panel
        });
        let fonts = Fonts::custom(&files, &scheme);
        let artwork = Artwork::load(&files);
        Self {
            files,
            scheme,
            language,
            fonts,
            artwork,
            entries,
            address_label,
            address_field,
            images: HashMap::new(),
            input: Input::default(),
            targets: Vec::new(),
            dialog: None,
            pages: HashMap::new(),
            cursor: [0.0; 2],
            offset: [0.0; 2],
            drag: None,
            shift: false,
            control: false,
            last_frame: Instant::now(),
            synthetic_hover: hover,
            status: None,
        }
    }

    pub fn status(&mut self, message: Option<String>) {
        self.status = message;
    }

    pub fn reset(&mut self) {
        self.dialog = None;
        self.input = Input::default();
        self.drag = None;
        self.status = None;
    }

    fn open(&mut self, dialog: Dialog) {
        self.dialog = Some(dialog);
        self.input = Input::default();
        self.offset = [0.0; 2];
        self.drag = None;
    }

    fn activate(&mut self, id: usize) -> Option<Action> {
        match (&mut self.dialog, id) {
            (Some(_), CLOSE) => self.reset(),
            (Some(Dialog::Address { text, error }), SUBMIT) => match text.text().trim().parse() {
                Ok(address) => return Some(Action::Connect(address)),
                Err(_) => *error = Some("Enter an IP address and port.".into()),
            },
            (Some(Dialog::Quit), SUBMIT) => return Some(Action::Quit),
            (Some(Dialog::Options { page }), id) if (PAGE..PAGE + OPTIONS.len()).contains(&id) => {
                *page = id - PAGE
            }
            (None, id) => match self
                .entries
                .get(id)
                .and_then(|entry| entry.panel.command.as_deref())?
            {
                "ResumeGame" => return Some(Action::Resume),
                "Disconnect" => return Some(Action::Disconnect),
                "Quit" => self.open(Dialog::Quit),
                "OpenCreateMultiplayerGameDialog" | "OpenServerBrowser" => {
                    let mut text = TextEntry::new(128);
                    text.insert("127.0.0.1:27999");
                    text.select_all();
                    self.open(Dialog::Address { text, error: None });
                    self.input.focus = Some(ADDRESS);
                }
                "OpenOptionsDialog" => self.open(Dialog::Options { page: 0 }),
                "OpenPlayerListDialog" => self.open(Dialog::Resource {
                    title: "Player List",
                    path: "PlayerListDialog",
                }),
                "OpenChangeGameDialog" => self.open(Dialog::Resource {
                    title: "Change Game",
                    path: "ChangeGameDialog",
                }),
                "OpenLoadGameDialog" => self.open(Dialog::Resource {
                    title: "Load Game",
                    path: "LoadGameDialog",
                }),
                "OpenSaveGameDialog" => self.open(Dialog::Resource {
                    title: "Save Game",
                    path: "SaveGameDialog",
                }),
                "OpenNewGameDialog" => self.open(Dialog::Resource {
                    title: "New Game",
                    path: "NewGameDialog",
                }),
                other => eprintln!("menu: command {other} is not implemented"),
            },
            _ => {}
        }
        None
    }

    pub fn event(&mut self, event: &WindowEvent, session: Session) -> Option<Action> {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.synthetic_hover = None;
                let point = [position.x as f32, position.y as f32];
                if let Some(origin) = &mut self.drag {
                    for axis in 0..2 {
                        self.offset[axis] += point[axis] - origin[axis];
                    }
                    *origin = point;
                }
                self.cursor = point;
                self.input.motion(point, &self.targets);
            }
            WindowEvent::CursorLeft { .. } | WindowEvent::Focused(false) => {
                self.drag = None;
                self.input.leave();
            }
            WindowEvent::ModifiersChanged(state) => {
                self.shift = state.state().shift_key();
                self.control = state.state().control_key();
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let down = *state == ElementState::Pressed;
                if down && self.input.hover == Some(TITLE) {
                    self.drag = Some(self.cursor);
                }
                if !down {
                    self.drag = None;
                }
                if let Some(id) = self.input.button(down) {
                    return self.activate(id);
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                match event.physical_key {
                    PhysicalKey::Code(KeyCode::Escape) if !event.repeat => {
                        if self.dialog.is_some() {
                            self.reset();
                        } else if session.active {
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
                        return self
                            .input
                            .focus
                            .and_then(|id| self.activate(if id == ADDRESS { SUBMIT } else { id }));
                    }
                    _ if self.input.focus == Some(ADDRESS) => {
                        if let Some(Dialog::Address { text, error }) = &mut self.dialog {
                            let movement = match event.physical_key {
                                PhysicalKey::Code(KeyCode::Home) => Some(Move::Start),
                                PhysicalKey::Code(KeyCode::End) => Some(Move::End),
                                PhysicalKey::Code(KeyCode::ArrowLeft) => Some(Move::Left),
                                PhysicalKey::Code(KeyCode::ArrowRight) => Some(Move::Right),
                                _ => None,
                            };
                            if let Some(movement) = movement {
                                text.move_cursor(movement, self.shift);
                            } else {
                                match event.physical_key {
                                    PhysicalKey::Code(KeyCode::Backspace) => text.delete(true),
                                    PhysicalKey::Code(KeyCode::Delete) => text.delete(false),
                                    PhysicalKey::Code(KeyCode::KeyA) if self.control => {
                                        text.select_all()
                                    }
                                    _ => {
                                        if let Some(typed) = &event.text {
                                            text.insert(typed);
                                        }
                                    }
                                }
                            }
                            *error = None;
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        None
    }

    pub fn paint(&mut self, size: [f32; 2], session: Session) -> Vec<Draw> {
        let screen = rect(0.0, 0.0, size[0], size[1]);
        let width = (size[0] * 0.34).clamp(250.0, 390.0).min(size[0]);
        let area = rect(0.0, 0.0, width, size[1]);
        let clip = area.intersect(screen);
        let mut out = Vec::new();
        if session.active {
            solid(&mut out, screen, screen, [8, 15, 26, 139]);
        } else {
            let art = rect(width, 0.0, size[0] - width, size[1]);
            solid(&mut out, screen, screen, [24, 43, 58, 255]);
            self.artwork.paint(art, &mut out);
        }
        solid(&mut out, clip, area, PANEL);
        solid(&mut out, clip, rect(width - 1.0, 0.0, 1.0, size[1]), EDGE);
        solid(&mut out, clip, rect(26.0, 33.0, 30.0, 3.0), ACCENT);
        let title = self.fonts.interface(40, 700);
        text(
            &mut out,
            clip,
            rect(24.0, 44.0, width - 48.0, 54.0),
            "RustClient",
            title,
            INK,
            Align::Left,
        );
        let regular = self.fonts.interface(20, 500);
        let small = self.fonts.interface(16, 400);
        let mut rows = Vec::new();
        let count = self
            .entries
            .iter()
            .filter(|entry| entry.visible(session))
            .count();
        let row = ((size[1] - 144.0) / count.max(1) as f32).clamp(22.0, 46.0);
        let mut y = (size[1] * 0.30).min((size[1] - count as f32 * row - 40.0).max(104.0));
        self.targets.clear();
        for (id, entry) in self.entries.iter_mut().enumerate() {
            if !entry.visible(session) {
                continue;
            }
            if entry.panel.kind == Kind::Panel {
                y += row * 0.35;
                continue;
            }
            entry.panel.layout = Layout::pixels(20.0, y, width - 40.0, row - 3.0);
            let bounds = entry.panel.layout.resolve(area, size[1]);
            rows.push((id, bounds));
            if self.dialog.is_none() {
                self.targets.push(Target {
                    id,
                    clip: clip.intersect(bounds),
                    tab: id as i32 + 1,
                    enabled: entry.enabled,
                });
            }
            y += row;
        }

        let frame = self.dialog.as_ref().map(|dialog| {
            let (w, h): (f32, f32) = match dialog {
                Dialog::Address { .. } => (490.0, 205.0),
                Dialog::Quit => (400.0, 158.0),
                _ => (590.0, 425.0),
            };
            let [w, h] = [
                w.min((size[0] - 24.0).max(1.0)),
                h.min((size[1] - 24.0).max(1.0)),
            ];
            let x = ((size[0] - w) * 0.5 + self.offset[0]).clamp(0.0, (size[0] - w).max(0.0));
            let y = ((size[1] - h) * 0.5 + self.offset[1]).clamp(0.0, (size[1] - 40.0).max(0.0));
            let frame = rect(x, y, w, h);
            let mut target = |id, bounds: Rect, tab| {
                self.targets.push(Target {
                    id,
                    clip: screen.intersect(frame).intersect(bounds),
                    tab,
                    enabled: true,
                });
                bounds
            };
            target(TITLE, rect(x, y, w, 43.0), 0);
            target(CLOSE, rect(x + w - 43.0, y + 3.0, 39.0, 37.0), 3);
            match dialog {
                Dialog::Address { .. } => {
                    let mut bounds = self.address_field.layout.resolve(frame, size[1]);
                    bounds.w = (x + w - bounds.x - 20.0).max(0.0);
                    bounds.h = bounds.h.max(36.0);
                    target(ADDRESS, bounds, self.address_field.tab.max(1));
                    target(SUBMIT, rect(x + w - 120.0, y + h - 52.0, 100.0, 32.0), 2);
                }
                Dialog::Quit => {
                    target(SUBMIT, rect(x + w - 120.0, y + h - 52.0, 100.0, 32.0), 2);
                }
                Dialog::Options { .. } => {
                    let tab_width = (w - 28.0) / OPTIONS.len() as f32;
                    for (i, _) in OPTIONS.iter().enumerate() {
                        target(
                            PAGE + i,
                            rect(
                                x + 14.0 + i as f32 * tab_width,
                                y + 51.0,
                                tab_width - 2.0,
                                29.0,
                            ),
                            10 + i as i32,
                        );
                    }
                }
                Dialog::Resource { .. } => {}
            }
            frame
        });

        self.input.sync(&self.targets);
        let synthetic = self
            .synthetic_hover
            .and_then(|n| rows.get(n).map(|(id, _)| *id));
        let elapsed = self.last_frame.elapsed().as_secs_f32();
        self.last_frame = Instant::now();
        for (id, bounds) in rows {
            let entry = &mut self.entries[id];
            let hovered = self.input.hover == Some(id)
                || self.input.focus == Some(id)
                || synthetic == Some(id);
            let target = f32::from(hovered);
            entry.visibility = if synthetic == Some(id) {
                1.0
            } else {
                entry.visibility + (target - entry.visibility) * (elapsed * 20.0).min(1.0)
            };
            let alpha = (entry.visibility * 125.0) as u8;
            if self.input.pressed == Some(id) {
                solid(&mut out, clip, bounds, [38, 88, 100, 255]);
            } else {
                solid(&mut out, clip, bounds, [49, 90, 108, alpha]);
            }
            if hovered {
                solid(
                    &mut out,
                    clip,
                    rect(bounds.x, bounds.y, 3.0, bounds.h),
                    ACCENT,
                );
            }
            text(
                &mut out,
                clip,
                rect(bounds.x + 14.0, bounds.y, bounds.w - 20.0, bounds.h),
                &entry.panel.label,
                regular.clone(),
                if hovered {
                    ACCENT
                } else if entry.enabled {
                    INK
                } else {
                    MUTED
                },
                Align::Left,
            );
        }
        if let Some(status) = &self.status {
            text(
                &mut out,
                clip,
                rect(24.0, size[1] - 42.0, width - 48.0, 28.0),
                status,
                small.clone(),
                MUTED,
                Align::Left,
            );
        }
        if let Some(frame) = frame {
            self.paint_dialog(&mut out, screen, frame, small);
        }
        out
    }

    fn paint_dialog(
        &mut self,
        out: &mut Vec<Draw>,
        screen: Rect,
        frame: Rect,
        small: Option<Face>,
    ) {
        let Rect { x, y, w, h } = frame;
        let clip = frame.intersect(screen);
        solid(out, screen, screen, [6, 11, 18, 170]);
        solid(out, clip, frame, EDGE);
        solid(out, clip, rect(x + 1.0, y + 1.0, w - 2.0, h - 2.0), PANEL);
        solid(
            out,
            clip,
            rect(x + 1.0, y + 1.0, w - 2.0, 41.0),
            [25, 43, 58, 255],
        );
        let title = match &self.dialog {
            Some(Dialog::Address { .. }) => "Connect to a server",
            Some(Dialog::Options { .. }) => "Options",
            Some(Dialog::Resource { title, .. }) => title,
            Some(Dialog::Quit) => "Quit RustClient?",
            None => return,
        };
        text(
            out,
            clip,
            rect(x + 16.0, y, w - 65.0, 43.0),
            title,
            self.fonts.interface(21, 700),
            INK,
            Align::Left,
        );
        let button = |out: &mut Vec<Draw>, id, label, primary| {
            let Some(target) = self.targets.iter().find(|target| target.id == id) else {
                return;
            };
            let bounds = target.clip;
            let focused = self.input.hover == Some(id) || self.input.focus == Some(id);
            solid(
                out,
                clip,
                bounds,
                if focused {
                    [45, 91, 106, 255]
                } else if primary {
                    [28, 65, 79, 255]
                } else {
                    [25, 43, 58, 255]
                },
            );
            text(
                out,
                clip,
                bounds,
                label,
                small.clone(),
                if primary || focused { ACCENT } else { INK },
                Align::Center,
            );
        };
        button(out, CLOSE, "×", false);
        match &self.dialog {
            Some(Dialog::Address {
                text: address,
                error,
            }) => {
                text(
                    out,
                    clip,
                    self.address_label.layout.resolve(frame, screen.h),
                    &self.address_label.label,
                    small.clone(),
                    MUTED,
                    Align::Left,
                );
                let Some(field) = self
                    .targets
                    .iter()
                    .find(|target| target.id == ADDRESS)
                    .map(|target| target.clip)
                else {
                    return;
                };
                let color = if self.input.focus == Some(ADDRESS) {
                    ACCENT
                } else {
                    EDGE
                };
                solid(out, clip, field, color);
                solid(
                    out,
                    clip,
                    rect(field.x + 1.0, field.y + 1.0, field.w - 2.0, field.h - 2.0),
                    [9, 18, 29, 255],
                );
                let field_text = rect(field.x + 9.0, field.y, field.w - 18.0, field.h);
                if let Some(face) = small.clone() {
                    let edit =
                        (self.input.focus == Some(ADDRESS)).then(|| crate::gui_renderer::Edit {
                            cursor: address.cursor(),
                            selection: address.selection(),
                        });
                    out.push(Draw {
                        clip: clip.intersect(field_text),
                        paint: Paint::Text(
                            field_text,
                            address.text().to_owned(),
                            face,
                            INK,
                            Align::Left,
                            edit,
                        ),
                    });
                }
                if let Some(error) = error {
                    text(
                        out,
                        clip,
                        rect(x + 20.0, y + 116.0, w - 40.0, 28.0),
                        error,
                        small.clone(),
                        [255, 167, 150, 255],
                        Align::Left,
                    );
                }
                button(out, SUBMIT, "Connect", true);
            }
            Some(Dialog::Quit) => {
                text(
                    out,
                    clip,
                    rect(x + 20.0, y + 54.0, w - 40.0, 35.0),
                    "Close the client.",
                    small.clone(),
                    MUTED,
                    Align::Left,
                );
                button(out, SUBMIT, "Quit", true);
            }
            Some(Dialog::Options { page }) => {
                for (i, (label, _)) in OPTIONS.iter().enumerate() {
                    button(out, PAGE + i, label, *page == i);
                }
                self.paint_page(
                    out,
                    screen,
                    rect(x + 14.0, y + 86.0, w - 28.0, h - 100.0),
                    OPTIONS[*page].1,
                );
            }
            Some(Dialog::Resource { path, .. }) => self.paint_page(
                out,
                screen,
                rect(x + 14.0, y + 49.0, w - 28.0, h - 63.0),
                path,
            ),
            None => {}
        }
    }

    fn paint_page(&mut self, out: &mut Vec<Draw>, screen: Rect, area: Rect, path: &'static str) {
        let root = self.pages.entry(path).or_insert_with(|| {
            let mut root = Panel::new(Kind::Panel, Layout::pixels(0.0, 0.0, 0.0, 0.0));
            root.paint_background = false;
            root.paint_border = false;
            if let Some(value) = resource(&self.files, &format!("{path}.res")) {
                root.children = value
                    .root()
                    .entries()
                    .iter()
                    .filter(|(_, control)| control.get("ControlName").is_some())
                    .map(|(name, control)| {
                        Panel::import(name, control, &self.scheme, &self.language)
                    })
                    .collect();
                root.children.sort_by_key(|panel| panel.z);
                if let Some(frame) = root
                    .children
                    .iter()
                    .position(|panel| panel.kind == Kind::Frame)
                {
                    let imported = root.children.remove(frame);
                    root.children.extend(imported.children);
                    root.children.sort_by_key(|panel| panel.z);
                }
            }
            root
        });
        root.layout = Layout::pixels(0.0, 0.0, area.w, area.h);
        let scheme = &self.scheme;
        let fonts = &mut self.fonts;
        let assets = &self.files;
        let images = &mut self.images;
        root.visit(
            area,
            screen.intersect(area),
            screen.h,
            &mut |panel, bounds, clip| {
                let border = match panel.kind {
                    Kind::Button | Kind::ComboBox => Some("buttonborder"),
                    Kind::TextEntry | Kind::ListPanel => Some("buttondepressedborder"),
                    Kind::PropertySheet | Kind::Frame | Kind::MessageBox | Kind::QueryBox => {
                        Some("baseborder")
                    }
                    _ => None,
                };
                if panel.paint_background && (border.is_some() || panel.fill.is_some()) {
                    let background = panel.fill.or_else(|| {
                        let setting = match panel.kind {
                            Kind::Button | Kind::ComboBox => "ButtonBgColor",
                            Kind::TextEntry | Kind::ListPanel => "WindowBgColor",
                            _ => "SubPanelBgColor",
                        };
                        scheme.resolve_color(setting)
                    });
                    solid(out, clip, bounds, background.unwrap_or([23, 42, 57, 255]));
                }
                if panel.paint_border
                    && let Some(border) = border
                {
                    paint_border(out, clip, bounds, scheme, border);
                }
                if let Some(path) = &panel.image {
                    let path = path.replace('\\', "/");
                    let image = images.entry(path.clone()).or_insert_with(|| {
                        image(assets, &path)
                            .or_else(|| image(assets, &format!("gfx/vgui/{path}.tga")))
                    });
                    if let Some(image) = image.clone() {
                        out.push(Draw {
                            clip,
                            paint: Paint::Image(bounds, path, image),
                        });
                    }
                }
                let face = fonts
                    .scheme(scheme, &panel.font, screen.h as u32)
                    .or_else(|| fonts.interface(16, 400));
                let mut inset = 4.0;
                let mut trailing = 4.0;
                let ink = if panel.enabled {
                    scheme.resolve_color("FgColor").unwrap_or(INK)
                } else {
                    scheme.resolve_color("DisabledFgColor1").unwrap_or(MUTED)
                };
                let Rect { x, y, w, h } = bounds;
                match panel.kind {
                    Kind::CheckButton => {
                        let square = rect(x + 4.0, y + (h - 14.0) * 0.5, 14.0, 14.0);
                        solid(out, clip, square, EDGE);
                        solid(
                            out,
                            clip,
                            rect(square.x + 1.0, square.y + 1.0, 12.0, 12.0),
                            PANEL,
                        );
                        if panel.checked {
                            text(out, clip, square, "×", face.clone(), ink, Align::Center);
                        }
                        inset = 23.0;
                    }
                    Kind::ComboBox => {
                        text(
                            out,
                            clip,
                            rect(x + w - 22.0, y, 22.0, h),
                            "▾",
                            face.clone(),
                            ink,
                            Align::Center,
                        );
                        trailing = 24.0;
                    }
                    Kind::ScrollBar => {
                        let track = scheme.resolve_color("SliderTrackColor").unwrap_or(EDGE);
                        let thumb = scheme.resolve_color("SliderTickColor").unwrap_or(MUTED);
                        if w >= h {
                            solid(
                                out,
                                clip,
                                rect(x + 6.0, y + h * 0.5 - 1.0, w - 12.0, 2.0),
                                track,
                            );
                            solid(
                                out,
                                clip,
                                rect(x + 6.0, y + h * 0.5 - 6.0, 8.0, 12.0),
                                thumb,
                            );
                        } else {
                            solid(
                                out,
                                clip,
                                rect(x + w * 0.5 - 1.0, y + 6.0, 2.0, h - 12.0),
                                track,
                            );
                            solid(
                                out,
                                clip,
                                rect(x + w * 0.5 - 6.0, y + 6.0, 12.0, 8.0),
                                thumb,
                            );
                        }
                    }
                    _ => {}
                }
                text(
                    out,
                    clip,
                    rect(x + inset, y, w - inset - trailing, h),
                    &panel.label,
                    face,
                    ink,
                    panel.align,
                );
            },
        );
    }
}

fn paint_border<'a>(
    out: &mut Vec<Draw>,
    clip: Rect,
    bounds: Rect,
    scheme: &'a Scheme,
    mut name: &'a str,
) {
    for _ in 0..16 {
        match scheme.borders.get(name) {
            Some(Border::Alias(alias)) => name = alias,
            Some(Border::Lines { sides, .. }) => {
                let Rect { x, y, w, h } = bounds;
                for (side, lines) in sides.iter().enumerate() {
                    for (i, line) in lines.iter().enumerate() {
                        let [start, end] = line.offset.map(|n| n as f32);
                        let i = i as f32;
                        let edge = match side {
                            0 => rect(x + i, y + start, 1.0, h - start - end),
                            1 => rect(x + start, y + i, w - start - end, 1.0),
                            2 => rect(x + w - 1.0 - i, y + start, 1.0, h - start - end),
                            _ => rect(x + start, y + h - 1.0 - i, w - start - end, 1.0),
                        };
                        solid(out, clip, edge, line.color);
                    }
                }
                return;
            }
            None => return,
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
            paint: Paint::Text(bounds, value.to_owned(), face, color, align, None),
        });
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn menu_routes_direct_connect_resume_and_disconnect() {
        let files = GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-gui-tests/cstrike"));
        let mut menu = Menu::load(files, None);
        menu.paint([1280.0, 720.0], Session::default());
        assert_eq!(menu.targets.len(), 4);
        let new_game = menu.targets[0].id;
        menu.activate(new_game);
        assert!(matches!(menu.dialog, Some(Dialog::Address { .. })));
        menu.paint([1280.0, 720.0], Session::default());
        assert_eq!(menu.input.focus, Some(ADDRESS));
        assert!(
            matches!(menu.activate(SUBMIT), Some(Action::Connect(address)) if address == "127.0.0.1:27999".parse().unwrap())
        );
        menu.reset();
        let multiplayer = Session {
            active: true,
            multiplayer: true,
        };
        menu.paint([1280.0, 720.0], multiplayer);
        assert_eq!(menu.targets.len(), 6);
        assert!(matches!(
            menu.activate(menu.targets[0].id),
            Some(Action::Resume)
        ));
        assert!(matches!(
            menu.activate(menu.targets[1].id),
            Some(Action::Disconnect)
        ));
    }
}
