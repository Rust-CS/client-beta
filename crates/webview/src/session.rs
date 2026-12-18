//! The DevTools connection to the browser: tabs, frames, input and the
//! `window.rustclient` bridge.

use std::collections::{HashMap, VecDeque};
use std::io::ErrorKind;
use std::net::TcpStream;
use std::path::Path;
use std::process::Child;
use std::sync::Mutex;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use tungstenite::{Message, WebSocket};

use crate::{Content, Frame, Input, Mouse, Navigation, PageEvent, Shared, browser, input, lock};

/// The function the browser adds to the page for the bridge.
const BINDING: &str = "__rustclient";
/// The page function that takes `rustclient.game`.
const GAME: &str = "__rustclientGame";

/// The script that hands `json` to the page. Only a value is passed on, so
/// nothing in a player's name can run.
fn game_script(json: &str) -> Option<String> {
    let value: Value = serde_json::from_str(json).ok()?;
    Some(format!("window.{GAME} && window.{GAME}({value})"))
}
/// Events kept until the program reads them.
const MAX_EVENTS: usize = 16;

/// A customizable select draws its list inside the page; the usual one is a
/// window of its own, which a headless browser never paints.
const PAGE_SCRIPT: &str = r#"
{
  const sheet = new CSSStyleSheet();
  sheet.replaceSync('select:not([multiple], [size]), select:not([multiple], [size])::picker(select) { appearance: base-select !important; }');
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
  // There is only this window: what asks for a new one loads here instead.
  const retarget = element => {
    const target = element?.target || document.querySelector('base[target]')?.target;
    if (target === '_blank') element.target = '_top';
  };
  addEventListener('click', event => retarget(event.composedPath()
    .find(node => node instanceof HTMLAnchorElement || node instanceof HTMLAreaElement)), true);
  addEventListener('submit', event => retarget(event.target), true);
  window.open = address => {
    if (address && navigator.userActivation.isActive) {
      const url = new URL(address, document.baseURI);
      if (url.protocol === 'http:' || url.protocol === 'https:') top.location.assign(url);
    }
    return null;
  };
}
"#;

/// Reports the cursor under the pointer: the protocol has no event for it.
const CURSOR_SCRIPT: &str = r#"
  let shown = '';
  const typed = 'textarea, input:is(:not([type]), [type=text], [type=password], [type=email], [type=search], [type=url], [type=tel], [type=number])';
  addEventListener('mousemove', event => {
    const target = event.composedPath()[0];
    if (!(target instanceof Element)) return;
    let cursor = getComputedStyle(target).cursor.split(',').pop().trim();
    if (cursor === 'auto')
      cursor = target.closest('a[href], area[href]') ? 'pointer'
        : target.isContentEditable || target.matches(typed) ? 'text' : 'default';
    if (cursor !== shown) send({ cursor: shown = cursor });
  }, true);
"#;

/// Defines `window.rustclient` before any script of a document runs.
pub fn bridge_script(info: &[(&str, &str)]) -> String {
    let info: serde_json::Map<String, Value> = info
        .iter()
        .map(|&(key, value)| (key.to_owned(), json!(value)))
        .collect();
    format!(
        "{PAGE_SCRIPT}if (window === window.top) {{\
           const send = message => window.{BINDING}(JSON.stringify(message));\
           let game = null;\
           window.{GAME} = data => {{\
             game = Object.freeze(data);\
             window.dispatchEvent(new CustomEvent('rustclient:game', {{ detail: game }}));\
           }};\
           window.rustclient = Object.freeze({{\
             info: Object.freeze({info}),\
             get game() {{ return game; }},\
             command: line => send({{ command: String(line) }}),\
             close: () => send({{ close: true }}),\
           }});\
           {CURSOR_SCRIPT}\
         }}",
        info = Value::Object(info),
    )
}

/// Reads one message of the page. Pages are untrusted, so anything that is not
/// a single short line is dropped.
fn page_event(payload: &str) -> Option<PageEvent> {
    let message: Value = serde_json::from_str(payload).ok()?;
    if message["close"] == true {
        return Some(PageEvent::Close);
    }
    let line = message["command"].as_str()?.trim();
    (!line.is_empty() && line.len() <= 256 && !line.contains(char::is_control))
        .then(|| PageEvent::Command(line.to_owned()))
}

/// A page waiting to be opened.
pub struct NewPage {
    pub id: u64,
    pub content: Content,
    pub size: [u32; 2],
    pub script: String,
    pub state: Shared,
}

fn data_url(html: &str) -> String {
    format!(
        "data:text/html;charset=utf-8;base64,{}",
        STANDARD.encode(html)
    )
}

fn page_cursor(payload: &str) -> Option<String> {
    let message: Value = serde_json::from_str(payload).ok()?;
    let cursor = message["cursor"].as_str()?;
    (cursor.len() <= 32).then(|| cursor.to_owned())
}

struct Connection {
    socket: WebSocket<TcpStream>,
    next: u64,
    /// Events that arrived while a call waited for its result.
    pending: VecDeque<Value>,
}

impl Connection {
    /// Sends a command to a tab, or to the browser when `session` is `None`.
    fn send(&mut self, session: Option<&str>, method: &str, params: Value) -> Result<u64, String> {
        self.next += 1;
        let mut message = json!({ "id": self.next, "method": method, "params": params });
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        self.socket
            .send(Message::text(message.to_string()))
            .map_err(|error| error.to_string())?;
        Ok(self.next)
    }

    /// The next message, or `None` when nothing arrived in time.
    fn read(&mut self) -> Result<Option<Value>, String> {
        match self.socket.read() {
            Ok(Message::Text(text)) => serde_json::from_str(text.as_str())
                .map(Some)
                .map_err(|error| error.to_string()),
            Ok(_) => Ok(None),
            Err(tungstenite::Error::Io(error))
                if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                Ok(None)
            }
            Err(error) => Err(format!("browser connection: {error}")),
        }
    }

    /// Sends a command and waits for its result.
    fn call(
        &mut self,
        session: Option<&str>,
        method: &str,
        params: Value,
    ) -> Result<Value, String> {
        let id = self.send(session, method, params)?;
        // Ten seconds of read timeouts.
        for _ in 0..1000 {
            let Some(mut message) = self.read()? else {
                continue;
            };
            if message["id"] == id {
                if let Some(error) = message.get("error") {
                    return Err(format!("{method}: {error}"));
                }
                return Ok(message["result"].take());
            }
            if message.get("method").is_some() {
                self.pending.push_back(message);
            }
        }
        Err(format!("{method}: the browser does not answer"))
    }
}

/// A browser tab with the DevTools domains a page needs already set up.
struct Tab {
    target: String,
    session: String,
}

struct Page {
    id: u64,
    tab: Tab,
    state: Shared,
    /// The script of the newest `rustclient.game`, run again on new documents.
    data: Option<String>,
    casting: bool,
    /// Shown in place of an address that cannot be loaded.
    error_page: String,
    /// The next loaded document is the browser's own error page.
    skip_document: bool,
}

pub struct Browser {
    connection: Connection,
    pages: HashMap<String, Page>,
    /// A tab prepared ahead, so that opening a page only has to load it.
    spare: Option<Tab>,
}

impl Browser {
    /// Starts the process, connects to it and prepares the first tab.
    pub fn start(cache: Option<&Path>, process: &Mutex<browser::Process>) -> Result<Self, String> {
        let program = crate::find_browser().ok_or("no Chromium based browser found")?;
        let (stderr, profile) = {
            // Held across the spawn, so an engine dropped meanwhile cannot
            // leave the process behind.
            let mut process = lock(process);
            if process.quitting {
                return Err("the browser engine is closing".into());
            }
            let profile = browser::new_profile()?;
            process.profile = Some(profile.clone());
            let mut child = browser::start(&program, &profile, cache)?;
            let stderr = child.stderr.take();
            process.child = Some(child);
            (stderr.ok_or("the browser has no output")?, profile)
        };
        let url = browser::endpoint(stderr, &profile).map_err(|error| {
            let status = match lock(process).child.as_mut().map(Child::try_wait) {
                Some(Ok(Some(status))) => status.to_string(),
                _ => "still running".to_owned(),
            };
            format!("{error} ({}, {status})", program.display())
        })?;

        let address = url
            .strip_prefix("ws://")
            .and_then(|rest| rest.split('/').next())
            .ok_or("unexpected DevTools address")?;
        let stream = TcpStream::connect(address).map_err(|error| error.to_string())?;
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .map_err(|error| error.to_string())?;
        let (socket, _) =
            tungstenite::client(url.as_str(), stream).map_err(|error| error.to_string())?;
        socket
            .get_ref()
            .set_read_timeout(Some(Duration::from_millis(10)))
            .map_err(|error| error.to_string())?;
        let mut browser = Self {
            connection: Connection {
                socket,
                next: 0,
                pending: VecDeque::new(),
            },
            pages: HashMap::new(),
            spare: None,
        };
        browser.connection.call(
            None,
            "Browser.setDownloadBehavior",
            json!({ "behavior": "deny" }),
        )?;
        browser.spare = Some(browser.new_tab()?);
        Ok(browser)
    }

    pub fn idle(&self) -> bool {
        self.pages.is_empty()
    }

    fn new_tab(&mut self) -> Result<Tab, String> {
        let connection = &mut self.connection;
        let created =
            connection.call(None, "Target.createTarget", json!({ "url": "about:blank" }))?;
        let target = created["targetId"]
            .as_str()
            .ok_or("the browser opened no tab")?
            .to_owned();
        let attached = connection.call(
            None,
            "Target.attachToTarget",
            json!({ "targetId": target, "flatten": true }),
        )?;
        let session = attached["sessionId"]
            .as_str()
            .ok_or("the browser tab cannot be attached")?
            .to_owned();
        let tab = Some(session.as_str());
        connection.call(tab, "Page.enable", json!({}))?;
        connection.call(tab, "Runtime.enable", json!({}))?;
        connection.call(tab, "Runtime.addBinding", json!({ "name": BINDING }))?;
        // Without it a headless page has no caret and no focus events.
        connection.call(
            tab,
            "Emulation.setFocusEmulationEnabled",
            json!({ "enabled": true }),
        )?;
        Ok(Tab { target, session })
    }

    pub fn open(&mut self, page: &NewPage) -> Result<(), String> {
        let tab = match self.spare.take() {
            Some(tab) => tab,
            None => self.new_tab()?,
        };
        let session = Some(tab.session.as_str());
        self.connection.call(
            session,
            "Page.addScriptToEvaluateOnNewDocument",
            json!({ "source": page.script }),
        )?;
        set_size(&mut self.connection, &tab.session, page.size)?;
        // Only the tab in front is painted.
        self.connection
            .send(session, "Page.bringToFront", json!({}))?;
        let url = match &page.content {
            Content::Url(url) => url.clone(),
            Content::Html(html) => data_url(html),
        };
        self.connection
            .send(session, "Page.navigate", json!({ "url": url }))?;
        self.pages.insert(
            tab.session.clone(),
            Page {
                id: page.id,
                tab,
                state: Shared::clone(&page.state),
                casting: false,
                data: None,
                error_page: String::new(),
                skip_document: false,
            },
        );
        Ok(())
    }

    pub fn input(&mut self, id: u64, event: Input) -> Result<(), String> {
        let Some(session) = self.session(id) else {
            return Ok(());
        };
        let (method, params) = match event {
            Input::Data(json) => {
                let Some(script) = game_script(&json) else {
                    return Ok(());
                };
                let params = json!({ "expression": script });
                if let Some(page) = self.pages.get_mut(&session) {
                    page.data = Some(script);
                }
                ("Runtime.evaluate", params)
            }
            Input::Navigate(Navigation::Back) => return self.go(&session, -1),
            Input::Navigate(Navigation::Forward) => return self.go(&session, 1),
            Input::Navigate(Navigation::Reload) => ("Page.reload", json!({})),
            Input::Navigate(Navigation::Stop) => ("Page.stopLoading", json!({})),
            Input::Resize(width, height) => {
                return set_size(&mut self.connection, &session, [width, height]);
            }
            Input::Mouse(event) => ("Input.dispatchMouseEvent", mouse(event)),
            Input::Key(key) => ("Input.dispatchKeyEvent", input::key_event(&key)),
            Input::Text(text) => ("Input.insertText", json!({ "text": text })),
            Input::ErrorPage(html) => {
                if let Some(page) = self.pages.get_mut(&session) {
                    page.error_page = html;
                }
                return Ok(());
            }
        };
        self.connection.send(Some(&session), method, params)?;
        Ok(())
    }

    /// Moves `steps` through the tab's history, not past the empty document
    /// it was opened with.
    fn go(&mut self, session: &str, steps: i64) -> Result<(), String> {
        let history =
            self.connection
                .call(Some(session), "Page.getNavigationHistory", json!({}))?;
        let entry = history["currentIndex"]
            .as_i64()
            .and_then(|index| usize::try_from(index + steps).ok())
            .and_then(|index| history["entries"].get(index))
            .filter(|entry| entry["url"] != "about:blank");
        if let Some(id) = entry.and_then(|entry| entry["id"].as_i64()) {
            self.connection.send(
                Some(session),
                "Page.navigateToHistoryEntry",
                json!({ "entryId": id }),
            )?;
        }
        Ok(())
    }

    fn session(&self, id: u64) -> Option<String> {
        self.pages
            .iter()
            .find(|(_, page)| page.id == id)
            .map(|(session, _)| session.clone())
    }

    /// Closes the tab of a page, then prepares the next one.
    pub fn close_page(&mut self, id: u64) -> Result<(), String> {
        let Some(page) = self
            .session(id)
            .and_then(|session| self.pages.remove(&session))
        else {
            return Ok(());
        };
        self.connection.send(
            None,
            "Target.closeTarget",
            json!({ "targetId": page.tab.target }),
        )?;
        if self.spare.is_none() {
            self.spare = Some(self.new_tab()?);
        }
        Ok(())
    }

    /// Handles one event, waiting a moment for it.
    pub fn pump(&mut self) -> Result<(), String> {
        let message = match self.connection.pending.pop_front() {
            Some(message) => message,
            None => match self.connection.read()? {
                Some(message) => message,
                None => return Ok(()),
            },
        };
        let Some(page) = message["sessionId"]
            .as_str()
            .and_then(|session| self.pages.get_mut(session))
        else {
            return Ok(());
        };
        let session = Some(page.tab.session.as_str());
        let params = &message["params"];
        match message["method"].as_str() {
            Some("Page.screencastFrame") => {
                self.connection.send(
                    session,
                    "Page.screencastFrameAck",
                    json!({ "sessionId": params["sessionId"] }),
                )?;
                if let Some(frame) = params["data"].as_str().and_then(decode) {
                    lock(&page.state).frame = Some(frame);
                }
            }
            // Frames start with the new document: the empty tab before it is
            // white.
            Some("Page.frameNavigated") if params["frame"]["parentId"].is_null() => {
                let failed = params["frame"]["unreachableUrl"].is_string();
                if let Some(url) = params["frame"]["url"].as_str()
                    && !failed
                {
                    lock(&page.state).url = url.to_owned();
                }
                if failed && !page.error_page.is_empty() {
                    page.skip_document = true;
                    let url = data_url(&page.error_page);
                    self.connection
                        .send(session, "Page.navigate", json!({ "url": url }))?;
                } else if !failed {
                    page.skip_document = false;
                }
            }
            // Of the browser's own error page: nothing of it is to be shown.
            Some("Page.domContentEventFired") if page.skip_document => {}
            Some("Page.domContentEventFired") => {
                if !page.casting {
                    page.casting = true;
                    self.connection.send(
                        session,
                        "Page.startScreencast",
                        json!({ "format": "png" }),
                    )?;
                }
                if let Some(script) = &page.data {
                    let params = json!({ "expression": script });
                    self.connection.send(session, "Runtime.evaluate", params)?;
                }
            }
            Some("Runtime.bindingCalled") if params["name"] == BINDING => {
                let payload = params["payload"].as_str().unwrap_or_default();
                let mut state = lock(&page.state);
                if let Some(cursor) = page_cursor(payload) {
                    state.cursor = cursor;
                } else if let Some(event) = page_event(payload)
                    && state.events.len() < MAX_EVENTS
                {
                    state.events.push(event);
                }
            }
            // An `alert` would otherwise freeze the page: nobody can see it.
            Some("Page.javascriptDialogOpening") => {
                self.connection.send(
                    session,
                    "Page.handleJavaScriptDialog",
                    json!({ "accept": false }),
                )?;
            }
            _ => {}
        }
        Ok(())
    }

    /// Gives every open page the reason the browser was lost.
    pub fn report(&self, error: &str) {
        for page in self.pages.values() {
            lock(&page.state).error = Some(error.to_owned());
        }
    }

    /// Asks the browser to exit and waits until it has: a browser that closes
    /// itself leaves nothing writing to its profile.
    pub fn quit(&mut self, process: &Mutex<browser::Process>) {
        if self
            .connection
            .send(None, "Browser.close", json!({}))
            .is_err()
        {
            return;
        }
        for _ in 0..100 {
            match lock(process).child.as_mut().map(Child::try_wait) {
                Some(Ok(None)) => {}
                _ => break,
            }
            // Reading also paces the loop.
            if self.connection.read().is_err() {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

fn set_size(
    connection: &mut Connection,
    session: &str,
    [width, height]: [u32; 2],
) -> Result<(), String> {
    connection.send(
        Some(session),
        "Emulation.setDeviceMetricsOverride",
        json!({ "width": width, "height": height, "deviceScaleFactor": 1, "mobile": false }),
    )?;
    Ok(())
}

fn mouse(event: Mouse) -> Value {
    match event {
        Mouse::Move { x, y, held } => json!({
            "type": "mouseMoved", "x": x, "y": y,
            "button": if held { "left" } else { "none" }, "buttons": u8::from(held),
        }),
        Mouse::Press { x, y } => json!({
            "type": "mousePressed", "x": x, "y": y,
            "button": "left", "buttons": 1, "clickCount": 1,
        }),
        Mouse::Release { x, y } => json!({
            "type": "mouseReleased", "x": x, "y": y,
            "button": "left", "buttons": 0, "clickCount": 1,
        }),
        Mouse::Wheel { x, y, dx, dy } => json!({
            "type": "mouseWheel", "x": x, "y": y, "deltaX": dx, "deltaY": dy,
        }),
    }
}

/// Decodes a base64 PNG screencast frame to RGBA.
fn decode(data: &str) -> Option<Frame> {
    let bytes = STANDARD.decode(data).ok()?;
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut pixels).ok()?;
    pixels.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => pixels,
        png::ColorType::Rgb => pixels
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        _ => return None,
    };
    Some(Frame {
        width: info.width,
        height: info.height,
        rgba,
    })
}
