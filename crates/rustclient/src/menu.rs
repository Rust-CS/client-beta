mod utility;
pub use utility::Kind as UtilityKind;

use std::{collections::HashMap, fs, path::PathBuf, process::Command, sync::Arc};

use ab_glyph::FontArc;
use gui::{
    input::{Input, Target},
    keyvalues::{self, Value},
    layout::{Align, Kind, Layout, Panel, Rect},
    scheme::{Border, Color, Font as SchemeFont, Localization, Scheme},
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
const TITLE: usize = CLOSE - 3;

#[derive(Clone, Copy, Default)]
pub struct Session {
    pub active: bool,
    pub multiplayer: bool,
}

pub enum Action {
    Resume,
    Disconnect,
    CancelLoading,
    Command(crate::settings::Effect),
    Quit,
}

struct Entry {
    panel: Panel,
    in_game: bool,
    in_game_order: Option<i32>,
    exclude_single: bool,
    exclude_multi: bool,
    enabled: bool,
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
    Resource {
        title: &'static str,
        path: &'static str,
    },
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
        let sx = area.w / self.extent[0];
        let sy = area.h / self.extent[1];
        for tile in &self.tiles {
            out.push(Draw {
                clip: area,
                paint: Paint::Image(
                    rect(
                        area.x + tile.x * sx,
                        area.y + tile.y * sy,
                        tile.image.width as f32 * sx,
                        tile.image.height as f32 * sy,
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
        in_game_order: None,
        exclude_single: multiplayer,
        exclude_multi: false,
        enabled,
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
    utility: utility::Utility,
    scheme: Scheme,
    language: Localization,
    fonts: Fonts,
    artwork: Artwork,
    game_title: String,
    entries: Vec<Entry>,
    images: HashMap<String, Option<Arc<Tga>>>,
    input: Input,
    targets: Vec<Target>,
    dialog: Option<Dialog>,
    pages: HashMap<&'static str, Panel>,
    cursor: [f32; 2],
    offset: [f32; 2],
    drag: Option<[f32; 2]>,
    shift: bool,
    synthetic_hover: Option<usize>,
    status: Option<String>,
}

impl Menu {
    pub fn load(files: GameFiles, hover: Option<usize>, settings: crate::settings::Client) -> Self {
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
                        entry.in_game_order = item
                            .text("InGameOrder")
                            .and_then(|order| order.parse().ok());
                        entry.panel.visible = item.text("visible") != Some("0")
                            && ["ConsoleOnly", "OnlyWhenVREnabled", "OnlyWhenVRActive"]
                                .into_iter()
                                .all(|flag| item.text(flag) != Some("1"));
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
        let fonts = Fonts::custom(&files, &scheme);
        let artwork = Artwork::load(&files);
        let game_title = ["liblist.gam", "gameinfo.txt"]
            .into_iter()
            .filter_map(|name| files.find(name))
            .filter_map(|path| fs::read(path).ok())
            .find_map(|bytes| {
                let value = keyvalues::parse(&keyvalues::decode(&bytes), FLAGS).ok()?;
                value
                    .text("game")
                    .or_else(|| value.root().text("game"))
                    .filter(|title| !title.trim().is_empty())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "Half-Life".into());
        Self {
            utility: utility::Utility::new(&files, settings),
            files,
            scheme,
            language,
            fonts,
            artwork,
            game_title,
            entries,
            images: HashMap::new(),
            input: Input::default(),
            targets: Vec::new(),
            dialog: None,
            pages: HashMap::new(),
            cursor: [0.0; 2],
            offset: [0.0; 2],
            drag: None,
            shift: false,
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

    pub fn dialog_open(&self) -> bool {
        self.dialog.is_some() || self.utility_open()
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
            (None, id) => match self
                .entries
                .get(id)
                .and_then(|entry| entry.panel.command.as_deref())?
            {
                "ResumeGame" => return Some(Action::Resume),
                "Disconnect" => return Some(Action::Disconnect),
                "Quit" => self.open_utility(UtilityKind::Quit),
                "OpenServerBrowser" => {
                    self.open_utility(UtilityKind::Servers);
                    self.utility.refresh();
                }
                "OpenCreateMultiplayerGameDialog" => self.open_utility(UtilityKind::Create),
                "OpenOptionsDialog" => self.open_utility(UtilityKind::Options),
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
        self.utility.track(event);
        if self.utility_open() {
            return self.utility.event(event);
        }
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
                        return self.input.focus.and_then(|id| self.activate(id));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        None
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
        let clip = screen;
        let mut out = Vec::new();
        if session.active {
            solid(&mut out, screen, screen, [0, 0, 0, 150]);
        } else {
            solid(&mut out, screen, screen, [29, 35, 29, 255]);
            self.artwork.paint(screen, &mut out);
        }
        let scale = (size[1] / 480.0).clamp(0.5, 3.0);
        let x = 27.0 * scale;
        let width = (size[0] - x).clamp(0.0, 250.0 * scale);
        let menu_enabled = self.dialog.is_none() && !self.utility_open();
        let mut visible: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.visible(session))
            .collect();
        if session.active
            && visible
                .iter()
                .any(|(_, entry)| entry.in_game_order.is_some())
        {
            visible.sort_by_key(|(_, entry)| entry.in_game_order.unwrap_or(i32::MAX));
        }
        let units: f32 = visible
            .iter()
            .map(|(_, entry)| {
                if entry.panel.kind == Kind::Panel {
                    0.5
                } else {
                    1.0
                }
            })
            .sum();
        let row = (20.0 * scale).min(size[1] * 0.65 / units.max(1.0));
        let mut y = size[1] - 37.0 * scale - row * units;
        let regular = self.fonts.interface((17.0 * scale).round() as u16, 700);
        let title = self.fonts.interface((33.0 * scale).round() as u16, 700);
        let small = self.fonts.interface(16, 400);
        let title_bounds = rect(x, y - 62.0 * scale, (size[0] - x).max(0.0), 48.0 * scale);
        menu_text(
            &mut out,
            clip,
            title_bounds,
            &self.game_title,
            title,
            [240, 236, 218, 255],
        );
        let mut rows = Vec::new();
        self.targets.clear();
        for (id, entry) in visible {
            if entry.panel.kind == Kind::Panel {
                y += row * 0.5;
                continue;
            }
            let bounds = rect(x, y, width, row);
            rows.push((id, bounds));
            if menu_enabled {
                self.targets.push(Target {
                    id,
                    clip: clip.intersect(bounds),
                    tab: rows.len() as i32,
                    enabled: entry.enabled,
                });
            }
            y += row;
        }

        let frame = self.dialog.as_ref().map(|_| {
            let (w, h): (f32, f32) = (590.0, 425.0);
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
            frame
        });

        self.input.sync(&self.targets);
        let synthetic = self
            .synthetic_hover
            .and_then(|n| rows.get(n).map(|(id, _)| *id));
        for (id, bounds) in rows {
            let entry = &self.entries[id];
            let highlighted =
                menu_enabled && self.input.hover.or(self.input.focus).or(synthetic) == Some(id);
            let color = if !entry.enabled {
                [140, 138, 127, 255]
            } else if highlighted {
                [255, 255, 255, 255]
            } else {
                [215, 210, 192, 255]
            };
            menu_text(
                &mut out,
                clip,
                bounds,
                &entry.panel.label,
                regular.clone(),
                color,
            );
        }
        if let Some(status) = &self.status {
            text(
                &mut out,
                clip,
                rect(x, size[1] - 30.0 * scale, size[0] - x * 2.0, 28.0),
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
            Some(Dialog::Resource { title, .. }) => title,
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

fn menu_text(
    out: &mut Vec<Draw>,
    clip: Rect,
    bounds: Rect,
    label: &str,
    face: Option<Face>,
    color: Color,
) {
    let shadow = rect(bounds.x + 1.0, bounds.y + 2.0, bounds.w, bounds.h);
    text(
        out,
        clip,
        shadow,
        label,
        face.clone(),
        [0, 0, 0, 190],
        Align::Left,
    );
    text(out, clip, bounds, label, face, color, Align::Left);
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
    fn menu_routes_create_resume_and_disconnect() {
        let files = GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-gui-tests/cstrike"));
        let mut menu = Menu::load(files, None, Default::default());
        menu.paint([1280.0, 720.0], Session::default());
        assert_eq!(menu.targets.len(), 4);
        let new_game = menu.targets[0].id;
        menu.activate(new_game);
        assert!(matches!(menu.utility.kind, Some(UtilityKind::Create)));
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
