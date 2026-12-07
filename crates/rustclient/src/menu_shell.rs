use std::{error::Error, net::SocketAddr, sync::Arc};

use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{DeviceEvent, DeviceId, ElementState, WindowEvent},
    event_loop::ActiveEventLoop,
    keyboard::{KeyCode, PhysicalKey},
    window::{Window, WindowId},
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

    fn render(&mut self, menu: &mut Menu) {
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
        let paints = menu.paint(size, Session::default());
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
    shot: Option<&str>,
) -> Result<(), Box<dyn Error>> {
    let [width, height] = CHECK_SIZE;
    let mut output = MenuOutput::new(Output::Offscreen { width, height })?;
    output.render(&mut Menu::load(files, hover));
    output.device.poll(wgpu::PollType::wait_indefinitely())?;
    if let Some(path) = shot {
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
    error: Option<Box<dyn Error>>,
}

impl<'a> Shell<'a> {
    pub fn new(
        files: GameFiles,
        hover: Option<usize>,
        options: &'a Options,
        app: Option<App>,
    ) -> Self {
        Self {
            menu: Menu::load(files.clone(), hover),
            menu_open: app.is_none(),
            files,
            options,
            app,
            window: None,
            menu_output: None,
            pending: None,
            error: None,
        }
    }

    pub fn finish(self) -> Result<(), Box<dyn Error>> {
        self.error.map_or(Ok(()), Err)
    }

    fn start_menu_output(&mut self, window: Arc<Window>) -> Result<(), Box<dyn Error>> {
        self.menu_output = Some(MenuOutput::new(Output::Window {
            window: window.clone(),
            vsync: self.options.vsync,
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
        let live = Live::connect(address, self.files.clone())?;
        self.menu.reset();
        self.pending = Some((DemoPlayer::live(), live));
        self.menu.status(Some(format!("Connecting to {address}…")));
        Ok(())
    }

    fn poll_connect(&mut self) -> Result<(), Box<dyn Error>> {
        let Some((player, live)) = &mut self.pending else {
            return Ok(());
        };
        live.poll(player, 0.0, live::Input::default())?;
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
            return Err(error);
        }
        self.app = Some(app);
        self.menu_open = false;
        self.menu.reset();
        Ok(())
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
            Action::Connect(address) => self.connect(address)?,
            Action::Quit => event_loop.exit(),
        }
        Ok(())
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
            self.window = Some(window);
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
        if !self.menu_open
            && let WindowEvent::KeyboardInput { event, .. } = &event
            && event.state == ElementState::Pressed
            && event.physical_key == PhysicalKey::Code(KeyCode::Escape)
            && let Some(app) = &mut self.app
            && !app.chatting()
        {
            if !event.repeat {
                app.suspend_input();
                self.menu_open = true;
            }
            return;
        }
        if self.menu_open {
            let session = self
                .app
                .as_ref()
                .map_or_else(Session::default, App::session);
            if let Some(action) = self.menu.event(&event, session)
                && let Err(error) = self.apply(action, event_loop)
            {
                eprintln!("menu: {error}");
                self.menu.status(Some("Connection failed. See log.".into()));
            }
        }
        if matches!(event, WindowEvent::RedrawRequested)
            && let Err(error) = self.poll_connect()
        {
            eprintln!("menu: {error}");
            self.pending = None;
            self.menu.status(Some("Connection failed. See log.".into()));
        }
        if let Some(app) = &mut self.app {
            if matches!(event, WindowEvent::RedrawRequested) {
                app.paint_menu(self.menu_open.then_some(&mut self.menu));
            }
            if !self.menu_open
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
                        output.render(&mut self.menu);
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
        if self.app.as_ref().is_some_and(App::session_failed) {
            match self.leave_game() {
                Ok(()) => self.menu.status(Some("LAN session ended. See log.".into())),
                Err(error) => {
                    self.error = Some(error);
                    event_loop.exit();
                }
            }
        }
    }

    fn device_event(&mut self, event_loop: &ActiveEventLoop, id: DeviceId, event: DeviceEvent) {
        if !self.menu_open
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
