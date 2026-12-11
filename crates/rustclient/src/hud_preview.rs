use std::{
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
};

use crate::{
    GameFiles, LoadedMap, Options,
    app::{MapState, PreviewOverlay},
    camera::Camera,
    camera_at_spawn,
    hud::CrosshairStyle,
    live_hud::LiveHud,
    renderer::{Output, Renderer},
    tga::Tga,
    weapons::{Shooter, WeaponInput},
};

/// Offscreen frame is twice the old 480×320 so the preview stays sharp when shown large.
const SCALE: u32 = 2;
pub(crate) const SIZE: [u32; 2] = [480 * SCALE, 320 * SCALE];

/// Everything the shared preview shows: the HUD look, the crosshair and the video look together.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Overlay {
    pub color: [u8; 3],
    pub opacity: u8,
    pub scale: u8,
    /// Scaled to the frame in `render`, so the crosshair keeps its proportions.
    pub crosshair: CrosshairStyle,
    pub dynamic: bool,
    pub gamma: f32,
    pub brightness: f32,
    pub texture_filter: bool,
}

#[derive(Clone, PartialEq)]
pub(crate) struct Request {
    pub map: PathBuf,
    pub position: usize,
    pub overlay: Overlay,
}

type Frame = Option<Arc<Tga>>;

pub(crate) struct Preview {
    requests: mpsc::Sender<Request>,
    frames: mpsc::Receiver<Frame>,
    pending: Option<Request>,
    current: Option<(Request, Frame)>,
}

impl Preview {
    pub fn new(files: GameFiles) -> Self {
        let (requests, incoming) = mpsc::channel::<Request>();
        let (outgoing, frames) = mpsc::channel();
        std::thread::spawn(move || {
            let mut scene = None;
            while let Ok(request) = incoming.recv() {
                let frame = match render(&files, &mut scene, &request) {
                    Ok(image) => Some(Arc::new(image)),
                    Err(error) => {
                        eprintln!("HUD preview: {}: {error}", request.map.display());
                        None
                    }
                };
                if outgoing.send(frame).is_err() {
                    break;
                }
            }
        });
        Self {
            requests,
            frames,
            pending: None,
            current: None,
        }
    }

    pub fn update(&mut self, request: Request) {
        if let Some(pending) = &self.pending {
            let frame = match self.frames.try_recv() {
                Ok(frame) => frame,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => None,
            };
            self.current = Some((pending.clone(), frame));
            self.pending = None;
        }
        if self
            .current
            .as_ref()
            .is_none_or(|(previous, _)| *previous != request)
        {
            if self.requests.send(request.clone()).is_ok() {
                self.pending = Some(request);
            } else {
                self.current = Some((request, None));
            }
        }
    }

    pub fn loading(&self) -> bool {
        self.pending.is_some()
    }

    pub fn frame(&self) -> Option<Arc<Tga>> {
        let (_, image) = self.current.as_ref()?;
        image.clone()
    }

    pub fn lighting(&self) -> Option<(f32, f32)> {
        self.pending
            .as_ref()
            .or_else(|| self.current.as_ref().map(|(request, _)| request))
            .map(|request| (request.overlay.gamma, request.overlay.brightness))
    }
}

struct Scene {
    path: PathBuf,
    /// Brightness and gamma are baked into the textures, so a change reloads the map.
    lighting: (f32, f32),
    map: MapState,
    renderer: Renderer,
    positions: [Camera; 3],
    hud: LiveHud,
}

fn render(
    files: &GameFiles,
    scene: &mut Option<Scene>,
    request: &Request,
) -> Result<Tga, Box<dyn std::error::Error>> {
    let lighting = (request.overlay.gamma, request.overlay.brightness);
    if scene
        .as_ref()
        .is_none_or(|scene| scene.path != request.map || scene.lighting != lighting)
    {
        *scene = Some(Scene::load(files, &request.map, lighting)?);
    }
    let scene = scene.as_mut().unwrap();
    let mut camera = Camera {
        ..scene.positions[request.position.min(2)]
    };
    let shooter = Shooter {
        origin: camera.origin - glam::Vec3::Z * crate::player_move::VIEW_HEIGHT,
        angles: glam::Vec3::new(camera.pitch, camera.yaw, 0.0),
        velocity: glam::Vec3::ZERO,
        ducking: false,
        on_ground: true,
    };
    scene
        .map
        .update_weapons(1.0, 0.0, WeaponInput::default(), &shooter, camera.origin);
    let time = scene.map.update(1.0, &mut camera);
    let overlay = {
        let [r, g, b] = request.overlay.color;
        let mut settings = scene.map.settings.borrow_mut();
        settings.set("hud_color", &format!("{r} {g} {b}"))?;
        settings.set("hud_opacity", &request.overlay.opacity.to_string())?;
        settings.set("hud_scale", &request.overlay.scale.to_string())?;
        settings.set(
            "gl_texture_filter",
            if request.overlay.texture_filter {
                "1"
            } else {
                "0"
            },
        )?;
        settings.set("gamma", &request.overlay.gamma.to_string())?;
        settings.set("brightness", &request.overlay.brightness.to_string())?;
        drop(settings);
        let style = request.overlay.crosshair;
        PreviewOverlay {
            hud: &mut scene.hud,
            // Crosshair pixels follow `style.scale`, so doubling it keeps the same proportions.
            crosshair: CrosshairStyle {
                scale: style.scale * SCALE as f32,
                ..style
            },
            dynamic: request.overlay.dynamic,
        }
    };
    scene
        .map
        .render_with_preview(&mut scene.renderer, &camera, time, Some(overlay));
    let (rgba, [width, height]) = scene.renderer.read_offscreen()?;
    Ok(Tga {
        width,
        height,
        rgba,
    })
}

impl Scene {
    fn load(
        files: &GameFiles,
        path: &Path,
        lighting: (f32, f32),
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let mut settings = crate::settings::Settings::default();
        settings.set("gamma", &lighting.0.to_string())?;
        settings.set("brightness", &lighting.1.to_string())?;
        let options = Options {
            check: true,
            settings: std::rc::Rc::new(std::cell::RefCell::new(settings)),
            ..Options::default()
        };
        let LoadedMap {
            scene,
            mut map,
            camera,
            ..
        } = crate::load_map(
            path.to_str().ok_or("Invalid map path")?,
            files,
            None,
            None,
            &options,
        )?
        .ok_or("Could not load map")?;
        let mut renderer = pollster::block_on(Renderer::new(
            Output::Offscreen {
                width: SIZE[0],
                height: SIZE[1],
            },
            &scene,
            &map,
        ))?;

        let mut samples = Vec::new();
        let bytes = std::fs::read(path)?;
        let bsp = bsp::Bsp::parse(&bytes)?;
        let entities = bsp::parse_entities(&bsp.entities_text());
        let spawns: Vec<_> = entities
            .iter()
            .filter(|entity| {
                matches!(
                    entity.class_name(),
                    Some("info_player_start" | "info_player_deathmatch")
                )
            })
            .collect();
        let stride = spawns.len().div_ceil(10).max(1);
        for spawn in spawns.into_iter().step_by(stride) {
            if spawn.origin().is_none() {
                continue;
            }
            let mut camera = camera_at_spawn(spawn);
            if map.world_trace.point_contents(camera.origin) == bsp::contents::SOLID {
                continue;
            }
            let time = map.update(0.0, &mut camera);
            map.render(&mut renderer, &camera, time);
            let (pixels, _) = renderer.read_offscreen()?;
            samples.push((brightness(&pixels), camera));
        }
        samples.sort_by_key(|sample| sample.0);
        let dark = samples
            .first()
            .map_or_else(|| Camera { ..camera }, |sample| Camera { ..sample.1 });
        let bright = samples
            .last()
            .map_or_else(|| Camera { ..camera }, |sample| Camera { ..sample.1 });
        let normal = samples
            .get(samples.len() / 2)
            .map_or_else(|| Camera { ..camera }, |sample| Camera { ..sample.1 });
        Ok(Self {
            path: path.to_owned(),
            lighting,
            map,
            renderer,
            positions: [normal, bright, dark],
            hud: LiveHud::preview(files),
        })
    }
}

fn brightness(pixels: &[u8]) -> u64 {
    pixels
        .chunks_exact(4)
        .step_by(4)
        .map(|rgba| 54 * u64::from(rgba[0]) + 183 * u64::from(rgba[1]) + 19 * u64::from(rgba[2]))
        .sum()
}
