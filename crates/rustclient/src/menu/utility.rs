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
    server_browser::Browser,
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
const SERVER_COLUMNS: usize = 9;
/// Drag handle on the right edge of column `id - GRIPS`.
const GRIPS: usize = 70;
const GRIP_LAST: usize = GRIPS + SERVER_COLUMNS - 1;
/// Right-click menu of a server row, in `SERVER_MENU_LABELS` order.
const SERVER_MENU: usize = 90;
const SERVER_MENU_LAST: usize = SERVER_MENU + 3;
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
const RANDOM_MAP: &str = "< Random Map >";
const TYPE_AHEAD_PAUSE: Duration = Duration::from_secs(2);
const LATENCY_OPTIONS: &[&str] = &[
    "<All>", "< 50", "< 100", "< 150", "< 250", "< 350", "< 600",
];
const ANTICHEAT_OPTIONS: &[&str] = &["<All>", "Secure", "Not secure"];

fn button_width(label: &str) -> f32 {
    (label.chars().count() as f32 * 7.5 + 18.0).max(75.0)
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
mod masters;
use masters::Masters;
mod add_server;
use add_server::{AddServer, Intent};
mod options;
use options::*;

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

pub(super) fn options_tab(value: &str) -> Option<usize> {
    PAGES
        .iter()
        .position(|label| label.eq_ignore_ascii_case(value))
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

/// Widths and visibility of the server list, kept in `ui_server_columns`.
#[derive(Clone, Copy)]
struct Columns {
    widths: [f32; SERVER_COLUMNS],
    hidden: [bool; SERVER_COLUMNS],
}

const NAME_COLUMN: usize = 4;
const NAME_MIN: f32 = 80.0;
const COLUMN_NAMES: [&str; SERVER_COLUMNS] = [
    "Password",
    "Bots",
    "Secure",
    "Players",
    "Servers",
    "Game",
    "Map",
    "Latency",
    "IP Address",
];

impl Default for Columns {
    fn default() -> Self {
        let mut hidden = [false; SERVER_COLUMNS];
        hidden[8] = true;
        Self {
            widths: [16.0, 20.0, 16.0, 55.0, 0.0, 112.0, 90.0, 56.0, 130.0],
            hidden,
        }
    }
}

impl Columns {
    /// Comma-separated widths; a negative one is hidden.
    fn parse(value: &str) -> Self {
        let mut columns = Self::default();
        for (index, part) in value.split(',').take(SERVER_COLUMNS).enumerate() {
            let Ok(width) = part.parse::<i32>() else {
                continue;
            };
            if index == NAME_COLUMN {
                continue;
            }
            columns.hidden[index] = width < 0;
            // Icon columns keep their size.
            if index > 2 {
                columns.widths[index] = width.unsigned_abs().clamp(20, 600) as f32;
            }
        }
        columns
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

    fn next(&self, column: usize) -> Option<usize> {
        (column + 1..SERVER_COLUMNS).find(|&index| !self.hidden[index])
    }

    fn resizable(&self, column: usize) -> bool {
        !self.hidden[column] && column > 2 && self.next(column).is_some()
    }

    /// These columns after the right edge of `column` is dragged by `delta`.
    fn dragged(&self, column: usize, delta: f32, total: f32) -> Self {
        let mut result = *self;
        let Some(next) = self.next(column) else {
            return result;
        };
        let spare = self.layout(total)[NAME_COLUMN] - NAME_MIN;
        let min = 20.0;
        if column < NAME_COLUMN && next <= NAME_COLUMN {
            let high = (self.widths[column] + spare).max(min);
            result.widths[column] = (self.widths[column] + delta).clamp(min, high);
        } else if column == NAME_COLUMN {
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
    fn summary(&self) -> String {
        let mut parts = vec!["Counter-Strike".to_string()];
        if self.not_full {
            parts.push("is not full".into());
        }
        if self.has_users {
            parts.push("is not empty".into());
        }
        if self.no_password {
            parts.push("is not password protected".into());
        }
        if self.steam_account {
            parts.push("has Steam account".into());
        }
        if self.anticheat == 1 {
            parts.push("secure".into());
        } else if self.anticheat == 2 {
            parts.push("not secure".into());
        }
        if self.latency > 0 {
            parts.push(format!("latency {}", LATENCY_OPTIONS[self.latency]));
        }
        if !self.map.is_empty() {
            parts.push(format!("map={}", self.map));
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

/// A key combination being recorded: the last key pressed is the trigger.
struct Capture {
    command: String,
    /// The chord being changed; `None` adds one.
    replace: Option<String>,
    keys: Vec<String>,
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
    /// Mic test is unavailable until capture exists (see voice.rs).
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
    filters: ServerFilters,
    columns: Columns,
    /// Header strip of the server list, as last painted.
    header: Rect,
    /// Pointer x and columns when a header edge was grabbed.
    grabbed: (f32, Columns),
    column_menu: Option<[f32; 2]>,
    server_menu: Option<([f32; 2], SocketAddr)>,
    game_info: Option<GameInfo>,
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
    maps: Vec<String>,
    /// 0 = `< Random Map >`, 1.. = `maps[index - 1]`.
    map_index: usize,
    title_icon: Option<Arc<Tga>>,
    /// Score id, name, team, frags, deaths, muted.
    players: Vec<(u8, String, String, i16, i16, bool)>,
    pub loading: crate::live::Loading,
    clipboard: String,
    /// Kept alive: X11 and Wayland serve a copy from the process that made it.
    system_clipboard: Option<arboard::Clipboard>,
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
            selected_chord: None,
            chips: Vec::new(),
            bind_note: None,
            search: String::new(),
            key_rows: actions(files),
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
            filters: ServerFilters::default(),
            columns: Columns::default(),
            header: rect(0.0, 0.0, 0.0, 0.0),
            grabbed: (0.0, Columns::default()),
            column_menu: None,
            server_menu: None,
            game_info: None,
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
            maps: files.installed_maps(),
            map_index: 0,
            title_icon: load_title_icon(files),
            players: Vec::new(),
            loading: Default::default(),
            clipboard: String::new(),
            system_clipboard: None,
            pointer: false,
        }
    }

    fn create_map_count(&self) -> usize {
        if self.maps.is_empty() {
            0
        } else {
            self.maps.len() + 1
        }
    }

    fn create_map_label(&self) -> &str {
        if self.maps.is_empty() {
            "No installed maps"
        } else if self.map_index == 0 {
            RANDOM_MAP
        } else {
            self.maps
                .get(self.map_index - 1)
                .map_or(RANDOM_MAP, String::as_str)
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
                self.filters = ServerFilters::default();
                self.filter_combo = 0;
                self.server_menu = None;
                self.game_info = None;
                self.masters = None;
                self.column_menu = None;
                self.columns = Columns::parse(self.client.borrow().get("ui_server_columns"));
                // Best pings first.
                self.sort = ListPanel::default();
                self.sort.sort_by(7);
                self.refresh();
            }
            Kind::Loading => self.input.focus = Some(CANCEL),
            Kind::Quit => self.input.focus = Some(OK),
            // Retail Activate focuses MapList (tabPosition 1) — orange selection plate.
            Kind::Create => self.input.focus = Some(MAP),
            _ => {}
        }
    }

    pub fn close(&mut self) {
        self.browser.cancel();
        self.kind = None;
        self.options = None;
        self.binding = None;
        self.selected_chord = None;
        self.bind_note = None;
        self.add_server = None;
        self.combo = false;
        self.option_combo = None;
        self.armed_option = None;
        self.advanced = None;
        self.keyboard_defaults = false;
        self.keyboard_defaults_grab = None;
        self.mic_testing = false;
        self.filter_combo = 0;
        self.server_menu = None;
        self.game_info = None;
        self.masters = None;
        self.column_menu = None;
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
        } else if page == PAGE_KEYBOARD {
            self.search.clear();
            self.bind_note = None;
            self.load_option_field(SEARCH);
            self.input.focus = None;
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
            "name" | "sensitivity" | "cl_corpsestay" | "mp_decals" | "max_shells" | "max_smokepuffs"
        ) {
            let value = self.field.text().to_owned();
            self.set(self.option_field, &value);
        }
    }

    fn option(&self, id: usize) -> Option<&'static OptionRow> {
        if let Some(index) = id.checked_sub(ADV_ROWS)
            && index < ADVANCED_ROWS.len()
        {
            return Some(&ADVANCED_ROWS[index]);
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

    fn set_slider(&mut self, id: usize, fraction: f32) {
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
            id if id == CONTROLS + 1 && self.page == PAGE_VIDEO => {
                if let Some((_, value)) = self.video_modes.get(index) {
                    self.set("vid_resolution", &value.clone());
                }
            }
            id if id == CONTROLS + 2 && self.page == PAGE_VIDEO => {
                self.set("vid_aspect", if index == 0 { "4:3" } else { "16:9" });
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
            id if self.option_combo.is_some()
                && (COMBO_ITEMS..COMBO_ITEMS + 512).contains(&id) =>
            {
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
                if let Some(OptionRow(key, _, _, Control::Range(min, max, step), true)) =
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
        if matches!(
            self.option(id),
            Some(OptionRow(_, _, _, Control::Range(..), _))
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
        if self.binding.is_some() {
            if matches!(id, CANCEL | CLOSE) {
                self.binding = None;
            }
            return None;
        }
        if let Some(info) = &mut self.game_info {
            let [_, up, down] = game_info::SCROLL_IDS;
            match id {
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
                game_info::CLOSE | CLOSE | CANCEL => self.game_info = None,
                _ => {}
            }
            return None;
        }
        if self.masters.is_some() {
            self.masters_action(id);
            return None;
        }
        if matches!(self.kind, Some(Kind::Options)) && self.keyboard_defaults {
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
        if matches!(self.kind, Some(Kind::Options)) && self.advanced.is_some() {
            return self.advanced_action(id);
        }
        if self.add_server.is_some() {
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
                        self.option_combo = None;
                        if self.error.is_none() && self.page != id - OPTION_TABS {
                            self.options_page(id - OPTION_TABS);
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
                            self.advanced = Some(Advanced::open(draft));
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
                        let cur = self.options.as_ref().unwrap().1.get("cl_crosshair_translucent");
                        self.set(
                            "cl_crosshair_translucent",
                            if cur == "1" { "0" } else { "1" },
                        );
                    }
                    DEFAULTS => {
                        self.keyboard_defaults = true;
                        self.keyboard_defaults_offset = [0.0; 2];
                    }
                    ADD_KEY | ADD_KEY_BUTTON => self.key_action(ADD_KEY),
                    EDIT_KEY | CLEAR_KEY => self.key_action(id),
                    MIC_TEST => {
                        // No capture path in voice.rs — keep the control disabled in paint.
                    }
                    id if self.option_combo.is_some()
                        && (COMBO_ITEMS..COMBO_ITEMS + 512).contains(&id) =>
                    {
                        self.pick_option_combo(id - COMBO_ITEMS);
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
                }
                COLUMN_ITEMS..=COLUMN_ITEM_LAST => {
                    let column = id - COLUMN_ITEMS;
                    if column != NAME_COLUMN {
                        self.columns.hidden[column] = !self.columns.hidden[column];
                        self.save_columns();
                    }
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
                id if self.filter_combo == 2
                    && (CHOICES..CHOICES + ANTICHEAT_OPTIONS.len()).contains(&id) =>
                {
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
                    self.add_server = Some(AddServer::default());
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
                None => state.error = Some("That is not a host or host:port"),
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

    /// Connects, or opens Game Info with Auto-Retry when the server is full.
    fn join(&mut self, address: SocketAddr) -> Option<Action> {
        let full = self
            .browser
            .servers
            .get(&address)
            .is_some_and(|(info, _)| info.players >= info.capacity);
        if full {
            self.show_info(address);
            return None;
        }
        Some(self.connect(address))
    }

    fn show_info(&mut self, address: SocketAddr) {
        match GameInfo::open(address) {
            Ok(mut info) => {
                // Show what the list already knows until the server answers.
                info.watch.info = self.browser.servers.get(&address).cloned();
                self.game_info = Some(info);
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
        join.then(|| self.connect(address))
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
            notes.push(format!("{} was taken from {other}.", binds::label(&chord)));
        }
        let mut keys: Vec<&str> = chord.split('+').collect();
        let trigger = keys.pop().unwrap_or_default();
        if !keys.is_empty()
            && let Some(other) = draft.binding(trigger).filter(|&c| c != capture.command)
        {
            notes.push(format!(
                "{} is off while {} is held.",
                name(other),
                binds::label(&keys.join("+"))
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

    pub fn event(&mut self, event: &WindowEvent) -> Option<Action> {
        self.kind?;
        match event {
            WindowEvent::CursorMoved { .. } => {
                self.input.motion(self.point, &self.targets);
                self.arm_map(self.input.hover);
                self.frame.motion(self.point);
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
                    advanced.offset =
                        std::array::from_fn(|i| offset[i] + self.point[i] - from[i]);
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
                self.server_menu = None;
                if let Some(state) = &mut self.add_server
                    && self.game_info.is_none()
                {
                    state.scroll = state.scroll.saturating_add_signed(amount.round() as isize);
                    return None;
                }
                if let Some(state) = &mut self.masters {
                    state.scroll = state.scroll.saturating_add_signed(amount.round() as isize);
                    return None;
                }
                if let Some(info) = &mut self.game_info {
                    info.scroll = info
                        .scroll
                        .saturating_add_signed(amount.round() as isize)
                        .min(info.max_scroll());
                    return None;
                }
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
                if *button == MouseButton::Right
                    && down
                    && matches!(self.kind, Some(Kind::Servers))
                    && self.game_info.is_none()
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
                if down
                    && !matches!(
                        self.input.hover,
                        Some(COLUMN_ITEMS..=COLUMN_ITEM_LAST)
                    )
                {
                    self.column_menu = None;
                }
                if down
                    && !matches!(self.input.hover, Some(SERVER_MENU..=SERVER_MENU_LAST))
                {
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
                if let Some(advanced) = &mut self.advanced {
                    advanced.grab = (down && self.input.hover == Some(ADV_DRAG))
                        .then_some((self.point, advanced.offset));
                    if down {
                        return None;
                    }
                }
                if self.keyboard_defaults {
                    self.keyboard_defaults_grab =
                        (down && self.input.hover == Some(KB_DEFAULTS_DRAG))
                            .then_some((self.point, self.keyboard_defaults_offset));
                    if down {
                        return None;
                    }
                }
                if let Some(info) = &mut self.game_info {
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
                if let Some(state) = &mut self.add_server {
                    state.grab = (down && self.input.hover == Some(add_server::DRAG))
                        .then_some((self.point, state.offset));
                }
                if down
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
                        Some(id)
                            if id == SCROLL
                                || matches!(
                                    self.option(id),
                                    Some(OptionRow(_, _, _, Control::Range(..), true))
                                ) =>
                        {
                            self.mouse_drag = Some(id);
                            self.drag_control(id);
                        }
                        Some(id @ GRIPS..=GRIP_LAST) => {
                            self.mouse_drag = Some(id);
                            self.grabbed = (self.point[0], self.columns);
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
                    self.end_drag();
                    if let Some(id) = activated.filter(|&id| !matches!(id, FIELD | SCROLL) && !self.is_tab(id))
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
        client.persist();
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
                    if self.combo {
                        self.combo = false;
                    } else if self.option_combo.is_some() {
                        self.option_combo = None;
                        self.armed_option = None;
                    } else if self.keyboard_defaults {
                        self.keyboard_defaults = false;
                    } else if self.advanced.is_some() {
                        let _ = self.advanced_action(ADV_CANCEL);
                    } else if self.server_menu.is_some() {
                        self.server_menu = None;
                    } else if self.game_info.is_some() {
                        self.game_info = None;
                    } else if self.column_menu.is_some() {
                        self.column_menu = None;
                    } else if self.filter_combo != 0 {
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
                if !field && matches!(self.kind, Some(Kind::Options)) && self.page == PAGE_KEYBOARD =>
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
                return self.action(if entry && id == FIELD {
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
        let Some(font) = face_font(&face) else { return 0 };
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
        // Create Server / Servers match GameUI's FreeType metrics: a 15px em,
        // 12px in list rows and column headers.
        if matches!(
            self.kind,
            Some(Kind::Create | Kind::Servers | Kind::Options | Kind::Quit)
        ) && matches!(role, Role::Normal | Role::Small | Role::Title)
        {
            let em = if matches!(role, Role::Small) { 12 } else { 15 };
            return self.fonts.interface(em, 400).map(|face| Face { em: true, ..face });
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

    pub fn paint(&mut self, size: [f32; 2], dpi: f32, out: &mut Vec<Draw>) {
        let Some(kind) = self.kind else { return };
        let reference = rect(0.0, 0.0, 1280.0, 720.0);
        let dimensions = match kind {
            Kind::Console => [560.0, 400.0],
            Kind::Options => [512.0, 406.0],
            // ~1270×678 on 1920×1080 screenshots of the retail Servers dialog.
            Kind::Servers => [1271.0, 679.0],
            // Retail CreateMultiplayerGameDialog: 348×460 (Source GameUI).
            Kind::Create => [348.0, 460.0],
            Kind::Loading => {
                let frame = self.loading_layout.bounds(
                    "LoadingDialog",
                    reference,
                    rect(0.0, 0.0, 400.0, 120.0),
                );
                [frame.w.max(400.0), frame.h.max(120.0)]
            }
            // Retail QueryBox.
            Kind::Quit => [355.0, 116.0],
            Kind::About => [340.0, 135.0],
            Kind::Players => [460.0, 300.0],
        };
        let modal = self.binding.is_some();
        let options_overlay = self.advanced.is_some() || self.keyboard_defaults;
        let minimum = match kind {
            Kind::Console => [340.0, 190.0],
            Kind::Servers => [640.0, 400.0],
            Kind::Players => [420.0, 240.0],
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
            if let Some(address) = self.add_server.as_mut().and_then(AddServer::poll) {
                self.add_favourite(address);
            }
        }
        let mut widgets = Widgets::new(&self.theme, &self.input, screen);
        let title = match kind {
            Kind::Console => "Console",
            Kind::Options => "Options",
            Kind::Servers => "Servers",
            Kind::Create => "Create Server",
            Kind::Loading => "Loading…",
            Kind::Quit => "Quit game",
            Kind::About => "About RustClient",
            Kind::Players => "Current Players",
        };
        if matches!(kind, Kind::Loading | Kind::Quit) {
            widgets.fill(screen, [0, 0, 0, 105]);
        }
        let resize = matches!(kind, Kind::Console | Kind::Servers | Kind::Create).then_some(RESIZE);
        let focus = if modal
            || options_overlay
            || self.game_info.is_some()
            || self.masters.is_some()
            || self.add_server.is_some()
        {
            0.0
        } else {
            fade
        };
        let (body, title_icon_slot) = if matches!(kind, Kind::Options) {
            options::frame(&mut widgets, bounds, self.page, focus)
        } else {
            widgets.frame_ex(
                bounds,
                title,
                // The retail question box has no close button.
                (DRAG, (!matches!(kind, Kind::Quit)).then_some(CLOSE), resize),
                focus,
                matches!(kind, Kind::Create | Kind::Servers | Kind::Quit),
            )
        };
        let client = self.client.borrow();
        let settings = self.options.as_ref().map_or(&*client, |(_, draft)| draft);
        let mut field = None;
        let mut logo_draw = None;
        let mut title_icon_draw = None;
        let mut info_icon = None;
        // Paints from this index on belong to a window above the page.
        let mut overlay_from = None;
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
                let widgets = &mut widgets;
                const GOLD: [u8; 4] = [196, 181, 80, 255];
                const GRAY: [u8; 4] = [216, 216, 216, 255];
                const MUTED: [u8; 4] = [160, 170, 149, 255];
                match self.page {
                    PAGE_MULTIPLAYER => {
                        let name_hot = self.option_field == "name" && self.input.focus == Some(FIELD);
                        options::caption(
                            widgets,
                            rect(content.x + 40.0, content.y + 28.0, 150.0, 24.0),
                            "Player name",
                            if name_hot { GOLD } else { GRAY },
                        );
                        let name_entry = rect(content.x + 40.0, content.y + 52.0, 196.0, 24.0);
                        if self.option_field == "name" && self.advanced.is_none() {
                            field = Some(name_entry);
                        } else {
                            widgets.text_entry(NAME, name_entry, "");
                            widgets.label(
                                rect(name_entry.x + 5.0, name_entry.y, name_entry.w - 10.0, name_entry.h),
                                settings.get("name"),
                                Role::Normal,
                            );
                        }
                        options::caption(
                            widgets,
                            rect(content.x + 40.0, content.y + 94.0, 200.0, 24.0),
                            "Spraypaint image",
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
                            logo_draw = Some(Draw {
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
                            spray_color_label(color),
                            self.option_combo == Some(LOGO_COLOR),
                        );
                for (i, line) in [
                    "Changes to your spraypaint",
                    "image take effect when you",
                    "join a server.",
                ]
                .into_iter()
                .enumerate()
                {
                    options::caption(
                        widgets,
                        rect(content.x + 40.0, content.y + 186.0 + i as f32 * 17.0, 230.0, 17.0),
                        line,
                        MUTED,
                    );
                }
                        options::caption(
                            widgets,
                            rect(content.x + 282.0, content.y + 94.0, 200.0, 24.0),
                            "Crosshair appearance",
                            GRAY,
                        );
                        let xh_preview = rect(content.x + 282.0, content.y + 120.0, 64.0, 64.0);
                        crosshair_preview(
                            widgets,
                            xh_preview,
                            settings.get("crosshair_size"),
                            settings.get("crosshair_color"),
                            settings.get("cl_crosshair_translucent") == "1",
                        );
                        let xh_size = rect(content.x + 354.0, content.y + 120.0, 108.0, 24.0);
                        let xh_color = rect(content.x + 354.0, content.y + 160.0, 108.0, 24.0);
                        widgets.combo_box(
                            CROSSHAIR_SIZE,
                            xh_size,
                            crosshair_size_label(settings.get("crosshair_size")),
                            self.option_combo == Some(CROSSHAIR_SIZE),
                        );
                        widgets.combo_box(
                            CROSSHAIR_COLOR,
                            xh_color,
                            crosshair_color_label(settings.get("crosshair_color")),
                            self.option_combo == Some(CROSSHAIR_COLOR),
                        );
                        widgets.check_tick(
                            CROSSHAIR_TRANS,
                            rect(content.x + 284.0, content.y + 188.0, 150.0, 22.0),
                            "Translucent",
                            settings.get("cl_crosshair_translucent") == "1",
                        );
                        widgets.button(
                            ADVANCED,
                            rect(content.x + 40.0, content.y + 260.0, 120.0, 24.0),
                            "Advanced...",
                            false,
                            "",
                        );
                        // Open spray / crosshair menus last so they draw on top.
                        if let Some(combo) = self.option_combo {
                            let (field_r, items, selected): (Rect, Vec<&str>, usize) = match combo {
                                LOGO => {
                                    let items: Vec<&str> =
                                        self.logos.iter().map(|(n, _)| n.as_str()).collect();
                                    let selected = items.iter().position(|n| *n == name).unwrap_or(0);
                                    (spray_list, items, selected)
                                }
                                LOGO_COLOR => {
                                    let selected = SPRAY_COLORS
                                        .iter()
                                        .position(|c| c.eq_ignore_ascii_case(color))
                                        .unwrap_or(0);
                                    (spray_color, SPRAY_COLORS.to_vec(), selected)
                                }
                                CROSSHAIR_SIZE => {
                                    let cur = settings.get("crosshair_size");
                                    let selected = CROSSHAIR_SIZES
                                        .iter()
                                        .position(|v| *v == cur)
                                        .unwrap_or(1);
                                    (xh_size, CROSSHAIR_SIZE_LABELS.to_vec(), selected)
                                }
                                CROSSHAIR_COLOR => {
                                    let cur = settings.get("crosshair_color");
                                    let selected = CROSSHAIR_COLORS
                                        .iter()
                                        .position(|v| *v == cur)
                                        .unwrap_or(0);
                                    (xh_color, CROSSHAIR_COLOR_LABELS.to_vec(), selected)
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
                        let search = at(17.0, 66.0, bounds.w - 32.0);
                        if self.option_field == SEARCH && !self.keyboard_defaults && self.binding.is_none() {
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
                            rect(bounds.x + 17.0, bounds.y + 96.0, bounds.w - 32.0, bounds.h - 194.0),
                            KeyTable {
                                data: settings,
                                actions: &self.key_rows,
                                rows: &rows,
                                scroll: self.scroll,
                                selected: self.selected_key,
                                chord,
                            },
                            &mut self.chips,
                        );
                        self.scroll = self.scroll.min(self.max_scroll);
                        options::caption_small(
                            widgets,
                            at(17.0, bounds.h - 97.0, bounds.w - 32.0),
                            self.bind_note.as_deref().unwrap_or(
                                "Right-click removes a key. Hold one and press another for a combo.",
                            ),
                            if self.bind_note.is_some() { GOLD } else { MUTED },
                        );
                        let y = bounds.h - 71.0;
                        widgets.button(DEFAULTS, at(17.0, y, 105.0), "Use Defaults", false, "");
                        for (id, x, label, enabled) in [
                            (ADD_KEY_BUTTON, 285.0, "Add key", command.is_some()),
                            (EDIT_KEY, 192.0, "Change", chord.is_some()),
                            (CLEAR_KEY, 99.0, "Remove", chord.is_some()),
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
                                rect(content.x + 200.0, top, 280.0, 22.0),
                                spec.2,
                                MUTED,
                            );
                            draw_control(
                                widgets,
                                CONTROLS + i,
                                rect(content.x + 36.0, top, 160.0, 22.0),
                                spec,
                                settings,
                                false,
                            );
                        }
                        if let Some((i, spec)) = mouse_rows()
                            .iter()
                            .enumerate()
                            .find(|(_, s)| matches!(s.3, Control::Range(..)))
                        {
                            options::caption(
                                widgets,
                                rect(content.x + 40.0, content.y + 196.0, 164.0, 24.0),
                                "Mouse sensitivity",
                                GRAY,
                            );
                            let track = rect(content.x + 40.0, content.y + 222.0, 272.0, 24.0);
                            let Control::Range(min, max, _) = spec.3 else {
                                unreachable!()
                            };
                            let fraction = (settings.number(spec.0) - min) / (max - min);
                            widgets.slider(CONTROLS + i, track, fraction, "Mouse sensitivity");
                            for t in 0..=10 {
                                let x = track.x + 6.0 + (track.w - 12.0) * t as f32 / 10.0;
                                widgets.fill(rect(x, track.y + track.h - 2.0, 1.0, 4.0), MUTED);
                            }
                            options::caption_small(
                                widgets,
                                rect(track.x, track.y + 26.0, 40.0, 18.0),
                                "0.20",
                                MUTED,
                            );
                            options::caption_small(
                                widgets,
                                rect(track.x + track.w - 40.0, track.y + 26.0, 48.0, 18.0),
                                "20.00",
                                MUTED,
                            );
                            let value = rect(content.x + 320.0, content.y + 222.0, 48.0, 24.0);
                            if self.option_field == "sensitivity" {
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
                        for (i, spec) in audio_rows().iter().enumerate() {
                            match spec.3 {
                                Control::Range(min, max, _) => {
                                    let n = audio_rows()
                                        .iter()
                                        .take(i)
                                        .filter(|r| matches!(r.3, Control::Range(..)))
                                        .count();
                                    let top = content.y + 28.0 + n as f32 * 64.0;
                                    options::caption(
                                        widgets,
                                        rect(content.x + 28.0, top, 280.0, 22.0),
                                        spec.1,
                                        GRAY,
                                    );
                                    let track = rect(content.x + 28.0, top + 24.0, 240.0, 24.0);
                                    let fraction = (settings.number(spec.0) - min) / (max - min);
                                    widgets.slider(CONTROLS + i, track, fraction, spec.1);
                                    for t in 0..=10 {
                                        let x = track.x + 6.0 + (track.w - 12.0) * t as f32 / 10.0;
                                        widgets.fill(rect(x, track.y + track.h, 1.0, 4.0), MUTED);
                                    }
                                }
                                Control::Choice(_) => {
                                    options::caption(
                                        widgets,
                                        rect(content.x + 300.0, content.y + 28.0, 160.0, 22.0),
                                        spec.1,
                                        GRAY,
                                    );
                                    let box_r = rect(content.x + 300.0, content.y + 52.0, 160.0, 24.0);
                                    widgets.combo_box(
                                        CONTROLS + i,
                                        box_r,
                                        hisound_label(settings.get("hisound")),
                                        self.option_combo == Some(CONTROLS + i),
                                    );
                                    if self.option_combo == Some(CONTROLS + i) {
                                        let items = ["High", "Low"];
                                        let selected = usize::from(settings.get("hisound") != "1");
                                        self.max_scroll = paint_combo_menu(
                                            widgets,
                                            box_r,
                                            &items,
                                            selected,
                                            0,
                                            2,
                                            self.armed_option.or(Some(selected)),
                                            COMBO_ITEMS,
                                        );
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    PAGE_VIDEO => {
                        let at = |x: f32, y: f32, w: f32, h: f32| rect(content.x + x, content.y + y, w, h);
                        const DISABLED: [u8; 4] = [117, 128, 111, 255];
                        options::caption(widgets, at(40.0, 26.0, 160.0, 22.0), "Renderer", DISABLED);
                        widgets.combo_box_enabled(CONTROLS, at(40.0, 51.0, 160.0, 24.0), "wgpu", false, false);
                        options::caption(widgets, at(40.0, 78.0, 160.0, 22.0), "Resolution", GRAY);
                        let reso = at(40.0, 103.0, 160.0, 24.0);
                        let reso_label = self
                            .video_modes
                            .iter()
                            .find(|(_, v)| v == settings.get("vid_resolution"))
                            .map(|(l, _)| l.as_str())
                            .unwrap_or_else(|| settings.get("vid_resolution"));
                        widgets.combo_box(CONTROLS + 1, reso, reso_label, self.option_combo == Some(CONTROLS + 1));
                        options::caption(widgets, at(40.0, 132.0, 160.0, 22.0), "Display Mode", GRAY);
                        let aspect = at(40.0, 158.0, 160.0, 24.0);
                        widgets.combo_box(
                            CONTROLS + 2,
                            aspect,
                            aspect_label(settings.get("vid_aspect")),
                            self.option_combo == Some(CONTROLS + 2),
                        );

                        // Right column: indices match VIDEO rows 3..7.
                        for (idx, y, label, enabled) in [
                            (3, 50.0, "Run in a window", true),
                            (4, 76.0, "Wait for vertical sync", true),
                            (5, 102.0, "Enable HD models if available", false),
                            (6, 126.0, "Allow custom addon content", false),
                        ] {
                            let checked = settings.get(video_rows()[idx].0) == "1";
                            draw_check(widgets, CONTROLS + idx, at(244.0, y, 254.0, 22.0), label, checked, enabled);
                        }
                        // Two-line label with the box centred between the lines.
                        let low = settings.get(video_rows()[7].0) == "0";
                        draw_check(widgets, CONTROLS + 7, at(244.0, 160.0, 254.0, 22.0), "", low, true);
                        let color = if low { GOLD } else { GRAY };
                        options::caption(widgets, at(268.0, 151.0, 232.0, 17.0), "Low video quality.", color);
                        options::caption(widgets, at(268.0, 168.0, 232.0, 17.0), "Helps with slower video cards", color);

                        for (idx, x, ends) in [(8, 40.0, ("Dark", "Light")), (9, 248.0, ("Low", "High"))] {
                            let spec = &video_rows()[idx];
                            let Control::Range(min, max, _) = spec.3 else {
                                continue;
                            };
                            options::caption(widgets, at(x, 203.0, 160.0, 22.0), spec.1, GRAY);
                            let track = at(x, 226.0, 160.0, 18.0);
                            let fraction = (settings.number(spec.0) - min) / (max - min);
                            widgets.slider(CONTROLS + idx, track, fraction, spec.1);
                            options::caption_small(widgets, at(x, 246.0, 40.0, 14.0), ends.0, MUTED);
                            options::caption_small(widgets, at(x + 132.0, 246.0, 40.0, 14.0), ends.1, MUTED);
                        }
                        for (i, line) in [
                            "Note: brightness and gamma changes apply",
                            "the next time a map loads.",
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            options::caption(widgets, at(40.0, 266.0 + i as f32 * 17.0, 440.0, 17.0), line, MUTED);
                        }

                        if self.option_combo == Some(CONTROLS + 1) {
                            let items: Vec<&str> = self.video_modes.iter().map(|(l, _)| l.as_str()).collect();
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
                            let items = ["Normal", "Widescreen"];
                            let selected = usize::from(settings.get("vid_aspect") == "16:9");
                            let _ = paint_combo_menu(
                                widgets,
                                aspect,
                                &items,
                                selected,
                                0,
                                2,
                                self.armed_option.or(Some(selected)),
                                COMBO_ITEMS,
                            );
                        }
                    }
                    PAGE_VOICE => {
                        draw_check(
                            widgets,
                            CONTROLS,
                            rect(content.x + 28.0, content.y + 24.0, 280.0, 22.0),
                            "Enable voice in this game",
                            settings.get("voice_enable") == "1",
                            true,
                        );
                        for (n, idx) in [1usize, 2].into_iter().enumerate() {
                            let spec = &voice_rows()[idx];
                            let Control::Range(min, max, _) = spec.3 else {
                                continue;
                            };
                            let x = content.x + 28.0 + n as f32 * 230.0;
                            let label_color = if spec.4 { GRAY } else { [117, 128, 111, 255] };
                            options::caption(
                                widgets,
                                rect(x, content.y + 60.0, 200.0, 20.0),
                                spec.1,
                                label_color,
                            );
                            let track = rect(x, content.y + 84.0, 200.0, 24.0);
                            let fraction = (settings.number(spec.0) - min) / (max - min);
                            draw_slider(widgets, CONTROLS + idx, track, fraction, spec.1, spec.4);
                            for t in 0..=10 {
                                let tx = track.x + 6.0 + (track.w - 12.0) * t as f32 / 10.0;
                                widgets.fill(rect(tx, track.y + track.h, 1.0, 4.0), MUTED);
                            }
                        }
                        let meter = rect(content.x + 28.0, content.y + 140.0, 300.0, 20.0);
                        widgets.inset(meter);
                        // No live capture — leave the meter empty (honest).
                        let _ = self.mic_testing;
                        widgets.button_enabled(
                            MIC_TEST,
                            rect(content.x + 28.0, content.y + 172.0, 160.0, 24.0),
                            "Test Microphone",
                            false,
                            "",
                            false,
                            false,
                        );
                        let boost = &voice_rows()[3];
                        draw_check(
                            widgets,
                            CONTROLS + 3,
                            rect(content.x + 28.0, content.y + 210.0, 280.0, 22.0),
                            boost.1,
                            settings.get(boost.0) == "1",
                            boost.4,
                        );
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
                            bounds.x + bounds.w - 245.0 + (2 - i) as f32 * 80.0,
                            footer_y,
                            72.0,
                            24.0,
                        ),
                        label,
                        false,
                        "",
                        enabled,
                        id == OK,
                    );
                }

                if self.advanced.is_some() || self.keyboard_defaults {
                    overlay_from = Some(widgets.paints.len());
                }
                // Only the modal confirmation dims the dialog, as in the original.
                if self.keyboard_defaults {
                    widgets.fill(
                        rect(bounds.x, bounds.y, bounds.w, bounds.h),
                        [0, 0, 0, 85],
                    );
                }
                if let Some(advanced) = &mut self.advanced {
                    let combo = self.option_combo;
                    let scroll = self.scroll;
                    let armed = self.armed_option;
                    info_icon = advanced.paint(widgets, bounds, settings, combo, scroll, armed);
                }
                if self.keyboard_defaults {
                    let r = rect(
                        (bounds.x + (bounds.w - 400.0) * 0.5 + self.keyboard_defaults_offset[0]).floor(),
                        (bounds.y + (bounds.h - 116.0) * 0.5 + self.keyboard_defaults_offset[1]).floor(),
                        400.0,
                        116.0,
                    );
                    widgets.hit(KB_DEFAULTS_BODY, r, false, "");
                    let (_, icon) = widgets.frame_ex(
                        r,
                        "Keyboard settings",
                        (KB_DEFAULTS_DRAG, None, None),
                        1.0,
                        true,
                    );
                    info_icon = icon;
                    question(
                        widgets,
                        r,
                        &[("Reset all actions to use their default keys?", WHITE_TEXT)],
                        &[(KB_DEFAULTS_OK, "OK", 66.0), (KB_DEFAULTS_CANCEL, "Cancel", 66.0)],
                    );
                }
            }
            Kind::Servers => {
                if self.filters.open && self.add_server.is_none() && self.masters.is_none() {
                    self.filters.map = self.field.text().to_owned();
                }
                if let Some(error) = self.browser.last_error.take() {
                    self.error = Some(error);
                }
                // Measured from the retail 1271x679 Servers dialog.
                let sheet = rect(bounds.x + 8.0, bounds.y + 44.0, bounds.w - 16.0, bounds.h - 78.0);
                widgets.property_sheet_tabs(
                    sheet,
                    TABS,
                    SERVER_TABS,
                    self.page.min(SERVER_TABS.len() - 1),
                    &[75.0, 85.0, 72.0, 83.0, 72.0, 72.0],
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
                            matches!(
                                self.page,
                                SERVER_PAGE_FAVORITES | SERVER_PAGE_HISTORY
                            ) && self.filters.map.is_empty()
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
                self.max_scroll = total.saturating_sub(visible);
                self.scroll = self.scroll.min(self.max_scroll);
                self.rows = addresses
                    .into_iter()
                    .skip(self.scroll)
                    .take(visible)
                    .collect();
                self.header = rect(list.x + 1.0, list.y + 1.0, list.w - 19.0, 18.0);
                server_list(
                    &mut widgets,
                    list,
                    &self.columns,
                    &self.rows,
                    total,
                    &self.browser,
                    self.selected,
                    self.game_info.is_none() && self.masters.is_none() && self.add_server.is_none(),
                    ListView {
                        row_ids: ROWS,
                        interactive: true,
                        marked: None,
                    },
                );
                let refreshing = self.browser.refreshing();
                let muted = [160, 170, 149, 255];
                if total == 0 && !refreshing {
                    let message = match self.page {
                        SERVER_PAGE_INTERNET => "No internet games responded to the query.",
                        SERVER_PAGE_FAVORITES => "No favorite servers have been added.",
                        SERVER_PAGE_HISTORY => "No servers have been recently connected to.",
                        SERVER_PAGE_SPECTATE => "No spectate games responded to the query.",
                        SERVER_PAGE_LAN => "No LAN servers found.",
                        SERVER_PAGE_FRIENDS => "No friends games responded to the query.",
                        _ => "No servers found.",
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
                let change_w = button_width("Change filters");
                let change = rect(bounds.x + 16.0, y, change_w, 24.0);
                widgets.button_enabled(
                    FILTERS,
                    change,
                    if self.filters.open { "" } else { "Change filters" },
                    false,
                    "",
                    true,
                    false,
                );
                if self.filters.open {
                    widgets.caption(
                        rect(change.x + 6.0, y, change_w - 8.0, 24.0),
                        "Change filters",
                        CREATE_GOLD,
                    );
                }

                let selected = self.selected.is_some();
                let has_servers = !self.browser.servers.is_empty();
                let refresh = if refreshing { "Stop refresh" } else { "Refresh" };
                let right_buttons: Vec<(usize, &str, bool)> = match self.page {
                    SERVER_PAGE_INTERNET => vec![
                        (QUICK, "Quick refresh", has_servers && !refreshing),
                        (
                            REFRESH,
                            if refreshing { refresh } else { "Refresh all" },
                            true,
                        ),
                        (OK, "Connect", selected),
                    ],
                    SERVER_PAGE_FAVORITES => vec![
                        (FAVOURITE, "Add Current Server", false),
                        (ADD, "Add a Server", true),
                        (REFRESH, refresh, true),
                        (OK, "Connect", selected),
                    ],
                    SERVER_PAGE_HISTORY => vec![
                        (ADD, "Add a Server", true),
                        (REFRESH, refresh, true),
                        (OK, "Connect", selected),
                    ],
                    SERVER_PAGE_LAN => vec![(REFRESH, refresh, true), (OK, "Connect", selected)],
                    _ => vec![(OK, "Connect", selected)],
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
                let master_w = button_width("Master servers");
                let master = rect(change.x + change_w + 6.0, y, master_w, 24.0);
                widgets.button_enabled(
                    masters::OPEN,
                    master,
                    "Master servers",
                    false,
                    "",
                    true,
                    false,
                );
                let summary_x = master.x + master_w + 4.0;
                widgets.caption(
                    rect(summary_x, y, (x - summary_x).max(0.0), 24.0),
                    &self.filters.summary(),
                    muted,
                );
                if refreshing {
                    widgets.caption(
                        rect(bounds.x + 11.0, bounds.y + bounds.h - 27.0, 400.0, 20.0),
                        "Refreshing server list...",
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
                    label(&mut widgets, 64.0, 0.0, "Game");
                    label(&mut widgets, 64.0, 1.0, "Map");
                    label(&mut widgets, 314.0, 0.0, "Latency");
                    label(&mut widgets, 314.0, 1.0, "Anti-cheat");
                    widgets.combo_box_enabled(
                        COMBO,
                        rect(bounds.x + 68.0, top, 164.0, 24.0),
                        "Counter-Strike",
                        false,
                        false,
                    );
                    field = Some(rect(bounds.x + 68.0, top + 30.0, 164.0, 24.0));
                    // <All> leaves the closed field blank, as retail does.
                    let latency = rect(bounds.x + 319.0, top, 112.0, 24.0);
                    let anticheat = rect(bounds.x + 319.0, top + 30.0, 112.0, 24.0);
                    for (id, r, options, chosen, open) in [
                        (LATENCY_COMBO, latency, LATENCY_OPTIONS, self.filters.latency, 1),
                        (ANTICHEAT_COMBO, anticheat, ANTICHEAT_OPTIONS, self.filters.anticheat, 2),
                    ] {
                        let value = if chosen == 0 { "" } else { options[chosen] };
                        widgets.combo_box(id, r, value, self.filter_combo == open);
                    }
                    for (index, (id, label, checked)) in [
                        (CHECK_FULL, "Server not full", self.filters.not_full),
                        (CHECK_USERS, "Has users playing", self.filters.has_users),
                        (CHECK_PASS, "Is not password protected", self.filters.no_password),
                        (CHECK_STEAM, "Has associated Steam account", self.filters.steam_account),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        widgets.check_tick(
                            id,
                            rect(bounds.x + 447.0, top - 4.0 + index as f32 * 24.0, 270.0, 24.0),
                            label,
                            checked,
                        );
                    }
                    // Drawn last so an open list covers the footer.
                    let open = match self.filter_combo {
                        1 => Some((latency, LATENCY_OPTIONS)),
                        2 => Some((anticheat, ANTICHEAT_OPTIONS)),
                        _ => None,
                    };
                    if let Some((r, options)) = open {
                        let menu = rect(r.x, r.y + r.h + 1.0, r.w, options.len() as f32 * 22.0 + 2.0);
                        widgets.menu(menu);
                        for (index, option) in options.iter().enumerate() {
                            let id = CHOICES + index;
                            let hot = widgets.input.hover == Some(id)
                                || widgets.input.focus == Some(id);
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
                    let h = SERVER_COLUMNS as f32 * 22.0 + 2.0;
                    let servers = format!("Servers ({total})");
                    // Retail's width, grown so a long server count still fits.
                    let w = 116.0 + servers.len().saturating_sub(11) as f32 * 9.0;
                    let menu = rect(
                        (x + 9.0).min(size[0] / self.scale - w),
                        (y - 3.0).min(size[1] / self.scale - h),
                        w,
                        h,
                    );
                    widgets.menu(menu);
                    for (column, name) in COLUMN_NAMES.iter().enumerate() {
                        let name = if column == NAME_COLUMN && total > 0 {
                            &servers
                        } else {
                            *name
                        };
                        let id = COLUMN_ITEMS + column;
                        let row = rect(
                            menu.x + 1.0,
                            menu.y + column as f32 * 22.0,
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
                }
                if let Some(state) = &mut self.add_server {
                    if self.filters.open {
                        filter_map_stand_in(&mut widgets, bounds, &self.filters.map);
                    }
                    let (r, icon) =
                        state.paint(&mut widgets, bounds, self.field.text(), &settings.favourites);
                    info_icon = icon;
                    widgets.fill(r, [62, 70, 55, 255]);
                    widgets.bevel(r, "textentryborder", true);
                    if self.game_info.is_none() && self.server_menu.is_none() {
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
                        "Remove server from favorites"
                    } else {
                        "Add server to favorites"
                    };
                    let labels = [
                        "Connect to server",
                        "View server info",
                        "Refresh server",
                        favourite,
                    ];
                    let w = if removes {
                        224.0
                    } else {
                        186.0
                    };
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
                if let Some(info) = &mut self.game_info {
                    info_icon = info.paint(&mut widgets, bounds);
                }
                if let Some(state) = &mut self.masters {
                    // The one text entry moves to this window; keep the Map box drawn.
                    if self.filters.open {
                        filter_map_stand_in(&mut widgets, bounds, &self.filters.map);
                    }
                    let (r, icon) = state.paint(&mut widgets, bounds, &master_list(settings));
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
                    CREATE_TABS,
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
                    let selector = rect(selector.x, selector.y, selector.w + extra, selector.h);
                    widgets.caption(caption, "Map", CREATE_GOLD);
                    widgets.combo_box(MAP, selector, self.create_map_label(), self.combo);
                    let divider = self.create_layout.bounds(
                        "Divider1",
                        content,
                        rect(content.x + 28.0, content.y + 70.0, 280.0, 2.0),
                    );
                    let divider = rect(
                        divider.x,
                        divider.y,
                        (divider.w + extra)
                            .min((content.x + content.w - 8.0 - divider.x).max(0.0)),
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
                                RANDOM_MAP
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
                    &[(OK, "Start", true), (CANCEL, "Cancel", true)],
                    // Start is the default button while the map field has focus.
                    (self.input.focus == Some(MAP)).then_some(OK),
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
                    None,
                );
            }
            Kind::Players => {
                let list = rect(body.x + 8.0, body.y + 8.0, body.w - 16.0, body.h - 44.0);
                widgets.inset(list);
                let row = 20.0;
                widgets.label(
                    rect(list.x + 8.0, list.y + 4.0, 150.0, row),
                    "Name",
                    Role::Title,
                );
                widgets.label(
                    rect(list.x + 160.0, list.y + 4.0, 72.0, row),
                    "Team",
                    Role::Title,
                );
                widgets.label(
                    rect(list.x + 240.0, list.y + 4.0, 36.0, row),
                    "K",
                    Role::Title,
                );
                widgets.label(
                    rect(list.x + 280.0, list.y + 4.0, 36.0, row),
                    "D",
                    Role::Title,
                );
                widgets.label(
                    rect(list.x + 324.0, list.y + 4.0, 64.0, row),
                    "Voice",
                    Role::Title,
                );
                if self.players.is_empty() {
                    widgets.label(
                        rect(list.x + 8.0, list.y + 28.0, list.w - 16.0, row),
                        "No players to display.",
                        Role::Normal,
                    );
                } else {
                    let visible = ((list.h - 36.0) / row).max(1.0) as usize;
                    for (index, (_id, name, team, frags, deaths, muted)) in
                        self.players.iter().enumerate().take(visible)
                    {
                        let y = list.y + 28.0 + index as f32 * row;
                        let label_name = if *muted {
                            format!("[M] {name}")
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
                        let label = if *muted { "Unmute" } else { "Mute" };
                        widgets.button(
                            ROWS + index,
                            rect(list.x + 324.0, y + 1.0, 72.0, row - 2.0),
                            label,
                            *muted,
                            "",
                        );
                    }
                }
                footer(
                    &mut widgets,
                    rect(body.x, body.y + body.h - 28.0, body.w, 28.0),
                    &[(CANCEL, "Close", true)],
                    None,
                );
            }
            Kind::Quit => question(
                &mut widgets,
                bounds,
                &[("Do you wish to stop playing now?", WHITE_TEXT)],
                &[(OK, "Quit game", 95.0), (CANCEL, "Cancel", 66.0)],
            ),
        }
        drop(client);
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
                let (_, icon) = widgets.frame_ex(window, "Set key", (DRAG, None, None), fade, true);
                info_icon = icon;
                let (action, keys) = self.binding.as_ref().map_or_else(Default::default, |capture| {
                    let action = self
                        .key_rows
                        .iter()
                        .find(|(command, _)| *command == capture.command)
                        .map_or_else(|| capture.command.clone(), |(_, label)| label.clone());
                    (action, capture.keys.join("+"))
                });
                let ask = format!("Press a key or combination for {action}.");
                let (hint, color) = if keys.is_empty() {
                    ("Release to confirm, Esc to cancel.".into(), [160, 170, 149, 255])
                } else {
                    (binds::label(&keys), CREATE_GOLD)
                };
                question(
                    &mut widgets,
                    window,
                    &[(&ask, WHITE_TEXT), (&hint, color)],
                    &[(CANCEL, "Cancel", 66.0)],
                );
            }
            widgets
                .targets
                .retain(|target| !matches!(target.id, DRAG | RESIZE));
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
        // Drawn after the entry so its background does not cover the hint.
        if matches!(kind, Kind::Options)
            && self.page == PAGE_KEYBOARD
            && self.search.is_empty()
            && self.input.focus != Some(FIELD)
            && let Some(r) = field
        {
            widgets.caption(
                rect(r.x + 6.0, r.y, r.w - 12.0, r.h),
                "Search action or key",
                [160, 170, 149, 255],
            );
        }
        // Window controls and scroll bars stay reachable by pointer. Tab walks
        // tabs, page controls, then the dialog's action buttons.
        for target in &mut widgets.targets {
            match target.id {
                CLOSE | SCROLL | SCROLL_UP | SCROLL_DOWN | HEADERS..=HEADER_LAST => {
                    target.tab = 0
                }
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
                .filter(|_| matches!(kind, Kind::Options))
                .map_or(body.y + body.h - 28.0, |r| r.y + r.h + 1.0);
            let (x, w) = if let Some(field) = field.filter(|_| matches!(kind, Kind::Options)) {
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
        let small = self.font(Role::Small);
        let symbol = self.font(Role::Symbol);
        if let (Some(slot), Some(icon)) = (title_icon_slot, &self.title_icon) {
            title_icon_draw = Some(Draw {
                clip: slot.intersect(screen),
                paint: Paint::Image(slot, "resource/icon_steam".into(), icon.clone()),
            });
        }
        let split = overlay_from.unwrap_or(paints.len());
        let mut paints = paints.into_iter();
        let page: Vec<_> = paints.by_ref().take(split).collect();
        let convert = |out: &mut Vec<Draw>, paint: WidgetPaint| {
            match paint {
                WidgetPaint::Fill(bounds, color) => solid(out, screen, bounds, color),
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
        out.extend(title_icon_draw);
        for paint in paints {
            convert(out, paint);
        }
        if let (Some(slot), Some(icon)) = (info_icon, &self.title_icon) {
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
            rect(window.x + 8.0, window.y + 42.0 + i as f32 * 20.0, window.w - 16.0, 22.0),
            line.into(),
            color,
            Align::Center,
            Role::Normal,
        ));
    }
    let gap = 18.0;
    let total: f32 = buttons.iter().map(|&(_, _, width)| width + gap).sum::<f32>() - gap;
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
    widgets.caption(rect(r.x + 5.0, r.y, r.w - 10.0, r.h), map, [216, 222, 211, 255]);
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
        _ => a.cmp(b),
    }
    .then_with(|| a.cmp(b))
}

const SERVER_ROW: f32 = 16.0;
const LOCK_ICON: &[&str] = &[
    "..####..",
    ".#....#.",
    ".#....#.",
    "########",
    "########",
    "########",
    "########",
    "########",
];
const BOT_ICON: &[&str] = &[
    ".########.",
    "###...####",
    "###.##.###",
    "###...####",
    "###.##.###",
    "###...####",
    ".########.",
];
const SHIELD_ICON: &[&str] = &[
    "##.###.##",
    "#########",
    "#########",
    ".#######.",
    ".#######.",
    "..#####..",
    "...###...",
];

fn paint_icon(ui: &mut Widgets<'_>, x: f32, y: f32, rows: &[&str]) {
    for (dy, row) in rows.iter().enumerate() {
        for (dx, pixel) in row.bytes().enumerate() {
            if pixel == b'#' {
                ui.fill(rect(x + dx as f32, y + dy as f32, 1.0, 1.0), [216, 222, 211, 255]);
            }
        }
    }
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

/// Column header cells and the visible rows of the server list.
fn server_list(
    ui: &mut Widgets<'_>,
    area: Rect,
    layout: &Columns,
    rows: &[SocketAddr],
    total: usize,
    browser: &Browser,
    selected: Option<SocketAddr>,
    active: bool,
    view: ListView<'_>,
) {
    ui.list_panel(area);
    let header = rect(area.x + 1.0, area.y + 1.0, area.w - 19.0, 18.0);
    let widths = layout.layout(header.w);
    let count = if total > 0 {
        format!("Servers ({total})")
    } else {
        "Servers".into()
    };
    let titles = [
        "",
        "",
        "",
        "Players",
        &count,
        "Game",
        "Map",
        "Latency",
        "IP Address",
    ];
    let mut columns = [0.0; SERVER_COLUMNS];
    let mut x = header.x;
    let mut shift = [0.0; SERVER_COLUMNS];
    for (index, (title, width)) in titles.into_iter().zip(widths).enumerate() {
        columns[index] = x;
        if layout.hidden[index] {
            continue;
        }
        let cell = rect(x, header.y, width, header.h);
        if view.interactive {
            ui.hit(HEADERS + index, cell, true, "");
        }
        // Pressed like any button: sunken bevel, contents 2px to the right.
        let held = ui.input.pressed == Some(HEADERS + index)
            && ui.input.hover == Some(HEADERS + index);
        if held {
            shift[index] = 2.0;
        }
        ui.fill(cell, [76, 88, 68, 255]);
        let border = if held {
            "buttondepressedborder"
        } else {
            "buttonborder"
        };
        ui.bevel(cell, border, held);
        ui.paints.push(WidgetPaint::Text(
            rect(x + 5.0 + shift[index], header.y, (width - 6.0).max(0.0), header.h),
            title.into(),
            [255; 4],
            Align::Left,
            Role::Small,
        ));
        x += width;
    }
    if !layout.hidden[0] {
        paint_icon(ui, columns[0] + 4.0 + shift[0], header.y + 5.0, LOCK_ICON);
    }
    if !layout.hidden[1] {
        paint_icon(ui, columns[1] + 4.0 + shift[1], header.y + 5.0, BOT_ICON);
    }
    if !layout.hidden[2] {
        paint_icon(ui, columns[2] + 4.0 + shift[2], header.y + 5.0, SHIELD_ICON);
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
        let color = if chosen { [255; 4] } else { [216, 222, 211, 255] };
        let cell = |ui: &mut Widgets<'_>, column: usize, value: String| {
            if layout.hidden[column] {
                return;
            }
            ui.paints.push(WidgetPaint::Text(
                rect(
                    columns[column] + 6.0,
                    y + 1.0,
                    // A two-digit bot count spills into the shield column's margin.
                    (widths[column] - 7.0 + if column == 1 { 5.0 } else { 0.0 }).max(0.0),
                    SERVER_ROW,
                ),
                value,
                color,
                Align::Left,
                Role::Small,
            ));
        };
        let Some((info, ping)) = browser.servers.get(address) else {
            cell(ui, 4, address.to_string());
            continue;
        };
        if info.password && !layout.hidden[0] {
            paint_icon(ui, columns[0] + 4.0, y + 4.0, LOCK_ICON);
        }
        if info.bots > 0 {
            cell(ui, 1, info.bots.to_string());
        }
        if info.vac && !layout.hidden[2] {
            paint_icon(ui, columns[2] + 4.0, y + 5.0, SHIELD_ICON);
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
        let restored = super::Columns::parse(&columns.encode());
        assert!(restored.hidden[6] && restored.hidden[8]);
        assert_eq!(restored.layout(total).iter().sum::<f32>(), total);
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
        assert_eq!(filters.summary(), "Counter-Strike; is not full; is not empty;");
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
    fn header_edges_drag_and_the_header_menu_hides_columns() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let mut ui = Utility::new(&files, Client::default());
        // An empty tab keeps the test off the network.
        ui.client.borrow_mut().set("ui_server_tab", "Favorites").unwrap();
        ui.open(Kind::Servers);
        let size = [1920.0, 1080.0];
        let device_id = DeviceId::dummy();
        let move_to = |ui: &mut Utility, x: f32, y: f32| {
            ui.paint(size, 1.0, &mut Vec::new());
            let event = WindowEvent::CursorMoved {
                device_id,
                position: PhysicalPosition::new(
                    f64::from(x * ui.scale),
                    f64::from(y * ui.scale),
                ),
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
            let r = ui.targets.iter().find(|target| target.id == id).unwrap().clip;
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
        ui.close();
    }

    #[test]
    fn server_rows_connect_on_double_click_and_offer_a_menu() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let mut ui = Utility::new(&files, Client::default());
        let address = SocketAddr::from(([127, 0, 0, 1], 9));
        ui.client.borrow_mut().favourites.insert(address);
        ui.client.borrow_mut().set("ui_server_tab", "Favorites").unwrap();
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
    fn found_servers_are_listed_once_and_added_once() {
        let files =
            GameFiles::for_game_dir(Path::new("/nonexistent/rustclient-widget-test/cstrike"));
        let mut ui = Utility::new(&files, Client::default());
        ui.client.borrow_mut().set("ui_server_tab", "Favorites").unwrap();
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
        ui.client.borrow_mut().set("ui_server_tab", "Favorites").unwrap();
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
        click(&mut ui, OPTION_TABS + PAGE_VIDEO);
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
        click(&mut ui, OPTION_TABS + PAGE_KEYBOARD);
        click(&mut ui, EDIT_KEY);
        assert!(ui.binding_key());
        ui.bind("KeyJ");
        assert_eq!(client.borrow().binding("KeyJ"), None);
        click(&mut ui, OK);
        assert_eq!(client.borrow().get("crosshair_color"), "250 50 50");
        // Change replaces the first key (the stock Up arrow) in place.
        assert_eq!(client.borrow().binding("KeyJ"), Some("+forward"));
        assert_eq!(client.borrow().binding("ArrowUp"), None);

        // A combination: the last key pressed is the trigger.
        ui.open(Kind::Options);
        click(&mut ui, OPTION_TABS + PAGE_KEYBOARD);
        click(&mut ui, ADD_KEY_BUTTON);
        ui.capture_down("ControlLeft");
        ui.capture_down("KeyR");
        ui.capture_up("ControlLeft");
        assert!(!ui.binding_key());
        assert!(ui.bind_note.as_deref().unwrap().contains("is off while Left Ctrl"));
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
        ui.open(Kind::Servers);
        assert_eq!(ui.page, SERVER_PAGE_LAN);
        client
            .borrow_mut()
            .set("ui_server_tab", "Favorites")
            .unwrap();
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
}
