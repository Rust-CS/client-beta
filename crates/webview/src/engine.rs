//! The thread that owns the browser process and feeds it commands.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::session::{Browser, NewPage};
use crate::{Command, Mode, browser, lock};

pub const TURNED_OFF: &str = "the browser is turned off";

struct Engine<'a> {
    cache: Option<PathBuf>,
    process: &'a Mutex<browser::Process>,
    browser: Option<Browser>,
    mode: Mode,
}

pub fn run(
    cache: Option<PathBuf>,
    idle: Duration,
    commands: &Receiver<Command>,
    process: &Arc<Mutex<browser::Process>>,
) {
    let mut engine = Engine {
        cache,
        process,
        browser: None,
        mode: Mode::default(),
    };
    loop {
        // With no page open there is nothing to read from the browser.
        let command = if engine.browser.is_none() {
            let Ok(command) = commands.recv() else {
                break;
            };
            Some(command)
        } else if engine.mode != Mode::Always && engine.browser.as_ref().is_some_and(Browser::idle)
        {
            match commands.recv_timeout(idle) {
                Ok(command) => Some(command),
                Err(RecvTimeoutError::Timeout) => {
                    engine.close();
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else if engine.browser.as_ref().is_some_and(Browser::idle) {
            let Ok(command) = commands.recv() else {
                break;
            };
            Some(command)
        } else {
            match commands.try_recv() {
                Ok(command) => Some(command),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => break,
            }
        };
        match command {
            Some(Command::Mode(mode)) => engine.set_mode(mode),
            Some(Command::Warm) => engine.warm(),
            Some(Command::Open(page)) => engine.open(page),
            Some(Command::Input(id, input)) => engine.with(|browser| browser.input(id, input)),
            Some(Command::Close(id)) => engine.with(|browser| browser.close_page(id)),
            Some(Command::Quit) => break,
            None => engine.with(Browser::pump),
        }
    }
    engine.close();
}

impl Engine<'_> {
    /// The running browser, started first if there is none.
    fn started(&mut self) -> Result<&mut Browser, String> {
        if self.browser.is_none() {
            // Whatever is left of a browser that failed.
            lock(self.process).stop();
            self.browser = Some(Browser::start(self.cache.as_deref(), self.process)?);
        }
        self.browser.as_mut().ok_or_else(|| "no browser".to_owned())
    }

    fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        match mode {
            Mode::Always => self.warm(),
            Mode::Off => {
                if let Some(browser) = &self.browser {
                    browser.report(TURNED_OFF);
                }
                self.close();
            }
            Mode::OnDemand => {}
        }
    }

    fn warm(&mut self) {
        if self.mode != Mode::Off
            && let Err(error) = self.started().map(drop)
        {
            eprintln!("webview: {error}");
        }
    }

    /// Ends the browser, if one runs, and removes its profile.
    fn close(&mut self) {
        if let Some(mut browser) = self.browser.take() {
            browser.quit(self.process);
        }
        lock(self.process).stop();
    }

    fn open(&mut self, page: NewPage) {
        let mut result = self.started().and_then(|browser| browser.open(&page));
        if result.is_err() {
            // The browser may have died while nobody was looking: once more.
            self.fail("the browser stopped");
            result = self.started().and_then(|browser| browser.open(&page));
        }
        if let Err(error) = result {
            lock(&page.state).error = Some(error.clone());
            self.fail(&error);
        }
    }

    fn with(&mut self, step: impl FnOnce(&mut Browser) -> Result<(), String>) {
        if let Some(browser) = &mut self.browser
            && let Err(error) = step(browser)
        {
            eprintln!("webview: {error}");
            self.fail(&error);
        }
    }

    /// Drops a broken browser and tells its pages why.
    fn fail(&mut self, error: &str) {
        if let Some(browser) = self.browser.take() {
            browser.report(error);
        }
        lock(self.process).stop();
    }
}
