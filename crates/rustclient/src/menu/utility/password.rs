//! The server password question, asked over the Game Info window.

use gui::{
    layout::{Align, Rect},
    widgets::{Paint, Role, Widgets},
};

use super::{FIELD, rect};

pub(super) const CONNECT: usize = 300_000;
pub(super) const CANCEL: usize = 300_001;
pub(super) const CLOSE: usize = 300_002;
const DRAG: usize = 300_003;
/// Swallows the pointer so nothing behind the question reacts.
const BODY: usize = 300_004;

const SIZE: [f32; 2] = [400.0, 156.0];
const TEXT: [u8; 4] = [216, 222, 211, 255];
const MUTED: [u8; 4] = [160, 170, 149, 255];
const GOLD: [u8; 4] = [196, 181, 80, 255];

pub(super) struct PasswordPrompt {
    /// The server has already turned the last password down.
    pub wrong: bool,
    /// What the shared text entry held before the question took it.
    pub previous: String,
}

impl PasswordPrompt {
    /// Draws the question centred on `centre`; returns the entry and title icon
    /// slots.
    pub fn paint(
        &self,
        ui: &mut Widgets<'_>,
        screen: Rect,
        centre: [f32; 2],
        filled: bool,
        catalog: &i18n::Catalog,
    ) -> (Rect, Option<Rect>) {
        ui.targets.clear();
        ui.tip = None;
        let [w, h] = SIZE;
        let window = rect(
            (centre[0] - w * 0.5).floor(),
            (centre[1] - h * 0.5).floor(),
            w,
            h,
        );
        ui.fill(screen, [0, 0, 0, 85]);
        ui.hit(BODY, window, false, "");
        let (_, icon) = ui.frame_ex(
            window,
            catalog.t(i18n::Key::ServersPasswordRequired),
            (DRAG, Some(CLOSE), None),
            1.0,
            true,
        );
        ui.targets.retain(|target| target.id != DRAG);

        let (message, color) = if self.wrong {
            (catalog.t(i18n::Key::ServersWrongPassword), GOLD)
        } else {
            (catalog.t(i18n::Key::ServersServerRequiresPassword), TEXT)
        };
        ui.caption(
            rect(window.x + 20.0, window.y + 40.0, w - 40.0, 22.0),
            message,
            color,
        );
        ui.paints.push(Paint::Text(
            rect(window.x + 8.0, window.y + 74.0, 90.0, 24.0),
            catalog.t(i18n::Key::ServersPassword).into(),
            MUTED,
            Align::Right,
            Role::Normal,
        ));
        let field = rect(window.x + 106.0, window.y + 74.0, w - 126.0, 24.0);
        ui.fill(field, [62, 70, 55, 255]);
        ui.bevel(field, "textentryborder", true);
        ui.hit(FIELD, field, true, "");

        let y = window.y + h - 42.0;
        for (id, x, width, label, enabled) in [
            (
                CONNECT,
                w - 262.0,
                142.0,
                catalog.t(i18n::Key::ServersConnect),
                filled,
            ),
            (
                CANCEL,
                w - 112.0,
                92.0,
                catalog.t(i18n::Key::CommonCancel),
                true,
            ),
        ] {
            let button = rect(window.x + x, y, width, 24.0);
            ui.button_enabled(id, button, label, false, "", enabled, id == CONNECT);
        }
        (field, icon)
    }
}
