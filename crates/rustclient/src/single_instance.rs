//! Prevent multiple interactive RustClient processes on the same Linux account.
//! A later launch hands what it was asked for to the one running, over a
//! socket only this user can reach.

use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, IsTerminal, Read, Write},
    net::SocketAddr,
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    thread,
    time::Duration,
};

/// What a later launch asks of the running client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// Only to show itself.
    Open,
    Connect(SocketAddr),
}

impl Request {
    fn line(self) -> String {
        match self {
            Self::Open => "open".into(),
            Self::Connect(address) => format!("connect {address}"),
        }
    }

    fn parse(line: &str) -> Option<Self> {
        match line.trim().split_once(' ') {
            None if line.trim() == "open" => Some(Self::Open),
            Some(("connect", address)) => address.parse().ok().map(Self::Connect),
            _ => None,
        }
    }
}

static REQUESTS: Mutex<Vec<Request>> = Mutex::new(Vec::new());

/// The latest request of a later launch, if any came since the last call.
pub fn take() -> Option<Request> {
    let mut requests = REQUESTS.lock().ok()?;
    let latest = requests.pop();
    requests.clear();
    latest
}

fn cache_dir() -> std::io::Result<PathBuf> {
    let home = std::env::var_os("HOME")
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "HOME is unset"))?;
    Ok(PathBuf::from(home).join(".cache/rustclient"))
}

/// Takes requests on `path` until the process ends.
fn listen(path: &Path) -> std::io::Result<()> {
    // Left by a client that did not end cleanly: the lock is ours now.
    let _ = fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    thread::Builder::new()
        .name("instance".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                let mut line = String::new();
                if BufReader::new(stream.take(128))
                    .read_line(&mut line)
                    .is_ok()
                    && let Some(request) = Request::parse(&line)
                    && let Ok(mut requests) = REQUESTS.lock()
                {
                    requests.push(request);
                }
            }
        })?;
    Ok(())
}

/// Sends `request` to the running client.
pub fn hand_over(request: Request) -> std::io::Result<()> {
    let mut stream = UnixStream::connect(cache_dir()?.join("instance.sock"))?;
    writeln!(stream, "{}", request.line())
}

pub enum Acquire {
    Primary(InstanceLock),
    AlreadyRunning,
}

pub struct InstanceLock {
    path: PathBuf,
    _file: File,
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub fn acquire() -> std::io::Result<Acquire> {
    let dir = cache_dir()?;
    fs::create_dir_all(&dir)?;
    let path = dir.join("instance.lock");

    for _ in 0..2 {
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(error) =
                    writeln!(file, "{}", std::process::id()).and_then(|()| file.sync_all())
                {
                    let _ = fs::remove_file(&path);
                    return Err(error);
                }
                if let Err(error) = listen(&dir.join("instance.sock")) {
                    eprintln!("Later launches cannot reach this one: {error}");
                }
                return Ok(Acquire::Primary(InstanceLock { path, _file: file }));
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                if lock_owner_is_running(&path)? {
                    return Ok(Acquire::AlreadyRunning);
                }
                match fs::remove_file(&path) {
                    Ok(()) => continue,
                    Err(remove_error) if remove_error.kind() == std::io::ErrorKind::NotFound => {
                        continue;
                    }
                    Err(remove_error) => return Err(remove_error),
                }
            }
            Err(error) => return Err(error),
        }
    }

    // Another launcher won the race while a stale lock was being removed.
    if lock_owner_is_running(&path)? {
        Ok(Acquire::AlreadyRunning)
    } else {
        Err(std::io::Error::other("could not acquire the instance lock"))
    }
}

fn lock_owner_is_running(path: &PathBuf) -> std::io::Result<bool> {
    let mut contents = String::new();
    match File::open(path) {
        Ok(mut file) => {
            file.read_to_string(&mut contents)?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    }
    let Some(pid) = contents.trim().parse::<u32>().ok().filter(|pid| *pid != 0) else {
        return Ok(false);
    };
    Ok(PathBuf::from(format!("/proc/{pid}")).exists())
}

pub fn show_already_running() {
    const MESSAGE: &str = "RustClient is already running.";

    if std::io::stdout().is_terminal() || std::io::stderr().is_terminal() {
        eprintln!("{MESSAGE}");
        return;
    }

    if Command::new("zenity")
        .args(["--error", "--title=RustClient", "--text", MESSAGE])
        .spawn()
        .is_ok()
    {
        return;
    }
    if Command::new("kdialog")
        .args(["--error", MESSAGE, "RustClient"])
        .spawn()
        .is_ok()
    {
        return;
    }
    if Command::new("notify-send")
        .args(["RustClient", MESSAGE])
        .spawn()
        .is_ok()
    {
        return;
    }

    eprintln!("{MESSAGE}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_reads_back_and_nothing_else_does() {
        for request in [
            Request::Open,
            Request::Connect("8.8.8.8:27015".parse().unwrap()),
            Request::Connect("[2001:4860:4860::8888]:27015".parse().unwrap()),
        ] {
            assert_eq!(
                Request::parse(&format!("{}\n", request.line())),
                Some(request)
            );
        }
        for line in ["", "quit", "connect", "connect host", "open now"] {
            assert_eq!(Request::parse(line), None, "{line}");
        }
    }
}
