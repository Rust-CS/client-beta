//! In-game CS VGUI pages loaded from `resource/UI/*.res`.

use std::collections::HashMap;
use std::sync::Arc;

use gui::{
    input::{Input, Target},
    keyvalues::Value,
    layout::{Align, Kind as PanelKind, Panel, Rect},
    scheme::{Color, Localization, Scheme},
    widgets::rect,
};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

use super::Action;
use crate::{
    game_files::GameFiles,
    gui_renderer::{Draw, Face, Paint},
    settings::Effect,
    tga::Tga,
};

const FLAGS: &[&str] = &["LINUX", "POSIX"];
const VIRTUAL: [f32; 2] = [640.0, 480.0];
// Fallbacks match cstrike ClientScheme (orange HUD), not Tracker green.
const BUTTON: Color = [0, 0, 0, 64];
const BUTTON_HOT: Color = [255, 176, 0, 100];
const LABEL: Color = [255, 176, 0, 255];
const TITLE: Color = [255, 174, 0, 255];
const PANEL: Color = [0, 0, 0, 200];
const DIVIDER: Color = [188, 112, 0, 128];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Team {
    Ct,
    Terrorist,
}

impl Team {
    fn suffix(self) -> &'static str {
        match self {
            Self::Ct => "_CT",
            Self::Terrorist => "_TER",
        }
    }
}

pub struct GameUi {
    files: GameFiles,
    language: Localization,
    scheme: Scheme,
    page: String,
    motd: Option<(String, String)>,
    controls: Vec<Panel>,
    costs: Vec<Option<u32>>,
    team: Team,
    input: Input,
    targets: Vec<Target>,
    point: [f32; 2],
    area: Rect,
    face: Option<Face>,
    title_face: Option<Face>,
    images: HashMap<String, Arc<Tga>>,
}

impl GameUi {
    pub fn open_buy(
        files: &GameFiles,
        team: Team,
        fonts: &mut super::Fonts,
        language: &Localization,
    ) -> Self {
        Self::open(files, "UI/MainBuyMenu.res", team, fonts, language)
    }

    pub fn open_team(files: &GameFiles, fonts: &mut super::Fonts, language: &Localization) -> Self {
        Self::open(files, "UI/Teammenu.res", Team::Terrorist, fonts, language)
    }

    pub fn open_spectator(
        files: &GameFiles,
        fonts: &mut super::Fonts,
        language: &Localization,
    ) -> Self {
        Self::open(files, "UI/Spectator.res", Team::Terrorist, fonts, language)
    }

    pub fn open_motd(
        files: &GameFiles,
        title: &str,
        body: &str,
        fonts: &mut super::Fonts,
        language: &Localization,
    ) -> Self {
        let mut ui = Self::open(files, "UI/MOTD.res", Team::Terrorist, fonts, language);
        ui.motd = Some((title.to_owned(), body.to_owned()));
        ui.apply_motd();
        ui
    }

    fn apply_motd(&mut self) {
        let Some((title, body)) = &self.motd else {
            return;
        };

        if let Some(panel) = self
            .controls
            .iter_mut()
            .find(|panel| panel.name.eq_ignore_ascii_case("serverName"))
        {
            panel.label = title.to_owned();
        }
        if let Some(panel) = self
            .controls
            .iter_mut()
            .find(|panel| panel.name.eq_ignore_ascii_case("Message"))
        {
            panel.kind = PanelKind::Label;
            panel.label = if body.trim().is_empty() {
                self.language.resolve("#RustClient_MotdFallback").into()
            } else {
                body.chars()
                    .filter(|ch| *ch == '\n' || !ch.is_control())
                    .take(1200)
                    .collect()
            };
        }
    }

    fn open(
        files: &GameFiles,
        path: &str,
        team: Team,
        fonts: &mut super::Fonts,
        language: &Localization,
    ) -> Self {
        let files = files.clone();
        let mut scheme = Scheme::default();
        if let Some(value) = load_resource(&files, "ClientScheme.res") {
            scheme.import(&value);
        }
        let face = fonts
            .scheme(&scheme, "Default", 480)
            .or_else(|| fonts.interface(16, 400));
        let title_face = fonts
            .scheme(&scheme, "TitleFont", 480)
            .or_else(|| fonts.scheme(&scheme, "DefaultBold", 480))
            .or_else(|| fonts.interface(20, 700));
        let mut ui = Self {
            files,
            language: language.clone(),
            scheme,
            page: path.into(),
            motd: None,
            controls: Vec::new(),
            costs: Vec::new(),
            team,
            input: Input::default(),
            targets: Vec::new(),
            point: [0.0; 2],
            area: Rect::default(),
            face,
            title_face,
            images: HashMap::new(),
        };
        ui.load_page(path);
        ui
    }

    pub fn set_language(&mut self, language: &Localization) {
        self.language = language.clone();
        let page = self.page.clone();
        self.load_page(&page);
        self.apply_motd();
        self.input = Input::default();
        self.targets.clear();
    }

    pub fn set_team(&mut self, team: Team) {
        if self.team != team {
            self.team = team;
            let page = self.page.clone();
            self.load_page(&page);
            self.apply_motd();
        }
    }

    fn load_page(&mut self, path: &str) {
        let path = path.trim_start_matches('/').replace('\\', "/");
        let path = path
            .strip_prefix("Resource/")
            .or_else(|| path.strip_prefix("resource/"))
            .unwrap_or(&path);
        let resolved = team_path(path, self.team)
            .into_iter()
            .find_map(|candidate| {
                load_resource(&self.files, &candidate).map(|value| (candidate, value))
            });
        let Some((page, value)) = resolved else {
            self.page = path.into();
            self.controls.clear();
            return;
        };
        self.page = page;
        self.controls.clear();
        self.costs.clear();
        for (name, child) in value
            .root()
            .entries()
            .iter()
            .filter(|(_, child)| child.get("ControlName").is_some())
        {
            let mut panel = Panel::import(name, child, &self.scheme, &self.language);
            if panel.command.is_none() {
                panel.command = child
                    .text("Command")
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
            }
            // Buy menus use absolute 640×480 coordinates.
            panel.layout.proportional = false;
            let cost = child
                .text("cost")
                .or_else(|| child.text("Cost"))
                .and_then(|value| value.parse().ok());
            self.costs.push(cost);
            if let Some(name) = panel.image.clone()
                && let Some(image) = Self::load_image(&self.files, &name)
            {
                self.images.insert(name, image);
            }
            self.controls.push(panel);
        }
    }

    pub fn paint(&mut self, size: [f32; 2], out: &mut Vec<Draw>) {
        let screen = rect(0.0, 0.0, size[0], size[1]);
        out.push(Draw {
            clip: screen,
            paint: Paint::Rect(screen, [0, 0, 0, 140]),
        });
        self.area = fit_area(screen);
        out.push(Draw {
            clip: screen,
            paint: Paint::Rect(self.area, PANEL),
        });
        self.targets.clear();
        let virtual_parent = Rect {
            x: 0.0,
            y: 0.0,
            w: VIRTUAL[0],
            h: VIRTUAL[1],
        };
        let mut info_area = None;
        let hover = self.input.hover.or(self.input.focus);
        for (id, panel) in self.controls.iter().enumerate() {
            if !panel.visible {
                continue;
            }
            let local = panel.layout.resolve(virtual_parent, VIRTUAL[1]);
            if local.x > VIRTUAL[0] + 8.0 || local.y > VIRTUAL[1] + 8.0 {
                continue;
            }
            let bounds = map_rect(self.area, local);
            let clip = screen.intersect(bounds);
            if clip.w <= 0.0 || clip.h <= 0.0 {
                continue;
            }
            match panel.kind {
                PanelKind::Button => {
                    let hot = self.input.hover == Some(id) || self.input.focus == Some(id);
                    let bg = if hot {
                        self.scheme
                            .resolve_color("ButtonArmedBgColor")
                            .or_else(|| self.scheme.resolve_color("SelectionBG"))
                            .unwrap_or(BUTTON_HOT)
                    } else {
                        self.scheme
                            .resolve_color("ButtonBgColor")
                            .or_else(|| self.scheme.resolve_color("ButtonBG"))
                            .unwrap_or(BUTTON)
                    };
                    if bg[3] != 0 {
                        out.push(Draw {
                            clip,
                            paint: Paint::Rect(bounds, bg),
                        });
                    }
                    if panel.enabled {
                        self.targets.push(Target {
                            id,
                            clip,
                            tab: if panel.tab > 0 {
                                panel.tab
                            } else {
                                (id + 1) as i32
                            },
                            enabled: true,
                        });
                    }
                    let fg = self
                        .scheme
                        .resolve_color("ControlText")
                        .or_else(|| self.scheme.resolve_color("BaseText"))
                        .unwrap_or(LABEL);
                    draw_text(
                        out,
                        clip,
                        inset(bounds, 6.0, 0.0),
                        &panel.label,
                        if panel.font.eq_ignore_ascii_case("Title") {
                            self.title_face.clone()
                        } else {
                            self.face.clone()
                        },
                        fg,
                        panel.align,
                        hotkey_index(&panel.label),
                    );
                }
                PanelKind::Label => {
                    let fg = if panel.font.eq_ignore_ascii_case("Title") {
                        self.scheme
                            .resolve_color("TitleText")
                            .or_else(|| self.scheme.resolve_color("BrightBaseText"))
                            .unwrap_or(TITLE)
                    } else {
                        self.scheme
                            .resolve_color("ControlText")
                            .or_else(|| self.scheme.resolve_color("BaseText"))
                            .unwrap_or(LABEL)
                    };
                    draw_text(
                        out,
                        clip,
                        bounds,
                        &panel.label,
                        if panel.font.eq_ignore_ascii_case("Title") {
                            self.title_face.clone()
                        } else {
                            self.face.clone()
                        },
                        fg,
                        panel.align,
                        None,
                    );
                }
                PanelKind::Panel | PanelKind::Frame => {
                    if panel.name.eq_ignore_ascii_case("ItemInfo") {
                        info_area = Some((bounds, clip));
                        let bg = self
                            .scheme
                            .resolve_color("CareerBoxBG")
                            .or_else(|| self.scheme.resolve_color("WindowBG"))
                            .unwrap_or(PANEL);
                        if bg[3] != 0 {
                            out.push(Draw {
                                clip,
                                paint: Paint::Rect(bounds, bg),
                            });
                        }
                    } else if panel.name.eq_ignore_ascii_case("Divider1")
                        || panel.name.to_ascii_lowercase().contains("divider")
                    {
                        let color = self
                            .scheme
                            .resolve_color("BorderBright")
                            .or_else(|| self.scheme.resolve_color("Border.Bright"))
                            .unwrap_or(DIVIDER);
                        out.push(Draw {
                            clip,
                            paint: Paint::Rect(bounds, color),
                        });
                    } else if panel.paint_background {
                        let bg = panel.fill.unwrap_or(PANEL);
                        if bg[3] != 0 {
                            out.push(Draw {
                                clip,
                                paint: Paint::Rect(bounds, bg),
                            });
                        }
                    }
                }
                PanelKind::ImagePanel => {
                    if let Some(name) = panel.image.as_ref()
                        && let Some(image) = self.images.get(name)
                    {
                        out.push(Draw {
                            clip,
                            paint: Paint::Image(bounds, name.clone(), image.clone()),
                        });
                    } else if panel.paint_background {
                        let bg = panel.fill.unwrap_or([0, 0, 0, 120]);
                        out.push(Draw {
                            clip,
                            paint: Paint::Rect(bounds, bg),
                        });
                    }
                }
                _ => {}
            }
        }
        if let Some((bounds, clip)) = info_area
            && let Some(id) = hover
            && let Some(panel) = self.controls.get(id)
        {
            let mut lines = vec![panel.label.clone()];
            if let Some(cost) = self.costs.get(id).copied().flatten() {
                lines.push(format!("Price: ${cost}"));
            }
            if let Some(command) = panel.command.as_deref().filter(|command| {
                !look_like_resource(command)
                    && !command.eq_ignore_ascii_case("vguicancel")
                    && !command.eq_ignore_ascii_case("autobuy")
                    && !command.eq_ignore_ascii_case("rebuy")
            }) {
                lines.push(command.to_owned());
            }
            for (index, line) in lines.into_iter().enumerate() {
                draw_text(
                    out,
                    clip,
                    rect(
                        bounds.x + 10.0,
                        bounds.y + 12.0 + index as f32 * 22.0,
                        bounds.w - 20.0,
                        22.0,
                    ),
                    &line,
                    self.face.clone(),
                    if index == 0 { TITLE } else { LABEL },
                    Align::Left,
                    None,
                );
            }
        }
        self.input.sync(&self.targets);
    }

    pub fn event(&mut self, event: &WindowEvent) -> Option<Action> {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.point = [position.x as f32, position.y as f32];
                self.input.motion(self.point, &self.targets);
            }
            WindowEvent::CursorLeft { .. } => self.input.leave(),
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(id) = self.input.button(*state == ElementState::Pressed) {
                    return self.activate(id);
                }
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && !event.repeat =>
            {
                match event.physical_key {
                    PhysicalKey::Code(KeyCode::Escape) => return Some(Action::CloseGameUi),
                    PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter) => {
                        return self.input.focus.and_then(|id| self.activate(id));
                    }
                    PhysicalKey::Code(KeyCode::Tab | KeyCode::ArrowDown | KeyCode::ArrowUp) => {
                        self.input.cycle(
                            &self.targets,
                            matches!(event.physical_key, PhysicalKey::Code(KeyCode::ArrowUp)),
                        );
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        None
    }

    fn activate(&mut self, id: usize) -> Option<Action> {
        let command = self.controls.get(id)?.command.clone()?;
        self.run_command(&command)
    }

    fn run_command(&mut self, command: &str) -> Option<Action> {
        let command = command.trim();
        if command.eq_ignore_ascii_case("vguicancel")
            || command.eq_ignore_ascii_case("cancel")
            || command.eq_ignore_ascii_case("okay")
            || command.eq_ignore_ascii_case("ok")
        {
            return Some(Action::CloseGameUi);
        }
        if look_like_resource(command) {
            self.load_page(command);
            self.input = Input::default();
            return None;
        }
        if let Some(team) = parse_team_command(command) {
            self.team = team;
            if command.to_ascii_lowercase().starts_with("jointeam") {
                self.load_page(match team {
                    Team::Ct => "UI/Classmenu_CT.res",
                    Team::Terrorist => "UI/Classmenu_TER.res",
                });
                self.input = Input::default();
            }
            return Some(Action::Command(Effect::Forward(command.into())));
        }
        if command.to_ascii_lowercase().starts_with("joinclass") {
            return Some(Action::Command(Effect::Forward(command.into())));
        }
        Some(Action::Command(Effect::Forward(command.into())))
    }
}

impl GameUi {
    fn load_image(files: &GameFiles, name: &str) -> Option<Arc<Tga>> {
        let trimmed = name.trim().trim_matches('"').replace('\\', "/");
        let stem = trimmed
            .rsplit_once('.')
            .map_or(trimmed.as_str(), |(stem, _)| stem);
        let file_name = stem.rsplit('/').next().unwrap_or(stem);
        let candidates = [
            trimmed.clone(),
            format!("{stem}.tga"),
            format!("resource/{trimmed}"),
            format!("resource/{stem}.tga"),
            format!("resource/UI/{file_name}.tga"),
            format!("resource/ui/{file_name}.tga"),
            format!("gfx/{trimmed}"),
            format!("gfx/{stem}.tga"),
            format!("gfx/vgui/{file_name}.tga"),
            format!("sprites/{file_name}.tga"),
        ];
        for relative in candidates {
            let relative = relative.trim_start_matches('/');
            let Some(path) = files
                .find(relative)
                .or_else(|| files.platform_resource(relative))
            else {
                continue;
            };
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let Ok(tga) = crate::tga::Tga::parse(&bytes) else {
                continue;
            };
            return Some(Arc::new(tga));
        }
        None
    }
}

fn look_like_resource(command: &str) -> bool {
    let lower = command.to_ascii_lowercase();
    lower.contains(".res") || lower.contains("resource/ui/") || lower.starts_with("ui/")
}

fn parse_team_command(command: &str) -> Option<Team> {
    match command.to_ascii_lowercase().as_str() {
        "jointeam 2" | "jointeam 3" | "ct" => Some(Team::Ct),
        "jointeam 1" | "jointeam 5" | "terrorist" | "t" => Some(Team::Terrorist),
        _ => None,
    }
}

fn team_path(path: &str, team: Team) -> Vec<String> {
    let path = path.replace('\\', "/");
    let mut paths = Vec::new();
    if let Some((base, ext)) = path.rsplit_once('.')
        && !(base.ends_with("_CT") || base.ends_with("_TER") || base.ends_with("_T"))
    {
        paths.push(format!("{base}{}.{}", team.suffix(), ext));
    }
    paths.push(path);
    paths
}

fn load_resource(files: &GameFiles, name: &str) -> Option<Value> {
    let path = files.find(&format!(
        "resource/{}",
        name.trim_start_matches("resource/")
    ))?;
    match gui::keyvalues::load(&path, FLAGS) {
        Ok(value) => Some(value),
        Err(error) => {
            eprintln!("game ui: {}: {error}", path.display());
            None
        }
    }
}

fn fit_area(screen: Rect) -> Rect {
    let scale = (screen.w / VIRTUAL[0]).min(screen.h / VIRTUAL[1]).min(1.35);
    let w = VIRTUAL[0] * scale;
    let h = VIRTUAL[1] * scale;
    rect(
        screen.x + (screen.w - w) * 0.5,
        screen.y + (screen.h - h) * 0.5,
        w,
        h,
    )
}

fn map_rect(area: Rect, local: Rect) -> Rect {
    let sx = area.w / VIRTUAL[0];
    let sy = area.h / VIRTUAL[1];
    rect(
        area.x + local.x * sx,
        area.y + local.y * sy,
        local.w * sx,
        local.h * sy,
    )
}

fn inset(bounds: Rect, x: f32, y: f32) -> Rect {
    rect(
        bounds.x + x,
        bounds.y + y,
        (bounds.w - x * 2.0).max(0.0),
        (bounds.h - y * 2.0).max(0.0),
    )
}

fn hotkey_index(label: &str) -> Option<usize> {
    label
        .char_indices()
        .find(|(_, ch)| ch.is_ascii_alphabetic())
        .map(|(index, _)| label[..index].chars().count())
}

fn draw_text(
    out: &mut Vec<Draw>,
    clip: Rect,
    bounds: Rect,
    value: &str,
    face: Option<Face>,
    color: Color,
    align: Align,
    underline: Option<usize>,
) {
    if let Some(face) = face
        && !value.is_empty()
    {
        out.push(Draw {
            clip,
            paint: Paint::Text(
                bounds,
                value.to_owned(),
                face,
                color,
                align,
                None,
                underline,
            ),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menu::Fonts;
    use std::path::Path;

    #[test]
    fn team_paths_prefer_side_specific_buy_pages() {
        assert_eq!(
            team_path("UI/BuyPistols.res", Team::Ct),
            ["UI/BuyPistols_CT.res", "UI/BuyPistols.res"]
        );
        assert_eq!(
            team_path("UI/BuyPistols.res", Team::Terrorist),
            ["UI/BuyPistols_TER.res", "UI/BuyPistols.res"]
        );
    }

    #[test]
    fn motd_okay_closes_and_sets_server_title() {
        let root = Path::new(
            "/home/kotyarakryt/.steam/debian-installation/steamapps/common/Half-Life/cstrike",
        );
        let files = GameFiles::for_game_dir(root);
        if files.find("resource/UI/MOTD.res").is_none() {
            return;
        }
        let mut fonts = Fonts::default();
        let mut ui = GameUi::open_motd(
            &files,
            "RustClient LAN",
            "Hello players",
            &mut fonts,
            &Localization::default(),
        );
        assert!(
            ui.controls
                .iter()
                .any(|panel| panel.name.eq_ignore_ascii_case("serverName")
                    && panel.label == "RustClient LAN")
        );
        assert!(matches!(ui.run_command("okay"), Some(Action::CloseGameUi)));
    }

    #[test]
    fn buy_menu_loads_main_categories_from_installed_ui() {
        let root = Path::new(
            "/home/kotyarakryt/.steam/debian-installation/steamapps/common/Half-Life/cstrike",
        );
        let files = GameFiles::for_game_dir(root);
        if files.find("resource/UI/MainBuyMenu.res").is_none() {
            return;
        }
        let mut fonts = Fonts::default();
        let mut ui = GameUi::open_buy(&files, Team::Ct, &mut fonts, &Localization::default());
        assert!(
            ui.controls
                .iter()
                .any(|panel| panel.command.as_deref() == Some("Resource/UI/BuyPistols.res"))
        );
        ui.run_command("Resource/UI/BuyPistols.res");
        assert!(
            ui.page.ends_with("BuyPistols_CT.res")
                || ui
                    .controls
                    .iter()
                    .any(|panel| panel.command.as_deref() == Some("glock"))
        );
        let glock = ui
            .controls
            .iter()
            .zip(ui.costs.iter())
            .find(|(panel, _)| panel.command.as_deref() == Some("glock"));
        assert_eq!(glock.and_then(|(_, cost)| *cost), Some(400));
        assert!(matches!(
            ui.run_command("glock"),
            Some(Action::Command(Effect::Forward(command))) if command == "glock"
        ));
        assert!(matches!(
            ui.run_command("vguicancel"),
            Some(Action::CloseGameUi)
        ));
    }
}
