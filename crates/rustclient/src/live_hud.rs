//! Text notifications, chat and the player list for a live session.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant};

use protocol::client::Client;
use protocol::temp_entity::TextMessage;

use crate::demo_player::info_value;
use crate::game_files::GameFiles;
use crate::hud::{HUD_COLOR, HudRect, text};

struct Notice {
    text: String,
    expires: Instant,
}

#[derive(Default)]
struct Score {
    team: String,
    frags: i16,
    deaths: i16,
}

pub struct LiveHud {
    titles: HashMap<String, String>,
    feed: VecDeque<Notice>,
    center: Option<Notice>,
    channels: BTreeMap<u8, (TextMessage, Notice)>,
    scores: BTreeMap<u8, Score>,
    pub chat: Option<String>,
    pub scoreboard: bool,
}

impl LiveHud {
    pub fn new(files: &GameFiles) -> Self {
        let mut titles = HashMap::new();
        if let Some(bytes) = files.find("titles.txt").and_then(|p| std::fs::read(p).ok()) {
            let source = String::from_utf8_lossy(&bytes);
            let mut key = "";
            let mut body = None::<String>;
            for line in source.lines().map(str::trim) {
                match line {
                    "{" => body = Some(String::new()),
                    "}" => {
                        if let Some(body) = body.take() {
                            titles.insert(key.to_owned(), body.trim_end().to_owned());
                        }
                    }
                    line if body.is_some() => {
                        let body = body.as_mut().unwrap();
                        body.push_str(line);
                        body.push('\n');
                    }
                    line if !line.is_empty() && !line.starts_with(['/', '$']) => key = line,
                    _ => {}
                }
            }
        }
        if let Some(bytes) = files
            .find("resource/cstrike_english.txt")
            .and_then(|path| std::fs::read(path).ok())
        {
            let words: Vec<_> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect();
            for line in String::from_utf16_lossy(&words).lines() {
                let mut parts = line.trim_start().split('"');
                if let (Some(""), Some(key), Some(_), Some(value)) =
                    (parts.next(), parts.next(), parts.next(), parts.next())
                {
                    titles.insert(key.to_owned(), value.replace(r"\n", "\n"));
                }
            }
        }
        Self {
            titles,
            feed: VecDeque::new(),
            center: None,
            channels: BTreeMap::new(),
            scores: BTreeMap::new(),
            chat: None,
            scoreboard: false,
        }
    }

    fn title<'a>(&'a self, text: &'a str) -> &'a str {
        let find = |text: &'a str| {
            text.strip_prefix('#')
                .and_then(|key| self.titles.get(key).map(String::as_str))
                .unwrap_or(text)
        };
        find(find(text))
    }

    pub fn print(&mut self, message: &str, center: bool) {
        let message = self.title(message.trim());
        let text: String = message
            .chars()
            .filter(|&c| !c.is_control() || c == '\n')
            .take(512)
            .collect();
        if text.is_empty() {
            return;
        }
        let notice = Notice {
            text,
            expires: Instant::now() + Duration::from_secs(if center { 5 } else { 10 }),
        };
        if center {
            self.center = Some(notice);
        } else {
            self.feed.push_back(notice);
            if self.feed.len() > 5 {
                self.feed.pop_front();
            }
        }
    }

    pub fn timed_text(&mut self, message: TextMessage) {
        let expires = Instant::now()
            + Duration::from_secs_f32((message.fade_in + message.hold + message.fade_out).max(0.1));
        let notice = Notice {
            text: message.text.clone(),
            expires,
        };
        self.channels.insert(message.channel, (message, notice));
    }

    pub fn user_message(&mut self, name: &str, data: &[u8], client: &Client) {
        let Some((&first, rest)) = data.split_first() else {
            return;
        };
        let strings = || rest.split(|&byte| byte == 0).map(String::from_utf8_lossy);
        match name {
            "TextMsg" => {
                let mut fields = strings();
                if let Some(template) = fields.next() {
                    let template = self.title(&template);
                    let args: Vec<_> = fields.take(4).collect();
                    let mut message = String::new();
                    for (index, part) in template.split("%s").enumerate() {
                        let (argument, part) = match part.as_bytes().first() {
                            Some(digit @ b'1'..=b'4') if index > 0 => {
                                (usize::from(*digit - b'1'), &part[1..])
                            }
                            _ => (index.saturating_sub(1), part),
                        };
                        if index > 0
                            && let Some(value) = args.get(argument)
                        {
                            message.push_str(self.title(value.trim()));
                        }
                        message.push_str(part);
                    }
                    self.print(&message, first == 4);
                }
            }
            "SayText" => {
                let mut fields = strings();
                if let Some(format) = fields.next() {
                    if format.starts_with("#Cstrike_Chat_") {
                        let supplied = fields.next().unwrap_or_default();
                        let sender = if supplied.is_empty() {
                            player_name(client, first).unwrap_or("Player")
                        } else {
                            &supplied
                        };
                        let message = fields.next().unwrap_or_default();
                        let prefix = if format.contains("Dead") {
                            "*DEAD* "
                        } else if format.ends_with("Spec") {
                            "*SPEC* "
                        } else {
                            ""
                        };
                        self.print(&format!("{prefix}{sender}: {message}"), false);
                    } else {
                        self.print(&format, false);
                    }
                }
            }
            "HudText" | "HudTextPro" => {
                let text = data.split(|&byte| byte == 0).next().unwrap_or_default();
                self.print(&String::from_utf8_lossy(text), true);
            }
            "ScoreInfo" if first > 0 => {
                if let [f0, f1, d0, d1, _, _, t0, t1] = rest {
                    let score = self.scores.entry(first).or_default();
                    score.frags = i16::from_le_bytes([*f0, *f1]);
                    score.deaths = i16::from_le_bytes([*d0, *d1]);
                    if score.team.is_empty() {
                        score.team = match i16::from_le_bytes([*t0, *t1]) {
                            1 => "TERRORIST",
                            2 => "CT",
                            3 => "SPECTATOR",
                            _ => "",
                        }
                        .to_owned();
                    }
                }
            }
            "TeamInfo" if first > 0 => {
                self.scores.entry(first).or_default().team =
                    strings().next().unwrap_or_default().into_owned();
            }
            _ => {}
        }
    }

    /// Name, team, frags and deaths for the Current Players dialog.
    pub fn roster(&self, client: &Client) -> Vec<(String, String, i16, i16)> {
        let mut rows: Vec<_> = self
            .scores
            .iter()
            .filter_map(|(&id, score)| {
                Some((
                    player_name(client, id)?.to_owned(),
                    score.team.clone(),
                    score.frags,
                    score.deaths,
                ))
            })
            .collect();
        rows.sort_by(|a, b| {
            (&a.1, std::cmp::Reverse(a.2), &a.0).cmp(&(&b.1, std::cmp::Reverse(b.2), &b.0))
        });
        rows
    }

    pub fn draw(&self, size: [f32; 2], client: &Client, rects: &mut Vec<HudRect>) {
        let now = Instant::now();
        let scale = (size[1] / 420.0).round().max(1.0);
        let margin = 12.0 * scale;
        let line = 10.0 * scale;
        let columns = ((size[0] - 2.0 * margin) / (6.0 * scale)).max(1.0) as usize;
        let mut label = |value: &str, x: Option<f32>, y: f32, color| {
            for (row, value) in value.lines().enumerate() {
                let value: String = value.chars().take(columns).collect();
                let x = x.unwrap_or((size[0] - value.chars().count() as f32 * 6.0 * scale) * 0.5);
                text(rects, &value, [x, y + row as f32 * line], scale, color);
            }
        };
        for (row, value) in self
            .feed
            .iter()
            .filter(|msg| msg.expires > now)
            .flat_map(|msg| msg.text.lines())
            .rev()
            .take(6)
            .enumerate()
        {
            label(
                value,
                Some(margin),
                size[1] * 0.78 - row as f32 * line,
                HUD_COLOR,
            );
        }
        if let Some(chat) = &self.chat {
            let tail: String = chat
                .chars()
                .rev()
                .take(columns.saturating_sub(6))
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            label(
                &format!("Say: {tail}_"),
                Some(margin),
                size[1] * 0.81,
                [1.0; 4],
            );
        }
        if let Some(msg) = self.center.as_ref().filter(|msg| msg.expires > now) {
            label(&msg.text, None, size[1] * 0.34, HUD_COLOR);
        }
        for (message, notice) in self.channels.values().filter(|(_, msg)| msg.expires > now) {
            let [x, y] = message.position;
            let x = (x >= 0.0).then_some(x * size[0]);
            let y = if y < 0.0 { 0.5 } else { y };
            let [r, g, b, _] = message.color.map(|n| f32::from(n) / 255.0);
            label(&notice.text, x, y * size[1], [r, g, b, 1.0]);
        }
        if self.scoreboard {
            self.draw_scores(size, client, rects);
        }
    }

    fn draw_scores(&self, size: [f32; 2], client: &Client, rects: &mut Vec<HudRect>) {
        let scale = (size[1] / 420.0)
            .round()
            .max(1.0)
            .min((size[0] / 288.0).max(1.0));
        let width = 288.0 * scale;
        let x = (size[0] - width) * 0.5;
        let y = size[1] * 0.12;
        let max_rows = ((size[1] * 0.75 / scale - 24.0) / 10.0).max(0.0) as usize;
        let mut rows: Vec<_> = self
            .scores
            .iter()
            .filter_map(|(&id, score)| Some((id, player_name(client, id)?, score)))
            .collect();
        rows.sort_by_key(|(id, _, score)| (&score.team, std::cmp::Reverse(score.frags), *id));
        rows.truncate(max_rows);
        rects.push(HudRect {
            min: [x, y],
            max: [x + width, y + (24.0 + 10.0 * rows.len() as f32) * scale],
            color: [0.02, 0.03, 0.04, 0.92],
        });
        let mut row =
            |value: &str, y: f32, color| text(rects, value, [x + 8.0 * scale, y], scale, color);
        row(
            "PLAYER             TEAM         KILLS DEATHS",
            y + 6.0 * scale,
            HUD_COLOR,
        );
        for (index, (_, name, score)) in rows.into_iter().enumerate() {
            let color = match score.team.as_str() {
                "CT" => [0.55, 0.78, 1.0, 1.0],
                "TERRORIST" => [1.0, 0.60, 0.48, 1.0],
                _ => [0.85, 0.85, 0.85, 1.0],
            };
            row(
                &format!(
                    "{name:18.18} {:12.12} {:>5} {:>6}",
                    score.team, score.frags, score.deaths
                ),
                y + (18.0 + index as f32 * 10.0) * scale,
                color,
            );
        }
    }
}

fn player_name(client: &Client, id: u8) -> Option<&str> {
    let info = client.user_info.get(&id.checked_sub(1)?)?;
    info_value(info, "name").filter(|name| !name.is_empty())
}

pub fn say_command(input: &str) -> Option<String> {
    let clean: String = input
        .chars()
        .filter(|&c| !c.is_control() && !matches!(c, '"' | '\\' | ';'))
        .collect();
    let clean = clean.trim();
    (!clean.is_empty()).then(|| format!("say \"{clean}\""))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn roster_lists_scored_players_by_team() {
        let mut hud = LiveHud::new(&GameFiles::for_game_dir(Path::new("missing/cstrike")));
        let mut client = Client::default();
        client.user_info.insert(0, r"\name\Alice".to_owned());
        client.user_info.insert(1, r"\name\Bob".to_owned());
        hud.scores.insert(
            1,
            Score {
                team: "CT".into(),
                frags: 3,
                deaths: 1,
            },
        );
        hud.scores.insert(
            2,
            Score {
                team: "TERRORIST".into(),
                frags: 5,
                deaths: 2,
            },
        );
        let roster = hud.roster(&client);
        assert_eq!(
            roster,
            [
                ("Alice".into(), "CT".into(), 3, 1),
                ("Bob".into(), "TERRORIST".into(), 5, 2),
            ]
        );
    }

    #[test]
    fn formats_server_text_and_chat() {
        let mut hud = LiveHud::new(&GameFiles::for_game_dir(Path::new("missing/cstrike")));
        hud.titles
            .insert("Notice".to_owned(), "%s2: %s1".to_owned());
        let mut client = Client::default();
        client.user_info.insert(0, r"\name\RustPlayer".to_owned());

        hud.user_message("TextMsg", b"\x04#Notice\0Now\0Round\0", &client);
        assert_eq!(hud.center.as_ref().unwrap().text, "Round: Now");
        hud.user_message("SayText", b"\x01#Cstrike_Chat_All\0\0Hello!\n\0", &client);
        assert_eq!(hud.feed.back().unwrap().text, "RustPlayer: Hello!");
        hud.user_message("HudText", b"Find cover\0\x01", &client);
        assert_eq!(hud.center.as_ref().unwrap().text, "Find cover");
        assert_eq!(
            say_command(" hello; \"there\" "),
            Some("say \"hello there\"".into())
        );
    }

    #[test]
    fn score_numbers_are_signed_and_team_info_sets_the_team() {
        let mut hud = LiveHud::new(&GameFiles::for_game_dir(Path::new("missing/cstrike")));
        let client = Client::default();
        hud.user_message("ScoreInfo", b"\x01\xff\xff\x02\0\0\0\x02\0", &client);
        hud.user_message("TeamInfo", b"\x01TERRORIST\0", &client);
        let score = &hud.scores[&1];
        assert_eq!(
            (&*score.team, score.frags, score.deaths),
            ("TERRORIST", -1, 2)
        );
    }
}
