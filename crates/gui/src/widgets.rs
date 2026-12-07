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
        self.0.resolve_color(key).unwrap_or(fallback)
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
            Role::Normal => ("Default", 13),
            Role::Title => ("DefaultBold", 14),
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
                        .map(|font| font.height.clamp(8, 32))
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
        self.paints.push(Paint::Fill(bounds, color));
    }

    fn bevel(&mut self, bounds: Rect, name: &str, down: bool) {
        let light = self.theme.color("Border.Bright", [136, 145, 124, 255]);
        let dark = self.theme.color("Border.Dark", [38, 43, 35, 255]);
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
        let (key, default) = match role {
            Role::Title => ("Frame.TitleTextColor", [244, 241, 221, 255]),
            _ => ("Label.FgColor", [232, 230, 213, 255]),
        };
        self.paints.push(Paint::Text(
            bounds,
            text.into(),
            self.theme.color(key, default),
            align,
            role,
        ));
    }

    pub fn frame(
        &mut self,
        r: Rect,
        title: &str,
        controls: (usize, usize, Option<usize>),
        focus: f32,
    ) -> Rect {
        let (drag, close, resize) = controls;
        self.fill(r, self.theme.color("Frame.BgColor", [76, 88, 68, 255]));
        self.bevel(r, "frameborder", false);
        let height = self.theme.metric("Frame.TitleBarHeight", 22.0, 18.0, 36.0);
        let bar = rect(r.x + 4.0, r.y + 4.0, r.w - 8.0, height);
        let idle = self
            .theme
            .color("Frame.TitleBarDisabledBgColor", [59, 67, 54, 255]);
        let active = self
            .theme
            .color("Frame.TitleBarBgColor", [99, 113, 86, 255]);
        self.fill(
            bar,
            std::array::from_fn(|i| {
                (f32::from(idle[i]) + (f32::from(active[i]) - f32::from(idle[i])) * focus) as u8
            }),
        );
        self.hit(drag, bar, false, "");
        self.label(
            rect(bar.x + 6.0, bar.y, bar.w - 31.0, bar.h),
            title,
            Role::Title,
        );
        self.button(
            close,
            rect(r.x + r.w - 24.0, bar.y + (height - 18.0) * 0.5, 18.0, 18.0),
            "×",
            false,
            "Close",
        );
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
        rect(
            r.x + 12.0,
            r.y + height + 12.0,
            r.w - 24.0,
            r.h - height - 24.0,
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
        let (key, fallback) = if down {
            ("Button.DepressedBgColor", [59, 70, 52, 255])
        } else if hover {
            ("Button.ArmedBgColor", [107, 122, 92, 255])
        } else {
            ("Button.BgColor", [88, 101, 78, 255])
        };
        self.fill(r, self.theme.color(key, fallback));
        self.bevel(
            r,
            if down {
                "buttondepressedborder"
            } else {
                "buttonborder"
            },
            down,
        );
        if enabled && self.input.focus == Some(id) && r.w > 8.0 {
            self.fill(
                rect(r.x + 3.0, r.y + r.h - 4.0, r.w - 6.0, 1.0),
                self.theme
                    .color("Button.ArmedFgColor", [196, 175, 107, 255]),
            );
        }
        let fg = if !enabled {
            "Button.DisabledFgColor"
        } else if down {
            "Button.DepressedFgColor"
        } else if hover {
            "Button.ArmedFgColor"
        } else {
            "Button.FgColor"
        };
        let fallback = if enabled {
            self.theme.color("Label.FgColor", [232, 230, 213, 255])
        } else {
            [143, 147, 133, 255]
        };
        let color = self.theme.color(fg, fallback);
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
        if radio {
            self.fill(rect(mark.x + 3.0, mark.y, 8.0, 14.0), [49, 59, 43, 255]);
            self.fill(rect(mark.x, mark.y + 3.0, 14.0, 8.0), [49, 59, 43, 255]);
        } else {
            self.inset(mark);
        }
        if checked {
            self.text(
                mark,
                if radio { "•" } else { "✓" },
                Role::Normal,
                Align::Center,
            );
        }
        if self.input.focus == Some(id) {
            self.fill(
                rect(r.x + 22.0, r.y + r.h - 2.0, r.w - 22.0, 1.0),
                [196, 175, 107, 255],
            );
        }
        self.label(rect(r.x + 22.0, r.y, r.w - 22.0, r.h), label, Role::Normal);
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
        self.button(up, rect(r.x, r.y, r.w, edge), "▴", false, "Scroll up");
        self.button(
            down,
            rect(r.x, r.y + r.h - edge, r.w, edge),
            "▾",
            false,
            "Scroll down",
        );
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
        let body = rect(r.x, r.y + 25.0, r.w, r.h - 25.0);
        self.bevel(body, "propertysheetborder", false);
        let width = (r.w / labels.len().max(1) as f32).min(106.0);
        for (index, label) in labels.iter().enumerate() {
            let y = if index == selected { 0.0 } else { 3.0 };
            self.button(
                base + index,
                rect(r.x + index as f32 * width, r.y + y, width - 1.0, 26.0 - y),
                label,
                index == selected,
                "",
            );
            if index == selected {
                self.fill(
                    rect(
                        r.x + index as f32 * width + 2.0,
                        r.y + 1.0,
                        width - 5.0,
                        2.0,
                    ),
                    [180, 156, 91, 255],
                );
            }
        }
        rect(body.x + 10.0, body.y + 10.0, body.w - 20.0, body.h - 20.0)
    }

    pub fn list_header(&mut self, id: usize, r: Rect, title: &str, order: Option<bool>) {
        let label = match order {
            Some(false) => format!("{title} ▲"),
            Some(true) => format!("{title} ▼"),
            None => title.into(),
        };
        self.button(id, r, &label, false, "Sort column");
    }

    pub fn list_row(&mut self, id: usize, r: Rect, selected: bool) {
        self.hit(id, r, true, "");
        if selected || self.input.focus == Some(id) || self.input.hover == Some(id) {
            self.fill(
                r,
                self.theme
                    .color("ListPanel.SelectedBgColor", [107, 118, 80, 255]),
            );
        }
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
