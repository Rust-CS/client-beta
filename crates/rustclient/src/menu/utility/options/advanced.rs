//! Multiplayer Advanced overlay: scrollable settings over the Options window.

use super::*;

const WIDTH: f32 = 600.0;
const HEIGHT: f32 = 375.0;
const LIST_X: f32 = 16.0;
const LIST_Y: f32 = 40.0;
const LIST_W: f32 = 568.0;
const LIST_H: f32 = 286.0;
const ROW: f32 = 28.0;
const VISIBLE: usize = 10;

pub(crate) struct Advanced {
    pub offset: [f32; 2],
    pub grab: Option<([f32; 2], [f32; 2])>,
    pub scroll: usize,
    /// Snapshot of draft values when the dialog opened (for Cancel).
    pub before: Settings,
}

impl Advanced {
    pub fn open(draft: &Settings) -> Self {
        Self {
            offset: [-40.0, -30.0],
            grab: None,
            scroll: 0,
            before: draft.options_snapshot(),
        }
    }

    pub fn max_scroll() -> usize {
        ADVANCED_ROWS.len().saturating_sub(VISIBLE)
    }

    pub fn bounds(&self, dialog: Rect) -> Rect {
        rect(
            (dialog.x + (dialog.w - WIDTH) * 0.5 + self.offset[0]).floor(),
            (dialog.y + (dialog.h - HEIGHT) * 0.5 + self.offset[1]).floor(),
            WIDTH,
            HEIGHT,
        )
    }

    /// Draw over Options. Returns the Steam icon slot.
    pub fn paint(
        &mut self,
        ui: &mut Widgets<'_>,
        dialog: Rect,
        draft: &Settings,
        open_combo: Option<usize>,
        combo_scroll: usize,
        armed: Option<usize>,
        catalog: &i18n::Catalog,
    ) -> Option<Rect> {
        let r = self.bounds(dialog);
        ui.hit(ADV_BODY, r, false, "");
        let (_, icon) = ui.frame_ex(
            r,
            catalog.t(i18n::Key::OptionsMultiplayerAdvanced),
            (ADV_DRAG, Some(ADV_CLOSE), None),
            1.0,
            true,
        );

        let list = rect(r.x + LIST_X, r.y + LIST_Y, LIST_W, LIST_H);
        ui.list_panel(list);
        self.scroll = self.scroll.min(Self::max_scroll());
        let label_w = 335.0;
        let control_x = list.x + label_w + 4.0;
        let control_w = list.w - label_w - 28.0;

        let mut menu = None;
        for (draw, (index, spec)) in ADVANCED_ROWS
            .iter()
            .enumerate()
            .skip(self.scroll)
            .take(VISIBLE)
            .enumerate()
        {
            let y = list.y + 4.0 + draw as f32 * ROW;
            let label_r = rect(list.x + 6.0, y, label_w - 4.0, ROW - 2.0);
            let enabled = spec.4;
            let color = if enabled { GRAY } else { DISABLED };
            // Clip at list edge — never spill past the panel.
            caption(ui, label_r, catalog.t(spec.1), color);

            let id = ADV_ROWS + index;
            let control = rect(control_x, y, control_w.max(80.0), 20.0);
            match spec.3 {
                Toggle => {
                    let checked = draft.get(spec.0) == "1";
                    // Full-width hit using check_tick style, label already drawn.
                    if enabled {
                        ui.hit(id, control, true, "");
                        let mark = rect(control.x, control.y + 2.0, 15.0, 15.0);
                        ui.inset(mark);
                        if checked {
                            let white = [255; 4];
                            for i in 0..3 {
                                let t = i as f32;
                                ui.fill(rect(mark.x + 3.0 + t, mark.y + 6.0 + t, 2.0, 3.0), white);
                            }
                            for i in 0..5 {
                                let t = i as f32;
                                ui.fill(rect(mark.x + 6.0 + t, mark.y + 7.0 - t, 2.0, 3.0), white);
                            }
                        }
                    } else {
                        let mark = rect(control.x, control.y + 2.0, 15.0, 15.0);
                        ui.inset(mark);
                    }
                }
                Range(min, max, _) => {
                    let field = rect(control.x, y, control.w, 20.0);
                    if enabled {
                        ui.hit(id, field, true, "");
                    }
                    ui.inset(field);
                    let text = format!("{:.0}", draft.number(spec.0));
                    caption(
                        ui,
                        rect(field.x + 4.0, field.y, field.w - 6.0, field.h),
                        &text,
                        if enabled { GRAY } else { DISABLED },
                    );
                    let _ = (min, max);
                }
                Choice(values) => {
                    let value =
                        translated_choice(catalog, display_choice(spec.0, draft.get(spec.0)));
                    let open = open_combo == Some(id);
                    ui.combo_box_enabled(id, control, value, open, enabled);
                    if open && !values.is_empty() {
                        menu = Some((control, spec, values));
                    }
                }
            }
        }

        ui.menu_scroll_bar(
            ADV_SCROLL_IDS,
            rect(list.x + list.w - 18.0, list.y + 1.0, 17.0, list.h - 2.0),
            self.scroll,
            VISIBLE,
            ADVANCED_ROWS.len().max(VISIBLE),
        );

        if let Some((control, spec, values)) = menu {
            let labels: Vec<&str> = values
                .iter()
                .map(|v| translated_choice(catalog, display_choice(spec.0, v)))
                .collect();
            let selected = values
                .iter()
                .position(|v| *v == draft.get(spec.0))
                .unwrap_or(0);
            let _ = paint_combo_menu(
                ui,
                control,
                &labels,
                selected,
                combo_scroll,
                6.min(labels.len()),
                armed.or(Some(selected)),
                COMBO_ITEMS,
            );
        }

        let by = r.y + r.h - 36.0;
        ui.button_enabled(
            ADV_OK,
            rect(r.x + r.w - 168.0, by, 72.0, 24.0),
            catalog.t(i18n::Key::CommonOk),
            false,
            "",
            true,
            true,
        );
        ui.button_enabled(
            ADV_CANCEL,
            rect(r.x + r.w - 88.0, by, 72.0, 24.0),
            catalog.t(i18n::Key::CommonCancel),
            false,
            "",
            true,
            false,
        );
        icon
    }
}
