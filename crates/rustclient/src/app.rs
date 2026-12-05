use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::Vec3;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::camera::Camera;
use crate::mesh::Mesh;
use crate::renderer::Renderer;

/// Degrees per mouse count: the stock `m_yaw`/`m_pitch` of 0.022 times a
/// `sensitivity` of 3.
const MOUSE_DEGREES_PER_COUNT: f32 = 0.066;
/// Units per second, the stock `sv_maxspeed`.
const FLY_SPEED: f32 = 320.0;
const FAST_MULTIPLIER: f32 = 3.0;

pub struct App {
    title: String,
    mesh: Mesh,
    camera: Camera,
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    held_keys: HashSet<KeyCode>,
    mouse_captured: bool,
    last_frame: Instant,
    fps_window_start: Instant,
    fps_frames: u32,
}

impl App {
    pub fn new(title: String, mesh: Mesh, camera: Camera) -> Self {
        let now = Instant::now();

        App {
            title,
            mesh,
            camera,
            window: None,
            renderer: None,
            held_keys: HashSet::new(),
            mouse_captured: false,
            last_frame: now,
            fps_window_start: now,
            fps_frames: 0,
        }
    }

    fn set_mouse_captured(&mut self, captured: bool) {
        let Some(window) = &self.window else {
            return;
        };

        if captured {
            // Wayland supports Locked, X11 only Confined.
            let grabbed = window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined));
            if let Err(err) = grabbed {
                eprintln!("cannot capture the mouse: {err}");
                return;
            }
        } else {
            let _ = window.set_cursor_grab(CursorGrabMode::None);
        }

        window.set_cursor_visible(!captured);
        self.mouse_captured = captured;
    }

    fn fly(&mut self, seconds: f32) {
        let held = |key| self.held_keys.contains(&key);
        let axis = |positive, negative| {
            f32::from(u8::from(held(positive))) - f32::from(u8::from(held(negative)))
        };

        let direction = self.camera.forward() * axis(KeyCode::KeyW, KeyCode::KeyS)
            + self.camera.right() * axis(KeyCode::KeyD, KeyCode::KeyA)
            + Vec3::Z * axis(KeyCode::Space, KeyCode::ControlLeft);

        let mut speed = FLY_SPEED;
        if held(KeyCode::ShiftLeft) {
            speed *= FAST_MULTIPLIER;
        }

        self.camera.origin += direction.normalize_or_zero() * speed * seconds;
    }

    fn count_frame(&mut self, now: Instant) {
        self.fps_frames += 1;

        let elapsed = now - self.fps_window_start;
        if elapsed < Duration::from_secs(1) {
            return;
        }

        let fps = self.fps_frames as f32 / elapsed.as_secs_f32();
        if let Some(window) = &self.window {
            window.set_title(&format!("{} - {fps:.0} fps", self.title));
        }

        self.fps_window_start = now;
        self.fps_frames = 0;
    }

    fn handle_key(&mut self, event: &KeyEvent) {
        let PhysicalKey::Code(code) = event.physical_key else {
            return;
        };

        match event.state {
            ElementState::Pressed => {
                if code == KeyCode::Escape {
                    self.set_mouse_captured(false);
                }
                self.held_keys.insert(code);
            }
            ElementState::Released => {
                self.held_keys.remove(&code);
            }
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let attributes = Window::default_attributes()
            .with_title(&self.title)
            .with_inner_size(LogicalSize::new(1280, 720));

        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(err) => {
                eprintln!("cannot create a window: {err}");
                event_loop.exit();
                return;
            }
        };

        match pollster::block_on(Renderer::new(window.clone(), &self.mesh)) {
            Ok(renderer) => self.renderer = Some(renderer),
            Err(err) => {
                eprintln!("cannot start the renderer: {err}");
                event_loop.exit();
                return;
            }
        }

        self.window = Some(window);
        self.last_frame = Instant::now();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(renderer) = &mut self.renderer {
                    renderer.resize(size.width, size.height);
                }
            }
            WindowEvent::Focused(false) => {
                self.held_keys.clear();
                self.set_mouse_captured(false);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => self.set_mouse_captured(true),
            WindowEvent::KeyboardInput { event, .. } => self.handle_key(&event),
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let seconds = (now - self.last_frame).as_secs_f32();
                self.last_frame = now;

                self.fly(seconds);

                if let Some(renderer) = &mut self.renderer {
                    let view_projection = self.camera.view_projection(renderer.aspect());
                    renderer.render(view_projection);
                }

                self.count_frame(now);
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        // Raw motion, unaffected by pointer acceleration or the window edge.
        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event
            && self.mouse_captured
        {
            self.camera.turn(
                dy as f32 * MOUSE_DEGREES_PER_COUNT,
                -dx as f32 * MOUSE_DEGREES_PER_COUNT,
            );
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}
