//! "Master Servers": which masters the Internet tab asks for its list.

use gui::{layout::Rect, widgets::Widgets};

use super::rect;

pub(super) const OPEN: usize = 16;
pub(super) const ADD: usize = 27;
pub(super) const REMOVE: usize = 28;
pub(super) const DEFAULTS: usize = 29;
pub(super) const CLOSE: usize = 39;
pub(super) const SCROLL_IDS: [usize; 3] = [61, 62, 63];
/// Swallows the pointer so the browser under the window does not react.
const BODY: usize = 89;
/// Above every server row id.
pub(super) const ROWS: usize = 100_000;

const SHOWN: usize = 7;
const ROW: f32 = 19.0;
const PLATE: [u8; 4] = [149, 136, 49, 255];
const TEXT: [u8; 4] = [216, 222, 211, 255];

#[derive(Default)]
pub(super) struct Masters {
    pub selected: Option<usize>,
    pub scroll: usize,
    /// The list was edited, so closing should refresh.
    pub changed: bool,
    pub error: Option<i18n::Key>,
}

/// `host` or `host:port` as it is stored, with the GoldSrc port by default.
pub(super) fn normalize(value: &str) -> Option<String> {
    let value = value.trim();
    let (host, port) = value.rsplit_once(':').unwrap_or((value, "27010"));
    let valid = !host.is_empty()
        && host.len() <= 100
        && host
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ".-_".contains(ch));
    let port = port.parse::<u16>().ok().filter(|&port| port != 0)?;
    valid.then(|| format!("{}:{port}", host.to_ascii_lowercase()))
}

impl Masters {
    pub fn max_scroll(count: usize) -> usize {
        count.saturating_sub(SHOWN)
    }

    /// Draws over `dialog`; returns the entry's place and the title icon slot.
    pub fn paint(
        &mut self,
        ui: &mut Widgets<'_>,
        dialog: Rect,
        list: &[String],
        catalog: &i18n::Catalog,
    ) -> (Rect, Option<Rect>) {
        let r = rect(
            (dialog.x + (dialog.w - 420.0) * 0.5).floor(),
            (dialog.y + (dialog.h - 290.0) * 0.5).floor(),
            420.0,
            290.0,
        );
        ui.hit(BODY, r, false, "");
        let (_, icon) = ui.frame_ex(
            r,
            catalog.t(i18n::Key::ServersMasterServersCapitalized),
            (BODY, Some(CLOSE), None),
            1.0,
            true,
        );

        let area = rect(r.x + 16.0, r.y + 40.0, r.w - 32.0, SHOWN as f32 * ROW + 4.0);
        ui.list_panel(area);
        self.scroll = self.scroll.min(Self::max_scroll(list.len()));
        for (draw, (index, master)) in list
            .iter()
            .enumerate()
            .skip(self.scroll)
            .take(SHOWN)
            .enumerate()
        {
            let row = rect(
                area.x + 3.0,
                area.y + 2.0 + draw as f32 * ROW,
                area.w - 23.0,
                ROW,
            );
            ui.hit(ROWS + index, row, true, "");
            let chosen = self.selected == Some(index);
            if chosen {
                ui.fill(row, PLATE);
            }
            let color = if chosen { [255; 4] } else { TEXT };
            ui.caption(rect(row.x + 5.0, row.y, row.w - 8.0, ROW), master, color);
        }
        ui.menu_scroll_bar(
            SCROLL_IDS,
            rect(area.x + area.w - 19.0, area.y + 1.0, 18.0, area.h - 2.0),
            self.scroll,
            SHOWN,
            list.len().max(SHOWN),
        );

        let y = area.y + area.h + 10.0;
        let entry = rect(r.x + 16.0, y, r.w - 142.0, 24.0);
        let add = rect(r.x + r.w - 116.0, y, 100.0, 24.0);
        ui.button_enabled(
            ADD,
            add,
            catalog.t(i18n::Key::CommonAdd),
            false,
            "",
            true,
            false,
        );
        let hint = self.error.map_or_else(
            || catalog.t(i18n::Key::ServersAddressAsHostPort),
            |key| catalog.t(key),
        );
        ui.caption(
            rect(r.x + 16.0, y + 30.0, r.w - 32.0, 22.0),
            hint,
            [160, 170, 149, 255],
        );

        let y = r.y + r.h - 36.0;
        // The Internet tab needs at least one master.
        let removable = self.selected.is_some() && list.len() > 1;
        let remove = rect(r.x + 16.0, y, 90.0, 24.0);
        ui.button_enabled(
            REMOVE,
            remove,
            catalog.t(i18n::Key::CommonRemove),
            false,
            "",
            removable,
            false,
        );
        let defaults = rect(r.x + 114.0, y, 134.0, 24.0);
        ui.button_enabled(
            DEFAULTS,
            defaults,
            catalog.t(i18n::Key::ServersDefaults),
            false,
            "",
            true,
            false,
        );
        let close = rect(r.x + r.w - 96.0, y, 80.0, 24.0);
        ui.button_enabled(
            CLOSE,
            close,
            catalog.t(i18n::Key::CommonClose),
            false,
            "",
            true,
            false,
        );
        (entry, icon)
    }
}

#[cfg(test)]
mod tests {
    use super::normalize;

    #[test]
    fn master_addresses_get_a_default_port() {
        assert_eq!(
            normalize(" MS.Example.com "),
            Some("ms.example.com:27010".into())
        );
        assert_eq!(normalize("10.0.0.1:27011"), Some("10.0.0.1:27011".into()));
        for bad in ["", ":27010", "a b", "host:0", "host:70000", "http://x"] {
            assert_eq!(normalize(bad), None, "{bad}");
        }
    }
}
