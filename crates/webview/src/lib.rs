//! Web pages as RGBA frames.
//!
//! A Chromium based browser that is already installed (Chrome, Edge, Chromium,
//! Brave) runs headless and is driven over the DevTools protocol, so pages get
//! current HTML, CSS and JavaScript without an engine in the client binary.
//!
//! Pages are untrusted: the browser keeps its sandbox, starts from an empty
//! profile that is deleted afterwards, is muted and may not download files.
//! A link or script asking for a new window after a click loads in the same
//! view, and drop-down lists are drawn inside the page.
//!
//! A page talks to the program through `window.rustclient`: `command(line)` and
//! `close()` arrive as [`PageEvent`]s, `info` holds what the program passed to
//! [`WebView::open`], and `game` what it last passed to [`WebView::set_data`].
//! The program decides what to do with a command.

mod browser;
mod engine;
mod input;
mod session;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

pub use browser::find_browser;
pub use input::Key;

/// What a view opens.
pub enum Content {
    /// A whole document, given to the browser as UTF-8.
    Html(String),
    /// An `http` or `https` address.
    Url(String),
}

/// One painted page, `width * height` RGBA texels.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Mouse input in page pixels.
#[derive(Clone, Copy, Debug)]
pub enum Mouse {
    Move { x: f32, y: f32, held: bool },
    Press { x: f32, y: f32 },
    Release { x: f32, y: f32 },
    Wheel { x: f32, y: f32, dx: f32, dy: f32 },
}

/// What a page asked for through `window.rustclient`.
#[derive(Debug, PartialEq, Eq)]
pub enum PageEvent {
    /// One line, not empty, without control characters.
    Command(String),
    Close,
}

/// What the player asks of the browser itself, not of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Navigation {
    Back,
    Forward,
    Reload,
    Stop,
}

enum Input {
    /// The JSON of `window.rustclient.game`.
    Data(String),
    Navigate(Navigation),
    Resize(u32, u32),
    Mouse(Mouse),
    Key(Key),
    Text(String),
    ErrorPage(String),
}

/// When the browser runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Around the times it is used; closed after a minute without a page.
    #[default]
    OnDemand,
    /// From now until the engine is dropped.
    Always,
    /// Never: no page opens.
    Off,
}

enum Command {
    Mode(Mode),
    /// Start the browser before the first page needs it.
    Warm,
    Open(session::NewPage),
    Input(u64, Input),
    Close(u64),
    Quit,
}

#[derive(Default)]
struct State {
    frame: Option<Frame>,
    error: Option<String>,
    events: Vec<PageEvent>,
    cursor: String,
    url: String,
}

type Shared = Arc<Mutex<State>>;

fn lock<T>(state: &Mutex<T>) -> MutexGuard<'_, T> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How long the browser stays without an open page before it is closed to free
/// its memory, a few hundred megabytes.
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// The one browser process behind every view. It starts with the first page, or
/// earlier through [`Engine::warm`], and ends after a minute without a page or
/// when this is dropped. Cookies last as long as the process.
pub struct Engine {
    handle: Handle,
    process: Arc<Mutex<browser::Process>>,
    /// Disconnects when the engine thread ends.
    done: Receiver<()>,
}

/// Opens pages in an [`Engine`].
#[derive(Clone)]
pub struct Handle {
    commands: Sender<Command>,
    mode: Arc<Mutex<Mode>>,
}

impl Engine {
    /// `cache` keeps downloaded files between runs of the browser; cookies and
    /// everything else are deleted with it.
    pub fn new(cache: Option<PathBuf>) -> Self {
        Self::with_idle_timeout(cache, IDLE_TIMEOUT)
    }

    fn with_idle_timeout(cache: Option<PathBuf>, idle: Duration) -> Self {
        let (commands, receiver) = mpsc::channel();
        let (finished, done) = mpsc::channel::<()>();
        let process = Arc::default();
        let shared = Arc::clone(&process);
        // Without the thread every page reports that the engine is gone.
        if let Err(error) = std::thread::Builder::new()
            .name("webview".into())
            .spawn(move || {
                let _finished = finished;
                engine::run(cache, idle, &receiver, &shared);
            })
        {
            eprintln!("webview: {error}");
        }
        Self {
            handle: Handle {
                commands,
                mode: Arc::default(),
            },
            process,
            done,
        }
    }

    pub fn handle(&self) -> &Handle {
        &self.handle
    }

    /// Takes effect at once: [`Mode::Always`] starts the browser,
    /// [`Mode::Off`] closes it and its pages.
    pub fn set_mode(&self, mode: Mode) {
        if std::mem::replace(&mut *lock(&self.handle.mode), mode) != mode {
            let _ = self.handle.commands.send(Command::Mode(mode));
        }
    }

    /// Starts the browser in the background, or keeps it for another minute, so
    /// that a page expected soon opens at once.
    pub fn warm(&self) {
        let _ = self.handle.commands.send(Command::Warm);
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.handle.commands.send(Command::Quit);
        // A timeout means the browser hangs or is still starting.
        let _ = self.done.recv_timeout(Duration::from_secs(2));
        let mut process = lock(&self.process);
        process.quitting = true;
        process.stop();
    }
}

impl Handle {
    pub fn mode(&self) -> Mode {
        *lock(&self.mode)
    }

    /// Starts loading `content` in the background. Fails at once when no
    /// supported browser is installed; later failures show up in
    /// [`WebView::error`].
    pub fn open(
        &self,
        content: Content,
        size: [u32; 2],
        info: &[(&str, &str)],
    ) -> Result<WebView, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        if let Content::Url(url) = &content
            && !is_web_address(url)
        {
            return Err(format!("not a web address: {url}"));
        }
        if self.mode() == Mode::Off {
            return Err(engine::TURNED_OFF.into());
        }
        find_browser().ok_or("no Chromium based browser found")?;
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let state = Shared::default();
        self.commands
            .send(Command::Open(session::NewPage {
                id,
                content,
                size,
                script: session::bridge_script(info),
                state: Arc::clone(&state),
            }))
            .map_err(|_| "the browser engine has stopped")?;
        Ok(WebView {
            id,
            commands: self.commands.clone(),
            state,
            size,
        })
    }
}

/// One page in its own tab. Dropping it closes the tab without waiting.
pub struct WebView {
    id: u64,
    commands: Sender<Command>,
    state: Shared,
    size: [u32; 2],
}

impl WebView {
    /// The newest frame painted since the last call.
    pub fn frame(&self) -> Option<Frame> {
        lock(&self.state).frame.take()
    }

    pub fn error(&self) -> Option<String> {
        lock(&self.state).error.clone()
    }

    /// What the page has asked for since the last call.
    pub fn events(&self) -> Vec<PageEvent> {
        std::mem::take(&mut lock(&self.state).events)
    }

    /// The CSS cursor under the pointer, such as `pointer` or `text`; empty
    /// until the pointer has moved over the page.
    pub fn cursor(&self) -> String {
        lock(&self.state).cursor.clone()
    }

    /// The address of the document now shown.
    pub fn url(&self) -> String {
        lock(&self.state).url.clone()
    }

    /// Gives the page a new `rustclient.game`, a JSON value, and tells it
    /// with a `rustclient:game` event. A document loaded later has it too.
    pub fn set_data(&self, json: String) {
        self.send(Input::Data(json));
    }

    pub fn navigate(&self, navigation: Navigation) {
        self.send(Input::Navigate(navigation));
    }

    /// Shown in place of an address that cannot be loaded.
    pub fn set_error_page(&self, html: String) {
        self.send(Input::ErrorPage(html));
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    pub fn resize(&mut self, size: [u32; 2]) {
        if size != self.size {
            self.size = size;
            self.send(Input::Resize(size[0], size[1]));
        }
    }

    pub fn mouse(&self, event: Mouse) {
        self.send(Input::Mouse(event));
    }

    pub fn key(&self, key: Key) {
        self.send(Input::Key(key));
    }

    /// Types `text` at the caret, as a paste does.
    pub fn insert_text(&self, text: String) {
        self.send(Input::Text(text));
    }

    fn send(&self, input: Input) {
        // A stopped engine has already reported its error.
        let _ = self.commands.send(Command::Input(self.id, input));
    }
}

impl Drop for WebView {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Close(self.id));
    }
}

/// Whether `url` may be opened: only `http` and `https`, on one line.
pub fn is_web_address(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://"))
        && !url.contains(|ch: char| ch.is_whitespace() || ch.is_control())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn only_web_addresses_open() {
        assert!(is_web_address("https://example.com/motd.html"));
        assert!(!is_web_address("file:///etc/passwd"));
        assert!(!is_web_address("http://a b"));
    }

    /// Waits for a frame whose first texel is `colour`.
    fn painted(view: &WebView, colour: [u8; 3]) -> Frame {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            assert_eq!(view.error(), None);
            if let Some(frame) = view.frame()
                && frame.rgba[..3] == colour
            {
                return frame;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("the page never turned {colour:?}");
    }

    /// Skips itself when the machine has no browser.
    #[test]
    fn an_idle_browser_is_closed_and_started_again() {
        if find_browser().is_none() {
            return;
        }
        let engine = Engine::with_idle_timeout(None, Duration::from_millis(300));
        let running = || lock(&engine.process).child.is_some();
        let open = || {
            let page = Content::Html("<body style='background:red'>".into());
            engine.handle().open(page, [200, 100], &[]).unwrap()
        };
        let view = open();
        painted(&view, [255, 0, 0]);
        // An open page keeps it, however long nothing happens.
        std::thread::sleep(Duration::from_millis(900));
        assert!(running());
        drop(view);
        let deadline = Instant::now() + Duration::from_secs(20);
        while running() {
            assert!(Instant::now() < deadline, "the browser stayed");
            std::thread::sleep(Duration::from_millis(10));
        }
        painted(&open(), [255, 0, 0]);
    }

    /// Skips itself when the machine has no browser.
    #[test]
    fn modes_keep_the_browser_running_or_close_it() {
        if find_browser().is_none() {
            return;
        }
        let engine = Engine::with_idle_timeout(None, Duration::from_millis(100));
        let wait = |running: bool| {
            let deadline = Instant::now() + Duration::from_secs(20);
            while lock(&engine.process).child.is_some() != running {
                assert!(Instant::now() < deadline, "running stayed {}", !running);
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let open = || {
            let page = Content::Html("<body style='background:red'>".into());
            engine.handle().open(page, [200, 100], &[])
        };
        // Starts without a page, and idling does not end it.
        engine.set_mode(Mode::Always);
        wait(true);
        std::thread::sleep(Duration::from_millis(500));
        wait(true);
        let view = open().unwrap();
        painted(&view, [255, 0, 0]);
        engine.set_mode(Mode::Off);
        wait(false);
        assert_eq!(view.error().as_deref(), Some(engine::TURNED_OFF));
        assert!(open().is_err());
        engine.warm();
        std::thread::sleep(Duration::from_millis(500));
        wait(false);
        engine.set_mode(Mode::OnDemand);
        painted(&open().unwrap(), [255, 0, 0]);
        wait(false);
    }

    /// Skips itself when the machine has no browser.
    #[test]
    fn one_browser_serves_pages_one_after_another() {
        if find_browser().is_none() {
            return;
        }
        let engine = Engine::new(None);
        engine.warm();
        // Larger than the window the browser starts with.
        for (colour, size) in [("red", [1600, 800]), ("blue", [320, 200])] {
            let page = format!("<body style='background:{colour}'>");
            let view = engine
                .handle()
                .open(Content::Html(page), size, &[])
                .unwrap();
            let rgb = if colour == "red" {
                [255, 0, 0]
            } else {
                [0, 0, 255]
            };
            let frame = painted(&view, rgb);
            assert_eq!([frame.width, frame.height], size);
            let last = frame.rgba.len() - 4;
            assert_eq!(frame.rgba[last..last + 3], rgb);
        }
    }

    /// Skips itself when the machine has no browser.
    #[test]
    fn paints_a_page_changed_by_script_and_css() {
        let page = "<body style='margin:0'><div id=a></div><script>\
            const a = document.getElementById('a');\
            a.style.cssText = 'display:grid;width:100vw;height:100vh;background:rgb(0,255,0)';\
            a.onclick = () => a.style.background = 'rgb(0,0,255)';\
            </script>";
        let engine = Engine::new(None);
        let Ok(view) = engine
            .handle()
            .open(Content::Html(page.into()), [320, 200], &[])
        else {
            return;
        };
        painted(&view, [0, 255, 0]);
        view.mouse(Mouse::Press { x: 20.0, y: 20.0 });
        view.mouse(Mouse::Release { x: 20.0, y: 20.0 });
        painted(&view, [0, 0, 255]);
    }

    /// Skips itself when the machine has no browser.
    #[test]
    fn page_is_told_the_game_data() {
        let page = "<script>\
            addEventListener('rustclient:game', e =>\
              rustclient.command(e.detail.name + ' ' + rustclient.game.health));\
            rustclient.command(String(rustclient.game));\
            </script>";
        let engine = Engine::new(None);
        let Ok(view) = engine
            .handle()
            .open(Content::Html(page.into()), [320, 200], &[])
        else {
            return;
        };
        let wait = || {
            let deadline = Instant::now() + Duration::from_secs(20);
            while Instant::now() < deadline {
                assert_eq!(view.error(), None);
                let events = view.events();
                if !events.is_empty() {
                    return events;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("the page said nothing");
        };
        assert_eq!(wait(), [PageEvent::Command("null".into())]);
        view.set_data(r#"{"name":"</script>","health":7}"#.into());
        assert_eq!(wait(), [PageEvent::Command("</script> 7".into())]);
    }

    /// Skips itself when the machine has no browser.
    #[test]
    fn page_reads_typing_and_talks_back() {
        let page = "<body style='margin:0'><input id=a autofocus><script>\
            const a = document.getElementById('a');\
            a.onkeydown = e => {\
              if (e.key === 'Enter') rustclient.command(a.value + ' ' + rustclient.info.map);\
              if (e.key === 'F2') { rustclient.command('two\\nlines'); rustclient.close(); }\
            };\
            a.focus();\
            rustclient.command('ready');\
            </script>";
        let info = [("map", "de_\"dust\"</script>")];
        let engine = Engine::new(None);
        let Ok(view) = engine
            .handle()
            .open(Content::Html(page.into()), [320, 200], &info)
        else {
            return;
        };
        let wait = || {
            let deadline = Instant::now() + Duration::from_secs(20);
            while Instant::now() < deadline {
                assert_eq!(view.error(), None);
                let events = view.events();
                if !events.is_empty() {
                    return events;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("the page said nothing");
        };
        assert_eq!(wait(), [PageEvent::Command("ready".into())]);
        let press = |key: &str, code: &str, text: Option<&str>, ctrl: bool| {
            for pressed in [true, false] {
                view.key(Key {
                    pressed,
                    key: key.into(),
                    code: code.into(),
                    text: text.map(str::to_owned),
                    ctrl,
                    ..Key::default()
                });
            }
        };
        press("x", "KeyX", Some("x"), false);
        // Select all, on a Russian layout, then type over it.
        press("ф", "KeyA", Some("ф"), true);
        press("п", "KeyG", Some("п"), false);
        view.insert_text("ривет".into());
        press("Backspace", "Backspace", None, false);
        press("Enter", "Enter", Some("\r"), false);
        assert_eq!(
            wait(),
            [PageEvent::Command("приве de_\"dust\"</script>".into())]
        );
        // A command of two lines is dropped.
        press("F2", "F2", None, false);
        assert_eq!(wait(), [PageEvent::Close]);
    }

    /// Serves one small page for every request.
    fn serve(body: &'static str) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            // A thread each: a browser may connect ahead and send nothing.
            for mut stream in listener.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut request = [0; 2048];
                    let _ = stream.read(&mut request);
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
                         Connection: close\r\n\r\n{body}",
                        body.len()
                    );
                });
            }
        });
        address
    }

    fn click(view: &WebView, x: f32, y: f32) {
        view.mouse(Mouse::Move { x, y, held: false });
        view.mouse(Mouse::Press { x, y });
        view.mouse(Mouse::Release { x, y });
    }

    fn cursor_becomes(view: &WebView, expected: &str) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while view.cursor() != expected {
            assert!(Instant::now() < deadline, "cursor is {:?}", view.cursor());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Skips itself when the machine has no browser.
    #[test]
    fn a_link_for_a_new_window_loads_in_the_view() {
        if find_browser().is_none() {
            return;
        }
        let blue = serve("<body style='background:blue'>");
        for opener in [
            format!("<a href='{blue}' target=_blank style='display:block;height:200px'>x</a>"),
            format!("<div onclick=\"window.open('{blue}')\" style='height:200px'>x</div>"),
        ] {
            let engine = Engine::new(None);
            let page = format!("<body style='margin:0;background:red'>{opener}");
            let view = engine
                .handle()
                .open(Content::Html(page), [300, 200], &[])
                .unwrap();
            painted(&view, [255, 0, 0]);
            click(&view, 100.0, 100.0);
            painted(&view, [0, 0, 255]);
        }
    }

    /// Skips itself when the machine has no browser.
    #[test]
    fn a_drop_down_list_is_part_of_the_picture() {
        let engine = Engine::new(None);
        let page = "<body style='margin:0;background:red'><select style='width:200px;height:30px'>\
            <option>one<option>two<option>three</select>";
        let Ok(view) = engine
            .handle()
            .open(Content::Html(page.into()), [300, 200], &[])
        else {
            return;
        };
        painted(&view, [255, 0, 0]);
        click(&view, 100.0, 15.0);
        // Only the open list can change what is below the box.
        let under = (60 * 300 + 40) * 4;
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(frame) = view.frame()
                && frame.rgba[under..under + 3] != [255, 0, 0]
            {
                break;
            }
            assert!(Instant::now() < deadline, "the list never showed");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Skips itself when the machine has no browser.
    #[test]
    fn the_cursor_follows_what_is_under_it() {
        let engine = Engine::new(None);
        let page = "<body style='margin:0'><a href='#' style='display:block;height:40px'>link</a>\
            <input style='display:block;height:40px;width:200px'>\
            <div style='height:40px;cursor:wait'></div>";
        let Ok(view) = engine
            .handle()
            .open(Content::Html(page.into()), [300, 200], &[])
        else {
            return;
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        while view.frame().is_none() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        for (y, expected) in [
            (20.0, "pointer"),
            (60.0, "text"),
            (100.0, "wait"),
            (180.0, "default"),
        ] {
            view.mouse(Mouse::Move {
                x: 10.0,
                y,
                held: false,
            });
            cursor_becomes(&view, expected);
        }
    }

    /// Skips itself when the machine has no browser.
    #[test]
    fn a_dead_address_shows_the_given_page() {
        let engine = Engine::new(None);
        // Browsers refuse port 1.
        let Ok(view) =
            engine
                .handle()
                .open(Content::Url("http://127.0.0.1:1/".into()), [300, 200], &[])
        else {
            return;
        };
        view.set_error_page("<body style='background:lime'>".into());
        painted(&view, [0, 255, 0]);
    }
}
