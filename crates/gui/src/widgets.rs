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
    /// Text with every glyph selected: (bounds, value, text color, plate color).
    /// Text with the byte range highlighted by the last color.
    Selected(Rect, String, Color, Color, std::ops::Range<usize>),
    /// An image only the caller knows, by its number.
    Picture(Rect, u16),
}

#[derive(Clone, Copy)]
pub enum Role {
    Normal,
    /// List rows and column headers.
    Small,
    Title,
    Console,
    /// Frame caption buttons (Marlett "r" close, etc.).
    Symbol,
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
            Role::Small => ("DefaultSmall", 13),
            Role::Title => ("DefaultLarge", 18),
            Role::Console => ("ConsoleText", 13),
            Role::Symbol => ("Marlett", 14),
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

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn layout(&self) -> ([f32; 2], [f32; 2]) {
        (self.offset, self.extent)
    }

    pub fn set_layout(&mut self, offset: [f32; 2], extent: [f32; 2]) {
        self.offset = offset;
        self.extent = extent;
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
    pub tip: Option<(usize, String)>,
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

    pub fn hit(&mut self, id: usize, bounds: Rect, tab: bool, tip: &str) {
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
            self.tip = Some((id, tip.to_owned()));
        }
    }

    pub fn fill(&mut self, bounds: Rect, color: Color) {
        if color[3] != 0 {
            self.paints.push(Paint::Fill(bounds, color));
        }
    }

    pub fn bevel(&mut self, bounds: Rect, name: &str, down: bool) {
        // Prefer scheme border lines alone — a prior generic pass doubled edges
        // (thick "on top" look vs retail 1px Raised/DepressedBorder).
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

    /// Label with an explicit scheme color (field captions, bright associates, etc.).
    pub fn caption(&mut self, bounds: Rect, text: &str, color: Color) {
        self.paints.push(Paint::Text(
            bounds,
            text.into(),
            color,
            Align::Left,
            Role::Normal,
        ));
    }

    /// Classic VGUI Divider: 2px groove (dark over bright).
    pub fn divider(&mut self, r: Rect) {
        let dark = self
            .theme
            .colors(&["Border.Dark", "BorderDark"], [40, 46, 34, 255]);
        let light = self
            .theme
            .colors(&["Border.Bright", "BorderBright"], [136, 145, 128, 255]);
        let h = r.h.max(2.0);
        self.fill(rect(r.x, r.y, r.w, 1.0), dark);
        self.fill(rect(r.x, r.y + (h - 1.0).max(1.0), r.w, 1.0), light);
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
        self.paints
            .push(Paint::Text(bounds, text.into(), color, align, role));
    }

    pub fn frame(
        &mut self,
        r: Rect,
        title: &str,
        controls: (usize, Option<usize>, Option<usize>),
        focus: f32,
    ) -> Rect {
        self.frame_ex(r, title, controls, focus, false).0
    }

    /// Like [`frame`], optionally reserving a 16×16 title-bar icon slot (Create Server).
    pub fn frame_ex(
        &mut self,
        r: Rect,
        title: &str,
        controls: (usize, Option<usize>, Option<usize>),
        focus: f32,
        title_icon: bool,
    ) -> (Rect, Option<Rect>) {
        let (drag, close, resize) = controls;
        self.fill(
            r,
            self.theme.colors(
                &["Frame.BgColor", "ControlBG", "BgColor"],
                [76, 88, 68, 255],
            ),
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
        // Frame system button is ~16px; title sits ~6px after the icon (not inset+icon).
        let icon = title_icon.then(|| {
            let size = 16.0_f32.min(bar.h.max(1.0));
            rect(
                bar.x + 2.0,
                bar.y + ((bar.h - size) * 0.5).floor(),
                size,
                size,
            )
        });
        let title_x = match icon {
            Some(slot) => (slot.x - bar.x) + slot.w + 5.0,
            None => self.theme.metric("Frame.TitleTextInsetX", 16.0, 6.0, 32.0),
        };
        let close_pad = if close.is_some() { 28.0 } else { 0.0 };
        // Align title top with icon top (retail caption), not vertically centered in bar.
        let title_r = if let Some(slot) = icon {
            rect(
                bar.x + title_x,
                slot.y + 2.0,
                bar.w - title_x - close_pad,
                slot.h,
            )
        } else {
            rect(bar.x + title_x, bar.y, bar.w - title_x - close_pad, bar.h)
        };
        self.text(title_r, title, Role::Title, Align::Left);
        // Frame.cpp: close is 18×18 at (wide-25, 8). Marlett "r" → 1px X glyph.
        if let Some(close) = close {
            let close_btn = rect(r.x + r.w - 25.0, r.y + 8.0, 18.0, 18.0);
            let bg = self.theme.colors(
                &["FrameTitleButton.BgColor", "Button.BgColor", "ControlBG"],
                [76, 88, 68, 255],
            );
            // Blank title-button bg → same olive as the frame, still beveled.
            if bg[3] > 0 {
                self.fill(close_btn, bg);
            } else {
                self.fill(
                    close_btn,
                    self.theme
                        .colors(&["Frame.BgColor", "ControlBG"], [76, 88, 68, 255]),
                );
            }
            // ClassicPlus TitleButtonBorder is empty — use RaisedBorder like idle FrameButton.
            let down = self.input.pressed == Some(close) && self.input.hover == Some(close);
            let border = if down {
                "buttondepressedborder"
            } else {
                "buttonborder"
            };
            self.bevel(close_btn, border, down);
            self.hit(close, close_btn, true, "");
            let fg = self.theme.colors(
                &[
                    "FrameTitleButton.FgColor",
                    "TitleButtonFgColor",
                    "DullWhite",
                ],
                [182, 182, 182, 255],
            );
            // Marlett "r": bold 3×1 strokes.
            // The glyph moves with the press, like a button caption.
            let ox = close_btn.x + if down { 5.0 } else { 3.0 };
            let oy = close_btn.y + 4.0;
            for i in 0..10 {
                let t = i as f32;
                self.fill(rect(ox + t, oy + t, 3.0, 1.0), fg);
                self.fill(rect(ox + 9.0 - t, oy + t, 3.0, 1.0), fg);
            }
        }
        if let Some(resize) = resize {
            // Classic VGUI Marlett resize grip: 3×3 triangular grid of 2×2 dots
            // in the bottom-right corner; gold while hovered or dragged.
            let grip = rect(r.x + r.w - 14.0, r.y + r.h - 14.0, 13.0, 13.0);
            self.hit(resize, grip, false, "");
            let hot = self.input.hover == Some(resize) || self.input.pressed == Some(resize);
            let light = if hot {
                [196, 181, 80, 255]
            } else {
                [167, 166, 164, 255]
            };
            let (right, bottom) = (r.x + r.w - 4.0, r.y + r.h - 4.0);
            for (dx, dy) in [
                (0.0, 0.0),
                (4.0, 0.0),
                (8.0, 0.0),
                (0.0, 4.0),
                (4.0, 4.0),
                (0.0, 8.0),
            ] {
                self.fill(rect(right - dx, bottom - dy, 2.0, 2.0), light);
            }
        }
        // Frame::GetClientArea: y = ClientInsetY + fontTall + CAPTION_TITLE_BORDER(7) + 1.
        // Create capture sits ~30px under the frame top (not TitleBarHeight+inset=33).
        let (client_x, body_top, bottom_pad) = if title_icon {
            (5.0, 30.0, 5.0)
        } else {
            let cx = self.theme.metric("Frame.ClientInsetX", 8.0, 4.0, 16.0);
            let cy = self.theme.metric("Frame.ClientInsetY", 6.0, 4.0, 16.0);
            (cx, height + cy, cy)
        };
        (
            rect(
                r.x + client_x,
                r.y + body_top,
                r.w - client_x * 2.0,
                r.h - body_top - bottom_pad,
            ),
            icon,
        )
    }

    pub fn button(&mut self, id: usize, r: Rect, label: &str, selected: bool, tip: &str) {
        self.button_enabled(id, r, label, selected, tip, true, false);
    }

    pub fn button_enabled(
        &mut self,
        id: usize,
        r: Rect,
        label: &str,
        selected: bool,
        tip: &str,
        enabled: bool,
        is_default: bool,
    ) {
        if enabled {
            self.hit(id, r, true, tip);
        }
        // A held button pops back up while the pointer is dragged off it.
        let held = self.input.pressed == Some(id) && self.input.hover == Some(id);
        let down = enabled && (selected || held);
        let hover = enabled && self.input.hover == Some(id);
        let focused = enabled && self.input.focus == Some(id);
        let face = self.theme.colors(
            &["Button.BgColor", "ButtonBgColor", "ControlBG"],
            [76, 88, 68, 255],
        );
        self.fill(r, face);
        if down {
            self.bevel(r, "buttondepressedborder", true);
        } else if enabled && (focused || is_default) && r.w > 4.0 && r.h > 4.0 {
            // Focused or default button: black outline around the raised bevel.
            let outline = self
                .theme
                .colors(&["Border.Selection", "BorderSelection"], [0, 0, 0, 255]);
            for side in 0..4 {
                self.edge(r, side, 0.0, 0.0, 0.0, outline);
            }
            let inner = rect(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0);
            self.bevel(inner, "buttonborder", false);
        } else {
            self.bevel(r, "buttonborder", false);
        }
        // Depressed contents (caption and focus dots) move 2px right.
        let shift = if down { 2.0 } else { 0.0 };
        if focused && !label.is_empty() {
            let dots = rect(
                r.x + 3.0 + shift,
                r.y + 3.0 + shift * 0.5,
                r.w - 7.0,
                r.h - 5.0,
            );
            self.focus_dots(dots);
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
            rect(r.x + 6.0 + shift, r.y, (r.w - 8.0).max(0.0), r.h),
            label.into(),
            color,
            Align::Left,
            Role::Normal,
        ));
    }

    /// Dotted keyboard-focus rectangle: every other pixel along each side.
    fn focus_dots(&mut self, r: Rect) {
        let black = [0, 0, 0, 255];
        for x in (0..r.w as usize).step_by(2) {
            let x = r.x + x as f32;
            self.fill(rect(x, r.y, 1.0, 1.0), black);
            self.fill(rect(x, r.y + r.h - 1.0, 1.0, 1.0), black);
        }
        for y in (0..r.h as usize).step_by(2) {
            let y = r.y + y as f32;
            self.fill(rect(r.x, y, 1.0, 1.0), black);
            self.fill(rect(r.x + r.w - 1.0, y, 1.0, 1.0), black);
        }
    }

    pub fn inset(&mut self, r: Rect) {
        self.fill(r, self.theme.color("TextEntry.BgColor", [48, 57, 44, 255]));
        self.bevel(r, "textentryborder", true);
    }

    pub fn text_entry(&mut self, id: usize, r: Rect, tip: &str) {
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

    /// Servers filter checkbox: white tick in the box, gold caption when checked.
    pub fn check_tick(&mut self, id: usize, r: Rect, label: &str, checked: bool) {
        self.hit(id, r, true, "");
        let mark = rect(r.x, r.y + ((r.h - 15.0) * 0.5).floor(), 15.0, 15.0);
        for side in 0..4 {
            self.edge(mark, side, 0.0, 0.0, 0.0, [110, 105, 85, 255]);
        }
        if checked {
            let white = [255; 4];
            for i in 0..3 {
                let t = i as f32;
                self.fill(rect(mark.x + 3.0 + t, mark.y + 6.0 + t, 2.0, 3.0), white);
            }
            for i in 0..5 {
                let t = i as f32;
                self.fill(rect(mark.x + 6.0 + t, mark.y + 7.0 - t, 2.0, 3.0), white);
            }
        }
        let color = if checked {
            [196, 181, 80, 255]
        } else {
            [216, 222, 211, 255]
        };
        self.paints.push(Paint::Text(
            rect(r.x + 24.0, r.y, r.w - 24.0, r.h),
            label.into(),
            color,
            Align::Left,
            Role::Normal,
        ));
    }

    pub fn slider(&mut self, id: usize, r: Rect, fraction: f32, tip: &str) {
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

    /// Retail VGUI ComboBox: sunken field + glyph arrow (no raised button plate).
    pub fn combo_box(&mut self, id: usize, r: Rect, value: &str, open: bool) {
        self.combo_box_enabled(id, r, value, open, true);
    }

    pub fn combo_box_enabled(
        &mut self,
        id: usize,
        r: Rect,
        value: &str,
        open: bool,
        enabled: bool,
    ) {
        if enabled {
            self.hit(id, r, true, "");
        }
        self.fill(
            r,
            self.theme.colors(
                &["TextEntry.BgColor", "ListPanel.BgColor", "ControlDarkBG"],
                [62, 70, 55, 255],
            ),
        );
        self.bevel(r, "comboboxborder", true);
        // The open menu takes the highlight from the field.
        let armed = enabled && !open && self.input.focus == Some(id);
        // Create Server / TextEntry selection: dull Orange plate, white text.
        let arrow_w = 15.0_f32.min((r.w * 0.45).max(11.0));
        let text_r = rect(r.x + 3.0, r.y + 1.0, (r.w - arrow_w - 5.0).max(0.0), r.h);
        let (fg, plate) = if !enabled {
            (
                self.theme.colors(
                    &["Label.DisabledFgColor", "DisabledText1", "DullWhite"],
                    [117, 128, 111, 255],
                ),
                None,
            )
        } else if armed {
            (
                self.theme.colors(
                    &["SectionedListPanel.SelectedTextColor", "White"],
                    [255, 255, 255, 255],
                ),
                Some([149, 136, 49, 255]),
            )
        } else {
            // Idle Create Server combo value is white/off-white (not gold — gold is Map label).
            (
                self.theme.colors(
                    &["Label.TextColor", "ControlText", "OffWhite", "White"],
                    [216, 222, 211, 255],
                ),
                None,
            )
        };
        self.paints.push(match plate {
            Some(plate) => Paint::Selected(
                rect(
                    text_r.x,
                    text_r.y + 3.0,
                    text_r.w,
                    (text_r.h - 6.0).max(0.0),
                ),
                value.into(),
                fg,
                plate,
                0..value.len(),
            ),
            None => Paint::Text(text_r, value.into(), fg, Align::Left, Role::Normal),
        });
        let arrow_color = if !enabled {
            self.theme.colors(
                &["ComboBoxButton.DisabledArrowColor", "DisabledText1"],
                [117, 128, 111, 255],
            )
        } else if self.input.hover == Some(id) {
            self.theme.colors(
                &["ComboBoxButton.ArmedArrowColor", "White"],
                [255, 255, 255, 255],
            )
        } else {
            self.theme.colors(
                &["ComboBoxButton.ArrowColor", "DullWhite"],
                [176, 174, 174, 255],
            )
        };
        // Compact ▼ glyph on the field (retail ComboBoxButton has no raised plate).
        let cx = r.x + r.w - arrow_w * 0.5 - 2.0;
        let cy = r.y + r.h * 0.5;
        for line in 0..4 {
            let half = (3 - line) as f32;
            self.fill(
                rect(cx - half, cy - 2.0 + line as f32, 2.0 * half + 1.0, 1.0),
                arrow_color,
            );
        }
    }

    /// Raised Menu panel used by ComboBox / context menus.
    pub fn menu(&mut self, r: Rect) {
        self.fill(
            r,
            self.theme.colors(
                &["Menu.BgColor", "Frame.BgColor", "ControlBG"],
                [76, 88, 68, 255],
            ),
        );
        self.bevel(r, "menuborder", false);
    }

    /// Single Menu row. The owner decides which row is armed, so the plate
    /// stays put until the pointer or keyboard moves it.
    pub fn menu_item(&mut self, id: usize, r: Rect, label: &str, hot: bool) {
        self.hit(id, r, true, "");
        if hot {
            self.fill(r, [149, 136, 49, 255]);
        }
        let color = if hot { [255; 4] } else { [160, 170, 149, 255] };
        self.paints.push(Paint::Text(
            rect(r.x + 5.0, r.y, (r.w - 7.0).max(0.0), r.h),
            label.into(),
            color,
            Align::Left,
            Role::Normal,
        ));
    }

    /// Menu scroll bar: square arrow buttons, flat track and a plain nob.
    /// A column menu row: tick while shown, dimmed when it cannot be hidden.
    pub fn column_item(
        &mut self,
        id: usize,
        r: Rect,
        label: &str,
        shown: bool,
        enabled: bool,
        hot: bool,
    ) {
        self.hit(id, r, enabled, "");
        if hot {
            self.fill(r, [149, 136, 49, 255]);
        }
        let color = if hot {
            [255; 4]
        } else if enabled {
            [160, 170, 149, 255]
        } else {
            [40, 46, 34, 255]
        };
        if shown {
            let y = r.y + ((r.h - 8.0) * 0.5).floor();
            for (dx, dy) in [(0, 3), (1, 4), (2, 5), (3, 4), (4, 3), (5, 2), (6, 1)] {
                self.fill(rect(r.x + 6.0 + dx as f32, y + dy as f32, 1.0, 2.0), color);
            }
        }
        self.paints.push(Paint::Text(
            rect(r.x + 18.0, r.y, r.w - 20.0, r.h),
            label.into(),
            color,
            Align::Left,
            Role::Normal,
        ));
    }

    pub fn menu_scroll_bar(
        &mut self,
        ids: [usize; 3],
        r: Rect,
        offset: usize,
        visible: usize,
        total: usize,
    ) {
        let [id, up, down] = ids;
        let face = self.theme.color("Frame.BgColor", [76, 88, 68, 255]);
        let edge = 18.0_f32.min(r.h / 2.0);
        let track = rect(r.x, r.y + edge, r.w, (r.h - edge * 2.0).max(0.0));
        self.hit(id, track, true, "");
        self.fill(track, [90, 106, 80, 255]);
        let nob =
            (track.h * visible as f32 / total.max(1) as f32).clamp(23.0_f32.min(track.h), track.h);
        let position = offset as f32 / total.saturating_sub(visible).max(1) as f32;
        let nob = rect(
            r.x,
            (track.y + (track.h - nob) * position.clamp(0.0, 1.0)).round(),
            r.w,
            nob,
        );
        self.fill(nob, face);
        self.bevel(nob, "buttonborder", false);
        for (id, y, upward) in [(up, r.y, true), (down, r.y + r.h - edge, false)] {
            let button = rect(r.x, y, r.w, edge);
            self.hit(id, button, true, "");
            self.fill(button, face);
            let pressed = self.input.pressed == Some(id);
            self.bevel(button, "buttonborder", pressed);
            for line in 0..4 {
                let half = if upward { line } else { 3 - line } as f32;
                self.fill(
                    rect(
                        button.x + 8.0 - half,
                        button.y + 6.0 + line as f32,
                        2.0 * half + 2.0,
                        1.0,
                    ),
                    [176, 174, 174, 255],
                );
            }
        }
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
        let track = self.theme.colors(
            &["ScrollBar.BgColor", "ScrollBarSlider.BgColor"],
            [90, 106, 80, 255],
        );
        self.fill(r, track);
        if total > visible && r.h > 2.0 {
            self.hit(id, r, true, "Drag to scroll");
            let h = (r.h * visible as f32 / total as f32).clamp(16.0_f32.min(r.h), r.h);
            let pos = offset as f32 / total.saturating_sub(visible).max(1) as f32;
            let thumb = rect(r.x, r.y + (r.h - h) * pos.clamp(0.0, 1.0), r.w, h);
            self.fill(
                thumb,
                self.theme
                    .colors(&["ScrollBarButton.BgColor", "ControlBG"], [76, 88, 68, 255]),
            );
            self.bevel(thumb, "buttonborder", self.input.pressed == Some(id));
        }
    }

    pub fn property_sheet(
        &mut self,
        r: Rect,
        base: usize,
        labels: &[&str],
        selected: usize,
    ) -> Rect {
        // Options-style: fixed tab cells + slightly darker strip.
        self.property_sheet_ex(r, base, labels, selected, 84.0, true)
    }

    /// Create Server-style sheet: auto-fit tab widths, flat strip (= body).
    pub fn property_sheet_sized(
        &mut self,
        r: Rect,
        base: usize,
        labels: &[&str],
        selected: usize,
        tab_w: f32,
    ) -> Rect {
        self.property_sheet_ex(r, base, labels, selected, tab_w, false)
    }

    /// Retail PropertyDialog sheet: TabBorder tabs + raised PropertySheet page.
    ///
    /// Matches `PropertySheet::PerformLayout` (tabheight=28): active tab at y+2
    /// tall 27, inactive at y+4 tall 25, page starts at y+28.
    pub fn property_sheet_classic(
        &mut self,
        r: Rect,
        base: usize,
        labels: &[&str],
        selected: usize,
    ) -> Rect {
        self.property_sheet_tabs(r, base, labels, selected, &[])
    }

    /// [`Self::property_sheet_classic`] with measured tab widths.
    pub fn property_sheet_tabs(
        &mut self,
        r: Rect,
        base: usize,
        labels: &[&str],
        selected: usize,
        widths: &[f32],
    ) -> Rect {
        let tab_h = 28.0;
        let page_bg = self
            .theme
            .colors(&["Frame.BgColor", "ControlBG"], [76, 88, 68, 255]);
        // PageTab draws on the sheet — same Frame.Bg for active and idle (not ControlDark).
        let gold = self.theme.colors(
            &["PropertySheet.SelectedTextColor", "BrightControlText"],
            [196, 181, 80, 255],
        );
        let idle = [255; 4];
        // Retail sheet page sits ON the dialog (RaisedBorder), same Frame.Bg — not sunken.
        // Overlap page 1px under tabs so TabActiveBorder opens into the sheet.
        let page = rect(r.x, r.y + tab_h, r.w, (r.h - tab_h).max(0.0));
        self.fill(page, page_bg);
        self.bevel(page, "propertysheetborder", false);
        let mut x = r.x;
        let mut active_tab = None;
        let tab_draw_h = tab_h - 1.0;
        for (index, label) in labels.iter().enumerate() {
            let active = index == selected;
            // PageTab sizes to its text with a 64px minimum.
            let width = widths.get(index).copied().unwrap_or_else(|| {
                ((label.chars().count() as f32) * 8.0 + 17.0).clamp(64.0, 100.0)
            });
            let tab = if active {
                rect(x, r.y + 2.0, width, tab_draw_h)
            } else {
                // Ends at the page top so its edge line stays visible below.
                rect(x, r.y + 4.0, width, tab_h - 4.0)
            };
            x += width + 1.0;
            self.hit(base + index, tab, true, "");
            self.fill(tab, page_bg);
            self.bevel(
                tab,
                if active {
                    "tabactiveborder"
                } else {
                    "tabborder"
                },
                false,
            );
            self.paints.push(Paint::Text(
                // Both tab states share one baseline.
                rect(tab.x + 6.0, r.y + 6.0, (tab.w - 8.0).max(0.0), 20.0),
                (*label).into(),
                if active { gold } else { idle },
                Align::Left,
                Role::Normal,
            ));
            if active {
                active_tab = Some(tab);
            }
        }
        // Open the active tab into the page (cover page top edge under the tab).
        if let Some(tab) = active_tab {
            self.fill(
                rect(tab.x + 1.0, page.y, (tab.w - 2.0).max(0.0), 3.0),
                page_bg,
            );
        }
        // .res xpos/ypos are relative to the page itself.
        page
    }

    fn property_sheet_ex(
        &mut self,
        r: Rect,
        base: usize,
        labels: &[&str],
        selected: usize,
        tab_w: f32,
        dark_strip: bool,
    ) -> Rect {
        // Gold active text + underline, vertical hairlines, sheet hairline below.
        let tab_h = 24.0;
        let body_bg = self
            .theme
            .colors(&["Frame.BgColor", "ControlBG"], [76, 88, 68, 255]);
        let strip_bg = if dark_strip {
            self.theme.colors(
                &["PropertySheet.BgColor", "ControlDarkBG", "BgColor"],
                [64, 74, 58, 255],
            )
        } else {
            // Create Server: tabs sit on Frame.Bg (no darker band).
            self.theme
                .opaque(&["PropertySheet.BgColor"], body_bg)
                .unwrap_or(body_bg)
        };
        let gold = self.theme.colors(
            &["PropertySheet.SelectedTextColor", "BrightControlText"],
            [196, 181, 80, 255],
        );
        let idle = self.theme.colors(
            &["PropertySheet.TextColor", "Label.TextColor", "OffWhite"],
            [216, 216, 216, 255],
        );
        let divider = self
            .theme
            .colors(&["Border.Dark", "BorderDark", "Black"], [40, 46, 34, 255]);
        self.fill(rect(r.x, r.y, r.w, tab_h), strip_bg);
        let body = rect(r.x, r.y + tab_h, r.w, (r.h - tab_h).max(0.0));
        self.fill(body, body_bg);
        // Hairline under the strip (broken under the active underline).
        self.fill(rect(r.x, body.y - 1.0, r.w, 1.0), divider);
        let mut x = r.x;
        for (index, label) in labels.iter().enumerate() {
            let active = index == selected;
            // Fit short labels (Server/Game) without the wide Options tab cells.
            let width = if tab_w > 0.0 {
                tab_w
            } else {
                ((label.chars().count() as f32) * 7.0 + 18.0).clamp(48.0, 120.0)
            };
            let tab = rect(x, r.y, width, tab_h);
            x += width;
            self.hit(base + index, tab, true, "");
            if index + 1 < labels.len() {
                self.fill(
                    rect(tab.x + tab.w - 1.0, tab.y + 5.0, 1.0, tab.h - 10.0),
                    divider,
                );
            }
            let color = if active { gold } else { idle };
            self.paints.push(Paint::Text(
                rect(tab.x + 8.0, tab.y + 1.0, tab.w - 12.0, tab.h - 4.0),
                (*label).into(),
                color,
                Align::Left,
                Role::Normal,
            ));
            if active {
                let underline_w =
                    ((label.chars().count() as f32) * 7.0 + 2.0).clamp(16.0, tab.w - 14.0);
                self.fill(
                    rect(tab.x + 8.0, tab.y + tab.h - 3.0, underline_w, 1.0),
                    gold,
                );
                // Cover the strip hairline under the active tab.
                self.fill(rect(tab.x + 4.0, body.y - 1.0, tab.w - 8.0, 1.0), body_bg);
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

    /// A small dark plate below the pointer, around text `text_width` wide.
    pub fn tooltip(&mut self, point: [f32; 2], label: &str, text_width: f32) {
        let width = text_width.ceil() + 16.0;
        let height = 21.0;
        let x = (point[0] + 10.0).min(self.clip.w - width - 3.0).max(0.0);
        // Above the pointer where there is no room below it.
        let below = point[1] + 20.0;
        let y = if below + height + 3.0 > self.clip.h {
            point[1] - height - 6.0
        } else {
            below
        };
        let edge = self
            .theme
            .colors(&["Border.Bright", "BorderBright"], [136, 145, 128, 255]);
        // Shadow, then the outline with its corners left out, then the face.
        self.fill(
            rect(x + 3.0, y + 3.0, width - 2.0, height - 1.0),
            [0, 0, 0, 50],
        );
        self.fill(
            rect(x + 2.0, y + 2.0, width - 2.0, height - 1.0),
            [0, 0, 0, 60],
        );
        self.fill(rect(x + 1.0, y, width - 2.0, 1.0), edge);
        self.fill(rect(x + 1.0, y + height - 1.0, width - 2.0, 1.0), edge);
        self.fill(rect(x, y + 1.0, 1.0, height - 2.0), edge);
        self.fill(rect(x + width - 1.0, y + 1.0, 1.0, height - 2.0), edge);
        self.fill(
            rect(x + 1.0, y + 1.0, width - 2.0, height - 2.0),
            [40, 46, 34, 255],
        );
        self.paints.push(Paint::Text(
            rect(x, y, width, height),
            label.into(),
            [232, 236, 226, 255],
            Align::Center,
            Role::Small,
        ));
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
