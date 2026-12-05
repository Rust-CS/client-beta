mod app;
mod camera;
mod mesh;
mod renderer;

use std::error::Error;
use std::path::Path;
use std::process::ExitCode;

use bsp::{Bsp, Outlines};
use glam::Vec3;
use winit::event_loop::EventLoop;

use crate::app::App;
use crate::camera::Camera;
use crate::mesh::Mesh;

/// Eye height above the player origin when standing, the stock `view_ofs`.
const STANDING_VIEW_HEIGHT: f32 = 17.0;

fn main() -> ExitCode {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: rustclient <map.bsp>");
        return ExitCode::FAILURE;
    };

    match run(&path) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{path}: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run(path: &str) -> Result<(), Box<dyn Error>> {
    let data = std::fs::read(path)?;
    let map = Bsp::parse(&data)?;
    let outlines = Outlines::build(&map)?;
    let mesh = Mesh::from_outlines(&outlines);
    let camera = spawn_camera(&map);

    println!(
        "{path}: {} faces, {} triangles",
        outlines.faces.len(),
        mesh.indices.len() / 3
    );

    let map_name = Path::new(path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut app = App::new(format!("RustClient - {map_name}"), mesh, camera);

    EventLoop::new()?.run_app(&mut app)?;

    Ok(())
}

/// Places the camera at the eyes of the first spawn point, or at the world
/// origin on a map without one.
fn spawn_camera(map: &Bsp) -> Camera {
    let entities = bsp::parse_entities(&map.entities_text());
    let spawn = entities.iter().find(|entity| {
        matches!(
            entity.class_name(),
            Some("info_player_start" | "info_player_deathmatch")
        )
    });

    let Some(spawn) = spawn else {
        return Camera {
            origin: Vec3::ZERO,
            pitch: 0.0,
            yaw: 0.0,
        };
    };

    let origin = Vec3::from_array(spawn.origin().unwrap_or_default());
    let yaw = spawn
        .get("angles")
        .and_then(|angles| angles.split_whitespace().nth(1)?.parse().ok())
        .or_else(|| spawn.get("angle")?.parse().ok())
        .unwrap_or(0.0);

    Camera {
        origin: origin + Vec3::Z * STANDING_VIEW_HEIGHT,
        pitch: 0.0,
        yaw,
    }
}
