//! The team and class choosers of the Steam client: `Teammenu.res` and
//! `Classmenu_*.res` over the panel of `BackgroundPanel.res`.

use std::sync::Arc;

use gui::{
    layout::{Align, Panel, Rect},
    scheme::{Color, Localization, Scheme},
    widgets::rect,
};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

use super::Action;
use crate::{
    game_files::GameFiles,
    gui_renderer::{Draw, Face, Paint},
    settings::Effect,
    tga::Tga,
};

/// The layouts are written for a screen of this size.
const VIRTUAL: [f32; 2] = [640.0, 480.0];
/// Retail frames sit this far below the position their layout gives.
const FRAME_INSET: f32 = 5.0;
const PANEL: Color = [0, 0, 0, 196];
const GAP: Color = [196, 176, 120, 190];
const ORANGE: Color = [255, 176, 0, 255];
const DIM: Color = [255, 176, 0, 165];
const TITLE: Color = [255, 174, 0, 255];
const BUTTON: Color = [0, 0, 0, 64];
const ARMED: Color = [255, 176, 0, 100];
const BORDER: Color = [188, 112, 0, 128];
/// Pictures of the classes.
const PICTURE: [f32; 2] = [256.0, 196.0];
/// Height of the text and of a line of it, in layout units.
const TEXT: f32 = 9.8;
const LINE: f32 = 10.4;
const MAP_LINE: f32 = 12.0;
/// The box of the class picture and the scroll bar of the map description.
const PICTURE_BOX: [f32; 2] = [299.0, 196.0];
const SCROLL_BAR: f32 = 23.0;

struct Button {
    bounds: Rect,
    /// The key that chooses it; the label shows it.
    digit: Option<u32>,
    label: String,
    command: String,
    class: Option<Class>,
}

struct Class {
    picture: Option<Arc<Tga>>,
    name: String,
    about: Vec<String>,
}

enum Body {
    /// The description of the map, one entry a line of the file.
    Team {
        area: Rect,
        lines: Vec<String>,
        scroll: usize,
    },
    Class {
        area: Rect,
        shown: usize,
    },
}

pub struct Chooser {
    title: String,
    title_at: Rect,
    buttons: Vec<Button>,
    body: Body,
    logo: Option<Arc<Tga>>,
    face: Option<Face>,
    hover: Option<usize>,
    focus: Option<usize>,
    pressed: Option<usize>,
    point: [f32; 2],
    /// Screen pixels of the layout's top left corner, and of one unit of it.
    origin: [f32; 2],
    scale: f32,
    /// Lines of the description that fit, as last painted and wrapped.
    fit: (usize, usize),
    /// The pointer's offset down the slider it holds.
    drag: Option<f32>,
}

/// Whether `keys`, the slots the server's `VGUIMenu` allows, has `digit`.
fn allowed(keys: u16, digit: u32) -> bool {
    let bit = if digit == 0 { 9 } else { digit - 1 };
    keys == 0 || keys & (1 << bit) != 0
}

/// The picture and the text of a class, by the name of its button.
fn class_art(button: &str) -> Option<(&'static str, &'static str)> {
    Some(match button {
        "terror" => ("terror", "Terror"),
        "leet" => ("leet", "Leet"),
        "arctic" => ("arctic", "Arctic"),
        "guerilla" => ("guerilla", "Guerilla"),
        "urban" => ("urban", "Urban"),
        "gsg9" => ("gsg9", "GSG9"),
        "sas" => ("sas", "SAS"),
        "gign" => ("gign", "GIGN"),
        "autoselect_t" => ("t_random", "AutoSelect"),
        "autoselect_ct" => ("ct_random", "AutoSelect"),
        _ => return None,
    })
}

fn image(files: &GameFiles, name: &str) -> Option<Tga> {
    let path = files.find(&format!("gfx/vgui/{name}.tga"))?;
    Tga::parse(&std::fs::read(path).ok()?).ok()
}

/// The text of a map for its players: the map's own, or the game's.
fn description(files: &GameFiles, map: &str) -> Vec<String> {
    let text = [map, "default"]
        .iter()
        .find_map(|name| files.find(&format!("maps/{name}.txt")))
        .and_then(|path| std::fs::read(path).ok());
    let Some(text) = text else {
        return vec![map.to_owned()];
    };
    // Lines end in CR LF; the retail page on Linux shows each end twice.
    String::from_utf8_lossy(&text)
        .lines()
        .map(|line| line.replace('\t', "    ").trim_end().to_owned())
        .collect()
}

impl Chooser {
    /// Reads the layout `path`; `None` when the game has none of it.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        files: &GameFiles,
        path: &str,
        keys: u16,
        map: &str,
        scheme: &Scheme,
        language: &Localization,
        face: Option<Face>,
    ) -> Option<Self> {
        let value = super::game_ui::load_resource(files, path)?;
        let team = path.ends_with("Teammenu.res");
        let parent = rect(0.0, 0.0, VIRTUAL[0], VIRTUAL[1]);
        let panels: Vec<(Panel, Option<String>)> = value
            .root()
            .entries()
            .iter()
            .filter(|(_, child)| child.get("ControlName").is_some())
            .map(|(name, child)| {
                let mut panel = Panel::import(name, child, scheme, language);
                panel.layout.proportional = false;
                // The class buttons list an empty label before the real one.
                if let Some(label) = child
                    .entries()
                    .iter()
                    .filter(|(key, _)| key.eq_ignore_ascii_case("labelText"))
                    .filter_map(|(_, text)| text.as_text())
                    .rfind(|text| !text.is_empty())
                {
                    panel.label = language.resolve(label).into();
                }
                // Some buttons spell the key `Command`.
                let command = panel
                    .command
                    .clone()
                    .or_else(|| child.text("Command").map(str::to_owned));
                (panel, command)
            })
            .collect();
        let named = |name: &str| {
            panels
                .iter()
                .find(|(panel, _)| panel.name.eq_ignore_ascii_case(name))
                .map(|(panel, _)| panel.layout.resolve(parent, VIRTUAL[1]))
        };
        let frame = named(if team { "TeamMenu" } else { "ClassMenu" })?;
        let place = |bounds: Rect| {
            rect(
                frame.x + bounds.x,
                frame.y + FRAME_INSET + bounds.y,
                bounds.w,
                bounds.h,
            )
        };
        let mut buttons = Vec::new();
        for (panel, command) in &panels {
            let Some(command) = command else {
                continue;
            };
            let name = panel.name.to_ascii_lowercase();
            // Condition Zero's extra classes have no place here.
            if !panel.visible || matches!(name.as_str(), "militia" | "spetsnaz") {
                continue;
            }
            let label = panel.label.replace('&', "");
            let digit = label.chars().next().and_then(|ch| ch.to_digit(10));
            // The server says which teams and ways out are open.
            if digit.is_some_and(|digit| (team || digit == 0) && !allowed(keys, digit)) {
                continue;
            }
            let class = class_art(&name).map(|(picture, text)| {
                let key = format!("#Cstrike_{text}_Label");
                let about = language.resolve(&key).replace("\\n", "\n");
                Class {
                    picture: image(files, picture).map(Arc::new),
                    name: picture.to_owned(),
                    about: about.lines().map(|line| line.trim().to_owned()).collect(),
                }
            });
            buttons.push(Button {
                bounds: place(panel.layout.resolve(parent, VIRTUAL[1])),
                digit,
                label,
                command: command.clone(),
                class,
            });
        }
        let body = if team {
            Body::Team {
                area: place(named("MapInfo")?),
                lines: description(files, map),
                scroll: 0,
            }
        } else {
            let at = named("ClassInfo")?;
            Body::Class {
                area: place(rect(at.x, at.y, PICTURE_BOX[0], PICTURE_BOX[1])),
                shown: buttons.iter().position(|b| b.class.is_some()).unwrap_or(0),
            }
        };
        let heading = if team { "joinTeam" } else { "joinClass" };
        let title = panels
            .iter()
            .find(|(panel, _)| panel.name.eq_ignore_ascii_case(heading))
            .map(|(panel, _)| panel.label.clone())
            .unwrap_or_default();
        // The logo is white; the scheme paints it in the title's colour.
        let logo = image(files, "CS_logo").map(|mut logo| {
            for pixel in logo.rgba.chunks_exact_mut(4) {
                for (channel, tint) in pixel.iter_mut().zip(&TITLE[..3]) {
                    *channel = (u16::from(*channel) * u16::from(*tint) / 255) as u8;
                }
            }
            Arc::new(logo)
        });
        Some(Self {
            title,
            title_at: place(named(heading)?),
            buttons,
            body,
            logo,
            face,
            hover: None,
            focus: None,
            pressed: None,
            point: [0.0; 2],
            origin: [0.0; 2],
            scale: 1.0,
            fit: (0, 0),
            drag: None,
        })
    }

    fn screen(&self, at: Rect) -> Rect {
        rect(
            (self.origin[0] + at.x * self.scale).round(),
            (self.origin[1] + at.y * self.scale).round(),
            (at.w * self.scale).round(),
            (at.h * self.scale).round(),
        )
    }

    pub fn paint(&mut self, size: [f32; 2], out: &mut Vec<Draw>) {
        let clip = rect(0.0, 0.0, size[0], size[1]);
        self.scale = (size[0] / VIRTUAL[0]).min(size[1] / VIRTUAL[1]);
        self.origin = [
            (size[0] - VIRTUAL[0] * self.scale) * 0.5,
            (size[1] - VIRTUAL[1] * self.scale) * 0.5,
        ];
        let scale = self.scale;
        let panel = self.screen(rect(20.0, 20.0, 600.0, 440.0));
        rounded(out, clip, panel, (10.0 * scale).round(), PANEL);
        fill(out, clip, self.screen(rect(20.0, 72.0, 600.0, 1.0)), GAP);
        if let Some(logo) = &self.logo {
            out.push(Draw {
                clip,
                paint: Paint::Image(
                    self.screen(rect(26.0, 26.0, 40.0, 40.0)),
                    "chooser/logo".into(),
                    logo.clone(),
                ),
            });
        }
        self.text(out, self.screen(self.title_at), &self.title, 20.0, TITLE);

        let armed = self.hover.or(self.focus);
        for (index, button) in self.buttons.iter().enumerate() {
            let bounds = self.screen(button.bounds);
            let background = if armed == Some(index) { ARMED } else { BUTTON };
            fill(out, clip, bounds, background);
            outline(out, clip, bounds, BORDER);
            let inner = rect(
                bounds.x + 3.0 * scale,
                bounds.y,
                bounds.w - 6.0 * scale,
                bounds.h,
            );
            self.text(out, inner, &button.label, TEXT, ORANGE);
        }

        match &self.body {
            Body::Team { .. } => self.paint_description(clip, out),
            Body::Class { area, shown } => {
                let (area, shown) = (*area, *shown);
                let bounds = self.screen(area);
                fill(out, clip, bounds, BUTTON);
                let Some(class) = self.buttons.get(shown).and_then(|b| b.class.as_ref()) else {
                    return;
                };
                if let Some(picture) = &class.picture {
                    out.push(Draw {
                        clip,
                        paint: Paint::Image(
                            self.screen(rect(area.x, area.y, PICTURE[0], PICTURE[1])),
                            format!("chooser/{}", class.name),
                            picture.clone(),
                        ),
                    });
                }
                outline(out, clip, bounds, BORDER);
                for (row, line) in class.about.iter().enumerate() {
                    let at = rect(area.x, area.y + 214.0 + row as f32 * LINE, 400.0, LINE);
                    self.text(out, self.screen(at), line, TEXT, DIM);
                }
            }
        }
    }

    /// The description, wrapped to its box.
    fn wrapped(&self, width: f32) -> Vec<String> {
        let Body::Team { lines, .. } = &self.body else {
            return Vec::new();
        };
        // An average letter of the face is a little over half its height.
        let columns = ((width / (TEXT * 0.52)) as usize).max(1);
        super::motd::wrap(&lines.join("\n"), columns)
    }

    /// The scroll bar: the whole of it, its two arrows and the slider.
    fn scroll_bar(&self) -> Option<[Rect; 4]> {
        let Body::Team { area, scroll, .. } = &self.body else {
            return None;
        };
        let bar = rect(area.x + area.w - SCROLL_BAR, area.y, SCROLL_BAR, area.h);
        let up = rect(bar.x, bar.y, bar.w, SCROLL_BAR);
        let down = rect(bar.x, bar.y + bar.h - SCROLL_BAR, bar.w, SCROLL_BAR);
        let track = bar.h - 2.0 * SCROLL_BAR;
        let (rows, total) = self.fit;
        let shown = (rows as f32 / total.max(1) as f32).min(1.0);
        let height = (track * shown).max(SCROLL_BAR.min(track));
        let most = total.saturating_sub(rows);
        let along = if most == 0 {
            0.0
        } else {
            *scroll as f32 / most as f32
        };
        let slider = rect(
            bar.x,
            bar.y + SCROLL_BAR + (track - height) * along,
            bar.w,
            height,
        );
        Some([bar, up, down, slider])
    }

    fn scroll_to(&mut self, row: isize) {
        let most = self.fit.1.saturating_sub(self.fit.0);
        if let Body::Team { scroll, .. } = &mut self.body {
            *scroll = row.clamp(0, most as isize) as usize;
        }
    }

    fn scroll_by(&mut self, rows: isize) {
        if let Body::Team { scroll, .. } = &self.body {
            let row = *scroll as isize + rows;
            self.scroll_to(row);
        }
    }

    fn paint_description(&mut self, clip: Rect, out: &mut Vec<Draw>) {
        let Body::Team { area, .. } = &self.body else {
            return;
        };
        let area = *area;
        let lines = self.wrapped(area.w - SCROLL_BAR - 8.0);
        let rows = ((area.h - 4.0) / MAP_LINE) as usize;
        self.fit = (rows, lines.len());
        self.scroll_by(0);
        let Body::Team { scroll, .. } = &self.body else {
            return;
        };
        let bounds = self.screen(area);
        fill(out, clip, bounds, BUTTON);
        for (row, line) in lines.iter().skip(*scroll).take(rows).enumerate() {
            let at = rect(
                area.x + 4.0,
                area.y + 2.0 + row as f32 * MAP_LINE,
                area.w - SCROLL_BAR - 8.0,
                MAP_LINE,
            );
            self.text(out, self.screen(at), line, TEXT, ORANGE);
        }
        outline(out, clip, bounds, BORDER);
        if let Some([bar, up, down, slider]) = self.scroll_bar() {
            for part in [bar, up, down, slider] {
                outline(out, clip, self.screen(part), BORDER);
            }
            for (part, arrow) in [(up, "▴"), (down, "▾")] {
                let at = self.screen(part);
                self.text_aligned(out, at, arrow, TEXT, ORANGE, Align::Center);
            }
        }
    }

    fn text(&self, out: &mut Vec<Draw>, bounds: Rect, text: &str, height: f32, color: Color) {
        self.text_aligned(out, bounds, text, height, color, Align::Left);
    }

    fn text_aligned(
        &self,
        out: &mut Vec<Draw>,
        bounds: Rect,
        text: &str,
        height: f32,
        color: Color,
        align: Align,
    ) {
        if let Some(face) = &self.face
            && !text.is_empty()
        {
            let face = Face {
                pixels: (height * self.scale).round().max(8.0) as u16,
                ..face.clone()
            };
            out.push(Draw {
                clip: bounds,
                paint: Paint::Text(bounds, text.to_owned(), face, color, align, None, None),
            });
        }
    }

    fn button_at(&self, point: [f32; 2]) -> Option<usize> {
        self.buttons
            .iter()
            .position(|button| self.screen(button.bounds).contains(point))
    }

    /// Shows the class of button `index` beside the list.
    fn show(&mut self, index: usize) {
        if let Body::Class { shown, .. } = &mut self.body
            && self.buttons.get(index).is_some_and(|b| b.class.is_some())
        {
            *shown = index;
        }
    }

    fn choose(&self, index: usize) -> Option<Action> {
        let command = self.buttons.get(index)?.command.trim();
        if command.eq_ignore_ascii_case("vguicancel") {
            return Some(Action::CloseGameUi);
        }
        Some(Action::Command(Effect::Forward(command.into())))
    }

    fn press_mouse(&mut self) {
        self.pressed = self.button_at(self.point);
        let Some([bar, up, down, slider]) = self.scroll_bar() else {
            return;
        };
        let point = self.point;
        if self.screen(up).contains(point) {
            self.scroll_by(-1);
        } else if self.screen(down).contains(point) {
            self.scroll_by(1);
        } else if self.screen(slider).contains(point) {
            self.drag = Some(point[1] - self.screen(slider).y);
        } else if self.screen(bar).contains(point) {
            let page = self.fit.0 as isize;
            let above = point[1] < self.screen(slider).y;
            self.scroll_by(if above { -page } else { page });
        }
    }

    fn drag_to(&mut self, y: f32) {
        let (Some(held), Some([bar, _, _, slider])) = (self.drag, self.scroll_bar()) else {
            return;
        };
        let top = self.screen(bar).y + SCROLL_BAR * self.scale;
        let room = (bar.h - 2.0 * SCROLL_BAR - slider.h) * self.scale;
        if room > 0.0 {
            let most = self.fit.1.saturating_sub(self.fit.0) as f32;
            self.scroll_to(((y - held - top) / room * most).round() as isize);
        }
    }

    pub fn event(&mut self, event: &WindowEvent) -> Option<Action> {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.point = [position.x as f32, position.y as f32];
                self.hover = self.button_at(self.point);
                if let Some(index) = self.hover {
                    self.show(index);
                }
                self.drag_to(self.point[1]);
            }
            WindowEvent::CursorLeft { .. } => self.hover = None,
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                if *state == ElementState::Pressed {
                    self.press_mouse();
                } else {
                    self.drag = None;
                    let pressed = self.pressed.take();
                    if pressed.is_some() && pressed == self.button_at(self.point) {
                        return self.choose(pressed?);
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let up = match delta {
                    MouseScrollDelta::LineDelta(_, y) => *y,
                    MouseScrollDelta::PixelDelta(at) => at.y as f32,
                };
                if up != 0.0 {
                    self.scroll_by(if up > 0.0 { -3 } else { 3 });
                }
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && !event.repeat =>
            {
                if let PhysicalKey::Code(code) = event.physical_key {
                    return self.key(code);
                }
            }
            _ => {}
        }
        None
    }

    fn key(&mut self, code: KeyCode) -> Option<Action> {
        use KeyCode::*;
        let digit = [
            [Digit0, Numpad0],
            [Digit1, Numpad1],
            [Digit2, Numpad2],
            [Digit3, Numpad3],
            [Digit4, Numpad4],
            [Digit5, Numpad5],
            [Digit6, Numpad6],
            [Digit7, Numpad7],
            [Digit8, Numpad8],
            [Digit9, Numpad9],
        ]
        .iter()
        .position(|keys| keys.contains(&code));
        if let Some(digit) = digit {
            let index = self
                .buttons
                .iter()
                .position(|button| button.digit == Some(digit as u32))?;
            return self.choose(index);
        }
        match code {
            Escape => return Some(Action::CloseGameUi),
            Enter | NumpadEnter => return self.choose(self.focus?),
            Tab | ArrowDown | ArrowUp if !self.buttons.is_empty() => {
                let count = self.buttons.len();
                let next = match self.focus {
                    None => 0,
                    Some(at) if code == ArrowUp => (at + count - 1) % count,
                    Some(at) => (at + 1) % count,
                };
                self.focus = Some(next);
                self.hover = None;
                self.show(next);
            }
            PageUp => self.scroll_by(-(self.fit.0 as isize)),
            PageDown => self.scroll_by(self.fit.0 as isize),
            _ => {}
        }
        None
    }
}

fn fill(out: &mut Vec<Draw>, clip: Rect, area: Rect, color: Color) {
    out.push(Draw {
        clip,
        paint: Paint::Rect(area, color),
    });
}

/// A line of one pixel round `area`.
fn outline(out: &mut Vec<Draw>, clip: Rect, area: Rect, color: Color) {
    let Rect { x, y, w, h } = area;
    for side in [
        rect(x, y, w, 1.0),
        rect(x, y + h - 1.0, w, 1.0),
        rect(x, y + 1.0, 1.0, h - 2.0),
        rect(x + w - 1.0, y + 1.0, 1.0, h - 2.0),
    ] {
        fill(out, clip, side, color);
    }
}

/// `area` filled with corners of `radius` pixels, a row at a time.
fn rounded(out: &mut Vec<Draw>, clip: Rect, area: Rect, radius: f32, color: Color) {
    let rows = radius.max(0.0) as usize;
    for row in 0..rows {
        let from = radius - row as f32 - 0.5;
        let inset = (radius - (radius * radius - from * from).sqrt()).round();
        for y in [area.y + row as f32, area.y + area.h - row as f32 - 1.0] {
            fill(
                out,
                clip,
                rect(area.x + inset, y, area.w - 2.0 * inset, 1.0),
                color,
            );
        }
    }
    let middle = rect(
        area.x,
        area.y + rows as f32,
        area.w,
        area.h - 2.0 * rows as f32,
    );
    fill(out, clip, middle, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(path: &str, keys: u16) -> Option<Chooser> {
        let home = std::env::var_os("HOME")?;
        let files = GameFiles::for_game_dir(
            &std::path::Path::new(&home).join(".steam/steam/steamapps/common/Half-Life/cstrike"),
        );
        // Labels as the game's strings give them.
        let mut language = Localization::default();
        for (key, label) in [
            ("Cstrike_Terrorist_Forces", "&1 T"),
            ("Cstrike_CT_Forces", "&2 CT"),
            ("Cstrike_Team_AutoAssign", "&5 AUTO"),
            ("Cstrike_Menu_Spectate", "&6 SPECTATE"),
            ("Cstrike_VIP_Team", "&3 VIP"),
            ("Cstrike_Cancel", "&0 CANCEL"),
            ("Cstrike_Urban", "&1 SEAL"),
            ("Cstrike_GSG9", "&2 GSG"),
            ("Cstrike_SAS", "&3 SAS"),
            ("Cstrike_GIGN", "&4 GIGN"),
            ("Cstrike_Auto_Select", "&5 AUTO"),
        ] {
            language.insert(key, label);
        }
        Chooser::open(
            &files,
            path,
            keys,
            "de_dust2",
            &Scheme::default(),
            &language,
            None,
        )
    }

    fn command(action: Option<Action>) -> Option<String> {
        match action {
            Some(Action::Command(Effect::Forward(command))) => Some(command),
            _ => None,
        }
    }

    #[test]
    fn keys_choose_only_what_the_server_offers() {
        // Teams one, two, automatic and the way out, as for a player in one.
        let keys = 1 | 1 << 1 | 1 << 4 | 1 << 9;
        let Some(mut menu) = open("UI/Teammenu.res", keys) else {
            return;
        };
        assert_eq!(menu.buttons.len(), 4);
        assert_eq!(
            command(menu.key(KeyCode::Digit2)).as_deref(),
            Some("jointeam 2")
        );
        assert!(menu.key(KeyCode::Digit6).is_none());
        assert!(matches!(
            menu.key(KeyCode::Digit0),
            Some(Action::CloseGameUi)
        ));

        let Some(mut classes) = open("UI/Classmenu_CT.res", 0x1ff) else {
            return;
        };
        // Four classes and the random one; no way out was offered.
        assert_eq!(classes.buttons.len(), 5);
        assert!(classes.buttons.iter().all(|button| button.digit.is_some()));
        assert_eq!(
            command(classes.key(KeyCode::Digit3)).as_deref(),
            Some("joinclass 3")
        );
        assert!(command(classes.key(KeyCode::Digit5)).is_some());
        assert!(classes.key(KeyCode::Digit0).is_none());
    }
}
