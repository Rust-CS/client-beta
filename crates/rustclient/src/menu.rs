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
    hotkey: char,
    route: Route,
}

use Route::Utility;
use UtilityKind::{Create, Options, Quit, Servers};

const ENTRIES: [Entry; 6] = [
    Entry::new("Resume Game", 'r', Route::Resume),
    Entry::new("Disconnect", 'd', Route::Disconnect),
    Entry::new("New Game", 'n', Utility(Create)),
    Entry::new("Find Servers", 'f', Utility(Servers)),
    Entry::new("Options", 'o', Utility(Options)),
    Entry::new("Quit", 'q', Utility(Quit)),
];

impl Entry {
    const fn new(label: &'static str, hotkey: char, route: Route) -> Self {
        Self {
            label,
            hotkey,
            route,
        }
    }

    fn underline(&self) -> Option<usize> {
        self.label
            .find(|ch: char| ch.eq_ignore_ascii_case(&self.hotkey))
    }
}

struct Artwork(Option<Arc<Tga>>);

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
        Self(
            files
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
        )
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
        if let Some(image) = &self.0 {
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
}

fn fit_scale(size: [f32; 2], dpi: f32, minimum: [f32; 2]) -> f32 {
    dpi.min(size[0] / minimum[0]).min(size[1] / minimum[1])
}

fn menu_scale(size: [f32; 2], dpi: f32) -> f32 {
    fit_scale(size, dpi, [260.0, 200.0])
}

fn row_bounds(size: [f32; 2], scale: f32, id: usize) -> Rect {
    let row_height = 24.0 * scale;
    let first_regular_y = (size[1] * 0.52).clamp(60.0 * scale, size[1] - 112.0 * scale);
    rect(
        (size[0] * 0.055).max(12.0 * scale),
        first_regular_y + (id as f32 - 2.0) * row_height,
        150.0 * scale,
        row_height,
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
        match ENTRIES.get(id)?.route {
            Route::Resume => return Some(Action::Resume),
            Route::Disconnect => return Some(Action::Disconnect),
            Utility(kind) => {
                self.open_utility(kind);
                if matches!(kind, Servers) {
                    self.utility.refresh();
                }
            }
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
        dpi: f32,
        session: Session,
        show_menu: bool,
    ) -> Vec<Draw> {
        let mut out = if show_menu {
            self.paint(size, dpi, session)
        } else {
            Vec::new()
        };
        self.utility.paint(size, dpi, &mut out);
        out
    }

    fn paint(&mut self, size: [f32; 2], dpi: f32, session: Session) -> Vec<Draw> {
        let screen = rect(0.0, 0.0, size[0], size[1]);
        let mut out = Vec::new();
        if session.active {
            solid(&mut out, screen, screen, [0, 0, 0, 150]);
        } else {
            solid(&mut out, screen, screen, [29, 35, 29, 255]);
            self.artwork.paint(screen, &mut out);
        }
        let scale = menu_scale(size, dpi);
        let first = Self::first_entry(session);
        let menu_enabled = !self.utility_open();
        let rows = ENTRIES
            .iter()
            .enumerate()
            .skip(first)
            .map(|(id, entry)| (id, entry, row_bounds(size, scale, id)));
        self.targets.clear();
        if menu_enabled {
            self.targets
                .extend(rows.clone().map(|(id, _, bounds)| Target {
                    id,
                    clip: screen.intersect(bounds),
                    tab: (id + 1) as i32,
                    enabled: true,
                }));
        }
        self.input.sync(&self.targets);
        let highlighted = self.input.hover.or(self.input.focus).or(self
            .synthetic_hover
            .filter(|index| *index < ENTRIES.len() - first)
            .map(|index| first + index));
        let regular = self.fonts.menu(scaled_pixels(18, scale), 700);
        let footer = self.fonts.menu(scaled_pixels(12, scale), 700);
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
        }
        let x = 12.0 * scale;
        let footer_bounds = rect(x, size[1] - 19.0 * scale, size[0] - 2.0 * x, 17.0 * scale);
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

fn scaled_pixels(pixels: u16, scale: f32) -> u16 {
    (f32::from(pixels) * scale).round().max(1.0) as u16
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
    fn menu_hit_testing_tracks_dpi_and_resize() {
        let files = GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-gui-tests/cstrike"));
        let mut menu = Menu::load(files, None, Default::default());
        let session = Session::default();
        let find = Menu::hotkey("f", session).unwrap();
        menu.paint_overlay([1280.0, 720.0], 1.0, session, true);
        let bounds = menu.targets[1].clip;
        let point = [bounds.x + 20.0, bounds.y + bounds.h * 0.5];
        menu.input.motion(point, &menu.targets);
        assert_eq!(menu.input.hover, Some(find));

        menu.paint_overlay([1280.0, 720.0], 2.0, session, true);
        assert_ne!(menu.input.hover, Some(find));
        let scaled = menu.targets[1].clip;
        assert_eq!(scaled.h, bounds.h * 2.0);
        menu.input
            .motion([scaled.x + 40.0, scaled.y + scaled.h * 0.5], &menu.targets);
        menu.input.button(true);
        assert_eq!(menu.input.button(false), Some(find));

        menu.paint_overlay([2560.0, 1080.0], 2.0, session, true);
        assert_eq!(menu.targets[1].clip.h, scaled.h);
        assert_eq!(menu.input.hover, None);

        menu.paint_overlay([130.0, 100.0], 2.0, session, true);
        assert_eq!(menu.targets[1].clip.h, bounds.h * 0.5);
    }

    #[test]
    fn menu_routes_create_resume_and_disconnect() {
        let files = GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-gui-tests/cstrike"));
        let mut menu = Menu::load(files, None, Default::default());
        menu.paint([1280.0, 720.0], 1.0, Session::default());
        assert_eq!(menu.targets.len(), 4);
        assert_eq!(Menu::hotkey("r", Session::default()), None);
        let new_game = Menu::hotkey("N", Session::default()).unwrap();
        menu.activate(new_game);
        assert!(matches!(menu.utility.kind, Some(UtilityKind::Create)));
        menu.reset();
        menu.activate(Menu::hotkey("f", Session::default()).unwrap());
        assert!(matches!(menu.utility.kind, Some(UtilityKind::Servers)));
        menu.reset();
        let active = Session { active: true };
        menu.paint([1280.0, 720.0], 1.0, active);
        assert_eq!(menu.targets.len(), 6);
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
        menu.activate(Menu::hotkey("q", active).unwrap());
        assert!(matches!(menu.utility.kind, Some(UtilityKind::Quit)));
    }
}
