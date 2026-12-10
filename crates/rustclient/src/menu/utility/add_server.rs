//! "Add Server": add an address to the favourites, or find the servers on a
//! host first. Results are keyed by address, so searching again never repeats
//! a server.

use std::{
    collections::BTreeSet,
    net::{SocketAddr, ToSocketAddrs},
    sync::mpsc::{self, Receiver},
    thread,
};

use gui::{layout::Rect, widgets::Widgets};

use super::{Columns, ListView, SERVER_ROW, rect, server_list};
use crate::{
    server_browser::{Browser, Info},
    settings::parse_address,
};

pub(super) const DRAG: usize = 200_000;
const BODY: usize = 200_001;
pub(super) const CLOSE: usize = 200_002;
pub(super) const ADD: usize = 200_003;
pub(super) const FIND: usize = 200_004;
pub(super) const ADD_SELECTED: usize = 200_005;
pub(super) const SCROLL_IDS: [usize; 3] = [200_006, 200_007, 200_008];
pub(super) const ROWS: usize = 200_100;

/// Tried when no port is typed: the usual GoldSrc range.
const PORTS: std::ops::RangeInclusive<u16> = 27015..=27030;
const WIDTH: f32 = 720.0;
const SHOWN: usize = 8;
const TEXT: [u8; 4] = [216, 222, 211, 255];
const MUTED: [u8; 4] = [160, 170, 149, 255];
const GOLD: [u8; 4] = [196, 181, 80, 255];

/// A typed `host`, `host:port` or IP address.
fn split(value: &str) -> Option<(String, Option<u16>)> {
    let value = value.trim();
    if let Ok(address) = value.parse::<SocketAddr>() {
        return Some((address.ip().to_string(), Some(address.port())));
    }
    if value.parse::<std::net::IpAddr>().is_ok() {
        return Some((value.to_owned(), None));
    }
    let (host, port) = match value.rsplit_once(':') {
        Some((host, port)) => (host, Some(port.parse().ok().filter(|&p| p != 0)?)),
        None => (value, None),
    };
    let valid = !host.is_empty()
        && host.len() <= 100
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c));
    valid.then(|| (host.to_owned(), port))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Intent {
    Add,
    Find,
}

#[derive(Default)]
pub(super) struct AddServer {
    pub offset: [f32; 2],
    /// Pointer and offset when the title bar was grabbed.
    pub grab: Option<([f32; 2], [f32; 2])>,
    pub scroll: usize,
    pub selected: Option<SocketAddr>,
    /// A favourite was added, so the list behind needs a refresh.
    pub changed: bool,
    browser: Browser,
    /// A name being resolved: what for, the port typed, and the answer.
    lookup: Option<(Intent, Option<u16>, Receiver<Option<SocketAddr>>)>,
    /// The text of the last search; the results list shows once it is set.
    searched: Option<String>,
    error: Option<Result<String, i18n::Key>>,
    /// Result addresses as drawn, behind the `ROWS + n` ids.
    pub rows: Vec<SocketAddr>,
}

impl AddServer {
    /// Starts `intent` for the typed text. Returns the address at once when it
    /// is numeric and is to be added; names are resolved off the UI thread.
    pub fn submit(&mut self, intent: Intent, text: &str) -> Option<SocketAddr> {
        self.error = None;
        let Some((host, port)) = split(text) else {
            self.error = Some(Err(i18n::Key::ServersInvalidAddress));
            return None;
        };
        if intent == Intent::Find {
            self.browser.cancel();
            self.browser.servers.clear();
            self.searched = Some(text.trim().to_owned());
            self.selected = None;
            self.scroll = 0;
        }
        let numeric = parse_address(&host).ok().map(|a| a.ip());
        if let Some(ip) = numeric {
            return self.resolved(intent, port, SocketAddr::new(ip, port.unwrap_or(27015)));
        }
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let found = (host.as_str(), 0)
                .to_socket_addrs()
                .ok()
                .and_then(|mut list| list.find(SocketAddr::is_ipv4));
            let _ = tx.send(found);
        });
        self.lookup = Some((intent, port, rx));
        None
    }

    fn resolved(
        &mut self,
        intent: Intent,
        port: Option<u16>,
        address: SocketAddr,
    ) -> Option<SocketAddr> {
        let ip = address.ip();
        if intent == Intent::Add {
            return Some(SocketAddr::new(ip, port.unwrap_or(27015)));
        }
        let addresses: BTreeSet<SocketAddr> = match port {
            Some(port) => [SocketAddr::new(ip, port)].into(),
            None => PORTS.map(|port| SocketAddr::new(ip, port)).collect(),
        };
        if let Err(error) = self.browser.refresh(&addresses, false) {
            self.error = Some(Ok(error.to_string()));
        }
        None
    }

    /// Per-frame work. Returns an address whose name just resolved for adding.
    pub fn poll(&mut self) -> Option<SocketAddr> {
        self.browser.poll();
        let (intent, port, rx) = self.lookup.as_ref()?;
        let (intent, port) = (*intent, *port);
        let answer = match rx.try_recv() {
            Ok(answer) => answer,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => None,
        };
        self.lookup = None;
        match answer {
            Some(address) => self.resolved(intent, port, address),
            None => {
                self.error = Some(Err(i18n::Key::ServersHostNotResolved));
                None
            }
        }
    }

    pub fn server(&self, address: SocketAddr) -> Option<(Info, u128)> {
        self.browser.servers.get(&address).cloned()
    }

    pub fn refresh_server(&mut self, address: SocketAddr) -> std::io::Result<()> {
        self.browser.refresh_server(address)
    }

    fn searching(&self) -> bool {
        self.lookup.is_some() || self.browser.refreshing()
    }

    fn status(&self, catalog: &i18n::Catalog) -> (String, [u8; 4]) {
        if let Some(error) = &self.error {
            let message = match error {
                Ok(error) => i18n::tr!(catalog, i18n::Key::ServersRequestFailed, error = error),
                Err(key) => catalog.t(*key).to_owned(),
            };
            return (message, GOLD);
        }
        let found = self.browser.servers.len();
        let text = match &self.searched {
            _ if self.lookup.is_some() => catalog.t(i18n::Key::ServersResolvingTheHostName).into(),
            None => catalog.t(i18n::Key::ServersAddressHint).into(),
            Some(at) if self.searching() => i18n::tr!(
                catalog,
                i18n::Key::ServersSearchingAddress,
                at = at,
                found = found
            ),
            Some(at) if found == 0 => i18n::tr!(catalog, i18n::Key::ServersNoResponse, at = at),
            Some(at) => i18n::tr!(catalog, i18n::Key::ServersResponded, at = at, found = found),
        };
        (text, MUTED)
    }

    #[cfg(test)]
    pub fn insert(&mut self, address: SocketAddr, name: &str) {
        let info = Info {
            name: name.into(),
            map: "de_dust2".into(),
            game: "Counter-Strike".into(),
            players: 0,
            capacity: 32,
            bots: 0,
            password: false,
            vac: false,
        };
        self.searched
            .get_or_insert_with(|| address.ip().to_string());
        self.browser.servers.insert(address, (info, 1));
    }

    /// Draws over `dialog`; returns the entry's place and the title icon slot.
    pub fn paint(
        &mut self,
        ui: &mut Widgets<'_>,
        dialog: Rect,
        typed: &str,
        favourites: &BTreeSet<SocketAddr>,
        catalog: &i18n::Catalog,
    ) -> (Rect, Option<Rect>) {
        let listing = self.searched.is_some();
        let list_height = SHOWN as f32 * SERVER_ROW + 28.0;
        let full = 124.0 + list_height + 46.0;
        let r = rect(
            (dialog.x + (dialog.w - WIDTH) * 0.5 + self.offset[0]).floor(),
            // The top stays put when the results appear.
            (dialog.y + (dialog.h - full) * 0.5 + self.offset[1]).floor(),
            WIDTH,
            if listing { full } else { 164.0 },
        );
        ui.hit(BODY, r, false, "");
        let (_, icon) = ui.frame_ex(
            r,
            catalog.t(i18n::Key::ServersAddServer),
            (DRAG, Some(CLOSE), None),
            1.0,
            true,
        );
        ui.caption(
            rect(r.x + 22.0, r.y + 38.0, r.w - 44.0, 22.0),
            catalog.t(i18n::Key::ServersEnterTheAddressOfTheServerYouWishToAdd),
            TEXT,
        );

        // The address and what to do with it, on one line.
        let entry = rect(r.x + 22.0, r.y + 64.0, r.w - 360.0, 24.0);
        let known = split(typed)
            .and_then(|(host, port)| {
                let ip = host.parse().ok()?;
                Some(SocketAddr::new(ip, port.unwrap_or(27015)))
            })
            .is_some_and(|address| favourites.contains(&address));
        let usable = split(typed).is_some();
        // After a search without a port the list says which port to add.
        let pick = self.found(typed);
        let find = rect(entry.x + entry.w + 8.0, entry.y, 130.0, 24.0);
        ui.button_enabled(
            FIND,
            find,
            catalog.t(i18n::Key::ServersFindServers),
            false,
            "",
            usable,
            false,
        );
        let add = rect(find.x + find.w + 8.0, entry.y, 170.0, 24.0);
        let label = if known && !pick {
            catalog.t(i18n::Key::ServersAlreadyInFavorites)
        } else {
            catalog.t(i18n::Key::ServersAddToFavorites)
        };
        let enabled = usable && !known && !pick;
        ui.button_enabled(ADD, add, label, false, "", enabled, !pick);
        let (status, color) = self.status(catalog);
        ui.caption(
            rect(r.x + 22.0, r.y + 94.0, r.w - 44.0, 22.0),
            &status,
            color,
        );

        let y = r.y + r.h - 36.0;
        let close = rect(r.x + r.w - 122.0, y, 100.0, 24.0);
        ui.button_enabled(
            CLOSE,
            close,
            catalog.t(i18n::Key::CommonClose),
            false,
            "",
            true,
            false,
        );
        self.rows.clear();
        if listing {
            let area = rect(r.x + 22.0, r.y + 124.0, r.w - 44.0, list_height);
            self.list(ui, area, favourites, catalog);
            let new = self
                .selected
                .is_some_and(|a| self.browser.servers.contains_key(&a) && !favourites.contains(&a));
            ui.caption(
                rect(r.x + 22.0, y, 220.0, 24.0),
                catalog.t(i18n::Key::ServersAlreadyInFavoritesLabel),
                MUTED,
            );
            let add = rect(close.x - 198.0, y, 190.0, 24.0);
            ui.button_enabled(
                ADD_SELECTED,
                add,
                catalog.t(i18n::Key::ServersAddSelectedServer),
                false,
                "",
                new,
                pick,
            );
        }
        (entry, icon)
    }

    /// The results answer the typed host, which names no port.
    pub fn found(&self, typed: &str) -> bool {
        self.searched.as_deref() == Some(typed.trim())
            && split(typed).is_some_and(|(_, port)| port.is_none())
            && !self.browser.servers.is_empty()
    }

    fn list(
        &mut self,
        ui: &mut Widgets<'_>,
        area: Rect,
        favourites: &BTreeSet<SocketAddr>,
        catalog: &i18n::Catalog,
    ) {
        let count = self.browser.servers.len();
        self.scroll = self.scroll.min(count.saturating_sub(SHOWN));
        if self.selected.is_none() {
            self.selected = self.browser.servers.keys().next().copied();
        }
        self.rows = self
            .browser
            .servers
            .keys()
            .skip(self.scroll)
            .take(SHOWN)
            .copied()
            .collect();
        // The Find Servers columns, plus the address: one host has many ports.
        let mut columns = Columns::default();
        columns.hidden[8] = false;
        server_list(
            ui,
            area,
            &columns,
            &self.rows,
            count,
            &self.browser,
            catalog,
            self.selected,
            true,
            ListView {
                row_ids: ROWS,
                interactive: false,
                marked: Some(favourites),
            },
        );
        ui.menu_scroll_bar(
            SCROLL_IDS,
            rect(area.x + area.w - 19.0, area.y + 1.0, 18.0, area.h - 2.0),
            self.scroll,
            SHOWN,
            count.max(SHOWN),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::split;

    #[test]
    fn addresses_may_be_names_with_or_without_a_port() {
        assert_eq!(
            split(" 10.0.0.1:27016 "),
            Some(("10.0.0.1".into(), Some(27016)))
        );
        assert_eq!(
            split("play.example.net"),
            Some(("play.example.net".into(), None))
        );
        for bad in ["", "a b", "host:0", "host:x", "http://x"] {
            assert_eq!(split(bad), None, "{bad}");
        }
    }
}
