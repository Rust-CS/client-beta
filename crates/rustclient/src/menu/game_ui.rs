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
use super::chooser::Chooser;
use super::motd::{Labels, Motd};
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
    motd: Option<Motd>,
    /// The team and class pages draw themselves.
    chooser: Option<Chooser>,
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

    /// The page the server asked for with `VGUIMenu`.
    pub fn open_server(
        menu: u8,
        keys: u16,
        map: &str,
        files: &GameFiles,
        art: &GameFiles,
        team: Team,
        fonts: &mut super::Fonts,
        language: &Localization,
    ) -> Option<Self> {
        let path = match menu {
            2 => "UI/Teammenu.res",
            26 => "UI/Classmenu_TER.res",
            27 => "UI/Classmenu_CT.res",
            28 => "UI/MainBuyMenu.res",
            29 => "UI/BuyPistols.res",
            30 => "UI/BuyShotguns.res",
            31 => "UI/BuyRifles.res",
            32 => "UI/BuySubMachineguns.res",
            33 => "UI/BuyMachineguns.res",
            34 => "UI/BuyEquipment.res",
            _ => return None,
        };
        let mut ui = Self::open(files, path, team, fonts, language);
        if matches!(menu, 2 | 26 | 27) {
            ui.chooser = Chooser::open(
                art,
                path,
                keys,
                map,
                &ui.scheme,
                &ui.language,
                fonts.interface(20, 400),
            );
        }
        Some(ui)
    }

    /// Whether choosing something ends this page: the server sends the next.
    pub fn closes_on_command(&self) -> bool {
        self.motd.is_none() && !self.page.ends_with("Spectator.res")
    }

    /// Whether this is one of the buy pages.
    pub fn is_buy(&self) -> bool {
        self.page.contains("Buy")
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
        info: Vec<(&'static str, String)>,
        web: &webview::Handle,
        fonts: &mut super::Fonts,
        language: &Localization,
    ) -> Self {
        // The page is drawn by `Motd`; no `.res` layout is loaded for it.
        let mut ui = Self::open(files, "", Team::Terrorist, fonts, language);
        ui.motd = Some(Motd::new(
            title,
            body,
            motd_labels(language),
            web.clone(),
            info,
            fonts.interface(20, 400),
            Self::load_image(files, "gfx/vgui/CS_logo"),
        ));
        ui
    }

    pub fn is_motd(&self) -> bool {
        self.motd.is_some()
    }

    /// The live game data for the page.
    pub fn set_game(&mut self, game: String) {
        if let Some(motd) = &mut self.motd {
            motd.set_game(game);
        }
    }

    /// What the page of the message of the day has asked for.
    pub fn poll(&mut self) -> Option<Action> {
        self.motd.as_mut()?.poll()
    }

    pub fn cursor(&self) -> winit::window::CursorIcon {
        self.motd.as_ref().map(Motd::cursor).unwrap_or_default()
    }

    pub fn motd_loading(&self) -> bool {
        self.motd.as_ref().is_some_and(Motd::loading)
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
            chooser: None,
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
        if let Some(motd) = &mut self.motd {
            motd.labels = motd_labels(language);
        }
        self.input = Input::default();
        self.targets.clear();
    }

    pub fn set_team(&mut self, team: Team) {
        if self.team != team {
            self.team = team;
            let page = self.page.clone();
            self.load_page(&page);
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
        if let Some(motd) = &mut self.motd {
            motd.paint(screen, out);
            return;
        }
        if let Some(chooser) = &mut self.chooser {
            chooser.paint(size, out);
            return;
        }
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
        if let Some(motd) = &mut self.motd {
            return motd.event(event);
        }
        if let Some(chooser) = &mut self.chooser {
            return chooser.event(event);
        }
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

pub(super) fn load_resource(files: &GameFiles, name: &str) -> Option<Value> {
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

fn motd_labels(language: &Localization) -> Labels {
    Labels {
        ok: language.resolve("#Cstrike_OK").replace('&', ""),
        empty: language.resolve("#RustClient_MotdFallback").into(),
        no_browser: language.resolve("#RustClient_MotdNoBrowser").into(),
        turned_off: language.resolve("#RustClient_MotdBrowserOff").into(),
        load_failed: language.resolve("#RustClient_MotdLoadFailed").into(),
        menu: ["Back", "Forward", "Reload", "Stop", "CopyUrl"]
            .map(|name| language.resolve(&format!("#RustClient_Motd{name}")).into()),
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
