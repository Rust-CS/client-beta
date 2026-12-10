use std::io::{self, ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::SyncSender;
use std::time::Duration;

use discord_rich_presence::{DiscordIpc, activity::Activity, error::Error};
use serde_json::{Value, json};

use super::parse_join_secret;

const MAX_FRAME: usize = 256 * 1024;

pub(super) struct DiscordIpcClient {
    app_id: String,
    socket: Option<UnixStream>,
    incoming: Vec<u8>,
}

impl DiscordIpcClient {
    pub(super) fn new(app_id: &str) -> Self {
        Self {
            app_id: app_id.to_owned(),
            socket: None,
            incoming: Vec::new(),
        }
    }

    pub(super) fn subscribe_to_joins(&mut self) -> Result<(), Error> {
        self.send(
            json!({
                "cmd": "SUBSCRIBE",
                "evt": "ACTIVITY_JOIN",
                "nonce": "rustclient-activity-join"
            }),
            1,
        )
    }

    pub(super) fn set_join_activity(&mut self, activity: Activity<'_>) -> Result<(), Error> {
        let mut payload = json!(activity);
        payload["party"]["privacy"] = json!(1);
        payload["supported_platforms"] = json!(["desktop"]);
        self.send(
            json!({
                "cmd": "SET_ACTIVITY",
                "args": {"pid": std::process::id(), "activity": payload},
                "nonce": "rustclient-join-presence"
            }),
            1,
        )
    }

    pub(super) fn poll_joins(&mut self, joins: &SyncSender<SocketAddr>) -> io::Result<()> {
        let socket = self.socket.as_mut().ok_or(ErrorKind::NotConnected)?;
        socket.set_nonblocking(true)?;
        let mut chunk = [0; 8192];
        let result = socket.read(&mut chunk);
        socket.set_nonblocking(false)?;
        match result {
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(n) => self.incoming.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
            Err(e) => return Err(e),
        }

        let mut remaining = self.incoming.as_slice();
        let mut pings = Vec::new();
        while let Some((opcode, payload, rest)) = frame(remaining)? {
            remaining = rest;
            match opcode {
                1 => {
                    let Ok(event) = serde_json::from_slice::<Value>(payload) else {
                        continue;
                    };
                    if event["cmd"] == "DISPATCH"
                        && event["evt"] == "ACTIVITY_JOIN"
                        && let Some(address) =
                            event["data"]["secret"].as_str().and_then(parse_join_secret)
                    {
                        let _ = joins.try_send(address);
                    }
                }
                2 => return Err(ErrorKind::ConnectionAborted.into()),
                3 => pings.push(payload.to_vec()),
                _ => {}
            }
        }
        let consumed = self.incoming.len() - remaining.len();
        self.incoming.drain(..consumed);
        for ping in pings {
            socket.write_all(&4_u32.to_le_bytes())?;
            socket.write_all(&(ping.len() as u32).to_le_bytes())?;
            socket.write_all(&ping)?;
        }
        Ok(())
    }
}

fn frame(buffer: &[u8]) -> io::Result<Option<(u32, &[u8], &[u8])>> {
    let Some(header) = buffer.first_chunk::<8>() else {
        return Ok(None);
    };
    let opcode = u32::from_le_bytes(header[..4].try_into().unwrap());
    let size = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
    if size > MAX_FRAME {
        return Err(ErrorKind::InvalidData.into());
    }
    let Some(payload) = buffer.get(8..8 + size) else {
        return Ok(None);
    };
    Ok(Some((opcode, payload, &buffer[8 + size..])))
}

impl DiscordIpc for DiscordIpcClient {
    fn get_client_id(&self) -> &str {
        &self.app_id
    }

    fn connect_ipc(&mut self) -> Result<(), Error> {
        let dirs = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .chain([PathBuf::from("/tmp")]);
        let subdirs = [
            "",
            "app/com.discordapp.Discord",
            "app/dev.vencord.Vesktop",
            ".flatpak/com.discordapp.Discord/xdg-run",
            ".flatpak/dev.vencord.Vesktop/xdg-run",
            "snap.discord",
            "snap.discord-canary",
        ];
        for dir in dirs {
            for index in 0..10 {
                let name = format!("discord-ipc-{index}");
                for subdir in subdirs {
                    let path = dir.join(Path::new(subdir)).join(&name);
                    if let Ok(socket) = UnixStream::connect(path) {
                        let timeout = Some(Duration::from_secs(1));
                        socket.set_read_timeout(timeout).map_err(Error::ReadError)?;
                        socket
                            .set_write_timeout(timeout)
                            .map_err(Error::WriteError)?;
                        self.socket = Some(socket);
                        return Ok(());
                    }
                }
            }
        }
        Err(Error::IPCConnectionFailed)
    }

    fn read(&mut self, buffer: &mut [u8]) -> Result<(), Error> {
        self.socket
            .as_mut()
            .ok_or(Error::NotConnected)?
            .read_exact(buffer)
            .map_err(Error::ReadError)
    }

    fn write(&mut self, buffer: &[u8]) -> Result<(), Error> {
        self.socket
            .as_mut()
            .ok_or(Error::NotConnected)?
            .write_all(buffer)
            .map_err(Error::WriteError)
    }

    fn close(&mut self) -> Result<(), Error> {
        let socket = self.socket.take().ok_or(Error::NotConnected)?;
        socket.shutdown(Shutdown::Both).map_err(Error::WriteError)
    }

    fn send_handshake(&mut self) -> Result<(), Error> {
        self.send(json!({"v": 1, "client_id": self.app_id}), 0)?;
        let mut header = [0; 8];
        self.read(&mut header)?;
        let size = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
        if size > MAX_FRAME {
            return Err(Error::DecodeHeader);
        }
        let mut payload = vec![0; size];
        self.read(&mut payload)?;
        let response: Value =
            serde_json::from_slice(&payload).map_err(|_| Error::JsonParseResponse)?;
        if u32::from_le_bytes(header[..4].try_into().unwrap()) != 1 || response["evt"] != "READY" {
            return Err(Error::IPCConnectionFailed);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn receives_fragmented_invites_and_ignores_local_addresses() {
        let (socket, mut discord) = UnixStream::pair().unwrap();
        let mut ipc = DiscordIpcClient::new(super::super::DEFAULT_APP_ID);
        ipc.socket = Some(socket);
        let (tx, rx) = mpsc::sync_channel(4);
        let dispatch = |secret: &str| {
            let payload = json!({
                "cmd": "DISPATCH",
                "evt": "ACTIVITY_JOIN",
                "data": {"secret": secret}
            })
            .to_string();
            let mut bytes = 1_u32.to_le_bytes().to_vec();
            bytes.extend((payload.len() as u32).to_le_bytes());
            bytes.extend(payload.as_bytes());
            bytes
        };

        let valid = dispatch("rustclient:v1:8.8.8.8:27015");
        discord.write_all(&valid[..5]).unwrap();
        ipc.poll_joins(&tx).unwrap();
        assert!(rx.try_recv().is_err());

        discord.write_all(&valid[5..]).unwrap();
        discord
            .write_all(&dispatch("rustclient:v1:127.0.0.1:27015"))
            .unwrap();
        ipc.poll_joins(&tx).unwrap();
        assert_eq!(rx.try_recv().unwrap(), "8.8.8.8:27015".parse().unwrap());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn publishes_join_data_only_for_joinable_presence() {
        use super::super::{DEFAULT_APP_ID, PresenceSnapshot, send_snapshot};

        let (socket, mut discord) = UnixStream::pair().unwrap();
        discord
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut ipc = DiscordIpcClient::new(DEFAULT_APP_ID);
        ipc.socket = Some(socket);
        let mut read_activity = || {
            let mut header = [0; 8];
            discord.read_exact(&mut header).unwrap();
            let size = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
            let mut payload = vec![0; size];
            discord.read_exact(&mut payload).unwrap();
            serde_json::from_slice::<Value>(&payload).unwrap()["args"]["activity"].clone()
        };

        send_snapshot(
            &mut ipc,
            DEFAULT_APP_ID,
            &PresenceSnapshot {
                party: Some((2, 16)),
                join_address: Some("8.8.8.8:27015".parse().unwrap()),
                ..PresenceSnapshot::default()
            },
        )
        .unwrap();
        let activity = read_activity();
        assert_eq!(activity["secrets"]["join"], "rustclient:v1:8.8.8.8:27015");
        assert_eq!(activity["party"]["size"], json!([2, 16]));
        assert_eq!(activity["party"]["privacy"], 1);
        assert!(activity["party"]["id"].is_string());

        send_snapshot(&mut ipc, DEFAULT_APP_ID, &PresenceSnapshot::default()).unwrap();
        let activity = read_activity();
        assert!(activity.get("secrets").is_none());
        assert!(activity.get("party").is_none());
    }
}
