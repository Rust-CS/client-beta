use crate::binds;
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
    regions,
    server_browser::Browser,
    server_icons::{self, Icon},
    settings::{BINDS, Client, Effect, Settings},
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
const SERVER_TABS: &[&str] = &[
    "Internet",
    "Favorites",
    "History",
    "Spectate",
    "Lan",
    "Friends",
];
const SERVER_PAGE_INTERNET: usize = 0;
const SERVER_PAGE_FAVORITES: usize = 1;
const SERVER_PAGE_HISTORY: usize = 2;
const SERVER_PAGE_SPECTATE: usize = 3;
const SERVER_PAGE_LAN: usize = 4;
const SERVER_PAGE_FRIENDS: usize = 5;
const CREATE_TABS: &[&str] = &["Server", "Game"];
const CREATE_PAGE_GAME: usize = 1;
const HEADERS: usize = 30;
const SERVER_COLUMNS: usize = 10;
/// Drag handle on the right edge of column `id - GRIPS`.
const GRIPS: usize = 70;
const GRIP_LAST: usize = GRIPS + SERVER_COLUMNS - 1;
/// Right-click menu of a server row, in `SERVER_MENU_LABELS` order.
const SERVER_MENU: usize = 90;
const SERVER_MENU_LAST: usize = SERVER_MENU + 3;
/// Last row of the header's right-click menu.
const COLUMNS_RESET: usize = SERVER_MENU_LAST + 1;
const DOUBLE_CLICK: Duration = Duration::from_millis(500);
/// Rows of the header's right-click menu.
const COLUMN_ITEMS: usize = 80;
const COLUMN_ITEM_LAST: usize = COLUMN_ITEMS + SERVER_COLUMNS - 1;
const HEADER_LAST: usize = HEADERS + SERVER_COLUMNS - 1;
const CHOICES: usize = 40;
const ROWS: usize = 100;
const FILTERS: usize = 12;
const QUICK: usize = 13;
const LATENCY_COMBO: usize = 14;
const ANTICHEAT_COMBO: usize = 15;
const CHECK_FULL: usize = 50;
const CHECK_USERS: usize = 51;
const CHECK_PASS: usize = 52;
const CHECK_STEAM: usize = 53;
/// Bright associate / selected label (ClassicPlus PropertySheet gold).
const CREATE_GOLD: [u8; 4] = [196, 181, 80, 255];
const TYPE_AHEAD_PAUSE: Duration = Duration::from_secs(2);
const LATENCY_OPTIONS: &[&str] = &["<All>", "< 50", "< 100", "< 150", "< 250", "< 350", "< 600"];

fn button_width(label: &str) -> f32 {
    (label.chars().count() as f32 * 9.4 + 20.0).max(75.0)
}

/// An exact name wins, then the first prefix, then the first substring.
fn find_map(maps: &[String], query: &str) -> Option<usize> {
    if query.is_empty() {
        return None;
    }
    let query = query.to_ascii_lowercase();
    let find = |matches: fn(&str, &str) -> bool| {
        maps.iter()
            .position(|map| matches(&map.to_ascii_lowercase(), &query))
    };
    find(|map, query| map == query)
        .or_else(|| find(|map, query| map.starts_with(query)))
        .or_else(|| find(|map, query| map.contains(query)))
}

mod game_info;
use game_info::GameInfo;
mod password;
use password::PasswordPrompt;
mod masters;
use masters::Masters;
mod add_server;
use add_server::{AddServer, Intent};
mod options;
use options::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayInfo {
    /// Stored value for `vid_display` (`"0"`, `"1"`, ...).
    pub id: String,
    /// Human-readable label shown in the Display combo box.
    pub label: String,
    /// Deduplicated, sorted `(width, height)` modes supported by this display.
    pub modes: Vec<(u32, u32)>,
}

fn default_video_modes() -> Vec<(String, String)> {
    const FALLBACK: &[&str] = &[
        "auto",
        "800x600",
        "1024x768",
        "1280x720",
        "1280x1024",
        "1366x768",
        "1440x900",
        "1600x900",
        "1680x1050",
        "1920x1080",
        "2560x1440",
    ];
    FALLBACK
        .iter()
        .map(|mode| {
            let label = if *mode == "auto" {
                "auto".into()
            } else {
                mode.replace('x', " x ")
            };
            (label, (*mode).to_owned())
        })
        .collect()
}

fn filter_video_modes(modes: &[(u32, u32)], aspect: &str) -> Vec<(String, String)> {
    let filtered: Vec<(u32, u32)> = modes
        .iter()
        .copied()
        .filter(|&(w, h)| {
            let ratio = (w as f32) / (h.max(1) as f32);
            match aspect {
                "16:9" => ratio > 1.67 && ratio <= 2.05,
                "16:10" => ratio > 1.45 && ratio <= 1.67,
                "21:9" => ratio > 2.05,
                _ => ratio <= 1.45,
            }
        })
        .collect();
    let chosen = if filtered.is_empty() {
        modes
    } else {
        &filtered
    };
    let mut out = Vec::with_capacity(chosen.len() + 1);
    out.push(("auto".into(), "auto".into()));
    for &(w, h) in chosen {
        out.push((format!("{w} x {h}"), format!("{w}x{h}")));
    }
    out
}

pub(super) fn options_tab(value: &str) -> Option<usize> {
    match value.to_ascii_lowercase().as_str() {
        "controls" => Some(PAGE_KEYBOARD),
        "network" => Some(PAGE_NETWORK),
        "game" | "hud" => Some(PAGE_GAME),
        "crosshair" => Some(PREVIEW_CROSSHAIR),
        "language" => Some(PAGE_OTHER),
        "windows" => Some(PAGES.len()),
        "discord" => Some(PAGES.len() + 1),
        "startup" => Some(PAGES.len() + 2),
        "configs" => Some(PAGES.len() + 3),
        "advanced" => Some(PREVIEW_ADVANCED),
        value => value
            .parse::<usize>()
            .ok()
            .filter(|&index| index < PAGES.len())
            .or_else(|| {
                PAGES
                    .iter()
                    .position(|label| label.eq_ignore_ascii_case(value))
            }),
    }
}

fn server_tab_index(value: &str) -> usize {
    SERVER_TABS
        .iter()
        .position(|label| label.eq_ignore_ascii_case(value))
        .or_else(|| {
            // Older configs used "LAN".
            (value.eq_ignore_ascii_case("LAN")).then_some(SERVER_PAGE_LAN)
        })
        .unwrap_or(SERVER_PAGE_FAVORITES)
}

/// Widths, visibility and order of the server list's columns, kept in
/// `ui_server_columns` and `ui_server_column_order`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Columns {
    widths: [f32; SERVER_COLUMNS],
    hidden: [bool; SERVER_COLUMNS],
    /// Columns from left to right, hidden ones included.
    order: [usize; SERVER_COLUMNS],
}

/// A column header under the pressed mouse button.
#[derive(Clone, Copy)]
struct Moving {
    column: usize,
    /// Pointer x when it was pressed.
    from: f32,
    /// Moved far enough not to be a click, which sorts.
    dragged: bool,
}

/// Pointer travel that turns a click on a header into a drag.
const MOVE_THRESHOLD: f32 = 5.0;

const NAME_COLUMN: usize = 4;
const REGION_COLUMN: usize = 9;
const NAME_MIN: f32 = 80.0;
const DEFAULT_ORDER: [usize; SERVER_COLUMNS] = [0, 1, 2, REGION_COLUMN, 3, 4, 5, 6, 7, 8];
const COLUMN_NAMES: [i18n::Key; SERVER_COLUMNS] = [
    i18n::Key::ServersPassword,
    i18n::Key::ServersBots,
    i18n::Key::ServersSecure,
    i18n::Key::ServersPlayers,
    i18n::Key::ServersServers,
    i18n::Key::ServersGame,
    i18n::Key::ServersMap,
    i18n::Key::ServersLatency,
    i18n::Key::ServersIpAddress,
    i18n::Key::ServersRegion,
];

impl Default for Columns {
    fn default() -> Self {
        let mut hidden = [false; SERVER_COLUMNS];
        hidden[8] = true;
        Self {
            widths: [20.0, 28.0, 32.0, 55.0, 0.0, 112.0, 90.0, 56.0, 130.0, 24.0],
            hidden,
            order: DEFAULT_ORDER,
        }
    }
}

impl Columns {
    /// Comma-separated widths, where a negative one is hidden, and the columns
    /// from left to right.
    fn parse(widths: &str, order: &str) -> Self {
        let mut columns = Self::default();
        let mut listed = Vec::new();
        for column in order.split(',').filter_map(|part| part.parse().ok()) {
            if column < SERVER_COLUMNS && !listed.contains(&column) {
                listed.push(column);
            }
        }
        // A column the setting does not know yet goes where it is by default.
        for (slot, column) in DEFAULT_ORDER.into_iter().enumerate() {
            if !listed.contains(&column) {
                listed.insert(slot.min(listed.len()), column);
            }
        }
        columns.order.copy_from_slice(&listed);
        for (index, part) in widths.split(',').take(SERVER_COLUMNS).enumerate() {
            let Ok(width) = part.parse::<i32>() else {
                continue;
            };
            if index == NAME_COLUMN {
                continue;
            }
            columns.hidden[index] = width < 0;
            // Icon columns keep their size.
            if !Self::icon(index) {
                columns.widths[index] = width.unsigned_abs().clamp(20, 600) as f32;
            }
        }
        columns
    }

    fn encode_order(&self) -> String {
        self.order.map(|column| column.to_string()).join(",")
    }

    fn encode(&self) -> String {
        let parts: Vec<_> = (0..SERVER_COLUMNS)
            .map(|index| {
                let sign = if self.hidden[index] { "-" } else { "" };
                format!("{sign}{}", self.widths[index] as u32)
            })
            .collect();
        parts.join(",")
    }

    /// On-screen widths for a header of `total`; the name column takes the rest.
    fn layout(&self, total: f32) -> [f32; SERVER_COLUMNS] {
        let mut widths = self.widths;
        for (index, width) in widths.iter_mut().enumerate() {
            if self.hidden[index] {
                *width = 0.0;
            }
        }
        widths[NAME_COLUMN] = 0.0;
        widths[NAME_COLUMN] = (total - widths.iter().sum::<f32>()).max(NAME_MIN);
        widths
    }

    /// Headed by an icon and not resizable.
    const fn icon(column: usize) -> bool {
        column <= 2 || column == REGION_COLUMN
    }

    /// Visible columns from left to right.
    fn shown(&self) -> impl Iterator<Item = usize> {
        self.order
            .into_iter()
            .filter(|&column| !self.hidden[column])
    }

    /// Left edge and width of every column, by column; hidden ones are empty.
    fn cells(&self, total: f32) -> [(f32, f32); SERVER_COLUMNS] {
        let widths = self.layout(total);
        let mut cells = [(0.0, 0.0); SERVER_COLUMNS];
        let mut x = 0.0;
        for column in self.order {
            cells[column] = (x, widths[column]);
            x += widths[column];
        }
        cells
    }

    /// Whether `column` stands to the left of the name, which takes the rest.
    fn before_name(&self, column: usize) -> bool {
        self.order
            .iter()
            .find(|&&other| other == column || other == NAME_COLUMN)
            .is_some_and(|&first| first == column && column != NAME_COLUMN)
    }

    /// The nearest column to the right that can change its width.
    fn next(&self, column: usize) -> Option<usize> {
        self.shown()
            .skip_while(|&other| other != column)
            .skip(1)
            .find(|&other| !Self::icon(other))
    }

    fn resizable(&self, column: usize) -> bool {
        !self.hidden[column]
            && !Self::icon(column)
            && (self.before_name(column) || self.next(column).is_some())
    }

    /// The gap between visible columns nearest to `x`: 0 is before the first.
    fn slot(&self, x: f32, total: f32) -> usize {
        let cells = self.cells(total);
        self.shown()
            .filter(|&column| cells[column].0 + cells[column].1 * 0.5 < x)
            .count()
    }

    /// These columns with `column` moved to a gap from `slot`.
    fn moved(&self, column: usize, slot: usize) -> Self {
        let shown: Vec<_> = self.shown().collect();
        let mut order: Vec<_> = self.order.into();
        order.retain(|&other| other != column);
        let place = |other| order.iter().position(|&o| o == other);
        // Next to a visible neighbour, so hidden columns in between stay put.
        let at = match shown[slot.min(shown.len())..]
            .iter()
            .find(|&&other| other != column)
        {
            Some(&right) => place(right),
            None => shown
                .iter()
                .rev()
                .find(|&&other| other != column)
                .and_then(|&left| place(left))
                .map(|left| left + 1),
        };
        order.insert(at.unwrap_or(0), column);
        let mut result = *self;
        result.order.copy_from_slice(&order);
        result
    }

    /// These columns after the right edge of `column` is dragged by `delta`.
    fn dragged(&self, column: usize, delta: f32, total: f32) -> Self {
        let mut result = *self;
        let spare = self.layout(total)[NAME_COLUMN] - NAME_MIN;
        let min = 20.0;
        if self.before_name(column) {
            let high = (self.widths[column] + spare).max(min);
            result.widths[column] = (self.widths[column] + delta).clamp(min, high);
            return result;
        }
        let Some(next) = self.next(column) else {
            return result;
        };
        if column == NAME_COLUMN {
            let high = (self.widths[next] + spare).max(min);
            result.widths[next] = (self.widths[next] - delta).clamp(min, high);
        } else {
            // Two fixed neighbours trade width, so the edge follows the pointer.
            let low = (min - self.widths[column]).min(0.0);
            let high = (self.widths[next] - min).max(0.0);
            let delta = delta.clamp(low, high);
            result.widths[column] += delta;
            result.widths[next] -= delta;
        }
        result
    }
}

#[derive(Clone)]
struct ServerFilters {
    open: bool,
    map: String,
    latency: usize,
    anticheat: usize,
    not_full: bool,
    has_users: bool,
    no_password: bool,
    steam_account: bool,
}

impl Default for ServerFilters {
    fn default() -> Self {
        Self {
            open: false,
            map: String::new(),
            latency: 0,
            anticheat: 0,
            not_full: false,
            has_users: false,
            no_password: false,
            steam_account: false,
        }
    }
}

impl ServerFilters {
    fn summary(&self, catalog: &i18n::Catalog) -> String {
        let mut parts = vec!["Counter-Strike".to_string()];
        if self.not_full {
            parts.push(catalog.t(i18n::Key::ServersIsNotFull).into());
        }
        if self.has_users {
            parts.push(catalog.t(i18n::Key::ServersIsNotEmpty).into());
        }
        if self.no_password {
            parts.push(catalog.t(i18n::Key::ServersIsNotPasswordProtected).into());
        }
        if self.steam_account {
            parts.push(catalog.t(i18n::Key::ServersHasSteamAccount).into());
        }
        if self.anticheat == 1 {
            parts.push(catalog.t(i18n::Key::ServersSecure).into());
        } else if self.anticheat == 2 {
            parts.push(catalog.t(i18n::Key::ServersNotSecure).into());
        }
        if self.latency > 0 {
            parts.push(i18n::tr!(
                catalog,
                i18n::Key::ServersLatencyFilter,
                value = LATENCY_OPTIONS[self.latency]
            ));
        }
        if !self.map.is_empty() {
            parts.push(i18n::tr!(
                catalog,
                i18n::Key::ServersMapFilter,
                map = self.map
            ));
        }
        format!("{};", parts.join("; "))
    }

    fn accepts(&self, info: &crate::server_browser::Info, latency: u128) -> bool {
        if self.not_full && info.players >= info.capacity {
            return false;
        }
        if self.has_users && info.players == 0 {
            return false;
        }
        if self.no_password && info.password {
            return false;
        }
        // Steam account association is not available from A2S alone.
        if self.steam_account {
            // Keep the row; we cannot prove association either way.
        }
        if self.anticheat == 1 && !info.vac {
            return false;
        }
        if self.anticheat == 2 && info.vac {
            return false;
        }
        if self.latency > 0 {
            let limit = match self.latency {
                1 => 50,
                2 => 100,
                3 => 150,
                4 => 250,
                5 => 350,
                6 => 600,
                _ => u128::MAX,
            };
            if latency >= limit {
                return false;
            }
        }
        if !self.map.is_empty()
            && !info
                .map
                .to_ascii_lowercase()
                .contains(&self.map.to_ascii_lowercase())
        {
            return false;
        }
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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
    pub const COUNT: usize = 8;

    pub const fn index(self) -> usize {
        match self {
            Self::Console => 0,
            Self::Options => 1,
            Self::Servers => 2,
            Self::Create => 3,
            Self::Loading => 4,
            Self::Quit => 5,
            Self::About => 6,
            Self::Players => 7,
        }
    }

    pub const fn is_modal(self) -> bool {
        matches!(self, Self::Loading | Self::Quit)
    }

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

    pub fn key(self) -> &'static str {
        match self {
            Self::Console => "console",
            Self::Options => "options",
            Self::Servers => "servers",
            Self::Create => "create",
            Self::Loading => "loading",
            Self::Quit => "quit",
            Self::About => "about",
            Self::Players => "players",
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

/// A key combination being recorded: the last key pressed is the trigger.
struct Capture {
    command: String,
    /// The chord being changed; `None` adds one.
    replace: Option<String>,
    keys: Vec<String>,
}

/// Per-window UI state isolated for each open `Kind`.
struct WindowSlot {
    frame: Frame,
    input: Input,
    targets: Vec<Target>,
    scroll: usize,
    max_scroll: usize,
    page: usize,
    field: TextEntry,
    field_bounds: Option<Rect>,
    mouse_drag: Option<usize>,
    error: Option<String>,
    hover: (Option<usize>, Instant),
    last: Instant,
    caret: Instant,
    bounds: Rect,
    overlay_bounds: Vec<Rect>,
}

impl WindowSlot {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            frame: Frame::default(),
            input: Input::default(),
            targets: Vec::new(),
            scroll: 0,
            max_scroll: 0,
            page: 0,
            field: TextEntry::new(512),
            field_bounds: None,
            mouse_drag: None,
            error: None,
            hover: (None, now),
            last: now,
            caret: now,
            bounds: rect(0.0, 0.0, 0.0, 0.0),
            overlay_bounds: Vec::new(),
        }
    }
}

pub struct Utility {
    pub kind: Option<Kind>,
    /// Open windows ordered from bottom to top; the last element is active.
    z_order: Vec<Kind>,
    /// When true, non-modal windows stay open in `z_order` but are hidden.
    hidden: bool,
    /// Stored per-window slots for background open windows (all except `self.kind`).
    slots: [Option<WindowSlot>; Kind::COUNT],
    pub client: Client,
    theme: Theme,
    fonts: Fonts,
    frame: Frame,
    input: Input,
    targets: Vec<Target>,
    bounds: Rect,
    overlay_bounds: Vec<Rect>,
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
    binding: Option<Capture>,
    selected_chord: Option<String>,
    /// Row and chord behind each key plate of the last paint.
    chips: Vec<(usize, String)>,
    bind_note: Option<String>,
    search: String,
    key_rows: Vec<(String, String)>,
    selected_key: usize,
    option_field: &'static str,
    logos: Vec<(String, PathBuf)>,
    preview: Option<(String, Arc<Tga>)>,
    /// Open Options dropdown (`LOGO`, `LOGO_COLOR`, …) or Advanced combo id.
    option_combo: Option<usize>,
    /// Highlighted row while an Options dropdown is open.
    armed_option: Option<usize>,
    advanced: Option<Advanced>,
    /// Confirm dialog for Keyboard → Use Defaults.
    keyboard_defaults: bool,
    keyboard_defaults_offset: [f32; 2],
    keyboard_defaults_grab: Option<([f32; 2], [f32; 2])>,
    /// Cached monitor modes for the Video tab (`"1920 x 1080"` labels).
    video_modes: Vec<(String, String)>,
    /// Available displays reported by the windowing system.
    displays: Vec<DisplayInfo>,
    /// Cached microphone input devices for the Voice tab (`(label, device_name)`).
    voice_devices: Vec<(String, String)>,
    output_devices: Vec<(String, String)>,
    /// Active subcategory on the Options -> Other tab.
    other_cat: usize,
    game_cat: usize,
    /// Audio shows its devices; otherwise the mixer.
    audio_devices: bool,
    hud_preview: Option<crate::hud_preview::Preview>,
    hud_preview_map: usize,
    hud_preview_position: usize,
    files: GameFiles,
    /// Available `.cfg` files in the config directory (Options -> Other -> Configs).
    other_configs: Vec<String>,
    /// Selected config index on the Options -> Other -> Configs panel.
    other_cfg_selected: Option<usize>,
    /// Selected server index inside the selected config's ServerConnect autoexec list.
    other_cfg_srv_selected: Option<usize>,
    /// Right-clicked server IP info popup on Options -> Other -> Configs.
    other_cfg_srv_info: Option<SocketAddr>,
    /// Capturing a key/chord for Options -> Other -> Configs -> On Keybind.
    other_cfg_capturing: Option<Vec<String>>,
    /// Pending keybind conflict: `(cfg_name, key, existing_command)`.
    other_cfg_conflict: Option<(String, String, String)>,
    /// Short status message after loading/refreshing configs.
    other_cfg_status: Option<String>,
    /// Whether the Options → Voice live microphone loopback test is active.
    mic_testing: bool,

    add_server: Option<AddServer>,
    combo: bool,
    /// Map type-ahead on Create Server, and when its last key arrived.
    typed: String,
    typed_at: Instant,
    /// Highlighted row of the open map list.
    armed_map: Option<usize>,
    browser: Browser,
    recent_servers: Vec<SocketAddr>,
    selected: Option<SocketAddr>,
    sort: ListPanel,
    rows: Vec<SocketAddr>,
    /// The whole filtered and sorted server list; `rows` is its visible part.
    listed: Vec<SocketAddr>,
    filters: ServerFilters,
    columns: Columns,
    /// Header strip of the server list, as last painted.
    header: Rect,
    /// Pointer x and columns when a header edge was grabbed.
    grabbed: (f32, Columns),
    moving: Option<Moving>,
    column_menu: Option<[f32; 2]>,
    server_menu: Option<([f32; 2], SocketAddr)>,
    game_info: Option<GameInfo>,
    game_info_owner: Option<Kind>,
    masters: Option<Masters>,
    last_click: Option<(SocketAddr, Instant)>,
    /// Open filter dropdown: 0 = none, 1 = latency, 2 = anticheat.
    filter_combo: u8,
    error: Option<String>,
    mouse_drag: Option<usize>,
    options: Option<(Settings, Settings)>,
    #[allow(dead_code)]
    option_layouts: [ResourceLayout; 6],
    #[allow(dead_code)] // DialogServerBrowser.res; kept for future layout tuning.
    server_layout: ResourceLayout,
    create_layout: ResourceLayout,
    loading_layout: ResourceLayout,
    loading_dual_layout: ResourceLayout,
    loading_error_layout: ResourceLayout,
    loading_vac_layout: ResourceLayout,
    maps: Vec<String>,
    /// 0 = `< Random Map >`, 1.. = `maps[index - 1]`.
    map_index: usize,
    title_icon: Option<Arc<Tga>>,
    vac_icon: Option<Arc<Tga>>,
    /// Score id, name, team, frags, deaths, muted.
    players: Vec<(u8, String, String, i16, i16, bool)>,
    pub loading: crate::live::Loading,
    clipboard: String,
    /// Kept alive: X11 and Wayland serve a copy from the process that made it.
    system_clipboard: Option<arboard::Clipboard>,
    pointer: bool,
    console_well: Rect,
    console_lines: Vec<String>,
    console_sel: Option<((usize, usize), (usize, usize))>,
    console_selecting: bool,
}

impl Utility {
    pub fn new(files: &GameFiles, client: Client) -> Self {
        // GameUI uses TrackerScheme / ClassicPlus. Never load cstrike ClientScheme —
        // that orange HUD scheme pollutes dialog colors.
        let theme = Theme(super::gameui_scheme(files));
        let fonts = Fonts::custom(files, &theme.0);
        let key_rows = {
            let settings = client.borrow();
            let catalog = settings.i18n.active();
            let language = crate::localization::load_game_tokens(files, catalog);
            actions(files, &language, catalog)
        };
        let maps = files.installed_maps();
        let hud_preview_map = maps.iter().position(|map| map == "de_dust2").unwrap_or(0);
        Self {
            kind: None,
            z_order: Vec::new(),
            hidden: false,
            slots: std::array::from_fn(|_| None),
            client,
            theme,
            fonts,
            frame: Frame::default(),
            input: Input::default(),
            targets: Vec::new(),
            bounds: rect(0.0, 0.0, 0.0, 0.0),
            overlay_bounds: Vec::new(),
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
            selected_chord: None,
            chips: Vec::new(),
            bind_note: None,
            search: String::new(),
            key_rows,
            selected_key: 0,
            option_field: "name",
            logos: files.spray_logos(),
            preview: None,
            option_combo: None,
            armed_option: None,
            advanced: None,
            keyboard_defaults: false,
            keyboard_defaults_offset: [0.0; 2],
            keyboard_defaults_grab: None,
            video_modes: default_video_modes(),
            displays: Vec::new(),
            voice_devices: Vec::new(),
            output_devices: Vec::new(),
            other_cat: OTHER_CAT_DISCORD,
            game_cat: game::HUD,
            audio_devices: false,
            hud_preview: None,
            hud_preview_map,
            hud_preview_position: 0,
            files: files.clone(),
            other_configs: Vec::new(),
            other_cfg_selected: None,
            other_cfg_srv_selected: None,
            other_cfg_srv_info: None,
            other_cfg_capturing: None,
            other_cfg_conflict: None,
            other_cfg_status: None,
            mic_testing: false,
            add_server: None,
            combo: false,
            typed: String::new(),
            typed_at: Instant::now(),
            armed_map: None,
            browser: Browser::default(),
            recent_servers: Vec::new(),
            selected: None,
            sort: ListPanel::default(),
            rows: Vec::new(),
            listed: Vec::new(),
            filters: ServerFilters::default(),
            columns: Columns::default(),
            header: rect(0.0, 0.0, 0.0, 0.0),
            grabbed: (0.0, Columns::default()),
            moving: None,
            column_menu: None,
            server_menu: None,
            game_info: None,
            game_info_owner: None,
            masters: None,
            last_click: None,
            filter_combo: 0,
            error: None,
            mouse_drag: None,
            options: None,
            option_layouts: [
                "OptionsSubMultiplayer.res",
                "OptionsSubKeyboard.res",
                "OptionsSubMouse.res",
                "", // Audio — drawn from measured retail geometry
                "", // Video
                "", // Voice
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
            loading_dual_layout: ResourceLayout::new(resource(
                files,
                "LoadingDialogDualProgress.res",
            )),
            loading_error_layout: ResourceLayout::new(resource(files, "LoadingDialogError.res")),
            loading_vac_layout: ResourceLayout::new(resource(files, "LoadingDialogVAC.res")),
            maps,
            map_index: 0,
            title_icon: load_title_icon(files),
            vac_icon: load_vac_icon(files),
            players: Vec::new(),
            loading: Default::default(),
            clipboard: String::new(),
            system_clipboard: None,
            pointer: false,
            console_well: rect(0.0, 0.0, 0.0, 0.0),
            console_lines: Vec::new(),
            console_sel: None,
            console_selecting: false,
        }
    }

    fn create_map_count(&self) -> usize {
        if self.maps.is_empty() {
            0
        } else {
            self.maps.len() + 1
        }
    }

    fn create_map_label<'a>(&'a self, catalog: &'a i18n::Catalog) -> &'a str {
        let random = catalog.t(i18n::Key::CreateRandomMap);
        if self.maps.is_empty() {
            catalog.t(i18n::Key::CreateNoMaps)
        } else if self.map_index == 0 {
            random
        } else {
            self.maps
                .get(self.map_index - 1)
                .map_or(random, String::as_str)
        }
    }

    fn create_map_choice(&self) -> Option<String> {
        if self.maps.is_empty() {
            return None;
        }
        if self.map_index == 0 {
            let tick = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as usize)
                .unwrap_or(0);
            self.maps.get(tick % self.maps.len()).cloned()
        } else {
            self.maps.get(self.map_index - 1).cloned()
        }
    }

    pub fn set_players(&mut self, players: Vec<(u8, String, String, i16, i16, bool)>) {
        self.players = players;
    }

    pub fn set_displays(&mut self, displays: Vec<DisplayInfo>) {
        self.displays = displays;
        self.refresh_video_modes();
    }

    fn display_items(&self) -> Vec<(String, String)> {
        let mut out = Vec::with_capacity(self.displays.len() + 1);
        out.push(("Auto".into(), "auto".into()));
        for d in &self.displays {
            out.push((d.label.clone(), d.id.clone()));
        }
        out
    }

    fn aspect_items(&self) -> Vec<(&'static str, &'static str)> {
        let mut out = vec![
            ("Normal (4:3)", "4:3"),
            ("Widescreen (16:9)", "16:9"),
            ("Widescreen (16:10)", "16:10"),
        ];
        let has_ultrawide = self.displays.iter().any(|d| {
            d.modes
                .iter()
                .any(|&(w, h)| (w as f32) / (h.max(1) as f32) > 2.05)
        });
        if has_ultrawide {
            out.push(("Ultrawide (21:9)", "21:9"));
        }
        out
    }

    fn refresh_video_modes(&mut self) {
        if self.displays.is_empty() {
            self.video_modes = default_video_modes();
            return;
        }
        let (display_id, aspect) = match &self.options {
            Some((_, draft)) => (
                draft.get("vid_display").to_owned(),
                draft.get("vid_aspect").to_owned(),
            ),
            None => {
                let s = self.client.borrow();
                (
                    s.get("vid_display").to_owned(),
                    s.get("vid_aspect").to_owned(),
                )
            }
        };
        let display = if display_id == "auto" {
            self.displays.first()
        } else {
            self.displays
                .iter()
                .find(|d| d.id == display_id)
                .or_else(|| self.displays.first())
        };
        if let Some(d) = display
            && !d.modes.is_empty()
        {
            self.video_modes = filter_video_modes(&d.modes, &aspect);
        } else {
            self.video_modes = default_video_modes();
        }
    }

    #[cfg(test)]
    fn any_open(&self) -> bool {
        !self.z_order.is_empty()
    }

    pub fn any_visible(&self) -> bool {
        self.has_modal() || (!self.hidden && !self.z_order.is_empty())
    }

    pub fn set_hidden(&mut self, hidden: bool) {
        self.hidden = hidden;
        if hidden {
            self.end_drag();
            self.input.leave();
        }
    }

    pub fn is_open(&self, kind: Kind) -> bool {
        self.z_order.contains(&kind)
    }

    #[allow(dead_code)]
    pub fn active(&self) -> Option<Kind> {
        self.z_order.last().copied()
    }

    #[allow(dead_code)]
    pub fn z_order(&self) -> &[Kind] {
        &self.z_order
    }

    #[allow(dead_code)]
    pub fn has_modal(&self) -> bool {
        self.z_order.iter().any(|kind| kind.is_modal())
    }

    fn take_mounted_slot(&mut self) -> WindowSlot {
        let now = Instant::now();
        WindowSlot {
            frame: std::mem::take(&mut self.frame),
            input: std::mem::take(&mut self.input),
            targets: std::mem::take(&mut self.targets),
            scroll: std::mem::replace(&mut self.scroll, 0),
            max_scroll: std::mem::replace(&mut self.max_scroll, 0),
            page: std::mem::replace(&mut self.page, 0),
            field: std::mem::replace(&mut self.field, TextEntry::new(512)),
            field_bounds: self.field_bounds.take(),
            mouse_drag: self.mouse_drag.take(),
            error: self.error.take(),
            hover: std::mem::replace(&mut self.hover, (None, now)),
            last: std::mem::replace(&mut self.last, now),
            caret: std::mem::replace(&mut self.caret, now),
            bounds: std::mem::replace(&mut self.bounds, rect(0.0, 0.0, 0.0, 0.0)),
            overlay_bounds: std::mem::take(&mut self.overlay_bounds),
        }
    }

    fn apply_mounted_slot(&mut self, slot: WindowSlot) {
        self.frame = slot.frame;
        self.input = slot.input;
        self.targets = slot.targets;
        self.scroll = slot.scroll;
        self.max_scroll = slot.max_scroll;
        self.page = slot.page;
        self.field = slot.field;
        self.field_bounds = slot.field_bounds;
        self.mouse_drag = slot.mouse_drag;
        self.error = slot.error;
        self.hover = slot.hover;
        self.last = slot.last;
        self.caret = slot.caret;
        self.bounds = slot.bounds;
        self.overlay_bounds = slot.overlay_bounds;
    }

    fn unmount_active(&mut self) {
        if let Some(kind) = self.kind.take() {
            let slot = self.take_mounted_slot();
            self.slots[kind.index()] = Some(slot);
        }
    }

    fn mount(&mut self, kind: Kind) {
        if self.kind == Some(kind) {
            return;
        }
        self.unmount_active();
        let slot = self.slots[kind.index()]
            .take()
            .unwrap_or_else(WindowSlot::new);
        self.apply_mounted_slot(slot);
        self.kind = Some(kind);
    }

    fn mount_top(&mut self) {
        match self.z_order.last().copied() {
            Some(top) => self.mount(top),
            None => {
                if self.kind.take().is_some() {
                    let _ = self.take_mounted_slot();
                }
            }
        }
    }

    #[allow(dead_code)]
    pub(super) fn with_window<R>(&mut self, kind: Kind, f: impl FnOnce(&mut Self) -> R) -> R {
        if self.kind == Some(kind) {
            return f(self);
        }
        self.mount(kind);
        let result = f(self);
        self.mount_top();
        result
    }

    fn insert_z(&mut self, kind: Kind) {
        self.z_order.retain(|&k| k != kind);
        if kind.is_modal() {
            self.z_order.push(kind);
        } else {
            let pos = self
                .z_order
                .iter()
                .position(|k| k.is_modal())
                .unwrap_or(self.z_order.len());
            self.z_order.insert(pos, kind);
        }
    }

    fn window_offset(&self, kind: Kind) -> Option<[f32; 2]> {
        if self.kind == Some(kind) {
            Some(self.frame.layout().0)
        } else {
            self.slots[kind.index()]
                .as_ref()
                .map(|slot| slot.frame.layout().0)
        }
    }

    fn cascade_offset(&self, kind: Kind) -> Option<[f32; 2]> {
        if kind.is_modal() {
            return None;
        }
        let prev = self
            .z_order
            .iter()
            .rev()
            .copied()
            .find(|k| !k.is_modal() && *k != kind)?;
        let [ox, oy] = self.window_offset(prev)?;
        const CASCADE_STEP: f32 = 24.0;
        let next = [ox + CASCADE_STEP, oy + CASCADE_STEP];
        if next[0] > 120.0 || next[1] > 120.0 {
            Some([-48.0, -48.0])
        } else {
            Some(next)
        }
    }

    pub fn bring_to_front(&mut self, kind: Kind) {
        if self.is_open(kind) {
            self.insert_z(kind);
            self.mount_top();
        }
    }

    pub fn open_window(&mut self, kind: Kind) {
        if !kind.is_modal() {
            self.hidden = false;
        }
        if self.is_open(kind) {
            self.bring_to_front(kind);
            return;
        }
        let cascade = self.cascade_offset(kind);
        self.unmount_active();
        self.apply_mounted_slot(WindowSlot::new());
        self.kind = Some(kind);
        self.init_window(kind, cascade);
        self.insert_z(kind);
        self.mount_top();
    }

    fn init_window(&mut self, kind: Kind, cascade: Option<[f32; 2]>) {
        self.frame = Frame::default();
        // The retail loading dialog is not movable: it always opens centred.
        if !matches!(kind, Kind::Loading)
            && let Some((offset, extent)) = self.client.borrow().window_layout(kind.key())
        {
            self.frame.set_layout(offset, extent);
        } else if let Some(offset) = cascade {
            self.frame.set_layout(offset, [0.0, 0.0]);
        }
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
                regions::load();
                self.page = server_tab_index(self.client.borrow().get("ui_server_tab"));
                self.filters = ServerFilters::default();
                self.filter_combo = 0;
                self.server_menu = None;
                self.game_info = None;
                self.masters = None;
                self.column_menu = None;
                self.moving = None;
                self.columns = {
                    let client = self.client.borrow();
                    Columns::parse(
                        client.get("ui_server_columns"),
                        client.get("ui_server_column_order"),
                    )
                };
                // Best pings first.
                self.sort = ListPanel::default();
                self.sort.sort_by(7);
                self.refresh();
            }
            Kind::Loading => self.input.focus = None,
            Kind::Quit => self.input.focus = Some(OK),
            // Retail Activate focuses MapList (tabPosition 1) — orange selection plate.
            Kind::Create => self.input.focus = Some(MAP),
            _ => {}
        }
    }

    fn cleanup_kind(&mut self, kind: Kind) {
        match kind {
            Kind::Servers => {
                self.browser.cancel();
                self.add_server = None;
                self.filter_combo = 0;
                self.server_menu = None;
                if self.game_info_owner == Some(Kind::Servers) {
                    self.game_info = None;
                    self.game_info_owner = None;
                }
                self.masters = None;
                self.column_menu = None;
            }
            Kind::Options => {
                self.options = None;
                self.binding = None;
                self.selected_chord = None;
                self.bind_note = None;
                self.option_combo = None;
                self.armed_option = None;
                self.advanced = None;
                self.keyboard_defaults = false;
                self.keyboard_defaults_grab = None;
                if self.mic_testing {
                    crate::voice::stop_mic_test();
                }
                self.mic_testing = false;
                if self.game_info_owner == Some(Kind::Options) {
                    self.game_info = None;
                    self.game_info_owner = None;
                }
                self.other_cfg_capturing = None;
                self.other_cfg_conflict = None;
                self.other_cfg_srv_info = None;
            }
            Kind::Create => {
                self.combo = false;
                self.armed_map = None;
                self.typed.clear();
            }
            Kind::Console => {
                self.history_index = None;
                self.console_sel = None;
                self.console_selecting = false;
            }
            Kind::Loading | Kind::Quit | Kind::About | Kind::Players => {}
        }
    }

    pub fn close_kind(&mut self, kind: Kind) {
        self.z_order.retain(|&k| k != kind);
        self.cleanup_kind(kind);
        self.slots[kind.index()] = None;
        if self.kind == Some(kind) {
            self.frame.release();
            self.mouse_drag = None;
            self.kind = None;
            let _ = self.take_mounted_slot();
        }
        self.mount_top();
    }

    pub fn close_all(&mut self) {
        let open: Vec<Kind> = self.z_order.drain(..).collect();
        for kind in open {
            self.cleanup_kind(kind);
            self.slots[kind.index()] = None;
        }
        self.frame.release();
        self.mouse_drag = None;
        self.kind = None;
        let _ = self.take_mounted_slot();
    }

    pub fn open(&mut self, kind: Kind) {
        self.open_window(kind);
    }

    pub fn close(&mut self) {
        if let Some(kind) = self.kind {
            self.close_kind(kind);
        }
    }

    fn end_drag(&mut self) {
        if self.frame.is_dragging()
            && let Some(kind) = self.kind
        {
            let (offset, extent) = self.frame.layout();
            self.client
                .borrow_mut()
                .set_window_layout(kind.key(), offset, extent);
        }
        self.frame.release();
        self.mouse_drag = None;
        self.moving = None;
    }

    pub fn refresh(&mut self) {
        let empty = Default::default();
        let client = self.client.borrow();
        let result = match self.page {
            SERVER_PAGE_INTERNET => self.browser.refresh_internet(master_list(&client)),
            SERVER_PAGE_FAVORITES => self.browser.refresh(&client.favourites, false),
            SERVER_PAGE_HISTORY => {
                let history: std::collections::BTreeSet<_> =
                    self.recent_servers.iter().copied().collect();
                self.browser.refresh(&history, false)
            }
            SERVER_PAGE_LAN => self.browser.refresh(&empty, true),
            SERVER_PAGE_SPECTATE | SERVER_PAGE_FRIENDS => {
                self.browser.cancel();
                self.browser.servers.clear();
                Ok(())
            }
            _ => {
                self.browser.cancel();
                self.browser.servers.clear();
                Ok(())
            }
        };
        if matches!(
            self.page,
            SERVER_PAGE_INTERNET | SERVER_PAGE_LAN | SERVER_PAGE_SPECTATE | SERVER_PAGE_FRIENDS
        ) {
            self.selected = None;
        }
        self.error = result
            .err()
            .map(|error| error.to_string())
            .or_else(|| self.browser.last_error.clone());
    }

    fn stop_refresh(&mut self) {
        self.browser.cancel();
        self.error = None;
    }

    fn replace(&mut self, value: &str) {
        self.field.select_all();
        self.field.delete(false);
        self.field.insert(value);
        self.caret = Instant::now();
    }

    pub(super) fn hud_preview_loading(&self) -> bool {
        self.hud_preview
            .as_ref()
            .is_some_and(|preview| preview.loading())
    }

    pub fn reload_key_actions(
        &mut self,
        files: &GameFiles,
        language: &Localization,
        catalog: &i18n::Catalog,
    ) {
        self.key_rows = actions(files, language, catalog);
    }

    pub fn preview_options_page(&mut self, page: usize) {
        match page {
            PREVIEW_ADVANCED => {
                self.options_page(PAGE_MULTIPLAYER);
                if let Some((_, draft)) = &self.options {
                    self.advanced = Some(Advanced::open(draft));
                }
            }
            PAGE_GAME | PREVIEW_CROSSHAIR => {
                self.options_page(PAGE_GAME);
                if page == PREVIEW_CROSSHAIR {
                    self.game_cat = game::CROSSHAIR;
                }
            }
            PAGE_OTHER..PREVIEW_ADVANCED => {
                self.options_page(PAGE_OTHER);
                self.select_other_category(match page - PAGE_OTHER {
                    1 => OTHER_CAT_WINDOWS,
                    2 => OTHER_CAT_DISCORD,
                    3 => OTHER_CAT_STARTUP,
                    4 => OTHER_CAT_CONFIGS,
                    _ => OTHER_CAT_LANGUAGE,
                });
            }
            PAGE_VOICE => {
                self.options_page(PAGE_AUDIO);
                self.audio_devices = true;
            }
            _ => self.options_page(page),
        }
    }

    fn select_other_category(&mut self, category: usize) {
        self.other_cat = category;
        self.option_combo = None;
        self.armed_option = None;
        if category == OTHER_CAT_CONFIGS {
            self.other_configs = self.client.borrow().available_configs();
            self.other_cfg_selected = (!self.other_configs.is_empty()).then_some(0);
            self.other_cfg_status = None;
        }
    }

    pub fn options_page(&mut self, page: usize) {
        self.page = page;
        self.scroll = 0;
        self.max_scroll = 0;
        self.combo = false;
        self.option_combo = None;
        self.armed_option = None;
        self.error = None;
        if page == PAGE_MULTIPLAYER {
            self.load_option_field("name");
        } else if page == PAGE_NETWORK {
            self.load_option_field("rate");
            self.input.focus = None;
        } else if page == PAGE_KEYBOARD {
            self.search.clear();
            self.bind_note = None;
            self.load_option_field(SEARCH);
            self.input.focus = None;
        } else if page == PAGE_GAME {
            self.game_cat = game::HUD;
        } else if page == PAGE_AUDIO {
            self.audio_devices = false;
            self.voice_devices = crate::voice::list_input_devices();
            self.output_devices = crate::sound::list_output_devices();
        }
    }

    fn load_option_field(&mut self, key: &'static str) {
        self.option_field = key;
        let value = self.options.as_ref().unwrap().1.get(key).to_owned();
        self.replace(&value);
    }

    fn save_option_field(&mut self) {
        if matches!(
            self.option_field,
            "name"
                | "rate"
                | "cl_updaterate"
                | "cl_cmdrate"
                | "ex_interp"
                | "sensitivity"
                | "cl_corpsestay"
                | "mp_decals"
                | "max_shells"
                | "max_smokepuffs"
        ) {
            let value = self.field.text().to_owned();
            self.set(self.option_field, &value);
        }
    }

    /// Puts the analyzer's suggestions into the draft; Apply or OK keeps them.
    fn use_network_advice(&mut self) {
        let Some(advice) = self
            .client
            .borrow()
            .net
            .report
            .as_ref()
            .map(|report| report.advice)
        else {
            return;
        };
        for ((key, _), value) in network::FIELDS.into_iter().zip(network::suggested(&advice)) {
            self.set(key, &value);
        }
        // The open entry shows the new value and no longer writes the old one.
        if let Some(&(key, _)) = network::FIELDS
            .iter()
            .find(|(key, _)| *key == self.option_field)
        {
            self.load_option_field(key);
            self.input.focus = None;
        }
    }

    fn option(&self, id: usize) -> Option<&'static OptionRow> {
        if let Some(index) = id.checked_sub(ADV_ROWS)
            && index < ADVANCED_ROWS.len()
        {
            return Some(&ADVANCED_ROWS[index]);
        }
        if self.page == PAGE_GAME && self.game_cat == game::HUD {
            return game::HUD_ROWS.get(id.checked_sub(CONTROLS)?);
        }
        if self.page == PAGE_GAME && self.game_cat == game::GRAPHICS {
            return game::GRAPHICS_ROWS.get(id.checked_sub(CONTROLS)?);
        }
        if self.page == PAGE_GAME && self.game_cat == game::CROSSHAIR {
            return game::CROSSHAIR_ROWS.get(id.checked_sub(CONTROLS)?);
        }
        if self.page == PAGE_AUDIO && id >= VOICE_ROWS {
            return voice_rows().get(id - VOICE_ROWS);
        }
        controls(self.page).get(id.checked_sub(CONTROLS)?)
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

    fn game_rgb_channel(&self, id: usize) -> Option<(&'static str, usize)> {
        if self.page != PAGE_GAME || !(game::RGB_BASE..game::RGB_BASE + 3).contains(&id) {
            return None;
        }
        Some((game::color_key(self.game_cat)?, id - game::RGB_BASE))
    }

    fn is_option_slider(&self, id: usize) -> bool {
        self.game_rgb_channel(id).is_some()
            || matches!(
                self.option(id),
                Some(OptionRow(_, _, _, Control::Range(..), true))
            )
    }

    fn set_slider(&mut self, id: usize, fraction: f32) {
        if let Some((key, channel)) = self.game_rgb_channel(id) {
            let mut color = self.options.as_ref().unwrap().1.rgb(key);
            color[channel] = (fraction.clamp(0.0, 1.0) * 255.0).round() as u8;
            let [r, g, b] = color;
            self.set(key, &format!("{r} {g} {b}"));
            return;
        }
        if let Some(OptionRow(key, _, _, Control::Range(min, max, step), enabled)) = self.option(id)
        {
            if !enabled {
                return;
            }
            let value =
                (min + ((max - min) * fraction.clamp(0.0, 1.0) / step).round() * step).min(*max);
            let value = if matches!(
                *key,
                "rate" | "cl_corpsestay" | "mp_decals" | "max_shells" | "max_smokepuffs"
            ) {
                format!("{value:.0}")
            } else {
                format!("{value:.2}")
            };
            self.set(key, &value);
        }
    }

    fn toggle_or_cycle(&mut self, id: usize) {
        let Some(OptionRow(key, _, _, kind, enabled)) = self.option(id) else {
            return;
        };
        if !enabled {
            return;
        }
        // Low video quality inverts gl_texture_filter (1 = high quality filtering).
        if key == &"gl_texture_filter" && matches!(kind, Control::Toggle) {
            let current = self.options.as_ref().unwrap().1.get(key);
            self.set(key, if current == "0" { "1" } else { "0" });
            return;
        }
        let current = self.options.as_ref().unwrap().1.get(key).to_owned();
        match kind {
            Control::Toggle => self.set(key, if current == "1" { "0" } else { "1" }),
            Control::Choice(values) if !values.is_empty() => {
                if self.option_combo == Some(id) {
                    self.option_combo = None;
                    self.armed_option = None;
                } else {
                    self.option_combo = Some(id);
                    self.armed_option = values.iter().position(|v| *v == current);
                    self.scroll = 0;
                }
            }
            Control::Choice(_) => {}
            Control::Range(..) => {}
        }
    }

    fn active_settings_trigger(&self, file: &str) -> crate::settings::ConfigTrigger {
        if let Some((_, draft)) = &self.options {
            draft.config_trigger(file)
        } else {
            self.client.borrow().config_trigger(file)
        }
    }

    fn set_active_settings_trigger(&mut self, file: &str, trigger: crate::settings::ConfigTrigger) {
        if let Some((_, draft)) = &mut self.options {
            draft.set_config_trigger(file, trigger);
        } else {
            self.client.borrow_mut().set_config_trigger(file, trigger);
        }
    }

    fn pick_option_combo(&mut self, index: usize) {
        let Some(combo) = self.option_combo else {
            return;
        };
        match combo {
            LOGO => {
                if let Some((name, _)) = self.logos.get(index) {
                    self.set("cl_logofile", &name.clone());
                }
            }
            LOGO_COLOR => {
                if let Some(color) = SPRAY_COLORS.get(index) {
                    self.set("cl_logocolor", color);
                }
            }
            CROSSHAIR_SIZE => {
                if let Some(size) = CROSSHAIR_SIZES.get(index) {
                    self.set("crosshair_size", size);
                }
            }
            CROSSHAIR_COLOR => {
                if let Some(color) = CROSSHAIR_COLORS.get(index) {
                    self.set("crosshair_color", color);
                }
            }
            VIDEO_DISPLAY => {
                let items = self.display_items();
                if let Some((_, value)) = items.get(index) {
                    self.set("vid_display", value);
                    self.refresh_video_modes();
                }
            }
            VIDEO_DISPLAY_MODE => {
                const MODES: &[&str] = &["windowed", "fullscreen", "borderless"];
                if let Some(&mode) = MODES.get(index) {
                    self.set("vid_display_mode", mode);
                    self.set("vid_windowed", if mode == "windowed" { "1" } else { "0" });
                }
            }
            VIDEO_TEXTURES => {
                if let Some(&scale) = TEXTURE_SCALES.get(index) {
                    self.set("gl_hd_textures", scale);
                }
            }
            id if id == CONTROLS + 1 && self.page == PAGE_VIDEO => {
                if let Some((_, value)) = self.video_modes.get(index) {
                    self.set("vid_resolution", &value.clone());
                }
            }
            id if id == CONTROLS + 2 && self.page == PAGE_VIDEO => {
                let items = self.aspect_items();
                if let Some(&(_, value)) = items.get(index) {
                    self.set("vid_aspect", value);
                    self.refresh_video_modes();
                }
            }
            game::HUD_MAP if index < self.maps.len() => {
                self.hud_preview_map = index;
            }
            game::HUD_POSITION if index < game::POSITIONS.len() => {
                self.hud_preview_position = index;
            }
            game::STYLE if index < crate::hud::CROSSHAIR_STYLES.len() => {
                let (name, _, dynamics) = crate::hud::CROSSHAIR_STYLES[index];
                self.set("crosshair_style", name);
                // Picking a moving style means wanting it to move.
                if dynamics != crate::hud::CrosshairDynamics::Still {
                    self.set("cl_dynamiccrosshair", "1");
                }
            }
            game::HUD_PRESET if index < game::HUD_PRESETS.len() => {
                let [r, g, b] = game::HUD_PRESETS[index].1;
                self.set("hud_color", &format!("{r} {g} {b}"));
            }
            AUDIO_OUTPUT => {
                if let Some((_, device)) = self.output_devices.get(index).cloned() {
                    self.set("audio_output", &device);
                }
            }
            VOICE_INPUT => {
                if let Some((_, device)) = self.voice_devices.get(index).cloned() {
                    self.set("voice_input", &device);
                    crate::voice::set_input_device(&device);
                }
            }
            OTHER_LANGUAGE_COMBO => {
                let mut client = self.client.borrow_mut();
                let code = if index == 0 {
                    Some("auto".to_owned())
                } else {
                    client
                        .i18n
                        .available()
                        .get(index - 1)
                        .map(|info| info.meta.code.clone())
                };
                if let Some(code) = code
                    && client.set("ui_language", &code).is_ok()
                {
                    client.persist();
                }
            }
            OTHER_STARTUP_COMBO => {
                if let Some(&value) = STARTUP_DIALOGS.get(index) {
                    self.set("ui_startup_dialog", value);
                    self.set(
                        "ui_disable_auto_browser",
                        if value == "servers" { "0" } else { "1" },
                    );
                }
            }
            OTHER_BROWSER_COMBO => {
                if let Some(&value) = BROWSER_MODES.get(index) {
                    self.set("cl_html_browser", value);
                }
            }
            OTHER_DISCORD_ELAPSED_COMBO => {
                if let Some(&value) = DISCORD_ELAPSED_MODES.get(index) {
                    self.set("discord_rpc_show_elapsed", value);
                }
            }
            OTHER_CFG_TRIGGER_COMBO => {
                if let Some(name) = self
                    .other_cfg_selected
                    .and_then(|i| self.other_configs.get(i))
                    .cloned()
                {
                    let trigger = match index {
                        1 => {
                            let existing = self.active_settings_trigger(&name);
                            match existing {
                                crate::settings::ConfigTrigger::ServerConnect(v) => {
                                    crate::settings::ConfigTrigger::ServerConnect(v)
                                }
                                _ => crate::settings::ConfigTrigger::ServerConnect(Vec::new()),
                            }
                        }
                        2 => {
                            let existing = self.active_settings_trigger(&name);
                            match existing {
                                crate::settings::ConfigTrigger::Keybind(k) if !k.is_empty() => {
                                    crate::settings::ConfigTrigger::Keybind(k)
                                }
                                _ => crate::settings::ConfigTrigger::Keybind("F6".into()),
                            }
                        }
                        _ => crate::settings::ConfigTrigger::Manual,
                    };
                    self.set_active_settings_trigger(&name, trigger);
                    self.other_cfg_srv_selected = None;
                }
            }
            OTHER_CFG_KEY_COMBO => {
                if let Some(name) = self
                    .other_cfg_selected
                    .and_then(|i| self.other_configs.get(i))
                    .cloned()
                    && let Some(&key) = CFG_BIND_KEYS.get(index)
                {
                    self.set_active_settings_trigger(
                        &name,
                        crate::settings::ConfigTrigger::Keybind(key.into()),
                    );
                    self.other_cfg_status = Some(i18n::tr!(
                        self.client.borrow().i18n,
                        i18n::Key::OptionsFeedbackBoundKeyExecName,
                        key = key,
                        name = name
                    ));
                }
            }
            id if id >= CONTROLS => {
                if let Some(OptionRow(key, _, _, Control::Choice(values), true)) = self.option(id)
                    && let Some(value) = values.get(index)
                {
                    self.set(key, value);
                }
            }
            id if id >= ADV_ROWS => {
                if let Some(OptionRow(key, _, _, Control::Choice(values), true)) = self.option(id)
                    && let Some(value) = values.get(index)
                {
                    self.set(key, value);
                }
            }
            _ => {}
        }
        self.option_combo = None;
        self.armed_option = None;
    }

    fn advanced_action(&mut self, id: usize) -> Option<Action> {
        let [_, up, down] = ADV_SCROLL_IDS;
        match id {
            ADV_OK | OK => {
                self.advanced = None;
                self.option_combo = None;
            }
            ADV_CANCEL | ADV_CLOSE | CANCEL | CLOSE => {
                if let Some(advanced) = self.advanced.take() {
                    if let Some((_, draft)) = &mut self.options {
                        // Restore only advanced keys from the snapshot.
                        for row in ADVANCED_ROWS {
                            let value = advanced.before.get(row.0).to_owned();
                            let _ = draft.set(row.0, &value);
                        }
                    }
                }
                self.option_combo = None;
            }
            id if id == up => {
                if let Some(a) = &mut self.advanced {
                    a.scroll = a.scroll.saturating_sub(1);
                }
            }
            id if id == down => {
                if let Some(a) = &mut self.advanced {
                    a.scroll = (a.scroll + 1).min(Advanced::max_scroll());
                }
            }
            id if self.option_combo.is_some() && (COMBO_ITEMS..COMBO_ITEMS + 512).contains(&id) => {
                self.pick_option_combo(id - COMBO_ITEMS);
            }
            id if (ADV_ROWS..ADV_ROWS + ADVANCED_ROWS.len()).contains(&id) => {
                self.toggle_or_cycle(id);
            }
            _ => {}
        }
        None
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
                if let Some((key, channel)) = self.game_rgb_channel(id) {
                    let value = self.options.as_ref().unwrap().1.rgb(key)[channel];
                    self.set_slider(id, (f32::from(value) + direction) / 255.0);
                } else if let Some(OptionRow(key, _, _, Control::Range(min, max, step), true)) =
                    self.option(id)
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
        if self.is_option_slider(id) {
            self.set_slider(id, (self.point[0] - r.x - 6.0) / (r.w - 12.0).max(1.0));
        } else if id == SCROLL {
            let mut f = ((self.point[1] - r.y) / r.h.max(1.0)).clamp(0.0, 1.0);
            if matches!(self.kind, Some(Kind::Console)) {
                f = 1.0 - f;
            }
            self.scroll = (f * self.max_scroll as f32).round() as usize;
        }
    }

    fn is_tab(&self, id: usize) -> bool {
        match self.kind {
            Some(Kind::Create) => (TABS..TABS + CREATE_TABS.len()).contains(&id),
            Some(Kind::Servers) => (TABS..TABS + SERVER_TABS.len()).contains(&id),
            Some(Kind::Options) => (OPTION_TABS..=OPTION_TAB_LAST).contains(&id),
            _ => false,
        }
    }

    fn action(&mut self, id: usize) -> Option<Action> {
        let kind = self.kind?;
        if matches!(kind, Kind::Options) && self.binding.is_some() {
            if matches!(id, CANCEL | CLOSE) {
                self.binding = None;
            }
            return None;
        }
        if self.prompting() {
            return self.password_action(id);
        }
        if self.game_info_owner == Some(kind)
            && let Some(info) = &mut self.game_info
        {
            let [_, up, down] = game_info::SCROLL_IDS;
            match id {
                game_info::JOIN | OK if !info.full() && info.protected() => {
                    self.open_password(false);
                }
                game_info::JOIN | OK if !info.full() => {
                    let address = info.watch.address;
                    return Some(self.connect(address));
                }
                // Stays open: the window already says the server is full.
                game_info::JOIN => info.refresh(),
                game_info::REFRESH => info.refresh(),
                game_info::RETRY => info.toggle_retry(),
                game_info::ALERT_MODE => info.auto_join = false,
                game_info::JOIN_MODE => info.auto_join = true,
                id if id == up => info.scroll = info.scroll.saturating_sub(1),
                id if id == down => info.scroll = (info.scroll + 1).min(info.max_scroll()),
                game_info::CLOSE => {
                    self.game_info = None;
                    self.game_info_owner = None;
                }
                CLOSE | CANCEL => {
                    self.game_info = None;
                    self.game_info_owner = None;
                    self.close();
                }
                _ => {}
            }
            return None;
        }
        if matches!(kind, Kind::Servers) && self.masters.is_some() {
            self.masters_action(id);
            return None;
        }
        if matches!(kind, Kind::Options) && self.keyboard_defaults {
            match id {
                KB_DEFAULTS_OK | OK => {
                    self.options.as_mut().unwrap().1.reset_binds();
                    self.keyboard_defaults = false;
                }
                KB_DEFAULTS_CANCEL | KB_DEFAULTS_CLOSE | CANCEL | CLOSE => {
                    self.keyboard_defaults = false;
                }
                _ => {}
            }
            return None;
        }
        if matches!(kind, Kind::Options) && self.advanced.is_some() {
            return self.advanced_action(id);
        }
        if matches!(kind, Kind::Servers) && self.add_server.is_some() {
            return self.add_server_action(id);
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
            Kind::Create if (TABS..TABS + CREATE_TABS.len()).contains(&id) => {
                self.page = id - TABS;
                self.combo = false;
                self.scroll = 0;
            }
            Kind::Create if id == OK => {
                let Some(map) = self.create_map_choice() else {
                    self.notice("No maps found in the game directory.".into());
                    self.close();
                    return None;
                };
                self.close();
                return Some(Action::Command(Effect::CreateServer(map)));
            }
            Kind::Create if id == MAP && self.create_map_count() > 0 => {
                self.combo = !self.combo;
                self.typed.clear();
                self.armed_map = Some(self.map_index);
                self.scroll = self.map_index.saturating_sub(1);
            }
            Kind::Create if id >= ROWS && id - ROWS < self.create_map_count() => {
                self.map_index = id - ROWS;
                self.typed.clear();
                self.combo = false;
                self.input.focus = Some(MAP);
            }
            Kind::Console if id >= ROWS => {
                let prefix = self.field.text().trim_start().to_owned();
                let candidates = Settings::complete(&prefix);
                if let Some(name) = candidates.get(id - ROWS) {
                    let value = self.client.borrow().get(name).to_owned();
                    let filled = if value.is_empty() {
                        format!("{name} ")
                    } else {
                        format!("{name} {value} ")
                    };
                    self.replace(&filled);
                    self.input.focus = Some(FIELD);
                }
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
                AUDIO_MIXER_TAB | AUDIO_DEVICES_TAB => {
                    self.audio_devices = id == AUDIO_DEVICES_TAB;
                    self.option_combo = None;
                }
                OPTION_TABS..=CONTROLS_MOUSE_TAB => {
                    let page = match id {
                        CONTROLS_KEYBOARD_TAB => PAGE_KEYBOARD,
                        CONTROLS_MOUSE_TAB => PAGE_MOUSE,
                        _ => MAIN_PAGES[id - OPTION_TABS],
                    };
                    self.save_option_field();
                    self.option_combo = None;
                    if self.error.is_none() && self.page != page {
                        self.options_page(page);
                    }
                }
                OK | APPLY => {
                    self.save_option_field();
                    self.apply_options();
                    if id == OK && self.error.is_none() {
                        self.close();
                    }
                }
                FIELD => self.save_option_field(),
                NAME => {
                    self.save_option_field();
                    if self.error.is_none() {
                        self.load_option_field("name");
                        self.input.focus = Some(FIELD);
                    }
                }
                network::FIELD_BASE..=network::FIELD_LAST => {
                    self.save_option_field();
                    if self.error.is_none() {
                        self.load_option_field(network::FIELDS[id - network::FIELD_BASE].0);
                        self.input.focus = Some(FIELD);
                    }
                }
                network::ANALYZE => {
                    let mut client = self.client.borrow_mut();
                    if client.net.probing() {
                        client.net.cancel();
                    } else {
                        client.net.start(std::time::Instant::now());
                    }
                }
                network::USE_ADVICE => self.use_network_advice(),
                network::AUTO => {
                    let on = self.options.as_ref().unwrap().1.get("net_auto") == "1";
                    self.set("net_auto", if on { "0" } else { "1" });
                }
                SENSITIVITY_FIELD => {
                    self.save_option_field();
                    if self.error.is_none() {
                        self.load_option_field("sensitivity");
                        self.input.focus = Some(FIELD);
                    }
                }
                ADVANCED => {
                    self.save_option_field();
                    if self.error.is_none() {
                        let draft = &self.options.as_ref().unwrap().1;
                        let mut advanced = Advanced::open(draft);
                        if let Some((offset, _)) = self.client.borrow().window_layout("advanced") {
                            advanced.offset = offset;
                        }
                        self.advanced = Some(advanced);
                        self.option_combo = None;
                    }
                }
                LOGO | LOGO_COLOR | CROSSHAIR_SIZE | CROSSHAIR_COLOR => {
                    self.option_combo = if self.option_combo == Some(id) {
                        None
                    } else {
                        Some(id)
                    };
                    self.armed_option = None;
                    self.scroll = 0;
                }
                CROSSHAIR_TRANS => {
                    let cur = self
                        .options
                        .as_ref()
                        .unwrap()
                        .1
                        .get("cl_crosshair_translucent");
                    self.set(
                        "cl_crosshair_translucent",
                        if cur == "1" { "0" } else { "1" },
                    );
                }
                DEFAULTS => {
                    self.keyboard_defaults = true;
                    self.keyboard_defaults_offset = self
                        .client
                        .borrow()
                        .window_layout("keyboard_defaults")
                        .map(|(offset, _)| offset)
                        .unwrap_or([0.0; 2]);
                }
                ADD_KEY | ADD_KEY_BUTTON => self.key_action(ADD_KEY),
                EDIT_KEY | CLEAR_KEY => self.key_action(id),
                PLAYBACK_TEST => {
                    if let Some((_, draft)) = &self.options {
                        return Some(Action::TestPlayback {
                            device: draft.get("audio_output").to_owned(),
                            volume: draft.number("volume"),
                        });
                    }
                }
                MIC_TEST => {
                    self.mic_testing = !self.mic_testing;
                    let cmd = if self.mic_testing {
                        "__mic_test_start"
                    } else {
                        "__mic_test_stop"
                    };
                    return Some(Action::Command(Effect::Forward(cmd.into())));
                }
                VIDEO_DISPLAY => {
                    if self.option_combo == Some(VIDEO_DISPLAY) {
                        self.option_combo = None;
                    } else {
                        self.option_combo = Some(VIDEO_DISPLAY);
                    }
                    self.armed_option = None;
                    self.scroll = 0;
                }
                VIDEO_TEXTURES => {
                    self.option_combo =
                        (self.option_combo != Some(VIDEO_TEXTURES)).then_some(VIDEO_TEXTURES);
                    self.armed_option = None;
                    self.scroll = 0;
                }
                VIDEO_DISPLAY_MODE => {
                    if self.option_combo == Some(VIDEO_DISPLAY_MODE) {
                        self.option_combo = None;
                    } else {
                        self.option_combo = Some(VIDEO_DISPLAY_MODE);
                    }
                    self.armed_option = None;
                    self.scroll = 0;
                }
                AUDIO_OUTPUT | VOICE_INPUT => {
                    if self.option_combo == Some(id) {
                        self.option_combo = None;
                    } else {
                        let devices = if id == AUDIO_OUTPUT {
                            &mut self.output_devices
                        } else {
                            &mut self.voice_devices
                        };
                        *devices = if id == AUDIO_OUTPUT {
                            crate::sound::list_output_devices()
                        } else {
                            crate::voice::list_input_devices()
                        };
                        self.option_combo = Some(id);
                    }
                    self.armed_option = None;
                    self.scroll = 0;
                }
                game::TAB_BASE..=game::TAB_LAST => {
                    self.game_cat = id - game::TAB_BASE;
                    self.option_combo = None;
                    self.scroll = 0;
                }
                id if (game::SWATCH_BASE..game::SWATCH_BASE + game::SWATCHES.len())
                    .contains(&id) =>
                {
                    let [r, g, b] = game::SWATCHES[id - game::SWATCH_BASE];
                    self.set("crosshair_color", &format!("{r} {g} {b}"));
                }
                game::HUD_MAP | game::HUD_POSITION | game::HUD_PRESET | game::STYLE => {
                    self.option_combo = (self.option_combo != Some(id)).then_some(id);
                    self.armed_option = None;
                    self.scroll = 0;
                }
                game::RESET => {
                    let defaults = Settings::default();
                    if let Some(key) = game::color_key(self.game_cat) {
                        self.set(key, defaults.get(key));
                    }
                    if self.game_cat == game::HUD {
                        for spec in game::HUD_ROWS {
                            self.set(spec.0, defaults.get(spec.0));
                        }
                    }
                    if self.game_cat == game::GRAPHICS {
                        for spec in game::GRAPHICS_ROWS {
                            self.set(spec.0, defaults.get(spec.0));
                        }
                    }
                    if self.game_cat == game::CROSSHAIR {
                        for spec in game::CROSSHAIR_ROWS {
                            self.set(spec.0, defaults.get(spec.0));
                        }
                        for key in [
                            "crosshair_size",
                            "cl_crosshair_translucent",
                            "crosshair_style",
                            "crosshair_arms",
                            "cl_dynamiccrosshair",
                        ] {
                            self.set(key, defaults.get(key));
                        }
                    }
                }
                id if (OTHER_CAT_BASE..OTHER_CAT_BASE + OTHER_CATEGORIES.len()).contains(&id) => {
                    self.select_other_category(id - OTHER_CAT_BASE);
                }
                OTHER_LANGUAGE_COMBO => {
                    self.option_combo = (self.option_combo != Some(OTHER_LANGUAGE_COMBO))
                        .then_some(OTHER_LANGUAGE_COMBO);
                    self.armed_option = None;
                    self.scroll = 0;
                }
                OTHER_DISCORD_LOCALIZE => {
                    let enabled =
                        self.options.as_ref().unwrap().1.get("discord_rpc_localize") == "1";
                    self.set("discord_rpc_localize", if enabled { "0" } else { "1" });
                }
                OTHER_LANGUAGE_RELOAD => {
                    self.client.borrow_mut().reload_locales();
                }
                OTHER_STARTUP_COMBO => {
                    self.option_combo = if self.option_combo == Some(OTHER_STARTUP_COMBO) {
                        None
                    } else {
                        Some(OTHER_STARTUP_COMBO)
                    };
                    self.armed_option = None;
                    self.scroll = 0;
                }
                OTHER_BROWSER_COMBO => {
                    self.option_combo = if self.option_combo == Some(OTHER_BROWSER_COMBO) {
                        None
                    } else {
                        Some(OTHER_BROWSER_COMBO)
                    };
                    self.armed_option = None;
                    self.scroll = 0;
                }
                OTHER_DISCORD_ELAPSED_COMBO => {
                    self.option_combo = if self.option_combo == Some(OTHER_DISCORD_ELAPSED_COMBO) {
                        None
                    } else {
                        Some(OTHER_DISCORD_ELAPSED_COMBO)
                    };
                    self.armed_option = None;
                    self.scroll = 0;
                }
                OTHER_CFG_REFRESH => {
                    self.other_configs = self.client.borrow().available_configs();
                    self.other_cfg_selected = (!self.other_configs.is_empty()).then_some(0);
                    self.other_cfg_status = Some(i18n::tr!(
                        self.client.borrow().i18n,
                        i18n::Key::OptionsFeedbackConfigsFoundCount,
                        count = self.other_configs.len()
                    ));
                }
                OTHER_CFG_LOAD => {
                    if let Some(name) = self
                        .other_cfg_selected
                        .and_then(|i| self.other_configs.get(i))
                        .cloned()
                    {
                        let cmd = format!("exec {name}");
                        if let Some((_, draft)) = &mut self.options {
                            draft.run(&cmd);
                        } else {
                            self.client.borrow_mut().run(&cmd);
                        }
                        self.other_cfg_status = Some(i18n::tr!(
                            self.client.borrow().i18n,
                            i18n::Key::OptionsFeedbackExecutedName,
                            name = name
                        ));
                    }
                }
                OTHER_CFG_ROW_BASE..=OTHER_CFG_ROW_LAST => {
                    let idx = id - OTHER_CFG_ROW_BASE;
                    if idx < self.other_configs.len() {
                        self.other_cfg_selected = Some(idx);
                        self.other_cfg_srv_selected = None;
                        self.other_cfg_status = None;
                        self.option_combo = None;
                    }
                }
                OTHER_CFG_SET_DEFAULT => {
                    if let Some(name) = self
                        .other_cfg_selected
                        .and_then(|i| self.other_configs.get(i))
                        .cloned()
                    {
                        self.set("ui_default_config", &name);
                        self.other_cfg_status = Some(i18n::tr!(
                            self.client.borrow().i18n,
                            i18n::Key::OptionsFeedbackDefaultConfigName,
                            name = name
                        ));
                    }
                }
                OTHER_CFG_TRIGGER_COMBO => {
                    self.option_combo = if self.option_combo == Some(OTHER_CFG_TRIGGER_COMBO) {
                        None
                    } else {
                        Some(OTHER_CFG_TRIGGER_COMBO)
                    };
                    self.armed_option = None;
                    self.scroll = 0;
                }
                OTHER_CFG_KEY_COMBO => {
                    self.option_combo = if self.option_combo == Some(OTHER_CFG_KEY_COMBO) {
                        None
                    } else {
                        Some(OTHER_CFG_KEY_COMBO)
                    };
                    self.armed_option = None;
                    self.scroll = 0;
                }
                OTHER_CFG_IMPORT_FAVS => {
                    if let Some(name) = self
                        .other_cfg_selected
                        .and_then(|i| self.other_configs.get(i))
                        .cloned()
                    {
                        let favs: Vec<SocketAddr> =
                            self.client.borrow().favourites.iter().copied().collect();
                        let mut addrs = match self.active_settings_trigger(&name) {
                            crate::settings::ConfigTrigger::ServerConnect(v) => v,
                            _ => Vec::new(),
                        };
                        let before = addrs.len();
                        for addr in favs {
                            if !addrs.contains(&addr) {
                                addrs.push(addr);
                            }
                        }
                        let added = addrs.len() - before;
                        if !addrs.is_empty() {
                            let set: std::collections::BTreeSet<SocketAddr> =
                                addrs.iter().copied().collect();
                            if let Err(error) = self.browser.refresh(&set, false) {
                                self.error = Some(error.to_string());
                            }
                        }
                        self.set_active_settings_trigger(
                            &name,
                            crate::settings::ConfigTrigger::ServerConnect(addrs),
                        );
                        self.other_cfg_status = Some(i18n::tr!(
                            self.client.borrow().i18n,
                            i18n::Key::OptionsFeedbackImportedFavoriteServersCount,
                            count = added
                        ));
                    }
                }
                OTHER_CFG_REMOVE_SRV => {
                    if let Some(name) = self
                        .other_cfg_selected
                        .and_then(|i| self.other_configs.get(i))
                        .cloned()
                        && let Some(srv_idx) = self.other_cfg_srv_selected
                        && let crate::settings::ConfigTrigger::ServerConnect(mut addrs) =
                            self.active_settings_trigger(&name)
                        && srv_idx < addrs.len()
                    {
                        addrs.remove(srv_idx);
                        self.other_cfg_srv_selected = if addrs.is_empty() {
                            None
                        } else {
                            Some(srv_idx.min(addrs.len() - 1))
                        };
                        self.set_active_settings_trigger(
                            &name,
                            crate::settings::ConfigTrigger::ServerConnect(addrs),
                        );
                    }
                }
                OTHER_CFG_SRV_BASE..=OTHER_CFG_SRV_LAST => {
                    self.other_cfg_srv_selected = Some(id - OTHER_CFG_SRV_BASE);
                }
                OTHER_CFG_SET_KEY => {
                    self.other_cfg_capturing = Some(Vec::new());
                    self.other_cfg_conflict = None;
                    self.other_cfg_status = Some(
                        self.client
                            .borrow()
                            .i18n
                            .t(i18n::Key::OptionsFeedbackPressKeyOrComboEscToCancel)
                            .to_owned(),
                    );
                }
                OTHER_CFG_CLEAR_KEY => {
                    if let Some(name) = self
                        .other_cfg_selected
                        .and_then(|i| self.other_configs.get(i))
                        .cloned()
                    {
                        self.set_active_settings_trigger(
                            &name,
                            crate::settings::ConfigTrigger::Keybind(String::new()),
                        );
                        self.other_cfg_conflict = None;
                        self.other_cfg_capturing = None;
                        self.other_cfg_status = Some(i18n::tr!(
                            self.client.borrow().i18n,
                            i18n::Key::OptionsFeedbackClearedKeybindForName,
                            name = name
                        ));
                    }
                }
                OTHER_CFG_CONFLICT_OK => {
                    if let Some((name, key, _)) = self.other_cfg_conflict.take() {
                        let nice = binds::label(&key);
                        self.set_active_settings_trigger(
                            &name,
                            crate::settings::ConfigTrigger::Keybind(key),
                        );
                        self.other_cfg_status = Some(i18n::tr!(
                            self.client.borrow().i18n,
                            i18n::Key::OptionsFeedbackOverriddenKeyExecName,
                            key = nice,
                            name = name
                        ));
                    }
                }
                OTHER_CFG_CONFLICT_CANCEL => {
                    self.other_cfg_conflict = None;
                    self.other_cfg_status = Some(
                        self.client
                            .borrow()
                            .i18n
                            .t(i18n::Key::OptionsFeedbackKeybindChangeCancelled)
                            .to_owned(),
                    );
                }
                OTHER_CFG_INFO_CLOSE => {
                    self.other_cfg_srv_info = None;
                }
                OTHER_WIN_RESET => {
                    if let Some((_, draft)) = &mut self.options {
                        draft.reset_window_layouts();
                    }
                    self.client.borrow_mut().reset_window_layouts();
                    self.frame.set_layout([0.0, 0.0], [0.0, 0.0]);
                    self.keyboard_defaults_offset = [0.0; 2];
                    self.other_cfg_status = Some(
                        self.client
                            .borrow()
                            .i18n
                            .t(i18n::Key::OptionsFeedbackWindowPositionsAndSizesResetToDefaults)
                            .to_owned(),
                    );
                }
                id if self.option_combo.is_some()
                    && (COMBO_ITEMS..COMBO_ITEMS + 512).contains(&id) =>
                {
                    let was_voice_input = self.option_combo == Some(VOICE_INPUT);
                    self.pick_option_combo(id - COMBO_ITEMS);
                    if was_voice_input && self.mic_testing {
                        return Some(Action::Command(Effect::Forward("__mic_test_start".into())));
                    }
                }
                id if self.page == PAGE_KEYBOARD && (CHIPS..OPTION_TABS).contains(&id) => {
                    if let Some((line, chord)) = self.chips.get(id - CHIPS) {
                        self.selected_key = *line;
                        self.selected_chord = Some(chord.clone());
                    }
                }
                ROWS..CHIPS if self.page == PAGE_KEYBOARD => {
                    self.selected_key = id - ROWS;
                    self.selected_chord = None;
                }
                id if id == CONTROLS + 1 && self.page == PAGE_VIDEO => {
                    self.option_combo = if self.option_combo == Some(id) {
                        None
                    } else {
                        Some(id)
                    };
                    self.armed_option = None;
                    self.scroll = 0;
                }
                CONTROLS..ADV_ROWS => self.toggle_or_cycle(id),
                id if (ADV_ROWS..ADV_ROWS + ADVANCED_ROWS.len()).contains(&id) => {
                    self.toggle_or_cycle(id);
                }
                _ => {}
            },
            Kind::Servers => match id {
                id if (TABS..TABS + SERVER_TABS.len()).contains(&id) => {
                    self.page = id - TABS;
                    self.scroll = 0;
                    self.selected = None;
                    self.filter_combo = 0;
                    {
                        let mut client = self.client.borrow_mut();
                        let _ = client.set("ui_server_tab", SERVER_TABS[self.page]);
                        client.persist();
                    }
                    self.refresh();
                }
                HEADERS..=HEADER_LAST => {
                    let column = id - HEADERS;
                    self.sort.sort_by(column);
                    self.scroll = 0;
                    // A new order starts at its top.
                    self.listed.clear();
                }
                COLUMN_ITEMS..=COLUMN_ITEM_LAST => {
                    let column = id - COLUMN_ITEMS;
                    if column != NAME_COLUMN {
                        self.columns.hidden[column] = !self.columns.hidden[column];
                        self.save_columns();
                    }
                    self.column_menu = None;
                }
                COLUMNS_RESET => {
                    self.columns = Columns::default();
                    self.save_columns();
                    self.column_menu = None;
                }
                masters::OPEN => {
                    self.masters = Some(Masters::default());
                    self.filter_combo = 0;
                    self.replace("");
                    self.input.focus = Some(FIELD);
                }
                FILTERS => {
                    self.filters.open = !self.filters.open;
                    self.filter_combo = 0;
                    if self.filters.open {
                        self.replace(&self.filters.map.clone());
                    }
                }
                LATENCY_COMBO if self.filters.open => {
                    self.filter_combo = if self.filter_combo == 1 { 0 } else { 1 };
                }
                ANTICHEAT_COMBO if self.filters.open => {
                    self.filter_combo = if self.filter_combo == 2 { 0 } else { 2 };
                }
                CHECK_FULL => self.filters.not_full = !self.filters.not_full,
                CHECK_USERS => self.filters.has_users = !self.filters.has_users,
                CHECK_PASS => self.filters.no_password = !self.filters.no_password,
                CHECK_STEAM => self.filters.steam_account = !self.filters.steam_account,
                id if self.filter_combo == 1
                    && (CHOICES..CHOICES + LATENCY_OPTIONS.len()).contains(&id) =>
                {
                    self.filters.latency = id - CHOICES;
                    self.filter_combo = 0;
                }
                id if self.filter_combo == 2 && (CHOICES..CHOICES + 3).contains(&id) => {
                    self.filters.anticheat = id - CHOICES;
                    self.filter_combo = 0;
                }
                QUICK => {
                    self.error = self
                        .browser
                        .quick_refresh()
                        .err()
                        .map(|error| error.to_string());
                }
                REFRESH => {
                    if self.browser.refreshing() {
                        self.stop_refresh();
                    } else {
                        self.refresh();
                    }
                }
                ADD => {
                    let mut state = AddServer::default();
                    if let Some((offset, _)) = self.client.borrow().window_layout("add_server") {
                        state.offset = offset;
                    }
                    self.add_server = Some(state);
                    self.filter_combo = 0;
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
                    // Add Current Server — only meaningful in-game; menu keeps it inert.
                }
                OK => {
                    if let Some(address) = self.selected {
                        return self.join(address);
                    }
                }
                SERVER_MENU..=SERVER_MENU_LAST => {
                    let (_, address) = self.server_menu.take()?;
                    match id - SERVER_MENU {
                        0 => return self.join(address),
                        1 => self.show_info(address),
                        2 => self.refresh_server(address),
                        _ => {
                            let mut client = self.client.borrow_mut();
                            if self.page == SERVER_PAGE_FAVORITES {
                                client.favourites.remove(&address);
                                self.selected = None;
                            } else {
                                client.favourites.insert(address);
                            }
                            client.persist();
                        }
                    }
                }
                ROWS.. => {
                    self.selected = self.rows.get(id - ROWS).copied();
                    let address = self.selected?;
                    let now = Instant::now();
                    if self.last_click.is_some_and(|(last, at)| {
                        last == address && now.duration_since(at) < DOUBLE_CLICK
                    }) {
                        self.last_click = None;
                        return self.join(address);
                    }
                    self.last_click = Some((address, now));
                }
                _ => {}
            },
            Kind::Players if id >= ROWS => {
                if let Some(&(score_id, ..)) = self.players.get(id - ROWS) {
                    return Some(Action::Command(Effect::ToggleMute(score_id)));
                }
            }
            Kind::Create
            | Kind::Loading
            | Kind::Quit
            | Kind::Console
            | Kind::About
            | Kind::Players => {}
        }
        None
    }

    fn add_server_action(&mut self, id: usize) -> Option<Action> {
        if let SERVER_MENU..=SERVER_MENU_LAST = id {
            return self.add_server_menu(id - SERVER_MENU);
        }
        let state = self.add_server.as_mut()?;
        let [_, up, down] = add_server::SCROLL_IDS;
        match id {
            // Enter after a search adds the picked server, not a guessed port.
            OK if state.found(self.field.text()) => {
                return self.add_server_action(add_server::ADD_SELECTED);
            }
            add_server::ADD | OK => {
                if let Some(address) = state.submit(Intent::Add, self.field.text()) {
                    self.add_favourite(address);
                }
            }
            add_server::FIND => {
                state.submit(Intent::Find, self.field.text());
            }
            add_server::ADD_SELECTED => {
                // The window stays open so that more can be added.
                if let Some(address) = state.selected {
                    state.changed = true;
                    let mut client = self.client.borrow_mut();
                    client.favourites.insert(address);
                    client.persist();
                }
            }
            id if id >= add_server::ROWS => {
                let Some(&address) = state.rows.get(id - add_server::ROWS) else {
                    return None;
                };
                state.selected = Some(address);
                let now = Instant::now();
                if self.last_click.is_some_and(|(last, at)| {
                    last == address && now.duration_since(at).as_millis() < 400
                }) {
                    self.last_click = None;
                    return self.add_server_action(add_server::ADD_SELECTED);
                } else {
                    self.last_click = Some((address, now));
                }
            }
            id if id == up => state.scroll = state.scroll.saturating_sub(1),
            id if id == down => state.scroll += 1,
            add_server::CLOSE | CLOSE | CANCEL => {
                let added = state.selected.filter(|_| state.changed);
                self.close_add_server();
                if let Some(address) = added {
                    self.show_favourite(address);
                }
            }
            _ => {}
        }
        None
    }

    /// The right-click menu over a search result.
    fn add_server_menu(&mut self, item: usize) -> Option<Action> {
        let (_, address) = self.server_menu.take()?;
        let state = self.add_server.as_mut()?;
        // Joining and Game Info start from what the search already knows.
        if let Some(server) = state.server(address) {
            self.browser.servers.insert(address, server);
        }
        match item {
            0 => return self.join(address),
            1 => self.show_info(address),
            2 => {
                if let Err(error) = state.refresh_server(address) {
                    self.error = Some(error.to_string());
                }
            }
            _ => {
                state.changed = true;
                let mut client = self.client.borrow_mut();
                if !client.favourites.remove(&address) {
                    client.favourites.insert(address);
                }
                client.persist();
            }
        }
        None
    }

    fn close_add_server(&mut self) {
        self.add_server = None;
        if self.filters.open {
            self.replace(&self.filters.map.clone());
        }
        self.input.focus = None;
    }

    /// Switches to Favorites with the server selected.
    fn show_favourite(&mut self, address: SocketAddr) {
        self.selected = Some(address);
        self.page = SERVER_PAGE_FAVORITES;
        self.refresh();
    }

    fn add_favourite(&mut self, address: SocketAddr) {
        {
            let mut client = self.client.borrow_mut();
            client.favourites.insert(address);
            client.persist();
        }
        self.remember_server(address);
        self.close_add_server();
        self.show_favourite(address);
    }

    fn masters_action(&mut self, id: usize) {
        let Some(state) = &mut self.masters else {
            return;
        };
        let mut list = master_list(&self.client.borrow());
        let [_, up, down] = masters::SCROLL_IDS;
        let mut edited = false;
        match id {
            masters::ADD | OK => match masters::normalize(self.field.text()) {
                Some(address) => {
                    state.error = None;
                    if !list.contains(&address) {
                        list.push(address);
                        edited = true;
                    }
                    state.selected = None;
                    state.scroll = Masters::max_scroll(list.len());
                    self.replace("");
                }
                None => state.error = Some(i18n::Key::ServersInvalidMasterAddress),
            },
            masters::REMOVE => {
                if let Some(index) = state.selected.take()
                    && index < list.len()
                    && list.len() > 1
                {
                    list.remove(index);
                    edited = true;
                }
            }
            masters::DEFAULTS => {
                list = crate::server_browser::DEFAULT_MASTERS
                    .iter()
                    .map(|&master| master.into())
                    .collect();
                state.selected = None;
                edited = true;
            }
            id if id >= masters::ROWS => state.selected = Some(id - masters::ROWS),
            id if id == up => state.scroll = state.scroll.saturating_sub(1),
            id if id == down => state.scroll += 1,
            masters::CLOSE | CLOSE | CANCEL => {
                let changed = state.changed;
                self.masters = None;
                if self.filters.open {
                    self.replace(&self.filters.map.clone());
                }
                self.input.focus = None;
                if changed && self.page == SERVER_PAGE_INTERNET {
                    self.refresh();
                }
                return;
            }
            _ => {}
        }
        if edited {
            if let Some(state) = &mut self.masters {
                state.changed = true;
            }
            let mut client = self.client.borrow_mut();
            // The built-in list is not written out, so later updates apply.
            let defaults = list.iter().eq(crate::server_browser::DEFAULT_MASTERS);
            client.masters = if defaults { Vec::new() } else { list };
            client.persist();
        }
    }

    fn connect(&mut self, address: SocketAddr) -> Action {
        self.remember_server(address);
        Action::Command(Effect::Connect(address))
    }

    /// Connects, or opens Game Info: with Auto-Retry when the server is full,
    /// under the password question when it is protected.
    fn join(&mut self, address: SocketAddr) -> Option<Action> {
        let (full, protected) = self
            .browser
            .servers
            .get(&address)
            .map_or((false, false), |(info, _)| {
                (info.players >= info.capacity, info.password)
            });
        if full || protected {
            self.show_info(address);
            if !full {
                self.open_password(false);
            }
            return None;
        }
        Some(self.connect(address))
    }

    /// Shows Game Info with the password question after a server's refusal.
    pub(super) fn ask_password(&mut self, address: SocketAddr, wrong: bool) {
        self.show_info(address);
        self.open_password(wrong);
    }

    fn open_password(&mut self, wrong: bool) {
        let Some(info) = &mut self.game_info else {
            return;
        };
        let saved = self
            .client
            .borrow()
            .server_password(info.watch.address)
            .to_owned();
        let previous = match info.password.take() {
            Some(prompt) => prompt.previous,
            None => self.field.text().to_owned(),
        };
        info.password = Some(PasswordPrompt { wrong, previous });
        info.retry = false;
        self.replace(&saved);
        self.field.select_all();
        self.input.focus = Some(FIELD);
        self.caret = Instant::now();
    }

    fn close_password(&mut self) {
        if let Some(prompt) = self
            .game_info
            .as_mut()
            .and_then(|info| info.password.take())
        {
            self.replace(&prompt.previous);
            self.input.focus = None;
        }
    }

    /// The password question is up in the mounted window.
    fn prompting(&self) -> bool {
        self.game_info_owner == self.kind
            && self
                .game_info
                .as_ref()
                .is_some_and(|info| info.password.is_some())
    }

    fn password_action(&mut self, id: usize) -> Option<Action> {
        match id {
            FIELD | OK | password::CONNECT if !self.field.text().is_empty() => {
                let address = self.game_info.as_ref()?.watch.address;
                let typed = self.field.text().to_owned();
                self.client
                    .borrow_mut()
                    .set_server_password(address, &typed);
                self.close_password();
                Some(self.connect(address))
            }
            CLOSE | CANCEL | password::CLOSE | password::CANCEL => {
                self.close_password();
                None
            }
            _ => None,
        }
    }

    fn show_info(&mut self, address: SocketAddr) {
        match GameInfo::open(address) {
            Ok(mut info) => {
                // Show what the list already knows until the server answers.
                info.watch.info = self.browser.servers.get(&address).cloned();
                if let Some((offset, _)) = self.client.borrow().window_layout("game_info") {
                    info.offset = offset;
                }
                self.game_info = Some(info);
                self.game_info_owner = self.kind;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    /// Per-frame work that can end in an action: Auto-Retry joining.
    pub fn poll(&mut self) -> Option<Action> {
        let info = self.game_info.as_mut()?;
        let join = info.poll();
        let address = info.watch.address;
        if let Some(server) = &info.watch.info {
            self.browser.servers.insert(address, server.clone());
        }
        if !join {
            return None;
        }
        if info.protected() && self.client.borrow().server_password(address).is_empty() {
            let owner = self.game_info_owner?;
            self.with_window(owner, |u| u.open_password(false));
            return None;
        }
        Some(self.connect(address))
    }

    fn refresh_server(&mut self, address: SocketAddr) {
        if let Err(error) = self.browser.refresh_server(address) {
            self.error = Some(error.to_string());
        }
    }

    fn remember_server(&mut self, address: SocketAddr) {
        self.recent_servers.retain(|entry| *entry != address);
        self.recent_servers.insert(0, address);
        self.recent_servers.truncate(32);
    }

    fn history_servers(&self) -> Vec<SocketAddr> {
        self.recent_servers.clone()
    }

    fn key_action(&mut self, id: usize) {
        let Some((command, _)) = self.key_rows.get(self.selected_key) else {
            return;
        };
        if command == "blank" {
            return;
        }
        let command = command.clone();
        let Some((_, draft)) = &mut self.options else {
            return;
        };
        // The selected plate, or the command's first key.
        let current = self
            .selected_chord
            .clone()
            .filter(|chord| draft.bound_to(chord) == Some(command.as_str()))
            .or_else(|| draft.keys_for(&command).next().map(str::to_owned));
        if id == CLEAR_KEY {
            if let Some(chord) = current {
                draft.remove_chord(&chord);
                self.selected_chord = None;
                self.bind_note = None;
            }
            return;
        }
        self.binding = Some(Capture {
            command,
            replace: current.filter(|_| id == EDIT_KEY),
            keys: Vec::new(),
        });
        self.input.focus = None;
    }

    fn capture_down(&mut self, key: &str) {
        if let Some(capture) = &mut self.binding {
            let key = key.to_ascii_lowercase();
            if !capture.keys.contains(&key) && capture.keys.len() < 4 {
                capture.keys.push(key);
            }
        }
    }

    /// The first release of a recorded key finishes the combination.
    fn capture_up(&mut self, key: &str) {
        let key = key.to_ascii_lowercase();
        if self
            .binding
            .as_ref()
            .is_none_or(|capture| !capture.keys.contains(&key))
        {
            return;
        }
        let Some(capture) = self.binding.take() else {
            return;
        };
        let Some((_, draft)) = &mut self.options else {
            return;
        };
        let chord = binds::normalize(&capture.keys.join("+"));
        let name = |command: &str| {
            self.key_rows
                .iter()
                .find(|(c, _)| c == command)
                .map_or_else(|| command.to_owned(), |(_, label)| label.clone())
        };
        let taken = draft
            .bound_to(&chord)
            .filter(|&other| other != capture.command)
            .map(&name);
        draft.set_bind(&chord, &capture.command, capture.replace.as_deref());
        let mut notes = Vec::new();
        if let Some(other) = taken {
            notes.push(i18n::tr!(
                self.client.borrow().i18n,
                i18n::Key::OptionsFeedbackKeyWasTakenFromAction,
                key = binds::label(&chord),
                action = other
            ));
        }
        let mut keys: Vec<&str> = chord.split('+').collect();
        let trigger = keys.pop().unwrap_or_default();
        if !keys.is_empty()
            && let Some(other) = draft.binding(trigger).filter(|&c| c != capture.command)
        {
            notes.push(i18n::tr!(
                self.client.borrow().i18n,
                i18n::Key::OptionsFeedbackActionIsOffWhileKeysIsHeld,
                action = name(other),
                keys = binds::label(&keys.join("+"))
            ));
        }
        self.bind_note = (!notes.is_empty()).then(|| notes.join(" "));
        self.selected_chord = Some(chord);
    }

    /// A key that has no separate release, such as the wheel.
    fn bind(&mut self, key: &str) {
        self.capture_down(key);
        self.capture_up(key);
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
                    if let Some(capture) = &mut self.binding {
                        capture.keys.clear();
                    }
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

    fn rect_contains(r: Rect, p: [f32; 2]) -> bool {
        r.w > 0.0
            && r.h > 0.0
            && p[0] >= r.x
            && p[0] <= r.x + r.w
            && p[1] >= r.y
            && p[1] <= r.y + r.h
    }

    fn window_contains(&self, kind: Kind, point: [f32; 2]) -> bool {
        let (bounds, overlays, targets) = if self.kind == Some(kind) {
            (
                self.bounds,
                self.overlay_bounds.as_slice(),
                self.targets.as_slice(),
            )
        } else if let Some(slot) = &self.slots[kind.index()] {
            (
                slot.bounds,
                slot.overlay_bounds.as_slice(),
                slot.targets.as_slice(),
            )
        } else {
            return false;
        };
        Self::rect_contains(bounds, point)
            || overlays.iter().any(|&r| Self::rect_contains(r, point))
            || targets.iter().any(|t| Self::rect_contains(t.clip, point))
    }

    pub fn hit_window(&self, point: [f32; 2]) -> Option<Kind> {
        self.z_order
            .iter()
            .rev()
            .copied()
            .find(|&kind| self.window_contains(kind, point))
    }

    pub fn is_dragging(&self) -> bool {
        self.frame.is_dragging()
            || self.mouse_drag.is_some()
            || self.console_selecting
            || self.add_server.as_ref().is_some_and(|s| s.grab.is_some())
            || self
                .game_info
                .as_ref()
                .is_some_and(|g| g.grab.is_some() || g.selecting)
            || self.advanced.as_ref().is_some_and(|a| a.grab.is_some())
            || self.keyboard_defaults_grab.is_some()
    }

    pub fn point_hits_any_window(&self) -> bool {
        self.has_modal() || self.is_dragging() || self.hit_window(self.point).is_some()
    }

    pub fn leave(&mut self) {
        self.input.leave();
    }

    pub fn event(&mut self, event: &WindowEvent) -> Option<Action> {
        self.kind?;
        if let WindowEvent::MouseInput {
            state: ElementState::Pressed,
            ..
        } = event
            && !self.has_modal()
            && !self.binding_key()
            && !self.is_dragging()
            && let Some(hit) = self.hit_window(self.point)
            && Some(hit) != self.kind
        {
            self.bring_to_front(hit);
            self.input.motion(self.point, &self.targets);
        }
        match event {
            WindowEvent::CursorMoved { .. } => {
                self.input.motion(self.point, &self.targets);
                self.arm_map(self.input.hover);
                self.frame.motion(self.point);
                if self.console_selecting
                    && let Some(pos) = self.console_hit(self.point)
                    && let Some((_, end)) = &mut self.console_sel
                {
                    *end = pos;
                }
                if let Some(state) = &mut self.add_server
                    && let Some((from, offset)) = state.grab
                {
                    state.offset = std::array::from_fn(|i| offset[i] + self.point[i] - from[i]);
                }
                if let Some(info) = &mut self.game_info
                    && let Some((from, offset)) = info.grab
                {
                    info.offset = std::array::from_fn(|i| offset[i] + self.point[i] - from[i]);
                }
                if let Some(advanced) = &mut self.advanced
                    && let Some((from, offset)) = advanced.grab
                {
                    advanced.offset = std::array::from_fn(|i| offset[i] + self.point[i] - from[i]);
                }
                if let Some((from, offset)) = self.keyboard_defaults_grab {
                    self.keyboard_defaults_offset =
                        std::array::from_fn(|i| offset[i] + self.point[i] - from[i]);
                }
                if let Some(hover) = self.input.hover
                    && self.option_combo.is_some()
                    && (COMBO_ITEMS..COMBO_ITEMS + 512).contains(&hover)
                {
                    self.armed_option = Some(hover - COMBO_ITEMS);
                }
                if self.game_info.as_ref().is_some_and(|info| info.selecting) {
                    let index = self.address_index();
                    if let Some(info) = &mut self.game_info {
                        info.selection.1 = index;
                    }
                }
                if let Some(moving) = &mut self.moving {
                    moving.dragged |= (self.point[0] - moving.from).abs() >= MOVE_THRESHOLD;
                }
                if let Some(id) = self.mouse_drag {
                    if (GRIPS..=GRIP_LAST).contains(&id) {
                        let (x, columns) = self.grabbed;
                        self.columns =
                            columns.dragged(id - GRIPS, self.point[0] - x, self.header.w);
                    } else if id == FIELD {
                        self.move_caret(true);
                    } else {
                        self.drag_control(id);
                    }
                }
            }
            WindowEvent::CursorLeft { .. } => self.input.leave(),
            WindowEvent::MouseWheel { .. } if self.prompting() => {}
            WindowEvent::MouseInput { button, .. }
                if self.prompting() && *button != MouseButton::Left => {}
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
                let is_servers = matches!(self.kind, Some(Kind::Servers));
                let is_options = matches!(self.kind, Some(Kind::Options));
                if self.game_info_owner == self.kind
                    && let Some(info) = &mut self.game_info
                {
                    info.scroll = info
                        .scroll
                        .saturating_add_signed(amount.round() as isize)
                        .min(info.max_scroll());
                    return None;
                }
                if is_servers {
                    self.server_menu = None;
                    if let Some(state) = &mut self.add_server
                        && self.game_info_owner != Some(Kind::Servers)
                    {
                        state.scroll = state.scroll.saturating_add_signed(amount.round() as isize);
                        return None;
                    }
                    if let Some(state) = &mut self.masters {
                        state.scroll = state.scroll.saturating_add_signed(amount.round() as isize);
                        return None;
                    }
                }
                let _ = is_options;
                self.scroll = self
                    .scroll
                    .saturating_add_signed(amount.round() as isize)
                    .min(self.max_scroll);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let down = *state == ElementState::Pressed;
                if self.binding.is_some()
                    && (*button != MouseButton::Left
                        || !matches!(self.input.hover, Some(OK | CANCEL | CLOSE)))
                {
                    let key = crate::settings::mouse_key(*button);
                    if down {
                        self.capture_down(&key);
                    } else {
                        self.capture_up(&key);
                    }
                    return None;
                }
                // Right click on a key plate removes it.
                if *button == MouseButton::Right
                    && down
                    && matches!(self.kind, Some(Kind::Options))
                    && self.page == PAGE_KEYBOARD
                    && !self.keyboard_defaults
                    && let Some((line, chord)) = self
                        .input
                        .hover
                        .and_then(|id| id.checked_sub(CHIPS))
                        .and_then(|n| self.chips.get(n))
                        .cloned()
                {
                    self.selected_key = line;
                    self.selected_chord = Some(chord);
                    self.key_action(CLEAR_KEY);
                }
                // Right click on an attached server IP in Options -> Other -> Configs opens Server Info.
                if *button == MouseButton::Right
                    && down
                    && matches!(self.kind, Some(Kind::Options))
                    && self.page == PAGE_OTHER
                    && self.other_cat == OTHER_CAT_CONFIGS
                    && let Some(hover_id) = self.input.hover
                    && (OTHER_CFG_SRV_BASE..=OTHER_CFG_SRV_LAST).contains(&hover_id)
                {
                    let s_idx = hover_id - OTHER_CFG_SRV_BASE;
                    if let Some(name) = self
                        .other_cfg_selected
                        .and_then(|i| self.other_configs.get(i))
                        .cloned()
                        && let crate::settings::ConfigTrigger::ServerConnect(addrs) =
                            self.active_settings_trigger(&name)
                        && let Some(&addr) = addrs.get(s_idx)
                    {
                        self.other_cfg_srv_selected = Some(s_idx);
                        self.show_info(addr);
                    }
                }
                if *button == MouseButton::Right
                    && down
                    && matches!(self.kind, Some(Kind::Servers))
                    && self.game_info_owner != Some(Kind::Servers)
                    && self.masters.is_none()
                {
                    let [x, y] = self.point;
                    let header = self.header;
                    // The Add Server results have rows but no column menu.
                    let adding = self.add_server.as_ref();
                    let inside = adding.is_none()
                        && x >= header.x
                        && x < header.x + header.w
                        && y >= header.y
                        && y < header.y + header.h;
                    self.column_menu = inside.then_some(self.point);
                    self.filter_combo = 0;
                    // On a row: select it and open its menu.
                    self.server_menu = self
                        .input
                        .hover
                        .filter(|_| !inside)
                        .and_then(|id| match adding {
                            Some(state) => state.rows.get(id.checked_sub(add_server::ROWS)?),
                            None => self.rows.get(id.checked_sub(ROWS)?),
                        })
                        .copied()
                        .map(|address| (self.point, address));
                    if let Some((_, address)) = self.server_menu {
                        match &mut self.add_server {
                            Some(state) => state.selected = Some(address),
                            None => self.selected = Some(address),
                        }
                    }
                }
                if *button != MouseButton::Left {
                    return None;
                }
                if matches!(self.kind, Some(Kind::Console)) {
                    let [x, y] = self.point;
                    let w = self.console_well;
                    let inside = x >= w.x && x < w.x + w.w && y >= w.y && y < w.y + w.h;
                    if down {
                        if inside {
                            if let Some(pos) = self.console_hit(self.point) {
                                self.console_sel = Some((pos, pos));
                                self.console_selecting = true;
                            }
                        } else {
                            self.console_sel = None;
                            self.console_selecting = false;
                        }
                    } else if self.console_selecting {
                        self.console_selecting = false;
                        if let Some((a, b)) = self.console_sel
                            && a == b
                        {
                            self.console_sel = None;
                        }
                    }
                }
                if down
                    && !matches!(
                        self.input.hover,
                        Some(COLUMN_ITEMS..=COLUMN_ITEM_LAST | COLUMNS_RESET)
                    )
                {
                    self.column_menu = None;
                }
                if down && !matches!(self.input.hover, Some(SERVER_MENU..=SERVER_MENU_LAST)) {
                    self.server_menu = None;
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
                if down && self.filter_combo != 0 {
                    let inside = matches!(
                        self.input.hover,
                        Some(
                            LATENCY_COMBO
                                | ANTICHEAT_COMBO
                                | SCROLL
                                | SCROLL_UP
                                | SCROLL_DOWN
                                | CHOICES..=60
                        )
                    );
                    if !inside {
                        self.filter_combo = 0;
                    }
                }
                if down && self.option_combo.is_some() {
                    let inside = matches!(
                        self.input.hover,
                        Some(
                            LOGO | LOGO_COLOR
                                | OTHER_LANGUAGE_COMBO
                                | CROSSHAIR_SIZE
                                | CROSSHAIR_COLOR
                                | SCROLL
                                | SCROLL_UP
                                | SCROLL_DOWN
                        )
                    ) || self.input.hover.is_some_and(|id| {
                        (COMBO_ITEMS..COMBO_ITEMS + 512).contains(&id)
                            || (CONTROLS..ADV_ROWS).contains(&id)
                            || (ADV_ROWS..ADV_ROWS + ADVANCED_ROWS.len()).contains(&id)
                    });
                    if !inside {
                        self.option_combo = None;
                        self.armed_option = None;
                    }
                }
                let activated = self.input.button(down);
                if matches!(self.kind, Some(Kind::Options))
                    && let Some(advanced) = &mut self.advanced
                {
                    if !down && advanced.grab.is_some() {
                        self.client.borrow_mut().set_window_layout(
                            "advanced",
                            advanced.offset,
                            [0.0; 2],
                        );
                    }
                    advanced.grab = (down && self.input.hover == Some(ADV_DRAG))
                        .then_some((self.point, advanced.offset));
                    if down {
                        return None;
                    }
                }
                if matches!(self.kind, Some(Kind::Options)) && self.keyboard_defaults {
                    if !down && self.keyboard_defaults_grab.is_some() {
                        self.client.borrow_mut().set_window_layout(
                            "keyboard_defaults",
                            self.keyboard_defaults_offset,
                            [0.0; 2],
                        );
                    }
                    self.keyboard_defaults_grab = (down
                        && self.input.hover == Some(KB_DEFAULTS_DRAG))
                    .then_some((self.point, self.keyboard_defaults_offset));
                    if down {
                        return None;
                    }
                }
                if self.game_info_owner == self.kind
                    && !self.prompting()
                    && let Some(info) = &mut self.game_info
                {
                    if !down && info.grab.is_some() {
                        self.client.borrow_mut().set_window_layout(
                            "game_info",
                            info.offset,
                            [0.0; 2],
                        );
                    }
                    info.grab = (down && self.input.hover == Some(game_info::DRAG))
                        .then_some((self.point, info.offset));
                    if !down && std::mem::take(&mut info.selecting) {
                        // A plain click selects the whole address.
                        if info.selection.0 == info.selection.1 {
                            info.selection = (0, info.watch.address.to_string().len());
                        }
                    }
                    if down {
                        info.selection = (0, 0);
                        if self.input.hover == Some(game_info::ADDRESS) {
                            let index = self.address_index();
                            if let Some(info) = &mut self.game_info {
                                info.selecting = true;
                                info.selection = (index, index);
                            }
                        }
                        // Nothing underneath may start a drag or switch tabs.
                        return None;
                    }
                }
                if matches!(self.kind, Some(Kind::Servers))
                    && let Some(state) = &mut self.add_server
                {
                    if !down && state.grab.is_some() {
                        self.client.borrow_mut().set_window_layout(
                            "add_server",
                            state.offset,
                            [0.0; 2],
                        );
                    }
                    state.grab = (down && self.input.hover == Some(add_server::DRAG))
                        .then_some((self.point, state.offset));
                }
                if down
                    && matches!(self.kind, Some(Kind::Servers))
                    && (self.masters.is_some() || self.add_server.is_some())
                    && self.input.hover != Some(FIELD)
                {
                    // Nothing underneath may start a drag or switch tabs.
                    return None;
                }
                if down {
                    // Property sheet tabs switch on press, not on release.
                    if let Some(id) = self.input.hover.filter(|&id| self.is_tab(id)) {
                        return self.action(id);
                    }
                    match self.input.hover {
                        Some(id @ (DRAG | RESIZE)) => self.frame.grab(id == RESIZE, self.point),
                        Some(id) if id == SCROLL || self.is_option_slider(id) => {
                            self.mouse_drag = Some(id);
                            self.drag_control(id);
                        }
                        Some(id @ GRIPS..=GRIP_LAST) => {
                            self.mouse_drag = Some(id);
                            self.grabbed = (self.point[0], self.columns);
                        }
                        Some(id @ HEADERS..=HEADER_LAST)
                            if matches!(self.kind, Some(Kind::Servers)) =>
                        {
                            self.moving = Some(Moving {
                                column: id - HEADERS,
                                from: self.point[0],
                                dragged: false,
                            });
                        }
                        Some(FIELD) => {
                            self.mouse_drag = Some(FIELD);
                            self.move_caret(self.shift);
                        }
                        _ => {}
                    }
                } else {
                    if self
                        .mouse_drag
                        .is_some_and(|id| (GRIPS..=GRIP_LAST).contains(&id))
                    {
                        self.save_columns();
                    }
                    let moving = self.moving.take().filter(|moving| moving.dragged);
                    self.end_drag();
                    if let Some(moving) = moving {
                        let slot = self
                            .columns
                            .slot(self.point[0] - self.header.x, self.header.w);
                        let columns = self.columns.moved(moving.column, slot);
                        if columns != self.columns {
                            self.columns = columns;
                            self.save_columns();
                        }
                        return None;
                    }
                    if let Some(id) =
                        activated.filter(|&id| !matches!(id, FIELD | SCROLL) && !self.is_tab(id))
                    {
                        return self.action(id);
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                return self.key(event);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    self.capture_up(&format!("{code:?}"));
                    if let Some(keys) = self.other_cfg_capturing.take() {
                        if !keys.is_empty()
                            && let Some(name) = self
                                .other_cfg_selected
                                .and_then(|i| self.other_configs.get(i))
                                .cloned()
                        {
                            let chord = binds::normalize(&keys.join("+"));
                            let nice = binds::label(&chord);
                            let exec_cmd = format!("exec {name}");
                            let existing = if let Some((_, draft)) = &self.options {
                                draft
                                    .binds()
                                    .iter()
                                    .find(|(k, c)| {
                                        k.eq_ignore_ascii_case(&chord)
                                            && !c.eq_ignore_ascii_case(&exec_cmd)
                                    })
                                    .map(|(_, c)| c.clone())
                            } else {
                                self.client
                                    .borrow()
                                    .binds()
                                    .iter()
                                    .find(|(k, c)| {
                                        k.eq_ignore_ascii_case(&chord)
                                            && !c.eq_ignore_ascii_case(&exec_cmd)
                                    })
                                    .map(|(_, c)| c.clone())
                            };
                            if let Some(old_cmd) = existing {
                                self.other_cfg_conflict = Some((name, chord, old_cmd));
                                self.other_cfg_status = None;
                            } else {
                                self.set_active_settings_trigger(
                                    &name,
                                    crate::settings::ConfigTrigger::Keybind(chord),
                                );
                                self.other_cfg_status = Some(i18n::tr!(
                                    self.client.borrow().i18n,
                                    i18n::Key::OptionsFeedbackBoundKeyExecName,
                                    key = nice,
                                    name = name
                                ));
                            }
                        } else if keys.is_empty() {
                            self.other_cfg_capturing = Some(keys);
                        }
                    }
                }
            }
            _ => {}
        }
        None
    }

    pub fn cursor(&self) -> winit::window::CursorIcon {
        if self.game_info.as_ref().is_some_and(|info| info.selecting)
            || self.input.hover == Some(game_info::ADDRESS)
        {
            return winit::window::CursorIcon::Text;
        }
        if self.input.pressed == Some(RESIZE)
            || (self.input.pressed.is_none() && self.input.hover == Some(RESIZE))
        {
            return winit::window::CursorIcon::NwseResize;
        }
        if self.moving.is_some_and(|moving| moving.dragged) {
            return winit::window::CursorIcon::Move;
        }
        let grip = |id: Option<usize>| id.is_some_and(|id| (GRIPS..=GRIP_LAST).contains(&id));
        if grip(self.mouse_drag) || (self.mouse_drag.is_none() && grip(self.input.hover)) {
            winit::window::CursorIcon::ColResize
        } else {
            winit::window::CursorIcon::Default
        }
    }

    fn save_columns(&mut self) {
        let mut client = self.client.borrow_mut();
        let _ = client.set("ui_server_columns", &self.columns.encode());
        let _ = client.set("ui_server_column_order", &self.columns.encode_order());
        client.persist();
    }

    pub fn binding_key(&self) -> bool {
        self.binding.is_some() || self.other_cfg_capturing.is_some()
    }

    fn key(&mut self, event: &KeyEvent) -> Option<Action> {
        let PhysicalKey::Code(code) = event.physical_key else {
            return None;
        };
        if let Some(keys) = &mut self.other_cfg_capturing {
            if !event.repeat {
                if code == KeyCode::Escape {
                    self.other_cfg_capturing = None;
                    self.other_cfg_status = Some(
                        self.client
                            .borrow()
                            .i18n
                            .t(i18n::Key::OptionsFeedbackKeybindCaptureCancelled)
                            .to_owned(),
                    );
                } else {
                    let key_name = binds::normalize(&format!("{code:?}"));
                    if !keys.iter().any(|k| k.eq_ignore_ascii_case(&key_name)) {
                        keys.push(key_name);
                    }
                }
            }
            return None;
        }
        if self.binding.is_some() {
            if !event.repeat {
                if code == KeyCode::Escape {
                    self.binding = None;
                } else {
                    self.capture_down(&format!("{code:?}"));
                }
            }
            return None;
        }
        if matches!(self.kind, Some(Kind::Create))
            && self.page != CREATE_PAGE_GAME
            && (self.combo || self.input.focus == Some(MAP))
            && !self.control
            && self.type_map(code, event.text.as_deref())
        {
            return None;
        }
        if self.control
            && !self.prompting()
            && let Some(info) = &mut self.game_info
        {
            let address = info.watch.address.to_string();
            match code {
                KeyCode::KeyA => info.selection = (0, address.len()),
                // With nothing selected, Ctrl+C still takes the whole address.
                KeyCode::KeyC => {
                    let range = info.selected();
                    let text = if range.is_empty() {
                        address
                    } else {
                        address[range].to_owned()
                    };
                    self.copy(text);
                }
                _ => {}
            }
            return None;
        }
        let console = matches!(self.kind, Some(Kind::Console));
        let field = self.input.focus == Some(FIELD);
        match code {
            KeyCode::Escape => {
                if !event.repeat {
                    if matches!(self.kind, Some(Kind::Create)) && self.combo {
                        self.combo = false;
                    } else if matches!(self.kind, Some(Kind::Options))
                        && self.option_combo.is_some()
                    {
                        self.option_combo = None;
                        self.armed_option = None;
                    } else if matches!(self.kind, Some(Kind::Options)) && self.keyboard_defaults {
                        self.keyboard_defaults = false;
                    } else if matches!(self.kind, Some(Kind::Options)) && self.advanced.is_some() {
                        let _ = self.advanced_action(ADV_CANCEL);
                    } else if self.moving.take().is_some() {
                        // The release must not sort either.
                        self.input.pressed = None;
                    } else if self.prompting() {
                        self.close_password();
                    } else if matches!(self.kind, Some(Kind::Servers)) && self.server_menu.is_some()
                    {
                        self.server_menu = None;
                    } else if self.game_info_owner == self.kind && self.game_info.is_some() {
                        self.game_info = None;
                        self.game_info_owner = None;
                    } else if matches!(self.kind, Some(Kind::Servers)) && self.column_menu.is_some()
                    {
                        self.column_menu = None;
                    } else if matches!(self.kind, Some(Kind::Servers)) && self.filter_combo != 0 {
                        self.filter_combo = 0;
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
            KeyCode::Tab => {
                self.input.cycle(&self.targets, self.shift);
                self.arm_map(self.input.focus);
            }
            KeyCode::Delete
                if !field
                    && matches!(self.kind, Some(Kind::Options))
                    && self.page == PAGE_KEYBOARD =>
            {
                self.key_action(CLEAR_KEY);
            }
            // Enter in the search box must not close Options.
            KeyCode::Enter | KeyCode::NumpadEnter
                if field && self.option_field == SEARCH && self.page == PAGE_KEYBOARD => {}
            KeyCode::Enter | KeyCode::NumpadEnter if !event.repeat => {
                let id = self
                    .input
                    .focus
                    .unwrap_or(if matches!(self.kind, Some(Kind::Loading)) {
                        CANCEL
                    } else {
                        OK
                    });
                let entry = self.add_server.is_some() || self.masters.is_some();
                return self.action(if entry && id == FIELD { OK } else { id });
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
            KeyCode::KeyC
                if console && self.control && (!field || self.field.selection().is_empty()) =>
            {
                if let Some(text) = self.console_selected_text() {
                    self.copy(text);
                }
            }
            KeyCode::Home | KeyCode::End if console && (!field || self.control) => {
                self.scroll = if code == KeyCode::Home {
                    self.max_scroll
                } else {
                    0
                };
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
                if matches!(code, KeyCode::ArrowUp | KeyCode::ArrowDown)
                    && self.step_server(code == KeyCode::ArrowUp)
                {
                    return None;
                }
                if !self
                    .input
                    .focus
                    .is_some_and(|id| self.adjust(id, direction))
                {
                    self.input.cycle(&self.targets, direction < 0.0);
                    self.arm_map(self.input.focus);
                    if let Some(index) = self.input.focus.and_then(|id| id.checked_sub(ROWS))
                        && matches!(self.kind, Some(Kind::Servers))
                        && self.add_server.is_none()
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

    /// Move the server selection by one, scrolling to keep it in view. False
    /// when no server row has focus or the list ends there.
    fn step_server(&mut self, up: bool) -> bool {
        if !matches!(self.kind, Some(Kind::Servers)) || self.add_server.is_some() {
            return false;
        }
        let shown = self.rows.len();
        let Some(row) = self
            .input
            .focus
            .and_then(|id| id.checked_sub(ROWS))
            .filter(|&row| row < shown)
        else {
            return false;
        };
        // The wheel scrolls under the focused row, so go by the highlight.
        let current = self
            .selected
            .and_then(|address| self.listed.iter().position(|&a| a == address))
            .unwrap_or(self.scroll + row);
        let next = if up {
            current.checked_sub(1)
        } else {
            Some(current + 1)
        };
        let Some(next) = next.filter(|&next| next < self.listed.len()) else {
            return false;
        };
        self.scroll = self.scroll.clamp((next + 1).saturating_sub(shown), next);
        // Another key may arrive before the next paint.
        self.rows = self.listed[self.scroll..self.scroll + shown].to_vec();
        self.input.focus = Some(ROWS + next - self.scroll);
        self.selected = Some(self.listed[next]);
        true
    }

    /// Move the list highlight to the row under the pointer or keyboard focus.
    fn arm_map(&mut self, target: Option<usize>) {
        if matches!(self.kind, Some(Kind::Create))
            && self.combo
            && let Some(row) = target.and_then(|id| id.checked_sub(ROWS))
        {
            self.armed_map = Some(row);
            self.typed.clear();
        }
    }

    /// Select the map matching what has been typed; false if the key is not text.
    fn type_map(&mut self, code: KeyCode, text: Option<&str>) -> bool {
        if self.typed_at.elapsed() > TYPE_AHEAD_PAUSE {
            self.typed.clear();
        }
        if code == KeyCode::Backspace && !self.typed.is_empty() {
            self.typed.pop();
        } else {
            let text = text.unwrap_or_default();
            if text.is_empty() || !text.chars().all(|c| c.is_ascii_graphic()) {
                return false;
            }
            self.typed.push_str(text);
        }
        self.typed_at = Instant::now();
        let found = find_map(&self.maps, &self.typed);
        // Nothing matches: drop the selection back to the random entry.
        self.map_index = found.map_or(0, |index| index + 1);
        self.armed_map = found.map(|_| self.map_index);
        if found.is_some() {
            self.scroll = self.map_index.saturating_sub(1);
        }
        self.input.focus = Some(MAP);
        true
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
                        let text = self.field.text()[selection].to_owned();
                        self.copy(text);
                        if code == KeyCode::KeyX {
                            self.field.delete(false);
                        }
                    }
                }
                KeyCode::KeyV if self.control => {
                    let text = self.paste();
                    self.field.insert(&text);
                }
                _ if !self.control => {
                    if let Some(text) = &event.text {
                        self.field.insert(text);
                    }
                }
                _ => {}
            }
        }
    }

    fn system_clipboard(&mut self) -> Option<&mut arboard::Clipboard> {
        // Tests must not touch the desktop's clipboard.
        if cfg!(test) {
            return None;
        }
        if self.system_clipboard.is_none() {
            self.system_clipboard = arboard::Clipboard::new().ok();
        }
        self.system_clipboard.as_mut()
    }

    fn copy(&mut self, text: String) {
        if let Some(clipboard) = self.system_clipboard()
            && let Err(error) = clipboard.set_text(text.clone())
        {
            eprintln!("clipboard: {error}");
        }
        self.clipboard = text;
    }

    fn console_hit(&self, point: [f32; 2]) -> Option<(usize, usize)> {
        if self.console_lines.is_empty() {
            return None;
        }
        let row = ((point[1] - self.console_well.y) / 18.0)
            .floor()
            .clamp(0.0, (self.console_lines.len() - 1) as f32) as usize;
        let line = &self.console_lines[row];
        let char_idx = ((point[0] - self.console_well.x) / 7.5).max(0.0).round() as usize;
        let byte = line
            .char_indices()
            .nth(char_idx)
            .map_or(line.len(), |(i, _)| i);
        Some((row, byte))
    }

    fn console_selected_text(&self) -> Option<String> {
        let (a, b) = self.console_sel?;
        if a == b || self.console_lines.is_empty() {
            return None;
        }
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        let last = end.0.min(self.console_lines.len() - 1);
        let mut out = Vec::new();
        for row in start.0..=last {
            let line = &self.console_lines[row];
            let lo = if row == start.0 {
                start.1.min(line.len())
            } else {
                0
            };
            let hi = if row == end.0 {
                end.1.min(line.len())
            } else {
                line.len()
            };
            if lo <= hi && line.is_char_boundary(lo) && line.is_char_boundary(hi) {
                out.push(&line[lo..hi]);
            }
        }
        (!out.is_empty()).then(|| out.join("\n"))
    }

    fn paste(&mut self) -> String {
        let system = self
            .system_clipboard()
            .and_then(|clipboard| clipboard.get_text().ok());
        system.unwrap_or_else(|| self.clipboard.clone())
    }

    /// Character of the Game Info address under the pointer.
    fn address_index(&mut self) -> usize {
        use ab_glyph::Font;
        let Some(info) = &self.game_info else {
            return 0;
        };
        let (x, text) = (info.address_x, info.watch.address.to_string());
        let Some(face) = self.font(Role::Normal) else {
            return 0;
        };
        let Some(font) = face_font(&face) else {
            return 0;
        };
        let pixels = f32::from(scaled_pixels(face.pixels, self.scale));
        let units = font.units_per_em().unwrap_or(1000.0);
        let mut pen = x;
        for (index, ch) in text.char_indices() {
            let advance = font.h_advance_unscaled(font.glyph_id(ch)) * pixels / units;
            let advance = advance.round() / self.scale;
            if self.point[0] < pen + advance * 0.5 {
                return index;
            }
            pen += advance;
        }
        text.len()
    }

    /// The text entry holds a password.
    fn masked(&self) -> bool {
        self.prompting() || matches!(self.kind, Some(Kind::Options)) && self.option_field == "_pw"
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
        let shown = if self.masked() {
            "*".repeat(self.field.text().len())
        } else {
            self.field.text().to_owned()
        };
        let glyphs: Vec<_> = shown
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
        // Create Server / Servers match GameUI's FreeType metrics: a 15px em,
        // 12px in list rows and column headers.
        if matches!(
            self.kind,
            Some(
                Kind::Console
                    | Kind::Create
                    | Kind::Servers
                    | Kind::Options
                    | Kind::Quit
                    | Kind::Loading
            )
        ) && matches!(
            role,
            Role::Normal | Role::Small | Role::Title | Role::Console
        ) {
            let em = if matches!(role, Role::Small) { 12 } else { 15 };
            return self
                .fonts
                .interface(em, 400)
                .map(|face| Face { em: true, ..face });
        }
        // ClassicPlus Default/Title omit antialias — fine for Windows Tahoma,
        // but DejaVu/Liberation stand-ins look shredded without AA (Steam Linux
        // GameUI effectively smooths). Match main-menu AA for dialog chrome.
        let smooth = !matches!(role, Role::Console | Role::Symbol);
        if (!matches!(role, Role::Console) || self.theme.0.fonts.contains_key("consoletext"))
            && let Some(face) = self.fonts.scheme(&self.theme.0, name, SCHEME_HEIGHT)
        {
            return Some(Face {
                pixels: size,
                antialias: smooth || face.antialias,
                ..face
            });
        }
        match role {
            Role::Console => self.fonts.system("Liberation Mono", 400).map(|path| Face {
                path,
                pixels: size,
                antialias: false,
                em: false,
            }),
            Role::Symbol => self
                .fonts
                .custom
                .get("marlett")
                .cloned()
                .or_else(|| self.fonts.system("Marlett", 400).map(|p| p))
                .map(|path| Face {
                    path,
                    pixels: size,
                    antialias: false,
                    em: false,
                }),
            Role::Normal | Role::Small => self.fonts.interface(size, 400),
            Role::Title => self.fonts.interface(size, 700),
        }
    }

    fn min_dimensions(kind: Kind) -> [f32; 2] {
        match kind {
            Kind::Console => [340.0, 190.0],
            Kind::Options => [552.0, 406.0],
            Kind::Servers => [640.0, 400.0],
            Kind::Create => [348.0, 460.0],
            Kind::Loading => [380.0, 112.0],
            Kind::Quit => [355.0, 116.0],
            Kind::About => [340.0, 135.0],
            Kind::Players => [460.0, 240.0],
        }
    }

    pub fn paint(&mut self, size: [f32; 2], dpi: f32, out: &mut Vec<Draw>) {
        if !self.any_visible() {
            return;
        }
        let modal_only = self.has_modal();
        let order: Vec<Kind> = self
            .z_order
            .iter()
            .copied()
            .filter(|k| !modal_only || k.is_modal())
            .collect();
        if order.is_empty() {
            return;
        }
        let mut req = [0.0f32; 2];
        for &kind in &order {
            let minimum = Self::min_dimensions(kind);
            req[0] = req[0].max(minimum[0] + 16.0);
            req[1] = req[1].max(minimum[1] + 16.0);
        }
        let scale = fit_scale(size, dpi, req);
        if self.scale != scale {
            self.end_drag();
            self.input.pressed = None;
            self.scale = scale;
            self.point = self.pointer_pixels.map(|coordinate| coordinate / scale);
        }
        let top = order.last().copied();
        for kind in order {
            let is_top = Some(kind) == top;
            self.with_window(kind, |this| {
                this.paint_mounted(size, scale, is_top, out);
            });
        }
    }

    fn paint_mounted(&mut self, size: [f32; 2], scale: f32, is_top: bool, out: &mut Vec<Draw>) {
        let Some(kind) = self.kind else { return };
        let reference = rect(0.0, 0.0, 1280.0, 720.0);
        let localized_options =
            kind == Kind::Options && self.client.borrow().i18n.active_code() != "en";
        let dimensions = match kind {
            Kind::Console => [560.0, 400.0],
            Kind::Options => [552.0, 406.0],
            // ~1270×678 on 1920×1080 screenshots of the retail Servers dialog.
            Kind::Servers => [1271.0, 679.0],
            // Retail CreateMultiplayerGameDialog: 348×460 (Source GameUI).
            Kind::Create => [348.0, 460.0],
            Kind::Loading => {
                let (layout, fallback) = if self.loading.error.is_some() {
                    (&self.loading_error_layout, rect(0.0, 0.0, 380.0, 136.0))
                } else if self.loading.secondary.is_some() {
                    (&self.loading_dual_layout, rect(0.0, 0.0, 380.0, 176.0))
                } else if self.loading.vac_secure {
                    (&self.loading_vac_layout, rect(0.0, 0.0, 380.0, 215.0))
                } else {
                    (&self.loading_layout, rect(0.0, 0.0, 380.0, 112.0))
                };
                let frame = layout.bounds("LoadingDialog", reference, fallback);
                [frame.w.max(380.0), frame.h.max(fallback.h)]
            }
            // Retail QueryBox.
            Kind::Quit => [355.0, 116.0],
            Kind::About => [340.0, 135.0],
            Kind::Players => [460.0, 300.0],
        };
        let modal = matches!(kind, Kind::Options) && self.binding.is_some();
        let options_overlay =
            matches!(kind, Kind::Options) && (self.advanced.is_some() || self.keyboard_defaults);
        let servers_overlay =
            matches!(kind, Kind::Servers) && (self.masters.is_some() || self.add_server.is_some());
        let game_info_overlay = self.game_info_owner == Some(kind) && self.game_info.is_some();
        let minimum = match kind {
            Kind::Console => [340.0, 190.0],
            Kind::Servers => [640.0, 400.0],
            Kind::Players => [460.0, 240.0],
            _ => dimensions,
        };
        let screen = rect(0.0, 0.0, size[0] / scale, size[1] / scale);
        let bounds = self.frame.bounds(screen, dimensions, minimum);
        self.bounds = bounds;
        self.overlay_bounds.clear();
        let first_draw = out.len();
        let now = Instant::now();
        let fade = self.frame.fade(
            self.focused && is_top,
            now.duration_since(self.last).as_secs_f32(),
        );
        self.last = now;
        let default_row = f32::from(self.theme.font(Role::Normal, SCHEME_HEIGHT).1) + 9.0;
        let row = self
            .theme
            .metric("ListPanel.RowHeight", default_row, 18.0, 34.0);
        let console_row = 18.0;
        if matches!(kind, Kind::Servers) && !self.input.pressed.is_some_and(|id| id >= ROWS) {
            self.browser.poll();
            if let Some(address) = self.add_server.as_mut().and_then(AddServer::poll) {
                self.add_favourite(address);
            }
        }
        let tip_face = self.font(Role::Small);
        let mut widgets = Widgets::new(&self.theme, &self.input, screen);
        use i18n::Key;
        let client = self.client.borrow();
        let catalog = client.i18n.active();
        let title = match kind {
            Kind::Console => catalog.t(Key::ConsoleTitle),
            Kind::Options => "Options",
            Kind::Servers => catalog.t(i18n::Key::ServersServers),
            Kind::Create => catalog.t(Key::CreateTitle),
            Kind::Loading => {
                if self.loading.error.is_some() {
                    catalog.t(Key::LoadingDisconnected)
                } else {
                    catalog.t(Key::LoadingTitle)
                }
            }
            Kind::Quit => catalog.t(Key::QuitTitle),
            Kind::About => catalog.t(Key::AboutTitle),
            Kind::Players => catalog.t(Key::PlayersTitle),
        };
        if matches!(kind, Kind::Quit) {
            widgets.fill(screen, [0, 0, 0, 105]);
        }
        if matches!(kind, Kind::Loading) && self.loading.blank {
            widgets.fill(screen, [0, 0, 0, 255]);
        }
        let resize = matches!(kind, Kind::Console | Kind::Servers | Kind::Create).then_some(RESIZE);
        let focus = if modal || options_overlay || servers_overlay || game_info_overlay {
            0.0
        } else {
            fade
        };
        let (body, title_icon_slot) = if matches!(kind, Kind::Options) {
            options::frame(&mut widgets, bounds, self.page, focus, catalog)
        } else {
            widgets.frame_ex(
                bounds,
                title,
                // The retail question box and loading dialog have no close button.
                (
                    DRAG,
                    (!matches!(kind, Kind::Quit | Kind::Loading)).then_some(CLOSE),
                    resize,
                ),
                focus,
                matches!(
                    kind,
                    Kind::Console | Kind::Create | Kind::Servers | Kind::Quit | Kind::Loading
                ),
            )
        };
        let settings = if matches!(kind, Kind::Options) {
            self.options.as_ref().map_or(&*client, |(_, draft)| draft)
        } else {
            &*client
        };
        let mut field = None;
        let mut page_image = None;
        let mut title_icon_draw = None;
        let mut info_icon = None;
        // Paints from this index on belong to a window above the page.
        let mut overlay_from = None;
        match kind {
            Kind::Console => {
                // Pixel-exact retail CS 1.6 Console layout (560×400 default):
                // well: x+8, y+36, w-16, h-76; gap: 8px; input: w-88 × 24; gap: 8px; Submit: 64 × 24.
                let well = rect(
                    bounds.x + 8.0,
                    bounds.y + 36.0,
                    (bounds.w - 16.0).max(40.0),
                    (bounds.h - 76.0).max(40.0),
                );
                widgets.list_panel(well);
                let scroll = rect(well.x + well.w - 19.0, well.y + 1.0, 18.0, well.h - 2.0);
                let lines = ((well.h - 8.0) / console_row).max(1.0) as usize;
                let cols = ((well.w - 28.0) / (console_row * 0.50)).max(12.0) as usize;
                let wrapped = self.wrapped_log.lines(settings, cols);
                self.max_scroll = wrapped.len().saturating_sub(lines);
                self.scroll = self.scroll.min(self.max_scroll);
                self.console_well = rect(
                    well.x + 5.0,
                    well.y + 4.0,
                    (well.w - 26.0).max(1.0),
                    (well.h - 8.0).max(1.0),
                );
                self.console_lines.clear();
                let sel = self
                    .console_sel
                    .and_then(|(a, b)| (a != b).then(|| if a <= b { (a, b) } else { (b, a) }));
                for (index, line) in wrapped
                    .iter()
                    .skip(self.scroll)
                    .take(lines)
                    .rev()
                    .enumerate()
                {
                    self.console_lines.push(line.clone());
                    let line_rect = rect(
                        well.x + 5.0,
                        well.y + 4.0 + index as f32 * console_row,
                        well.w - 26.0,
                        console_row,
                    );
                    if let Some((start, end)) = sel
                        && index >= start.0
                        && index <= end.0
                    {
                        let lo = if index == start.0 {
                            start.1.min(line.len())
                        } else {
                            0
                        };
                        let hi = if index == end.0 {
                            end.1.min(line.len())
                        } else {
                            line.len()
                        };
                        if lo < hi && line.is_char_boundary(lo) && line.is_char_boundary(hi) {
                            widgets.paints.push(gui::widgets::Paint::Selected(
                                line_rect,
                                line.clone(),
                                [255, 255, 255, 255],
                                [149, 136, 49, 255],
                                lo..hi,
                            ));
                            continue;
                        }
                    }
                    widgets.label(line_rect, line, Role::Console);
                }
                widgets.scroll_bar(
                    SCROLL_IDS,
                    scroll,
                    self.max_scroll - self.scroll,
                    lines,
                    wrapped.len(),
                );
                let row_y = bounds.y + bounds.h - 32.0;
                field = Some(rect(
                    bounds.x + 8.0,
                    row_y,
                    (bounds.w - 88.0).max(40.0),
                    24.0,
                ));
                widgets.button_enabled(
                    OK,
                    rect(bounds.x + bounds.w - 72.0, row_y, 64.0, 24.0),
                    catalog.t(Key::ConsoleSubmit),
                    false,
                    "Run command",
                    true,
                    true,
                );
                let typed = self.field.text().trim();
                if self.input.focus == Some(FIELD) && !typed.is_empty() && !typed.contains(' ') {
                    let candidates = Settings::complete(typed);
                    let count = candidates.len().min(6);
                    if count > 0 {
                        let entries: Vec<String> = candidates
                            .iter()
                            .take(count)
                            .map(|name| {
                                let val = settings.get(name);
                                if val.is_empty() {
                                    (*name).to_owned()
                                } else {
                                    format!("{name} {val}")
                                }
                            })
                            .collect();
                        let max_chars = entries.iter().map(String::len).max().unwrap_or(8);
                        let pop_w = ((max_chars as f32 * 8.5) + 20.0)
                            .clamp(98.0, (bounds.w - 16.0).max(98.0));
                        let row_h = 22.0;
                        let pop = rect(
                            bounds.x + 8.0,
                            bounds.y + bounds.h + 1.0,
                            pop_w,
                            count as f32 * row_h + 2.0,
                        );
                        widgets.fill(pop, [76, 88, 68, 255]);
                        widgets.bevel(pop, "buttonborder", false);
                        for (i, label) in entries.iter().enumerate() {
                            let item_id = ROWS + i;
                            let item = rect(
                                pop.x + 1.0,
                                pop.y + 1.0 + i as f32 * row_h,
                                pop.w - 2.0,
                                row_h,
                            );
                            widgets.hit(item_id, item, false, "");
                            let hot = self.input.hover == Some(item_id);
                            let text_rect = rect(item.x + 6.0, item.y, item.w - 10.0, item.h);
                            if hot {
                                widgets.fill(item, [149, 136, 49, 255]);
                                widgets.caption(text_rect, label, [255, 255, 255, 255]);
                            } else {
                                let prefix_len = typed.len().min(label.len());
                                widgets.paints.push(gui::widgets::Paint::Selected(
                                    text_rect,
                                    label.clone(),
                                    [160, 170, 149, 255],
                                    [96, 110, 84, 255],
                                    0..prefix_len,
                                ));
                            }
                        }
                    }
                }
            }
            Kind::Options => {
                let widgets = &mut widgets;
                let content = if matches!(self.page, PAGE_KEYBOARD | PAGE_MOUSE) {
                    let labels = translated_choices(catalog, &["Keyboard", "Mouse"]);
                    let sheet = rect(body.x, body.y + 10.0, body.w, body.h - 10.0);
                    let width = (sheet.w - 1.0) / 2.0;
                    widgets.property_sheet_tabs(
                        sheet,
                        CONTROLS_KEYBOARD_TAB,
                        &labels,
                        usize::from(self.page == PAGE_MOUSE),
                        &[width, width],
                    )
                } else if self.page == PAGE_AUDIO {
                    let labels = [
                        catalog.t(i18n::Key::OptionsMixer),
                        catalog.t(i18n::Key::OptionsDevices),
                    ];
                    let sheet = rect(body.x, body.y + 10.0, body.w, body.h - 10.0);
                    let width = (sheet.w - 1.0) / 2.0;
                    widgets.property_sheet_tabs(
                        sheet,
                        AUDIO_MIXER_TAB,
                        &labels,
                        usize::from(self.audio_devices),
                        &[width, width],
                    )
                } else {
                    body
                };
                const GOLD: [u8; 4] = [196, 181, 80, 255];
                const GRAY: [u8; 4] = [216, 216, 216, 255];
                const MUTED: [u8; 4] = [160, 170, 149, 255];
                match self.page {
                    PAGE_MULTIPLAYER => {
                        let name_hot =
                            self.option_field == "name" && self.input.focus == Some(FIELD);
                        options::caption(
                            widgets,
                            rect(content.x + 40.0, content.y + 28.0, 150.0, 24.0),
                            catalog.t(i18n::Key::OptionsPlayerName),
                            if name_hot { GOLD } else { GRAY },
                        );
                        let name_entry = rect(content.x + 40.0, content.y + 52.0, 196.0, 24.0);
                        if self.option_field == "name" && self.advanced.is_none() {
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
                        options::caption(
                            widgets,
                            rect(content.x + 40.0, content.y + 94.0, 200.0, 24.0),
                            catalog.t(i18n::Key::OptionsSpraypaintImage),
                            GRAY,
                        );
                        let preview_area = rect(content.x + 40.0, content.y + 120.0, 64.0, 64.0);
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
                            page_image = Some(Draw {
                                clip: preview_area,
                                paint: Paint::Image(preview_area, key.clone(), image.clone()),
                            });
                        }
                        let spray_list = rect(content.x + 112.0, content.y + 120.0, 124.0, 24.0);
                        let spray_color = rect(content.x + 112.0, content.y + 160.0, 124.0, 24.0);
                        widgets.combo_box(LOGO, spray_list, name, self.option_combo == Some(LOGO));
                        widgets.combo_box(
                            LOGO_COLOR,
                            spray_color,
                            translated_choice(catalog, spray_color_label(color)),
                            self.option_combo == Some(LOGO_COLOR),
                        );
                        for (i, line) in [
                            catalog.t(i18n::Key::OptionsChangesToYourSpraypaint),
                            catalog.t(i18n::Key::OptionsImageTakeEffectWhenYou),
                            catalog.t(i18n::Key::OptionsJoinAServer),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            options::caption(
                                widgets,
                                rect(
                                    content.x + 40.0,
                                    content.y + 186.0 + i as f32 * 17.0,
                                    230.0,
                                    17.0,
                                ),
                                line,
                                MUTED,
                            );
                        }
                        options::caption(
                            widgets,
                            rect(content.x + 282.0, content.y + 94.0, 200.0, 24.0),
                            catalog.t(i18n::Key::OptionsCrosshairAppearance),
                            GRAY,
                        );
                        let xh_preview = rect(content.x + 282.0, content.y + 120.0, 64.0, 64.0);
                        crosshair_preview(widgets, xh_preview, settings);
                        let xh_size = rect(content.x + 354.0, content.y + 120.0, 108.0, 24.0);
                        let xh_color = rect(content.x + 354.0, content.y + 160.0, 108.0, 24.0);
                        widgets.combo_box(
                            CROSSHAIR_SIZE,
                            xh_size,
                            translated_choice(
                                catalog,
                                crosshair_size_label(settings.get("crosshair_size")),
                            ),
                            self.option_combo == Some(CROSSHAIR_SIZE),
                        );
                        widgets.combo_box(
                            CROSSHAIR_COLOR,
                            xh_color,
                            translated_choice(
                                catalog,
                                crosshair_color_label(settings.get("crosshair_color")),
                            ),
                            self.option_combo == Some(CROSSHAIR_COLOR),
                        );
                        widgets.check_tick(
                            CROSSHAIR_TRANS,
                            rect(content.x + 284.0, content.y + 188.0, 150.0, 22.0),
                            catalog.t(i18n::Key::OptionsTranslucent),
                            settings.get("cl_crosshair_translucent") == "1",
                        );
                        widgets.button(
                            ADVANCED,
                            rect(content.x + 40.0, content.y + 260.0, 145.0, 24.0),
                            catalog.t(i18n::Key::OptionsAdvanced),
                            false,
                            "",
                        );
                        // Open spray / crosshair menus last so they draw on top.
                        if let Some(combo) = self.option_combo {
                            let (field_r, items, selected): (Rect, Vec<&str>, usize) = match combo {
                                LOGO => {
                                    let items: Vec<&str> =
                                        self.logos.iter().map(|(n, _)| n.as_str()).collect();
                                    let selected =
                                        items.iter().position(|n| *n == name).unwrap_or(0);
                                    (spray_list, items, selected)
                                }
                                LOGO_COLOR => {
                                    let selected = SPRAY_COLORS
                                        .iter()
                                        .position(|c| c.eq_ignore_ascii_case(color))
                                        .unwrap_or(0);
                                    (
                                        spray_color,
                                        translated_choices(catalog, SPRAY_COLORS),
                                        selected,
                                    )
                                }
                                CROSSHAIR_SIZE => {
                                    let cur = settings.get("crosshair_size");
                                    let selected =
                                        CROSSHAIR_SIZES.iter().position(|v| *v == cur).unwrap_or(1);
                                    (
                                        xh_size,
                                        translated_choices(catalog, CROSSHAIR_SIZE_LABELS),
                                        selected,
                                    )
                                }
                                CROSSHAIR_COLOR => {
                                    let cur = settings.get("crosshair_color");
                                    let selected = CROSSHAIR_COLORS
                                        .iter()
                                        .position(|v| *v == cur)
                                        .unwrap_or(0);
                                    (
                                        xh_color,
                                        translated_choices(catalog, CROSSHAIR_COLOR_LABELS),
                                        selected,
                                    )
                                }
                                _ => (rect(0.0, 0.0, 0.0, 0.0), Vec::new(), 0),
                            };
                            if !items.is_empty() {
                                self.max_scroll = paint_combo_menu(
                                    widgets,
                                    field_r,
                                    &items,
                                    selected,
                                    self.scroll,
                                    6,
                                    self.armed_option.or(Some(selected)),
                                    COMBO_ITEMS,
                                );
                                self.scroll = self.scroll.min(self.max_scroll);
                            }
                        }
                    }
                    PAGE_KEYBOARD => {
                        let at = |x: f32, y: f32, w: f32| rect(bounds.x + x, bounds.y + y, w, 24.0);
                        let query = if self.option_field == SEARCH {
                            self.field.text().to_owned()
                        } else {
                            String::new()
                        };
                        if query != self.search {
                            self.search.clone_from(&query);
                            self.scroll = 0;
                        }
                        let search_y = content.y - bounds.y + 4.0;
                        let search = at(17.0, search_y, bounds.w - 32.0);
                        if self.option_field == SEARCH
                            && !self.keyboard_defaults
                            && self.binding.is_none()
                        {
                            field = Some(search);
                        } else {
                            widgets.inset(search);
                        }
                        let rows = filter_rows(settings, &self.key_rows, &query);
                        // The selection stays on a row that is shown.
                        let shown = |line: &usize| self.key_rows[*line].0 != "blank";
                        if !rows.contains(&self.selected_key)
                            && let Some(line) = rows.iter().find(|line| shown(line))
                        {
                            self.selected_key = *line;
                            self.selected_chord = None;
                        }
                        let command = self
                            .key_rows
                            .get(self.selected_key)
                            .filter(|(c, _)| c != "blank" && rows.contains(&self.selected_key))
                            .map(|(c, _)| c.as_str());
                        let chord = command.and_then(|command| {
                            self.selected_chord
                                .as_deref()
                                .filter(|chord| settings.bound_to(chord) == Some(command))
                                .or_else(|| settings.keys_for(command).next())
                        });
                        self.max_scroll = keyboard(
                            widgets,
                            rect(
                                bounds.x + 17.0,
                                bounds.y + search_y + 30.0,
                                bounds.w - 32.0,
                                bounds.h - search_y - 128.0,
                            ),
                            KeyTable {
                                data: settings,
                                actions: &self.key_rows,
                                rows: &rows,
                                scroll: self.scroll,
                                selected: self.selected_key,
                                chord,
                            },
                            &mut self.chips,
                            catalog,
                        );
                        self.scroll = self.scroll.min(self.max_scroll);
                        options::caption_small(
                            widgets,
                            at(17.0, bounds.h - 97.0, bounds.w - 32.0),
                            self.bind_note.as_deref().unwrap_or(
                                catalog.t(i18n::Key::OptionsRightClickRemovesAKeyHoldOneAndPressAnotherForACombo),
                            ),
                            if self.bind_note.is_some() { GOLD } else { MUTED },
                        );
                        let y = bounds.h - 71.0;
                        widgets.button(
                            DEFAULTS,
                            at(17.0, y, 124.0),
                            catalog.t(i18n::Key::OptionsUseDefaults),
                            false,
                            "",
                        );
                        for (id, x, label, enabled) in [
                            (
                                ADD_KEY_BUTTON,
                                285.0,
                                catalog.t(i18n::Key::OptionsAddKey),
                                command.is_some(),
                            ),
                            (
                                EDIT_KEY,
                                192.0,
                                catalog.t(i18n::Key::OptionsChange),
                                chord.is_some(),
                            ),
                            (
                                CLEAR_KEY,
                                99.0,
                                catalog.t(i18n::Key::CommonRemove),
                                chord.is_some(),
                            ),
                        ] {
                            widgets.button_enabled(
                                id,
                                at(bounds.w - x, y, 84.0),
                                label,
                                false,
                                "",
                                enabled,
                                false,
                            );
                        }
                    }
                    PAGE_MOUSE => {
                        for (i, spec) in mouse_rows().iter().enumerate() {
                            if matches!(spec.3, Control::Range(..)) {
                                continue;
                            }
                            let top = content.y + 28.0 + i as f32 * 22.0;
                            options::caption(
                                widgets,
                                rect(content.x + 224.0, top, content.w - 231.0, 22.0),
                                spec.2.map_or("", |key| catalog.t(key)),
                                MUTED,
                            );
                            draw_control(
                                widgets,
                                CONTROLS + i,
                                rect(content.x + 28.0, top, 190.0, 22.0),
                                spec,
                                settings,
                                false,
                                catalog,
                            );
                        }
                        // The sliders side by side: the second is the scope's.
                        let sliders = mouse_rows()
                            .iter()
                            .enumerate()
                            .filter(|(_, s)| matches!(s.3, Control::Range(..)));
                        for (column, (i, spec)) in sliders.enumerate() {
                            let Control::Range(min, max, _) = spec.3 else {
                                unreachable!()
                            };
                            let left = content.x + 28.0 + column as f32 * 264.0;
                            let label = catalog.t(if column == 0 {
                                i18n::Key::OptionsMouseSensitivity
                            } else {
                                i18n::Key::OptionsMouseZoomSensitivity
                            });
                            options::caption(
                                widgets,
                                rect(left, content.y + 196.0, 240.0, 24.0),
                                label,
                                GRAY,
                            );
                            let track = rect(left, content.y + 222.0, 190.0, 24.0);
                            let fraction = (settings.number(spec.0) - min) / (max - min);
                            widgets.slider(CONTROLS + i, track, fraction, label);
                            for t in 0..=10 {
                                let x = track.x + 6.0 + (track.w - 12.0) * t as f32 / 10.0;
                                widgets.fill(rect(x, track.y + track.h - 2.0, 1.0, 4.0), MUTED);
                            }
                            options::caption_small(
                                widgets,
                                rect(track.x, track.y + 26.0, 40.0, 18.0),
                                &format!("{min:.2}"),
                                MUTED,
                            );
                            options::caption_small(
                                widgets,
                                rect(track.x + track.w - 40.0, track.y + 26.0, 48.0, 18.0),
                                &format!("{max:.2}"),
                                MUTED,
                            );
                            let value = rect(left + 196.0, content.y + 222.0, 44.0, 24.0);
                            if column != 0 {
                                options::caption(
                                    widgets,
                                    rect(value.x + 4.0, value.y, value.w - 4.0, value.h),
                                    &format!("{:.2}", settings.number(spec.0)),
                                    GRAY,
                                );
                            } else if self.option_field == "sensitivity" {
                                field = Some(value);
                            } else {
                                widgets.text_entry(SENSITIVITY_FIELD, value, "");
                                options::caption(
                                    widgets,
                                    rect(value.x + 4.0, value.y, value.w - 6.0, value.h),
                                    &format!("{:.1}", settings.number("sensitivity")),
                                    GRAY,
                                );
                            }
                        }
                    }
                    PAGE_AUDIO => {
                        let width = (content.w - 48.0) / 2.0;
                        let at = |column: usize, y, h| {
                            rect(
                                content.x + 16.0 + column as f32 * (width + 16.0),
                                content.y + y,
                                width,
                                h,
                            )
                        };
                        let headings = if self.audio_devices {
                            [i18n::Key::OptionsPlayback, i18n::Key::OptionsVoiceChat]
                        } else {
                            [
                                i18n::Key::OptionsGameSounds,
                                i18n::Key::OptionsServerAndVoice,
                            ]
                        };
                        for (column, heading) in headings.into_iter().enumerate() {
                            options::caption(
                                widgets,
                                at(column, 10.0, 20.0),
                                catalog.t(heading),
                                GOLD,
                            );
                        }

                        let current_input = settings.get("voice_input");
                        let current_output = settings.get("audio_output");
                        let quality = at(0, 102.0, 24.0);
                        // A volume: its name, the percent and the slider
                        // under them.
                        let mut volume =
                            |id: usize, column: usize, line: usize, spec: &OptionRow| {
                                let Control::Range(min, max, _) = spec.3 else {
                                    unreachable!()
                                };
                                let label = catalog.t(spec.1);
                                let y = 34.0 + line as f32 * 44.0;
                                let value = settings.number(spec.0);
                                options::caption(widgets, at(column, y, 18.0), label, GRAY);
                                let line = at(column, y, 18.0);
                                options::caption(
                                    widgets,
                                    rect(line.x + line.w - 44.0, line.y, 44.0, line.h),
                                    &format!("{:.0}%", value * 100.0),
                                    MUTED,
                                );
                                draw_slider(
                                    widgets,
                                    id,
                                    at(column, y + 18.0, 22.0),
                                    (value - min) / (max - min),
                                    label,
                                    spec.4,
                                );
                            };
                        if !self.audio_devices {
                            // The overall volume and the game's groups, then
                            // what comes from the server and other players.
                            for (line, row) in [0, 3, 4, 5, 7].into_iter().enumerate() {
                                volume(CONTROLS + row, 0, line, &audio_rows()[row]);
                            }
                            volume(CONTROLS + 6, 1, 0, &audio_rows()[6]);
                            volume(CONTROLS + 1, 1, 1, &audio_rows()[1]);
                            volume(VOICE_ROWS + 2, 1, 2, &voice_rows()[2]);
                        } else {
                            for (column, id, label, devices, current) in [
                                (
                                    0,
                                    AUDIO_OUTPUT,
                                    i18n::Key::OptionsOutputDevice,
                                    &self.output_devices,
                                    current_output,
                                ),
                                (
                                    1,
                                    VOICE_INPUT,
                                    i18n::Key::OptionsMicrophoneDevice,
                                    &self.voice_devices,
                                    current_input,
                                ),
                            ] {
                                options::caption(
                                    widgets,
                                    at(column, 32.0, 20.0),
                                    catalog.t(label),
                                    GRAY,
                                );
                                let selected = devices.iter().find(|(_, value)| value == current);
                                let value = if current.is_empty() {
                                    catalog.t(i18n::Key::OptionsDefault)
                                } else {
                                    selected.map_or(current, |(label, _)| label)
                                };
                                widgets.combo_box(
                                    id,
                                    at(column, 52.0, 24.0),
                                    value,
                                    self.option_combo == Some(id),
                                );
                            }
                            options::caption(
                                widgets,
                                at(0, 82.0, 20.0),
                                catalog.t(audio_rows()[2].1),
                                GRAY,
                            );
                            widgets.combo_box(
                                CONTROLS + 2,
                                quality,
                                translated_choice(catalog, hisound_label(settings.get("hisound"))),
                                self.option_combo == Some(CONTROLS + 2),
                            );
                            widgets.button(
                                PLAYBACK_TEST,
                                at(0, 232.0, 24.0),
                                catalog.t(i18n::Key::OptionsTestPlayback),
                                false,
                                "",
                            );

                            draw_check(
                                widgets,
                                VOICE_ROWS,
                                at(1, 82.0, 22.0),
                                catalog.t(i18n::Key::OptionsEnableVoiceInThisGame),
                                settings.get("voice_enable") == "1",
                                true,
                            );
                            let transmit = &voice_rows()[1];
                            let Control::Range(min, max, _) = transmit.3 else {
                                unreachable!()
                            };
                            let label = catalog.t(transmit.1);
                            options::caption(widgets, at(1, 108.0, 18.0), label, GRAY);
                            draw_slider(
                                widgets,
                                VOICE_ROWS + 1,
                                at(1, 126.0, 22.0),
                                (settings.number(transmit.0) - min) / (max - min),
                                label,
                                transmit.4,
                            );
                            let boost = &voice_rows()[3];
                            draw_check(
                                widgets,
                                VOICE_ROWS + 3,
                                at(1, 156.0, 22.0),
                                catalog.t(boost.1),
                                settings.get(boost.0) == "1",
                                boost.4,
                            );
                            let tx_vol = settings.number("voice_volume").clamp(0.0, 1.0);
                            let tx_boost = if settings.get("voice_boost") == "1" {
                                2.0
                            } else {
                                1.0
                            };
                            crate::voice::set_mic_test_gain(tx_vol * tx_boost);
                            crate::voice::set_input_device(current_input);

                            let meter = at(1, 186.0, 20.0);
                            widgets.inset(meter);
                            let level = if self.mic_testing {
                                crate::voice::mic_test_level()
                            } else {
                                0.0
                            };
                            let segments = 24usize;
                            let inner_x = meter.x + 3.0;
                            let inner_y = meter.y + 3.0;
                            let inner_w = meter.w - 6.0;
                            let inner_h = meter.h - 6.0;
                            let step = inner_w / segments as f32;
                            let lit = (level * segments as f32).round() as usize;
                            for seg in 0..segments {
                                let sx = inner_x + seg as f32 * step;
                                let sw = (step - 2.0).max(2.0);
                                let color = if seg < lit {
                                    if seg < 15 {
                                        [80, 200, 80, 255]
                                    } else if seg < 20 {
                                        [220, 200, 60, 255]
                                    } else {
                                        [220, 65, 55, 255]
                                    }
                                } else {
                                    [46, 52, 43, 255]
                                };
                                widgets.fill(rect(sx, inner_y, sw, inner_h), color);
                            }
                            let mic_label = if self.mic_testing {
                                catalog.t(i18n::Key::OptionsStopTestMicrophone)
                            } else {
                                catalog.t(i18n::Key::OptionsTestMicrophone)
                            };
                            widgets.button_enabled(
                                MIC_TEST,
                                at(1, 232.0, 24.0),
                                mic_label,
                                false,
                                "",
                                true,
                                false,
                            );
                        }

                        let (box_r, items, selected, visible) = match self.option_combo {
                            Some(AUDIO_OUTPUT | VOICE_INPUT) => {
                                let (column, devices, current) =
                                    if self.option_combo == Some(AUDIO_OUTPUT) {
                                        (0, &self.output_devices, current_output)
                                    } else {
                                        (1, &self.voice_devices, current_input)
                                    };
                                let items = devices
                                    .iter()
                                    .map(|(label, value)| {
                                        if value.is_empty() {
                                            catalog.t(i18n::Key::OptionsDefault)
                                        } else {
                                            label.as_str()
                                        }
                                    })
                                    .collect();
                                let selected = devices
                                    .iter()
                                    .position(|(_, value)| value == current)
                                    .unwrap_or(0);
                                (at(column, 52.0, 24.0), items, selected, 5)
                            }
                            Some(id) if id == CONTROLS + 2 => (
                                quality,
                                vec![
                                    catalog.t(i18n::Key::OptionsHigh),
                                    catalog.t(i18n::Key::OptionsLow),
                                ],
                                usize::from(settings.get("hisound") != "1"),
                                2,
                            ),
                            _ => (quality, Vec::new(), 0, 0),
                        };
                        if !items.is_empty() {
                            self.max_scroll = paint_combo_menu(
                                widgets,
                                box_r,
                                &items,
                                selected,
                                self.scroll,
                                visible,
                                self.armed_option.or(Some(selected)),
                                COMBO_ITEMS,
                            );
                            self.scroll = self.scroll.min(self.max_scroll);
                        }
                    }
                    PAGE_VIDEO => {
                        let at = |x: f32, y: f32, w: f32, h: f32| {
                            rect(content.x + x, content.y + y, w, h)
                        };
                        const DISABLED: [u8; 4] = [117, 128, 111, 255];
                        let multi_display = self.displays.len() >= 2;
                        let (rend_y, disp_y, reso_y, aspect_y) = if multi_display {
                            (14.0, 62.0, 110.0, 158.0)
                        } else {
                            (26.0, 0.0, 78.0, 132.0)
                        };
                        options::caption(
                            widgets,
                            at(32.0, rend_y, 180.0, 22.0),
                            catalog.t(i18n::Key::OptionsRenderer),
                            DISABLED,
                        );
                        widgets.combo_box_enabled(
                            CONTROLS,
                            at(32.0, rend_y + 22.0, 180.0, 24.0),
                            crate::renderer::active_backend_name(),
                            false,
                            false,
                        );
                        let disp_rect = at(32.0, disp_y + 22.0, 180.0, 24.0);
                        if multi_display {
                            options::caption(
                                widgets,
                                at(32.0, disp_y, 180.0, 22.0),
                                catalog.t(i18n::Key::OptionsDisplay),
                                GRAY,
                            );
                            let disp_items = self.display_items();
                            let disp_label = disp_items
                                .iter()
                                .find(|(_, v)| v == settings.get("vid_display"))
                                .map(|(label, value)| {
                                    if value.is_empty() {
                                        catalog.t(i18n::Key::OptionsDefault)
                                    } else {
                                        label.as_str()
                                    }
                                })
                                .unwrap_or(catalog.t(i18n::Key::OptionsAuto));
                            widgets.combo_box(
                                VIDEO_DISPLAY,
                                disp_rect,
                                disp_label,
                                self.option_combo == Some(VIDEO_DISPLAY),
                            );
                        }
                        options::caption(
                            widgets,
                            at(32.0, reso_y, 180.0, 22.0),
                            catalog.t(i18n::Key::OptionsResolution),
                            GRAY,
                        );
                        let reso = at(32.0, reso_y + 22.0, 180.0, 24.0);
                        let reso_label = self
                            .video_modes
                            .iter()
                            .find(|(_, v)| v == settings.get("vid_resolution"))
                            .map(|(label, value)| {
                                if value.is_empty() {
                                    catalog.t(i18n::Key::OptionsDefault)
                                } else {
                                    label.as_str()
                                }
                            })
                            .unwrap_or_else(|| settings.get("vid_resolution"));
                        let reso_label = if reso_label.eq_ignore_ascii_case("auto") {
                            catalog.t(i18n::Key::OptionsAuto)
                        } else {
                            reso_label
                        };
                        widgets.combo_box(
                            CONTROLS + 1,
                            reso,
                            reso_label,
                            self.option_combo == Some(CONTROLS + 1),
                        );
                        options::caption(
                            widgets,
                            at(32.0, aspect_y, 180.0, 22.0),
                            catalog.t(i18n::Key::OptionsAspectRatio),
                            GRAY,
                        );
                        let aspect = at(32.0, aspect_y + 22.0, 180.0, 24.0);
                        widgets.combo_box(
                            CONTROLS + 2,
                            aspect,
                            translated_choice(catalog, aspect_label(settings.get("vid_aspect"))),
                            self.option_combo == Some(CONTROLS + 2),
                        );

                        // Right column: Display Mode combo + checkboxes (VIDEO rows 4..6).
                        options::caption(
                            widgets,
                            at(244.0, 14.0, 180.0, 22.0),
                            catalog.t(i18n::Key::OptionsDisplayMode),
                            GRAY,
                        );
                        let dmode_rect = at(244.0, 36.0, 180.0, 24.0);
                        let dmode_val = match settings.get("vid_display_mode") {
                            "fullscreen" => "fullscreen",
                            "borderless" => "borderless",
                            "windowed" => "windowed",
                            _ if settings.get("vid_windowed") == "0" => "fullscreen",
                            _ => "windowed",
                        };
                        widgets.combo_box(
                            VIDEO_DISPLAY_MODE,
                            dmode_rect,
                            translated_choice(catalog, display_mode_label(dmode_val)),
                            self.option_combo == Some(VIDEO_DISPLAY_MODE),
                        );
                        for (idx, y, label, enabled) in [
                            (
                                4,
                                70.0,
                                catalog.t(i18n::Key::OptionsWaitForVerticalSync),
                                true,
                            ),
                            (
                                5,
                                96.0,
                                catalog.t(i18n::Key::OptionsEnableHdModelsIfAvailable),
                                true,
                            ),
                            (
                                6,
                                122.0,
                                catalog.t(i18n::Key::OptionsAllowCustomAddonContent),
                                true,
                            ),
                            (7, 148.0, catalog.t(i18n::Key::OptionsRowGlMsaa), true),
                        ] {
                            let checked = settings.get(video_rows()[idx].0) == "1";
                            draw_check(
                                widgets,
                                CONTROLS + idx,
                                at(244.0, y, (content.w - 249.0).max(254.0), 22.0),
                                label,
                                checked,
                                enabled,
                            );
                        }

                        options::caption(
                            widgets,
                            at(244.0, 176.0, 180.0, 22.0),
                            catalog.t(i18n::Key::OptionsTextureQuality),
                            GRAY,
                        );
                        let textures_rect = at(244.0, 198.0, 180.0, 24.0);
                        let scales = [
                            catalog.t(i18n::Key::OptionsTexturesOriginal),
                            "HD (×2)",
                            "FHD (×4)",
                        ];
                        let scale = TEXTURE_SCALES
                            .iter()
                            .position(|&value| value == settings.get("gl_hd_textures"))
                            .unwrap_or(0);
                        widgets.combo_box(
                            VIDEO_TEXTURES,
                            textures_rect,
                            scales[scale],
                            self.option_combo == Some(VIDEO_TEXTURES),
                        );

                        if multi_display && self.option_combo == Some(VIDEO_DISPLAY) {
                            let disp_items = self.display_items();
                            let items: Vec<&str> = disp_items
                                .iter()
                                .map(|(label, value)| {
                                    if value == "auto" {
                                        catalog.t(i18n::Key::OptionsAuto)
                                    } else {
                                        label.as_str()
                                    }
                                })
                                .collect();
                            let selected = disp_items
                                .iter()
                                .position(|(_, v)| v == settings.get("vid_display"))
                                .unwrap_or(0);
                            self.max_scroll = paint_combo_menu(
                                widgets,
                                disp_rect,
                                &items,
                                selected,
                                self.scroll,
                                6,
                                self.armed_option.or(Some(selected)),
                                COMBO_ITEMS,
                            );
                            self.scroll = self.scroll.min(self.max_scroll);
                        }
                        if self.option_combo == Some(VIDEO_DISPLAY_MODE) {
                            let items = [
                                catalog.t(i18n::Key::OptionsWindowed),
                                catalog.t(i18n::Key::OptionsFullscreen),
                                catalog.t(i18n::Key::OptionsFullscreenWindowed),
                            ];
                            let selected = match dmode_val {
                                "fullscreen" => 1,
                                "borderless" => 2,
                                _ => 0,
                            };
                            let _ = paint_combo_menu(
                                widgets,
                                dmode_rect,
                                &items,
                                selected,
                                0,
                                3,
                                self.armed_option.or(Some(selected)),
                                COMBO_ITEMS,
                            );
                        }
                        if self.option_combo == Some(VIDEO_TEXTURES) {
                            let _ = paint_combo_menu(
                                widgets,
                                textures_rect,
                                &scales,
                                scale,
                                0,
                                scales.len(),
                                self.armed_option.or(Some(scale)),
                                COMBO_ITEMS,
                            );
                        }
                        if self.option_combo == Some(CONTROLS + 1) {
                            let items: Vec<&str> = self
                                .video_modes
                                .iter()
                                .map(|(label, value)| {
                                    if value == "auto" {
                                        catalog.t(i18n::Key::OptionsAuto)
                                    } else {
                                        label.as_str()
                                    }
                                })
                                .collect();
                            let selected = self
                                .video_modes
                                .iter()
                                .position(|(_, v)| v == settings.get("vid_resolution"))
                                .unwrap_or(0);
                            self.max_scroll = paint_combo_menu(
                                widgets,
                                reso,
                                &items,
                                selected,
                                self.scroll,
                                6,
                                self.armed_option.or(Some(selected)),
                                COMBO_ITEMS,
                            );
                            self.scroll = self.scroll.min(self.max_scroll);
                        }
                        if self.option_combo == Some(CONTROLS + 2) {
                            let aspect_items = self.aspect_items();
                            let items: Vec<&str> = aspect_items
                                .iter()
                                .map(|&(label, _)| translated_choice(catalog, label))
                                .collect();
                            let selected = aspect_items
                                .iter()
                                .position(|&(_, v)| v == settings.get("vid_aspect"))
                                .unwrap_or(0);
                            let _ = paint_combo_menu(
                                widgets,
                                aspect,
                                &items,
                                selected,
                                0,
                                items.len(),
                                self.armed_option.or(Some(selected)),
                                COMBO_ITEMS,
                            );
                        }
                    }
                    PAGE_NETWORK => {
                        field = network::draw(
                            widgets,
                            content,
                            settings,
                            &client.net,
                            self.option_field,
                            catalog,
                        );
                    }
                    PAGE_GAME => {
                        let layout = game::draw(widgets, content, self.game_cat, settings, catalog);
                        let crosshair = self.game_cat == game::CROSSHAIR;
                        let positions = game::POSITIONS.map(|key| catalog.t(key));
                        let map = self.maps.get(self.hud_preview_map).map(String::as_str);
                        let map_box = layout.map;
                        let position_box = layout.position;
                        for (id, label, value, bounds) in [
                            (
                                game::HUD_MAP,
                                Key::OptionsHudPreviewMap,
                                map.unwrap_or(""),
                                map_box,
                            ),
                            (
                                game::HUD_POSITION,
                                Key::OptionsHudPreviewPosition,
                                positions[self.hud_preview_position],
                                position_box,
                            ),
                        ] {
                            options::caption(
                                widgets,
                                rect(bounds.x, bounds.y - 20.0, bounds.w, 20.0),
                                catalog.t(label),
                                GRAY,
                            );
                            widgets.combo_box_enabled(
                                id,
                                bounds,
                                value,
                                self.option_combo == Some(id),
                                map.is_some(),
                            );
                        }
                        if let Some(preset_box) = layout.preset {
                            widgets.combo_box(
                                game::HUD_PRESET,
                                preset_box,
                                game::hud_preset_label(settings.rgb("hud_color"), catalog),
                                self.option_combo == Some(game::HUD_PRESET),
                            );
                        }
                        if let Some(style_box) = layout.style {
                            widgets.combo_box(
                                game::STYLE,
                                style_box,
                                catalog.t(game::STYLE_NAMES[game::style_index(settings)]),
                                self.option_combo == Some(game::STYLE),
                            );
                        }
                        let area = layout.image;
                        widgets.inset(area);
                        let preview_active = self.focused && is_top && !modal && !options_overlay;
                        let status = if !preview_active {
                            Some(Key::OptionsHudPreviewPaused)
                        } else if let Some(map) = map {
                            if let Some(path) = self.files.find(&format!("maps/{map}.bsp")) {
                                let preview = self.hud_preview.get_or_insert_with(|| {
                                    crate::hud_preview::Preview::new(self.files.clone())
                                });
                                let dragging_lighting = self.game_cat == game::GRAPHICS
                                    && matches!(
                                        self.mouse_drag,
                                        Some(id) if id == CONTROLS || id == CONTROLS + 1
                                    );
                                let (gamma, brightness) = if dragging_lighting {
                                    preview.lighting().unwrap_or((
                                        settings.number("gamma"),
                                        settings.number("brightness"),
                                    ))
                                } else {
                                    (settings.number("gamma"), settings.number("brightness"))
                                };
                                preview.update(crate::hud_preview::Request {
                                    map: path,
                                    position: self.hud_preview_position,
                                    overlay: crate::hud_preview::Overlay {
                                        color: settings.rgb("hud_color"),
                                        opacity: settings
                                            .number("hud_opacity")
                                            .round()
                                            .clamp(0.0, 100.0)
                                            as u8,
                                        scale: settings
                                            .number("hud_scale")
                                            .round()
                                            .clamp(75.0, 150.0)
                                            as u8,
                                        crosshair: settings.crosshair_style(size[0]),
                                        dynamic: settings.crosshair_kind().1
                                            != crate::hud::CrosshairDynamics::Still,
                                        gamma,
                                        brightness,
                                        texture_filter: settings.get("gl_texture_filter") != "0",
                                    },
                                });
                                match preview.frame() {
                                    Some(image) => {
                                        let inner = rect(
                                            area.x + 1.0,
                                            area.y + 1.0,
                                            area.w - 2.0,
                                            area.h - 2.0,
                                        );
                                        page_image = Some(Draw {
                                            clip: inner,
                                            paint: Paint::Image(
                                                inner,
                                                if crosshair {
                                                    "crosshair map preview"
                                                } else {
                                                    "hud map preview"
                                                }
                                                .into(),
                                                image,
                                            ),
                                        });
                                        preview.loading().then_some(Key::OptionsHudPreviewLoading)
                                    }
                                    _ if preview.loading() => Some(Key::OptionsHudPreviewLoading),
                                    _ => Some(Key::OptionsHudPreviewError),
                                }
                            } else {
                                Some(Key::OptionsHudPreviewError)
                            }
                        } else {
                            Some(Key::OptionsHudPreviewNoMaps)
                        };
                        if let Some(key) = status {
                            let status_bounds = if page_image.is_some() {
                                layout.status
                            } else {
                                rect(
                                    area.x + 4.0,
                                    area.y + area.h * 0.5 - 10.0,
                                    area.w - 8.0,
                                    20.0,
                                )
                            };
                            options::caption_small(widgets, status_bounds, catalog.t(key), MUTED);
                        }
                        let menu = match self.option_combo {
                            Some(game::HUD_MAP) => Some((
                                map_box,
                                self.maps
                                    .iter()
                                    .take(512)
                                    .map(String::as_str)
                                    .collect::<Vec<_>>(),
                                self.hud_preview_map,
                            )),
                            Some(game::HUD_POSITION) => {
                                Some((position_box, positions.to_vec(), self.hud_preview_position))
                            }
                            Some(game::HUD_PRESET) => layout.preset.map(|preset_box| {
                                let rgb = settings.rgb("hud_color");
                                let current = game::HUD_PRESETS
                                    .iter()
                                    .position(|&(_, preset)| preset == rgb)
                                    .unwrap_or(usize::MAX);
                                (
                                    preset_box,
                                    game::HUD_PRESETS
                                        .iter()
                                        .map(|&(key, _)| catalog.t(key))
                                        .collect(),
                                    current,
                                )
                            }),
                            Some(game::STYLE) => layout.style.map(|style_box| {
                                (
                                    style_box,
                                    game::STYLE_NAMES.map(|key| catalog.t(key)).to_vec(),
                                    game::style_index(settings),
                                )
                            }),
                            _ => None,
                        };
                        if let Some((bounds, items, selected)) = menu {
                            self.max_scroll = paint_combo_menu(
                                widgets,
                                bounds,
                                &items,
                                selected,
                                self.scroll,
                                6,
                                self.armed_option.or(Some(selected)),
                                COMBO_ITEMS,
                            );
                            self.scroll = self.scroll.min(self.max_scroll);
                        }
                    }
                    PAGE_OTHER => {
                        // Horizontal sub-tabs flush with the main sheet (no nested window frame),
                        // stretched evenly across the full width like in the reference layout.
                        // Small gap below the main tabs so the sub-tab row doesn't touch them.
                        let sheet = rect(
                            content.x,
                            content.y + 10.0,
                            content.w,
                            (content.h - 10.0).max(0.0),
                        );
                        let mut categories = translated_choices(catalog, OTHER_CATEGORIES);
                        categories[OTHER_CAT_LANGUAGE] = client.i18n.t(i18n::Key::LanguageTab);
                        let count = categories.len();
                        let gaps = (count.saturating_sub(1)) as f32;
                        let base_w = ((sheet.w - gaps) / count as f32).floor().max(60.0);
                        let mut widths = vec![base_w; count];
                        widths[count - 1] =
                            (sheet.w - gaps - base_w * (count - 1) as f32).max(base_w);
                        let body = widgets.property_sheet_tabs(
                            sheet,
                            OTHER_CAT_BASE,
                            &categories,
                            self.other_cat,
                            &widths,
                        );
                        let detail_x = body.x + 16.0;
                        let detail_w = (body.w - 32.0).max(0.0);
                        let body_y = body.y + 12.0;
                        match self.other_cat {
                            OTHER_CAT_DISCORD => {
                                let rpc_enabled = settings.get("discord_rpc") == "1";
                                let spec = &other_rows()[0];
                                draw_check(
                                    widgets,
                                    CONTROLS,
                                    rect(detail_x, body_y, detail_w, 20.0),
                                    catalog.t(spec.1),
                                    rpc_enabled,
                                    spec.4,
                                );
                                options::caption_small(
                                    widgets,
                                    rect(detail_x + 24.0, body_y + 20.0, detail_w - 24.0, 15.0),
                                    catalog.t(
                                        i18n::Key::OptionsRequiresARunningLocalDiscordDesktopClient,
                                    ),
                                    MUTED,
                                );
                                widgets.fill(
                                    rect(detail_x, body_y + 38.0, detail_w, 1.0),
                                    [96, 108, 86, 255],
                                );

                                for (n, row_idx) in [2usize, 3, 4].into_iter().enumerate() {
                                    let opt = &other_rows()[row_idx];
                                    let y = body_y + 44.0 + n as f32 * 34.0;
                                    draw_check(
                                        widgets,
                                        CONTROLS + row_idx,
                                        rect(detail_x, y, detail_w, 20.0),
                                        catalog.t(opt.1),
                                        settings.get(opt.0) != "0",
                                        rpc_enabled && opt.4,
                                    );
                                    options::caption_small(
                                        widgets,
                                        rect(detail_x + 24.0, y + 18.0, detail_w - 24.0, 15.0),
                                        opt.2.map_or("", |key| catalog.t(key)),
                                        if rpc_enabled { MUTED } else { DISABLED },
                                    );
                                }

                                draw_check(
                                    widgets,
                                    OTHER_DISCORD_LOCALIZE,
                                    rect(detail_x, body_y + 146.0, detail_w, 22.0),
                                    catalog.t(i18n::Key::DiscordLocalize),
                                    settings.get("discord_rpc_localize") == "1",
                                    rpc_enabled,
                                );

                                let timer_y = body_y + 176.0;
                                options::caption(
                                    widgets,
                                    rect(detail_x, timer_y, 140.0, 22.0),
                                    catalog.t(i18n::Key::OptionsElapsedTimer),
                                    if rpc_enabled { GRAY } else { DISABLED },
                                );
                                let elapsed_val = settings.get("discord_rpc_show_elapsed");
                                let elapsed_box = rect(detail_x + 146.0, timer_y, 235.0, 24.0);
                                if rpc_enabled {
                                    widgets.combo_box(
                                        OTHER_DISCORD_ELAPSED_COMBO,
                                        elapsed_box,
                                        translated_choice(
                                            catalog,
                                            discord_elapsed_label(elapsed_val),
                                        ),
                                        self.option_combo == Some(OTHER_DISCORD_ELAPSED_COMBO),
                                    );
                                    if self.option_combo == Some(OTHER_DISCORD_ELAPSED_COMBO) {
                                        let selected = DISCORD_ELAPSED_MODES
                                            .iter()
                                            .position(|v| *v == elapsed_val)
                                            .unwrap_or(1);
                                        self.max_scroll = paint_combo_menu(
                                            widgets,
                                            elapsed_box,
                                            &translated_choices(catalog, DISCORD_ELAPSED_LABELS),
                                            selected,
                                            self.scroll,
                                            DISCORD_ELAPSED_LABELS.len(),
                                            self.armed_option.or(Some(selected)),
                                            COMBO_ITEMS,
                                        );
                                        self.scroll = self.scroll.min(self.max_scroll);
                                    }
                                } else {
                                    widgets.inset(elapsed_box);
                                    widgets.fill(
                                        rect(
                                            elapsed_box.x + 1.0,
                                            elapsed_box.y + 1.0,
                                            elapsed_box.w - 2.0,
                                            elapsed_box.h - 2.0,
                                        ),
                                        [62, 70, 56, 255],
                                    );
                                    options::caption(
                                        widgets,
                                        rect(
                                            elapsed_box.x + 6.0,
                                            elapsed_box.y + 2.0,
                                            elapsed_box.w - 28.0,
                                            20.0,
                                        ),
                                        translated_choice(
                                            catalog,
                                            discord_elapsed_label(elapsed_val),
                                        ),
                                        DISABLED,
                                    );
                                }
                            }
                            OTHER_CAT_STARTUP => {
                                options::caption(
                                    widgets,
                                    rect(detail_x, body_y, detail_w, 20.0),
                                    catalog.t(i18n::Key::OptionsOpenOnStartup),
                                    GRAY,
                                );
                                let startup_val = settings.get("ui_startup_dialog");
                                let startup_box = rect(detail_x, body_y + 22.0, 220.0, 24.0);
                                widgets.combo_box(
                                    OTHER_STARTUP_COMBO,
                                    startup_box,
                                    translated_choice(catalog, startup_dialog_label(startup_val)),
                                    self.option_combo == Some(OTHER_STARTUP_COMBO),
                                );
                                options::caption_small(
                                    widgets,
                                    rect(detail_x, body_y + 50.0, detail_w, 16.0),
                                    catalog.t(i18n::Key::OptionsWindowOpenedAutomaticallyWhenTheClientLaunches),
                                    MUTED,
                                );

                                let widescreen = &other_rows()[1];
                                draw_check(
                                    widgets,
                                    CONTROLS + 1,
                                    rect(detail_x, body_y + 80.0, detail_w, 22.0),
                                    catalog.t(widescreen.1),
                                    settings.get(widescreen.0) == "1",
                                    widescreen.4,
                                );
                                options::caption_small(
                                    widgets,
                                    rect(detail_x + 24.0, body_y + 104.0, detail_w - 24.0, 16.0),
                                    widescreen.2.map_or("", |key| catalog.t(key)),
                                    MUTED,
                                );

                                let browser_mode = settings.get("cl_html_browser");
                                options::caption(
                                    widgets,
                                    rect(detail_x, body_y + 132.0, detail_w, 20.0),
                                    catalog.t(i18n::Key::OptionsHtmlBrowser),
                                    GRAY,
                                );
                                let browser_box = rect(detail_x, body_y + 154.0, 220.0, 24.0);
                                let browser_index = BROWSER_MODES
                                    .iter()
                                    .position(|v| *v == browser_mode)
                                    .unwrap_or(0);
                                widgets.combo_box(
                                    OTHER_BROWSER_COMBO,
                                    browser_box,
                                    translated_choice(catalog, BROWSER_MODE_LABELS[browser_index]),
                                    self.option_combo == Some(OTHER_BROWSER_COMBO),
                                );
                                options::caption_small(
                                    widgets,
                                    rect(detail_x, body_y + 182.0, detail_w, 16.0),
                                    catalog.t(i18n::Key::OptionsHtmlBrowserHint),
                                    MUTED,
                                );
                                if self.option_combo == Some(OTHER_BROWSER_COMBO) {
                                    self.max_scroll = paint_combo_menu(
                                        widgets,
                                        browser_box,
                                        &translated_choices(catalog, BROWSER_MODE_LABELS),
                                        browser_index,
                                        self.scroll,
                                        BROWSER_MODE_LABELS.len(),
                                        self.armed_option.or(Some(browser_index)),
                                        COMBO_ITEMS,
                                    );
                                    self.scroll = self.scroll.min(self.max_scroll);
                                }

                                if self.option_combo == Some(OTHER_STARTUP_COMBO) {
                                    let selected = STARTUP_DIALOGS
                                        .iter()
                                        .position(|v| *v == startup_val)
                                        .unwrap_or(0);
                                    self.max_scroll = paint_combo_menu(
                                        widgets,
                                        startup_box,
                                        &translated_choices(catalog, STARTUP_DIALOG_LABELS),
                                        selected,
                                        self.scroll,
                                        STARTUP_DIALOG_LABELS.len(),
                                        self.armed_option.or(Some(selected)),
                                        COMBO_ITEMS,
                                    );
                                    self.scroll = self.scroll.min(self.max_scroll);
                                }
                            }
                            OTHER_CAT_LANGUAGE => {
                                use i18n::{Key, tr};

                                let i18n = &client.i18n;
                                let info = i18n.active_info();
                                let automatic = tr!(
                                    i18n,
                                    Key::LanguageAuto,
                                    lang = i18n.detected_system_info().meta.name
                                );
                                let locales = i18n.available();
                                let selected = if i18n.requested() == "auto" {
                                    0
                                } else {
                                    locales
                                        .iter()
                                        .position(|locale| locale.meta.code == i18n.active_code())
                                        .map_or(0, |index| index + 1)
                                };
                                options::caption(
                                    widgets,
                                    rect(detail_x, body_y, detail_w, 20.0),
                                    i18n.t(Key::LanguageLabel),
                                    GRAY,
                                );
                                let lang_box =
                                    rect(detail_x, body_y + 22.0, detail_w.min(280.0), 24.0);
                                let opened = self.option_combo == Some(OTHER_LANGUAGE_COMBO);
                                let display = if selected == 0 {
                                    &automatic
                                } else {
                                    &info.meta.name
                                };
                                widgets.combo_box(OTHER_LANGUAGE_COMBO, lang_box, display, opened);
                                let coverage = tr!(
                                    i18n,
                                    Key::LanguageCoverage,
                                    percent = info.coverage_percent(),
                                    translated = info.translated_keys,
                                    total = info.total_keys,
                                );
                                options::caption_small(
                                    widgets,
                                    rect(detail_x, body_y + 52.0, detail_w, 16.0),
                                    &coverage,
                                    MUTED,
                                );
                                let source = i18n.t(if info.has_external_override {
                                    Key::LanguageSourceOverride
                                } else if info.is_builtin {
                                    Key::LanguageSourceBuiltin
                                } else {
                                    Key::LanguageSourceCustom
                                });
                                let attribution = info.meta.author.as_ref().map_or_else(
                                    || source.to_owned(),
                                    |author| format!("{source} · {author}"),
                                );
                                options::caption_small(
                                    widgets,
                                    rect(detail_x, body_y + 72.0, detail_w, 16.0),
                                    &attribution,
                                    MUTED,
                                );
                                widgets.button(
                                    OTHER_LANGUAGE_RELOAD,
                                    rect(detail_x, body_y + 98.0, detail_w.min(240.0), 24.0),
                                    i18n.t(Key::LanguageReload),
                                    false,
                                    "",
                                );
                                if let Some(user_dir) = i18n.user_dir() {
                                    let hint = tr!(
                                        i18n,
                                        Key::LanguageCustomHint,
                                        path = user_dir.display()
                                    );
                                    options::caption_small(
                                        widgets,
                                        rect(detail_x, body_y + 130.0, detail_w, 16.0),
                                        &hint,
                                        MUTED,
                                    );
                                }
                                if opened {
                                    let labels: Vec<_> = std::iter::once(automatic.as_str())
                                        .chain(
                                            locales
                                                .iter()
                                                .take(511)
                                                .map(|locale| locale.meta.name.as_str()),
                                        )
                                        .collect();
                                    self.max_scroll = paint_combo_menu(
                                        widgets,
                                        lang_box,
                                        &labels,
                                        selected,
                                        self.scroll,
                                        6,
                                        self.armed_option.or(Some(selected)),
                                        COMBO_ITEMS,
                                    );
                                    self.scroll = self.scroll.min(self.max_scroll);
                                }
                            }
                            OTHER_CAT_CONFIGS => {
                                let left_w = if localized_options { 276.0 } else { 212.0 };
                                let right_x = detail_x + left_w + 14.0;
                                let right_w = (detail_x + detail_w - right_x).max(0.0);
                                let default_cfg = settings.default_config().to_owned();

                                options::caption(
                                    widgets,
                                    rect(detail_x, body_y, left_w, 20.0),
                                    catalog.t(i18n::Key::OptionsConfigsCfg),
                                    GRAY,
                                );
                                let list_h = (body.y + body.h - (body_y + 22.0) - 52.0).max(80.0);
                                let list_r = rect(detail_x, body_y + 22.0, left_w, list_h);
                                widgets.inset(list_r);
                                widgets.fill(
                                    rect(
                                        list_r.x + 1.0,
                                        list_r.y + 1.0,
                                        list_r.w - 2.0,
                                        list_r.h - 2.0,
                                    ),
                                    [46, 52, 43, 255],
                                );
                                if self.other_configs.is_empty() {
                                    options::caption_small(
                                        widgets,
                                        rect(list_r.x + 6.0, list_r.y + 8.0, list_r.w - 12.0, 18.0),
                                        catalog.t(i18n::Key::OptionsNoCfgFilesFound),
                                        MUTED,
                                    );
                                } else {
                                    let max_rows =
                                        ((list_r.h - 4.0) / 20.0).floor().max(1.0) as usize;
                                    for (idx, name) in self
                                        .other_configs
                                        .iter()
                                        .take(
                                            max_rows
                                                .min(OTHER_CFG_ROW_LAST - OTHER_CFG_ROW_BASE + 1),
                                        )
                                        .enumerate()
                                    {
                                        let row_r = rect(
                                            list_r.x + 2.0,
                                            list_r.y + 2.0 + idx as f32 * 20.0,
                                            list_r.w - 4.0,
                                            20.0,
                                        );
                                        let badge = if name.eq_ignore_ascii_case(&default_cfg) {
                                            " [Def]".to_owned()
                                        } else {
                                            match settings.config_trigger(name) {
                                                crate::settings::ConfigTrigger::Manual => {
                                                    String::new()
                                                }
                                                crate::settings::ConfigTrigger::ServerConnect(
                                                    _,
                                                ) => " [Srv]".to_owned(),
                                                crate::settings::ConfigTrigger::Keybind(k) => {
                                                    if k.is_empty() {
                                                        String::new()
                                                    } else {
                                                        format!(" [{}]", binds::label(&k))
                                                    }
                                                }
                                            }
                                        };
                                        let label = format!("{name}{badge}");
                                        widgets.menu_item(
                                            OTHER_CFG_ROW_BASE + idx,
                                            row_r,
                                            &label,
                                            self.other_cfg_selected == Some(idx),
                                        );
                                    }
                                }

                                let button_w = (left_w - 12.0) / 3.0;
                                let btn_y = list_r.y + list_r.h + 8.0;
                                let has_sel = self.other_cfg_selected.is_some();
                                widgets.button_enabled(
                                    OTHER_CFG_LOAD,
                                    rect(detail_x, btn_y, button_w, 24.0),
                                    catalog.t(i18n::Key::CommonLoad),
                                    false,
                                    "",
                                    has_sel,
                                    false,
                                );
                                widgets.button_enabled(
                                    OTHER_CFG_SET_DEFAULT,
                                    rect(detail_x + button_w + 6.0, btn_y, button_w, 24.0),
                                    catalog.t(i18n::Key::OptionsFeedbackConfigDefaultButton),
                                    false,
                                    "",
                                    has_sel,
                                    false,
                                );
                                widgets.button_enabled(
                                    OTHER_CFG_REFRESH,
                                    rect(detail_x + 2.0 * (button_w + 6.0), btn_y, button_w, 24.0),
                                    catalog.t(i18n::Key::CommonRefresh),
                                    false,
                                    "",
                                    true,
                                    false,
                                );

                                // Right column: Autoexec rule editor for the selected config.
                                options::caption(
                                    widgets,
                                    rect(right_x, body_y, right_w, 20.0),
                                    catalog.t(i18n::Key::OptionsAutoexecTrigger),
                                    if has_sel { GRAY } else { DISABLED },
                                );
                                let selected_name = self
                                    .other_cfg_selected
                                    .and_then(|i| self.other_configs.get(i))
                                    .cloned();
                                if let Some(name) = selected_name {
                                    let trigger = settings.config_trigger(&name);
                                    let trig_idx = match &trigger {
                                        crate::settings::ConfigTrigger::Manual => 0,
                                        crate::settings::ConfigTrigger::ServerConnect(_) => 1,
                                        crate::settings::ConfigTrigger::Keybind(_) => 2,
                                    };
                                    let trig_box = rect(right_x, body_y + 22.0, right_w, 24.0);
                                    widgets.combo_box(
                                        OTHER_CFG_TRIGGER_COMBO,
                                        trig_box,
                                        translated_choice(catalog, CFG_TRIGGER_LABELS[trig_idx]),
                                        self.option_combo == Some(OTHER_CFG_TRIGGER_COMBO),
                                    );

                                    let sub_y = body_y + 54.0;
                                    match trigger {
                                        crate::settings::ConfigTrigger::Manual => {
                                            let note = if name.eq_ignore_ascii_case(&default_cfg) {
                                                catalog.t(i18n::Key::OptionsDefaultConfigRestoredOnDisconnect)
                                            } else {
                                                catalog.t(i18n::Key::OptionsManualOnlyUseLoadOrExec)
                                            };
                                            options::caption_small(
                                                widgets,
                                                rect(right_x, sub_y, right_w, 16.0),
                                                note,
                                                MUTED,
                                            );
                                        }
                                        crate::settings::ConfigTrigger::ServerConnect(addrs) => {
                                            let srv_h =
                                                (list_r.y + list_r.h - sub_y - 30.0).max(52.0);
                                            let srv_r = rect(right_x, sub_y, right_w, srv_h);
                                            widgets.inset(srv_r);
                                            widgets.fill(
                                                rect(
                                                    srv_r.x + 1.0,
                                                    srv_r.y + 1.0,
                                                    srv_r.w - 2.0,
                                                    srv_r.h - 2.0,
                                                ),
                                                [46, 52, 43, 255],
                                            );
                                            if addrs.is_empty() {
                                                options::caption_small(
                                                    widgets,
                                                    rect(
                                                        srv_r.x + 6.0,
                                                        srv_r.y + 6.0,
                                                        srv_r.w - 12.0,
                                                        16.0,
                                                    ),
                                                    catalog.t(i18n::Key::OptionsNoServersAttached),
                                                    MUTED,
                                                );
                                            } else {
                                                let max_s =
                                                    ((srv_r.h - 4.0) / 18.0).floor().max(1.0)
                                                        as usize;
                                                for (s_idx, addr) in addrs
                                                    .iter()
                                                    .take(max_s.min(
                                                        OTHER_CFG_SRV_LAST - OTHER_CFG_SRV_BASE + 1,
                                                    ))
                                                    .enumerate()
                                                {
                                                    let sr = rect(
                                                        srv_r.x + 2.0,
                                                        srv_r.y + 2.0 + s_idx as f32 * 18.0,
                                                        srv_r.w - 4.0,
                                                        18.0,
                                                    );
                                                    let txt = self
                                                        .browser
                                                        .servers
                                                        .get(addr)
                                                        .filter(|(s, _)| !s.name.is_empty())
                                                        .map(|(s, _)| s.name.clone())
                                                        .unwrap_or_else(|| addr.to_string());
                                                    widgets.menu_item(
                                                        OTHER_CFG_SRV_BASE + s_idx,
                                                        sr,
                                                        &txt,
                                                        self.other_cfg_srv_selected == Some(s_idx),
                                                    );
                                                }
                                            }
                                            let sbtn_y = srv_r.y + srv_r.h + 6.0;
                                            widgets.button_enabled(
                                                OTHER_CFG_IMPORT_FAVS,
                                                rect(right_x, sbtn_y, 144.0, 24.0),
                                                catalog.t(i18n::Key::OptionsImportFavorites),
                                                false,
                                                "",
                                                true,
                                                false,
                                            );
                                            widgets.button_enabled(
                                                OTHER_CFG_REMOVE_SRV,
                                                rect(right_x + 152.0, sbtn_y, 76.0, 24.0),
                                                catalog.t(i18n::Key::CommonRemove),
                                                false,
                                                "",
                                                self.other_cfg_srv_selected.is_some(),
                                                false,
                                            );
                                        }
                                        crate::settings::ConfigTrigger::Keybind(key) => {
                                            let capturing = self.other_cfg_capturing.is_some();
                                            let key_label = if let Some(held) =
                                                &self.other_cfg_capturing
                                            {
                                                if held.is_empty() {
                                                    catalog
                                                        .t(i18n::Key::OptionsPressKeyOrCombo)
                                                        .to_owned()
                                                } else {
                                                    let preview = binds::normalize(&held.join("+"));
                                                    i18n::tr!(
                                                        catalog,
                                                        i18n::Key::OptionsFeedbackHoldingKeys,
                                                        keys = binds::label(&preview)
                                                    )
                                                }
                                            } else if key.is_empty() {
                                                catalog.t(i18n::Key::OptionsBoundKeyNone).to_owned()
                                            } else {
                                                i18n::tr!(
                                                    catalog,
                                                    i18n::Key::OptionsFeedbackBoundKeyKey,
                                                    key = binds::label(&key)
                                                )
                                            };
                                            options::caption(
                                                widgets,
                                                rect(right_x, sub_y, right_w, 20.0),
                                                &key_label,
                                                if capturing { [196, 181, 80, 255] } else { GRAY },
                                            );
                                            widgets.button_enabled(
                                                OTHER_CFG_SET_KEY,
                                                rect(right_x, sub_y + 24.0, 96.0, 24.0),
                                                if capturing {
                                                    catalog.t(i18n::Key::OptionsListening)
                                                } else {
                                                    catalog.t(i18n::Key::OptionsSetKey)
                                                },
                                                false,
                                                "",
                                                !capturing,
                                                false,
                                            );
                                            widgets.button_enabled(
                                                OTHER_CFG_CLEAR_KEY,
                                                rect(right_x + 104.0, sub_y + 24.0, 76.0, 24.0),
                                                catalog.t(i18n::Key::OptionsClear),
                                                false,
                                                "",
                                                !key.is_empty(),
                                                false,
                                            );

                                            if let Some((_, conf_key, old_cmd)) =
                                                &self.other_cfg_conflict
                                            {
                                                let warn_y = sub_y + 56.0;
                                                let nice = binds::label(conf_key);
                                                options::caption_small(
                                                    widgets,
                                                    rect(right_x, warn_y, right_w, 16.0),
                                                    &i18n::tr!(catalog, i18n::Key::OptionsFeedbackKeyIsBoundToCommand,
                                                        key = nice, command = old_cmd),
                                                    [220, 180, 70, 255],
                                                );
                                                options::caption_small(
                                                    widgets,
                                                    rect(right_x, warn_y + 16.0, right_w, 16.0),
                                                    catalog.t(i18n::Key::OptionsOverrideOldActionWillBeUnbound),
                                                    MUTED,
                                                );
                                                widgets.button_enabled(
                                                    OTHER_CFG_CONFLICT_OK,
                                                    rect(right_x, warn_y + 36.0, 88.0, 24.0),
                                                    catalog.t(i18n::Key::OptionsOverride),
                                                    false,
                                                    "",
                                                    true,
                                                    false,
                                                );
                                                widgets.button_enabled(
                                                    OTHER_CFG_CONFLICT_CANCEL,
                                                    rect(right_x + 96.0, warn_y + 36.0, 80.0, 24.0),
                                                    catalog.t(i18n::Key::CommonCancel),
                                                    false,
                                                    "",
                                                    true,
                                                    false,
                                                );
                                            }
                                        }
                                    }

                                    // Paint trigger combo menu last so it draws over the right column.
                                    if self.option_combo == Some(OTHER_CFG_TRIGGER_COMBO) {
                                        self.max_scroll = paint_combo_menu(
                                            widgets,
                                            trig_box,
                                            &translated_choices(catalog, CFG_TRIGGER_LABELS),
                                            trig_idx,
                                            self.scroll,
                                            CFG_TRIGGER_LABELS.len(),
                                            self.armed_option.or(Some(trig_idx)),
                                            COMBO_ITEMS,
                                        );
                                        self.scroll = self.scroll.min(self.max_scroll);
                                    }
                                } else {
                                    options::caption_small(
                                        widgets,
                                        rect(right_x, body_y + 24.0, right_w, 16.0),
                                        catalog.t(i18n::Key::OptionsSelectAConfigOnTheLeft),
                                        MUTED,
                                    );
                                }

                                if let Some(status) = &self.other_cfg_status {
                                    options::caption_small(
                                        widgets,
                                        rect(detail_x, btn_y + 26.0, detail_w, 16.0),
                                        status,
                                        [196, 181, 80, 255],
                                    );
                                }
                            }
                            OTHER_CAT_WINDOWS => {
                                let spec = &other_rows()[5];
                                draw_check(
                                    widgets,
                                    CONTROLS + 5,
                                    rect(detail_x, body_y, detail_w, 22.0),
                                    catalog.t(spec.1),
                                    settings.get(spec.0) != "0",
                                    spec.4,
                                );
                                options::caption_small(
                                    widgets,
                                    rect(detail_x + 24.0, body_y + 22.0, detail_w - 24.0, 16.0),
                                    spec.2.map_or("", |key| catalog.t(key)),
                                    MUTED,
                                );
                                widgets.fill(
                                    rect(detail_x, body_y + 46.0, detail_w, 1.0),
                                    [96, 108, 86, 255],
                                );
                                widgets.button_enabled(
                                    OTHER_WIN_RESET,
                                    rect(detail_x, body_y + 58.0, 250.0, 24.0),
                                    catalog.t(i18n::Key::OptionsResetWindowLayout),
                                    false,
                                    "",
                                    true,
                                    false,
                                );
                                options::caption_small(
                                    widgets,
                                    rect(detail_x, body_y + 88.0, detail_w, 16.0),
                                    catalog.t(i18n::Key::OptionsReturnsAllDialogsToTheCenterWithTheirDefaultSize),
                                    MUTED,
                                );
                                if let Some(status) = &self.other_cfg_status {
                                    options::caption_small(
                                        widgets,
                                        rect(detail_x, body_y + 112.0, detail_w, 16.0),
                                        status,
                                        [196, 181, 80, 255],
                                    );
                                }
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }

                let dirty = self.options.as_ref().is_some_and(|(before, draft)| {
                    !before.same_options(draft)
                        || (matches!(self.option_field, "name" | "sensitivity")
                            && self.field.text() != draft.get(self.option_field))
                });
                // Measured: OK/Cancel/Apply at window y=373 → bounds.y + 373.
                let footer_y = bounds.y + bounds.h - 33.0;
                let mut x = bounds.x + bounds.w - 13.0;
                for (id, label, enabled) in [
                    (APPLY, catalog.t(i18n::Key::CommonApply), dirty),
                    (CANCEL, catalog.t(i18n::Key::CommonCancel), true),
                    (OK, catalog.t(i18n::Key::CommonOk), true),
                ] {
                    let width = if localized_options {
                        button_width(label)
                    } else {
                        72.0
                    };
                    x -= width;
                    widgets.button_enabled(
                        id,
                        rect(x, footer_y, width, 24.0),
                        label,
                        false,
                        "",
                        enabled,
                        id == OK,
                    );
                    x -= 8.0;
                }

                if self.advanced.is_some() || self.keyboard_defaults {
                    overlay_from = Some(widgets.paints.len());
                }
                // Only the modal confirmation dims the dialog, as in the original.
                if self.keyboard_defaults {
                    widgets.fill(rect(bounds.x, bounds.y, bounds.w, bounds.h), [0, 0, 0, 85]);
                }
                if let Some(advanced) = &mut self.advanced {
                    let combo = self.option_combo;
                    let scroll = self.scroll;
                    let armed = self.armed_option;
                    info_icon =
                        advanced.paint(widgets, bounds, settings, combo, scroll, armed, catalog);
                }
                if self.keyboard_defaults {
                    let r = rect(
                        (bounds.x + (bounds.w - 400.0) * 0.5 + self.keyboard_defaults_offset[0])
                            .floor(),
                        (bounds.y + (bounds.h - 116.0) * 0.5 + self.keyboard_defaults_offset[1])
                            .floor(),
                        400.0,
                        116.0,
                    );
                    widgets.hit(KB_DEFAULTS_BODY, r, false, "");
                    let (_, icon) = widgets.frame_ex(
                        r,
                        catalog.t(i18n::Key::OptionsKeyboardSettings),
                        (KB_DEFAULTS_DRAG, None, None),
                        1.0,
                        true,
                    );
                    info_icon = icon;
                    question(
                        widgets,
                        r,
                        &[(
                            catalog.t(i18n::Key::OptionsResetAllActionsToUseTheirDefaultKeys),
                            WHITE_TEXT,
                        )],
                        &[
                            (KB_DEFAULTS_OK, catalog.t(i18n::Key::CommonOk), 66.0),
                            (KB_DEFAULTS_CANCEL, catalog.t(i18n::Key::CommonCancel), 66.0),
                        ],
                    );
                }
                if self.game_info_owner == Some(Kind::Options)
                    && let Some(info) = &mut self.game_info
                {
                    overlay_from = overlay_from.or(Some(widgets.paints.len()));
                    info_icon = info.paint(widgets, bounds, catalog);
                }
            }
            Kind::Servers => {
                if self.filters.open && self.add_server.is_none() && self.masters.is_none() {
                    self.filters.map = self.field.text().to_owned();
                }
                if let Some(error) = self.browser.last_error.take() {
                    self.error = Some(i18n::tr!(
                        catalog,
                        i18n::Key::ServersRequestFailed,
                        error = error
                    ));
                }
                // Measured from the retail 1271x679 Servers dialog.
                let sheet = rect(
                    bounds.x + 8.0,
                    bounds.y + 44.0,
                    bounds.w - 16.0,
                    bounds.h - 78.0,
                );
                let tabs = [
                    catalog.t(i18n::Key::ServersInternet),
                    catalog.t(i18n::Key::ServersFavorites),
                    catalog.t(i18n::Key::ServersHistory),
                    catalog.t(i18n::Key::ServersSpectate),
                    catalog.t(i18n::Key::ServersLan),
                    catalog.t(i18n::Key::ServersFriends),
                ];
                widgets.property_sheet_tabs(
                    sheet,
                    TABS,
                    &tabs,
                    self.page.min(SERVER_TABS.len() - 1),
                    &tab_widths(&tabs, sheet.w, &[75.0, 85.0, 72.0, 83.0, 72.0, 72.0]),
                );
                let filter_h = if self.filters.open { 92.0 } else { 0.0 };
                let list = rect(
                    bounds.x + 8.0,
                    bounds.y + 80.0,
                    bounds.w - 16.0,
                    (bounds.h - 158.0 - filter_h).max(40.0),
                );
                let mut addresses: Vec<_> = match self.page {
                    SERVER_PAGE_INTERNET | SERVER_PAGE_LAN => {
                        self.browser.servers.keys().copied().collect()
                    }
                    SERVER_PAGE_FAVORITES => settings.favourites.iter().copied().collect(),
                    SERVER_PAGE_HISTORY => self.history_servers(),
                    _ => Vec::new(),
                };
                addresses.retain(|address| {
                    self.browser
                        .servers
                        .get(address)
                        .map(|(info, ping)| self.filters.accepts(info, *ping))
                        .unwrap_or_else(|| {
                            // Favourites / history without a live reply still show.
                            matches!(self.page, SERVER_PAGE_FAVORITES | SERVER_PAGE_HISTORY)
                                && self.filters.map.is_empty()
                                && self.filters.latency == 0
                                && self.filters.anticheat == 0
                                && !self.filters.not_full
                                && !self.filters.has_users
                                && !self.filters.no_password
                        })
                });
                self.sort.sort(&mut addresses, |a, b, column| {
                    server_order(&self.browser, a, b, column)
                });
                let total = addresses.len();
                let visible = ((list.h - 22.0) / SERVER_ROW).max(0.0) as usize;
                // Servers still arriving must not slide the selected one, or
                // with none on screen the top row of a scrolled list.
                let shown = self.scroll..self.scroll + visible;
                let anchor = self
                    .selected
                    .and_then(|selected| self.listed.iter().position(|&a| a == selected))
                    .filter(|row| shown.contains(row))
                    .or((self.scroll > 0).then_some(self.scroll));
                if let Some(old) = anchor
                    && let Some(address) = self.listed.get(old)
                    && let Some(new) = addresses.iter().position(|a| a == address)
                {
                    self.scroll = new.saturating_sub(old - self.scroll);
                }
                self.max_scroll = total.saturating_sub(visible);
                self.scroll = self.scroll.min(self.max_scroll);
                self.rows = addresses
                    .iter()
                    .skip(self.scroll)
                    .take(visible)
                    .copied()
                    .collect();
                self.listed = addresses;
                self.header = rect(list.x + 1.0, list.y + 1.0, list.w - 19.0, 18.0);
                server_list(
                    &mut widgets,
                    list,
                    &self.columns,
                    &self.rows,
                    total,
                    &self.browser,
                    catalog,
                    self.selected,
                    self.game_info_owner != Some(Kind::Servers)
                        && self.masters.is_none()
                        && self.add_server.is_none(),
                    ListView {
                        row_ids: ROWS,
                        interactive: true,
                        marked: None,
                    },
                );
                if let Some(moving) = self.moving.filter(|moving| moving.dragged) {
                    moving_header(
                        &mut widgets,
                        self.header,
                        &self.columns,
                        moving,
                        total,
                        catalog,
                        self.point[0],
                    );
                }
                let refreshing = self.browser.refreshing();
                let muted = [160, 170, 149, 255];
                if total == 0 && !refreshing {
                    let message = match self.page {
                        SERVER_PAGE_INTERNET => {
                            catalog.t(i18n::Key::ServersNoInternetGamesRespondedToTheQuery)
                        }
                        SERVER_PAGE_FAVORITES => {
                            catalog.t(i18n::Key::ServersNoFavoriteServersHaveBeenAdded)
                        }
                        SERVER_PAGE_HISTORY => {
                            catalog.t(i18n::Key::ServersNoServersHaveBeenRecentlyConnectedTo)
                        }
                        SERVER_PAGE_SPECTATE => {
                            catalog.t(i18n::Key::ServersNoSpectateGamesRespondedToTheQuery)
                        }
                        SERVER_PAGE_LAN => catalog.t(i18n::Key::ServersNoLanServersFound),
                        SERVER_PAGE_FRIENDS => {
                            catalog.t(i18n::Key::ServersNoFriendsGamesRespondedToTheQuery)
                        }
                        _ => catalog.t(i18n::Key::ServersNoServersFound),
                    };
                    widgets.caption(
                        rect(list.x + 10.0, list.y + 24.0, list.w - 40.0, 20.0),
                        message,
                        muted,
                    );
                }
                widgets.menu_scroll_bar(
                    SCROLL_IDS,
                    rect(list.x + list.w - 19.0, list.y + 1.0, 18.0, list.h - 2.0),
                    self.scroll,
                    visible.max(1),
                    self.max_scroll + visible.max(1),
                );

                let y = bounds.y + bounds.h - 68.0;
                let change_w = button_width(catalog.t(i18n::Key::ServersChangeFilters));
                let change = rect(bounds.x + 16.0, y, change_w, 24.0);
                widgets.button_enabled(
                    FILTERS,
                    change,
                    if self.filters.open {
                        ""
                    } else {
                        catalog.t(i18n::Key::ServersChangeFilters)
                    },
                    false,
                    "",
                    true,
                    false,
                );
                if self.filters.open {
                    widgets.caption(
                        rect(change.x + 6.0, y, change_w - 8.0, 24.0),
                        catalog.t(i18n::Key::ServersChangeFilters),
                        CREATE_GOLD,
                    );
                }

                let selected = self.selected.is_some();
                let has_servers = !self.browser.servers.is_empty();
                let refresh = if refreshing {
                    catalog.t(i18n::Key::ServersStopRefresh)
                } else {
                    catalog.t(i18n::Key::ServersRefresh)
                };
                let right_buttons: Vec<(usize, &str, bool)> = match self.page {
                    SERVER_PAGE_INTERNET => vec![
                        (
                            QUICK,
                            catalog.t(i18n::Key::ServersQuickRefresh),
                            has_servers && !refreshing,
                        ),
                        (
                            REFRESH,
                            if refreshing {
                                refresh
                            } else {
                                catalog.t(i18n::Key::ServersRefreshAll)
                            },
                            true,
                        ),
                        (OK, catalog.t(i18n::Key::ServersConnect), selected),
                    ],
                    SERVER_PAGE_FAVORITES => vec![
                        (
                            FAVOURITE,
                            catalog.t(i18n::Key::ServersAddCurrentServer),
                            false,
                        ),
                        (ADD, catalog.t(i18n::Key::ServersAddAServer), true),
                        (REFRESH, refresh, true),
                        (OK, catalog.t(i18n::Key::ServersConnect), selected),
                    ],
                    SERVER_PAGE_HISTORY => vec![
                        (ADD, catalog.t(i18n::Key::ServersAddAServer), true),
                        (REFRESH, refresh, true),
                        (OK, catalog.t(i18n::Key::ServersConnect), selected),
                    ],
                    SERVER_PAGE_LAN => vec![
                        (REFRESH, refresh, true),
                        (OK, catalog.t(i18n::Key::ServersConnect), selected),
                    ],
                    _ => vec![(OK, catalog.t(i18n::Key::ServersConnect), selected)],
                };
                let mut x = bounds.x + bounds.w - 12.0;
                for (id, label, enabled) in right_buttons.into_iter().rev() {
                    let width = button_width(label);
                    x -= width;
                    widgets.button_enabled(
                        id,
                        rect(x, y, width, 24.0),
                        label,
                        false,
                        "",
                        enabled,
                        id == OK && enabled,
                    );
                    x -= 6.0;
                }
                let master_w = button_width(catalog.t(i18n::Key::ServersMasterServers));
                let master = rect(change.x + change_w + 6.0, y, master_w, 24.0);
                widgets.button_enabled(
                    masters::OPEN,
                    master,
                    catalog.t(i18n::Key::ServersMasterServers),
                    false,
                    "",
                    true,
                    false,
                );
                let summary_x = master.x + master_w + 4.0;
                widgets.caption(
                    rect(summary_x, y, (x - summary_x).max(0.0), 24.0),
                    &self.filters.summary(catalog),
                    muted,
                );
                if refreshing {
                    widgets.caption(
                        rect(bounds.x + 11.0, bounds.y + bounds.h - 27.0, 400.0, 20.0),
                        catalog.t(i18n::Key::ServersRefreshingServerList),
                        [216, 222, 211, 255],
                    );
                }

                if self.filters.open {
                    let top = bounds.y + bounds.h - 162.0;
                    let text = [216, 222, 211, 255];
                    let label = |widgets: &mut Widgets<'_>, right: f32, row: f32, value: &str| {
                        widgets.paints.push(WidgetPaint::Text(
                            rect(bounds.x + right - 90.0, top + row * 30.0, 90.0, 24.0),
                            value.into(),
                            text,
                            Align::Right,
                            Role::Normal,
                        ));
                    };
                    label(&mut widgets, 64.0, 0.0, catalog.t(i18n::Key::ServersGame));
                    label(&mut widgets, 64.0, 1.0, catalog.t(i18n::Key::ServersMap));
                    label(
                        &mut widgets,
                        314.0,
                        0.0,
                        catalog.t(i18n::Key::ServersLatency),
                    );
                    label(
                        &mut widgets,
                        314.0,
                        1.0,
                        catalog.t(i18n::Key::ServersAntiCheat),
                    );
                    widgets.combo_box_enabled(
                        COMBO,
                        rect(bounds.x + 68.0, top, 164.0, 24.0),
                        "Counter-Strike",
                        false,
                        false,
                    );
                    field = Some(rect(bounds.x + 68.0, top + 30.0, 164.0, 24.0));
                    let latency_options = [
                        catalog.t(i18n::Key::ServersFilterAll),
                        "< 50",
                        "< 100",
                        "< 150",
                        "< 250",
                        "< 350",
                        "< 600",
                    ];
                    let anticheat_options = [
                        catalog.t(i18n::Key::ServersFilterAll),
                        catalog.t(i18n::Key::ServersFilterSecure),
                        catalog.t(i18n::Key::ServersFilterNotSecure),
                    ];
                    // <All> leaves the closed field blank, as retail does.
                    let latency = rect(bounds.x + 319.0, top, 112.0, 24.0);
                    let anticheat = rect(bounds.x + 319.0, top + 30.0, 112.0, 24.0);
                    for (id, r, options, chosen, open) in [
                        (
                            LATENCY_COMBO,
                            latency,
                            latency_options.as_slice(),
                            self.filters.latency,
                            1,
                        ),
                        (
                            ANTICHEAT_COMBO,
                            anticheat,
                            anticheat_options.as_slice(),
                            self.filters.anticheat,
                            2,
                        ),
                    ] {
                        let value = if chosen == 0 { "" } else { options[chosen] };
                        widgets.combo_box(id, r, value, self.filter_combo == open);
                    }
                    for (index, (id, label, checked)) in [
                        (
                            CHECK_FULL,
                            catalog.t(i18n::Key::ServersServerNotFull),
                            self.filters.not_full,
                        ),
                        (
                            CHECK_USERS,
                            catalog.t(i18n::Key::ServersHasUsersPlaying),
                            self.filters.has_users,
                        ),
                        (
                            CHECK_PASS,
                            catalog.t(i18n::Key::ServersIsNotPasswordProtectedCapitalized),
                            self.filters.no_password,
                        ),
                        (
                            CHECK_STEAM,
                            catalog.t(i18n::Key::ServersHasAssociatedSteamAccount),
                            self.filters.steam_account,
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        widgets.check_tick(
                            id,
                            rect(
                                bounds.x + 447.0,
                                top - 4.0 + index as f32 * 24.0,
                                270.0,
                                24.0,
                            ),
                            label,
                            checked,
                        );
                    }
                    // Drawn last so an open list covers the footer.
                    let open = match self.filter_combo {
                        1 => Some((latency, latency_options.as_slice())),
                        2 => Some((anticheat, anticheat_options.as_slice())),
                        _ => None,
                    };
                    if let Some((r, options)) = open {
                        let menu =
                            rect(r.x, r.y + r.h + 1.0, r.w, options.len() as f32 * 22.0 + 2.0);
                        widgets.menu(menu);
                        for (index, option) in options.iter().enumerate() {
                            let id = CHOICES + index;
                            let hot =
                                widgets.input.hover == Some(id) || widgets.input.focus == Some(id);
                            widgets.menu_item(
                                id,
                                rect(
                                    menu.x + 1.0,
                                    menu.y + index as f32 * 22.0,
                                    menu.w - 2.0,
                                    22.0,
                                ),
                                option,
                                hot,
                            );
                        }
                    }
                }
                if let Some([x, y]) = self.column_menu {
                    let h = (SERVER_COLUMNS + 1) as f32 * 22.0 + 2.0;
                    let servers = i18n::tr!(catalog, i18n::Key::ServersCount, total = total);
                    // Retail's width, grown so a long server count still fits.
                    let reset = catalog.t(i18n::Key::ServersResetColumns);
                    let w = (button_width(&servers).max(button_width(reset)) + 20.0).max(145.0);
                    let menu = rect(
                        (x + 9.0).min(size[0] / self.scale - w),
                        (y - 3.0).min(size[1] / self.scale - h),
                        w,
                        h,
                    );
                    widgets.menu(menu);
                    for (index, column) in self.columns.order.into_iter().enumerate() {
                        let name = if column == NAME_COLUMN && total > 0 {
                            &servers
                        } else {
                            catalog.t(COLUMN_NAMES[column])
                        };
                        let id = COLUMN_ITEMS + column;
                        let row = rect(
                            menu.x + 1.0,
                            menu.y + index as f32 * 22.0,
                            menu.w - 2.0,
                            22.0,
                        );
                        let hot = column != NAME_COLUMN
                            && (widgets.input.hover == Some(id) || widgets.input.focus == Some(id));
                        widgets.column_item(
                            id,
                            row,
                            name,
                            !self.columns.hidden[column],
                            column != NAME_COLUMN,
                            hot,
                        );
                    }
                    let row = rect(menu.x + 1.0, menu.y + h - 24.0, menu.w - 2.0, 22.0);
                    let hot = widgets.input.hover == Some(COLUMNS_RESET)
                        || widgets.input.focus == Some(COLUMNS_RESET);
                    widgets.column_item(COLUMNS_RESET, row, reset, false, true, hot);
                    widgets.fill(
                        rect(row.x + 4.0, row.y, row.w - 8.0, 1.0),
                        [40, 46, 34, 255],
                    );
                }
                if let Some(state) = &mut self.add_server {
                    if self.filters.open {
                        filter_map_stand_in(&mut widgets, bounds, &self.filters.map);
                    }
                    let (r, icon) = state.paint(
                        &mut widgets,
                        bounds,
                        self.field.text(),
                        &settings.favourites,
                        catalog,
                    );
                    info_icon = icon;
                    widgets.fill(r, [62, 70, 55, 255]);
                    widgets.bevel(r, "textentryborder", true);
                    if self.game_info_owner != Some(Kind::Servers) && self.server_menu.is_none() {
                        field = Some(r);
                        widgets.hit(FIELD, r, true, "");
                    } else {
                        // Typed text is drawn last; keep it under what is on top.
                        let value = rect(r.x + 5.0, r.y, r.w - 10.0, r.h);
                        widgets.caption(value, self.field.text(), [216, 222, 211, 255]);
                    }
                }
                if let Some(([x, y], address)) = self.server_menu {
                    let removes = match self.add_server {
                        Some(_) => settings.favourites.contains(&address),
                        None => self.page == SERVER_PAGE_FAVORITES,
                    };
                    let favourite = if removes {
                        catalog.t(i18n::Key::ServersRemoveServerFromFavorites)
                    } else {
                        catalog.t(i18n::Key::ServersAddServerToFavorites)
                    };
                    let labels = [
                        catalog.t(i18n::Key::ServersConnectToServer),
                        catalog.t(i18n::Key::ServersViewServerInfo),
                        catalog.t(i18n::Key::ServersRefreshServer),
                        favourite,
                    ];
                    let w = labels
                        .iter()
                        .map(|label| button_width(label))
                        .fold(186.0, f32::max);
                    let menu = rect(
                        (x + 1.0).min(screen.w - w),
                        (y - 1.0).min(screen.h - 90.0),
                        w,
                        90.0,
                    );
                    widgets.menu(menu);
                    for (index, label) in labels.into_iter().enumerate() {
                        let id = SERVER_MENU + index;
                        let hot =
                            widgets.input.hover == Some(id) || widgets.input.focus == Some(id);
                        widgets.menu_item(
                            id,
                            rect(
                                menu.x + 1.0,
                                menu.y + index as f32 * 22.0,
                                menu.w - 2.0,
                                22.0,
                            ),
                            label,
                            hot,
                        );
                    }
                }
                if self.game_info_owner == Some(Kind::Servers)
                    && let Some(info) = &mut self.game_info
                {
                    info_icon = info.paint(&mut widgets, bounds, catalog);
                }
                if let Some(state) = &mut self.masters {
                    // The one text entry moves to this window; keep the Map box drawn.
                    if self.filters.open {
                        filter_map_stand_in(&mut widgets, bounds, &self.filters.map);
                    }
                    let (r, icon) =
                        state.paint(&mut widgets, bounds, &master_list(settings), catalog);
                    field = Some(r);
                    info_icon = icon;
                    widgets.fill(r, [62, 70, 55, 255]);
                    widgets.bevel(r, "textentryborder", true);
                    widgets.hit(FIELD, r, true, "");
                }
            }
            Kind::Create => {
                // PropertyDialog.cpp: sheetinset_bottom=32, buttons at client_bottom-28.
                let sheet = rect(body.x, body.y, body.w, (body.h - 32.0).max(0.0));
                let content = widgets.property_sheet_classic(
                    sheet,
                    TABS,
                    &[catalog.t(Key::CreateServer), catalog.t(Key::CreateGame)],
                    self.page.min(CREATE_TABS.len() - 1),
                );
                if self.page != CREATE_PAGE_GAME {
                    // CreateMultiplayerGameServerPage.res: Label1(28,28,38,24),
                    // MapList(66,28,174,24), Divider1(28,70,280,2).
                    let caption = self.create_layout.bounds(
                        "Label1",
                        content,
                        rect(content.x + 28.0, content.y + 28.0, 38.0, 24.0),
                    );
                    let selector = self.create_layout.bounds(
                        "MapList",
                        content,
                        rect(content.x + 66.0, content.y + 28.0, 174.0, 24.0),
                    );
                    let extra = (bounds.w - 348.0).max(0.0);
                    let map_caption = catalog.t(Key::CreateMap);
                    let caption_width =
                        (map_caption.chars().count() as f32 * 8.5 + 8.0).max(caption.w);
                    let selector_x = selector.x.max(caption.x + caption_width);
                    let selector_max = (content.x + content.w - 8.0 - selector_x).max(0.0);
                    let random_width =
                        catalog.t(Key::CreateRandomMap).chars().count() as f32 * 8.5 + 32.0;
                    let selector = rect(
                        selector_x,
                        selector.y,
                        (selector.w + extra).max(random_width).min(selector_max),
                        selector.h,
                    );
                    widgets.caption(
                        rect(caption.x, caption.y, selector.x - caption.x, caption.h),
                        map_caption,
                        CREATE_GOLD,
                    );
                    widgets.combo_box(MAP, selector, self.create_map_label(catalog), self.combo);
                    let divider = self.create_layout.bounds(
                        "Divider1",
                        content,
                        rect(content.x + 28.0, content.y + 70.0, 280.0, 2.0),
                    );
                    let divider = rect(
                        divider.x,
                        divider.y,
                        (divider.w + extra).min((content.x + content.w - 8.0 - divider.x).max(0.0)),
                        divider.h,
                    );
                    widgets.divider(divider);
                    let count = self.create_map_count();
                    if self.combo && count > 0 {
                        // Twelve rows as in the original, more when the window is taller.
                        let room = bounds.y + bounds.h - (selector.y + selector.h) - 40.0;
                        let visible = ((room / 22.0) as usize).max(12).min(count);
                        self.max_scroll = count - visible;
                        self.scroll = self.scroll.min(self.max_scroll);
                        let row = 22.0;
                        let menu = rect(
                            selector.x,
                            selector.y + selector.h + 1.0,
                            selector.w,
                            row * visible as f32 + 2.0,
                        );
                        widgets.menu(menu);
                        let scroll_w = if count > visible { 17.0 } else { 0.0 };
                        for index in self.scroll..self.scroll + visible {
                            let name = if index == 0 {
                                catalog.t(Key::CreateRandomMap)
                            } else {
                                self.maps[index - 1].as_str()
                            };
                            let bounds = rect(
                                menu.x + 1.0,
                                menu.y + (index - self.scroll) as f32 * row,
                                (menu.w - 2.0 - scroll_w).max(0.0),
                                row,
                            );
                            let hot = self.armed_map == Some(index);
                            widgets.menu_item(ROWS + index, bounds, name, hot);
                        }
                        if scroll_w > 0.0 {
                            widgets.menu_scroll_bar(
                                SCROLL_IDS,
                                rect(
                                    menu.x + menu.w - scroll_w - 1.0,
                                    menu.y + 1.0,
                                    scroll_w,
                                    menu.h - 2.0,
                                ),
                                self.scroll,
                                visible,
                                count,
                            );
                        }
                    }
                }
                footer(
                    &mut widgets,
                    rect(body.x, body.y, body.w, body.h + 4.0),
                    &[
                        (OK, catalog.t(Key::CreateStart), true),
                        (CANCEL, catalog.t(Key::CommonCancel), true),
                    ],
                    // Start is the default button while the map field has focus.
                    (self.input.focus == Some(MAP)).then_some(OK),
                );
            }
            Kind::Loading => {
                let progress_color = self
                    .theme
                    .0
                    .resolve_color("ProgressBar.FgColor")
                    .unwrap_or([196, 181, 80, 255]);
                let dull_color = self
                    .theme
                    .0
                    .resolve_color("Label.TextDullColor")
                    .unwrap_or([160, 170, 149, 255]);
                let text_color = self
                    .theme
                    .0
                    .resolve_color("Label.TextColor")
                    .unwrap_or([216, 222, 211, 255]);
                let draw_bar = |widgets: &mut Widgets<'_>, area: Rect, fraction: f32| {
                    widgets.inset(area);
                    // VGUI2 ProgressBar: 8px wide segments with 4px gap, 4px inner padding.
                    let segment_wide = 8.0;
                    let segment_gap = 4.0;
                    let pitch = segment_wide + segment_gap;
                    let inner_w = (area.w - 8.0).max(0.0);
                    let count = ((inner_w + segment_gap) / pitch).floor().max(0.0) as usize;
                    let filled = (count as f32 * fraction.clamp(0.0, 1.0)).round() as usize;
                    for i in 0..filled {
                        widgets.fill(
                            rect(
                                area.x + 3.0 + i as f32 * pitch,
                                area.y + 4.0,
                                segment_wide,
                                (area.h - 8.0).max(0.0),
                            ),
                            progress_color,
                        );
                    }
                };
                let draw_vac = |widgets: &mut Widgets<'_>, slot: Rect, vac_info: Rect| {
                    let line_h = 17.0;
                    // Cyrillic runs wider than Latin at the same size.
                    let glyph = if catalog.t(Key::LoadingVacNotice).is_ascii() {
                        7.6
                    } else {
                        9.0
                    };
                    let max_chars = ((vac_info.w / glyph).floor() as usize).max(20);
                    // The last row may overhang the slot by a few pixels: the
                    // frame has room, and a translated notice must not be cut.
                    let max_rows = (((vac_info.h + 4.0) / line_h).floor() as usize).max(1);
                    let mut lines = Vec::new();
                    for paragraph in catalog.t(Key::LoadingVacNotice).split('\n') {
                        if paragraph.is_empty() {
                            lines.push(String::new());
                        } else {
                            lines.extend(wrap_dialog_lines(paragraph, max_chars));
                        }
                    }
                    if lines.len() > max_rows {
                        lines.retain(|line| !line.is_empty());
                    }
                    for (row, line) in lines.iter().take(max_rows).enumerate() {
                        widgets.caption(
                            rect(
                                vac_info.x,
                                vac_info.y + row as f32 * line_h,
                                vac_info.w,
                                line_h,
                            ),
                            line,
                            text_color,
                        );
                    }
                    self.vac_icon.as_ref().map(|icon| Draw {
                        clip: slot.intersect(screen),
                        paint: Paint::Image(slot, "resource/icon_vac".into(), icon.clone()),
                    })
                };

                if let Some(error) = &self.loading.error {
                    let place = |name, x, y, w, h| {
                        self.loading_error_layout.bounds(
                            name,
                            bounds,
                            rect(bounds.x + x, bounds.y + y, w, h),
                        )
                    };
                    let info = place("InfoLabel", 20.0, 32.0, 340.0, 62.0);
                    let line_h = 16.0;
                    let max_chars = ((info.w / 7.0).floor() as usize).max(20);
                    for (idx, line) in wrap_dialog_lines(error, max_chars)
                        .into_iter()
                        .take(((info.h / line_h).floor() as usize).max(1))
                        .enumerate()
                    {
                        widgets.caption(
                            rect(info.x, info.y + idx as f32 * line_h, info.w, line_h),
                            &line,
                            dull_color,
                        );
                    }
                    widgets.button(
                        CANCEL,
                        place("CancelButton", 288.0, 98.0, 72.0, 24.0),
                        catalog.t(Key::CommonClose),
                        false,
                        "",
                    );
                } else if let Some(secondary) = &self.loading.secondary {
                    let place = |name, x, y, w, h| {
                        self.loading_dual_layout.bounds(
                            name,
                            bounds,
                            rect(bounds.x + x, bounds.y + y, w, h),
                        )
                    };
                    widgets.caption(
                        place("InfoLabel", 20.0, 34.0, 340.0, 24.0),
                        &self.loading.label,
                        dull_color,
                    );
                    draw_bar(
                        &mut widgets,
                        place("Progress", 20.0, 58.0, 260.0, 24.0),
                        self.loading.fraction,
                    );
                    widgets.caption(
                        place("SecondaryProgressLabel", 20.0, 90.0, 340.0, 24.0),
                        &secondary.label,
                        dull_color,
                    );
                    if let Some(seconds) = secondary.seconds_remaining {
                        let eta = crate::fastdl::format_eta(catalog, seconds);
                        widgets.caption(
                            place("TimeRemainingLabel", 20.0, 108.0, 260.0, 24.0),
                            &eta,
                            dull_color,
                        );
                    }
                    draw_bar(
                        &mut widgets,
                        place("Progress2", 20.0, 132.0, 260.0, 24.0),
                        secondary.fraction,
                    );
                    // `"Default" "1"` in the dual progress resource.
                    widgets.button_enabled(
                        CANCEL,
                        place("CancelButton", 288.0, 132.0, 72.0, 24.0),
                        catalog.t(Key::CommonCancel),
                        false,
                        "",
                        true,
                        true,
                    );
                } else if self.loading.vac_secure {
                    let place = |name, x, y, w, h| {
                        self.loading_vac_layout.bounds(
                            name,
                            bounds,
                            rect(bounds.x + x, bounds.y + y, w, h),
                        )
                    };
                    widgets.caption(
                        place("InfoLabel", 20.0, 34.0, 340.0, 24.0),
                        &self.loading.label,
                        dull_color,
                    );
                    draw_bar(
                        &mut widgets,
                        place("Progress", 20.0, 64.0, 260.0, 24.0),
                        self.loading.fraction,
                    );
                    widgets.button(
                        CANCEL,
                        place("CancelButton", 288.0, 64.0, 72.0, 24.0),
                        catalog.t(Key::CommonCancel),
                        false,
                        "",
                    );
                    widgets.divider(place("Divider1", 20.0, 104.0, 340.0, 2.0));
                    page_image = draw_vac(
                        &mut widgets,
                        place("VACImage", 30.0, 130.0, 64.0, 64.0),
                        place("VACInfoLabel", 90.0, 120.0, 260.0, 74.0),
                    );
                } else {
                    let place = |name, x, y, w, h| {
                        self.loading_layout.bounds(
                            name,
                            bounds,
                            rect(bounds.x + x, bounds.y + y, w, h),
                        )
                    };
                    widgets.caption(
                        place("InfoLabel", 20.0, 34.0, 340.0, 24.0),
                        &self.loading.label,
                        dull_color,
                    );
                    draw_bar(
                        &mut widgets,
                        place("Progress", 20.0, 64.0, 260.0, 24.0),
                        self.loading.fraction,
                    );
                    widgets.button(
                        CANCEL,
                        place("CancelButton", 288.0, 64.0, 72.0, 24.0),
                        catalog.t(Key::CommonCancel),
                        false,
                        "",
                    );
                }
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
                    catalog.t(Key::AboutLicense),
                    Role::Normal,
                );
                footer(
                    &mut widgets,
                    rect(body.x, body.y + body.h - 24.0, body.w, 24.0),
                    &[(CANCEL, catalog.t(Key::CommonClose), true)],
                    None,
                );
            }
            Kind::Players => {
                let list = rect(body.x + 8.0, body.y + 8.0, body.w - 16.0, body.h - 44.0);
                widgets.inset(list);
                let row = 20.0;
                widgets.label(
                    rect(list.x + 8.0, list.y + 4.0, 150.0, row),
                    catalog.t(Key::PlayersName),
                    Role::Title,
                );
                widgets.label(
                    rect(list.x + 160.0, list.y + 4.0, 72.0, row),
                    catalog.t(Key::PlayersTeam),
                    Role::Title,
                );
                widgets.label(
                    rect(list.x + 240.0, list.y + 4.0, 36.0, row),
                    catalog.t(Key::PlayersKills),
                    Role::Title,
                );
                widgets.label(
                    rect(list.x + 280.0, list.y + 4.0, 36.0, row),
                    catalog.t(Key::PlayersDeaths),
                    Role::Title,
                );
                widgets.label(
                    rect(list.x + 324.0, list.y + 4.0, 64.0, row),
                    catalog.t(Key::PlayersVoice),
                    Role::Title,
                );
                if self.players.is_empty() {
                    widgets.label(
                        rect(list.x + 8.0, list.y + 28.0, list.w - 16.0, row),
                        catalog.t(Key::PlayersEmpty),
                        Role::Normal,
                    );
                } else {
                    let visible = ((list.h - 36.0) / row).max(1.0) as usize;
                    for (index, (_id, name, team, frags, deaths, muted)) in
                        self.players.iter().enumerate().take(visible)
                    {
                        let y = list.y + 28.0 + index as f32 * row;
                        let label_name = if *muted {
                            i18n::tr!(catalog, Key::PlayersMutedName, name = name)
                        } else {
                            name.clone()
                        };
                        widgets.label(rect(list.x + 8.0, y, 150.0, row), &label_name, Role::Normal);
                        widgets.label(rect(list.x + 160.0, y, 72.0, row), team, Role::Normal);
                        widgets.label(
                            rect(list.x + 240.0, y, 36.0, row),
                            &frags.to_string(),
                            Role::Normal,
                        );
                        widgets.label(
                            rect(list.x + 280.0, y, 36.0, row),
                            &deaths.to_string(),
                            Role::Normal,
                        );
                        let label = if *muted {
                            catalog.t(Key::PlayersUnmute)
                        } else {
                            catalog.t(Key::PlayersMute)
                        };
                        widgets.button(
                            ROWS + index,
                            rect(
                                list.x + 324.0,
                                y + 1.0,
                                (list.w - 330.0).min(104.0),
                                row - 2.0,
                            ),
                            label,
                            *muted,
                            "",
                        );
                    }
                }
                footer(
                    &mut widgets,
                    rect(body.x, body.y + body.h - 28.0, body.w, 28.0),
                    &[(CANCEL, catalog.t(Key::CommonClose), true)],
                    None,
                );
            }
            Kind::Quit => question(
                &mut widgets,
                bounds,
                &[(catalog.t(Key::QuitPrompt), WHITE_TEXT)],
                &[
                    (
                        OK,
                        catalog.t(Key::QuitTitle),
                        if catalog.code() == "en" { 95.0 } else { 132.0 },
                    ),
                    (
                        CANCEL,
                        catalog.t(Key::CommonCancel),
                        if catalog.code() == "en" { 66.0 } else { 78.0 },
                    ),
                ],
            ),
        }
        drop(client);
        let locale = self.client.borrow();
        let catalog = locale.i18n.active();
        if modal {
            widgets.targets.clear();
            widgets.tip = None;
            let height = 134.0;
            let window = rect(
                ((screen.w - 400.0) * 0.5).floor(),
                ((screen.h - height) * 0.5).floor(),
                400.0,
                height,
            );
            // The page's images stay under the question.
            overlay_from.get_or_insert(widgets.paints.len());
            widgets.fill(screen, [0, 0, 0, 85]);
            {
                let (_, icon) = widgets.frame_ex(
                    window,
                    catalog.t(i18n::Key::OptionsFeedbackSetKey),
                    (DRAG, None, None),
                    fade,
                    true,
                );
                info_icon = icon;
                let (action, keys) =
                    self.binding
                        .as_ref()
                        .map_or_else(Default::default, |capture| {
                            let action = self
                                .key_rows
                                .iter()
                                .find(|(command, _)| *command == capture.command)
                                .map_or_else(
                                    || capture.command.clone(),
                                    |(_, label)| label.clone(),
                                );
                            (action, capture.keys.join("+"))
                        });
                let ask = i18n::tr!(
                    catalog,
                    i18n::Key::OptionsFeedbackPressAKeyOrCombinationForAction,
                    action = action
                );
                let (hint, color) = if keys.is_empty() {
                    (
                        catalog
                            .t(i18n::Key::OptionsFeedbackReleaseToConfirmEscToCancel)
                            .into(),
                        [160, 170, 149, 255],
                    )
                } else {
                    (binds::label(&keys), CREATE_GOLD)
                };
                question(
                    &mut widgets,
                    window,
                    &[(&ask, WHITE_TEXT), (&hint, color)],
                    &[(CANCEL, catalog.t(i18n::Key::CommonCancel), 66.0)],
                );
            }
            widgets
                .targets
                .retain(|target| !matches!(target.id, DRAG | RESIZE));
        }
        let mut prompt_icon = None;
        let prompting = self.prompting();
        if let Some(info) = &self.game_info
            && prompting
            && let Some(prompt) = &info.password
        {
            // The one text entry moves to the question; keep the Map box drawn.
            if matches!(kind, Kind::Servers) && self.filters.open {
                filter_map_stand_in(&mut widgets, bounds, &self.filters.map);
            }
            let centre = [
                bounds.x + bounds.w * 0.5 + info.offset[0],
                bounds.y + bounds.h * 0.5 + info.offset[1],
            ];
            let filled = !self.field.text().is_empty();
            let (r, icon) = prompt.paint(&mut widgets, screen, centre, filled, catalog);
            field = Some(r);
            prompt_icon = icon;
        }
        if matches!(kind, Kind::Loading) {
            widgets.targets.retain(|target| target.id != DRAG);
        }
        if let Some(field) = field
            && !prompting
        {
            widgets.text_entry(FIELD, field, "");
        }
        // Drawn after the entry so its background does not cover the hint.
        if matches!(kind, Kind::Options)
            && self.page == PAGE_KEYBOARD
            && self.search.is_empty()
            && self.input.focus != Some(FIELD)
            && let Some(r) = field
        {
            widgets.caption(
                rect(r.x + 6.0, r.y, r.w - 12.0, r.h),
                catalog.t(i18n::Key::OptionsFeedbackSearchActionOrKey),
                [160, 170, 149, 255],
            );
        }
        drop(locale);
        // Window controls and scroll bars stay reachable by pointer. Tab walks
        // tabs, page controls, then the dialog's action buttons.
        for target in &mut widgets.targets {
            match target.id {
                CLOSE | SCROLL | SCROLL_UP | SCROLL_DOWN | HEADERS..=HEADER_LAST => target.tab = 0,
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
            let state = self.client.borrow();
            let error = crate::settings::localized_error(state.i18n.active(), error);
            let location = field
                .filter(|_| matches!(kind, Kind::Options))
                .map_or(body.y + body.h - 28.0, |r| r.y + r.h + 1.0);
            let (x, w) = if let Some(field) = field.filter(|_| matches!(kind, Kind::Options)) {
                (field.x, body.x + body.w - field.x)
            } else {
                (body.x + 4.0, body.w - 90.0)
            };
            widgets.label(rect(x, location, w, row), error, Role::Normal);
        }
        if widgets.tip.as_ref().map(|(id, _)| *id) != self.hover.0 {
            self.hover = (widgets.tip.as_ref().map(|(id, _)| *id), now);
        }
        if let Some((id, tooltip)) = widgets.tip.take()
            && self.focused
            && now.duration_since(self.hover.1) >= Duration::from_millis(650)
            && self.input.pressed.is_none()
        {
            let settings = self.client.borrow();
            let tooltip = if kind == Kind::Console && id == OK {
                settings.i18n.t(Key::ConsoleRunCommand)
            } else {
                &tooltip
            };
            let width = tip_face
                .as_ref()
                .map_or(0.0, |face| text_width(face, self.scale, tooltip));
            widgets.tooltip(self.point, tooltip, width);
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
        let small = self.font(Role::Small);
        let symbol = self.font(Role::Symbol);
        if let (Some(slot), Some(icon)) = (title_icon_slot, &self.title_icon) {
            title_icon_draw = Some(Draw {
                clip: slot.intersect(screen),
                paint: Paint::Image(slot, "resource/icon_steam".into(), icon.clone()),
            });
        }
        // The password text goes over every window of this dialog.
        let split = overlay_from.filter(|_| !prompting).unwrap_or(paints.len());
        let masked = self.masked();
        let mut paints = paints.into_iter();
        let page: Vec<_> = paints.by_ref().take(split).collect();
        let convert = |out: &mut Vec<Draw>, paint: WidgetPaint| match paint {
            WidgetPaint::Fill(bounds, color) => solid(out, screen, bounds, color),
            WidgetPaint::Picture(bounds, number) if number >= ICON_PICTURES => {
                if let Some(&icon) = Icon::ALL.get(usize::from(number - ICON_PICTURES)) {
                    // Whole screen pixels, one image pixel to each.
                    let [x, y] = [bounds.x, bounds.y].map(|v| (v * scale).round());
                    let [w, h] = [bounds.w, bounds.h].map(|v| (v * scale).round().max(1.0));
                    let area = rect(
                        (x - 0.5) / scale,
                        (y - 0.5) / scale,
                        (w + 1.0) / scale,
                        (h + 1.0) / scale,
                    );
                    out.push(Draw {
                        clip: area.intersect(screen),
                        paint: Paint::Image(
                            area,
                            format!("icon:{number}:{w}x{h}"),
                            server_icons::image(icon, w as u32, h as u32),
                        ),
                    });
                }
            }
            WidgetPaint::Picture(bounds, number) => {
                if let Some(flag) = u8::try_from(number)
                    .ok()
                    .and_then(|country| regions::get()?.flag(country))
                {
                    out.push(Draw {
                        clip: bounds.intersect(screen),
                        paint: Paint::Image(bounds, format!("flag:{number}"), flag.clone()),
                    });
                }
            }
            WidgetPaint::Selected(bounds, value, color, plate, selection) => {
                if let Some(face) = regular.clone() {
                    out.push(Draw {
                        clip: bounds.intersect(screen),
                        paint: Paint::Text(
                            bounds,
                            value.clone(),
                            face,
                            color,
                            Align::Left,
                            Some(Edit {
                                cursor: 0,
                                selection,
                                caret: false,
                                selection_color: plate,
                            }),
                            None,
                        ),
                    });
                }
            }
            WidgetPaint::Text(bounds, value, color, align, role) => {
                let face = match role {
                    Role::Normal => &regular,
                    Role::Small => &small,
                    Role::Title => &title,
                    Role::Console => &console,
                    Role::Symbol => &symbol,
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
        };
        for paint in page {
            convert(out, paint);
        }
        self.field_bounds = field.map(|r| rect(r.x + 5.0, r.y, r.w - 10.0, r.h));
        if let Some(bounds) = self.field_bounds
            && let Some(face) = regular.clone()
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
                    if masked {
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
        out.extend(page_image);
        out.extend(title_icon_draw);
        for paint in paints {
            convert(out, paint);
        }
        for slot in [info_icon, prompt_icon].into_iter().flatten() {
            let Some(icon) = &self.title_icon else {
                break;
            };
            out.push(Draw {
                clip: slot.intersect(screen),
                paint: Paint::Image(slot, "resource/icon_steam".into(), icon.clone()),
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

/// Width of `text` in interface units, as the renderer lays it out.
fn text_width(face: &Face, scale: f32, text: &str) -> f32 {
    use ab_glyph::{Font, ScaleFont};
    let Some(font) = face_font(face) else {
        // Wider than any glyph of the interface, so nothing is cut off.
        return text.chars().count() as f32 * 10.0;
    };
    let pixels = f32::from(scaled_pixels(face.pixels, scale));
    let width: f32 = if face.em {
        let units = font.units_per_em().unwrap_or(1000.0);
        text.chars()
            .map(|ch| (font.h_advance_unscaled(font.glyph_id(ch)) * pixels / units).round())
            .sum()
    } else {
        let scaled = font.as_scaled(pixels);
        text.chars()
            .map(|ch| scaled.h_advance(scaled.glyph_id(ch)))
            .sum()
    };
    width / scale
}

const WHITE_TEXT: [u8; 4] = [216, 222, 211, 255];

/// Retail question box body: centred lines over a centred row of buttons, the
/// first button being the default.
fn question(
    widgets: &mut Widgets<'_>,
    window: Rect,
    lines: &[(&str, [u8; 4])],
    buttons: &[(usize, &str, f32)],
) {
    for (i, &(line, color)) in lines.iter().enumerate() {
        widgets.paints.push(WidgetPaint::Text(
            rect(
                window.x + 8.0,
                window.y + 42.0 + i as f32 * 20.0,
                window.w - 16.0,
                22.0,
            ),
            line.into(),
            color,
            Align::Center,
            Role::Normal,
        ));
    }
    let gap = 18.0;
    let total: f32 = buttons
        .iter()
        .map(|&(_, _, width)| width + gap)
        .sum::<f32>()
        - gap;
    let mut x = (window.x + (window.w - total) * 0.5).floor();
    for (i, &(id, label, width)) in buttons.iter().enumerate() {
        widgets.button_enabled(
            id,
            rect(x, window.y + window.h - 46.0, width, 26.0),
            label,
            false,
            "",
            true,
            i == 0,
        );
        x += width + gap;
    }
}

/// The one text entry is in a sub-window; keep the filter's Map box drawn.
fn filter_map_stand_in(widgets: &mut Widgets<'_>, dialog: Rect, map: &str) {
    let r = rect(dialog.x + 68.0, dialog.y + dialog.h - 132.0, 164.0, 24.0);
    widgets.fill(r, [62, 70, 55, 255]);
    widgets.bevel(r, "textentryborder", true);
    widgets.caption(
        rect(r.x + 5.0, r.y, r.w - 10.0, r.h),
        map,
        [216, 222, 211, 255],
    );
}

fn footer(
    widgets: &mut Widgets<'_>,
    area: Rect,
    buttons: &[(usize, &str, bool)],
    default: Option<usize>,
) {
    // PropertyDialog::PerformLayout — 72×24, step 80 (8px gap).
    let width = 72.0;
    let height = 24.0;
    let step = 80.0;
    let y = area.y + area.h - height - 8.0;
    // Rightmost button at x + wide - 80 (8px from client right edge).
    let mut xpos = area.x + area.w - step;
    for &(id, label, enabled) in buttons.iter().rev() {
        widgets.button_enabled(
            id,
            rect(xpos, y, width, height),
            label,
            false,
            "",
            enabled,
            default == Some(id),
        );
        xpos -= step;
    }
}

fn load_title_icon(files: &GameFiles) -> Option<Arc<Tga>> {
    // TrackerScheme TitleBarIcon → resource/icon_steam (platform).
    for relative in [
        "resource/icon_steam.tga",
        "icon_steam.tga",
        "resource/icon_steam",
    ] {
        let Some(path) = files
            .platform_resource(relative)
            .or_else(|| files.find(relative))
        else {
            continue;
        };
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let Ok(tga) = crate::tga::Tga::parse(&bytes) else {
            continue;
        };
        return Some(Arc::new(tga));
    }
    None
}

fn load_vac_icon(files: &GameFiles) -> Option<Arc<Tga>> {
    for relative in ["resource/icon_vac.tga", "icon_vac.tga", "resource/icon_vac"] {
        let Some(path) = files
            .find(relative)
            .or_else(|| files.platform_resource(relative))
        else {
            continue;
        };
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let Ok(tga) = crate::tga::Tga::parse(&bytes) else {
            continue;
        };
        return Some(Arc::new(tga));
    }
    None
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

fn master_list(client: &Settings) -> Vec<String> {
    if client.masters.is_empty() {
        crate::server_browser::DEFAULT_MASTERS
            .iter()
            .map(|&master| master.into())
            .collect()
    } else {
        client.masters.clone()
    }
}

fn server_order(browser: &Browser, a: &SocketAddr, b: &SocketAddr, column: usize) -> Ordering {
    let get = |address| browser.servers.get(address);
    let (a_info, b_info) = (get(a), get(b));
    match column {
        0 => a_info
            .map(|(info, _)| info.password)
            .cmp(&b_info.map(|(info, _)| info.password)),
        1 => a_info
            .map(|(info, _)| info.bots)
            .cmp(&b_info.map(|(info, _)| info.bots)),
        2 => a_info
            .map(|(info, _)| info.vac)
            .cmp(&b_info.map(|(info, _)| info.vac)),
        3 => a_info
            .map(|(info, _)| info.players)
            .cmp(&b_info.map(|(info, _)| info.players)),
        4 => a_info
            .map(|(info, _)| info.name.to_ascii_lowercase())
            .cmp(&b_info.map(|(info, _)| info.name.to_ascii_lowercase())),
        5 => a_info
            .map(|(info, _)| info.game.to_ascii_lowercase())
            .cmp(&b_info.map(|(info, _)| info.game.to_ascii_lowercase())),
        6 => a_info
            .map(|(info, _)| info.map.to_ascii_lowercase())
            .cmp(&b_info.map(|(info, _)| info.map.to_ascii_lowercase())),
        7 => a_info
            .map(|(_, ping)| *ping)
            .cmp(&b_info.map(|(_, ping)| *ping)),
        REGION_COLUMN => {
            let country = |address| regions::get().and_then(|regions| regions.country(address));
            // Countries are numbered in the order of their codes.
            country(a).cmp(&country(b))
        }
        _ => a.cmp(b),
    }
    .then_with(|| a.cmp(b))
}

const SERVER_ROW: f32 = 16.0;
/// Numbers of `Paint::Picture` below this are countries, the rest icons.
const ICON_PICTURES: u16 = 256;

fn paint_icon(ui: &mut Widgets<'_>, x: f32, y: f32, icon: Icon) {
    let [w, h] = icon.size();
    ui.paints.push(WidgetPaint::Picture(
        rect(x, y, w, h),
        ICON_PICTURES + icon as u16,
    ));
}

/// What differs between the browser's list and the Add Server results.
#[derive(Clone, Copy)]
struct ListView<'a> {
    row_ids: usize,
    /// Headers sort and their edges resize.
    interactive: bool,
    /// Names of these servers are starred.
    marked: Option<&'a std::collections::BTreeSet<SocketAddr>>,
}

/// Title of the name column.
fn server_count(catalog: &i18n::Catalog, total: usize) -> String {
    if total > 0 {
        i18n::tr!(catalog, i18n::Key::ServersCount, total = total)
    } else {
        catalog.t(i18n::Key::ServersServers).into()
    }
}

fn header_cell(
    ui: &mut Widgets<'_>,
    column: usize,
    cell: Rect,
    count: &str,
    catalog: &i18n::Catalog,
    held: bool,
) {
    // Pressed like any button: sunken bevel, contents 2px to the right.
    let shift = if held { 2.0 } else { 0.0 };
    ui.fill(cell, [76, 88, 68, 255]);
    let border = if held {
        "buttondepressedborder"
    } else {
        "buttonborder"
    };
    ui.bevel(cell, border, held);
    let icon = match column {
        0 => Icon::Lock,
        1 => Icon::Bot,
        2 => Icon::Vac,
        REGION_COLUMN => Icon::Globe,
        _ => {
            let title = if column == NAME_COLUMN {
                count
            } else {
                catalog.t(COLUMN_NAMES[column])
            };
            let area = rect(
                cell.x + 5.0 + shift,
                cell.y,
                (cell.w - 6.0).max(0.0),
                cell.h,
            );
            ui.paints.push(WidgetPaint::Text(
                area,
                title.into(),
                [255; 4],
                Align::Left,
                Role::Small,
            ));
            return;
        }
    };
    let [w, h] = icon.size();
    paint_icon(
        ui,
        cell.x + (cell.w - w) * 0.5 + shift,
        cell.y + (cell.h - h) * 0.5,
        icon,
    );
}

/// What a header with an icon stands for; the others say it themselves.
fn column_tip(column: usize, catalog: &i18n::Catalog) -> &str {
    match column {
        2 => catalog.t(i18n::Key::ServersVacProtection),
        0 | 1 | REGION_COLUMN => catalog.t(COLUMN_NAMES[column]),
        _ => "",
    }
}

/// The header being dragged, and a line where it would land.
fn moving_header(
    ui: &mut Widgets<'_>,
    header: Rect,
    layout: &Columns,
    moving: Moving,
    total: usize,
    catalog: &i18n::Catalog,
    pointer: f32,
) {
    let cells = layout.cells(header.w);
    let shown: Vec<_> = layout.shown().collect();
    let slot = layout.slot(pointer - header.x, header.w);
    let gap = match shown.get(slot) {
        Some(&right) => cells[right].0,
        None => shown.last().map_or(0.0, |&c| cells[c].0 + cells[c].1),
    };
    let (x, width) = cells[moving.column];
    let x = (x + pointer - moving.from).clamp(0.0, (header.w - width).max(0.0));
    let cell = rect(header.x + x, header.y, width, header.h);
    header_cell(
        ui,
        moving.column,
        cell,
        &server_count(catalog, total),
        catalog,
        false,
    );
    let line = (header.x + gap - 1.0).clamp(header.x, header.x + header.w - 2.0);
    ui.fill(rect(line, header.y, 2.0, header.h), CREATE_GOLD);
}

/// Column header cells and the visible rows of the server list.
fn server_list(
    ui: &mut Widgets<'_>,
    area: Rect,
    layout: &Columns,
    rows: &[SocketAddr],
    total: usize,
    browser: &Browser,
    catalog: &i18n::Catalog,
    selected: Option<SocketAddr>,
    active: bool,
    view: ListView<'_>,
) {
    ui.list_panel(area);
    let header = rect(area.x + 1.0, area.y + 1.0, area.w - 19.0, 18.0);
    let count = server_count(catalog, total);
    let cells = layout.cells(header.w);
    let columns = cells.map(|(x, _)| header.x + x);
    let widths = cells.map(|(_, width)| width);
    for column in layout.shown() {
        let cell = rect(columns[column], header.y, widths[column], header.h);
        if view.interactive {
            ui.hit(HEADERS + column, cell, true, column_tip(column, catalog));
        }
        let held =
            ui.input.pressed == Some(HEADERS + column) && ui.input.hover == Some(HEADERS + column);
        header_cell(ui, column, cell, &count, catalog, held);
    }
    // After the cells, so an edge wins over the column it borders.
    for column in (0..SERVER_COLUMNS).filter(|&c| view.interactive && layout.resizable(c)) {
        let edge = columns[column] + widths[column];
        let grip = rect(edge - 4.0, header.y, 8.0, header.h);
        ui.hit(GRIPS + column, grip, true, "");
    }
    for (index, address) in rows.iter().enumerate() {
        let y = area.y + 21.0 + index as f32 * SERVER_ROW;
        let bounds = rect(area.x + 4.0, y + 1.0, header.w - 4.0, SERVER_ROW - 1.0);
        ui.hit(view.row_ids + index, bounds, true, "");
        let chosen = selected == Some(*address);
        if chosen {
            // Retail dims the selection while another window has the focus.
            let plate = if active {
                [149, 136, 49, 255]
            } else {
                [40, 46, 34, 255]
            };
            ui.fill(bounds, plate);
        }
        let color = if chosen {
            [255; 4]
        } else {
            [216, 222, 211, 255]
        };
        let cell = |ui: &mut Widgets<'_>, column: usize, value: String| {
            if layout.hidden[column] {
                return;
            }
            ui.paints.push(WidgetPaint::Text(
                rect(
                    columns[column] + 6.0,
                    y + 1.0,
                    (widths[column] - 7.0)
                        .min(header.x + header.w - columns[column] - 6.0)
                        .max(0.0),
                    SERVER_ROW,
                ),
                value,
                color,
                Align::Left,
                Role::Small,
            ));
        };
        // Known from the address alone, so servers that do not answer have it too.
        if !layout.hidden[REGION_COLUMN]
            && let Some(country) = regions::get().and_then(|regions| regions.country(address))
        {
            ui.paints.push(WidgetPaint::Picture(
                rect(
                    columns[REGION_COLUMN] + (widths[REGION_COLUMN] - 16.0) * 0.5,
                    y + 2.0,
                    16.0,
                    12.0,
                ),
                country.into(),
            ));
        }
        let Some((info, ping)) = browser.servers.get(address) else {
            cell(ui, 4, address.to_string());
            continue;
        };
        // Left edge of something `width` wide in the middle of an icon column.
        let middle = |column: usize, width: f32| columns[column] + (widths[column] - width) * 0.5;
        if info.password && !layout.hidden[0] {
            paint_icon(ui, middle(0, 14.0), y + 1.0, Icon::GoldLock);
        }
        if info.bots > 0 && !layout.hidden[1] {
            let pill = if info.bots < 10 {
                Icon::Pill
            } else {
                Icon::WidePill
            };
            let [w, h] = pill.size();
            paint_icon(ui, middle(1, w), y + 2.0, pill);
            ui.paints.push(WidgetPaint::Text(
                rect(middle(1, w), y + 2.0, w, h),
                info.bots.to_string(),
                color,
                Align::Center,
                Role::Small,
            ));
        }
        if info.vac && !layout.hidden[2] {
            paint_icon(ui, middle(2, 22.0), y + 2.0, Icon::VacPlate);
            paint_icon(ui, middle(2, 22.0), y + 2.0, Icon::Vac);
        }
        cell(ui, 3, format!("{} / {}", info.players, info.capacity));
        let star = view.marked.is_some_and(|marked| marked.contains(address));
        let star = if star { "* " } else { "" };
        cell(ui, 4, format!("{star}{}", info.name));
        cell(ui, 5, info.game.clone());
        cell(ui, 6, info.map.clone());
        cell(ui, 7, ping.to_string());
        cell(ui, 8, address.to_string());
    }
}

fn wrap_dialog_lines(text: &str, max_chars: usize) -> Vec<String> {
    let limit = max_chars.max(1);
    let mut lines = Vec::new();
    for raw_line in text.lines() {
        let mut current = String::new();
        for word in raw_line.split_whitespace() {
            let word_len = word.chars().count();
            let cur_len = current.chars().count();
            if !current.is_empty() && cur_len + 1 + word_len > limit {
                lines.push(std::mem::take(&mut current));
            }
            if word_len > limit {
                let mut chars = word.chars();
                loop {
                    let chunk: String = chars.by_ref().take(limit).collect();
                    if chunk.is_empty() {
                        break;
                    }
                    if !current.is_empty() {
                        lines.push(std::mem::take(&mut current));
                    }
                    if chunk.chars().count() == limit {
                        lines.push(chunk);
                    } else {
                        current = chunk;
                    }
                }
            } else {
                if !current.is_empty() {
                    current.push(' ');
                }
                current.push_str(word);
            }
        }
        if !current.is_empty() || raw_line.is_empty() {
            lines.push(current);
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    #[test]
    fn server_columns_resize_hide_and_persist() {
        let mut columns = super::Columns::default();
        let total = 1000.0;
        // Servers|Game: the edge follows the pointer and the name column absorbs.
        let wider = columns.dragged(4, -30.0, total);
        assert_eq!(wider.widths[5], 142.0);
        assert_eq!(wider.layout(total)[4], columns.layout(total)[4] - 30.0);
        // Game|Map trade width.
        let traded = columns.dragged(5, 500.0, total);
        assert_eq!((traded.widths[5], traded.widths[6]), (182.0, 20.0));
        columns.hidden[6] = true;
        let restored = super::Columns::parse(&columns.encode(), "");
        assert!(restored.hidden[6] && restored.hidden[8]);
        assert_eq!(restored.layout(total).iter().sum::<f32>(), total);
    }

    #[test]
    fn server_columns_change_places() {
        use super::Columns;
        let total = 1000.0;
        let columns = Columns::default();
        // Latency to the front, then the password column to the end; the
        // address is hidden, so the end is after the map.
        let moved = columns.moved(7, 0);
        assert_eq!(moved.order, [7, 0, 1, 2, 9, 3, 4, 5, 6, 8]);
        assert_eq!(moved.cells(total)[7].0, 0.0);
        let moved = moved.moved(0, 9);
        assert_eq!(moved.order, [7, 1, 2, 9, 3, 4, 5, 6, 0, 8]);
        // Either gap beside a column leaves it where it is.
        assert_eq!(moved.moved(2, 2), moved);
        assert_eq!(moved.moved(2, 3), moved);
        assert_eq!(moved.slot(-5.0, total), 0);
        assert_eq!(moved.slot(total, total), 9);
        let restored = Columns::parse(&moved.encode(), &moved.encode_order());
        assert_eq!(restored, moved);
        // Broken and incomplete orders still list every column once.
        assert_eq!(
            Columns::parse("", "7,7,99,x,4").order,
            [0, 1, 2, 9, 3, 7, 5, 6, 4, 8]
        );
        // Settings from before the region column get it in its default place.
        let old = Columns::parse("-16,20,16,55,0,112,90,56,-130", "");
        assert_eq!(old.order, columns.order);
        assert!(old.hidden[0] && !old.hidden[super::REGION_COLUMN]);
        // With the name last, every edge widens its own column.
        let last = columns.moved(4, 9);
        assert_eq!(last.dragged(6, 30.0, total).widths[6], 120.0);
        // An icon column in between does not stop an edge.
        let split = columns.moved(0, 6);
        assert!(split.resizable(4));
        assert_eq!(split.dragged(4, -30.0, total).widths[5], 142.0);
    }

    #[test]
    fn typed_text_finds_the_closest_map() {
        let maps = ["de_train", "fy_aim", "aim_ak", "aim_map", "aim_map2"].map(String::from);
        let find = |query| super::find_map(&maps, query);
        assert_eq!(find("ai"), Some(2));
        assert_eq!(find("AIM_MA"), Some(3));
        assert_eq!(find("aim_map2"), Some(4));
        assert_eq!(find("train"), Some(0));
        assert_eq!(find("aip"), None);
        assert_eq!(find(""), None);
    }

    #[test]
    fn server_filters_match_summary_and_rules() {
        let mut filters = super::ServerFilters {
            not_full: true,
            has_users: true,
            ..super::ServerFilters::default()
        };
        assert_eq!(
            filters.summary(i18n::I18n::load("en", None).active()),
            "Counter-Strike; is not full; is not empty;"
        );
        let info = crate::server_browser::Info {
            name: "x".into(),
            map: "de_dust2".into(),
            game: "Counter-Strike".into(),
            players: 2,
            capacity: 16,
            bots: 0,
            password: true,
            vac: true,
        };
        assert!(filters.accepts(&info, 40));
        filters.no_password = true;
        assert!(!filters.accepts(&info, 40));
        filters.no_password = false;
        filters.latency = 1; // < 50
        assert!(!filters.accepts(&info, 80));
        assert!(filters.accepts(&info, 20));
        filters.map = "dust".into();
        assert!(filters.accepts(&info, 20));
        filters.map = "inferno".into();
        assert!(!filters.accepts(&info, 20));
    }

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
    fn game_tabs_apply_and_reset_appearance() {
        let files = GameFiles::for_game_dir(Path::new(
            "/nonexistent/rustclient-game-options-test/cstrike",
        ));
        let client = Client::default();
        let mut ui = Utility::new(&files, client.clone());
        ui.open(Kind::Options);
        click(&mut ui, OPTION_TABS + 1);
        assert_eq!(ui.page, PAGE_GAME);
        assert_eq!(ui.game_cat, game::HUD);
        ui.maps = vec!["de_dust2".into(), "de_inferno".into()];
        click(&mut ui, game::HUD_MAP);
        click(&mut ui, COMBO_ITEMS + 1);
        assert_eq!(ui.hud_preview_map, 1);
        click(&mut ui, game::HUD_POSITION);
        click(&mut ui, COMBO_ITEMS + 2);
        assert_eq!(ui.hud_preview_position, 2);
        click(&mut ui, game::HUD_PRESET);
        click(&mut ui, COMBO_ITEMS + 1);
        assert_eq!(ui.options.as_ref().unwrap().1.get("hud_color"), "50 250 50");
        click(&mut ui, game::HUD_PRESET);
        click(&mut ui, COMBO_ITEMS);
        assert_eq!(ui.options.as_ref().unwrap().1.get("hud_color"), "255 160 0");
        assert!(ui.adjust(CONTROLS, 10.0));
        assert!(ui.adjust(CONTROLS + 1, 10.0));
        assert!(ui.adjust(game::RGB_BASE + 2, 1.0));
        assert_eq!(client.borrow().get("hud_color"), "255 160 0");

        click(&mut ui, game::TAB_BASE + game::CROSSHAIR);
        assert!(ui.adjust(CONTROLS + 2, 1.0));
        assert!(ui.adjust(CONTROLS + 4, 1.0));
        assert!(ui.adjust(game::RGB_BASE, 1.0));
        click(&mut ui, game::HUD_POSITION);
        click(&mut ui, COMBO_ITEMS + 1);
        assert_eq!(ui.hud_preview_position, 1);
        click(&mut ui, CONTROLS + 6);
        click(&mut ui, APPLY);
        assert_eq!(client.borrow().get("hud_color"), "255 160 1");
        assert_eq!(client.borrow().number("hud_opacity"), 50.0);
        assert_eq!(client.borrow().number("hud_scale"), 110.0);
        assert_eq!(client.borrow().get("crosshair_color"), "51 250 50");
        assert_eq!(client.borrow().number("crosshair_thickness"), 2.0);
        assert_eq!(client.borrow().number("crosshair_outline"), 1.0);
        assert_eq!(client.borrow().get("crosshair_dot"), "1");

        click(&mut ui, game::RESET);
        assert_eq!(ui.options.as_ref().unwrap().1.get("crosshair_dot"), "0");
        click(&mut ui, game::TAB_BASE + game::HUD);
        click(&mut ui, game::RESET);
        assert_eq!(ui.options.as_ref().unwrap().1.get("hud_color"), "255 160 0");
        assert_eq!(ui.options.as_ref().unwrap().1.number("hud_opacity"), 40.0);
        assert_eq!(ui.options.as_ref().unwrap().1.number("hud_scale"), 100.0);
        click(&mut ui, CANCEL);
        assert_eq!(client.borrow().get("crosshair_dot"), "1");
    }

    #[test]
    fn the_video_page_picks_the_texture_quality() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-graphics-test/cstrike"));
        let client = Client::default();
        let mut ui = Utility::new(&files, client.clone());
        ui.open(Kind::Options);
        ui.options_page(PAGE_VIDEO);
        click(&mut ui, VIDEO_TEXTURES);
        click(&mut ui, COMBO_ITEMS + 2);
        click(&mut ui, APPLY);
        assert_eq!(client.borrow().get("gl_hd_textures"), "4");
    }

    #[test]
    fn graphics_tab_edits_brightness_gamma_and_texture_filter() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-graphics-test/cstrike"));
        let client = Client::default();
        let mut ui = Utility::new(&files, client.clone());
        ui.open(Kind::Options);
        click(&mut ui, OPTION_TABS + 1);
        click(&mut ui, game::TAB_BASE + game::GRAPHICS);
        assert_eq!(ui.game_cat, game::GRAPHICS);

        let brightness = ui.options.as_ref().unwrap().1.number("brightness");
        let gamma = ui.options.as_ref().unwrap().1.number("gamma");
        let filter = ui
            .options
            .as_ref()
            .unwrap()
            .1
            .get("gl_texture_filter")
            .to_owned();
        assert!(ui.adjust(CONTROLS, 1.0));
        assert!(ui.adjust(CONTROLS + 1, 1.0));
        click(&mut ui, CONTROLS + 2);
        assert_ne!(
            ui.options.as_ref().unwrap().1.get("gl_texture_filter"),
            filter
        );
        click(&mut ui, APPLY);

        assert!(client.borrow().number("brightness") > brightness);
        assert!(client.borrow().number("gamma") > gamma);
        assert_ne!(client.borrow().get("gl_texture_filter"), filter);
        // The HUD tab keeps its own settings untouched by Graphics edits.
        assert_eq!(client.borrow().get("hud_color"), "255 160 0");
    }

    #[test]
    fn audio_page_applies_playback_and_voice_settings_together() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-audio-test/cstrike"));
        let client = Client::default();
        let mut ui = Utility::new(&files, client.clone());

        ui.open(Kind::Options);
        ui.preview_options_page(options_tab("voice").unwrap());
        assert_eq!(ui.page, PAGE_AUDIO);
        click(&mut ui, VOICE_ROWS);
        ui.output_devices = vec![
            ("Default".into(), String::new()),
            ("Headphones".into(), "alsa_output.usb.Headphones".into()),
        ];
        ui.option_combo = Some(AUDIO_OUTPUT);
        click(&mut ui, COMBO_ITEMS + 1);
        assert_eq!(client.borrow().get("audio_output"), "");
        assert!(matches!(
            click(&mut ui, PLAYBACK_TEST),
            Some(Action::TestPlayback { device, volume })
                if device == "alsa_output.usb.Headphones" && volume == client.borrow().number("volume")
        ));
        click(&mut ui, APPLY);
        assert_eq!(
            client.borrow().get("audio_output"),
            "alsa_output.usb.Headphones"
        );
        assert_eq!(client.borrow().get("voice_enable"), "0");

        ui.option_combo = Some(AUDIO_OUTPUT);
        click(&mut ui, COMBO_ITEMS);
        click(&mut ui, CANCEL);
        assert_eq!(
            client.borrow().get("audio_output"),
            "alsa_output.usb.Headphones"
        );
    }

    #[test]
    fn language_picker_applies_immediately() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-language-test/cstrike"));
        let mut ui = Utility::new(&files, Client::default());
        ui.open(Kind::Options);
        ui.preview_options_page(PAGE_OTHER);
        click(&mut ui, OTHER_LANGUAGE_COMBO);
        assert_eq!(ui.option_combo, Some(OTHER_LANGUAGE_COMBO));
        click(&mut ui, COMBO_ITEMS + 2);
        assert_eq!(ui.client.borrow().get("ui_language"), "ru");
        assert_eq!(ui.client.borrow().i18n.active_code(), "ru");
        assert!(ui.option_combo.is_none());
        let revision = ui.client.borrow().i18n.revision();
        click(&mut ui, OTHER_LANGUAGE_RELOAD);
        assert_eq!(ui.client.borrow().i18n.revision(), revision + 1);
    }

    #[test]
    fn header_edges_drag_and_the_header_menu_hides_columns() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let mut ui = Utility::new(&files, Client::default());
        // An empty tab keeps the test off the network.
        ui.client
            .borrow_mut()
            .set("ui_server_tab", "Favorites")
            .unwrap();
        ui.open(Kind::Servers);
        let size = [1920.0, 1080.0];
        let device_id = DeviceId::dummy();
        let move_to = |ui: &mut Utility, x: f32, y: f32| {
            ui.paint(size, 1.0, &mut Vec::new());
            let event = WindowEvent::CursorMoved {
                device_id,
                position: PhysicalPosition::new(f64::from(x * ui.scale), f64::from(y * ui.scale)),
            };
            ui.track(&event);
            ui.event(&event);
        };
        let button = |ui: &mut Utility, button, state| {
            ui.event(&WindowEvent::MouseInput {
                device_id,
                state,
                button,
            });
        };
        let centre = |ui: &mut Utility, id| {
            ui.paint(size, 1.0, &mut Vec::new());
            let r = ui
                .targets
                .iter()
                .find(|target| target.id == id)
                .unwrap()
                .clip;
            (r.x + r.w * 0.5, r.y + r.h * 0.5)
        };

        let (x, y) = centre(&mut ui, GRIPS + NAME_COLUMN);
        move_to(&mut ui, x, y);
        assert_eq!(ui.cursor(), winit::window::CursorIcon::ColResize);
        button(&mut ui, MouseButton::Left, ElementState::Pressed);
        move_to(&mut ui, x - 40.0, y + 50.0);
        button(&mut ui, MouseButton::Left, ElementState::Released);
        assert_eq!(ui.columns.widths[5], 152.0);
        assert!(ui.client.borrow().get("ui_server_columns").contains("152"));

        // A dragged header changes places, a clicked one sorts.
        let (x, y) = centre(&mut ui, HEADERS + 7);
        move_to(&mut ui, x, y);
        button(&mut ui, MouseButton::Left, ElementState::Pressed);
        let (x, y) = centre(&mut ui, HEADERS);
        move_to(&mut ui, x - 6.0, y);
        assert_eq!(ui.cursor(), winit::window::CursorIcon::Move);
        button(&mut ui, MouseButton::Left, ElementState::Released);
        assert_eq!(ui.columns.order[..2], [7, 0]);
        assert_eq!(ui.sort.order(7), Some(false));
        let saved = ui.client.borrow().get("ui_server_column_order").to_owned();
        assert_eq!(saved, ui.columns.encode_order());
        let (x, y) = centre(&mut ui, HEADERS + 7);
        move_to(&mut ui, x, y);
        button(&mut ui, MouseButton::Left, ElementState::Pressed);
        button(&mut ui, MouseButton::Left, ElementState::Released);
        assert_eq!(ui.sort.order(7), Some(true));

        let (x, y) = centre(&mut ui, HEADERS + NAME_COLUMN);
        move_to(&mut ui, x, y);
        button(&mut ui, MouseButton::Right, ElementState::Pressed);
        button(&mut ui, MouseButton::Right, ElementState::Released);
        let (x, y) = centre(&mut ui, COLUMN_ITEMS + 6);
        move_to(&mut ui, x, y);
        button(&mut ui, MouseButton::Left, ElementState::Pressed);
        button(&mut ui, MouseButton::Left, ElementState::Released);
        assert!(ui.columns.hidden[6]);
        assert!(ui.column_menu.is_none());

        let (x, y) = centre(&mut ui, HEADERS + NAME_COLUMN);
        move_to(&mut ui, x, y);
        button(&mut ui, MouseButton::Right, ElementState::Pressed);
        button(&mut ui, MouseButton::Right, ElementState::Released);
        let (x, y) = centre(&mut ui, COLUMNS_RESET);
        move_to(&mut ui, x, y);
        button(&mut ui, MouseButton::Left, ElementState::Pressed);
        button(&mut ui, MouseButton::Left, ElementState::Released);
        assert_eq!(ui.columns, Columns::default());
        ui.close();
    }

    #[test]
    fn a_protected_server_asks_for_its_password_over_game_info() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-password-test/cstrike"));
        let mut ui = Utility::new(&files, Client::default());
        let address = SocketAddr::from(([127, 0, 0, 1], 9));
        ui.client.borrow_mut().favourites.insert(address);
        ui.client
            .borrow_mut()
            .set("ui_server_tab", "Favorites")
            .unwrap();
        ui.open(Kind::Servers);
        ui.browser.servers.insert(
            address,
            (
                crate::server_browser::Info {
                    name: "locked".into(),
                    map: "de_dust2".into(),
                    game: "Counter-Strike".into(),
                    players: 1,
                    capacity: 16,
                    bots: 0,
                    password: true,
                    vac: false,
                },
                5,
            ),
        );
        let prompt_open = |ui: &Utility| {
            ui.game_info
                .as_ref()
                .is_some_and(|info| info.password.is_some())
        };

        assert!(ui.join(address).is_none());
        assert!(prompt_open(&ui));
        // Nothing to send yet, and nothing behind the question reacts.
        click(&mut ui, password::CANCEL);
        assert!(!prompt_open(&ui) && ui.game_info.is_some());

        assert!(click(&mut ui, game_info::JOIN).is_none());
        assert!(prompt_open(&ui));
        ui.paint([1280.0, 720.0], 1.5, &mut Vec::new());
        assert!(!ui.targets.iter().any(|t| t.id == game_info::JOIN));
        ui.field.insert("sekret");
        assert!(matches!(
            click(&mut ui, password::CONNECT),
            Some(Action::Command(Effect::Connect(to))) if to == address
        ));
        assert!(!prompt_open(&ui));
        assert_eq!(ui.client.borrow().server_password(address), "sekret");
        assert_eq!(
            ui.client
                .borrow()
                .server_password(SocketAddr::from(([127, 0, 0, 1], 10))),
            ""
        );

        ui.ask_password(address, true);
        assert_eq!(ui.field.text(), "sekret");
        assert!(matches!(
            ui.action(FIELD),
            Some(Action::Command(Effect::Connect(to))) if to == address
        ));
    }

    #[test]
    fn server_rows_connect_on_double_click_and_offer_a_menu() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let mut ui = Utility::new(&files, Client::default());
        let address = SocketAddr::from(([127, 0, 0, 1], 9));
        ui.client.borrow_mut().favourites.insert(address);
        ui.client
            .borrow_mut()
            .set("ui_server_tab", "Favorites")
            .unwrap();
        ui.open(Kind::Servers);
        assert!(click(&mut ui, ROWS).is_none());
        assert_eq!(ui.selected, Some(address));
        assert!(matches!(
            click(&mut ui, ROWS),
            Some(Action::Command(Effect::Connect(to))) if to == address
        ));

        // The pointer still rests on the row.
        ui.selected = None;
        ui.event(&WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state: ElementState::Pressed,
            button: MouseButton::Right,
        });
        assert_eq!(ui.selected, Some(address));
        assert!(click(&mut ui, SERVER_MENU + 1).is_none());
        let shown = ui.game_info.as_ref().map(|info| info.watch.address);
        assert_eq!(shown, Some(address));
        // A click selects the address, and Ctrl+C would take it.
        click(&mut ui, game_info::ADDRESS);
        let info = ui.game_info.as_ref().unwrap();
        assert_eq!(info.selected(), 0..address.to_string().len());
        click(&mut ui, game_info::CLOSE);
        assert!(ui.game_info.is_none());

        // A full server opens Game Info with Auto-Retry instead of connecting.
        let full = crate::server_browser::Info {
            name: "full".into(),
            map: "de_dust2".into(),
            game: "Counter-Strike".into(),
            players: 32,
            capacity: 32,
            bots: 0,
            password: false,
            vac: true,
        };
        ui.browser.servers.insert(address, (full, 10));
        assert!(ui.join(address).is_none());
        click(&mut ui, game_info::RETRY);
        click(&mut ui, game_info::JOIN_MODE);
        let info = ui.game_info.as_ref().unwrap();
        assert!(info.retry && info.auto_join);
        ui.close();
    }

    #[test]
    fn arrow_keys_scroll_the_server_list_past_its_visible_rows() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let mut ui = Utility::new(&files, Client::default());
        let addresses: Vec<_> = (1..=100)
            .map(|port| SocketAddr::from(([127, 0, 0, 1], port)))
            .collect();
        ui.client
            .borrow_mut()
            .favourites
            .extend(addresses.iter().copied());
        ui.client
            .borrow_mut()
            .set("ui_server_tab", "Favorites")
            .unwrap();
        ui.open(Kind::Servers);
        click(&mut ui, ROWS);
        let shown = ui.rows.len();
        assert!(shown < addresses.len());

        // No repaint in between, as with queued key repeats.
        for index in 1..addresses.len() {
            assert!(ui.step_server(false));
            assert_eq!(ui.selected, Some(ui.listed[index]));
            assert_eq!(ui.input.focus, Some(ROWS + index.min(shown - 1)));
            assert_eq!(ui.rows[index.min(shown - 1)], ui.listed[index]);
        }
        assert!(!ui.step_server(false), "the last server ends the list");
        for index in (0..addresses.len() - 1).rev() {
            assert!(ui.step_server(true));
            assert_eq!(ui.selected, Some(ui.listed[index]));
        }
        assert_eq!(ui.scroll, 0);
        assert!(!ui.step_server(true));
        ui.close();
    }

    #[test]
    fn arriving_servers_do_not_shift_a_scrolled_list() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let mut ui = Utility::new(&files, Client::default());
        ui.client
            .borrow_mut()
            .set("ui_server_tab", "Internet")
            .unwrap();
        ui.open(Kind::Servers);
        let address = |port| SocketAddr::from(([127, 0, 0, 1], port));
        let info = crate::server_browser::Info {
            name: "server".into(),
            map: "de_dust2".into(),
            game: "Counter-Strike".into(),
            players: 1,
            capacity: 32,
            bots: 0,
            password: false,
            vac: true,
        };
        ui.browser.servers.clear();
        for port in 100..200 {
            let entry = (info.clone(), u128::from(port));
            ui.browser.servers.insert(address(port), entry);
        }
        let paint = |ui: &mut Utility| ui.paint([1280.0, 720.0], 1.5, &mut Vec::new());

        paint(&mut ui);
        ui.scroll = 20;
        paint(&mut ui);
        let shown = ui.rows.clone();
        // Lower pings sort above the view.
        for port in 1..10 {
            let entry = (info.clone(), u128::from(port));
            ui.browser.servers.insert(address(port), entry);
        }
        paint(&mut ui);
        assert_eq!(ui.rows, shown);
        assert_eq!(ui.scroll, 29);

        // The selected server keeps its row when others arrive inside the view.
        ui.scroll = 0;
        paint(&mut ui);
        let row = ui.rows.len() - 1;
        let selected = ui.rows[row];
        ui.selected = Some(selected);
        for port in 10..15 {
            let entry = (info.clone(), 100);
            ui.browser.servers.insert(address(port), entry);
        }
        paint(&mut ui);
        assert_eq!(ui.rows.get(row), Some(&selected));
        ui.selected = None;

        // At the top the best servers still show up as they come.
        ui.scroll = 0;
        paint(&mut ui);
        ui.browser.servers.insert(address(50), (info, 0));
        paint(&mut ui);
        assert_eq!(ui.scroll, 0);
        assert_eq!(ui.rows.first(), Some(&address(50)));
        ui.close();
    }

    #[test]
    fn found_servers_are_listed_once_and_added_once() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let mut ui = Utility::new(&files, Client::default());
        ui.client
            .borrow_mut()
            .set("ui_server_tab", "Favorites")
            .unwrap();
        ui.open(Kind::Servers);
        click(&mut ui, TABS + SERVER_PAGE_FAVORITES);
        click(&mut ui, ADD);
        ui.replace("127.0.0.1");
        click(&mut ui, add_server::FIND);
        click(&mut ui, add_server::FIND);
        let address: SocketAddr = "127.0.0.1:27016".parse().unwrap();
        let state = ui.add_server.as_mut().unwrap();
        state.insert(address, "one");
        state.insert(address, "one");
        click(&mut ui, add_server::ROWS);
        assert_eq!(ui.add_server.as_ref().unwrap().rows.len(), 1);
        ui.server_menu = Some(([300.0, 300.0], address));
        click(&mut ui, SERVER_MENU + 1);
        assert!(ui.game_info.is_some() && ui.add_server.is_some());
        click(&mut ui, game_info::CLOSE);
        click(&mut ui, add_server::ADD_SELECTED);
        assert!(ui.add_server.is_some(), "stays open for more");
        assert_eq!(ui.client.borrow().favourites.len(), 1);
        click(&mut ui, add_server::CLOSE);
        assert!(ui.add_server.is_none());
        assert_eq!(ui.page, SERVER_PAGE_FAVORITES);
        ui.close();
    }

    #[test]
    fn master_servers_can_be_added_and_removed() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let mut ui = Utility::new(&files, Client::default());
        ui.client
            .borrow_mut()
            .set("ui_server_tab", "Favorites")
            .unwrap();
        ui.open(Kind::Servers);
        let defaults = crate::server_browser::DEFAULT_MASTERS.len();
        click(&mut ui, masters::OPEN);
        ui.replace("my.master.net");
        click(&mut ui, masters::ADD);
        assert_eq!(ui.client.borrow().masters.len(), defaults + 1);
        assert_eq!(ui.client.borrow().masters[defaults], "my.master.net:27010");
        click(&mut ui, masters::ROWS);
        click(&mut ui, masters::REMOVE);
        assert_eq!(ui.client.borrow().masters.len(), defaults);
        click(&mut ui, masters::DEFAULTS);
        assert!(ui.client.borrow().masters.is_empty());
        click(&mut ui, masters::CLOSE);
        assert!(ui.masters.is_none());
        ui.close();
    }

    #[test]
    fn dialog_rechecks_stationary_pointer_when_scale_changes() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let mut ui = Utility::new(&files, Client::default());
        ui.open(Kind::About);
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
        let video_tab = MAIN_PAGES
            .iter()
            .position(|&page| page == PAGE_VIDEO)
            .unwrap();
        let controls_tab = MAIN_PAGES
            .iter()
            .position(|&page| page == PAGE_KEYBOARD)
            .unwrap();
        click(&mut ui, OPTION_TABS + video_tab);
        // Wait for vertical sync is CONTROLS+4 on the Video page.
        click(&mut ui, CONTROLS + 4);
        assert_eq!(client.borrow().get("vsync"), "1");
        click(&mut ui, APPLY);
        assert_eq!(client.borrow().get("vsync"), "0");
        assert!(matches!(ui.kind, Some(Kind::Options)));
        click(&mut ui, CONTROLS + 4);
        click(&mut ui, CANCEL);
        assert_eq!(client.borrow().get("vsync"), "0");

        ui.open(Kind::Options);
        click(&mut ui, CROSSHAIR_COLOR);
        click(&mut ui, COMBO_ITEMS + 1); // Red
        click(&mut ui, OPTION_TABS + controls_tab);
        assert_eq!(ui.page, PAGE_KEYBOARD);
        click(&mut ui, CONTROLS_MOUSE_TAB);
        assert_eq!(ui.page, PAGE_MOUSE);
        click(&mut ui, SENSITIVITY_FIELD);
        ui.replace("4.5");
        click(&mut ui, CONTROLS_KEYBOARD_TAB);
        assert_eq!(ui.page, PAGE_KEYBOARD);
        click(&mut ui, EDIT_KEY);
        assert!(ui.binding_key());
        ui.bind("KeyJ");
        assert_eq!(client.borrow().binding("KeyJ"), None);
        click(&mut ui, OK);
        assert_eq!(client.borrow().get("crosshair_color"), "250 50 50");
        assert_eq!(client.borrow().number("sensitivity"), 4.5);
        // Change replaces the first key (the stock Up arrow) in place.
        assert_eq!(client.borrow().binding("KeyJ"), Some("+forward"));
        assert_eq!(client.borrow().binding("ArrowUp"), None);

        // A combination: the last key pressed is the trigger.
        ui.open(Kind::Options);
        click(&mut ui, OPTION_TABS + controls_tab);
        click(&mut ui, ADD_KEY_BUTTON);
        ui.capture_down("ControlLeft");
        ui.capture_down("KeyR");
        ui.capture_up("ControlLeft");
        assert!(!ui.binding_key());
        assert!(
            ui.bind_note
                .as_deref()
                .unwrap()
                .contains("is off while Left Ctrl")
        );
        click(&mut ui, APPLY);
        assert_eq!(
            client.borrow().keys_for("+forward").collect::<Vec<_>>(),
            ["keyj", "keyw", "controlleft+keyr"],
        );
        click(&mut ui, CLEAR_KEY);
        click(&mut ui, APPLY);
        assert_eq!(client.borrow().bound_to("lctrl+r"), None);

        ui.open(Kind::Loading);
        assert!(matches!(
            click(&mut ui, CANCEL),
            Some(Action::CancelLoading)
        ));
        assert!(!ui.is_open(Kind::Loading));
        assert_eq!(ui.active(), Some(Kind::Options));
        ui.close();
        assert_eq!(ui.active(), Some(Kind::Console));
        ui.close();
        assert!(ui.kind.is_none());

        ui.open(Kind::Servers);
        assert_eq!(ui.page, 0);
        click(&mut ui, TABS + SERVER_PAGE_FAVORITES);
        assert_eq!(ui.page, SERVER_PAGE_FAVORITES);
        click(&mut ui, ADD);
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let favourite = socket.local_addr().unwrap();
        ui.replace(&favourite.to_string());
        click(&mut ui, add_server::ADD);
        assert!(ui.add_server.is_none());
        assert!(
            matches!(click(&mut ui, OK), Some(Action::Command(Effect::Connect(address))) if address == favourite)
        );

        client.borrow_mut().set("ui_server_tab", "LAN").unwrap();
        ui.close();
        ui.open(Kind::Servers);
        assert_eq!(ui.page, SERVER_PAGE_LAN);
        client
            .borrow_mut()
            .set("ui_server_tab", "Favorites")
            .unwrap();
        ui.close();
        ui.open(Kind::Servers);
        assert_eq!(ui.page, SERVER_PAGE_FAVORITES);
    }

    #[test]
    fn server_browser_opens_on_the_saved_initial_tab() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let client = Client::default();
        client.borrow_mut().set("ui_server_tab", "LAN").unwrap();
        let mut ui = Utility::new(&files, client);
        ui.open(Kind::Servers);
        assert_eq!(ui.page, SERVER_PAGE_LAN);
    }

    #[test]
    fn players_dialog_mute_emits_toggle_for_score_slot() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let mut ui = Utility::new(&files, Client::default());
        ui.open(Kind::Players);
        ui.set_players(vec![
            (2, "Bob".into(), "TERRORIST".into(), 5, 1, false),
            (1, "Alice".into(), "CT".into(), 3, 0, true),
        ]);
        assert!(matches!(
            click(&mut ui, ROWS),
            Some(Action::Command(Effect::ToggleMute(2)))
        ));
        assert!(matches!(
            click(&mut ui, ROWS + 1),
            Some(Action::Command(Effect::ToggleMute(1)))
        ));
    }

    #[test]
    fn window_layout_persists_restores_and_respects_toggle() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let client = Client::default();
        let mut ui = Utility::new(&files, client.clone());
        ui.open(Kind::Console);
        ui.frame.grab(false, [100.0, 100.0]);
        ui.frame.motion([145.0, 80.0]);
        ui.end_drag();
        ui.frame.grab(true, [200.0, 200.0]);
        ui.frame.motion([260.0, 230.0]);
        ui.end_drag();

        // Reopening restores both offset and extent.
        ui.close();
        ui.open(Kind::Console);
        assert_eq!(ui.frame.layout(), ([45.0, -20.0], [60.0, 30.0]));

        // Disabling ui_remember_windows ignores saved layout.
        client.borrow_mut().set("ui_remember_windows", "0").unwrap();
        ui.close();
        ui.open(Kind::Console);
        assert_eq!(ui.frame.layout(), ([0.0, 0.0], [0.0, 0.0]));

        // Re-enabling and resetting clears saved layouts.
        client.borrow_mut().set("ui_remember_windows", "1").unwrap();
        client.borrow_mut().reset_window_layouts();
        ui.close();
        ui.open(Kind::Console);
        assert_eq!(ui.frame.layout(), ([0.0, 0.0], [0.0, 0.0]));
    }

    #[test]
    fn window_slots_isolate_state_across_multiple_open_windows() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let mut ui = Utility::new(&files, Client::default());

        // Open Options and customize its per-window state.
        ui.open_window(Kind::Options);
        ui.options_page(PAGE_VIDEO);
        ui.scroll = 3;
        ui.frame.set_layout([40.0, -15.0], [0.0, 0.0]);
        ui.replace("options_draft");
        ui.error = Some("options_err".into());
        assert_eq!(ui.z_order(), &[Kind::Options]);
        assert_eq!(ui.active(), Some(Kind::Options));

        // Open Servers on top without closing Options.
        ui.open_window(Kind::Servers);
        ui.page = SERVER_PAGE_LAN;
        ui.scroll = 7;
        ui.frame.set_layout([-30.0, 25.0], [50.0, 20.0]);
        ui.replace("de_dust2");
        assert_eq!(ui.z_order(), &[Kind::Options, Kind::Servers]);
        assert_eq!(ui.active(), Some(Kind::Servers));
        assert!(ui.is_open(Kind::Options));
        assert!(ui.is_open(Kind::Servers));
        assert!(ui.options.is_some());

        // Inspect background Options via with_window without disturbing top-of-stack.
        let (opt_page, opt_scroll, opt_text, opt_err, opt_layout) =
            ui.with_window(Kind::Options, |u| {
                (
                    u.page,
                    u.scroll,
                    u.field.text().to_owned(),
                    u.error.clone(),
                    u.frame.layout(),
                )
            });
        assert_eq!(opt_page, PAGE_VIDEO);
        assert_eq!(opt_scroll, 3);
        assert_eq!(opt_text, "options_draft");
        assert_eq!(opt_err.as_deref(), Some("options_err"));
        assert_eq!(opt_layout, ([40.0, -15.0], [0.0, 0.0]));

        // Servers must remain mounted and untouched after with_window.
        assert_eq!(ui.active(), Some(Kind::Servers));
        assert_eq!(ui.kind, Some(Kind::Servers));
        assert_eq!(ui.page, SERVER_PAGE_LAN);
        assert_eq!(ui.scroll, 7);
        assert_eq!(ui.field.text(), "de_dust2");
        assert_eq!(ui.frame.layout(), ([-30.0, 25.0], [50.0, 20.0]));

        // Opening an already-open window brings it to front without resetting it.
        ui.open_window(Kind::Options);
        assert_eq!(ui.z_order(), &[Kind::Servers, Kind::Options]);
        assert_eq!(ui.active(), Some(Kind::Options));
        assert_eq!(ui.page, PAGE_VIDEO);
        assert_eq!(ui.field.text(), "options_draft");

        // Closing Servers leaves Options active and intact.
        ui.close_kind(Kind::Servers);
        assert_eq!(ui.z_order(), &[Kind::Options]);
        assert!(!ui.is_open(Kind::Servers));
        assert_eq!(ui.active(), Some(Kind::Options));
        assert_eq!(ui.page, PAGE_VIDEO);
        assert!(ui.options.is_some());

        // close_all clears all windows and per-kind resources.
        ui.close_all();
        assert!(!ui.any_open());
        assert_eq!(ui.active(), None);
        assert_eq!(ui.kind, None);
        assert!(ui.options.is_none());
    }

    #[test]
    fn modality_and_cascade_preserve_z_order_invariants() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let client = Client::default();
        let mut ui = Utility::new(&files, client.clone());

        // First window opens centered; second without saved layout cascades by +24, +24.
        ui.open(Kind::Options);
        assert_eq!(ui.frame.layout().0, [0.0, 0.0]);

        ui.open(Kind::Servers);
        assert_eq!(ui.z_order(), &[Kind::Options, Kind::Servers]);
        assert_eq!(ui.frame.layout().0, [24.0, 24.0]);

        // A third window with a saved layout uses its saved offset instead of cascading.
        client
            .borrow_mut()
            .set_window_layout(Kind::Create.key(), [-50.0, 10.0], [0.0, 0.0]);
        ui.open(Kind::Create);
        assert_eq!(ui.z_order(), &[Kind::Options, Kind::Servers, Kind::Create]);
        assert_eq!(ui.frame.layout().0, [-50.0, 10.0]);

        // Modal window always stays on top and opens centered.
        ui.open(Kind::Quit);
        assert!(ui.has_modal());
        assert_eq!(
            ui.z_order(),
            &[Kind::Options, Kind::Servers, Kind::Create, Kind::Quit]
        );
        assert_eq!(ui.active(), Some(Kind::Quit));
        assert_eq!(ui.frame.layout().0, [0.0, 0.0]);

        // Raising or opening a non-modal window while modal is active places it below the modal.
        ui.bring_to_front(Kind::Options);
        assert_eq!(
            ui.z_order(),
            &[Kind::Servers, Kind::Create, Kind::Options, Kind::Quit]
        );
        assert_eq!(ui.active(), Some(Kind::Quit));

        ui.open(Kind::Console);
        assert_eq!(
            ui.z_order(),
            &[
                Kind::Servers,
                Kind::Create,
                Kind::Options,
                Kind::Console,
                Kind::Quit
            ]
        );
        assert_eq!(ui.active(), Some(Kind::Quit));

        // Closing the modal returns focus to the top non-modal window.
        ui.close();
        assert!(!ui.has_modal());
        assert_eq!(ui.active(), Some(Kind::Console));
    }

    #[test]
    fn servers_favorites_and_console_log_stay_visible_while_options_open() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let client = Client::default();
        let fav: SocketAddr = "127.0.0.1:27015".parse().unwrap();
        {
            let mut c = client.borrow_mut();
            c.favourites.insert(fav);
            c.print("hello from console");
        }
        let mut ui = Utility::new(&files, client);
        ui.open(Kind::Servers);
        ui.page = SERVER_PAGE_FAVORITES;
        ui.open(Kind::Console);
        ui.open(Kind::Options);

        let mut draws = Vec::new();
        ui.paint([1280.0, 720.0], 1.0, &mut draws);

        let texts: Vec<&str> = draws
            .iter()
            .filter_map(|draw| match &draw.paint {
                Paint::Text(_, text, _, _, _, _, _) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(
            !texts.iter().any(|t| t.contains("No favorite servers")),
            "Servers Favorites must read live client favourites, not Options draft"
        );
        assert!(
            texts.iter().any(|t| t.contains("hello from console")),
            "Console log must read live client log, not Options draft"
        );
    }

    #[test]
    fn wrap_dialog_lines_splits_long_errors_cleanly() {
        let wrapped = super::wrap_dialog_lines(
            "Connection failed: server rejected client after 4 retries",
            20,
        );
        assert!(wrapped.len() >= 3);
        assert!(wrapped.iter().all(|line| line.chars().count() <= 20));
    }

    #[test]
    fn loading_dialog_switches_between_single_dual_and_error_modes() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let mut ui = Utility::new(&files, Client::default());
        ui.open(Kind::Loading);

        // Single progress mode
        ui.loading = crate::live::Loading {
            label: "Connecting to server…".into(),
            fraction: 0.2,
            ..Default::default()
        };
        let mut draws = Vec::new();
        ui.paint([1280.0, 720.0], 1.0, &mut draws);
        let single_h = ui.bounds.h;

        // Dual progress mode grows taller for Progress2
        ui.loading.secondary = Some(crate::live::SecondaryProgress {
            label: "maps/de_dust2.bsp".into(),
            seconds_remaining: Some(5),
            fraction: 0.5,
        });
        draws.clear();
        ui.paint([1280.0, 720.0], 1.0, &mut draws);
        assert!(ui.bounds.h > single_h);

        // Error mode switches to Disconnected dialog and Close button
        ui.loading = crate::live::Loading::error("Server is full.");
        draws.clear();
        ui.paint([1280.0, 720.0], 1.0, &mut draws);
        assert!(ui.bounds.h > single_h);
        assert!(matches!(
            click(&mut ui, CANCEL),
            Some(Action::CancelLoading)
        ));
        assert!(ui.kind.is_none());
    }

    #[test]
    fn loading_dialog_cannot_be_dragged() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let mut ui = Utility::new(&files, Client::default());
        ui.open(Kind::Loading);
        ui.paint([1280.0, 720.0], 1.0, &mut Vec::new());
        assert!(ui.targets.iter().all(|target| target.id != DRAG));
    }
}
