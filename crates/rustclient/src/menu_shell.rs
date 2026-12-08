use std::{
    error::Error,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    thread,
    time::Duration,
};

use crate::settings::{Effect, mouse_key};

use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalSize},
    event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent},
    event_loop::ActiveEventLoop,
    keyboard::PhysicalKey,
    window::{Fullscreen, Window, WindowId},
};

use crate::{
    Options,
    app::{App, CHECK_SIZE, write_ppm},
    demo_player::DemoPlayer,
    game_files::GameFiles,
    gui_renderer::GuiRenderer,
    live::{self, Live},
    load_map,
    menu::{Action, Menu, Session},
    renderer::{Output, Target, acquire, open_output, read_offscreen},
};

struct MenuOutput {
    target: Target,
    config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
    gui: GuiRenderer,
}

impl MenuOutput {
    fn new(output: Output) -> Result<Self, Box<dyn Error>> {
        let (target, config, device, queue) = pollster::block_on(open_output(output))?;
        let gui = GuiRenderer::new(&device, &queue, config.format);
        Ok(Self {
            target,
            config,
            device,
            queue,
            gui,
        })
    }

    fn resize(&mut self, width: u32, height: u32) {
        if let Target::Surface(surface) = &self.target
            && width > 0
            && height > 0
        {
            self.config.width = width;
            self.config.height = height;
            surface.configure(&self.device, &self.config);
        }
    }

    fn set_vsync(&mut self, enabled: bool) {
        crate::renderer::set_vsync(&self.target, &self.device, &mut self.config, enabled);
    }

    fn render(&mut self, menu: &mut Menu, dpi: f32) {
        let Ok(frame) = acquire(&self.target, &self.device, &self.config) else {
            return;
        };
        let texture = match (&frame, &self.target) {
            (Some(frame), _) => &frame.texture,
            (None, Target::Offscreen(texture)) => texture,
            (None, _) => return,
        };
        let view = texture.create_view(&Default::default());
        let size = [self.config.width as f32, self.config.height as f32];
        let paints = menu.paint_overlay(size, dpi, Session::default(), true);
        self.gui.prepare(&self.device, &self.queue, size, &paints);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.gui
            .draw(&mut encoder, &view, wgpu::LoadOp::Clear(wgpu::Color::BLACK));
        self.queue.submit([encoder.finish()]);
        if let Some(frame) = frame {
            self.queue.present(frame);
        }
    }
}

pub fn check(
    files: GameFiles,
    hover: Option<usize>,
    options: &Options,
) -> Result<(), Box<dyn Error>> {
    let [width, height] = options.menu_size.unwrap_or(CHECK_SIZE);
    let mut output = MenuOutput::new(Output::Offscreen { width, height })?;
    let mut menu = Menu::load(files, hover, options.settings.clone());
    if let Some(page) = options.options_tab {
        menu.show_options_tab(page);
    } else if let Some(kind) = options.window {
        if matches!(kind, crate::menu::UtilityKind::Loading) {
            menu.loading(live::Loading {
                label: "Downloading map resources (2/4)…".into(),
                fraction: 0.60,
            });
        } else {
            menu.open_utility(kind);
        }
    }
    output.render(&mut menu, options.ui_scale.unwrap_or(1.0));
    output.device.poll(wgpu::PollType::wait_indefinitely())?;
    if let Some(path) = &options.shot {
        let (pixels, size) = read_offscreen(
            &output.target,
            &output.config,
            &output.device,
            &output.queue,
        )?;
        write_ppm(path, &pixels, size)?;
        println!("saved the menu to {path}");
    }
    Ok(())
}

pub struct Shell<'a> {
    files: GameFiles,
    options: &'a Options,
    menu: Menu,
    menu_open: bool,
    window: Option<Arc<Window>>,
    menu_output: Option<MenuOutput>,
    app: Option<App>,
    pending: Option<(DemoPlayer, Live)>,
    initial_connection: Option<SocketAddr>,
    /// Last successful / attempted game server, for `reconnect`.
    last_address: Option<SocketAddr>,
    error: Option<Box<dyn Error>>,
    video_mode: Option<(bool, String)>,
}

impl<'a> Shell<'a> {
    pub fn new(
        files: GameFiles,
        hover: Option<usize>,
        options: &'a Options,
        app: Option<App>,
    ) -> Self {
        let mut menu = Menu::load(files.clone(), hover, options.settings.clone());
        let menu_open = app.is_none();
        // When enabled (cvar 0), stock GameUI opens the server browser on boot.
        if menu_open
            && options.window.is_none()
            && options.options_tab.is_none()
            && options.settings.borrow().get("ui_disable_auto_browser") == "0"
        {
            menu.open_utility(crate::menu::UtilityKind::Servers);
        }
        Self {
            menu,
            menu_open,
            files,
            options,
            app,
            window: None,
            menu_output: None,
            pending: None,
            initial_connection: None,
            last_address: None,
            error: None,
            video_mode: None,
        }
    }

    pub fn connect_on_start(&mut self, address: SocketAddr) {
        self.initial_connection = Some(address);
        self.last_address = Some(address);
    }

    pub fn finish(self) -> Result<(), Box<dyn Error>> {
        self.error.map_or(Ok(()), Err)
    }

    fn apply_video_mode(&mut self) {
        let Some(window) = &self.window else { return };
        let mode = {
            let settings = self.options.settings.borrow();
            (
                settings.get("vid_windowed") == "1",
                settings.get("vid_resolution").to_owned(),
            )
        };
        if self.video_mode.as_ref() == Some(&mode) {
            return;
        }
        let (windowed, resolution) = &mode;
        let size = resolution.split_once('x').and_then(|(w, h)| {
            let (w, h): (u32, u32) = (w.parse().ok()?, h.parse().ok()?);
            ((320..=7680).contains(&w) && (240..=4320).contains(&h))
                .then_some(PhysicalSize::new(w, h))
        });
        if *windowed {
            window.set_fullscreen(None);
            if let Some(size) = size {
                let _ = window.request_inner_size(size);
            } else if self.video_mode.is_some() {
                let _ = window.request_inner_size(LogicalSize::new(1280, 720));
            }
        } else {
            let monitor = window.current_monitor();
            let exclusive = size.zip(monitor.as_ref()).and_then(|(size, monitor)| {
                monitor
                    .video_modes()
                    .filter(|mode| mode.size() == size)
                    .max_by_key(|mode| (mode.refresh_rate_millihertz(), mode.bit_depth()))
            });
            window.set_fullscreen(Some(
                exclusive.map_or(Fullscreen::Borderless(monitor), Fullscreen::Exclusive),
            ));
        }
        self.video_mode = Some(mode);
    }

    fn start_menu_output(&mut self, window: Arc<Window>) -> Result<(), Box<dyn Error>> {
        self.menu_output = Some(MenuOutput::new(Output::Window {
            window: window.clone(),
            vsync: self.options.settings.borrow().vsync(),
        })?);
        window.set_title("RustClient");
        Ok(())
    }

    fn leave_game(&mut self) -> Result<(), Box<dyn Error>> {
        self.pending = None;
        if let Some(mut app) = self.app.take() {
            app.suspend_input();
            drop(app);
            if let Some(window) = self.window.clone() {
                self.start_menu_output(window)?;
            }
        }
        self.menu_open = true;
        self.menu.reset();
        Ok(())
    }

    fn connect(&mut self, address: SocketAddr) -> Result<(), Box<dyn Error>> {
        self.last_address = Some(address);
        let live = Live::connect(address, self.files.clone(), self.options.settings.clone())?;
        self.menu.loading(live.loading());
        self.pending = Some((DemoPlayer::live(), live));
        self.options
            .settings
            .borrow_mut()
            .print(&format!("Connecting to {address}…"));
        Ok(())
    }

    /// Spawn an external ReHLDS/HLDS next to the install, then connect to LAN.
    fn create_server(&mut self, map: &str) -> Result<(), Box<dyn Error>> {
        let map = map.trim_end_matches(".bsp");
        let Some(game_dir) = self.files.game_dir() else {
            self.options
                .settings
                .borrow_mut()
                .print("Create Server: game directory unknown.");
            return Ok(());
        };
        let Some(binary) = find_dedicated_server(game_dir) else {
            self.options.settings.borrow_mut().print(
                "Create Server: no ReHLDS/HLDS binary found next to the game install \
                 (looked for hlds_run, hlds_linux, hlds.exe, rehlds).",
            );
            return Ok(());
        };
        let work_dir = binary
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let game = game_dir
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("cstrike");
        self.options.settings.borrow_mut().print(&format!(
            "Starting dedicated server ({}) map {map}…",
            binary.display()
        ));
        let mut command = Command::new(&binary);
        command
            .current_dir(&work_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .args([
                "-game",
                game,
                "+maxplayers",
                "10",
                "+sv_lan",
                "1",
                "+map",
                map,
            ]);
        match command.spawn() {
            Ok(child) => {
                // Detach: keep the process alive after RustClient exits.
                std::mem::forget(child);
            }
            Err(error) => {
                self.options
                    .settings
                    .borrow_mut()
                    .print(&format!("Could not start dedicated server: {error}"));
                return Ok(());
            }
        }
        // Brief settle so the listen socket is up before connect.
        thread::sleep(Duration::from_millis(800));
        let address: SocketAddr = "127.0.0.1:27015".parse()?;
        self.connect(address)
    }

    fn poll_connect(&mut self) -> Result<(), Box<dyn Error>> {
        let Some((player, live)) = &mut self.pending else {
            return Ok(());
        };
        let was_ready = live.map().is_some();
        live.poll(player, 0.0, live::Input::default())?;
        self.menu.loading(live.loading());
        if !was_ready {
            return Ok(());
        }
        let Some(path) = live.map().map(|path| path.to_string_lossy().into_owned()) else {
            return Ok(());
        };
        let (player, live) = self.pending.take().expect("pending LAN connection");
        let loaded = load_map(&path, &self.files, Some(player), Some(live), self.options)?
            .ok_or("the map was prepared without a scene")?;
        let mut app = loaded.app(self.options);
        let window = self.window.clone().ok_or("no game window")?;
        self.menu_output = None;
        self.app = None;
        if let Err(error) = app.attach(window.clone()) {
            self.start_menu_output(window)?;
            self.menu_open = true;
            return Err(error);
        }
        self.app = Some(app);
        self.menu_open = false;
        self.menu.reset();
        Ok(())
    }

    fn toggle_console(&mut self) {
        if let Some(app) = &mut self.app {
            app.suspend_input();
        }
        self.menu.toggle_console();
    }

    fn handle_overlay_binding(
        &mut self,
        event: &WindowEvent,
        event_loop: &ActiveEventLoop,
    ) -> bool {
        if self.pending.is_some()
            || self.menu.binding_key()
            || self.app.as_ref().is_some_and(App::chatting)
        {
            return false;
        }
        let (key, state, repeat) = match event {
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else {
                    return false;
                };
                (format!("{code:?}"), event.state, event.repeat)
            }
            WindowEvent::MouseInput { button, state, .. }
                if *button != MouseButton::Left
                    || (!self.menu_open && !self.menu.utility_open()) =>
            {
                (mouse_key(*button), *state, false)
            }
            _ => return false,
        };
        let effect = match self.options.settings.borrow().binding(&key) {
            Some("toggleconsole") => Effect::ToggleConsole,
            Some("togglemenu") if !self.menu.utility_open() && self.app.is_some() => {
                Effect::ToggleMenu
            }
            _ => return false,
        };
        if state == ElementState::Pressed && !repeat {
            // Overlay actions only change local input and rendering state.
            let _ = self.apply(Action::Command(effect), event_loop);
        }
        true
    }

    fn apply(
        &mut self,
        action: Action,
        event_loop: &ActiveEventLoop,
    ) -> Result<(), Box<dyn Error>> {
        match action {
            Action::Resume => {
                self.pending = None;
                self.menu_open = false;
                self.menu.reset();
            }
            Action::Disconnect => self.leave_game()?,
            Action::CancelLoading => {
                self.pending = None;
                self.menu.reset();
            }
            Action::CloseGameUi => {
                self.menu.reset();
            }
            Action::Quit => event_loop.exit(),
            Action::Command(Effect::Connect(address)) => self.connect(address)?,
            Action::Command(Effect::CreateServer(map)) => self.create_server(&map)?,
            Action::Command(Effect::Reconnect) => {
                let address = self
                    .app
                    .as_ref()
                    .and_then(App::reconnect_address)
                    .or_else(|| self.app.as_ref().and_then(App::live_address))
                    .or(self.last_address);
                let Some(address) = address else {
                    self.options
                        .settings
                        .borrow_mut()
                        .print("reconnect: no previous server");
                    return Ok(());
                };
                let _ = self.leave_game();
                self.connect(address)?;
            }
            Action::Command(Effect::Disconnect) => self.leave_game()?,
            Action::Command(Effect::ToggleConsole) => self.toggle_console(),
            Action::Command(Effect::ToggleMenu) => {
                if let Some(app) = &mut self.app {
                    app.suspend_input();
                    self.menu_open = !self.menu_open;
                    self.menu.reset();
                }
            }
            Action::Command(Effect::ToggleMute(score_id)) => {
                if let Some(app) = &mut self.app {
                    app.toggle_voice_mute(score_id);
                }
            }
            Action::Command(Effect::Forward(command)) => {
                if self.handle_local_command(&command) {
                    return Ok(());
                }
                let sent = if let Some((_, live)) =
                    self.pending.as_mut().filter(|(_, live)| live.connected())
                {
                    live.command(&command).map(|()| true)
                } else if let Some(app) = &mut self.app {
                    app.forward_command(&command)
                } else {
                    Ok(false)
                };
                let message = match sent {
                    Ok(true) => {
                        let lower = command.to_ascii_lowercase();
                        if lower.starts_with("jointeam 2") || lower.starts_with("jointeam 3") {
                            self.menu.set_team(crate::menu::GameTeam::Ct);
                        } else if lower.starts_with("jointeam 1") || lower.starts_with("jointeam 5")
                        {
                            self.menu.set_team(crate::menu::GameTeam::Terrorist);
                        }
                        if lower.starts_with("joinclass") {
                            self.menu.reset();
                        }
                        None
                    }
                    Ok(false) => Some(format!("Unknown command: {command}")),
                    Err(error) => Some(format!("Could not send command: {error}")),
                };
                if let Some(message) = message {
                    self.options.settings.borrow_mut().print(&message);
                }
            }
        }
        Ok(())
    }

    fn handle_local_command(&mut self, command: &str) -> bool {
        match command {
            "__mic_test" => {
                if let Some(app) = &mut self.app {
                    app.play_mic_test();
                } else {
                    let sound = crate::sound::Sound::start(self.files.clone());
                    sound.play_mic_test();
                    // Keep the mixer thread alive for the short tone.
                    std::mem::forget(sound);
                }
                true
            }
            "buy" | "buyequip" => {
                if let Some(app) = &mut self.app {
                    app.suspend_input();
                    self.menu_open = false;
                    self.menu.open_buy_menu();
                    true
                } else {
                    false
                }
            }
            "chooseteam" | "teammenu" => {
                if let Some(app) = &mut self.app {
                    app.suspend_input();
                    self.menu_open = false;
                    self.menu.open_team_menu();
                    true
                } else {
                    false
                }
            }
            "motd" | "showmotd" => {
                if let Some(app) = &mut self.app {
                    app.suspend_input();
                    self.menu_open = false;
                    self.menu.open_motd(
                        "Server Message",
                        "Welcome to the server.\nPress OK to continue.",
                    );
                    true
                } else {
                    false
                }
            }
            "spec_menu" => {
                if let Some(app) = &mut self.app
                    && let Some(live) = app.live_hud_mut()
                {
                    live.spec_menu_open = !live.spec_menu_open;
                    true
                } else if let Some(app) = &mut self.app {
                    // Fallback: VGUI Spectator.res page when not in-game observing.
                    app.suspend_input();
                    self.menu_open = false;
                    self.menu.open_spectator();
                    true
                } else {
                    false
                }
            }
            _ if command.to_ascii_lowercase().starts_with("record ")
                || command.eq_ignore_ascii_case("stop") =>
            {
                self.handle_demo_record(command)
            }
            _ => false,
        }
    }

    fn handle_demo_record(&mut self, command: &str) -> bool {
        let lower = command.to_ascii_lowercase();
        if lower == "stop" {
            let message = match self.app.as_mut().map(App::stop_demo_record) {
                Some(Ok(true)) => "Demo recording finished.".into(),
                Some(Ok(false)) => "Not recording.".into(),
                Some(Err(error)) => format!("Demo stop failed: {error}"),
                None => "Not recording.".into(),
            };
            self.options.settings.borrow_mut().print(&message);
            return true;
        }
        let Some(name) = lower.strip_prefix("record ").map(str::trim) else {
            return false;
        };
        let name = if name.ends_with(".dem") {
            name.to_owned()
        } else {
            format!("{name}.dem")
        };
        let game = self
            .files
            .game_dir()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("cstrike")
            .to_owned();
        let message = match self.app.as_mut() {
            Some(app) => match app.start_demo_record(&name, &game) {
                Ok(()) => format!("Recording to {name}"),
                Err(error) => format!("record failed: {error}"),
            },
            None => "record: join a server first".into(),
        };
        self.options.settings.borrow_mut().print(&message);
        true
    }
}

impl ApplicationHandler for Shell<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let result = (|| -> Result<(), Box<dyn Error>> {
            let window = Arc::new(
                event_loop.create_window(
                    Window::default_attributes()
                        .with_title("RustClient")
                        .with_inner_size(LogicalSize::new(1280, 720)),
                )?,
            );
            if let Some(app) = &mut self.app {
                app.attach(window.clone())?;
            } else {
                self.start_menu_output(window.clone())?;
            }
            let size = window.inner_size();
            self.menu.paint_overlay(
                [size.width as f32, size.height as f32],
                window.scale_factor() as f32,
                self.app
                    .as_ref()
                    .map_or_else(Session::default, App::session),
                self.menu_open,
            );
            self.window = Some(window);
            self.apply_video_mode();
            if let Some(address) = self.initial_connection.take() {
                self.connect(address)?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.error = Some(error);
            event_loop.exit();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if matches!(event, WindowEvent::CloseRequested) {
            event_loop.exit();
            return;
        }
        if matches!(event, WindowEvent::RedrawRequested) {
            self.apply_video_mode();
        }
        if !self.menu.game_ui_open() && self.handle_overlay_binding(&event, event_loop) {
            return;
        }
        let had_overlay = self.menu_open || self.menu.utility_open() || self.menu.game_ui_open();
        let dpi = self
            .window
            .as_ref()
            .map_or(1.0, |window| window.scale_factor()) as f32;
        let geometry = match &event {
            WindowEvent::Resized(size) => Some((*size, dpi)),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => self
                .window
                .as_ref()
                .map(|window| (window.inner_size(), *scale_factor as f32)),
            _ => None,
        };
        if had_overlay
            && let Some((size, dpi)) = geometry
            && size.width > 0
            && size.height > 0
        {
            let session = self
                .app
                .as_ref()
                .map_or_else(Session::default, App::session);
            self.menu.paint_overlay(
                [size.width as f32, size.height as f32],
                dpi,
                session,
                self.menu_open,
            );
        }
        if had_overlay
            || matches!(
                event,
                WindowEvent::Focused(_) | WindowEvent::ModifiersChanged(_)
            )
        {
            let session = self
                .app
                .as_ref()
                .map_or_else(Session::default, App::session);
            let action = self.menu.event(&event, session);
            if matches!(
                event,
                WindowEvent::CursorMoved { .. } | WindowEvent::MouseInput { .. }
            ) && let Some(window) = &self.window
            {
                window.set_cursor(self.menu.cursor());
            }
            if let Some(action) = action
                && let Err(error) = self.apply(action, event_loop)
            {
                let message = format!("Menu: {error}");
                eprintln!("{message}");
                self.options.settings.borrow_mut().print(&message);
                self.menu.notice(message.clone());
                self.menu.status(Some(message));
            }
        }
        if matches!(event, WindowEvent::RedrawRequested)
            && let Some(action) = self.menu.poll()
            && let Err(error) = self.apply(action, event_loop)
        {
            self.menu.notice(format!("Menu: {error}"));
        }
        if matches!(event, WindowEvent::RedrawRequested)
            && let Err(error) = self.poll_connect()
        {
            let message = format!("Connection failed: {error}");
            eprintln!("{message}");
            self.pending = None;
            self.menu.reset();
            self.menu_open = true;
            self.options.settings.borrow_mut().print(&message);
            self.menu.notice(message.clone());
            self.menu.status(Some(message));
        }
        if let Some(app) = &mut self.app {
            if matches!(event, WindowEvent::RedrawRequested) {
                if self.menu.showing_players() {
                    let roster = app.player_roster();
                    self.menu.set_players(roster);
                }
                let overlay =
                    self.menu_open || self.menu.utility_open() || self.menu.game_ui_open();
                app.paint_menu(overlay.then_some(&mut self.menu), self.menu_open, dpi);
            }
            if !had_overlay
                || matches!(
                    event,
                    WindowEvent::RedrawRequested
                        | WindowEvent::Resized(_)
                        | WindowEvent::Focused(_)
                )
            {
                app.window_event(event_loop, id, event);
            }
        } else {
            match event {
                WindowEvent::RedrawRequested => {
                    if let Some(output) = &mut self.menu_output {
                        output.set_vsync(self.options.settings.borrow().vsync());
                        output.render(&mut self.menu, dpi);
                    }
                }
                WindowEvent::Resized(size) => {
                    if let Some(output) = &mut self.menu_output {
                        output.resize(size.width, size.height);
                    }
                }
                _ => {}
            }
        }
        if let Some(command) = self.app.as_mut().and_then(App::take_command)
            && let Err(error) = self.apply(Action::Command(command), event_loop)
        {
            self.options.settings.borrow_mut().print(&error.to_string());
        }
        if let Some((title, body)) = self.app.as_mut().and_then(App::take_motd)
            && !self.menu.game_ui_open()
        {
            if let Some(app) = &mut self.app {
                app.suspend_input();
            }
            self.menu_open = false;
            self.menu.open_motd(&title, &body);
        }
        if self.app.as_ref().is_some_and(App::session_failed) {
            let reconnect = self.app.as_ref().and_then(App::reconnect_address);
            match self.leave_game() {
                Ok(()) => {
                    if let Some(address) = reconnect {
                        self.options
                            .settings
                            .borrow_mut()
                            .print(&format!("Map changed — reconnecting to {address}…"));
                        if let Err(error) = self.connect(address) {
                            let message = format!("Reconnect failed: {error}");
                            self.options.settings.borrow_mut().print(&message);
                            self.menu.notice(message.clone());
                            self.menu.status(Some(message));
                        }
                    } else {
                        self.menu.status(Some("LAN session ended. See log.".into()));
                    }
                }
                Err(error) => {
                    self.error = Some(error);
                    event_loop.exit();
                }
            }
        }
    }

    fn device_event(&mut self, event_loop: &ActiveEventLoop, id: DeviceId, event: DeviceEvent) {
        if !self.menu_open
            && !self.menu.utility_open()
            && !self.menu.game_ui_open()
            && let Some(app) = &mut self.app
        {
            app.device_event(event_loop, id, event);
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}

/// Locate a dedicated server binary beside or above the cstrike/valve dir.
fn find_dedicated_server(game_dir: &Path) -> Option<PathBuf> {
    let names = ["hlds_run", "hlds_linux", "rehlds", "hlds.exe", "hlds"];
    let mut dirs = vec![game_dir.to_path_buf()];
    if let Some(parent) = game_dir.parent() {
        dirs.push(parent.to_path_buf());
        if let Some(grand) = parent.parent() {
            dirs.push(grand.to_path_buf());
        }
    }
    for dir in dirs {
        for name in names {
            let path = dir.join(name);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}
