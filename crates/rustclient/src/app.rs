use std::collections::HashSet;
use std::error::Error;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::Vec3;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::brush_entities::BrushEntities;
use crate::camera::Camera;
use crate::demo_player::DemoPlayer;
use crate::gamma::GammaTables;
use crate::light_styles::LightStyles;
use crate::lightmaps::LightmapAtlas;
use crate::mesh::Mesh;
use crate::player_move::{MoveInput, MoveVars, Player, Solids};
use crate::renderer::{FrameInput, Output, Renderer, Translucent};
use crate::sky::SkyBox;
use crate::sprites::{SpriteScene, View};
use crate::studio_models::StudioScene;
use crate::textures::Image;
use crate::world_light::WorldLight;
use crate::world_trace::WorldTrace;

/// Degrees per mouse count: the stock `m_yaw`/`m_pitch` of 0.022 times a
/// `sensitivity` of 3.
const MOUSE_DEGREES_PER_COUNT: f32 = 0.066;
/// Units per second, the stock `sv_maxspeed`.
const FLY_SPEED: f32 = 320.0;
const FAST_MULTIPLIER: f32 = 3.0;

/// What the renderer uploads once the window exists. Dropped after the
/// upload, so the CPU copies do not stay in memory.
pub struct Scene {
    pub mesh: Mesh,
    pub images: Vec<Image>,
    pub lightmaps: LightmapAtlas,
    pub sky: Option<SkyBox>,
    pub gamma: GammaTables,
}

/// What the map holds besides its static geometry.
pub struct MapState {
    pub light_styles: LightStyles,
    pub entities: BrushEntities,
    pub studio: StudioScene,
    pub sprites: SpriteScene,
    pub world_light: WorldLight,
    pub world_trace: WorldTrace,
    /// The demo playing, which places the entities and the camera.
    pub demo: Option<DemoPlayer>,
}

impl MapState {
    /// The world and the solid brush entities, for movement.
    pub fn solids(&self) -> Solids<'_> {
        Solids {
            world: &self.world_trace,
            brushes: self
                .entities
                .list
                .iter()
                // Traces do not turn models, so turned ones are left out.
                .filter(|entity| entity.solid && !entity.hidden && entity.angles == Vec3::ZERO)
                .map(|entity| (entity.model, entity.origin))
                .collect(),
        }
    }

    /// Moves time on to `seconds` since the map started. A demo playing
    /// reads its messages up to then and takes over the camera. Returns
    /// the time to draw at: a demo's entities animate on the server clock.
    pub fn update(&mut self, seconds: f32, camera: &mut Camera) -> f32 {
        let Some(demo) = &mut self.demo else {
            return seconds;
        };

        demo.advance(seconds);
        for (style, pattern) in demo.take_light_styles() {
            self.light_styles.set(usize::from(style), &pattern);
        }
        let time = demo.client_time(seconds);
        demo.place_entities(
            time,
            &self.world_trace,
            &mut self.entities,
            &mut self.studio,
            &mut self.sprites,
        );
        if let Some(view) = demo.camera(seconds) {
            *camera = view;
        }
        time
    }

    /// Draws the map as `camera` sees it at `seconds` since the map started.
    pub fn render(&mut self, renderer: &mut Renderer, camera: &Camera, seconds: f32) {
        let eye = camera.origin;
        let forward = camera.forward();
        let right = camera.right();
        let view = View {
            eye,
            forward,
            right,
            up: right.cross(forward),
            view_projection: camera.view_projection(renderer.aspect()),
        };

        let visible = self.entities.visible(seconds, eye, forward);
        let light_styles = self.light_styles.values(seconds);
        let (studio, attachments) = self.studio.draws(seconds, &self.world_light, &light_styles);
        let mut sprites = self.sprites.draws(seconds, &view, &self.world_light);
        // Beams draw added, so they sort with the translucent sprites.
        if let Some(demo) = &mut self.demo {
            sprites.extend(demo.beam_draws(seconds, &view, &self.sprites, &attachments));
        }

        // Both lists come sorted; one stable sort of the two merges them.
        let mut translucent: Vec<_> = visible
            .iter()
            .enumerate()
            .filter_map(|(index, visible)| Some((visible.sort?, Translucent::Brush(index))))
            .chain(
                sprites
                    .iter()
                    .enumerate()
                    .filter_map(|(index, sprite)| Some((sprite.sort?, Translucent::Sprite(index)))),
            )
            .collect();
        translucent.sort_by(|(a, _), (b, _)| a.draw_order(b));
        let translucent: Vec<Translucent> = translucent.into_iter().map(|(_, item)| item).collect();

        renderer.render(&FrameInput {
            view_projection: view.view_projection,
            eye,
            seconds,
            light_styles,
            entities: &self.entities.list,
            visible: &visible,
            studio: &studio,
            sprites: &sprites,
            translucent: &translucent,
        });
    }
}

/// Map time between the frames of an offscreen check: enough to step
/// through light styles and texture animations.
const CHECK_FRAME_STEP: f32 = 0.1;
const CHECK_SIZE: [u32; 2] = [1280, 720];

/// Renders `frames` frames from the spawn point into a texture, without a
/// window, and waits for the GPU. A wgpu validation error aborts the
/// process.
pub fn check(
    scene: Scene,
    mut map: MapState,
    mut camera: Camera,
    start: f32,
    frames: u32,
    shot: Option<&str>,
) -> Result<(), Box<dyn Error>> {
    let mut renderer = pollster::block_on(Renderer::new(
        Output::Offscreen {
            width: CHECK_SIZE[0],
            height: CHECK_SIZE[1],
        },
        &scene,
        &map,
    ))?;
    drop(scene);

    for frame in 0..frames {
        let seconds = map.update(start + frame as f32 * CHECK_FRAME_STEP, &mut camera);
        map.render(&mut renderer, &camera, seconds);
    }
    renderer.finish()?;
    println!("rendered {frames} frames offscreen");

    if let Some(path) = shot {
        let (pixels, [width, height]) = renderer.read_offscreen()?;
        let mut ppm = format!("P6\n{width} {height}\n255\n").into_bytes();
        ppm.extend(
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|&[r, g, b, _]| [r, g, b]),
        );
        std::fs::write(path, ppm)?;
        println!("saved the last frame to {path}");
    }
    Ok(())
}

pub struct App {
    title: String,
    scene: Option<Scene>,
    map: MapState,
    camera: Camera,
    vsync: bool,
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    held_keys: HashSet<KeyCode>,
    mouse_captured: bool,
    last_frame: Instant,
    /// When the map was shown, the zero of light style animation.
    map_start: Instant,
    /// Map time at `map_start`.
    start_seconds: f32,
    fps_window_start: Instant,
    fps_frames: u32,
    /// The player walking the map; none while a demo plays.
    player: Option<Player>,
    /// Flies through walls instead of walking.
    noclip: bool,
    move_vars: MoveVars,
}

impl App {
    pub fn new(
        title: String,
        scene: Scene,
        map: MapState,
        camera: Camera,
        start_seconds: f32,
        vsync: bool,
    ) -> Self {
        let now = Instant::now();
        let player = map.demo.is_none().then(|| {
            let feet = camera.origin - Vec3::Z * (crate::player_move::VIEW_HEIGHT + 36.0);
            Player::standing_at(feet)
        });

        App {
            title,
            scene: Some(scene),
            map,
            camera,
            vsync,
            window: None,
            renderer: None,
            held_keys: HashSet::new(),
            mouse_captured: false,
            last_frame: now,
            map_start: now,
            start_seconds,
            fps_window_start: now,
            fps_frames: 0,
            player,
            noclip: false,
            move_vars: MoveVars::default(),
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

    /// Walks the player with the keys held, or flies in noclip.
    fn move_player(&mut self, seconds: f32) {
        let held = |key| self.held_keys.contains(&key);
        let axis = |positive, negative| {
            f32::from(u8::from(held(positive))) - f32::from(u8::from(held(negative)))
        };
        let input = MoveInput {
            forward: axis(KeyCode::KeyW, KeyCode::KeyS),
            side: axis(KeyCode::KeyD, KeyCode::KeyA),
            jump: held(KeyCode::Space),
            duck: held(KeyCode::ControlLeft),
            walk: held(KeyCode::ShiftLeft),
        };
        match &mut self.player {
            Some(player) if !self.noclip => {
                let solids = self.map.solids();
                player.advance(&solids, &self.move_vars, self.camera.yaw, input, seconds);
                self.camera.origin = player.eyes();
            }
            _ => self.fly(seconds),
        }
    }

    fn toggle_noclip(&mut self) {
        let Some(player) = &mut self.player else {
            return;
        };
        self.noclip = !self.noclip;
        if !self.noclip {
            let feet = self.camera.origin - Vec3::Z * (player.view_height + 36.0);
            let max_speed = player.max_speed;
            *player = Player::standing_at(feet);
            player.max_speed = max_speed;
        }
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
        let frame_ms = 1000.0 / fps;
        if let Some(window) = &self.window {
            window.set_title(&format!("{} - {fps:.0} fps, {frame_ms:.2} ms", self.title));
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
                if code == KeyCode::KeyV && !event.repeat {
                    self.toggle_noclip();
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

        let Some(scene) = self.scene.take() else {
            return;
        };

        let renderer = Renderer::new(
            Output::Window {
                window: window.clone(),
                vsync: self.vsync,
            },
            &scene,
            &self.map,
        );
        match pollster::block_on(renderer) {
            Ok(renderer) => self.renderer = Some(renderer),
            Err(err) => {
                eprintln!("cannot start the renderer: {err}");
                event_loop.exit();
                return;
            }
        }

        self.window = Some(window);
        self.last_frame = Instant::now();
        self.map_start = self.last_frame;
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

                self.move_player(seconds);

                if let Some(renderer) = &mut self.renderer {
                    let map_seconds = self.start_seconds + (now - self.map_start).as_secs_f32();
                    let seconds = self.map.update(map_seconds, &mut self.camera);
                    self.map.render(renderer, &self.camera, seconds);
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
