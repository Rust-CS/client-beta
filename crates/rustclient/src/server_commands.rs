//! What a game server may make the client do through `svc_stufftext`.
//!
//! The policy is default-deny: only the commands listed in [`parse`] ever run,
//! each one of a batched line on its own, so nothing rides along behind an
//! allowed command and a command added to the console later is not exposed to
//! servers by accident. Binds, cvars, `exec`, `quit` and the like stay local.

use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

/// Server-initiated joins allowed within [`WINDOW`], against redirect loops.
const BURST: usize = 3;
const WINDOW: Duration = Duration::from_secs(60);
const MAX_LENGTH: usize = 512;

#[derive(Debug, PartialEq, Eq)]
pub enum ServerCommand {
    /// `cmd …`: sent back to the same server.
    Forward(String),
    Echo(String),
    /// `spk`, `speak`, `play` and `stopsound`: plays on this machine only.
    Sound(String),
    /// `messagemode` and `messagemode2`: opens a line to type in. With a
    /// command, as in `messagemode amx_login`, what is typed goes to the
    /// server as that command's argument and nowhere else.
    Chat(String),
    /// `fullserverinfo`: the engine's note of what the server is, which
    /// asks nothing of this client.
    Ignored,
    Reconnect,
    Connect(SocketAddr),
    Blocked(String),
}

/// Splits on newlines, and on semicolons outside quotes, like the engine.
fn split(text: &str) -> impl Iterator<Item = &str> {
    let mut quoted = false;
    text.split(move |c: char| {
        match c {
            '"' => quoted = !quoted,
            '\n' | '\r' | '\0' => {
                quoted = false;
                return true;
            }
            ';' => return !quoted,
            _ => {}
        }
        false
    })
    .map(str::trim)
    .filter(|command| !command.is_empty())
}

pub fn parse(text: &str) -> Vec<ServerCommand> {
    split(text).map(command).collect()
}

fn command(line: &str) -> ServerCommand {
    let blocked = || ServerCommand::Blocked(line.chars().take(128).collect());
    if line.len() > MAX_LENGTH || line.chars().any(char::is_control) {
        return blocked();
    }
    let (name, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let rest = rest.trim();
    match name.to_ascii_lowercase().as_str() {
        "cmd" if !rest.is_empty() => ServerCommand::Forward(rest.into()),
        "echo" => ServerCommand::Echo(rest.trim_matches('"').into()),
        "spk" | "speak" | "play" if !rest.is_empty() => ServerCommand::Sound(line.into()),
        "stopsound" if rest.is_empty() => ServerCommand::Sound(line.into()),
        "mp3"
            if matches!(
                rest.split_whitespace().next(),
                Some("play" | "loop" | "stop")
            ) =>
        {
            ServerCommand::Sound(line.into())
        }
        "fullserverinfo" => ServerCommand::Ignored,
        mode @ ("messagemode" | "messagemode2") => match rest.trim_matches('"').trim() {
            "" => ServerCommand::Chat(mode.into()),
            // Any line: it only ever goes back to this server.
            to => ServerCommand::Chat(format!("{mode} {to}")),
        },
        "reconnect" if rest.is_empty() => ServerCommand::Reconnect,
        "connect" => crate::settings::parse_address(rest.trim_matches('"'))
            .map_or_else(|_| blocked(), ServerCommand::Connect),
        _ => blocked(),
    }
}

fn is_local(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified()
        }
        IpAddr::V6(ip) => {
            ip.is_loopback()
                || ip.is_unique_local()
                || ip.is_unicast_link_local()
                || ip.is_unspecified()
        }
    }
}

/// Whether the server at `from` may send the player to `to` now. `history`
/// holds the earlier server-initiated joins and records this one.
pub fn allow_join(
    from: SocketAddr,
    to: SocketAddr,
    history: &mut Vec<Instant>,
    now: Instant,
) -> Result<(), &'static str> {
    // A public server must not point the client into the player's own network.
    if is_local(to.ip()) && !is_local(from.ip()) {
        return Err("a public server cannot redirect to a local address");
    }
    history.retain(|&at| now.duration_since(at) < WINDOW);
    if history.len() >= BURST {
        return Err("too many redirects");
    }
    history.push(now);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ServerCommand::*;

    #[test]
    fn music_and_the_server_info_are_not_blocked() {
        assert_eq!(
            parse("mp3 play sound/a.mp3; mp3 stop; fullserverinfo \"\\*gamedir\\cstrike\""),
            [
                Sound("mp3 play sound/a.mp3".into()),
                Sound("mp3 stop".into()),
                Ignored,
            ]
        );
        assert_eq!(parse("mp3 eject"), [Blocked("mp3 eject".into())]);
    }

    #[test]
    fn a_server_may_open_the_chat_line_but_say_nothing_in_it() {
        assert_eq!(
            parse("messagemode; MessageMode2; messagemode auth_login_in"),
            [
                Chat("messagemode".into()),
                Chat("messagemode2".into()),
                Chat("messagemode auth_login_in".into()),
            ]
        );
        // Quoted or not, with spaces, any letters; a `;` in quotes stays in.
        assert_eq!(
            parse("messagemode \"say /Pm 5\"; messagemode _Пароль-1; messagemode \"a;quit\""),
            [
                Chat("messagemode say /Pm 5".into()),
                Chat("messagemode _Пароль-1".into()),
                Chat("messagemode a;quit".into()),
            ]
        );
        assert_eq!(
            parse("messagemode2 \"say /x\""),
            [Chat("messagemode2 say /x".into())]
        );
    }

    #[test]
    fn only_listed_commands_pass_and_batches_are_checked_one_by_one() {
        assert_eq!(
            parse("echo hi;bind x quit\nCMD say \"a;b\"; retry\ndisconnect"),
            [
                Echo("hi".into()),
                Blocked("bind x quit".into()),
                Forward("say \"a;b\"".into()),
                Blocked("retry".into()),
                Blocked("disconnect".into()),
            ]
        );
        // An open quote does not carry over to the next line.
        assert_eq!(parse("echo \"\nquit")[1], Blocked("quit".into()));
        assert_eq!(
            parse("connect \"1.2.3.4:27016\""),
            [Connect("1.2.3.4:27016".parse().unwrap())]
        );
    }

    #[test]
    fn redirects_are_limited() {
        let public: SocketAddr = "8.8.8.8:27015".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:27015".parse().unwrap();
        let (mut history, now) = (Vec::new(), Instant::now());
        assert!(allow_join(public, local, &mut history, now).is_err());
        assert!(allow_join(local, local, &mut history, now).is_ok());
        assert!(allow_join(public, public, &mut history, now).is_ok());
        assert!(allow_join(public, public, &mut history, now).is_ok());
        assert!(allow_join(public, public, &mut history, now).is_err());
        assert!(allow_join(public, public, &mut history, now + WINDOW).is_ok());
    }
}
