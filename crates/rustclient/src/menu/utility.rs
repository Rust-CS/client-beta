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
const APPLY: usize = 25;
const MAP: usize = 26;
const FAVOURITE: usize = 17;
const SCROLL_UP: usize = 18;
const SCROLL_DOWN: usize = 19;
const SCROLL_IDS: [usize; 3] = [SCROLL, SCROLL_UP, SCROLL_DOWN];
const TABS: usize = 20;
const SERVER_TABS: &[&str] = &["Internet", "Favorites", "History", "LAN"];
const HEADERS: usize = 30;
const CHOICES: usize = 40;
const ROWS: usize = 100;

mod options;
use options::*;

pub(super) fn options_tab(value: &str) -> Option<usize> {
    PAGES
        .iter()
        .position(|label| label.eq_ignore_ascii_case(value))
}

fn server_tab_index(value: &str) -> usize {
    SERVER_TABS
        .iter()
        .position(|label| label.eq_ignore_ascii_case(value))
        .unwrap_or(1)
}

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Console,
    Options,
    Servers,
    Create,
    Loading,
    Quit,
    About,
    Players,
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
            "players" => Some(Self::Players),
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
    binding: Option<(String, bool)>,
    key_rows: Vec<(String, String)>,
    selected_key: usize,
    option_field: &'static str,
    detail: usize,
    logos: Vec<(String, PathBuf)>,
    preview: Option<(String, Arc<Tga>)>,

    editing_favourite: bool,
    combo: bool,
    browser: Browser,
    recent_servers: Vec<SocketAddr>,
    selected: Option<SocketAddr>,
    sort: ListPanel,
    rows: Vec<SocketAddr>,
    error: Option<String>,
    mouse_drag: Option<usize>,
    options: Option<(Settings, Settings)>,
    option_layouts: [ResourceLayout; 8],
    server_layout: ResourceLayout,
    create_layout: ResourceLayout,
    loading_layout: ResourceLayout,
    maps: Vec<String>,
    map_index: usize,
    players: Vec<(String, String, i16, i16)>,
    pub loading: crate::live::Loading,
    clipboard: String,
    pointer: bool,
}

impl Utility {
    pub fn new(files: &GameFiles, client: Client) -> Self {
        // GameUI uses TrackerScheme / ClassicPlus. Never load cstrike ClientScheme —
        // that orange HUD scheme pollutes dialog colors.
        let theme = Theme(super::gameui_scheme(files));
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
            key_rows: actions(files),
            selected_key: 0,
            option_field: "name",
            detail: 0,
            logos: files.spray_logos(),
            preview: None,
            editing_favourite: false,
            combo: false,
            browser: Browser::default(),
            recent_servers: Vec::new(),
            selected: None,
            sort: ListPanel::default(),
            rows: Vec::new(),
            error: None,
            mouse_drag: None,
            options: None,
            option_layouts: [
                "OptionsSubMultiplayer.res",
                "", // Game (NextClient-specific; drawn from GAME rows)
                "OptionsSubKeyboard.res",
                "OptionsSubMouse.res",
                "OptionsSubAudio.res",
                "OptionsSubVideo.res",
                "OptionsSubVoice.res",
                "OptionsSubMiscellaneous.res",
            ]
            .map(|name| {
                ResourceLayout::new(if name.is_empty() {
                    None
                } else {
                    resource(files, name).or_else(|| super::bundled_resource(name))
                })
            }),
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
            players: Vec::new(),
            loading: Default::default(),
            clipboard: String::new(),
            pointer: false,
        }
    }

    pub fn set_players(&mut self, players: Vec<(String, String, i16, i16)>) {
        self.players = players;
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
                {
                    let client = self.client.borrow();
                    self.options = Some((client.options_snapshot(), client.options_snapshot()));
                }
                self.selected_key = self
                    .key_rows
                    .iter()
                    .position(|(key, _)| key != "blank")
                    .unwrap_or(0);
                self.options_page(0);
            }
            Kind::Servers => {
                self.page = server_tab_index(self.client.borrow().get("ui_server_tab"));
                self.refresh();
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
        let empty = Default::default();
        let client = self.client.borrow();
        let result = match self.page {
            0 => self.browser.refresh_internet(),
            1 => self.browser.refresh(&client.favourites, false),
            3 => self.browser.refresh(&empty, true),
            _ => {
                self.browser.servers.clear();
                Ok(())
            }
        };
        if matches!(self.page, 0 | 3) {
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

    pub fn options_page(&mut self, page: usize) {
        self.page = page;
        self.detail = 0;
        self.scroll = 0;
        self.max_scroll = 0;
        self.combo = false;
        self.error = None;
        if page == PAGE_MULTIPLAYER {
            self.load_option_field("name");
        }
    }

    fn load_option_field(&mut self, key: &'static str) {
        self.option_field = key;
        let value = self.options.as_ref().unwrap().1.get(key).to_owned();
        self.replace(&value);
    }

    fn save_option_field(&mut self) {
        if self.page == PAGE_MULTIPLAYER && self.detail == 0 {
            let value = self.field.text().to_owned();
            self.set(self.option_field, &value);
        }
    }

    fn option(&self, id: usize) -> Option<&'static OptionRow> {
        controls(self.page, self.detail).get(id.checked_sub(CONTROLS)?)
    }

    fn set(&mut self, key: &str, value: &str) {
        let Some((_, draft)) = &mut self.options else {
            return;
        };
        self.error = draft.set(key, value).err().map(str::to_owned);
    }

    fn apply_options(&mut self) {
        self.save_option_field();
        if self.error.is_none()
            && let Some((before, draft)) = &mut self.options
            && !before.same_options(draft)
        {
            self.client.borrow_mut().apply_options(before, draft);
            *before = draft.options_snapshot();
        }
    }

    fn set_slider(&mut self, id: usize, fraction: f32) {
        if let Some(OptionRow(key, _, _, Control::Range(min, max, step))) = self.option(id) {
            let value =
                (min + ((max - min) * fraction.clamp(0.0, 1.0) / step).round() * step).min(*max);
            let value = if *key == "rate" {
                format!("{value:.0}")
            } else {
                format!("{value:.2}")
            };
            self.set(key, &value);
        }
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
            _ => {
                if let Some(OptionRow(key, _, _, Control::Range(min, max, step))) = self.option(id)
                {
                    let value = self.options.as_ref().unwrap().1.number(key);
                    self.set_slider(id, (value + step * direction - min) / (max - min));
                } else {
                    return false;
                }
            }
        }
        true
    }

    fn drag_control(&mut self, id: usize) {
        let Some(r) = self.targets.iter().find(|t| t.id == id).map(|t| t.clip) else {
            return;
        };
        if matches!(
            self.option(id),
            Some(OptionRow(_, _, _, Control::Range(..)))
        ) {
            self.set_slider(id, (self.point[0] - r.x - 6.0) / (r.w - 12.0).max(1.0));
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
        if self.binding.is_some() {
            if matches!(id, CANCEL | CLOSE) {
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
                        self.remember_server(address);
                        self.editing_favourite = false;
                        self.page = 1;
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
                OPTION_TABS..=OPTION_TAB_LAST => {
                    self.save_option_field();
                    if self.error.is_none() && self.page != id - OPTION_TABS {
                        self.options_page(id - OPTION_TABS);
                    }
                }
                OK | APPLY => {
                    self.apply_options();
                    if id == OK && self.error.is_none() {
                        self.close();
                    }
                }
                FIELD => self.save_option_field(),
                NAME | PASSWORD => {
                    self.save_option_field();
                    if self.error.is_none() {
                        self.load_option_field(if id == NAME { "name" } else { "_pw" });
                        self.input.focus = Some(FIELD);
                    }
                }
                CROSSHAIR | RADAR | ADVANCED => {
                    self.save_option_field();
                    if self.error.is_none() {
                        self.detail = id;
                    }
                }
                BACK => self.options_page(0),
                LOGO if !self.logos.is_empty() => {
                    let current = self.options.as_ref().unwrap().1.get("cl_logofile");
                    let next = self
                        .logos
                        .iter()
                        .position(|(name, _)| name == current)
                        .map_or(0, |index| (index + 1) % self.logos.len());
                    let name = self.logos[next].0.clone();
                    self.set("cl_logofile", &name);
                }
                DEFAULTS => self.options.as_mut().unwrap().1.reset_binds(),
                EDIT_KEY | ALTERNATE | CLEAR_KEY => {
                    if let Some((command, _)) = self.key_rows.get(self.selected_key)
                        && command != "blank"
                    {
                        if id == CLEAR_KEY {
                            self.options.as_mut().unwrap().1.unbind_command(command);
                        } else {
                            self.binding = Some((command.clone(), id == ALTERNATE));
                            self.input.focus = None;
                        }
                    }
                }
                MIC_TEST => self
                    .client
                    .borrow_mut()
                    .print("Microphone testing is unavailable."),
                id if self.page == PAGE_KEYBOARD
                    && (ALTERNATE_ROWS..OPTION_TABS).contains(&id) =>
                {
                    let line = id - ALTERNATE_ROWS;
                    if let Some((command, _)) = self.key_rows.get(line)
                        && command != "blank"
                    {
                        self.selected_key = line;
                        self.binding = Some((command.clone(), true));
                        self.input.focus = None;
                    }
                }
                ROWS..ALTERNATE_ROWS if self.page == PAGE_KEYBOARD => {
                    self.selected_key = id - ROWS
                }
                CONTROLS.. => {
                    if let Some(OptionRow(key, _, _, kind)) = self.option(id) {
                        let current = self.options.as_ref().unwrap().1.get(key);
                        match kind {
                            Control::Toggle => {
                                self.set(key, if current == "1" { "0" } else { "1" })
                            }
                            Control::Choice(values) => {
                                let next = values
                                    .iter()
                                    .position(|value| *value == current)
                                    .map_or(0, |index| (index + 1) % values.len());
                                self.set(key, values[next]);
                            }
                            Control::Range(..) => {}
                        }
                    }
                }
                _ => {}
            },
            Kind::Servers => match id {
                id if (TABS..TABS + SERVER_TABS.len()).contains(&id) => {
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
                        self.remember_server(address);
                        return Some(Action::Command(Effect::Connect(address)));
                    }
                }
                ROWS.. => self.selected = self.rows.get(id - ROWS).copied(),
                _ => {}
            },
            Kind::Create | Kind::Loading | Kind::Quit | Kind::Console | Kind::About
            | Kind::Players => {}
        }
        None
    }

    fn remember_server(&mut self, address: SocketAddr) {
        self.recent_servers.retain(|entry| *entry != address);
        self.recent_servers.insert(0, address);
        self.recent_servers.truncate(32);
    }

    fn history_servers(&self) -> Vec<SocketAddr> {
        self.recent_servers.clone()
    }

    fn bind(&mut self, key: &str) {
        if let Some((command, alternate)) = self.binding.take()
            && let Some((_, draft)) = &mut self.options
        {
            draft.rebind(key, &command, alternate);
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
                if self.binding.is_some() && amount != 0.0 {
                    self.bind(if amount > 0.0 { "WheelUp" } else { "WheelDown" });
                    return None;
                }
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
                        Some(id)
                            if id == SCROLL
                                || matches!(
                                    self.option(id),
                                    Some(OptionRow(_, _, _, Control::Range(..)))
                                ) =>
                        {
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
                    if let Some(id) = activated.filter(|id| !matches!(*id, FIELD | SCROLL)) {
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
            Kind::Options => [599.0, 466.0],
            Kind::Servers => {
                let frame = self.server_layout.bounds(
                    "CServerBrowserDialog",
                    reference,
                    rect(0.0, 0.0, 604.0, 384.0),
                );
                [frame.w, frame.h]
            }
            Kind::Create => [384.0, 300.0],
            Kind::Loading => {
                let frame = self.loading_layout.bounds(
                    "LoadingDialog",
                    reference,
                    rect(0.0, 0.0, 400.0, 120.0),
                );
                [frame.w.max(400.0), frame.h.max(120.0)]
            }
            Kind::Quit => [320.0, 125.0],
            Kind::About => [340.0, 135.0],
            Kind::Players => [420.0, 280.0],
        };
        let modal = self.editing_favourite || self.binding.is_some();
        let minimum = match kind {
            Kind::Console => [340.0, 190.0],
            Kind::Servers => [460.0, 260.0],
            Kind::Players => [360.0, 220.0],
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
            Kind::Servers => "Server Browser",
            Kind::Create => "Create Server",
            Kind::Loading => "Loading…",
            Kind::Quit => "Quit Game",
            Kind::About => "About RustClient",
            Kind::Players => "Current Players",
        };
        if matches!(kind, Kind::Loading | Kind::Quit) {
            widgets.fill(screen, [0, 0, 0, 105]);
        }
        let resize = matches!(kind, Kind::Console | Kind::Servers).then_some(RESIZE);
        let body = if matches!(kind, Kind::Options) {
            options::frame(
                &mut widgets,
                bounds,
                self.page,
                if modal { 0.0 } else { fade },
            )
        } else {
            widgets.frame(
                bounds,
                title,
                (DRAG, Some(CLOSE), resize),
                if modal { 0.0 } else { fade },
            )
        };
        let client = self.client.borrow();
        let settings = self.options.as_ref().map_or(&*client, |(_, draft)| draft);
        let mut field = None;
        let mut logo_draw = None;
        match kind {
            Kind::Console => {
                let well = rect(body.x, body.y, body.w, body.h - 32.0);
                widgets.list_panel(well);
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
                field = Some(rect(body.x, body.y + body.h - 26.0, body.w - 80.0, 24.0));
                widgets.button(
                    OK,
                    rect(body.x + body.w - 72.0, body.y + body.h - 26.0, 72.0, 24.0),
                    "Submit",
                    false,
                    "Run command",
                );
            }
            Kind::Options => {
                let content = body;
                let layout = &self.option_layouts[self.page];
                let x = content.x;
                let y = content.y;
                if self.page == PAGE_KEYBOARD {
                    self.max_scroll = keyboard(
                        &mut widgets,
                        rect(content.x, content.y, content.w, content.h - 36.0),
                        settings,
                        &self.key_rows,
                        self.scroll,
                        self.selected_key,
                    );
                    self.scroll = self.scroll.min(self.max_scroll);
                    let use_defaults = layout.bounds(
                        "UseDefaults",
                        content,
                        rect(content.x + 12.0, content.y + content.h - 30.0, 105.0, 24.0),
                    );
                    let clear = layout.bounds(
                        "ClearKeyButton",
                        content,
                        rect(content.x + 408.0, content.y + content.h - 30.0, 84.0, 24.0),
                    );
                    let edit = layout.bounds(
                        "ChangeKeyButton",
                        content,
                        rect(content.x + 310.0, content.y + content.h - 30.0, 84.0, 24.0),
                    );
                    widgets.button(DEFAULTS, use_defaults, "Use Defaults", false, "");
                    widgets.button(EDIT_KEY, edit, "Edit key", false, "");
                    widgets.button(CLEAR_KEY, clear, "Clear Key", false, "");
                }
                if self.page == PAGE_MULTIPLAYER && self.detail == 0 {
                    let name_label = layout.bounds(
                        "NameLabel",
                        content,
                        rect(content.x + 40.0, content.y + 28.0, 150.0, 24.0),
                    );
                    let name_entry = layout.bounds(
                        "NameEntry",
                        content,
                        rect(content.x + 40.0, content.y + 52.0, 196.0, 24.0),
                    );
                    widgets.label(name_label, "Player name", Role::Normal);
                    if self.option_field == "name" {
                        field = Some(name_entry);
                    } else {
                        widgets.text_entry(NAME, name_entry, "");
                        widgets.label(
                            rect(
                                name_entry.x + 5.0,
                                name_entry.y,
                                name_entry.w - 10.0,
                                name_entry.h,
                            ),
                            settings.get("name"),
                            Role::Normal,
                        );
                    }
                    let password_label = layout.bounds(
                        "PasswordLabel",
                        content,
                        rect(content.x + 282.0, content.y + 28.0, 150.0, 24.0),
                    );
                    let password_entry = layout.bounds(
                        "PasswordEntry",
                        content,
                        rect(content.x + 282.0, content.y + 52.0, 192.0, 24.0),
                    );
                    if password_entry.w > 0.0 {
                        widgets.label(password_label, "Admin/VIP password", Role::Normal);
                        if self.option_field == "_pw" {
                            field = Some(password_entry);
                        } else {
                            widgets.text_entry(PASSWORD, password_entry, "");
                            let hidden = "•".repeat(settings.get("_pw").chars().count());
                            widgets.label(
                                rect(
                                    password_entry.x + 5.0,
                                    password_entry.y,
                                    password_entry.w - 10.0,
                                    password_entry.h,
                                ),
                                &hidden,
                                Role::Normal,
                            );
                        }
                    }
                    let spray_label = layout.bounds(
                        "Label2",
                        content,
                        rect(content.x + 40.0, content.y + 94.0, 150.0, 24.0),
                    );
                    widgets.label(spray_label, "Spraypaint image", Role::Normal);
                    let preview_area = layout.bounds(
                        "LogoImage",
                        content,
                        rect(content.x + 40.0, content.y + 120.0, 64.0, 64.0),
                    );
                    widgets.inset(preview_area);
                    let name = settings.get("cl_logofile");
                    let color = settings.get("cl_logocolor");
                    let preview_key = format!("spray:{name}:{color}");
                    if self
                        .preview
                        .as_ref()
                        .is_none_or(|(key, _)| *key != preview_key)
                    {
                        self.preview = self
                            .logos
                            .iter()
                            .find(|(logo, _)| logo == name)
                            .and_then(|(_, path)| std::fs::read(path).ok())
                            .and_then(|bytes| logo(&bytes, color))
                            .map(|image| (preview_key, Arc::new(image)));
                    }
                    if let Some((key, image)) = &self.preview {
                        logo_draw = Some(Draw {
                            clip: preview_area,
                            paint: Paint::Image(preview_area, key.clone(), image.clone()),
                        });
                    }
                    let spray_list = layout.bounds(
                        "SpraypaintList",
                        content,
                        rect(content.x + 112.0, content.y + 120.0, 124.0, 24.0),
                    );
                    let spray_color = layout.bounds(
                        "SpraypaintColor",
                        content,
                        rect(content.x + 112.0, content.y + 160.0, 124.0, 24.0),
                    );
                    widgets.button(
                        LOGO,
                        spray_list,
                        &format!("{name}  ▾"),
                        false,
                        "Select next spray",
                    );
                    let advanced = layout.bounds(
                        "Advanced",
                        content,
                        rect(content.x + 40.0, content.y + 260.0, 120.0, 24.0),
                    );
                    widgets.button(ADVANCED, advanced, "Advanced...", false, "");
                    let crosshair = layout.bounds(
                        "CrosshairSettings",
                        content,
                        rect(content.x + 283.0, content.y + 118.0, 192.0, 24.0),
                    );
                    let radar = layout.bounds(
                        "HudRadar",
                        content,
                        rect(content.x + 283.0, content.y + 150.0, 192.0, 24.0),
                    );
                    widgets.button(CROSSHAIR, crosshair, "Crosshair settings...", false, "");
                    widgets.button(RADAR, radar, "HUD Radar...", false, "");
                    let note = layout.bounds(
                        "Label3",
                        content,
                        rect(content.x + 40.0, content.y + 188.0, 400.0, 40.0),
                    );
                    widgets.label(
                        note,
                        "Spraypaint images must be 256x256 and under 64KB.",
                        Role::Normal,
                    );
                    let _ = spray_color;
                }
                if self.detail != 0 {
                    let label = match self.detail {
                        CROSSHAIR => "Crosshair settings",
                        RADAR => "HUD Radar",
                        _ => "Advanced",
                    };
                    widgets.label(rect(x, y, 300.0, 24.0), label, Role::Title);
                    widgets.button(
                        BACK,
                        rect(x, content.y + content.h - 26.0, 90.0, 24.0),
                        "Back",
                        false,
                        "",
                    );
                }
                for (i, spec @ OptionRow(key, label, resource_name, kind)) in
                    controls(self.page, self.detail).iter().enumerate()
                {
                    let (fallback, inline) = match (self.page, self.detail, kind) {
                        (PAGE_MULTIPLAYER, 0, _) => (
                            layout.bounds(
                                "SpraypaintColor",
                                content,
                                rect(content.x + 112.0, content.y + 160.0, 124.0, 24.0),
                            ),
                            false,
                        ),
                        (PAGE_GAME, _, Control::Toggle) => {
                            if i == 0 {
                                widgets.label(
                                    rect(content.x + 24.0, content.y + 8.0, 280.0, 22.0),
                                    "Gameplay",
                                    Role::Title,
                                );
                            }
                            let top = content.y + 36.0 + i as f32 * 28.0;
                            (rect(content.x + 24.0, top, 360.0, 24.0), false)
                        }
                        (PAGE_GAME, _, _) => {
                            (rect(content.x + 24.0, content.y + 212.0, 360.0, 24.0), true)
                        }
                        (PAGE_MOUSE, _, Control::Toggle) => {
                            let top = content.y + 8.0 + i as f32 * 22.0;
                            options::caption(
                                &mut widgets,
                                rect(content.x + 166.0, top, 335.0, 22.0),
                                resource_name,
                                [160, 170, 149, 255],
                            );
                            (rect(content.x, top, 166.0, 22.0), false)
                        }
                        (PAGE_MOUSE, _, _) => {
                            (rect(content.x, content.y + 197.0, 328.0, 23.0), true)
                        }
                        (PAGE_MISC, _, Control::Choice(_)) => (
                            rect(content.x + [40.0, 249.0][i], content.y + 52.0, 160.0, 24.0),
                            true,
                        ),
                        (PAGE_MISC, _, _) => (
                            rect(content.x + 240.0, content.y + 96.0, 312.0, 24.0),
                            false,
                        ),
                        (PAGE_AUDIO, _, Control::Range(..)) => {
                            let n = controls(self.page, self.detail)
                                .iter()
                                .take(i)
                                .filter(|row| matches!(row.3, Control::Range(..)))
                                .count();
                            (rect(content.x, content.y + 28.0 + n as f32 * 64.0, 280.0, 24.0), true)
                        }
                        (PAGE_AUDIO, _, Control::Choice(_)) => {
                            (rect(content.x + 320.0, content.y + 52.0, 160.0, 24.0), true)
                        }
                        (PAGE_VOICE, _, Control::Toggle) => {
                            let n = controls(self.page, self.detail)
                                .iter()
                                .take(i)
                                .filter(|row| matches!(row.3, Control::Toggle))
                                .count();
                            (rect(content.x, content.y + 8.0 + n as f32 * 24.0, 280.0, 22.0), false)
                        }
                        (PAGE_VOICE, _, Control::Range(..)) => {
                            let n = controls(self.page, self.detail)
                                .iter()
                                .take(i)
                                .filter(|row| matches!(row.3, Control::Range(..)))
                                .count();
                            (rect(content.x, content.y + 72.0 + n as f32 * 56.0, 360.0, 24.0), true)
                        }
                        (PAGE_VIDEO, _, Control::Toggle) => {
                            let n = controls(self.page, self.detail)
                                .iter()
                                .take(i)
                                .filter(|row| matches!(row.3, Control::Toggle))
                                .count();
                            (
                                rect(content.x + 318.0, content.y + 10.0 + n as f32 * 22.0, 230.0, 22.0),
                                false,
                            )
                        }
                        (PAGE_VIDEO, _, Control::Choice(_)) => {
                            let n = controls(self.page, self.detail)
                                .iter()
                                .take(i)
                                .filter(|row| matches!(row.3, Control::Choice(_)))
                                .count();
                            (
                                rect(content.x + 8.0, content.y + 28.0 + n as f32 * 48.0, 200.0, 24.0),
                                true,
                            )
                        }
                        (PAGE_VIDEO, _, Control::Range(..)) => {
                            let n = controls(self.page, self.detail)
                                .iter()
                                .take(i)
                                .filter(|row| matches!(row.3, Control::Range(..)))
                                .count();
                            (
                                rect(content.x + 8.0, content.y + 188.0 + n as f32 * 48.0, 260.0, 23.0),
                                true,
                            )
                        }
                        (_, _, _) => (
                            rect(content.x + 158.0, content.y + 32.0 + i as f32 * 49.0, 294.0, 24.0),
                            false,
                        ),
                    };
                    let r = layout.bounds(resource_name, content, fallback);
                    if !inline
                        && !matches!(kind, Control::Toggle)
                        && !(self.page == PAGE_MULTIPLAYER && self.detail == 0)
                    {
                        widgets.label(
                            rect(
                                content.x + 3.0,
                                r.y,
                                (r.x - content.x - 9.0).max(0.0),
                                r.h.min(24.0),
                            ),
                            label,
                            Role::Normal,
                        );
                    }
                    draw_control(&mut widgets, CONTROLS + i, r, spec, settings, inline);
                    if self.page == PAGE_MOUSE && matches!(kind, Control::Range(..)) {
                        for (offset, label) in [(0.0, "0.20"), (228.0, "20.00")] {
                            options::caption(
                                &mut widgets,
                                rect(r.x + offset, r.y + 24.0, 45.0, 20.0),
                                label,
                                [164, 175, 166, 255],
                            );
                        }
                    }
                    if self.page == PAGE_VIDEO && matches!(kind, Control::Range(..)) {
                        let ends = if *key == "gamma" {
                            ("Low", "High")
                        } else {
                            ("Dark", "Light")
                        };
                        for (offset, label) in [(0.0, ends.0), (220.0, ends.1)] {
                            options::caption(
                                &mut widgets,
                                rect(r.x + offset, r.y + 24.0, 45.0, 20.0),
                                label,
                                [164, 175, 166, 255],
                            );
                        }
                    }
                }
                if self.page == PAGE_VIDEO {
                    options::caption(
                        &mut widgets,
                        rect(content.x + 8.0, content.y + content.h - 48.0, content.w - 16.0, 18.0),
                        "Note: changing video options will cause the game to exit and restart.",
                        [160, 170, 149, 255],
                    );
                }
                if self.page == PAGE_AUDIO {
                    options::caption(
                        &mut widgets,
                        rect(content.x + 8.0, content.y + content.h - 72.0, content.w - 20.0, 56.0),
                        "* MPEG Layer-3 playback supplied with the Miles Sound System.\n  Copyright © 1991-2001 by RAD Game Tools, Inc.",
                        [160, 170, 149, 255],
                    );
                }
                if self.page == PAGE_VOICE {
                    let r = layout.bounds(
                        "TestMicrophone",
                        content,
                        rect(content.x, content.y + 200.0, 156.0, 24.0),
                    );
                    widgets.button(MIC_TEST, r, "Test Microphone", false, "");
                    let meter =
                        layout.bounds("MicMeter", content, rect(r.x + 168.0, r.y + 4.0, 210.0, 16.0));
                    // Retail Miles mic meter: discrete green→yellow→red LED segments.
                    widgets.inset(meter);
                    let segs = 28;
                    for i in 0..segs {
                        let t = i as f32 / (segs - 1) as f32;
                        let color = if t < 0.45 {
                            [48, 170, 48, 255]
                        } else if t < 0.75 {
                            [210, 190, 48, 255]
                        } else {
                            [200, 48, 40, 255]
                        };
                        let x = meter.x + 3.0 + i as f32 * ((meter.w - 6.0) / segs as f32);
                        widgets.fill(rect(x, meter.y + 3.0, 4.0, meter.h - 6.0), color);
                    }
                    options::caption(
                        &mut widgets,
                        rect(content.x + 8.0, content.y + content.h - 48.0, 360.0, 36.0),
                        "* Uses Miles Sound System.\nCopyright © 1991-2001 by RAD Game Tools, Inc.",
                        [160, 170, 149, 255],
                    );
                }
                let dirty = self.options.as_ref().is_some_and(|(before, draft)| {
                    !before.same_options(draft)
                        || (self.page == PAGE_MULTIPLAYER
                            && self.detail == 0
                            && self.field.text() != draft.get(self.option_field))
                });
                // PropertyDialog footer: 72×24 buttons, 80px stride from right.
                let footer_y = bounds.y + bounds.h - 30.0;
                for (i, (id, label, enabled)) in [
                    (APPLY, "Apply", dirty),
                    (CANCEL, "Cancel", true),
                    (OK, "OK", true),
                ]
                .into_iter()
                .enumerate()
                {
                    widgets.button_enabled(
                        id,
                        rect(
                            bounds.x + bounds.w - 16.0 - 72.0 - i as f32 * 80.0,
                            footer_y,
                            72.0,
                            24.0,
                        ),
                        label,
                        false,
                        "",
                        enabled,
                    );
                }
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
                let area = widgets.property_sheet(tabs, TABS, SERVER_TABS, self.page);
                let mut addresses: Vec<_> = match self.page {
                    0 | 3 => self.browser.servers.keys().copied().collect(),
                    1 => settings.favourites.iter().copied().collect(),
                    2 => self.history_servers(),
                    _ => Vec::new(),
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
                    let message = match self.page {
                        0 if self.browser.refreshing() => "Querying master servers…",
                        0 => "No internet servers found. Try Refresh.",
                        1 => "No favourites. Use Add Server to save an address.",
                        2 => "No recent servers.",
                        _ if self.browser.refreshing() => "Searching the local network…",
                        _ => "No LAN servers found.",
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
                let y = body.y + body.h - 28.0;
                let action = if self.page == 1 {
                    (REMOVE, "Remove")
                } else {
                    (FAVOURITE, "Add to Favorites")
                };
                let mut x = body.x;
                for (id, label, width) in [
                    (REFRESH, "Refresh", 72.0),
                    (ADD, "Add a Server", 96.0),
                    (action.0, action.1, 110.0),
                ] {
                    widgets.button(id, rect(x, y, width, 24.0), label, false, "");
                    x += width + 6.0;
                }
                if self.browser.refreshing() {
                    widgets.label(
                        rect(x + 2.0, y, body.x + body.w - x - 88.0, 24.0),
                        "Refreshing…",
                        Role::Normal,
                    );
                }
                widgets.button(
                    OK,
                    rect(body.x + body.w - 72.0, y, 72.0, 24.0),
                    "Connect",
                    false,
                    "Connect to the selected server",
                );
                // Status sits above the footer buttons (DialogServerBrowser StatusLabel).
                let status_text = match self.page {
                    0 if self.browser.refreshing() => "Refreshing internet servers…",
                    0 => "Internet (cstrike masters)",
                    1 => "Favorite servers",
                    2 => "Recently joined servers",
                    _ => "Local area network",
                };
                widgets.label(
                    rect(body.x, y - 20.0, (body.w - 90.0).max(0.0), 18.0),
                    status_text,
                    Role::Normal,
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
                    "MapLabel",
                    content,
                    self.create_layout.bounds(
                        "Label1",
                        content,
                        rect(content.x + 18.0, content.y + 24.0, 42.0, 24.0),
                    ),
                );
                let selector = self.create_layout.bounds(
                    "MapList",
                    content,
                    rect(content.x + 64.0, content.y + 24.0, 194.0, 24.0),
                );
                widgets.label(caption, "Map", Role::Normal);
                let host = self.create_layout.bounds(
                    "ServerNameEdit",
                    content,
                    rect(content.x + 64.0, content.y + 58.0, 194.0, 24.0),
                );
                let host_label = self.create_layout.bounds(
                    "ServerNameLabel",
                    content,
                    rect(content.x + 8.0, content.y + 58.0, 54.0, 24.0),
                );
                if host.w > 0.0 {
                    widgets.label(host_label, "Name", Role::Normal);
                    widgets.text_entry(FIELD, host, "");
                    widgets.label(
                        rect(host.x + 5.0, host.y, host.w - 10.0, host.h),
                        "RustClient",
                        Role::Normal,
                    );
                }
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
                    concat!(
                        "RustClient ",
                        env!("CARGO_PKG_VERSION"),
                        " ",
                        env!("RUSTCLIENT_REVISION")
                    ),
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
            Kind::Players => {
                let list = rect(body.x + 8.0, body.y + 8.0, body.w - 16.0, body.h - 44.0);
                widgets.inset(list);
                let row = 20.0;
                widgets.label(
                    rect(list.x + 8.0, list.y + 4.0, 160.0, row),
                    "Name",
                    Role::Title,
                );
                widgets.label(
                    rect(list.x + 176.0, list.y + 4.0, 80.0, row),
                    "Team",
                    Role::Title,
                );
                widgets.label(
                    rect(list.x + 264.0, list.y + 4.0, 48.0, row),
                    "K",
                    Role::Title,
                );
                widgets.label(
                    rect(list.x + 312.0, list.y + 4.0, 48.0, row),
                    "D",
                    Role::Title,
                );
                if self.players.is_empty() {
                    widgets.label(
                        rect(list.x + 8.0, list.y + 28.0, list.w - 16.0, row),
                        "No players to display.",
                        Role::Normal,
                    );
                } else {
                    let visible = ((list.h - 56.0) / row).max(1.0) as usize;
                    for (index, (name, team, frags, deaths)) in
                        self.players.iter().enumerate().take(visible)
                    {
                        let y = list.y + 28.0 + index as f32 * row;
                        widgets.label(
                            rect(list.x + 8.0, y, 160.0, row),
                            name,
                            Role::Normal,
                        );
                        widgets.label(
                            rect(list.x + 176.0, y, 80.0, row),
                            team,
                            Role::Normal,
                        );
                        widgets.label(
                            rect(list.x + 264.0, y, 48.0, row),
                            &frags.to_string(),
                            Role::Normal,
                        );
                        widgets.label(
                            rect(list.x + 312.0, y, 48.0, row),
                            &deaths.to_string(),
                            Role::Normal,
                        );
                    }
                }
                widgets.label(
                    rect(list.x + 8.0, list.y + list.h - 24.0, list.w - 16.0, row),
                    "Player muting is unavailable.",
                    Role::Normal,
                );
                footer(
                    &mut widgets,
                    rect(body.x, body.y + body.h - 28.0, body.w, 28.0),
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
            let area = widgets.frame(window, title, (DRAG, Some(CLOSE), None), fade);
            widgets
                .targets
                .retain(|target| !matches!(target.id, DRAG | RESIZE));
            if self.editing_favourite {
                widgets.message_box(area, "IP address and optional port", OK, CANCEL, "Add");
                field = Some(rect(area.x + 4.0, area.y + 38.0, area.w - 8.0, 25.0));
            } else {
                widgets.label(
                    rect(area.x, area.y, area.w, 28.0),
                    "Press the new key or mouse button.",
                    Role::Normal,
                );
                footer(&mut widgets, area, &[(CANCEL, "Cancel", true)]);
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

        let (regular, title) = (self.font(Role::Normal), self.font(Role::Title));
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
                    if matches!(kind, Kind::Options) && self.option_field == "_pw" {
                        "*".repeat(self.field.text().len())
                    } else {
                        self.field.text().into()
                    },
                    face,
                    color,
                    Align::Left,
                    edit,
                    None,
                ),
            });
        }
        out.extend(logo_draw);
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
    ui.list_panel(area);
    let scroll = 17.0;
    let widths = [0.34, 0.20, 0.14, 0.10, 0.22].map(|width| width * (area.w - scroll));
    let mut x = area.x;
    for (i, (title, width)) in ["Game", "Map", "Players", "Latency", "Address"]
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
        let selected_row = selected == Some(*address);
        ui.list_row(
            ROWS + index,
            rect(area.x + 1.0, y, area.w - scroll - 1.0, row),
            selected_row,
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
            // Selected rows keep OffWhite/White text over Orange.
            if selected_row {
                ui.paints.push(WidgetPaint::Text(
                    rect(x + 4.0, y, width - 8.0, row),
                    label.clone(),
                    [255, 255, 255, 255],
                    Align::Left,
                    Role::Normal,
                ));
            } else {
                ui.label(rect(x + 4.0, y, width - 8.0, row), label, Role::Normal);
            }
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
        click(&mut ui, OPTION_TABS + PAGE_VIDEO);
        // Wait for vertical sync is the 2nd checkbox on the Video page.
        click(&mut ui, CONTROLS + 6);
        assert_eq!(client.borrow().get("vsync"), "1");
        click(&mut ui, APPLY);
        assert_eq!(client.borrow().get("vsync"), "0");
        assert!(matches!(ui.kind, Some(Kind::Options)));
        click(&mut ui, CONTROLS + 6);
        click(&mut ui, CANCEL);
        assert_eq!(client.borrow().get("vsync"), "0");

        ui.open(Kind::Options);
        click(&mut ui, CROSSHAIR);
        click(&mut ui, CONTROLS + 1);
        click(&mut ui, OPTION_TABS + PAGE_KEYBOARD);
        click(&mut ui, EDIT_KEY);
        assert!(ui.binding_key());
        ui.bind("KeyH");
        assert_eq!(client.borrow().binding("KeyH"), None);
        click(&mut ui, OK);
        assert_eq!(client.borrow().get("crosshair_color"), "250 50 50");
        assert_eq!(client.borrow().binding("KeyH"), Some("+forward"));
        assert_eq!(client.borrow().binding("KeyW"), None);

        ui.open(Kind::Options);
        click(&mut ui, OPTION_TABS + PAGE_KEYBOARD);
        // Retail has no Edit alternate button — click the ALTERNATE column cell.
        let alternate = ALTERNATE_ROWS + ui.selected_key;
        click(&mut ui, alternate);
        ui.bind("ArrowUp");
        click(&mut ui, APPLY);
        assert_eq!(
            client.borrow().keys_for("+forward").collect::<Vec<_>>(),
            ["keyh", "arrowup"],
        );

        ui.open(Kind::Loading);
        assert!(matches!(
            click(&mut ui, CANCEL),
            Some(Action::CancelLoading)
        ));
        assert!(ui.kind.is_none());

        ui.open(Kind::Servers);
        assert_eq!(ui.page, 0);
        click(&mut ui, ADD);
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let favourite = socket.local_addr().unwrap();
        ui.replace(&favourite.to_string());
        click(&mut ui, OK);
        assert!(
            matches!(click(&mut ui, OK), Some(Action::Command(Effect::Connect(address))) if address == favourite)
        );

        client.borrow_mut().set("ui_server_tab", "LAN").unwrap();
        ui.open(Kind::Servers);
        assert_eq!(ui.page, 3);
        client.borrow_mut().set("ui_server_tab", "Favorites").unwrap();
        ui.open(Kind::Servers);
        assert_eq!(ui.page, 1);
    }

    #[test]
    fn server_browser_opens_on_the_saved_initial_tab() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let client = Client::default();
        client.borrow_mut().set("ui_server_tab", "LAN").unwrap();
        let mut ui = Utility::new(&files, client);
        ui.open(Kind::Servers);
        assert_eq!(ui.page, 3);
    }
}
