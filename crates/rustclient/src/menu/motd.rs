//! The message of the day: the retail window around a live web page.
//!
//! Without a Chromium based browser the text of the message is shown instead.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gui::{
    layout::{Align, Rect},
    scheme::Color,
    widgets::rect,
};
use webview::{Content, Handle, Key, Mode, Mouse, Navigation, PageEvent, WebView};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{Key as LogicalKey, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::window::CursorIcon;

use super::Action;
use crate::gui_renderer::{Draw, Face, Paint};
use crate::tga::Tga;

// Units of a 480 line screen, measured on the retail window.
const FRAME: [f32; 2] = [640.0, 468.0];
const RADIUS: f32 = 10.0;
const PAGE: [f32; 4] = [60.0, 108.0, 512.0, 256.0];
const OK: [f32; 4] = [60.0, 372.0, 136.0, 21.0];
/// The page texture has to fit the GUI atlas.
const MAX_PAGE_WIDTH: f32 = 1600.0;
/// Commands a page may send for each click or confirming key of the player.
const COMMANDS_PER_ACTION: u8 = 4;
/// How long after that action they may still arrive.
const COMMAND_WINDOW: Duration = Duration::from_secs(5);

/// The page's right-button menu: an entry's height and the least width.
const ENTRY: f32 = 29.0;
const MENU_WIDTH: f32 = 80.0;

const MENU: Color = [0, 0, 0, 240];
const DISABLED: Color = [140, 110, 60, 255];
const BACKGROUND: Color = [0, 0, 0, 196];
const ORANGE: Color = [255, 176, 0, 255];
const BORDER: Color = [255, 176, 0, 64];
const HOT: Color = [255, 176, 0, 40];
const SEPARATOR: Color = [180, 180, 180, 160];

/// What a page may ask to send to the server: only a few lines, and only just
/// after the player did something. A message of the day is written by a
/// stranger and must not act on its own.
#[derive(Default)]
struct Permit {
    left: u8,
    until: Option<Instant>,
}

impl Permit {
    fn grant(&mut self, now: Instant) {
        self.left = COMMANDS_PER_ACTION;
        self.until = Some(now + COMMAND_WINDOW);
    }

    fn take(&mut self, now: Instant) -> bool {
        let allowed = self.left > 0 && self.until.is_some_and(|until| now < until);
        if allowed {
            self.left -= 1;
        }
        allowed
    }
}

/// What the page's right-button menu offers, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    Go(Navigation),
    CopyUrl,
}

const ENTRIES: [Entry; 5] = [
    Entry::Go(Navigation::Back),
    Entry::Go(Navigation::Forward),
    Entry::Go(Navigation::Reload),
    Entry::Go(Navigation::Stop),
    Entry::CopyUrl,
];

/// Labels in the current language.
pub struct Labels {
    pub ok: String,
    pub empty: String,
    pub no_browser: String,
    pub turned_off: String,
    pub load_failed: String,
    /// Of the right-button menu, as `ENTRIES` lists them.
    pub menu: [String; 5],
}

pub struct Motd {
    title: String,
    body: String,
    pub labels: Labels,
    web: Handle,
    /// `window.rustclient.info`.
    info: Vec<(&'static str, String)>,
    /// `window.rustclient.game` as last given, and whether the view has it.
    game: Option<String>,
    game_sent: bool,
    face: Option<Face>,
    logo: Option<Arc<Tga>>,
    view: Option<WebView>,
    /// Set once the browser cannot be used.
    failed: bool,
    page: Option<Arc<Tga>>,
    page_area: Rect,
    ok_area: Rect,
    point: [f32; 2],
    ok_pressed: bool,
    page_held: bool,
    /// The last click was on the page, so Enter belongs to it.
    typing: bool,
    modifiers: ModifiersState,
    permit: Permit,
    /// Where the right button asked for the menu.
    context: Option<[f32; 2]>,
    /// Its entries, placed by the last paint.
    entries: [Rect; 5],
    clipboard: Option<arboard::Clipboard>,
    /// What the page asked for and the game has not done yet.
    asked: VecDeque<Action>,
}

impl Motd {
    pub fn new(
        title: &str,
        body: &str,
        labels: Labels,
        web: Handle,
        info: Vec<(&'static str, String)>,
        face: Option<Face>,
        logo: Option<Arc<Tga>>,
    ) -> Self {
        Self {
            title: title.to_owned(),
            body: body.trim().to_owned(),
            labels,
            web,
            info,
            game: None,
            game_sent: false,
            face,
            logo,
            view: None,
            failed: false,
            page: None,
            page_area: Rect::default(),
            ok_area: Rect::default(),
            point: [0.0; 2],
            ok_pressed: false,
            page_held: false,
            typing: false,
            modifiers: ModifiersState::default(),
            permit: Permit::default(),
            context: None,
            entries: [Rect::default(); 5],
            clipboard: None,
            asked: VecDeque::new(),
        }
    }

    /// Whether a browser still owes its first frame.
    pub fn loading(&self) -> bool {
        !self.failed && self.page.is_none()
    }

    pub fn paint(&mut self, screen: Rect, out: &mut Vec<Draw>) {
        let scale = (screen.h / 480.0).min(screen.w / FRAME[0]);
        let frame = rect(
            (screen.x + (screen.w - FRAME[0] * scale) * 0.5).round(),
            (screen.y + (screen.h - FRAME[1] * scale) * 0.5).round(),
            (FRAME[0] * scale).round(),
            (FRAME[1] * scale).round(),
        );
        let place = |[x, y, w, h]: [f32; 4]| {
            rect(
                (frame.x + x * scale).round(),
                (frame.y + y * scale).round(),
                (w * scale).round(),
                (h * scale).round(),
            )
        };
        let line = scale.round().max(1.0);
        self.page_area = place(PAGE);
        self.ok_area = place(OK);

        rounded(out, screen, frame, (RADIUS * scale).round(), BACKGROUND);
        if let Some(logo) = &self.logo {
            out.push(Draw {
                clip: screen,
                paint: Paint::Image(
                    place([10.0, 7.0, 40.0, 40.0]),
                    "motd:logo".into(),
                    logo.clone(),
                ),
            });
        }
        self.text(
            out,
            place([60.0, 18.0, 560.0, 30.0]),
            &self.title,
            20.0 * scale,
            Align::Left,
        );
        let mut separator = place([0.0, 55.0, 640.0, 0.0]);
        separator.h = line;
        solid(out, screen, separator, SEPARATOR);

        self.update_view(scale);
        if self.body.is_empty() {
            self.lines(out, scale, std::slice::from_ref(&self.labels.empty));
        } else if self.failed {
            let columns = (PAGE[2] / 6.0) as usize;
            let reason = if self.web.mode() == Mode::Off {
                &self.labels.turned_off
            } else {
                &self.labels.no_browser
            };
            let mut lines = vec![reason.clone(), String::new()];
            lines.extend(wrap(&plain_text(&self.body), columns));
            self.lines(out, scale, &lines);
        } else if let Some(page) = &self.page {
            out.push(Draw {
                clip: self.page_area,
                paint: Paint::Image(self.page_area, "motd:page".into(), page.clone()),
            });
        }

        let ok = self.ok_area;
        if contains(ok, self.point) {
            solid(out, screen, ok, HOT);
        }
        for side in [
            rect(ok.x, ok.y, ok.w, line),
            rect(ok.x, ok.y + ok.h - line, ok.w, line),
            rect(ok.x, ok.y + line, line, ok.h - line * 2.0),
            rect(ok.x + ok.w - line, ok.y + line, line, ok.h - line * 2.0),
        ] {
            solid(out, screen, side, BORDER);
        }
        self.text(out, ok, &self.labels.ok, 9.0 * scale, Align::Center);
        self.paint_context(screen, scale, out);
    }

    /// The menu opens down and right of the pointer, or the other way where
    /// the page has no room for it.
    fn paint_context(&mut self, screen: Rect, scale: f32, out: &mut Vec<Draw>) {
        let Some([x, y]) = self.context else {
            return;
        };
        let longest = self.labels.menu.iter().map(|label| label.chars().count());
        let width = (longest.max().unwrap_or(0) as f32 * 5.0 + 8.0).max(MENU_WIDTH);
        let width = (width * scale).round();
        let height = (ENTRY * scale).round();
        let total = height * ENTRIES.len() as f32;
        let area = self.page_area;
        let left = if x + width > area.x + area.w {
            x - width
        } else {
            x
        };
        let top = if y + total > area.y + area.h {
            y - total
        } else {
            y
        };
        let line = scale.round().max(1.0);
        solid(out, screen, rect(left, top, width, total), MENU);
        for side in [
            rect(left, top, width, line),
            rect(left, top + total - line, width, line),
            rect(left, top, line, total),
            rect(left + width - line, top, line, total),
        ] {
            solid(out, screen, side, BORDER);
        }
        let copyable = self.page_address().is_some();
        for (index, entry) in ENTRIES.into_iter().enumerate() {
            let at = rect(left, top + height * index as f32, width, height);
            self.entries[index] = at;
            let enabled = copyable || entry != Entry::CopyUrl;
            if enabled && contains(at, self.point) {
                solid(out, screen, at, HOT);
            }
            let label = rect(at.x + (3.0 * scale).round(), at.y, at.w, at.h);
            let color = if enabled { ORANGE } else { DISABLED };
            self.colored(
                out,
                label,
                &self.labels.menu[index],
                9.0 * scale,
                Align::Left,
                color,
            );
        }
    }

    /// The page's address, if it is one worth copying.
    fn page_address(&self) -> Option<String> {
        self.view
            .as_ref()
            .map(WebView::url)
            .filter(|url| webview::is_web_address(url))
    }

    /// A left or right press while the menu is up: takes the entry under the
    /// pointer and closes the menu, so the click reaches nothing behind it.
    fn pick(&mut self) {
        self.context = None;
        let Some(index) = self.entries.iter().position(|&at| contains(at, self.point)) else {
            return;
        };
        match ENTRIES[index] {
            Entry::Go(navigation) => {
                if let Some(view) = &self.view {
                    view.navigate(navigation);
                }
            }
            Entry::CopyUrl => {
                if let Some(url) = self.page_address() {
                    // Kept, as the text goes with the last handle on some
                    // desktops.
                    if self.clipboard.is_none() {
                        self.clipboard = arboard::Clipboard::new().ok();
                    }
                    if let Some(clipboard) = &mut self.clipboard
                        && let Err(error) = clipboard.set_text(url)
                    {
                        eprintln!("MOTD: {error}");
                    }
                }
            }
        }
    }

    /// Opens the page on the first paint, when its size is known, and takes the
    /// newest frame.
    fn update_view(&mut self, scale: f32) {
        if self.failed || self.body.is_empty() {
            return;
        }
        let width = (PAGE[2] * scale).clamp(64.0, MAX_PAGE_WIDTH).round();
        let size = [width as u32, (width * PAGE[3] / PAGE[2]).round() as u32];
        match &mut self.view {
            Some(view) => view.resize(size),
            None => {
                let info: Vec<_> = self
                    .info
                    .iter()
                    .map(|(key, value)| (*key, value.as_str()))
                    .collect();
                match self.web.open(content(&self.body), size, &info) {
                    Ok(view) => {
                        view.set_error_page(text_page(&self.labels.load_failed));
                        self.view = Some(view);
                        self.game_sent = false;
                    }
                    Err(error) => self.fail(&error),
                }
            }
        }
        let Some(view) = &self.view else {
            return;
        };
        if !self.game_sent
            && let Some(game) = &self.game
        {
            view.set_data(game.clone());
            self.game_sent = true;
        }
        if let Some(frame) = view.frame() {
            self.page = Some(Arc::new(Tga {
                width: frame.width,
                height: frame.height,
                rgba: frame.rgba,
            }));
        } else if let Some(error) = view.error() {
            self.fail(&error);
        }
    }

    fn fail(&mut self, error: &str) {
        eprintln!("MOTD: {error}");
        self.failed = true;
        self.view = None;
    }

    fn text(&self, out: &mut Vec<Draw>, bounds: Rect, value: &str, pixels: f32, align: Align) {
        self.colored(out, bounds, value, pixels, align, ORANGE);
    }

    fn colored(
        &self,
        out: &mut Vec<Draw>,
        bounds: Rect,
        value: &str,
        pixels: f32,
        align: Align,
        color: Color,
    ) {
        let Some(mut face) = self.face.clone() else {
            return;
        };
        face.pixels = pixels.round().max(11.0) as u16;
        out.push(Draw {
            clip: bounds,
            paint: Paint::Text(bounds, value.to_owned(), face, color, align, None, None),
        });
    }

    /// Plain lines in the page area.
    fn lines(&self, out: &mut Vec<Draw>, scale: f32, lines: &[String]) {
        let height = (13.0 * scale).round();
        let area = self.page_area;
        for (index, line) in lines.iter().enumerate() {
            let y = area.y + index as f32 * height;
            if y + height > area.y + area.h {
                break;
            }
            self.text(
                out,
                rect(area.x, y, area.w, height),
                line,
                10.0 * scale,
                Align::Left,
            );
        }
    }

    /// The page's cursor while the pointer is over it.
    pub fn cursor(&self) -> CursorIcon {
        self.view
            .as_ref()
            .filter(|_| contains(self.page_area, self.point))
            .and_then(|view| view.cursor().parse().ok())
            .unwrap_or_default()
    }

    /// The pointer in page pixels.
    fn page_point(&self, view: &WebView) -> (f32, f32) {
        let [width, height] = view.size();
        (
            (self.point[0] - self.page_area.x) * width as f32 / self.page_area.w.max(1.0),
            (self.point[1] - self.page_area.y) * height as f32 / self.page_area.h.max(1.0),
        )
    }

    fn send(&self, event: impl FnOnce(f32, f32) -> Mouse) {
        if let Some(view) = &self.view {
            let (x, y) = self.page_point(view);
            view.mouse(event(x, y));
        }
    }

    /// Escape always closes, so a page cannot keep the player in it. Enter
    /// presses OK until the player clicks into the page. All else is typed.
    fn keyboard(
        &mut self,
        code: KeyCode,
        key: &LogicalKey,
        text: Option<&str>,
        pressed: bool,
        repeat: bool,
    ) -> Option<Action> {
        let enter = matches!(code, KeyCode::Enter | KeyCode::NumpadEnter);
        if code == KeyCode::Escape && self.context.is_some() {
            if pressed {
                self.context = None;
            }
            return None;
        }
        if code == KeyCode::Escape || (enter && !(self.typing && self.view.is_some())) {
            return (pressed && !repeat).then_some(Action::CloseGameUi);
        }
        let state = self.modifiers;
        // The browser has its own empty clipboard, so paste the desktop's.
        if code == KeyCode::KeyV && state.control_key() && !state.alt_key() {
            if pressed
                && let Some(view) = &self.view
                && let Some(text) = clipboard_text()
            {
                view.insert_text(text);
            }
            return None;
        }
        if pressed && !repeat && (enter || code == KeyCode::Space) {
            self.permit.grant(Instant::now());
        }
        if let Some(view) = &self.view {
            let (key, text) = match key {
                LogicalKey::Character(value) => (value.to_string(), text),
                LogicalKey::Named(NamedKey::Space) => (" ".into(), Some(" ")),
                LogicalKey::Named(NamedKey::Enter) => ("Enter".into(), Some("\r")),
                LogicalKey::Named(NamedKey::Super) => ("Meta".into(), None),
                LogicalKey::Named(name) => (format!("{name:?}"), None),
                LogicalKey::Dead(_) => ("Dead".into(), None),
                LogicalKey::Unidentified(_) => return None,
            };
            view.key(Key {
                pressed,
                repeat,
                key,
                // winit names physical keys as the DOM does.
                code: format!("{code:?}"),
                text: text.map(str::to_owned),
                shift: state.shift_key(),
                ctrl: state.control_key(),
                alt: state.alt_key(),
                meta: state.super_key(),
            });
        }
        None
    }

    pub fn set_game(&mut self, game: String) {
        if self.game.as_ref() != Some(&game) {
            self.game = Some(game);
            self.game_sent = false;
        }
    }

    /// The next thing the page asked for.
    pub fn poll(&mut self) -> Option<Action> {
        let events = self.view.as_ref().map(WebView::events).unwrap_or_default();
        for event in events {
            self.page_event(event, Instant::now());
        }
        self.asked.pop_front()
    }

    fn page_event(&mut self, event: PageEvent, now: Instant) {
        match event {
            PageEvent::Close => self.asked.push_back(Action::CloseGameUi),
            PageEvent::Command(line) if self.permit.take(now) => {
                self.asked.push_back(Action::PageCommand(line));
            }
            PageEvent::Command(line) => {
                eprintln!("MOTD: ignored a command the player did not ask for: {line}");
            }
        }
    }

    /// The left button, at the last pointer position.
    fn button(&mut self, pressed: bool) -> Option<Action> {
        if pressed && self.context.is_some() {
            self.pick();
            return None;
        }
        if pressed {
            self.typing = contains(self.page_area, self.point);
            if contains(self.ok_area, self.point) {
                self.ok_pressed = true;
            } else if contains(self.page_area, self.point) {
                self.page_held = true;
                self.permit.grant(Instant::now());
                self.send(|x, y| Mouse::Press { x, y });
            }
        } else if std::mem::take(&mut self.page_held) {
            self.send(|x, y| Mouse::Release { x, y });
        } else if std::mem::take(&mut self.ok_pressed) && contains(self.ok_area, self.point) {
            return Some(Action::CloseGameUi);
        }
        None
    }

    pub fn event(&mut self, event: &WindowEvent) -> Option<Action> {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.point = [position.x as f32, position.y as f32];
                if self.page_held || contains(self.page_area, self.point) {
                    let held = self.page_held;
                    self.send(|x, y| Mouse::Move { x, y, held });
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => return self.button(*state == ElementState::Pressed),
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } => {
                self.context = (self.view.is_some() && contains(self.page_area, self.point))
                    .then_some(self.point);
                // Placed by the next paint.
                self.entries = [Rect::default(); 5];
            }
            WindowEvent::MouseWheel { delta, .. } if contains(self.page_area, self.point) => {
                self.context = None;
                let (dx, dy) = match *delta {
                    MouseScrollDelta::LineDelta(x, y) => (x * 100.0, y * 100.0),
                    MouseScrollDelta::PixelDelta(delta) => (delta.x as f32, delta.y as f32),
                };
                // winit counts up and left as positive, the page the reverse.
                self.send(|x, y| Mouse::Wheel {
                    x,
                    y,
                    dx: -dx,
                    dy: -dy,
                });
            }
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else {
                    return None;
                };
                return self.keyboard(
                    code,
                    &event.logical_key,
                    event.text.as_deref(),
                    event.state == ElementState::Pressed,
                    event.repeat,
                );
            }
            _ => {}
        }
        None
    }
}

fn clipboard_text() -> Option<String> {
    // Tests must not touch the desktop's clipboard.
    if cfg!(test) {
        return None;
    }
    let mut clipboard = arboard::Clipboard::new().ok()?;
    clipboard.get_text().ok()
}

/// Text in the colours of the stock motd.txt.
fn text_page(text: &str) -> String {
    format!(
        "<!DOCTYPE html><meta charset=utf-8><body style=\"margin:8px;background:#000;\
         color:#ffb000;font:16px/20px Verdana,Tahoma,sans-serif;white-space:pre-wrap\">{}",
        text.replace('&', "&amp;").replace('<', "&lt;")
    )
}

/// What the browser opens for a message, as the engine reads it: an address, a
/// document, or text.
fn content(body: &str) -> Content {
    if webview::is_web_address(body) {
        Content::Url(body.to_owned())
    } else if has_markup(body) {
        Content::Html(body.to_owned())
    } else {
        Content::Html(text_page(body))
    }
}

fn has_markup(body: &str) -> bool {
    body.as_bytes()
        .windows(2)
        .any(|pair| pair[0] == b'<' && (pair[1].is_ascii_alphabetic() || pair[1] == b'!'))
}

/// The readable text of a message, for machines without a browser.
fn plain_text(body: &str) -> String {
    if !has_markup(body) {
        return body.to_owned();
    }
    let mut text = String::new();
    let mut rest = body;
    let mut hidden: Option<&str> = None;
    while let Some(open) = rest.find('<') {
        if hidden.is_none() {
            text.push_str(&rest[..open]);
        }
        rest = &rest[open + 1..];
        let Some(close) = rest.find('>') else {
            rest = "";
            break;
        };
        let tag = rest[..close].to_ascii_lowercase();
        rest = &rest[close + 1..];
        let name = tag
            .trim_start_matches('/')
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .next()
            .unwrap_or_default();
        match hidden {
            Some(element) if tag.starts_with('/') && name == element => hidden = None,
            Some(_) => {}
            None => match name {
                "style" => hidden = Some("style"),
                "script" => hidden = Some("script"),
                "title" => hidden = Some("title"),
                "br" | "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3" => text.push('\n'),
                _ => {}
            },
        }
    }
    if hidden.is_none() {
        text.push_str(rest);
    }
    let lines: Vec<String> = text
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect();
    lines.join("\n")
}

/// Breaks lines after `columns` characters, between words where possible.
pub(super) fn wrap(text: &str, columns: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let mut rest = paragraph;
        while let Some((end, next)) = rest.char_indices().nth(columns) {
            // A space right after the last column still ends a whole word.
            let cut = rest[..end + next.len_utf8()]
                .rfind(' ')
                .filter(|cut| *cut > 0)
                .unwrap_or(end);
            lines.push(rest[..cut].to_owned());
            rest = rest[cut..].trim_start();
        }
        lines.push(rest.to_owned());
    }
    lines
}

fn contains(area: Rect, [x, y]: [f32; 2]) -> bool {
    x >= area.x && x < area.x + area.w && y >= area.y && y < area.y + area.h
}

fn solid(out: &mut Vec<Draw>, clip: Rect, area: Rect, color: Color) {
    out.push(Draw {
        clip,
        paint: Paint::Rect(area, color),
    });
}

/// A rectangle with round corners, in rows that never overlap so that a
/// translucent colour stays even.
fn rounded(out: &mut Vec<Draw>, clip: Rect, area: Rect, radius: f32, color: Color) {
    for row in 0..radius as u32 {
        let row = row as f32;
        let depth = radius - row - 0.5;
        let inset = (radius - (radius * radius - depth * depth).sqrt()).round();
        for y in [area.y + row, area.y + area.h - row - 1.0] {
            solid(
                out,
                clip,
                rect(area.x + inset, y, area.w - inset * 2.0, 1.0),
                color,
            );
        }
    }
    solid(
        out,
        clip,
        rect(area.x, area.y + radius, area.w, area.h - radius * 2.0),
        color,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_addresses_documents_or_text() {
        assert!(matches!(content("http://a.ru/motd"), Content::Url(_)));
        assert!(matches!(content("<html><body>x"), Content::Html(h) if h == "<html><body>x"));
        assert!(matches!(content("1 < 2"), Content::Html(h) if h.ends_with("1 &lt; 2")));
    }

    #[test]
    fn a_click_on_okay_closes_the_page() {
        let labels = Labels {
            ok: "OK".into(),
            empty: "Empty".into(),
            no_browser: String::new(),
            turned_off: String::new(),
            load_failed: String::new(),
            menu: Default::default(),
        };
        // An empty message starts no browser.
        let web = webview::Engine::new(None);
        let web = web.handle().clone();
        let mut motd = Motd::new("Server", "", labels, web, Vec::new(), None, None);
        motd.paint(rect(0.0, 0.0, 640.0, 480.0), &mut Vec::new());
        motd.point = [motd.ok_area.x + 2.0, motd.ok_area.y + 2.0];
        assert!(motd.button(true).is_none());
        assert!(matches!(motd.button(false), Some(Action::CloseGameUi)));
        // Releasing elsewhere cancels the click.
        motd.button(true);
        motd.point = [0.0, 0.0];
        assert!(motd.button(false).is_none());
    }

    #[test]
    fn commands_need_a_recent_action_of_the_player() {
        let start = Instant::now();
        let mut permit = Permit::default();
        assert!(!permit.take(start));
        permit.grant(start);
        for _ in 0..COMMANDS_PER_ACTION {
            assert!(permit.take(start));
        }
        assert!(!permit.take(start));
        permit.grant(start);
        assert!(!permit.take(start + COMMAND_WINDOW));
    }

    /// Skips itself when the machine has no browser.
    #[test]
    fn a_click_and_typing_on_the_page_reach_the_game() {
        if webview::find_browser().is_none() {
            return;
        }
        let labels = Labels {
            ok: "OK".into(),
            empty: String::new(),
            no_browser: String::new(),
            turned_off: String::new(),
            load_failed: String::new(),
            menu: Default::default(),
        };
        // The whole page is one button; the field takes the typing.
        let body = "<body style='margin:0'><input id=a autofocus>\
            <button style='position:fixed;inset:40px 0 0 0;width:100%' \
            onclick=\"rustclient.command('say ' + a.value + ' ' + rustclient.info.map)\">";
        let info = vec![("map", "de_dust2".to_owned())];
        let web = webview::Engine::new(None);
        let mut motd = Motd::new(
            "Server",
            body,
            labels,
            web.handle().clone(),
            info,
            None,
            None,
        );
        let screen = rect(0.0, 0.0, 640.0, 480.0);
        let wait = |ready: &mut dyn FnMut() -> bool| {
            let deadline = Instant::now() + Duration::from_secs(20);
            while !ready() {
                assert!(Instant::now() < deadline, "the page did not answer");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        wait(&mut || {
            motd.paint(screen, &mut Vec::new());
            !motd.loading()
        });
        for (code, value) in [(KeyCode::KeyH, "h"), (KeyCode::KeyI, "i")] {
            for pressed in [true, false] {
                let key = LogicalKey::Character(value.into());
                motd.keyboard(code, &key, Some(value), pressed, false);
            }
        }
        motd.point = [
            motd.page_area.x + motd.page_area.w / 2.0,
            motd.page_area.y + motd.page_area.h / 2.0,
        ];
        motd.button(true);
        motd.button(false);
        let mut asked = None;
        wait(&mut || {
            asked = motd.poll();
            asked.is_some()
        });
        assert!(matches!(asked, Some(Action::PageCommand(line)) if line == "say hi de_dust2"));
    }

    #[test]
    fn plain_text_drops_styles_and_tags() {
        let page = "<html><style>body { margin: 0; }</style><body>Привет<br><b>мир</b> &amp; все";
        assert_eq!(plain_text(page), "Привет\nмир & все");
        assert_eq!(wrap("один два три", 8), ["один два", "три"]);
    }
}
