//! Renderer-independent classic widget visuals and interaction state.
use std::cmp::Ordering;

use crate::{
    input::{Input, Target},
    layout::{Align, Rect},
    scheme::{Border, Color, Scheme},
};

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

pub enum Paint {
    Fill(Rect, Color),
    Text(Rect, String, Color, Align, Role),
}

#[derive(Clone, Copy)]
pub enum Role {
    Normal,
    Title,
    Console,
}

#[derive(Default)]
pub struct Theme(pub Scheme);

impl Theme {
    pub fn color(&self, key: &str, fallback: Color) -> Color {
        self.colors(&[key], fallback)
    }

    /// Resolve the first named scheme color, matching Valve's GetSchemeColor fallbacks.
    pub fn colors(&self, keys: &[&str], fallback: Color) -> Color {
        keys.iter()
            .find_map(|key| self.0.resolve_color(key))
            .unwrap_or(fallback)
    }

    pub fn opaque(&self, keys: &[&str], fallback: Color) -> Option<Color> {
        let color = self.colors(keys, fallback);
        (color[3] > 0).then_some(color)
    }

    pub fn metric(&self, key: &str, fallback: f32, min: f32, max: f32) -> f32 {
        self.0
            .base_settings
            .get(&key.to_ascii_lowercase())
            .and_then(|value| value.parse::<f32>().ok())
            .filter(|value| value.is_finite())
            .map_or(fallback, |value| value.clamp(min, max))
    }

    pub fn font(&self, role: Role, height: u32) -> (&'static str, u16) {
        let (name, fallback) = match role {
            Role::Normal => ("Default", 16),
            Role::Title => ("DefaultLarge", 18),
            Role::Console => ("ConsoleText", 13),
        };
        (
            name,
            self.0
                .fonts
                .contains_key(&name.to_ascii_lowercase())
                .then(|| {
                    self.0
                        .font_candidates(name, height)
                        .next()
                        .map(|font| font.height.clamp(12, 28))
                })
                .flatten()
                .unwrap_or(fallback),
        )
    }
}

#[derive(Default)]
pub struct Frame {
    // Position is relative to the centered default.
    offset: [f32; 2],
    extent: [f32; 2],
    drag: Option<(bool, [f32; 2])>,
    focus: f32,
}

impl Frame {
    pub fn bounds(&mut self, screen: Rect, size: [f32; 2], minimum: [f32; 2]) -> Rect {
        let viewport = [screen.w, screen.h];
        let mut origin = [0.0; 2];
        let mut extent = [0.0; 2];
        for axis in 0..2 {
            let centered = (viewport[axis] - size[axis]) * 0.5;
            let max = viewport[axis].max(0.0);
            let position = centered + self.offset[axis];
            let min = minimum[axis].min(max);
            if matches!(self.drag, Some((true, _))) {
                origin[axis] = position.clamp(0.0, max - min);
                extent[axis] = (size[axis] + self.extent[axis]).clamp(min, max - origin[axis]);
            } else {
                extent[axis] = (size[axis] + self.extent[axis]).clamp(min, max);
                origin[axis] = position.clamp(0.0, max - extent[axis]);
            }
            // Keep the pointer attached to the frame when reversing at a limit.
            if self.drag.is_some() {
                self.offset[axis] = origin[axis] - centered;
                self.extent[axis] = extent[axis] - size[axis];
            }
        }
        rect(origin[0], origin[1], extent[0], extent[1])
    }

    pub fn grab(&mut self, resize: bool, point: [f32; 2]) {
        self.drag = Some((resize, point));
    }

    pub fn release(&mut self) {
        self.drag = None;
    }

    pub fn motion(&mut self, point: [f32; 2]) {
        if let Some((resize, last)) = &mut self.drag {
            let target = if *resize {
                &mut self.extent
            } else {
                &mut self.offset
            };
            for axis in 0..2 {
                target[axis] += point[axis] - last[axis];
            }
            *last = point;
        }
    }

    pub fn fade(&mut self, active: bool, elapsed: f32) -> f32 {
        let step = (elapsed * 8.0).min(1.0);
        let target = if active { 1.0 } else { 0.0 };
        self.focus += (target - self.focus).clamp(-step, step);
        self.focus
    }
}

pub struct Widgets<'a> {
    pub theme: &'a Theme,
    pub input: &'a Input,
    pub targets: Vec<Target>,
    pub paints: Vec<Paint>,
    pub tip: Option<(usize, &'static str)>,
    pub clip: Rect,
}

impl<'a> Widgets<'a> {
    pub fn new(theme: &'a Theme, input: &'a Input, clip: Rect) -> Self {
        Self {
            theme,
            input,
            targets: Vec::new(),
            paints: Vec::new(),
            tip: None,
            clip,
        }
    }

    pub fn hit(&mut self, id: usize, bounds: Rect, tab: bool, tip: &'static str) {
        self.targets.push(Target {
            id,
            clip: bounds.intersect(self.clip),
            tab: if tab {
                self.targets.len() as i32 + 1
            } else {
                0
            },
            enabled: true,
        });
        if self.input.hover == Some(id) && !tip.is_empty() {
            self.tip = Some((id, tip));
        }
    }

    pub fn fill(&mut self, bounds: Rect, color: Color) {
        if color[3] != 0 {
            self.paints.push(Paint::Fill(bounds, color));
        }
    }

    fn bevel(&mut self, bounds: Rect, name: &str, down: bool) {
        let light = self
            .theme
            .colors(&["Border.Bright", "BorderBright"], [136, 145, 128, 255]);
        let dark = self
            .theme
            .colors(&["Border.Dark", "BorderDark"], [40, 46, 34, 255]);
        let (top, bottom) = if down { (dark, light) } else { (light, dark) };
        for (side, color) in [top, top, bottom, bottom].into_iter().enumerate() {
            self.edge(bounds, side, 0.0, 0.0, 0.0, color);
        }
        let mut border = name;
        for _ in 0..16 {
            match self.theme.0.borders.get(border) {
                Some(Border::Alias(alias)) => border = alias,
                Some(Border::Lines { sides, .. }) => {
                    for (side, lines) in sides.iter().enumerate() {
                        for (index, line) in lines.iter().enumerate() {
                            let [start, end] = line.offset.map(|n| n as f32);
                            self.edge(bounds, side, index as f32, start, end, line.color);
                        }
                    }
                    return;
                }
                None => break,
            }
        }
    }

    fn edge(&mut self, r: Rect, side: usize, n: f32, start: f32, end: f32, color: Color) {
        self.fill(
            match side {
                0 => rect(r.x + n, r.y + start, 1.0, r.h - start - end),
                1 => rect(r.x + start, r.y + n, r.w - start - end, 1.0),
                2 => rect(r.x + r.w - 1.0 - n, r.y + start, 1.0, r.h - start - end),
                _ => rect(r.x + start, r.y + r.h - 1.0 - n, r.w - start - end, 1.0),
            },
            color,
        );
    }

    pub fn label(&mut self, bounds: Rect, text: &str, role: Role) {
        self.text(bounds, text, role, Align::Left);
    }

    fn text(&mut self, bounds: Rect, text: &str, role: Role, align: Align) {
        let color = match role {
            Role::Title => self.theme.colors(
                &[
                    "FrameTitleBar.TextColor",
                    "TitleBarFgColor",
                    "Frame.TitleTextColor",
                    "TitleText",
                ],
                [255, 255, 255, 255],
            ),
            _ => self.theme.colors(
                &[
                    "Label.TextColor",
                    "Label.FgColor",
                    "ControlText",
                    "BaseText",
                ],
                [216, 222, 211, 255],
            ),
        };
        self.paints.push(Paint::Text(bounds, text.into(), color, align, role));
    }

    pub fn frame(
        &mut self,
        r: Rect,
        title: &str,
        controls: (usize, Option<usize>, Option<usize>),
        focus: f32,
    ) -> Rect {
        let (drag, close, resize) = controls;
        self.fill(
            r,
            self.theme
                .colors(&["Frame.BgColor", "ControlBG", "BgColor"], [76, 88, 68, 255]),
        );
        self.bevel(r, "frameborder", false);
        // Valve Frame caption: inset 5, height 28; ClassicPlus title bar bg is Blank.
        let height = self.theme.metric("Frame.TitleBarHeight", 28.0, 18.0, 36.0);
        let inset = 5.0;
        let bar = rect(r.x + inset, r.y + inset, r.w - inset * 2.0, height - inset);
        let idle = self.theme.colors(
            &[
                "FrameTitleBar.DisabledBgColor",
                "TitleBarDisabledBgColor",
                "Frame.TitleBarDisabledBgColor",
            ],
            [0, 0, 0, 0],
        );
        let active = self.theme.colors(
            &[
                "FrameTitleBar.BgColor",
                "TitleBarBgColor",
                "Frame.TitleBarBgColor",
            ],
            [0, 0, 0, 0],
        );
        let title_bg = std::array::from_fn(|i| {
            (f32::from(idle[i]) + (f32::from(active[i]) - f32::from(idle[i])) * focus) as u8
        });
        self.fill(bar, title_bg);
        self.hit(drag, bar, false, "");
        let title_x = self.theme.metric("Frame.TitleTextInsetX", 16.0, 6.0, 32.0);
        let close_pad = if close.is_some() { 28.0 } else { 0.0 };
        self.text(
            rect(bar.x + title_x, bar.y, bar.w - title_x - close_pad, bar.h),
            title,
            Role::Title,
            Align::Left,
        );
        // Retail CS Options has no title close; Console/Servers keep the classic ×.
        if let Some(close) = close {
            let close_btn = rect(r.x + r.w - 25.0, r.y + 8.0, 18.0, 18.0);
            self.hit(close, close_btn, true, "Close");
            self.text(close_btn, "×", Role::Title, Align::Center);
        }
        if let Some(resize) = resize {
            let grip = rect(r.x + r.w - 12.0, r.y + r.h - 12.0, 11.0, 11.0);
            self.hit(resize, grip, false, "");
            for i in [3.0, 6.0, 9.0] {
                self.fill(
                    rect(grip.x + i, grip.y + 9.0, 1.0, 1.0),
                    [155, 163, 140, 255],
                );
            }
        }
        let client_x = self.theme.metric("Frame.ClientInsetX", 8.0, 4.0, 16.0);
        let client_y = self.theme.metric("Frame.ClientInsetY", 6.0, 4.0, 16.0);
        rect(
            r.x + client_x,
            r.y + height + client_y,
            r.w - client_x * 2.0,
            r.h - height - client_y * 2.0,
        )
    }

    pub fn button(&mut self, id: usize, r: Rect, label: &str, selected: bool, tip: &'static str) {
        self.button_enabled(id, r, label, selected, tip, true);
    }

    pub fn button_enabled(
        &mut self,
        id: usize,
        r: Rect,
        label: &str,
        selected: bool,
        tip: &'static str,
        enabled: bool,
    ) {
        if enabled {
            self.hit(id, r, true, tip);
        }
        let down = enabled && (selected || self.input.pressed == Some(id));
        let hover = enabled && self.input.hover == Some(id);
        let focused = enabled && self.input.focus == Some(id);
        let default_bg = self.theme.colors(
            &["Button.BgColor", "ButtonBgColor", "ControlBG"],
            [76, 88, 68, 255],
        );
        let bg = if down {
            self.theme.colors(
                &["Button.DepressedBgColor", "ButtonDepressedBgColor"],
                default_bg,
            )
        } else if hover {
            // ClassicPlus ArmedBg is Blank — NextClient lightens olive ~+18 on hover.
            self.theme
                .opaque(&["Button.ArmedBgColor", "ButtonArmedBgColor"], default_bg)
                .unwrap_or_else(|| {
                    std::array::from_fn(|i| {
                        if i == 3 {
                            default_bg[i]
                        } else {
                            default_bg[i].saturating_add(18)
                        }
                    })
                })
        } else {
            default_bg
        };
        self.fill(r, bg);
        if focused && r.w > 4.0 && r.h > 4.0 {
            // ButtonKeyFocusBorder: outer Border.Selection (black), then raised.
            let sel = self
                .theme
                .colors(&["Border.Selection", "BorderSelection"], [0, 0, 0, 255]);
            self.fill(rect(r.x, r.y, r.w, 1.0), sel);
            self.fill(rect(r.x, r.y + r.h - 1.0, r.w, 1.0), sel);
            self.fill(rect(r.x, r.y, 1.0, r.h), sel);
            self.fill(rect(r.x + r.w - 1.0, r.y, 1.0, r.h), sel);
            self.bevel(
                rect(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0),
                "buttonborder",
                down,
            );
        } else {
            self.bevel(
                r,
                if down {
                    "buttondepressedborder"
                } else {
                    "buttonborder"
                },
                down,
            );
        }
        let color = if !enabled {
            self.theme.colors(
                &["Button.DisabledFgColor", "DisabledText1"],
                [117, 128, 111, 255],
            )
        } else if down {
            self.theme.colors(
                &[
                    "Button.DepressedTextColor",
                    "Button.DepressedFgColor",
                    "Button.TextColor",
                ],
                [255, 255, 255, 255],
            )
        } else if hover {
            self.theme.colors(
                &[
                    "Button.ArmedTextColor",
                    "Button.ArmedFgColor",
                    "Button.TextColor",
                ],
                [255, 255, 255, 255],
            )
        } else {
            self.theme.colors(
                &["Button.TextColor", "Button.FgColor", "ControlText"],
                [255, 255, 255, 255],
            )
        };
        self.paints.push(Paint::Text(
            r,
            label.into(),
            color,
            Align::Center,
            Role::Normal,
        ));
    }

    pub fn inset(&mut self, r: Rect) {
        self.fill(r, self.theme.color("TextEntry.BgColor", [48, 57, 44, 255]));
        self.bevel(r, "textentryborder", true);
    }

    pub fn text_entry(&mut self, id: usize, r: Rect, tip: &'static str) {
        self.hit(id, r, true, tip);
        self.inset(r);
    }

    pub fn toggle(&mut self, id: usize, r: Rect, label: &str, checked: bool, radio: bool) {
        self.hit(id, r, true, "");
        let mark = rect(r.x + 3.0, r.y + (r.h - 14.0) * 0.5, 14.0, 14.0);
        let gold = self.theme.colors(
            &["CheckButton.SelectedFgColor", "BrightControlText", "Orange"],
            [196, 181, 80, 255],
        );
        if radio {
            self.fill(rect(mark.x + 3.0, mark.y, 8.0, 14.0), [49, 59, 43, 255]);
            self.fill(rect(mark.x, mark.y + 3.0, 14.0, 8.0), [49, 59, 43, 255]);
            if checked {
                self.fill(rect(mark.x + 4.0, mark.y + 4.0, 6.0, 6.0), gold);
            }
        } else {
            self.inset(mark);
            if checked {
                // Retail VGUI CheckButton: solid gold square, not a ✓ glyph.
                self.fill(rect(mark.x + 3.0, mark.y + 3.0, 8.0, 8.0), gold);
            }
        }
        let color = if checked || self.input.focus == Some(id) {
            gold
        } else {
            self.theme.colors(
                &["Label.TextColor", "Label.FgColor", "OffWhite"],
                [216, 216, 216, 255],
            )
        };
        self.paints.push(Paint::Text(
            rect(r.x + 22.0, r.y, r.w - 22.0, r.h),
            label.into(),
            color,
            Align::Left,
            Role::Normal,
        ));
    }

    pub fn slider(&mut self, id: usize, r: Rect, fraction: f32, tip: &'static str) {
        self.hit(id, r, true, tip);
        self.inset(rect(r.x, r.y + r.h * 0.5 - 2.0, r.w, 4.0));
        let thumb = rect(
            r.x + (r.w - 12.0).max(0.0) * fraction.clamp(0.0, 1.0),
            r.y + 1.0,
            12.0,
            r.h - 2.0,
        );
        self.fill(
            thumb,
            self.theme.color("Slider.KnobColor", [113, 128, 99, 255]),
        );
        self.bevel(thumb, "buttonborder", self.input.pressed == Some(id));
        if self.input.focus == Some(id) {
            self.fill(
                rect(thumb.x + 3.0, thumb.y + 3.0, 6.0, 1.0),
                [196, 175, 107, 255],
            );
        }
    }

    pub fn combo_box(&mut self, id: usize, r: Rect, value: &str, open: bool) {
        self.button(id, r, "", open, "");
        self.label(rect(r.x + 7.0, r.y, r.w - 30.0, r.h), value, Role::Normal);
        let arrow = rect(r.x + r.w - 21.0, r.y + 2.0, 19.0, r.h - 4.0);
        self.bevel(arrow, "buttonborder", open);
        self.text(arrow, "▾", Role::Normal, Align::Center);
    }

    pub fn scroll_bar(
        &mut self,
        ids: [usize; 3],
        r: Rect,
        offset: usize,
        visible: usize,
        total: usize,
    ) {
        let [id, up, down] = ids;
        let edge = r.w.min(r.h / 2.0).max(0.0);
        for (id, y, tip) in [
            (up, r.y, "Scroll up"),
            (down, r.y + r.h - edge, "Scroll down"),
        ] {
            let button = rect(r.x, y, r.w, edge);
            self.button(id, button, "", false, tip);
            let center = [button.x + button.w * 0.5, button.y + button.h * 0.5];
            let color = self.theme.color("Label.FgColor", [232, 230, 213, 255]);
            for line in 0..4 {
                let half = line as f32;
                let y = if id == up { -2.0 + half } else { 1.0 - half };
                self.fill(
                    rect(center[0] - half, center[1] + y, 2.0 * half + 1.0, 1.0),
                    color,
                );
            }
        }
        let r = rect(r.x, r.y + edge, r.w, (r.h - edge * 2.0).max(0.0));
        self.hit(id, r, true, "Drag to scroll");
        self.inset(r);
        let h = (r.h * visible as f32 / total.max(visible).max(1) as f32).clamp(0.0, r.h.max(0.0));
        let pos = offset as f32 / total.saturating_sub(visible).max(1) as f32;
        let thumb = rect(
            r.x + 1.0,
            r.y + (r.h - h) * pos.clamp(0.0, 1.0),
            r.w - 2.0,
            h,
        );
        self.fill(
            thumb,
            self.theme
                .color("ScrollBarButton.BgColor", [102, 117, 90, 255]),
        );
        self.bevel(thumb, "buttonborder", self.input.pressed == Some(id));
    }

    pub fn property_sheet(
        &mut self,
        r: Rect,
        base: usize,
        labels: &[&str],
        selected: usize,
    ) -> Rect {
        // Retail CS Options: flat tab strip, vertical dividers, gold underline on active.
        let tab_h = 24.0;
        let tab_w = 84.0;
        let strip_bg = self.theme.colors(
            &["PropertySheet.BgColor", "ControlDarkBG", "BgColor"],
            [64, 74, 58, 255],
        );
        let body_bg = self
            .theme
            .colors(&["Frame.BgColor", "ControlBG"], [76, 88, 68, 255]);
        let gold = self.theme.colors(
            &["PropertySheet.SelectedTextColor", "BrightControlText"],
            [196, 181, 80, 255],
        );
        let idle = self.theme.colors(
            &["PropertySheet.TextColor", "Label.TextColor", "OffWhite"],
            [216, 216, 216, 255],
        );
        let divider = self.theme.colors(
            &["Border.Dark", "BorderDark", "Black"],
            [40, 46, 34, 255],
        );
        self.fill(rect(r.x, r.y, r.w, tab_h), strip_bg);
        let body = rect(r.x, r.y + tab_h, r.w, (r.h - tab_h).max(0.0));
        self.fill(body, body_bg);
        // Hairline under the strip (broken under the active underline).
        self.fill(rect(r.x, body.y - 1.0, r.w, 1.0), divider);
        for (index, label) in labels.iter().enumerate() {
            let active = index == selected;
            let tab = rect(r.x + index as f32 * tab_w, r.y, tab_w, tab_h);
            self.hit(base + index, tab, true, "");
            if index + 1 < labels.len() {
                self.fill(
                    rect(tab.x + tab.w - 1.0, tab.y + 5.0, 1.0, tab.h - 10.0),
                    divider,
                );
            }
            let color = if active { gold } else { idle };
            self.paints.push(Paint::Text(
                rect(tab.x + 6.0, tab.y + 1.0, tab.w - 10.0, tab.h - 4.0),
                (*label).into(),
                color,
                Align::Left,
                Role::Normal,
            ));
            if active {
                let underline_w = ((label.chars().count() as f32) * 7.2 + 2.0)
                    .clamp(18.0, tab.w - 12.0);
                self.fill(
                    rect(tab.x + 6.0, tab.y + tab.h - 3.0, underline_w, 1.0),
                    gold,
                );
                // Cover the strip hairline under the active tab.
                self.fill(
                    rect(tab.x + 4.0, body.y - 1.0, tab.w - 8.0, 1.0),
                    body_bg,
                );
            }
        }
        body
    }

    pub fn list_header(&mut self, id: usize, r: Rect, title: &str, order: Option<bool>) {
        self.hit(id, r, true, "Sort column");
        self.fill(
            r,
            self.theme.colors(
                &["Button.BgColor", "ControlDarkBG", "ControlBG"],
                [90, 106, 80, 255],
            ),
        );
        self.bevel(r, "buttonborder", false);
        let label = match order {
            Some(false) => format!("{title} ▲"),
            Some(true) => format!("{title} ▼"),
            None => title.into(),
        };
        self.paints.push(Paint::Text(
            rect(r.x + 5.0, r.y, r.w - 8.0, r.h),
            label,
            self.theme.colors(
                &["ListPanel.TextColor", "Label.TextColor", "OffWhite"],
                [216, 216, 216, 255],
            ),
            Align::Left,
            Role::Normal,
        ));
    }

    pub fn list_row(&mut self, id: usize, r: Rect, selected: bool) {
        self.hit(id, r, true, "");
        let hot = selected || self.input.focus == Some(id) || self.input.hover == Some(id);
        if hot {
            // Retail Options keyboard selection is bright gold, not dull Orange.
            self.fill(
                r,
                self.theme.colors(
                    &["ListPanel.SelectedBgColor", "SelectionBG", "Orange"],
                    [214, 197, 64, 255],
                ),
            );
        }
    }

    pub fn list_panel(&mut self, r: Rect) {
        self.fill(
            r,
            self.theme.colors(
                &["ListPanel.BgColor", "ListBG", "WindowBG"],
                [62, 70, 55, 255],
            ),
        );
        self.bevel(r, "textentryborder", true);
    }

    pub fn message_box(
        &mut self,
        area: Rect,
        message: &str,
        confirm: usize,
        cancel: usize,
        label: &str,
    ) {
        self.label(
            rect(area.x + 4.0, area.y + 10.0, area.w - 8.0, 24.0),
            message,
            Role::Normal,
        );
        self.button(
            confirm,
            rect(area.x + area.w - 184.0, area.y + area.h - 26.0, 86.0, 24.0),
            label,
            false,
            "",
        );
        self.button(
            cancel,
            rect(area.x + area.w - 90.0, area.y + area.h - 26.0, 86.0, 24.0),
            "Cancel",
            false,
            "",
        );
    }

    pub fn tooltip(&mut self, point: [f32; 2], label: &str) {
        let width = label.chars().count() as f32 * 8.0 + 12.0;
        let r = rect(
            (point[0] + 12.0).min(self.clip.w - width),
            (point[1] + 18.0).min(self.clip.h - 22.0),
            width,
            22.0,
        );
        self.fill(r, self.theme.color("Tooltip.BgColor", [47, 53, 40, 255]));
        self.bevel(r, "tooltipborder", false);
        self.label(rect(r.x + 5.0, r.y, r.w - 10.0, r.h), label, Role::Normal);
    }
}

#[derive(Default)]
pub struct ListPanel {
    column: usize,
    descending: bool,
}

impl ListPanel {
    pub fn sort_by(&mut self, column: usize) {
        self.descending = self.column == column && !self.descending;
        self.column = column;
    }

    pub fn order(&self, column: usize) -> Option<bool> {
        (column == self.column).then_some(self.descending)
    }

    pub fn sort<T>(&self, rows: &mut [T], compare: impl Fn(&T, &T, usize) -> Ordering) {
        rows.sort_by(|a, b| {
            let order = compare(a, b, self.column);
            if self.descending {
                order.reverse()
            } else {
                order
            }
        });
    }
}
