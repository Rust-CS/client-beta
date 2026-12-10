//! Prevent multiple interactive RustClient processes on the same Linux account.

use std::{
    fs::{self, File, OpenOptions},
    io::{IsTerminal, Read, Write},
    path::PathBuf,
    process::Command,
};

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
    let home = std::env::var_os("HOME")
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "HOME is unset"))?;
    let dir = PathBuf::from(home).join(".cache/rustclient");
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
