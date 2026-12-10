use crate::{
    keyvalues::Value,
    scheme::{Color, Localization, Scheme},
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(self, [x, y]: [f32; 2]) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }

    pub fn intersect(self, other: Self) -> Self {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        Self {
            x,
            y,
            w: ((self.x + self.w).min(other.x + other.w) - x).max(0.0),
            h: ((self.y + self.h).min(other.y + other.h) - y).max(0.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Metric {
    Pixels(f32),
    Opposite(f32),
    End(f32),
    Center(f32),
    Fill(f32),
}

impl Metric {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (number, build): (&str, fn(f32) -> Self) =
            match text.as_bytes().first()?.to_ascii_lowercase() {
                b'o' => (&text[1..], Self::Opposite),
                b'r' => (&text[1..], Self::End),
                b'c' => (&text[1..], Self::Center),
                b'f' => (&text[1..], Self::Fill),
                _ => (text, Self::Pixels),
            };
        let value: f32 = number.parse().ok()?;
        value.is_finite().then(|| build(value))
    }

    fn resolve(self, parent: f32, opposite: f32, scale: f32) -> f32 {
        match self {
            Self::Pixels(n) => n * scale,
            Self::Opposite(n) => opposite * n,
            Self::End(n) | Self::Fill(n) => parent - n * scale,
            Self::Center(n) => parent * 0.5 + n * scale,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub x: Metric,
    pub y: Metric,
    pub width: Metric,
    pub height: Metric,
    pub proportional: bool,
}

impl Layout {
    pub fn pixels(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self {
            x: Metric::Pixels(x),
            y: Metric::Pixels(y),
            width: Metric::Pixels(w),
            height: Metric::Pixels(h),
            proportional: false,
        }
    }

    pub fn resolve(self, parent: Rect, viewport_height: f32) -> Rect {
        let scale = if self.proportional {
            viewport_height / 480.0
        } else {
            1.0
        };
        let (mut w, mut h) = (
            self.width.resolve(parent.w, 0.0, scale),
            self.height.resolve(parent.h, 0.0, scale),
        );
        match (self.width, self.height) {
            (Metric::Opposite(_), Metric::Opposite(_)) => {}
            (Metric::Opposite(n), _) => w = h * n,
            (_, Metric::Opposite(n)) => h = w * n,
            _ => {}
        }
        Rect {
            x: parent.x + self.x.resolve(parent.w, w, scale),
            y: parent.y + self.y.resolve(parent.h, h, scale),
            w: w.max(0.0),
            h: h.max(0.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Panel,
    Frame,
    Label,
    Button,
    ImagePanel,
    TextEntry,
    CheckButton,
    ComboBox,
    ListPanel,
    ScrollBar,
    PropertySheet,
    MessageBox,
    QueryBox,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug)]
pub struct Panel {
    pub kind: Kind,
    pub layout: Layout,
    pub name: String,
    pub children: Vec<Self>,
    pub label: String,
    pub align: Align,
    pub command: Option<String>,
    pub font: String,
    pub image: Option<String>,
    pub fill: Option<Color>,
    pub paint_background: bool,
    pub paint_border: bool,
    pub checked: bool,
    pub visible: bool,
    pub enabled: bool,
    pub z: i32,
    pub tab: i32,
}

impl Panel {
    pub fn new(kind: Kind, layout: Layout) -> Self {
        Self {
            kind,
            layout,
            name: String::new(),
            children: Vec::new(),
            label: String::new(),
            align: Align::Left,
            command: None,
            font: "Default".into(),
            image: None,
            fill: None,
            paint_background: true,
            paint_border: true,
            checked: false,
            visible: true,
            enabled: true,
            z: 0,
            tab: 0,
        }
    }

    pub fn import(name: &str, value: &Value, scheme: &Scheme, language: &Localization) -> Self {
        let string = |key| value.text(key).unwrap_or_default();
        let number = |key| string(key).parse().unwrap_or_default();
        let metric = |key, default| Metric::parse(string(key)).unwrap_or(Metric::Pixels(default));
        let control = string("ControlName").to_ascii_lowercase();
        let kind = match control.as_str() {
            "frame" => Kind::Frame,
            "label" => Kind::Label,
            "button" => Kind::Button,
            "imagepanel" => Kind::ImagePanel,
            "textentry" => Kind::TextEntry,
            "listpanel" => Kind::ListPanel,
            "scrollbar" => Kind::ScrollBar,
            "propertysheet" => Kind::PropertySheet,
            "messagebox" => Kind::MessageBox,
            "querybox" => Kind::QueryBox,
            _ if control.contains("combobox") => Kind::ComboBox,
            _ if control.contains("checkbutton") || control.contains("togglecheck") => {
                Kind::CheckButton
            }
            _ if control.ends_with("textentry") => Kind::TextEntry,
            _ if control.ends_with("label") => Kind::Label,
            _ if control.ends_with("dialog") => Kind::Frame,
            _ if control.contains("slider") => Kind::ScrollBar,
            _ if control.ends_with("button") => Kind::Button,
            _ => Kind::Panel,
        };
        let mut panel = Self::new(
            kind,
            Layout {
                x: metric("xpos", 0.0),
                y: metric("ypos", 0.0),
                width: metric("wide", 64.0),
                height: metric("tall", 24.0),
                proportional: string("proportional") == "1",
            },
        );
        panel.name = value.text("fieldName").unwrap_or(name).into();
        panel.label = language
            .resolve(
                value
                    .text("labelText")
                    .or_else(|| value.text("title"))
                    .unwrap_or_default(),
            )
            .into();
        let alignment = string("textAlignment").to_ascii_lowercase();
        panel.align = if alignment.ends_with("east") || alignment == "right" {
            Align::Right
        } else if alignment.ends_with("west") || alignment == "left" || alignment.is_empty() {
            Align::Left
        } else {
            Align::Center
        };
        panel.font = value.text("font").unwrap_or("Default").into();
        panel.command = value
            .text("command")
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        panel.image = value
            .text("image")
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        panel.fill = scheme.resolve_color(string("fillcolor"));
        panel.paint_background = string("paintbackground") != "0";
        panel.paint_border = string("PaintBorder") != "0";
        panel.checked = string("selected") == "1" || string("checked") == "1";
        panel.visible = string("visible") != "0";
        panel.enabled = string("enabled") != "0";
        panel.z = number("zpos");
        panel.tab = number("tabPosition");
        panel.children = value
            .entries()
            .iter()
            .filter(|(_, child)| child.get("ControlName").is_some())
            .map(|(name, child)| Self::import(name, child, scheme, language))
            .collect();
        panel.children.sort_by_key(|panel| panel.z);
        panel
    }

    pub fn visit(
        &self,
        parent: Rect,
        clip: Rect,
        height: f32,
        visit: &mut impl FnMut(&Self, Rect, Rect),
    ) {
        if self.visible {
            let bounds = self.layout.resolve(parent, height);
            let clip = clip.intersect(bounds);
            if clip.w > 0.0 && clip.h > 0.0 {
                visit(self, bounds, clip);
                for child in &self.children {
                    child.visit(bounds, clip, height, visit);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchored_proportional_and_clipped() {
        let layout = Layout {
            x: Metric::parse("r40").unwrap(),
            y: Metric::parse("c-20").unwrap(),
            width: Metric::parse("f10").unwrap(),
            height: Metric::parse("o0.5").unwrap(),
            proportional: true,
        };
        let parent = Rect {
            x: 10.0,
            y: 20.0,
            w: 300.0,
            h: 400.0,
        };
        let bounds = layout.resolve(parent, 960.0);
        assert_eq!(
            bounds,
            Rect {
                x: 230.0,
                y: 180.0,
                w: 280.0,
                h: 140.0
            }
        );
        assert_eq!(parent.intersect(bounds).w, 80.0);
        assert!(!parent.contains([310.0, 100.0]));
    }
}
