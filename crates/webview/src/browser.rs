//! Finding, starting and stopping the browser process.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The browser to run: `RUSTCLIENT_BROWSER`, or the first installed one.
pub fn find_browser() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("RUSTCLIENT_BROWSER") {
        let path = PathBuf::from(path);
        return path.is_file().then_some(path);
    }
    installed().into_iter().find(|path| path.is_file())
}

#[cfg(windows)]
fn installed() -> Vec<PathBuf> {
    let roots: Vec<PathBuf> = ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .collect();
    [
        r"Google\Chrome\Application\chrome.exe",
        r"Microsoft\Edge\Application\msedge.exe",
        r"Chromium\Application\chrome.exe",
        r"BraveSoftware\Brave-Browser\Application\brave.exe",
    ]
    .iter()
    .flat_map(|name| roots.iter().map(move |root| root.join(name)))
    .collect()
}

#[cfg(not(windows))]
fn installed() -> Vec<PathBuf> {
    [
        "google-chrome-stable",
        "google-chrome",
        "chromium",
        "chromium-browser",
        "microsoft-edge-stable",
        "brave-browser",
    ]
    .iter()
    .filter_map(|name| on_path(name))
    .collect()
}

#[cfg(not(windows))]
fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|directory| directory.join(name))
        .find(|file| file.is_file())
}

/// The running browser and its profile, shared with the engine's owner so that
/// it can end them when the engine thread cannot.
#[derive(Default)]
pub struct Process {
    pub child: Option<Child>,
    pub profile: Option<PathBuf>,
    /// No browser may be started any more.
    pub quitting: bool,
}

impl Process {
    pub fn stop(&mut self) {
        stop(self.child.take(), self.profile.take());
    }
}

/// Removes profiles of runs that crashed before they could.
#[cfg(target_os = "linux")]
fn remove_stale_profiles() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let owner = name
            .to_str()
            .and_then(|name| name.strip_prefix(PROFILE_PREFIX))
            .and_then(|rest| rest.split('-').next())
            .and_then(|pid| pid.parse::<u32>().ok());
        if let Some(pid) = owner
            && entry.file_type().is_ok_and(|kind| kind.is_dir())
            && !Path::new(&format!("/proc/{pid}")).exists()
        {
            // Another user's directory cannot be removed, and need not be.
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

const PROFILE_PREFIX: &str = "rustclient-web-";

/// Creates an empty profile directory that only this user can read.
pub fn new_profile() -> Result<PathBuf, String> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    #[cfg(target_os = "linux")]
    remove_stale_profiles();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.subsec_nanos());
    let path = std::env::temp_dir().join(format!(
        "{PROFILE_PREFIX}{}-{}-{nanos}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        let mut builder = builder;
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder
    };
    builder
        .create(&path)
        .map_err(|error| format!("browser profile: {error}"))?;
    Ok(path)
}

/// The command that runs `browser`. On Linux the browser is killed with the
/// thread that started it, so a crashed game leaves none behind.
fn launcher(browser: &Path) -> Command {
    #[cfg(target_os = "linux")]
    if let Some(setpriv) = on_path("setpriv") {
        let mut command = Command::new(setpriv);
        command.args(["--pdeathsig", "KILL", "--"]).arg(browser);
        return command;
    }
    Command::new(browser)
}

pub fn start(browser: &Path, profile: &Path, cache: Option<&Path>) -> Result<Child, String> {
    let mut command = launcher(browser);
    command
        .arg("--headless=new")
        .arg("--remote-debugging-port=0")
        .arg(format!("--user-data-dir={}", profile.display()));
    if let Some(cache) = cache {
        command
            .arg(format!("--disk-cache-dir={}", cache.display()))
            .arg(format!("--disk-cache-size={}", 100 * 1024 * 1024));
    }
    command
        .args([
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--disable-background-networking",
            "--disable-component-update",
            "--disable-sync",
            "--mute-audio",
            "about:blank",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    command
        .spawn()
        .map_err(|error| format!("cannot start {}: {error}", browser.display()))
}

/// Waits for the DevTools address the browser prints on start.
pub fn endpoint(stderr: ChildStderr) -> Result<String, String> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        // Keep reading after the address, so the browser never blocks on a
        // full pipe.
        let mut reader = BufReader::new(stderr);
        let mut line = Vec::new();
        while reader
            .read_until(b'\n', &mut line)
            .is_ok_and(|read| read > 0)
        {
            if let Some(url) = String::from_utf8_lossy(&line)
                .trim()
                .strip_prefix("DevTools listening on ")
            {
                let _ = sender.send(url.to_owned());
            }
            line.clear();
        }
    });
    receiver
        .recv_timeout(Duration::from_secs(20))
        .map_err(|_| "the browser did not open its DevTools port".to_owned())
}

pub fn stop(child: Option<Child>, profile: Option<PathBuf>) {
    if let Some(mut child) = child {
        // Both fail only when the process is already gone.
        let _ = child.kill();
        let _ = child.wait();
    }
    if let Some(profile) = profile {
        // Helper processes may still be closing files for a moment.
        for _ in 0..5 {
            if std::fs::remove_dir_all(&profile).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
