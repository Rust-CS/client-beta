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

pub(crate) const SIZE: [u32; 2] = [480, 320];
pub(crate) const CROSSHAIR_SIZE: [u32; 2] = [188, 122];

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Overlay {
    Hud([u8; 3]),
    Crosshair {
        style: CrosshairStyle,
        dynamic: bool,
    },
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

    pub fn frame(&self, crosshair: bool) -> Option<Arc<Tga>> {
        let (request, image) = self.current.as_ref()?;
        (matches!(request.overlay, Overlay::Crosshair { .. }) == crosshair)
            .then(|| image.clone())
            .flatten()
    }
}

struct Scene {
    path: PathBuf,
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
    if scene.as_ref().is_none_or(|scene| scene.path != request.map) {
        *scene = Some(Scene::load(files, &request.map)?);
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
    let overlay = match request.overlay {
        Overlay::Hud([r, g, b]) => {
            scene
                .map
                .settings
                .borrow_mut()
                .set("hud_color", &format!("{r} {g} {b}"))?;
            PreviewOverlay::Hud(&mut scene.hud)
        }
        Overlay::Crosshair { style, dynamic } => PreviewOverlay::Crosshair { style, dynamic },
    };
    scene
        .map
        .render_with_preview(&mut scene.renderer, &camera, time, Some(overlay));
    let (mut rgba, [mut width, mut height]) = scene.renderer.read_offscreen()?;
    if matches!(request.overlay, Overlay::Crosshair { .. }) {
        let [crop_width, crop_height] = CROSSHAIR_SIZE;
        let x = ((width - crop_width) / 2 * 4) as usize;
        let y = ((height - crop_height) / 2) as usize;
        rgba = rgba
            .chunks_exact(width as usize * 4)
            .skip(y)
            .take(crop_height as usize)
            .flat_map(|line| line[x..x + crop_width as usize * 4].iter().copied())
            .collect();
        [width, height] = CROSSHAIR_SIZE;
    }
    Ok(Tga {
        width,
        height,
        rgba,
    })
}

impl Scene {
    fn load(files: &GameFiles, path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let options = Options {
            check: true,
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
