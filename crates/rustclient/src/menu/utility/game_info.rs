//! The "Game Info" window of the server browser, with retail Auto-Retry.

use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};

use gui::{
    layout::{Align, Rect},
    widgets::{Paint, Role, Widgets},
};

use super::rect;
use crate::server_browser::{Player, Watch};

pub(super) const SCROLL_IDS: [usize; 3] = [94, 98, 99];
pub(super) const JOIN: usize = 95;
pub(super) const REFRESH: usize = 96;
pub(super) const CLOSE: usize = 97;
pub(super) const RETRY: usize = 64;
pub(super) const ALERT_MODE: usize = 65;
pub(super) const JOIN_MODE: usize = 66;
pub(super) const DRAG: usize = 67;
pub(super) const ADDRESS: usize = 69;
/// Swallows the pointer so rows under the window do not react.
const BODY: usize = 68;

const RETRY_EVERY: Duration = Duration::from_secs(5);
const ROW: f32 = 19.0;
const ROWS_SHOWN: usize = 6;
const WIDTH: f32 = 480.0;
const MUTED: [u8; 4] = [160, 170, 149, 255];
const TEXT: [u8; 4] = [216, 222, 211, 255];
const GOLD: [u8; 4] = [196, 181, 80, 255];

pub(super) struct GameInfo {
    pub watch: Watch,
    /// Moved from the centre by dragging the title bar.
    pub offset: [f32; 2],
    /// Pointer and offset when the title bar was grabbed.
    pub grab: Option<([f32; 2], [f32; 2])>,
    pub scroll: usize,
    /// Anchor and end of the selected part of the address.
    pub selection: (usize, usize),
    pub selecting: bool,
    /// Where the address text starts, as last painted.
    pub address_x: f32,
    pub retry: bool,
    pub auto_join: bool,
    /// A slot opened while Auto-Retry was waiting.
    pub slot_free: bool,
    asked: Instant,
}

impl GameInfo {
    pub fn open(address: SocketAddr) -> std::io::Result<Self> {
        Ok(Self {
            watch: Watch::new(address)?,
            offset: [0.0; 2],
            grab: None,
            scroll: 0,
            selection: (0, 0),
            selecting: false,
            address_x: 0.0,
            retry: false,
            auto_join: false,
            slot_free: false,
            asked: Instant::now(),
        })
    }

    /// The selected bytes of the address, in order.
    pub fn selected(&self) -> std::ops::Range<usize> {
        let (a, b) = self.selection;
        a.min(b)..a.max(b)
    }

    pub fn refresh(&mut self) {
        self.asked = Instant::now();
        self.watch.request();
    }

    pub fn full(&self) -> bool {
        self.watch
            .info
            .as_ref()
            .is_some_and(|(info, _)| info.players >= info.capacity)
    }

    pub fn toggle_retry(&mut self) {
        self.retry = !self.retry;
        self.slot_free = false;
        if self.retry {
            self.refresh();
        }
    }

    /// Reads replies; true when Auto-Retry should join now.
    pub fn poll(&mut self) -> bool {
        let answered = self.watch.poll();
        if self.retry && answered && !self.full() {
            self.retry = false;
            self.slot_free = true;
            return self.auto_join;
        }
        if self.retry && self.asked.elapsed() >= RETRY_EVERY {
            self.refresh();
        }
        false
    }

    pub fn max_scroll(&self) -> usize {
        self.watch.players.len().saturating_sub(ROWS_SHOWN)
    }

    /// Draws over `dialog` and returns the title icon slot.
    pub fn paint(&mut self, ui: &mut Widgets<'_>, dialog: Rect) -> Option<Rect> {
        let height = if self.retry { 497.0 } else { 438.0 };
        let r = rect(
            (dialog.x + (dialog.w - WIDTH) * 0.5 + self.offset[0]).floor(),
            (dialog.y + (dialog.h - 438.0) * 0.5 + self.offset[1]).floor(),
            WIDTH,
            height,
        );
        ui.hit(BODY, r, false, "");
        let (_, icon) = ui.frame_ex(r, "Game Info", (DRAG, Some(CLOSE), None), 1.0, true);

        let field = rect(r.x + 128.0, r.y + 63.0, r.w - 152.0, 24.0);
        ui.fill(field, [62, 70, 55, 255]);
        ui.bevel(field, "textentryborder", true);
        ui.hit(ADDRESS, field, true, "");
        self.address_x = r.x + 131.0;
        let selected = self.selected();
        let info = self.watch.info.as_ref();
        let silent = info.is_none();
        let value = |read: &dyn Fn(&(crate::server_browser::Info, u128)) -> String| {
            info.map_or_else(String::new, read)
        };
        let lines = [
            ("Name:", value(&|(info, _)| info.name.clone())),
            ("IP Address:", self.watch.address.to_string()),
            ("Game:", value(&|(info, _)| info.game.clone())),
            ("Map:", value(&|(info, _)| info.map.clone())),
            (
                "Players:",
                value(&|(info, _)| format!("{} / {}", info.players, info.capacity)),
            ),
            (
                "Valve Anti-Ch.",
                value(&|(info, _)| if info.vac { "Secure" } else { "Not secure" }.into()),
            ),
            ("Latency:", value(&|(_, ping)| ping.to_string())),
        ];
        for (index, (label, value)) in lines.into_iter().enumerate() {
            let y = r.y + 40.0 + index as f32 * 24.0;
            ui.paints.push(Paint::Text(
                rect(r.x + 3.0, y, 120.0, 22.0),
                label.into(),
                MUTED,
                Align::Right,
                Role::Normal,
            ));
            let x = r.x + 128.0 + if index == 1 { 3.0 } else { 0.0 };
            let color = if index == 1 { MUTED } else { TEXT };
            let area = rect(x, y, r.x + r.w - 12.0 - x, 22.0);
            if index == 1 && !selected.is_empty() {
                ui.paints.push(Paint::Selected(
                    area,
                    value,
                    [255; 4],
                    [149, 136, 49, 255],
                    selected.clone(),
                ));
            } else {
                ui.caption(area, &value, color);
            }
        }

        self.table(ui, rect(r.x + 24.0, r.y + 228.0, r.w - 48.0, 138.0));

        let status = if self.slot_free {
            "A player slot is free on this server."
        } else if self.retry && self.auto_join {
            "You will join when a player slot is free."
        } else if self.retry {
            "You will be alerted when a player slot is free."
        } else if self.full() {
            "Could not connect - server is full."
        } else if silent {
            "Waiting for the server to respond..."
        } else {
            ""
        };
        ui.caption(rect(r.x + 26.0, r.y + 371.0, r.w - 52.0, 22.0), status, TEXT);

        let y = r.y + 399.0;
        if self.full() || self.retry {
            let button = rect(r.x + 24.0, y, 104.0, 24.0);
            let label = if self.retry { "" } else { "Auto-Retry" };
            ui.button_enabled(RETRY, button, label, false, "", true, false);
            if self.retry {
                ui.caption(rect(button.x + 6.0, y, button.w, 24.0), "Auto-Retry", GOLD);
            }
        }
        for (id, x, w, label) in [
            (JOIN, 176.0, 92.0, "Join Game"),
            (REFRESH, 280.0, 80.0, "Refresh"),
            (CLOSE, 376.0, 80.0, "Close"),
        ] {
            let button = rect(r.x + x, y, w, 24.0);
            ui.button_enabled(id, button, label, false, "", true, id == JOIN);
        }
        if self.retry {
            radio(
                ui,
                ALERT_MODE,
                rect(r.x + 38.0, r.y + 436.0, r.w - 62.0, 21.0),
                "Alert me when a player slot is available.",
                !self.auto_join,
            );
            radio(
                ui,
                JOIN_MODE,
                rect(r.x + 38.0, r.y + 458.0, r.w - 62.0, 21.0),
                "Join the server as soon as a slot is available.",
                self.auto_join,
            );
        }
        icon
    }

    fn table(&mut self, ui: &mut Widgets<'_>, area: Rect) {
        ui.list_panel(area);
        let inner = area.w - 19.0;
        let widths = [inner - 220.0, 64.0, 156.0];
        let mut x = area.x + 1.0;
        for (title, width) in ["Player Name", "Score", "Time"].into_iter().zip(widths) {
            let cell = rect(x, area.y + 1.0, width, 18.0);
            ui.fill(cell, [76, 88, 68, 255]);
            ui.bevel(cell, "buttonborder", false);
            ui.paints.push(Paint::Text(
                rect(x + 5.0, cell.y, width - 6.0, 18.0),
                title.into(),
                [255; 4],
                Align::Left,
                Role::Small,
            ));
            x += width;
        }
        self.scroll = self.scroll.min(self.max_scroll());
        for (index, player) in self
            .watch
            .players
            .iter()
            .skip(self.scroll)
            .take(ROWS_SHOWN)
            .enumerate()
        {
            let y = area.y + 20.0 + index as f32 * ROW;
            let mut x = area.x + 7.0;
            for (value, width) in cells(player).into_iter().zip(widths) {
                ui.caption(rect(x, y, width - 8.0, ROW), &value, TEXT);
                x += width;
            }
        }
        ui.menu_scroll_bar(
            SCROLL_IDS,
            rect(area.x + area.w - 19.0, area.y + 1.0, 18.0, area.h - 2.0),
            self.scroll,
            ROWS_SHOWN,
            self.watch.players.len().max(ROWS_SHOWN),
        );
    }
}

fn cells(player: &Player) -> [String; 3] {
    let mut name: String = player.name.chars().take(20).collect();
    if name.len() < player.name.len() {
        name.push_str("...");
    }
    [name, player.score.to_string(), duration(player.seconds)]
}

fn duration(seconds: u32) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}h {minutes}m {seconds}s")
    } else if minutes > 0 {
        format!("{minutes}m {seconds}s")
    } else {
        format!("{seconds}s")
    }
}

fn radio(ui: &mut Widgets<'_>, id: usize, r: Rect, label: &str, chosen: bool) {
    ui.hit(id, r, true, "");
    let color = if chosen { GOLD } else { TEXT };
    let y = r.y + ((r.h - 13.0) * 0.5).floor();
    // A 13px ring, one (x, y, width) run per row.
    for (dx, dy, w) in [(4, 0, 5), (2, 1, 2), (9, 1, 2), (4, 12, 5), (2, 11, 2), (9, 11, 2)] {
        ui.fill(rect(r.x + dx as f32, y + dy as f32, w as f32, 1.0), MUTED);
    }
    for (dx, dy, h) in [(0, 4, 5), (1, 2, 2), (1, 9, 2), (12, 4, 5), (11, 2, 2), (11, 9, 2)] {
        ui.fill(rect(r.x + dx as f32, y + dy as f32, 1.0, h as f32), MUTED);
    }
    if chosen {
        ui.fill(rect(r.x + 4.0, y + 5.0, 5.0, 3.0), [255; 4]);
        ui.fill(rect(r.x + 5.0, y + 4.0, 3.0, 5.0), [255; 4]);
    }
    ui.caption(rect(r.x + 18.0, r.y, r.w - 18.0, r.h), label, color);
}

#[cfg(test)]
mod tests {
    #[test]
    fn play_time_reads_like_retail() {
        assert_eq!(super::duration(9), "9s");
        assert_eq!(super::duration(624), "10m 24s");
        assert_eq!(super::duration(5204), "1h 26m 44s");
    }
}
