use std::{
    cmp::Ordering,
    net::SocketAddr,
    time::{Duration, Instant},
};

use gui::text_entry::{Move, TextEntry};
use gui::widgets::{Frame, ListPanel, Paint as WidgetPaint, Role, Theme, Widgets};
use winit::event::{KeyEvent, MouseScrollDelta};

use gui::{layout::Panel, scheme::Localization};

use super::*;
use crate::{
    gui_renderer::Edit,
    server_browser::Browser,
    settings::{BINDS, Client, Effect, Settings, parse_address},
};

const SCHEME_HEIGHT: u32 = 480;

const CLOSE: usize = 1;
const DRAG: usize = 2;
const RESIZE: usize = 3;
const FIELD: usize = 4;
const OK: usize = 5;
const SCROLL: usize = 6;
const CANCEL: usize = 7;
const REFRESH: usize = 8;
const ADD: usize = 9;
const REMOVE: usize = 10;
const COMBO: usize = 11;
const SLIDER: usize = 12;
const VSYNC: usize = 13;
const SIZE: usize = 14;
const APPLY: usize = 25;
const MAP: usize = 26;
const FAVOURITE: usize = 17;
const SCROLL_UP: usize = 18;
const SCROLL_DOWN: usize = 19;
const SCROLL_IDS: [usize; 3] = [SCROLL, SCROLL_UP, SCROLL_DOWN];
const TABS: usize = 20;
const HEADERS: usize = 30;
const CHOICES: usize = 40;
const ROWS: usize = 100;

const TABS_LABELS: &[&str] = &["Keyboard", "Mouse", "Audio", "Video", "Multiplayer"];
const COLORS: &[(&str, &str)] = &[
    ("Green", "50 250 50"),
    ("Red", "250 50 50"),
    ("Blue", "50 100 250"),
    ("Yellow", "250 250 50"),
    ("White", "255 255 255"),
];

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Console,
    Options,
    Servers,
    Create,
    Loading,
    Quit,
    About,
}

impl Kind {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "console" => Some(Self::Console),
            "options" => Some(Self::Options),
            "servers" => Some(Self::Servers),
            "create" => Some(Self::Create),
            "loading" => Some(Self::Loading),
            "quit" => Some(Self::Quit),
            "about" => Some(Self::About),
            _ => None,
        }
    }
}

#[derive(Default)]
struct ResourceLayout(HashMap<String, Panel>);

impl ResourceLayout {
    fn new(value: Option<Value>) -> Self {
        let scheme = Scheme::default();
        let language = Localization::default();
        let Some(value) = value else {
            return Self::default();
        };
        Self(
            value
                .root()
                .entries()
                .iter()
                .filter(|(_, control)| control.text("ControlName").is_some())
                .map(|(name, control)| {
                    let panel = Panel::import(name, control, &scheme, &language);
                    (panel.name.to_ascii_lowercase(), panel)
                })
                .collect(),
        )
    }

    fn bounds(&self, name: &str, parent: Rect, fallback: Rect) -> Rect {
        self.0
            .get(&name.to_ascii_lowercase())
            .filter(|panel| panel.visible)
            .map(|panel| {
                panel
                    .layout
                    .resolve(parent, SCHEME_HEIGHT as f32)
                    .intersect(parent)
            })
            .filter(|bounds| bounds.w > 0.0 && bounds.h > 0.0)
            .unwrap_or(fallback)
    }
}

pub struct Utility {
    pub kind: Option<Kind>,
    pub client: Client,
    theme: Theme,
    fonts: Fonts,
    frame: Frame,
    input: Input,
    targets: Vec<Target>,
    point: [f32; 2],
    focused: bool,
    shift: bool,
    control: bool,
    last: Instant,
    caret: Instant,
    hover: (Option<usize>, Instant),
    field: TextEntry,
    field_bounds: Option<Rect>,
    scale: f32,
    pointer_pixels: [f32; 2],
    history: Vec<String>,
    wrapped_log: Scrollback,
    history_index: Option<usize>,
    draft: String,
    scroll: usize,
    max_scroll: usize,
    page: usize,
    binding: Option<&'static str>,
    editing_favourite: bool,
    combo: bool,
    browser: Browser,
    selected: Option<SocketAddr>,
    sort: ListPanel,
    rows: Vec<SocketAddr>,
    error: Option<String>,
    mouse_drag: Option<usize>,
    options: Option<(Settings, Settings)>,
    option_layouts: [ResourceLayout; 5],
    server_layout: ResourceLayout,
    create_layout: ResourceLayout,
    loading_layout: ResourceLayout,
    maps: Vec<String>,
    map_index: usize,
    pub loading: crate::live::Loading,
    clipboard: String,
    pointer: bool,
}

impl Utility {
    pub fn new(files: &GameFiles, client: Client) -> Self {
        let mut theme = Theme::default();
        for name in ["ClientScheme.res", "SourceScheme.res"] {
            for path in [
                files.platform_resource(&format!("resource/{name}")),
                files.valve_fallback().find(&format!("resource/{name}")),
                files.find(&format!("resource/{name}")),
            ]
            .into_iter()
            .flatten()
            {
                if let Some(value) = load_resource(path) {
                    theme.0.import(&value);
                }
            }
        }
        let fonts = Fonts::custom(files, &theme.0);
        Self {
            kind: None,
            client,
            theme,
            fonts,
            frame: Frame::default(),
            input: Input::default(),
            targets: Vec::new(),
            point: [0.0; 2],
            focused: true,
            shift: false,
            control: false,
            last: Instant::now(),
            caret: Instant::now(),
            hover: (None, Instant::now()),
            field: TextEntry::new(512),
            field_bounds: None,
            scale: 1.0,
            pointer_pixels: [0.0; 2],
            history: Vec::new(),
            wrapped_log: Scrollback::default(),
            history_index: None,
            draft: String::new(),
            scroll: 0,
            max_scroll: 0,
            page: 0,
            binding: None,
            editing_favourite: false,
            combo: false,
            browser: Browser::default(),
            selected: None,
            sort: ListPanel::default(),
            rows: Vec::new(),
            error: None,
            mouse_drag: None,
            options: None,
            option_layouts: [
                "OptionsSubKeyboard.res",
                "OptionsSubMouse.res",
                "OptionsSubAudio.res",
                "OptionsSubVideo.res",
                "OptionsSubMultiplayer.res",
            ]
            .map(|name| ResourceLayout::new(resource(files, name))),
            server_layout: ResourceLayout::new(
                files
                    .platform_resource("servers/DialogServerBrowser.res")
                    .and_then(load_resource),
            ),
            create_layout: ResourceLayout::new(resource(
                files,
                "CreateMultiplayerGameServerPage.res",
            )),
            loading_layout: ResourceLayout::new(resource(files, "LoadingDialogNoBanner.res")),
            maps: files.installed_maps(),
            map_index: 0,
            loading: Default::default(),
            clipboard: String::new(),
            pointer: false,
        }
    }

    pub fn open(&mut self, kind: Kind) {
        self.close();
        self.kind = Some(kind);
        self.frame = Frame::default();
        self.frame.fade(self.focused, 1.0);
        self.page = 0;
        self.scroll = 0;
        match kind {
            Kind::Console => {
                self.replace("");
                self.input.focus = Some(FIELD);
            }
            Kind::Options => {
                let client = self.client.borrow();
                self.options = Some((client.options_snapshot(), client.options_snapshot()));
            }
            Kind::Loading => self.input.focus = Some(CANCEL),
            _ => {}
        }
    }

    pub fn close(&mut self) {
        self.kind = None;
        self.options = None;
        self.binding = None;
        self.editing_favourite = false;
        self.combo = false;
        self.error = None;
        self.targets.clear();
        self.input = Input::default();
        self.history_index = None;
        self.end_drag();
    }

    fn end_drag(&mut self) {
        self.frame.release();
        self.mouse_drag = None;
    }

    pub fn refresh(&mut self) {
        let lan = self.page == 1;
        let empty = Default::default();
        let client = self.client.borrow();
        let result = self
            .browser
            .refresh(if lan { &empty } else { &client.favourites }, lan);
        if lan {
            self.selected = None;
        }
        self.error = result.err().map(|error| error.to_string());
    }

    fn replace(&mut self, value: &str) {
        self.field.select_all();
        self.field.delete(false);
        self.field.insert(value);
        self.caret = Instant::now();
    }

    fn options_page(&mut self, page: usize) {
        self.page = page;
        self.scroll = 0;
        self.combo = false;
        self.error = None;
        if page == 4 {
            let name = self.options.as_ref().unwrap().1.get("name").to_owned();
            self.replace(&name);
        }
    }

    fn set(&mut self, key: &str, value: &str) {
        let Some((_, draft)) = &mut self.options else {
            return;
        };
        self.error = draft.set(key, value).err().map(str::to_owned);
    }

    fn apply_options(&mut self) {
        if self.page == 4 {
            let name = self.field.text().to_owned();
            self.set("name", &name);
        }
        if self.error.is_none()
            && let Some((before, draft)) = &mut self.options
            && !before.same_options(draft)
        {
            self.client.borrow_mut().apply_options(before, draft);
            *before = draft.options_snapshot();
        }
    }

    fn slider(&self) -> (&'static str, f32, f32, f32, &'static str) {
        match self.page {
            1 => ("sensitivity", 0.1, 20.0, 0.1, "Mouse sensitivity"),
            2 => ("volume", 0.0, 1.0, 0.01, "Master volume"),
            3 => ("fov", 60.0, 120.0, 1.0, "Horizontal field of view"),
            _ => ("rate", 1000.0, 100000.0, 1000.0, "Network rate (bytes/s)"),
        }
    }

    fn set_slider(&mut self, fraction: f32) {
        let (key, min, max, step, _) = self.slider();
        let value = ((min + (max - min) * fraction.clamp(0.0, 1.0)) / step).round() * step;
        self.set(
            key,
            &if key == "rate" {
                format!("{value:.0}")
            } else {
                format!("{value:.2}")
            },
        );
    }

    fn adjust(&mut self, id: usize, direction: f32) -> bool {
        match id {
            SCROLL => {
                self.scroll = if direction > 0.0 {
                    self.scroll.saturating_add(1)
                } else {
                    self.scroll.saturating_sub(1)
                }
                .min(self.max_scroll);
            }
            SLIDER => {
                let (key, min, max, step, _) = self.slider();
                let value = self.client.borrow().number(key);
                self.set_slider((value + step * direction - min) / (max - min));
            }
            _ => return false,
        }
        true
    }

    fn drag_control(&mut self, id: usize) {
        let Some(r) = self.targets.iter().find(|t| t.id == id).map(|t| t.clip) else {
            return;
        };
        if id == SLIDER {
            self.set_slider((self.point[0] - r.x - 6.0) / (r.w - 12.0).max(1.0));
        } else if id == SCROLL {
            let mut f = ((self.point[1] - r.y) / r.h.max(1.0)).clamp(0.0, 1.0);
            if matches!(self.kind, Some(Kind::Console)) {
                f = 1.0 - f;
            }
            self.scroll = (f * self.max_scroll as f32).round() as usize;
        }
    }

    fn action(&mut self, id: usize) -> Option<Action> {
        let kind = self.kind?;
        if let Some(command) = self.binding {
            if id == CANCEL || id == CLOSE {
                self.binding = None;
            } else if id == OK {
                if let Some((_, draft)) = &mut self.options {
                    draft.unbind_command(command);
                }
                self.binding = None;
            }
            return None;
        }
        if self.editing_favourite {
            match id {
                OK => match parse_address(self.field.text()) {
                    Ok(address) => {
                        {
                            let mut client = self.client.borrow_mut();
                            client.favourites.insert(address);
                            client.persist();
                        }
                        self.selected = Some(address);
                        self.editing_favourite = false;
                        self.page = 0;
                        self.refresh();
                    }
                    Err(error) => self.error = Some(error.into()),
                },
                CLOSE | CANCEL => {
                    self.editing_favourite = false;
                    self.error = None;
                }
                _ => {}
            }
            return None;
        }
        if matches!(id, SCROLL_UP | SCROLL_DOWN) {
            self.adjust(
                SCROLL,
                if (id == SCROLL_DOWN) == !matches!(kind, Kind::Console) {
                    1.0
                } else {
                    -1.0
                },
            );
            return None;
        }
        if matches!(id, CLOSE | CANCEL) {
            self.close();
            return matches!(kind, Kind::Loading).then_some(Action::CancelLoading);
        }
        match kind {
            Kind::Quit if id == OK => return Some(Action::Quit),
            Kind::Create if id == OK => {
                let message = self.maps.get(self.map_index).map_or_else(
                    || "Local server hosting is unavailable.".into(),
                    |map| format!("Local server hosting is unavailable ({map})."),
                );
                self.notice(message);
                self.close();
            }
            Kind::Create if id == MAP && !self.maps.is_empty() => {
                self.combo = !self.combo;
                self.scroll = self.map_index;
            }
            Kind::Create if id >= ROWS && id - ROWS < self.maps.len() => {
                self.map_index = id - ROWS;
                self.combo = false;
                self.input.focus = Some(MAP);
            }
            Kind::Console if id == OK || id == FIELD => {
                let line = self.field.text().trim().to_owned();
                if line.is_empty() {
                    return None;
                }
                self.replace("");
                self.input.focus = Some(FIELD);
                if self.history.last() != Some(&line) {
                    if self.history.len() == 256 {
                        self.history.remove(0);
                    }
                    self.history.push(line.clone());
                }
                self.history_index = None;
                self.scroll = 0;
                let mut client = self.client.borrow_mut();
                client.print(&format!("] {line}"));
                return client.user_command(&line).map(Action::Command);
            }
            Kind::Options => match id {
                TABS..=24 => {
                    let page = id - TABS;
                    if self.page == 4 && page != 4 {
                        let name = self.field.text().to_owned();
                        self.set("name", &name);
                        if self.error.is_some() {
                            return None;
                        }
                    }
                    if self.page != page {
                        self.options_page(page);
                    }
                }
                OK | APPLY => {
                    self.apply_options();
                    if id == OK && self.error.is_none() {
                        self.close();
                    }
                }
                FIELD if self.page == 4 => {
                    let name = self.field.text().to_owned();
                    self.set("name", &name);
                }
                VSYNC => {
                    let enabled = self.options.as_ref().unwrap().1.get("vsync") == "1";
                    self.set("vsync", if enabled { "0" } else { "1" });
                }
                SIZE..=16 => self.set("crosshair_size", ["0.75", "1", "1.5"][id - SIZE]),
                COMBO => self.combo = !self.combo,
                CHOICES..=44 => {
                    self.set("crosshair_color", COLORS[id - CHOICES].1);
                    self.combo = false;
                    self.input.focus = Some(COMBO);
                }
                ROWS.. if self.page == 0 => {
                    self.binding = key_actions().nth(id - ROWS).map(|&(_, command, _)| command);
                    self.input.focus = None;
                }
                _ => {}
            },
            Kind::Servers => match id {
                TABS..=21 => {
                    self.page = id - TABS;
                    self.scroll = 0;
                    self.selected = None;
                    self.refresh();
                }
                HEADERS..=34 => {
                    let column = id - HEADERS;
                    self.sort.sort_by(column);
                    self.scroll = 0;
                }
                REFRESH => self.refresh(),
                ADD => {
                    self.editing_favourite = true;
                    self.replace("");
                    self.error = None;
                    self.input.focus = Some(FIELD);
                }
                REMOVE => {
                    if let Some(address) = self.selected.take() {
                        let mut client = self.client.borrow_mut();
                        client.favourites.remove(&address);
                        client.persist();
                    }
                }
                FAVOURITE => {
                    if let Some(address) = self.selected {
                        let mut client = self.client.borrow_mut();
                        client.favourites.insert(address);
                        client.persist();
                    }
                }
                OK => {
                    if let Some(address) = self.selected {
                        return Some(Action::Command(Effect::Connect(address)));
                    }
                }
                ROWS.. => self.selected = self.rows.get(id - ROWS).copied(),
                _ => {}
            },
            Kind::Create | Kind::Loading | Kind::Quit | Kind::Console | Kind::About => {}
        }
        None
    }

    fn bind(&mut self, key: &str) {
        if let Some(command) = self.binding.take()
            && let Some((_, draft)) = &mut self.options
        {
            draft.rebind(key, command);
        }
    }

    pub fn track(&mut self, event: &WindowEvent) {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer_pixels = [position.x as f32, position.y as f32];
                self.point = self
                    .pointer_pixels
                    .map(|coordinate| coordinate / self.scale);
                self.pointer = true;
            }
            WindowEvent::CursorLeft { .. } => self.pointer = false,
            WindowEvent::Focused(focused) => {
                self.focused = *focused;
                if !focused {
                    self.end_drag();
                    self.input.leave();
                    self.pointer = false;
                    self.control = false;
                    self.shift = false;
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.control = modifiers.state().control_key();
                self.shift = modifiers.state().shift_key();
            }
            _ => {}
        }
    }

    pub fn notice(&mut self, message: String) {
        self.error = Some(message);
    }

    pub fn event(&mut self, event: &WindowEvent) -> Option<Action> {
        self.kind?;
        match event {
            WindowEvent::CursorMoved { .. } => {
                self.input.motion(self.point, &self.targets);
                self.frame.motion(self.point);
                if let Some(id) = self.mouse_drag {
                    if id == FIELD {
                        self.move_caret(true);
                    } else {
                        self.drag_control(id);
                    }
                }
            }
            WindowEvent::CursorLeft { .. } => self.input.leave(),
            WindowEvent::MouseWheel { delta, .. } => {
                let amount = match delta {
                    MouseScrollDelta::LineDelta(_, y) => *y * 3.0,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 15.0,
                };
                let amount = if matches!(self.kind, Some(Kind::Console)) {
                    amount
                } else {
                    -amount
                };
                self.scroll = self
                    .scroll
                    .saturating_add_signed(amount.round() as isize)
                    .min(self.max_scroll);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let down = *state == ElementState::Pressed;
                if down
                    && self.binding.is_some()
                    && (*button != MouseButton::Left
                        || !matches!(self.input.hover, Some(OK | CANCEL | CLOSE)))
                {
                    self.bind(&crate::settings::mouse_key(*button));
                    return None;
                }
                if *button != MouseButton::Left {
                    return None;
                }
                if down && self.combo {
                    let inside = if matches!(self.kind, Some(Kind::Create)) {
                        matches!(
                            self.input.hover,
                            Some(MAP | SCROLL | SCROLL_UP | SCROLL_DOWN | ROWS..)
                        )
                    } else {
                        matches!(self.input.hover, Some(COMBO | CHOICES..=44))
                    };
                    if !inside {
                        self.combo = false;
                    }
                }
                let activated = self.input.button(down);
                if down {
                    match self.input.hover {
                        Some(id @ (DRAG | RESIZE)) => self.frame.grab(id == RESIZE, self.point),
                        Some(id @ (SLIDER | SCROLL)) => {
                            self.mouse_drag = Some(id);
                            self.drag_control(id);
                        }
                        Some(FIELD) => {
                            self.mouse_drag = Some(FIELD);
                            self.move_caret(self.shift);
                        }
                        _ => {}
                    }
                } else {
                    self.end_drag();
                    if let Some(id) = activated.filter(|id| !matches!(*id, FIELD | SLIDER | SCROLL))
                    {
                        return self.action(id);
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                return self.key(event);
            }
            _ => {}
        }
        None
    }

    pub fn binding_key(&self) -> bool {
        self.binding.is_some()
    }

    fn key(&mut self, event: &KeyEvent) -> Option<Action> {
        let PhysicalKey::Code(code) = event.physical_key else {
            return None;
        };
        if self.binding.is_some() {
            if !event.repeat {
                if code == KeyCode::Escape {
                    self.binding = None;
                } else {
                    self.bind(&format!("{code:?}"));
                }
            }
            return None;
        }
        let console = matches!(self.kind, Some(Kind::Console));
        let field = self.input.focus == Some(FIELD);
        match code {
            KeyCode::Escape => {
                if !event.repeat {
                    if self.combo {
                        self.combo = false;
                    } else {
                        return self.action(CANCEL);
                    }
                }
            }
            KeyCode::Tab if console && field && !self.shift && !self.control => {
                let prefix = self.field.text().trim().to_owned();
                let candidates = Settings::complete(&prefix);
                if let [one] = candidates.as_slice() {
                    self.replace(&format!("{one} "));
                } else if !candidates.is_empty() {
                    let mut common = candidates[0];
                    while !candidates
                        .iter()
                        .all(|candidate| candidate.starts_with(common))
                    {
                        common = &common[..common.len() - 1];
                    }
                    if common.len() > prefix.len() {
                        self.replace(common);
                    }
                    self.client.borrow_mut().print(&candidates.join("  "));
                    self.scroll = 0;
                } else {
                    self.input.cycle(&self.targets, false);
                }
            }
            KeyCode::Tab => self.input.cycle(&self.targets, self.shift),
            KeyCode::Enter | KeyCode::NumpadEnter if !event.repeat => {
                let id = self
                    .input
                    .focus
                    .unwrap_or(if matches!(self.kind, Some(Kind::Loading)) {
                        CANCEL
                    } else {
                        OK
                    });
                return self.action(if self.editing_favourite && id == FIELD {
                    OK
                } else {
                    id
                });
            }
            KeyCode::Space if !field && !event.repeat => {
                return self.input.focus.and_then(|id| self.action(id));
            }
            KeyCode::PageUp | KeyCode::PageDown => {
                let up = code == KeyCode::PageUp;
                let increase = up == console;
                self.scroll = self
                    .scroll
                    .saturating_add_signed(if increase { 10 } else { -10 })
                    .min(self.max_scroll);
            }
            KeyCode::ArrowUp | KeyCode::ArrowDown if console && field => {
                self.history(code == KeyCode::ArrowUp)
            }
            KeyCode::ArrowLeft | KeyCode::ArrowRight | KeyCode::ArrowDown | KeyCode::ArrowUp
                if !field =>
            {
                let mut direction = if matches!(code, KeyCode::ArrowLeft | KeyCode::ArrowUp) {
                    -1.0
                } else {
                    1.0
                };
                if console && self.input.focus == Some(SCROLL) {
                    direction = -direction;
                }
                if !self
                    .input
                    .focus
                    .is_some_and(|id| self.adjust(id, direction))
                {
                    self.input.cycle(&self.targets, direction < 0.0);
                    if let Some(index) = self.input.focus.and_then(|id| id.checked_sub(ROWS))
                        && matches!(self.kind, Some(Kind::Servers))
                        && !self.editing_favourite
                    {
                        self.selected = self.rows.get(index).copied();
                    }
                }
            }
            _ if field => self.edit(code, event),
            _ => {}
        }
        None
    }

    fn history(&mut self, older: bool) {
        if self.history.is_empty() {
            return;
        }
        if self.history_index.is_none() {
            if !older {
                return;
            }
            self.draft = self.field.text().into();
        }
        let last = self.history.len();
        let index = self.history_index.unwrap_or(last);
        let index = if older {
            index.saturating_sub(1)
        } else {
            (index + 1).min(last)
        };
        self.history_index = (index < last).then_some(index);
        let text = self.history.get(index).unwrap_or(&self.draft).clone();
        self.replace(&text);
    }

    fn edit(&mut self, code: KeyCode, event: &KeyEvent) {
        let movement = match code {
            KeyCode::Home => Some(Move::Start),
            KeyCode::End => Some(Move::End),
            KeyCode::ArrowLeft => Some(Move::Left),
            KeyCode::ArrowRight => Some(Move::Right),
            _ => None,
        };
        self.caret = Instant::now();
        if let Some(movement) = movement {
            self.field.move_cursor(movement, self.shift);
        } else {
            match code {
                KeyCode::Backspace => self.field.delete(true),
                KeyCode::Delete => self.field.delete(false),
                KeyCode::KeyA if self.control => self.field.select_all(),
                KeyCode::KeyC | KeyCode::KeyX if self.control => {
                    let selection = self.field.selection();
                    if !selection.is_empty() {
                        self.clipboard = self.field.text()[selection].into();
                        if code == KeyCode::KeyX {
                            self.field.delete(false);
                        }
                    }
                }
                KeyCode::KeyV if self.control => self.field.insert(&self.clipboard),
                _ if !self.control => {
                    if let Some(text) = &event.text {
                        self.field.insert(text);
                    }
                }
                _ => {}
            }
        }
    }

    fn move_caret(&mut self, extend: bool) {
        use ab_glyph::{Font, PxScale, ScaleFont};
        let Some(r) = self.field_bounds else { return };
        let Some(face) = self.font(Role::Normal) else {
            return;
        };
        let Some(font) = face_font(&face) else { return };
        let font = font.as_scaled(PxScale::from(
            f32::from(scaled_pixels(face.pixels, self.scale)) / self.scale,
        ));
        let mut previous = None;
        let mut pen = 0.0;
        let glyphs: Vec<_> = self
            .field
            .text()
            .char_indices()
            .map(|(index, ch)| {
                let glyph = font.glyph_id(ch);
                if let Some(previous) = previous {
                    pen += font.kern(previous, glyph);
                }
                let x = pen;
                let advance = font.h_advance(glyph);
                pen += advance;
                previous = Some(glyph);
                (index, x, advance)
            })
            .collect();
        let caret = glyphs
            .iter()
            .find(|(index, _, _)| *index == self.field.cursor())
            .map_or(pen, |(_, x, _)| *x);
        let x = r.x - (caret + 2.0 - r.w).max(0.0);
        let index = glyphs
            .iter()
            .find(|(_, start, width)| self.point[0] < x + start + width * 0.5)
            .map_or(self.field.text().len(), |(index, _, _)| *index);
        self.field.set_cursor(index, extend);
        self.caret = Instant::now();
    }

    fn font(&mut self, role: Role) -> Option<Face> {
        let (name, size) = self.theme.font(role, SCHEME_HEIGHT);
        if (!matches!(role, Role::Console) || self.theme.0.fonts.contains_key("consoletext"))
            && let Some(face) = self.fonts.scheme(&self.theme.0, name, SCHEME_HEIGHT)
        {
            return Some(Face {
                pixels: size,
                ..face
            });
        }
        match role {
            Role::Console => self.fonts.system("Liberation Mono", 400).map(|path| Face {
                path,
                pixels: size,
                antialias: true,
            }),
            Role::Normal => self.fonts.interface(size, 400),
            Role::Title => self.fonts.interface(size, 700),
        }
    }

    pub fn paint(&mut self, size: [f32; 2], dpi: f32, out: &mut Vec<Draw>) {
        let Some(kind) = self.kind else { return };
        let reference = rect(0.0, 0.0, 1280.0, 720.0);
        let dimensions = match kind {
            Kind::Console => [560.0, 400.0],
            Kind::Options => [540.0, 430.0],
            Kind::Servers => {
                let frame = self.server_layout.bounds(
                    "CServerBrowserDialog",
                    reference,
                    rect(0.0, 0.0, 604.0, 384.0),
                );
                [frame.w, frame.h]
            }
            Kind::Create => [380.0, 286.0],
            Kind::Loading => {
                let frame = self.loading_layout.bounds(
                    "LoadingDialog",
                    reference,
                    rect(0.0, 0.0, 380.0, 112.0),
                );
                [frame.w, frame.h]
            }
            Kind::Quit => [320.0, 125.0],
            Kind::About => [340.0, 135.0],
        };
        let modal = self.editing_favourite || self.binding.is_some();
        let minimum = match kind {
            Kind::Console => [340.0, 190.0],
            Kind::Servers => [460.0, 260.0],
            _ => dimensions,
        };
        let scale = fit_scale(size, dpi, minimum.map(|dimension| dimension + 16.0));
        if self.scale != scale {
            self.end_drag();
            self.input.pressed = None;
            self.scale = scale;
            self.point = self.pointer_pixels.map(|coordinate| coordinate / scale);
        }
        let screen = rect(0.0, 0.0, size[0] / scale, size[1] / scale);
        let bounds = self.frame.bounds(screen, dimensions, minimum);
        let first_draw = out.len();
        let now = Instant::now();
        let fade = self
            .frame
            .fade(self.focused, now.duration_since(self.last).as_secs_f32());
        self.last = now;
        let default_row = f32::from(self.theme.font(Role::Normal, SCHEME_HEIGHT).1) + 9.0;
        let row = self
            .theme
            .metric("ListPanel.RowHeight", default_row, 18.0, 34.0);
        let console_row = f32::from(self.theme.font(Role::Console, SCHEME_HEIGHT).1) + 3.0;
        if !self.input.pressed.is_some_and(|id| id >= ROWS) {
            self.browser.poll();
        }
        let mut widgets = Widgets::new(&self.theme, &self.input, screen);
        let title = match kind {
            Kind::Console => "Console",
            Kind::Options => "Options",
            Kind::Servers => "Servers",
            Kind::Create => "Create Server",
            Kind::Loading => "Loading…",
            Kind::Quit => "Quit Game",
            Kind::About => "About RustClient",
        };
        if matches!(kind, Kind::Loading | Kind::Quit) {
            widgets.fill(screen, [0, 0, 0, 105]);
        }
        let resize = matches!(kind, Kind::Console | Kind::Servers).then_some(RESIZE);
        let body = widgets.frame(
            bounds,
            title,
            (DRAG, CLOSE, resize),
            if modal { 0.0 } else { fade },
        );
        let client = self.client.borrow();
        let settings = self.options.as_ref().map_or(&*client, |(_, draft)| draft);
        let mut field = None;
        match kind {
            Kind::Console => {
                let well = rect(body.x, body.y, body.w, body.h - 33.0);
                widgets.inset(well);
                let scroll = rect(well.x + well.w - 17.0, well.y + 2.0, 15.0, well.h - 4.0);
                let lines = ((well.h - 8.0) / console_row).max(1.0) as usize;
                let cols = ((well.w - 26.0) / (console_row * 0.54)).max(12.0) as usize;
                let wrapped = self.wrapped_log.lines(settings, cols);
                self.max_scroll = wrapped.len().saturating_sub(lines);
                self.scroll = self.scroll.min(self.max_scroll);
                for (index, line) in wrapped
                    .iter()
                    .skip(self.scroll)
                    .take(lines)
                    .rev()
                    .enumerate()
                {
                    widgets.label(
                        rect(
                            well.x + 5.0,
                            well.y + 4.0 + index as f32 * console_row,
                            well.w - 25.0,
                            console_row,
                        ),
                        line,
                        Role::Console,
                    );
                }
                widgets.scroll_bar(
                    SCROLL_IDS,
                    scroll,
                    self.max_scroll - self.scroll,
                    lines,
                    wrapped.len(),
                );
                field = Some(rect(body.x, body.y + body.h - 26.0, body.w - 88.0, 25.0));
                widgets.button(
                    OK,
                    rect(body.x + body.w - 80.0, body.y + body.h - 26.0, 80.0, 25.0),
                    "Submit",
                    false,
                    "Run command",
                );
            }
            Kind::Options => {
                let content = widgets.property_sheet(
                    rect(body.x, body.y, body.w, body.h - 39.0),
                    TABS,
                    TABS_LABELS,
                    self.page,
                );
                let layout = &self.option_layouts[self.page];
                if self.page == 0 {
                    let list = layout.bounds("listpanel_keybindlist", content, content);
                    self.max_scroll = keyboard_list(&mut widgets, list, settings, self.scroll, row);
                    self.scroll = self.scroll.min(self.max_scroll);
                } else {
                    let (key, min, max, _, label) = self.slider();
                    let y = content.y + if self.page == 4 { 95.0 } else { 12.0 };
                    let label_bounds = rect(content.x + 12.0, y, content.w - 20.0, row);
                    let slider = rect(
                        content.x + 12.0,
                        y + row + 3.0,
                        (content.w - 90.0).min(330.0),
                        row,
                    );
                    let (label_bounds, slider) = match self.page {
                        1 => (
                            layout.bounds("Label3", content, label_bounds),
                            layout.bounds("Slider", content, slider),
                        ),
                        2 => (
                            layout.bounds("sfx label", content, label_bounds),
                            layout.bounds("SFX Slider", content, slider),
                        ),
                        _ => (label_bounds, slider),
                    };
                    widgets.label(label_bounds, label, Role::Normal);
                    widgets.slider(
                        SLIDER,
                        slider,
                        (settings.number(key) - min) / (max - min),
                        label,
                    );
                    widgets.label(
                        rect(slider.x + slider.w + 8.0, slider.y, 50.0, slider.h),
                        settings.get(key),
                        Role::Normal,
                    );
                    if self.page == 3 {
                        let vsync = layout.bounds(
                            "VSync",
                            content,
                            rect(content.x + 12.0, content.y + 164.0, content.w - 24.0, row),
                        );
                        widgets.toggle(
                            VSYNC,
                            vsync,
                            "Wait for vertical sync",
                            settings.get("vsync") == "1",
                            false,
                        );
                        let y = slider.y + row + 12.0;
                        widgets.label(
                            rect(content.x + 12.0, y, content.w - 24.0, row),
                            "Crosshair size",
                            Role::Normal,
                        );
                        for (i, (name, value)) in
                            [("Small", 0.875), ("Medium", 1.25), ("Large", f32::INFINITY)]
                                .into_iter()
                                .enumerate()
                        {
                            let actual = settings.number("crosshair_size");
                            let previous = [0.0, 0.875, 1.25][i];
                            widgets.toggle(
                                SIZE + i,
                                rect(content.x + 12.0 + i as f32 * 86.0, y + row, 82.0, row),
                                name,
                                (previous..value).contains(&actual),
                                true,
                            );
                        }
                        let selector = rect(content.x + 12.0, y + row * 2.0 + 6.0, 164.0, row);
                        let color = COLORS
                            .iter()
                            .find(|(_, value)| *value == settings.get("crosshair_color"))
                            .map_or("Custom", |(name, _)| name);
                        widgets.combo_box(COMBO, selector, color, self.combo);
                        if self.combo {
                            // Open upwards so all entries stay inside the frame at the default size.
                            for (i, (name, _)) in COLORS.iter().enumerate() {
                                widgets.button(
                                    CHOICES + i,
                                    rect(
                                        selector.x,
                                        selector.y - (COLORS.len() - i) as f32 * row,
                                        selector.w,
                                        row,
                                    ),
                                    name,
                                    *name == color,
                                    "",
                                );
                            }
                        }
                    }
                    if self.page == 4 {
                        widgets.label(
                            layout.bounds(
                                "NameLabel",
                                content,
                                rect(content.x + 12.0, content.y + 10.0, 150.0, row),
                            ),
                            "Player name",
                            Role::Normal,
                        );
                        field = Some(layout.bounds(
                            "NameEntry",
                            content,
                            rect(content.x + 12.0, content.y + 13.0 + row, 196.0, 24.0),
                        ));
                    }
                }
                let dirty = self.options.as_ref().is_some_and(|(before, draft)| {
                    !before.same_options(draft)
                        || (self.page == 4 && self.field.text() != draft.get("name"))
                });
                footer(
                    &mut widgets,
                    body,
                    &[
                        (OK, "OK", true),
                        (CANCEL, "Cancel", true),
                        (APPLY, "Apply", dirty),
                    ],
                );
            }
            Kind::Servers => {
                let fallback = rect(body.x, body.y, body.w, body.h - 35.0);
                let tabs = self.server_layout.bounds("GameTabs", bounds, fallback);
                let tabs = rect(
                    tabs.x,
                    tabs.y,
                    (bounds.x + bounds.w - tabs.x - 8.0).max(0.0),
                    (bounds.y + bounds.h - tabs.y - 46.0).max(0.0),
                );
                let area = widgets.property_sheet(tabs, TABS, &["Favorites", "LAN"], self.page);
                let mut addresses: Vec<_> = if self.page == 0 {
                    settings.favourites.iter().copied().collect()
                } else {
                    self.browser.servers.keys().copied().collect()
                };
                self.sort.sort(&mut addresses, |a, b, column| {
                    server_order(&self.browser, a, b, column)
                });
                let empty = addresses.is_empty();
                let visible = ((area.h - row) / row).max(0.0) as usize;
                self.max_scroll = addresses.len().saturating_sub(visible);
                self.scroll = self.scroll.min(self.max_scroll);
                self.rows = addresses
                    .into_iter()
                    .skip(self.scroll)
                    .take(visible)
                    .collect();
                server_list(
                    &mut widgets,
                    area,
                    row,
                    &self.rows,
                    &self.browser,
                    self.selected,
                    &self.sort,
                );
                if empty {
                    let message = if self.page == 0 {
                        "No favourites. Use Add Server to save an address."
                    } else if self.browser.refreshing() {
                        "Searching the local network…"
                    } else {
                        "No LAN servers found."
                    };
                    widgets.label(
                        rect(area.x + 8.0, area.y + row + 4.0, area.w - 30.0, row),
                        message,
                        Role::Normal,
                    );
                }
                widgets.scroll_bar(
                    SCROLL_IDS,
                    rect(area.x + area.w - 15.0, area.y + row, 15.0, area.h - row),
                    self.scroll,
                    visible,
                    self.max_scroll + visible,
                );
                let mut x = body.x;
                let y = body.y + body.h - 27.0;
                let action = if self.page == 0 {
                    (REMOVE, "Remove")
                } else {
                    (FAVOURITE, "Favourite")
                };
                for (id, label, width) in [
                    (REFRESH, "Refresh", 70.0),
                    (ADD, "Add Server", 85.0),
                    (action.0, action.1, 76.0),
                ] {
                    widgets.button(id, rect(x, y, width, 25.0), label, false, "");
                    x += width + 5.0;
                }
                if self.browser.refreshing() {
                    widgets.label(
                        rect(x + 2.0, y, body.x + body.w - x - 88.0, 25.0),
                        "Refreshing…",
                        Role::Normal,
                    );
                }
                widgets.button(
                    OK,
                    rect(body.x + body.w - 80.0, y, 80.0, 25.0),
                    "Connect",
                    false,
                    "Connect to the selected server",
                );
            }
            Kind::Create => {
                let content = widgets.property_sheet(
                    rect(body.x, body.y, body.w, body.h - 36.0),
                    TABS,
                    &["Server"],
                    0,
                );
                let caption = self.create_layout.bounds(
                    "Label1",
                    content,
                    rect(content.x + 18.0, content.y + 24.0, 42.0, 24.0),
                );
                let selector = self.create_layout.bounds(
                    "MapList",
                    content,
                    rect(content.x + 64.0, content.y + 24.0, 194.0, 24.0),
                );
                widgets.label(caption, "Map", Role::Normal);
                let map = self
                    .maps
                    .get(self.map_index)
                    .map_or("No installed maps", String::as_str);
                widgets.combo_box(MAP, selector, map, self.combo);
                if self.combo {
                    let visible = 4.min(self.maps.len());
                    self.max_scroll = self.maps.len().saturating_sub(visible);
                    self.scroll = self.scroll.min(self.max_scroll);
                    let y = selector.y + selector.h;
                    let row = 22.0;
                    for (index, name) in
                        self.maps.iter().enumerate().skip(self.scroll).take(visible)
                    {
                        let bounds = rect(
                            selector.x,
                            y + (index - self.scroll) as f32 * row,
                            selector.w - 15.0,
                            row,
                        );
                        widgets.button(ROWS + index, bounds, name, index == self.map_index, "");
                    }
                    widgets.scroll_bar(
                        SCROLL_IDS,
                        rect(
                            selector.x + selector.w - 15.0,
                            y,
                            15.0,
                            row * visible as f32,
                        ),
                        self.scroll,
                        visible,
                        self.maps.len(),
                    );
                }
                footer(
                    &mut widgets,
                    body,
                    &[(OK, "Start", true), (CANCEL, "Cancel", true)],
                );
            }
            Kind::Loading => {
                let place = |name, x, y, w, h| {
                    self.loading_layout
                        .bounds(name, bounds, rect(bounds.x + x, bounds.y + y, w, h))
                };
                widgets.label(
                    place("InfoLabel", 20.0, 34.0, 340.0, 24.0),
                    &self.loading.label,
                    Role::Normal,
                );
                let progress = place("Progress", 20.0, 64.0, 260.0, 24.0);
                widgets.inset(progress);
                let color = self
                    .theme
                    .0
                    .resolve_color("ProgressBar.FgColor")
                    .unwrap_or([196, 171, 95, 255]);
                let count = ((progress.w - 8.0) / 10.0).max(0.0) as usize;
                for i in 0..(count as f32 * self.loading.fraction.clamp(0.0, 1.0)).round() as usize
                {
                    widgets.fill(
                        rect(
                            progress.x + 4.0 + i as f32 * 10.0,
                            progress.y + 4.0,
                            8.0,
                            progress.h - 8.0,
                        ),
                        color,
                    );
                }
                widgets.button(
                    CANCEL,
                    place("CancelButton", 288.0, 64.0, 72.0, 24.0),
                    "Cancel",
                    false,
                    "",
                );
            }
            Kind::About => {
                widgets.label(
                    rect(body.x + 8.0, body.y + 5.0, body.w - 16.0, 24.0),
                    VERSION,
                    Role::Normal,
                );
                widgets.label(
                    rect(body.x + 8.0, body.y + 30.0, body.w - 16.0, 24.0),
                    "Released under the MIT License.",
                    Role::Normal,
                );
                footer(
                    &mut widgets,
                    rect(body.x, body.y + body.h - 24.0, body.w, 24.0),
                    &[(CANCEL, "Close", true)],
                );
            }
            Kind::Quit => {
                widgets.message_box(body, "Are you sure you want to quit?", OK, CANCEL, "Quit")
            }
        }
        drop(client);
        if modal {
            widgets.targets.clear();
            widgets.tip = None;
            widgets.fill(screen, [0, 0, 0, 85]);
            let window = rect(
                (screen.w - 360.0) * 0.5,
                (screen.h - 156.0) * 0.5,
                360.0,
                156.0,
            );
            let title = if self.editing_favourite {
                "Add Server"
            } else {
                "Change binding"
            };
            let area = widgets.frame(window, title, (DRAG, CLOSE, None), fade);
            widgets
                .targets
                .retain(|target| !matches!(target.id, DRAG | RESIZE));
            if self.editing_favourite {
                widgets.message_box(area, "IP address and optional port", OK, CANCEL, "Add");
                field = Some(rect(area.x + 4.0, area.y + 38.0, area.w - 8.0, 25.0));
            } else {
                widgets.message_box(
                    area,
                    "Press the new key or mouse button.",
                    OK,
                    CANCEL,
                    "Unbind",
                );
            }
        }
        if let Some(field) = field {
            widgets.text_entry(
                FIELD,
                field,
                if matches!(kind, Kind::Console) {
                    "Enter a command. Tab completes it."
                } else {
                    ""
                },
            );
        }
        // Window controls and scroll bars stay reachable by pointer. Tab walks
        // tabs, page controls, then the dialog's action buttons.
        for target in &mut widgets.targets {
            match target.id {
                CLOSE | SCROLL | SCROLL_UP | SCROLL_DOWN | HEADERS..=34 => target.tab = 0,
                FIELD => {
                    target.tab = if matches!(kind, Kind::Options) {
                        100
                    } else {
                        1
                    }
                }
                OK | CANCEL | APPLY => {
                    target.tab = 1000
                        + match target.id {
                            OK => 0,
                            CANCEL => 1,
                            _ => 2,
                        }
                }
                _ if matches!(kind, Kind::Options) && target.id < ROWS && target.tab > 0 => {
                    target.tab += if (TABS..=24).contains(&target.id) {
                        0
                    } else {
                        100
                    };
                }
                _ => {}
            }
        }
        if let Some(error) = &self.error {
            let location = field
                .filter(|_| self.editing_favourite || matches!(kind, Kind::Options))
                .map_or(body.y + body.h - 28.0, |r| r.y + r.h + 1.0);
            let (x, w) = if self.editing_favourite {
                (screen.w * 0.5 - 164.0, 328.0)
            } else if let Some(field) = field.filter(|_| matches!(kind, Kind::Options)) {
                (field.x, body.x + body.w - field.x)
            } else {
                (body.x + 4.0, body.w - 90.0)
            };
            widgets.label(rect(x, location, w, row), error, Role::Normal);
        }
        if widgets.tip.map(|(id, _)| id) != self.hover.0 {
            self.hover = (widgets.tip.map(|(id, _)| id), now);
        }
        if let Some((_, tooltip)) = widgets.tip
            && self.focused
            && now.duration_since(self.hover.1) >= Duration::from_millis(650)
            && self.input.pressed.is_none()
        {
            widgets.tooltip(self.point, tooltip);
        }
        let Widgets {
            targets, paints, ..
        } = widgets;
        self.targets = targets;
        if self.pointer {
            self.input.motion(self.point, &self.targets);
        } else {
            self.input.sync(&self.targets);
        }

        let regular = self.font(Role::Normal);
        let title = self.font(Role::Title);
        let console = self.font(Role::Console);
        for paint in paints {
            match paint {
                WidgetPaint::Fill(bounds, color) => solid(out, screen, bounds, color),
                WidgetPaint::Text(bounds, value, color, align, role) => {
                    let face = match role {
                        Role::Normal => &regular,
                        Role::Title => &title,
                        Role::Console => &console,
                    };
                    text(
                        out,
                        bounds.intersect(screen),
                        bounds,
                        &value,
                        face.clone(),
                        color,
                        align,
                    );
                }
            }
        }
        self.field_bounds = field.map(|r| rect(r.x + 5.0, r.y, r.w - 10.0, r.h));
        if let Some(bounds) = self.field_bounds
            && let Some(face) = regular
        {
            let edit =
                (self.input.focus == Some(FIELD) || !self.field.text().is_empty()).then(|| Edit {
                    cursor: self.field.cursor(),
                    selection: self.field.selection(),
                    caret: self.focused
                        && self.input.focus == Some(FIELD)
                        && now.duration_since(self.caret).as_millis() % 1000 < 550,
                    selection_color: self
                        .theme
                        .0
                        .resolve_color("TextEntry.SelectedBgColor")
                        .unwrap_or([111, 121, 84, 255]),
                });
            let color = self
                .theme
                .0
                .resolve_color("TextEntry.TextColor")
                .unwrap_or([235, 233, 216, 255]);
            out.push(Draw {
                clip: bounds.intersect(screen),
                paint: Paint::Text(
                    bounds,
                    self.field.text().into(),
                    face,
                    color,
                    Align::Left,
                    edit,
                    None,
                ),
            });
        }
        let to_pixels = |bounds: Rect| {
            rect(
                bounds.x * scale,
                bounds.y * scale,
                bounds.w * scale,
                bounds.h * scale,
            )
        };
        for draw in &mut out[first_draw..] {
            draw.clip = to_pixels(draw.clip);
            match &mut draw.paint {
                Paint::Rect(bounds, _) | Paint::Image(bounds, ..) => *bounds = to_pixels(*bounds),
                Paint::Text(bounds, _, face, ..) => {
                    *bounds = to_pixels(*bounds);
                    face.pixels = scaled_pixels(face.pixels, scale);
                }
            }
        }
    }
}

fn footer(widgets: &mut Widgets<'_>, area: Rect, buttons: &[(usize, &str, bool)]) {
    let width = 75.0;
    let gap = 6.0;
    let right = area.x + area.w;
    for (i, &(id, label, enabled)) in buttons.iter().rev().enumerate() {
        let x = right - width - i as f32 * (width + gap);
        widgets.button_enabled(
            id,
            rect(x, area.y + area.h - 24.0, width, 24.0),
            label,
            false,
            "",
            enabled,
        );
    }
}

#[derive(Default)]
struct Scrollback {
    columns: usize,
    revision: u64,
    lines: Vec<String>,
}

impl Scrollback {
    fn lines(&mut self, settings: &Settings, columns: usize) -> &[String] {
        if columns == self.columns && self.revision == settings.log_revision {
            return &self.lines;
        }
        self.columns = columns;
        self.revision = settings.log_revision;
        self.lines.clear();
        for source in settings.log.iter().rev() {
            let mut ends: Vec<_> = source
                .char_indices()
                .step_by(columns)
                .map(|(i, _)| i)
                .collect();
            if ends.is_empty() {
                self.lines.push(String::new());
            }
            ends.push(source.len());
            for range in ends.windows(2).rev() {
                self.lines.push(source[range[0]..range[1]].into());
            }
            if self.lines.len() >= 8192 {
                self.lines.truncate(8192);
                break;
            }
        }
        &self.lines
    }
}

fn face_font(face: &Face) -> Option<FontArc> {
    FontArc::try_from_vec(fs::read(&face.path).ok()?).ok()
}

fn key_actions() -> impl Iterator<Item = &'static (&'static str, &'static str, &'static str)> {
    BINDS
        .iter()
        .enumerate()
        .filter_map(|(i, bind)| (!BINDS[..i].iter().any(|item| item.1 == bind.1)).then_some(bind))
}

fn keyboard_list(
    ui: &mut Widgets<'_>,
    area: Rect,
    data: &Settings,
    scroll: usize,
    row: f32,
) -> usize {
    ui.inset(area);
    let count = key_actions().count();
    let visible = ((area.h - row) / row).max(0.0) as usize;
    let split = area.w * 0.50;
    ui.button(
        HEADERS,
        rect(area.x, area.y, split, row),
        "Action",
        false,
        "",
    );
    ui.button(
        HEADERS + 1,
        rect(area.x + split, area.y, area.w - split, row),
        "Key / Button",
        false,
        "",
    );
    let maximum = count.saturating_sub(visible);
    for (index, &(_, command, label)) in key_actions()
        .enumerate()
        .skip(scroll.min(maximum))
        .take(visible)
    {
        let r = rect(
            area.x + 2.0,
            area.y + row * (index - scroll.min(maximum) + 1) as f32,
            area.w - 19.0,
            row,
        );
        ui.list_row(ROWS + index, r, false);
        ui.label(rect(r.x + 5.0, r.y, split - 6.0, row), label, Role::Normal);
        ui.label(
            rect(r.x + split + 4.0, r.y, r.w - split - 6.0, row),
            &data.keys_for(command),
            Role::Normal,
        );
    }
    ui.scroll_bar(
        SCROLL_IDS,
        rect(area.x + area.w - 15.0, area.y + row, 15.0, area.h - row),
        scroll.min(maximum),
        visible,
        count,
    );
    maximum
}

fn server_order(browser: &Browser, a: &SocketAddr, b: &SocketAddr, column: usize) -> Ordering {
    let get = |address| browser.servers.get(address);
    let (a_info, b_info) = (get(a), get(b));
    match column {
        0 => a_info
            .map(|(info, _)| info.name.to_ascii_lowercase())
            .cmp(&b_info.map(|(info, _)| info.name.to_ascii_lowercase())),
        1 => a_info
            .map(|(info, _)| &info.map)
            .cmp(&b_info.map(|(info, _)| &info.map)),
        2 => a_info
            .map(|(info, _)| info.players)
            .cmp(&b_info.map(|(info, _)| info.players)),
        3 => a_info
            .map(|(_, ping)| *ping)
            .cmp(&b_info.map(|(_, ping)| *ping)),
        _ => a.cmp(b),
    }
    .then_with(|| a.cmp(b))
}

fn server_list(
    ui: &mut Widgets<'_>,
    area: Rect,
    row: f32,
    rows: &[SocketAddr],
    browser: &Browser,
    selected: Option<SocketAddr>,
    sort: &ListPanel,
) {
    ui.inset(area);
    let widths = [0.29, 0.19, 0.13, 0.10, 0.29].map(|width| width * (area.w - 15.0));
    let mut x = area.x;
    for (i, (title, width)) in ["Server", "Map", "Players", "Ping", "Address"]
        .into_iter()
        .zip(widths)
        .enumerate()
    {
        ui.list_header(
            HEADERS + i,
            rect(x, area.y, width, row),
            title,
            sort.order(i),
        );
        x += width;
    }
    for (index, address) in rows.iter().enumerate() {
        let y = area.y + (index + 1) as f32 * row;
        ui.list_row(
            ROWS + index,
            rect(area.x + 1.0, y, area.w - 16.0, row),
            selected == Some(*address),
        );
        let info = browser.servers.get(address);
        let cells = [
            info.map_or_else(|| "—".into(), |(info, _)| info.name.clone()),
            info.map_or_else(|| "—".into(), |(info, _)| info.map.clone()),
            info.map_or_else(
                || "—".into(),
                |(info, _)| format!("{}/{}", info.players, info.capacity),
            ),
            info.map_or_else(|| "—".into(), |(_, ping)| ping.to_string()),
            address.to_string(),
        ];
        let mut x = area.x;
        for (label, width) in cells.iter().zip(widths) {
            ui.label(rect(x + 4.0, y, width - 8.0, row), label, Role::Normal);
            x += width;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use winit::{dpi::PhysicalPosition, event::DeviceId};

    use super::*;

    fn click(ui: &mut Utility, id: usize) -> Option<Action> {
        let size = [1280.0, 720.0];
        ui.paint(size, 1.5, &mut Vec::new());
        let r = ui
            .targets
            .iter()
            .find(|target| target.id == id)
            .unwrap()
            .clip;
        let device_id = DeviceId::dummy();
        let event = WindowEvent::CursorMoved {
            device_id,
            position: PhysicalPosition::new(
                f64::from((r.x + r.w * 0.5) * ui.scale),
                f64::from((r.y + r.h * 0.5) * ui.scale),
            ),
        };
        ui.track(&event);
        ui.event(&event);
        ui.event(&WindowEvent::MouseInput {
            device_id,
            state: ElementState::Pressed,
            button: MouseButton::Left,
        });
        ui.event(&WindowEvent::MouseInput {
            device_id,
            state: ElementState::Released,
            button: MouseButton::Left,
        })
    }

    #[test]
    fn dialog_rechecks_stationary_pointer_when_scale_changes() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let mut ui = Utility::new(&files, Client::default());
        ui.open(Kind::Quit);
        let size = [1280.0, 720.0];
        ui.paint(size, 1.0, &mut Vec::new());
        let close = ui
            .targets
            .iter()
            .find(|target| target.id == CLOSE)
            .unwrap()
            .clip;
        let event = WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: PhysicalPosition::new(close.x + close.w * 0.5, close.y + close.h * 0.5)
                .cast::<f64>(),
        };
        ui.track(&event);
        ui.event(&event);
        assert_eq!(ui.input.hover, Some(CLOSE));
        ui.paint(size, 1.5, &mut Vec::new());
        assert_ne!(ui.input.hover, Some(CLOSE));
        click(&mut ui, CLOSE);
        assert!(ui.kind.is_none());
    }

    #[test]
    fn rendered_controls_submit_commands_edit_settings_and_connect() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let client = Client::default();
        let mut ui = Utility::new(&files, client.clone());

        ui.open(Kind::Console);
        ui.replace("echo smoke test");
        assert!(click(&mut ui, OK).is_none());
        assert!(client.borrow().log.iter().any(|line| line == "smoke test"));
        ui.history(true);
        assert_eq!(ui.field.text(), "echo smoke test");
        ui.replace("status");
        assert!(
            matches!(click(&mut ui, OK), Some(Action::Command(Effect::Forward(command))) if command == "status")
        );

        ui.open(Kind::Options);
        click(&mut ui, TABS + 3);
        click(&mut ui, VSYNC);
        assert_eq!(client.borrow().get("vsync"), "1");
        click(&mut ui, APPLY);
        assert_eq!(client.borrow().get("vsync"), "0");
        assert!(matches!(ui.kind, Some(Kind::Options)));
        click(&mut ui, VSYNC);
        click(&mut ui, CANCEL);
        assert_eq!(client.borrow().get("vsync"), "0");

        ui.open(Kind::Options);
        click(&mut ui, TABS + 3);
        click(&mut ui, COMBO);
        click(&mut ui, CHOICES + 1);
        click(&mut ui, TABS);
        click(&mut ui, ROWS);
        assert!(ui.binding_key());
        ui.bind("KeyZ");
        assert_eq!(client.borrow().binding("KeyZ"), None);
        click(&mut ui, OK);
        assert_eq!(client.borrow().get("crosshair_color"), "250 50 50");
        assert_eq!(client.borrow().binding("KeyZ"), Some("+forward"));
        assert_eq!(client.borrow().binding("KeyW"), None);

        ui.open(Kind::Loading);
        assert!(matches!(
            click(&mut ui, CANCEL),
            Some(Action::CancelLoading)
        ));
        assert!(ui.kind.is_none());

        ui.open(Kind::Servers);
        click(&mut ui, ADD);
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let favourite = socket.local_addr().unwrap();
        ui.replace(&favourite.to_string());
        click(&mut ui, OK);
        assert!(
            matches!(click(&mut ui, OK), Some(Action::Command(Effect::Connect(address))) if address == favourite)
        );
    }
}
