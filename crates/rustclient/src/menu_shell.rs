use std::sync::mpsc;
use std::{
    error::Error,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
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
    discord_rpc::{
        DiscordRpc, PresenceOptions, PresenceSnapshot, clean_map_name, unix_timestamp_now,
    },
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
        Ok(Self::from_gpu(crate::renderer::GpuOutput {
            target,
            config,
            device,
            queue,
        }))
    }

    fn from_gpu(gpu: crate::renderer::GpuOutput) -> Self {
        let gui = GuiRenderer::new(&gpu.device, &gpu.queue, gpu.config.format);
        Self {
            target: gpu.target,
            config: gpu.config,
            device: gpu.device,
            queue: gpu.queue,
            gui,
        }
    }

    fn into_gpu(self) -> crate::renderer::GpuOutput {
        crate::renderer::GpuOutput {
            target: self.target,
            config: self.config,
            device: self.device,
            queue: self.queue,
        }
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
    let [width, height] = options.size.unwrap_or(CHECK_SIZE);
    let mut output = MenuOutput::new(Output::Offscreen { width, height })?;
    let mut menu = Menu::load(files, hover, options.settings.clone());
    if let Some(page) = options.options_tab {
        menu.show_options_tab(page);
    } else if let Some(kind) = options.window {
        if matches!(kind, crate::menu::UtilityKind::Loading) {
            let settings = options.settings.borrow();
            let label = i18n::tr!(
                settings.i18n,
                i18n::Key::LoadingFilesProgress,
                count = 4,
                done = "4.2",
                total = "18.5",
                speed = "2.45"
            );
            menu.loading(live::Loading {
                label,
                fraction: 0.60,
                secondary: Some(live::SecondaryProgress {
                    label: "maps/de_dust2_2x2.bsp".into(),
                    seconds_remaining: Some(6),
                    fraction: 0.42,
                }),
                error: None,
                vac_secure: false,
                blank: false,
            });
        } else {
            menu.open_utility(kind);
        }
    }
    if let Some(path) = &options.motd {
        menu.open_motd("RustClient", &std::fs::read_to_string(path)?, "de_dust2");
    }
    let dpi = options.ui_scale.unwrap_or(1.0);
    output.render(&mut menu, dpi);
    let deadline = Instant::now() + Duration::from_secs(30);
    while (menu.hud_preview_loading() || menu.motd_loading()) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(16));
        output.render(&mut menu, dpi);
    }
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
    mic_test_sound: Option<crate::sound::Sound>,
    /// What a server's `mp3` plays on, and its sounds while the map loads,
    /// when there is no game to play them.
    server_sound: Option<crate::sound::Sound>,
    playback_test: Option<thread::JoinHandle<bool>>,
    /// The server to join again after a Steam kick, and when.
    rejoin: Option<(SocketAddr, Instant)>,
    /// When the latest such returns were made, so that they stop.
    rejoined: Vec<Instant>,
    pending: Option<(DemoPlayer, Live)>,
    initial_connection: Option<SocketAddr>,
    /// Last successful / attempted game server, for `reconnect`.
    last_address: Option<SocketAddr>,
    error: Option<Box<dyn Error>>,
    video_mode: Option<(String, String, String)>,
    discord_rpc: DiscordRpc,
    discord_session_key: String,
    discord_session_start: i64,
    discord_client_start: i64,
    discord_last_poll: Instant,
    discord_join_deadline: Option<Instant>,
    applied_server_config: bool,
    next_frame: Option<Instant>,
    rcon: (mpsc::Sender<String>, mpsc::Receiver<String>),
    /// A server's `messagemode`, waiting for the game to show.
    server_chat: Option<String>,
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
        // Open configured startup dialog (or stock auto-browser when ui_disable_auto_browser == 0).
        if menu_open && options.window.is_none() && options.options_tab.is_none() {
            let startup = options
                .settings
                .borrow()
                .get("ui_startup_dialog")
                .to_owned();
            let auto_browser = options.settings.borrow().get("ui_disable_auto_browser") == "0";
            match startup.as_str() {
                "servers" => menu.open_utility(crate::menu::UtilityKind::Servers),
                "console" => menu.open_utility(crate::menu::UtilityKind::Console),
                "options" => menu.open_utility(crate::menu::UtilityKind::Options),
                _ if auto_browser => menu.open_utility(crate::menu::UtilityKind::Servers),
                _ => {}
            }
        }
        let discord_enabled = !options.check
            && (options.discord_launch || options.settings.borrow().get("discord_rpc") == "1");
        Self {
            menu,
            menu_open,
            files,
            options,
            app,
            mic_test_sound: None,
            server_sound: None,
            playback_test: None,
            rejoin: None,
            rejoined: Vec::new(),
            window: None,
            menu_output: None,
            pending: None,
            initial_connection: None,
            last_address: None,
            error: None,
            video_mode: None,
            discord_rpc: DiscordRpc::new(discord_enabled),
            discord_session_key: String::new(),
            discord_session_start: unix_timestamp_now(),
            discord_client_start: unix_timestamp_now(),
            discord_last_poll: Instant::now() - Duration::from_secs(1),
            discord_join_deadline: options
                .discord_launch
                .then(|| Instant::now() + Duration::from_secs(180)),
            next_frame: None,
            rcon: mpsc::channel(),
            server_chat: None,
            applied_server_config: false,
        }
    }

    pub fn connect_on_start(&mut self, address: SocketAddr) {
        self.initial_connection = Some(address);
        self.last_address = Some(address);
    }

    pub fn finish(self) -> Result<(), Box<dyn Error>> {
        self.error.map_or(Ok(()), Err)
    }

    fn sync_discord_rpc(&mut self) {
        if self.options.check {
            return;
        }
        let now = Instant::now();
        if now.duration_since(self.discord_last_poll) < Duration::from_millis(500) {
            return;
        }
        self.discord_last_poll = now;

        let (enabled, opts, elapsed_mode) = {
            let settings = self.options.settings.borrow();
            (
                settings.get("discord_rpc") == "1",
                PresenceOptions {
                    show_server: settings.get("discord_rpc_show_server") != "0",
                    show_score: settings.get("discord_rpc_show_score") != "0",
                    show_players: settings.get("discord_rpc_show_players") != "0",
                },
                settings.get("discord_rpc_show_elapsed").to_owned(),
            )
        };
        let awaiting_invite = self
            .discord_join_deadline
            .is_some_and(|deadline| now < deadline);
        self.discord_rpc.set_enabled(enabled || awaiting_invite);

        if let Some(address) = self.discord_rpc.take_join()
            && self.app.as_ref().and_then(App::live_address) != Some(address)
            && self.pending.as_ref().map(|(_, live)| live.address()) != Some(address)
        {
            self.discord_join_deadline = None;
            if let Some(window) = &self.window {
                window.focus_window();
            }
            if let Err(error) = self.connect(address) {
                self.menu.notice(error.to_string());
            }
        }

        if !enabled {
            self.discord_rpc.clear();
            return;
        }

        let settings = self.options.settings.borrow();
        let catalog = settings
            .i18n
            .catalog_for(settings.get("discord_rpc_localize") == "1");
        let (session_key, snapshot) =
            if let Some(app) = self.app.as_ref().filter(|_| self.pending.is_none()) {
                let (key, _) = app.discord_presence(None, opts, catalog);
                if key != self.discord_session_key {
                    self.discord_session_key = key;
                    self.discord_session_start = unix_timestamp_now();
                }
                let ts = match elapsed_mode.as_str() {
                    "0" => None,
                    "2" => Some(self.discord_client_start),
                    _ => Some(self.discord_session_start),
                };
                app.discord_presence(ts, opts, catalog)
            } else if let Some((_, live)) = &self.pending {
                let target = if !live.map_name.is_empty() {
                    clean_map_name(&live.map_name)
                } else if opts.show_server {
                    live.address().to_string()
                } else {
                    String::new()
                };
                let ts = (elapsed_mode == "2").then_some(self.discord_client_start);
                (
                    format!("connecting:{target}"),
                    PresenceSnapshot::connecting(&target, ts, catalog),
                )
            } else {
                let ts = (elapsed_mode == "2").then_some(self.discord_client_start);
                ("menu".to_string(), PresenceSnapshot::main_menu(ts, catalog))
            };

        if session_key != self.discord_session_key {
            self.discord_session_key = session_key;
            self.discord_session_start = unix_timestamp_now();
        }
        self.discord_rpc.update(snapshot);
    }

    fn apply_video_mode(&mut self) {
        let Some(window) = &self.window else { return };
        let mode = {
            let settings = self.options.settings.borrow();
            let display_mode = match settings.get("vid_display_mode") {
                "fullscreen" => "fullscreen",
                "borderless" => "borderless",
                "windowed" => "windowed",
                _ if settings.get("vid_windowed") == "0" => "fullscreen",
                _ => "windowed",
            };
            (
                display_mode.to_owned(),
                settings.get("vid_resolution").to_owned(),
                settings.get("vid_display").to_owned(),
            )
        };
        if self.video_mode.as_ref() == Some(&mode) {
            return;
        }
        let (display_mode, resolution, display) = &mode;
        let size = resolution.split_once('x').and_then(|(w, h)| {
            let (w, h): (u32, u32) = (w.parse().ok()?, h.parse().ok()?);
            ((320..=7680).contains(&w) && (240..=4320).contains(&h))
                .then_some(PhysicalSize::new(w, h))
        });
        let target_monitor = display
            .parse::<usize>()
            .ok()
            .and_then(|idx| window.available_monitors().nth(idx))
            .or_else(|| window.current_monitor())
            .or_else(|| window.primary_monitor());
        match display_mode.as_str() {
            "windowed" => {
                window.set_fullscreen(None);
                window.set_decorations(true);
                if let Some(size) = size {
                    let _ = window.request_inner_size(size);
                } else if self.video_mode.is_some() {
                    let _ = window.request_inner_size(LogicalSize::new(1280, 720));
                }
                if let Some(monitor) = target_monitor {
                    let pos = monitor.position();
                    let msize = monitor.size();
                    let wsize = size.unwrap_or_else(|| {
                        let scale = window.scale_factor();
                        LogicalSize::new(1280, 720).to_physical(scale)
                    });
                    let x = pos.x + ((msize.width as i32 - wsize.width as i32) / 2).max(0);
                    let y = pos.y + ((msize.height as i32 - wsize.height as i32) / 2).max(0);
                    window.set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
                }
            }
            "borderless" => {
                window.set_fullscreen(Some(Fullscreen::Borderless(target_monitor)));
            }
            _ => {
                let exclusive = size
                    .zip(target_monitor.as_ref())
                    .and_then(|(size, monitor)| {
                        monitor
                            .video_modes()
                            .filter(|mode| mode.size() == size)
                            .max_by_key(|mode| (mode.refresh_rate_millihertz(), mode.bit_depth()))
                    });
                window.set_fullscreen(Some(exclusive.map_or(
                    Fullscreen::Borderless(target_monitor),
                    Fullscreen::Exclusive,
                )));
            }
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
        self.rejoin = None;
        self.pending = None;
        self.server_chat = None;
        self.server_sound = None;
        if let Some(mut app) = self.app.take() {
            app.suspend_input();
            let gpu = app.take_gpu();
            drop(app);
            if let Some(window) = self.window.clone() {
                if let Some(gpu) = gpu {
                    let mut output = MenuOutput::from_gpu(gpu);
                    let size = window.inner_size();
                    output.resize(size.width, size.height);
                    output.set_vsync(self.options.settings.borrow().vsync());
                    self.menu_output = Some(output);
                    window.set_title("RustClient");
                } else {
                    self.start_menu_output(window)?;
                }
            }
        }
        self.menu_open = true;
        self.menu.close_game_ui();
        self.menu.close_utility(crate::menu::UtilityKind::Loading);
        self.menu.close_utility(crate::menu::UtilityKind::Players);
        self.menu.show_windows();
        if self.applied_server_config {
            self.applied_server_config = false;
            let default_cfg = self.options.settings.borrow().default_config().to_owned();
            self.options
                .settings
                .borrow_mut()
                .run(&format!("exec {default_cfg}"));
        }
        Ok(())
    }

    /// Does what a later launch of the client asked for: comes to the front
    /// and, for a server not already being played on, joins it.
    #[cfg(target_os = "linux")]
    fn take_request(&mut self, request: crate::single_instance::Request) {
        if let Some(window) = &self.window {
            window.set_minimized(false);
            window.focus_window();
            // Where a window may not take the focus itself, it is flagged.
            window.request_user_attention(Some(winit::window::UserAttentionType::Informational));
        }
        if let crate::single_instance::Request::Connect(address) = request
            && self.app.as_ref().and_then(App::live_address) != Some(address)
            && self.pending.as_ref().map(|(_, live)| live.address()) != Some(address)
            && let Err(error) = self.connect(address)
        {
            self.menu.notice(error.to_string());
        }
    }

    /// Comes back to a server after a Steam kick, once Steam has had time
    /// to reconnect; no more than three times in ten minutes.
    fn schedule_rejoin(&mut self, address: SocketAddr) -> bool {
        const WAIT: Duration = Duration::from_secs(20);
        let now = Instant::now();
        self.rejoined
            .retain(|&at| now.duration_since(at) < Duration::from_secs(600));
        if self.rejoined.len() >= 3 {
            return false;
        }
        self.rejoined.push(now);
        self.rejoin = Some((address, now + WAIT));
        let message = format!(
            "Steam connection lost; reconnecting to {address} in {} s",
            WAIT.as_secs()
        );
        self.options.settings.borrow_mut().print(&message);
        self.menu.status(Some(message));
        true
    }

    fn connect(&mut self, address: SocketAddr) -> Result<(), Box<dyn Error>> {
        // As in the retail client, joining a server first leaves the current
        // game: loading happens over the main menu, not over the old session.
        if self.app.is_some() {
            self.leave_game()?;
        }
        self.rejoin = None;
        self.last_address = Some(address);
        // Ready by the time the server has loaded and sends its message.
        self.menu.warm_web();
        let server_config = self.options.settings.borrow().config_for_server(address);
        if let Some(cfg) = server_config {
            self.options
                .settings
                .borrow_mut()
                .run(&format!("exec {cfg}"));
            self.applied_server_config = true;
        }
        let files = {
            let s = self.options.settings.borrow();
            self.files.with_content_flags(
                s.get("cl_hdmodels") == "1",
                s.get("cl_allowdownload") == "1",
            )
        };
        let live = Live::connect(address, files, self.options.settings.clone())?;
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
        if let Err(error) = live.poll(player, 0.0, live::Input::default()) {
            if live.needs_reconnect() {
                let address = live.reconnect_target();
                self.pending = None;
                self.options
                    .settings
                    .borrow_mut()
                    .print(&format!("Reconnecting to {address}…"));
                return self.connect(address);
            }
            return Err(error);
        }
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
        let app = loaded.app(self.options);
        self.show_game(app)?;
        // The message of the day comes now, however long the downloads took.
        self.menu.warm_web();
        Ok(())
    }

    /// Gives a loaded game the window.
    fn show_game(&mut self, mut app: App) -> Result<(), Box<dyn Error>> {
        let window = self.window.clone().ok_or("no game window")?;
        let gpu = self
            .menu_output
            .take()
            .map(MenuOutput::into_gpu)
            .or_else(|| self.app.take().and_then(|mut old| old.take_gpu()));
        self.app = None;
        let attach_result = match gpu {
            Some(gpu) => app.attach_with_gpu(window.clone(), gpu),
            None => app.attach(window.clone()),
        };
        if let Err(error) = attach_result {
            self.start_menu_output(window)?;
            self.menu_open = true;
            return Err(error);
        }
        self.app = Some(app);
        self.menu_open = false;
        self.menu.close_utility(crate::menu::UtilityKind::Loading);
        self.menu.hide_windows();
        Ok(())
    }

    fn toggle_console(&mut self) {
        if let Some(app) = &mut self.app {
            app.suspend_input();
            if !self.menu_open {
                self.menu_open = true;
                self.menu.show_windows();
                self.menu.open_utility(crate::menu::UtilityKind::Console);
                return;
            }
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
            Some("togglemenu")
                if self.app.is_some()
                    && !self.menu.game_ui_open()
                    && !self.menu.has_modal_utility() =>
            {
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
                self.menu.hide_windows();
                if let Some(app) = &mut self.app {
                    app.resume_mouse_capture();
                }
            }
            Action::Disconnect => self.leave_game()?,
            Action::CancelLoading => {
                self.pending = None;
                self.server_sound = None;
                self.menu.close_utility(crate::menu::UtilityKind::Loading);
            }
            Action::CloseGameUi => {
                self.menu.reset();
                if let Some(app) = &mut self.app {
                    app.resume_mouse_capture();
                }
            }
            // Straight to the server: a page never reaches the local console.
            Action::PageCommand(line) => {
                let sent = match &mut self.app {
                    Some(app) => app.forward_command(&line)?,
                    None => false,
                };
                if sent {
                    self.note_team(&line);
                }
                let state = if sent { "sent" } else { "no server for" };
                self.options
                    .settings
                    .borrow_mut()
                    .print(&format!("MOTD: {state} \"{line}\""));
            }
            Action::TestPlayback { device, volume } => {
                if self.playback_test.is_none() {
                    let files = self.files.clone();
                    self.playback_test = Some(thread::spawn(move || {
                        crate::sound::test_playback(&files, &device, volume)
                    }));
                }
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
                self.connect(address)?;
            }
            Action::Command(Effect::Disconnect) => self.leave_game()?,
            Action::Command(Effect::ServerChat(line)) => self.server_chat = Some(line),
            Action::Command(Effect::Quit(false)) => event_loop.exit(),
            Action::Command(Effect::Quit(true)) => {
                if let Some(app) = &mut self.app {
                    app.suspend_input();
                }
                self.menu_open = true;
                self.menu.show_windows();
                self.menu.open_utility(crate::menu::UtilityKind::Quit);
            }
            Action::Command(Effect::ToggleConsole) => self.toggle_console(),
            Action::Command(Effect::ToggleMenu) => {
                if let Some(app) = &mut self.app {
                    app.suspend_input();
                    self.menu_open = !self.menu_open;
                    if self.menu_open {
                        self.menu.show_windows();
                    } else {
                        self.menu.hide_windows();
                        app.resume_mouse_capture();
                    }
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
                        self.note_team(&command);
                        if command.to_ascii_lowercase().starts_with("joinclass") {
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

    /// Keeps the buy menus on the side a sent `jointeam` picked.
    fn note_team(&mut self, command: &str) {
        let lower = command.to_ascii_lowercase();
        if lower.starts_with("jointeam 2") || lower.starts_with("jointeam 3") {
            self.menu.set_team(crate::menu::GameTeam::Ct);
        } else if lower.starts_with("jointeam 1") || lower.starts_with("jointeam 5") {
            self.menu.set_team(crate::menu::GameTeam::Terrorist);
        }
    }

    /// `playdemo` and `viewdemo`: a demo from the game directory.
    fn play_demo(&mut self, name: &str) -> Result<(), Box<dyn Error>> {
        let name = name.trim().trim_matches('"');
        let file = if name.to_ascii_lowercase().ends_with(".dem") {
            name.to_owned()
        } else {
            format!("{name}.dem")
        };
        // Where `record` puts them, else where the stock game does.
        let path = Some(Path::new(&file).to_path_buf())
            .filter(|path| path.is_file())
            .or_else(|| self.files.find(&file))
            .ok_or_else(|| format!("{file} not found"))?;
        let opened = DemoPlayer::open(&std::fs::read(path)?)?;
        let map = self
            .files
            .find(&format!("maps/{}.bsp", opened.map))
            .ok_or_else(|| format!("map {} not found", opened.map))?;
        self.leave_game()?;
        let loaded = load_map(
            &map.to_string_lossy(),
            &self.files,
            Some(opened.player),
            None,
            self.options,
        )?
        .ok_or("the map was prepared without a scene")?;
        self.show_game(loaded.app(self.options))
    }

    /// Saves the frame as `<map>NNNN.bmp` in the game directory.
    fn snapshot(&mut self) {
        let Some(app) = &mut self.app else {
            return;
        };
        let Some(directory) = self.files.game_dir() else {
            return;
        };
        let map = app.map_name();
        let stem = if map.is_empty() { "snapshot" } else { &map };
        let free = (0..10_000)
            .map(|number| directory.join(format!("{stem}{number:04}.bmp")))
            .find(|path| !path.exists());
        if let Some(path) = free {
            self.options
                .settings
                .borrow_mut()
                .print(&format!("Saving {}", path.display()));
            app.screenshot(path);
        }
    }

    /// `rcon …` to the server being played on, or `rcon_address`.
    fn rcon(&mut self, command: &str) {
        let mut settings = self.options.settings.borrow_mut();
        let (password, address) = settings.rcon();
        let address = if address.is_empty() {
            self.app
                .as_ref()
                .and_then(App::live_address)
                .or(self.last_address)
        } else {
            crate::settings::parse_address(address).ok()
        };
        match address {
            _ if password.is_empty() => settings.print("Set rcon_password first"),
            None => settings.print("rcon: connect to a server or set rcon_address"),
            Some(address) => crate::rcon::send(
                address,
                password.to_owned(),
                command.to_owned(),
                self.rcon.0.clone(),
            ),
        }
    }

    /// The sound of [`Self::server_sound`], at the player's volumes.
    fn server_sound(&mut self) -> &mut crate::sound::Sound {
        let settings = self.options.settings.borrow();
        let sound = self.server_sound.get_or_insert_with(|| {
            crate::sound::Sound::start(self.files.clone(), settings.get("audio_output"))
        });
        sound.update_output(settings.get("audio_output"));
        sound.set_volume(settings.number("volume"));
        sound.set_group_volumes(|name| settings.number(name));
        sound
    }

    fn handle_local_command(&mut self, command: &str) -> bool {
        let (name, rest) = command.split_once(' ').unwrap_or((command, ""));
        match name.to_ascii_lowercase().as_str() {
            "mp3" => {
                let rest = rest.trim();
                let (action, file) = rest.split_once(' ').unwrap_or((rest, ""));
                let file = file.trim().trim_matches('"');
                let sound = self.server_sound();
                match action.to_ascii_lowercase().as_str() {
                    "play" => sound.play_music(file, false),
                    "loop" => sound.play_music(file, true),
                    "stop" => sound.stop_music(),
                    _ => {}
                }
                return true;
            }
            word @ ("play" | "spk" | "speak") if self.app.is_none() && self.pending.is_some() => {
                let rest = rest.trim().trim_matches('"');
                let words: Vec<_> = if word == "play" {
                    vec![rest]
                } else {
                    rest.split_whitespace().collect()
                };
                self.server_sound().say(&words);
                return true;
            }
            word @ ("stopsound" | "stopmusic") => {
                if let Some(sound) = &self.server_sound {
                    if word == "stopsound" {
                        sound.stop_all();
                    } else {
                        sound.stop_server_sounds();
                    }
                }
                // The game's own sounds are stopped by the game.
                return self.app.is_none();
            }
            "snapshot" => {
                self.snapshot();
                return true;
            }
            "rcon" => {
                self.rcon(rest.trim());
                return true;
            }
            "playdemo" | "viewdemo" => {
                if let Err(error) = self.play_demo(rest) {
                    self.options
                        .settings
                        .borrow_mut()
                        .print(&format!("{name}: {error}"));
                }
                return true;
            }
            "stopdemo" => {
                if self.app.as_ref().is_some_and(App::playing_demo)
                    && let Err(error) = self.leave_game()
                {
                    self.options
                        .settings
                        .borrow_mut()
                        .print(&format!("stopdemo: {error}"));
                }
                return true;
            }
            _ => {}
        }
        match command {
            "__mic_test_start" | "__mic_test" => {
                if let Some(app) = &mut self.app {
                    app.play_mic_test();
                } else {
                    let settings = self.options.settings.borrow();
                    let sound = self.mic_test_sound.get_or_insert_with(|| {
                        crate::sound::Sound::start(self.files.clone(), settings.get("audio_output"))
                    });
                    sound.play_mic_test();
                }
                true
            }
            "__mic_test_stop" => {
                crate::voice::stop_mic_test();
                self.mic_test_sound = None;
                true
            }
            // As the stock client: the buy menu opens here, in the buy zone
            // only; `chooseteam`, `buyequip` and the rest are the server's,
            // whose plugins may answer with menus of their own.
            "buy" => match &mut self.app {
                Some(app) if app.vgui_menus() => {
                    if app.can_buy() {
                        app.suspend_input();
                        self.menu_open = false;
                        self.menu.open_buy_menu();
                        if let Err(error) = app.forward_command("client_buy_open") {
                            self.options
                                .settings
                                .borrow_mut()
                                .print(&format!("Could not send command: {error}"));
                        }
                    }
                    true
                }
                _ => false,
            },
            "motd" | "showmotd" => {
                if let Some(app) = &mut self.app {
                    app.suspend_input();
                    self.menu_open = false;
                    self.menu.open_motd(
                        "Server Message",
                        "Welcome to the server.\nPress OK to continue.",
                        &app.map_name(),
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
            _ => self
                .app
                .as_mut()
                .is_some_and(|app| app.client_command(command)),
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

/// Verbose mouse/focus logging for the Windows click bug, off unless `RUSTCLIENT_DEBUG_MOUSE` is set.
pub(crate) fn debug_mouse() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("RUSTCLIENT_DEBUG_MOUSE").is_some_and(|v| v != "0"))
}

impl ApplicationHandler for Shell<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let result = (|| -> Result<(), Box<dyn Error>> {
            let mut attributes = Window::default_attributes()
                .with_title("RustClient")
                .with_inner_size(LogicalSize::new(1280, 720));
            #[cfg(target_os = "linux")]
            {
                attributes = winit::platform::wayland::WindowAttributesExtWayland::with_name(
                    attributes,
                    "rustclient",
                    "rustclient",
                );
                attributes = winit::platform::x11::WindowAttributesExtX11::with_name(
                    attributes,
                    "rustclient",
                    "rustclient",
                );
            }
            let window = Arc::new(event_loop.create_window(attributes)?);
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
            const STANDARD_MODES: &[(u32, u32)] = &[
                // 4:3 / 5:4
                (640, 480),
                (800, 600),
                (1024, 768),
                (1152, 864),
                (1280, 960),
                (1280, 1024),
                (1440, 1080),
                (1600, 1200),
                // 16:9
                (1280, 720),
                (1366, 768),
                (1600, 900),
                (1920, 1080),
                (2560, 1440),
                (3840, 2160),
                // 16:10
                (1280, 800),
                (1440, 900),
                (1680, 1050),
                (1920, 1200),
                (2560, 1600),
                // 21:9
                (2560, 1080),
                (3440, 1440),
            ];
            let displays: Vec<crate::menu::DisplayInfo> = event_loop
                .available_monitors()
                .enumerate()
                .map(|(idx, monitor)| {
                    let msize = monitor.size();
                    let label = match monitor.name().filter(|n| !n.trim().is_empty()) {
                        Some(name) => format!("{}: {}", idx + 1, name.trim()),
                        None => format!("Display {}", idx + 1),
                    };
                    let mut modes: Vec<(u32, u32)> = monitor
                        .video_modes()
                        .map(|m| {
                            let s = m.size();
                            (s.width, s.height)
                        })
                        .filter(|&(w, h)| (320..=7680).contains(&w) && (240..=4320).contains(&h))
                        .collect();
                    if (320..=7680).contains(&msize.width) && (240..=4320).contains(&msize.height) {
                        modes.push((msize.width, msize.height));
                    }
                    let max_w = modes.iter().map(|&(w, _)| w).max().unwrap_or(msize.width);
                    let max_h = modes.iter().map(|&(_, h)| h).max().unwrap_or(msize.height);
                    for &(w, h) in STANDARD_MODES {
                        if w <= max_w && h <= max_h {
                            modes.push((w, h));
                        }
                    }
                    modes.sort_unstable();
                    modes.dedup();
                    crate::menu::DisplayInfo {
                        id: idx.to_string(),
                        label,
                        modes,
                    }
                })
                .collect();
            self.menu.set_displays(displays);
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
        let redraw = matches!(event, WindowEvent::RedrawRequested);
        // Mouse click investigation: enable with RUSTCLIENT_DEBUG_MOUSE=1.
        if debug_mouse()
            && matches!(
                event,
                WindowEvent::MouseInput { .. }
                    | WindowEvent::Focused(_)
                    | WindowEvent::CursorLeft { .. }
                    | WindowEvent::CursorEntered { .. }
            )
        {
            eprintln!(
                "[debug-mouse] shell {event:?} menu_open={} utility_open={} game_ui={} pending={} app={}",
                self.menu_open,
                self.menu.utility_open(),
                self.menu.game_ui_open(),
                self.pending.is_some(),
                self.app.is_some(),
            );
        }
        if matches!(event, WindowEvent::CloseRequested) {
            event_loop.exit();
            return;
        }
        if matches!(event, WindowEvent::RedrawRequested) {
            self.apply_video_mode();
            self.sync_discord_rpc();
            if self.app.as_mut().is_some_and(App::take_end_screenshot) {
                self.snapshot();
            }
            if self
                .playback_test
                .as_ref()
                .is_some_and(|test| test.is_finished())
                && let Some(test) = self.playback_test.take()
                && !test.join().unwrap_or(false)
                && self.menu.options_open()
            {
                let message = self
                    .options
                    .settings
                    .borrow()
                    .i18n
                    .t(i18n::Key::OptionsPlaybackTestFailed)
                    .to_owned();
                self.menu.notice(message);
            }
            if self.app.is_some() || !self.menu.options_open() {
                self.mic_test_sound = None;
            } else if let Some(sound) = &mut self.mic_test_sound {
                sound.update_output(self.options.settings.borrow().get("audio_output"));
            }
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
                WindowEvent::CursorMoved { .. }
                    | WindowEvent::MouseInput { .. }
                    | WindowEvent::RedrawRequested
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
            let message = i18n::tr!(
                self.options.settings.borrow().i18n,
                i18n::Key::LoadingConnectionFailed,
                error = error
            );
            eprintln!("{message}");
            let refused = self
                .pending
                .take()
                .and_then(|(_, live)| Some((live.address(), live.bad_password()?)));
            self.menu_open = true;
            self.server_sound = None;
            self.options.settings.borrow_mut().print(&message);
            if let Some((address, wrong)) = refused {
                self.options
                    .settings
                    .borrow_mut()
                    .forget_server_password(address);
                self.menu.ask_password(address, wrong);
            } else {
                self.menu.loading(live::Loading::error(message.clone()));
                self.menu.status(Some(message));
            }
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
            // Forward focus-loss while a menu is up (release keys), but not
            // focus-gain — that would re-grab the pointer over MOTD / ESC UI.
            if !had_overlay
                || matches!(
                    event,
                    WindowEvent::RedrawRequested
                        | WindowEvent::Resized(_)
                        | WindowEvent::Focused(false)
                )
            {
                app.window_event(event_loop, id, event);
            }
        } else {
            match event {
                WindowEvent::RedrawRequested => {
                    if let Some(output) = &mut self.menu_output {
                        if let Some(window) = &self.window {
                            let size = window.inner_size();
                            if size.width > 0
                                && size.height > 0
                                && (size.width != output.config.width
                                    || size.height != output.config.height)
                            {
                                output.resize(size.width, size.height);
                            }
                        }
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
        if redraw {
            // Scripts go on past their `wait` once a frame.
            self.options.settings.borrow_mut().frame();
        }
        // A message of the day stays in front of the team menu behind it.
        if redraw
            && !self.menu_open
            && !self.menu.motd_open()
            && let Some(app) = &mut self.app
            // It waits for a line being typed, such as a password.
            && !app.chatting()
            && let Some((menu, keys)) = app.take_vgui_menu()
        {
            if menu != 0 {
                app.suspend_input();
            }
            self.menu.server_menu(menu, keys, &app.map_name());
        }
        loop {
            let next = self.app.as_mut().and_then(App::take_command);
            let next = next.or_else(|| self.options.settings.borrow_mut().take_effect());
            let Some(command) = next else {
                break;
            };
            let Err(error) = self.apply(Action::Command(command), event_loop) else {
                continue;
            };
            self.options.settings.borrow_mut().print(&error.to_string());
        }
        if let Some(app) = &mut self.app
            && let Some(line) = self.server_chat.take()
        {
            app.open_server_chat(&line);
        }
        if let Some((title, body)) = self.app.as_mut().and_then(App::take_motd)
            // A newer message replaces the one on screen, as when a plugin
            // answers a button with another page.
            && (!self.menu.game_ui_open() || self.menu.motd_open())
        {
            let mut map = String::new();
            if let Some(app) = &mut self.app {
                app.suspend_input();
                map = app.map_name();
            }
            self.menu_open = false;
            self.menu.open_motd(&title, &body, &map);
        }
        if self.menu.motd_open()
            && let Some(game) = self.app.as_ref().and_then(App::page_state)
        {
            self.menu.set_page_game(game);
        }
        if self.app.as_ref().is_some_and(App::session_failed) {
            let reconnect = self.app.as_ref().and_then(App::reconnect_address);
            let steam_drop = self.app.as_ref().and_then(App::steam_drop_address);
            match self.leave_game() {
                Ok(()) => {
                    if let Some(address) = steam_drop
                        && self.schedule_rejoin(address)
                    {
                    } else if let Some(address) = reconnect {
                        self.options
                            .settings
                            .borrow_mut()
                            .print(&format!("Reconnecting to {address}…"));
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
        if let Some((address, at)) = self.rejoin
            && at <= Instant::now()
        {
            self.rejoin = None;
            // Nothing else has been joined or started in the meantime.
            if self.app.is_none()
                && self.pending.is_none()
                && let Err(error) = self.connect(address)
            {
                let message = format!("Reconnect failed: {error}");
                self.options.settings.borrow_mut().print(&message);
                self.menu.status(Some(message));
            }
        }
        // A menu may close itself, as the buy menu does on a purchase: the
        // game takes the pointer back whichever way the last one went.
        if had_overlay
            && !(self.menu_open || self.menu.utility_open() || self.menu.game_ui_open())
            && self
                .window
                .as_ref()
                .is_some_and(|window| window.has_focus())
            && let Some(app) = &mut self.app
        {
            app.resume_mouse_capture();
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
        crate::steam::run_callbacks();
        crate::app::pace(
            &mut self.next_frame,
            self.options.settings.borrow().number("fps_max"),
        );
        while let Ok(line) = self.rcon.1.try_recv() {
            self.options.settings.borrow_mut().print(&line);
        }
        #[cfg(target_os = "linux")]
        if let Some(request) = crate::single_instance::take() {
            self.take_request(request);
        }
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
