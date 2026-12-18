mod animation;
mod app;
mod asset_export;
mod beams;
mod bench;
mod binds;
mod brush_entities;
mod c_parse;
mod camera;
mod decals;
mod demo_player;
mod demo_record;
mod discord_rpc;
mod dlights;
mod effects;
mod entity_tracks;
mod fastdl;
mod freetype;
mod frustum;
mod game_files;
mod gamma;
mod glyph_atlas;
mod gui_renderer;
mod gunplay;
mod hd_textures;
mod hud;
mod hud_preview;
mod hud_sprites;
mod impacts;
mod kill_feed;
mod light_styles;
mod lightmaps;
mod live;
mod live_hud;
mod localization;
mod menu;
mod menu_shell;
mod mesh;
mod net_analyzer;
mod overview;
mod particles;
mod perf;
mod player_animation;
mod player_move;
mod pvs;
mod rain;
mod rcon;
mod regions;
mod render_fx;
mod renderer;
mod rgba_texture;
mod server_browser;
mod server_commands;
mod server_icons;
mod settings;
#[cfg(target_os = "linux")]
mod single_instance;
mod sky;
mod smoke;
mod sound;
mod spectator;
mod spray;
mod sprite_renderer;
mod sprites;
mod steam;
mod studio_models;
mod studio_renderer;
mod temp_entities;
mod temp_models;
mod textures;
mod tga;
mod voice;
#[cfg(windows)]
mod wasapi_audio;
mod weapon_events;
mod weapon_menu;
mod weapons;
mod weather;
mod world_light;
mod world_trace;

use std::error::Error;
use std::path::Path;
use std::process::ExitCode;

use bsp::{Bsp, Outlines};
use glam::Vec3;
use winit::event_loop::EventLoop;

use crate::app::{App, MapState, Scene};
use crate::brush_entities::BrushEntities;
use crate::camera::Camera;
use crate::demo_player::DemoPlayer;
use crate::effects::Effects;
use crate::game_files::GameFiles;
use crate::gamma::GammaTables;
use crate::light_styles::LightStyles;
use crate::lightmaps::LightmapAtlas;
use crate::mesh::Mesh;
use crate::sky::SkyBox;
use crate::sound::Sound;
use crate::sprites::SpriteScene;
use crate::studio_models::StudioScene;
use crate::textures::Image;
use crate::weapons::Weapons;
use crate::world_light::WorldLight;
use crate::world_trace::WorldTrace;

/// Frames `--check` renders: 12 seconds of map time.
const CHECK_FRAMES: u32 = 120;

/// Eye height above the player origin when standing, the stock `view_ofs`.
const STANDING_VIEW_HEIGHT: f32 = 17.0;

fn main() -> ExitCode {
    #[cfg(target_os = "linux")]
    if std::env::args().skip(1).eq(["--register-url-handlers"]) {
        return match discord_rpc::register_launch_handler() {
            Ok(()) => {
                println!("Registered RustClient URL handlers.");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("Discord invite registration failed: {error}");
                ExitCode::FAILURE
            }
        };
    }
    let mut path = None;
    let mut connect = None;
    let mut game_dir = None;
    let mut menu = false;
    let mut hover = None;
    let mut options = Options::default();
    let mut args = std::env::args().skip(1);
    let mut bad = false;
    let mut no_vsync = false;
    let mut language = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--menu" => menu = true,
            #[cfg(target_os = "linux")]
            "--discord-launch" => {
                options.discord_launch = args
                    .next()
                    .is_some_and(|url| discord_rpc::is_launch_url(&url));
                bad |= !options.discord_launch;
            }
            #[cfg(target_os = "linux")]
            "--rustclient-url" => {
                let Some(url) = args.next() else {
                    // Desktop launchers omit the %u field when opened from the app grid.
                    menu = true;
                    continue;
                };
                if discord_rpc::is_launch_url(&url) {
                    options.discord_launch = true;
                    continue;
                }
                match discord_rpc::parse_client_url(&url) {
                    Some(Some(address)) => connect = Some(address.to_string()),
                    Some(None) => menu = true,
                    None => bad = true,
                }
            }
            "--hover" => {
                hover = args.next().and_then(|value| value.parse::<usize>().ok());
                bad |= hover.is_none();
            }
            "--connect" => {
                connect = args.next();
                bad |= connect.is_none();
            }
            "--game-dir" => {
                game_dir = args.next();
                bad |= game_dir.is_none();
            }
            "--lang" => {
                language = args.next().filter(|code| !code.starts_with("--"));
                bad |= language.is_none();
            }
            "--novsync" => no_vsync = true,
            "--window" => {
                options.window = args.next().as_deref().and_then(menu::UtilityKind::parse);
                bad |= options.window.is_none();
            }
            "--motd" => {
                options.motd = args.next();
                bad |= options.motd.is_none();
            }
            "--options-tab" => {
                options.options_tab = args.next().as_deref().and_then(menu::options_tab);
                bad |= options.options_tab.is_none();
            }
            "--size" => {
                options.size = args.next().and_then(|value| {
                    let (width, height) = value.split_once('x')?;
                    let size = [width.parse::<u32>().ok()?, height.parse().ok()?];
                    size.into_iter()
                        .all(|dimension| (1..=4096).contains(&dimension))
                        .then_some(size)
                });
                bad |= options.size.is_none();
            }
            "--ui-scale" => {
                options.ui_scale = args.next().and_then(|value| {
                    value
                        .parse::<f32>()
                        .ok()
                        .filter(|scale| (0.25..=8.0).contains(scale))
                });
                bad |= options.ui_scale.is_none();
            }
            "--dump-models" => options.dump_models = true,
            "--check" => options.check = true,
            "--fire" => options.fire = true,
            "--bench" => {
                options.bench = args
                    .next()
                    .and_then(|text| text.parse::<f32>().ok())
                    .filter(|seconds| (0.1..=3600.0).contains(seconds));
                bad |= options.bench.is_none();
            }
            "--export-textures" => {
                options.export_textures = args.next().map(Into::into);
                bad |= options.export_textures.is_none();
                // Like a check: no window, no Steam, and beside a running game.
                options.check = true;
            }
            "--shot" => {
                options.shot = args.next();
                bad |= options.shot.is_none();
            }
            "--view" => match args.next().as_deref().and_then(parse_view) {
                Some(view) => options.view = Some(view),
                None => bad = true,
            },
            "--at" => match args.next().and_then(|text| text.parse().ok()) {
                Some(seconds) => options.start = seconds,
                None => bad = true,
            },
            _ if path.is_none() && !arg.starts_with("--") => path = Some(arg),
            _ => bad = true,
        }
    }

    bad |= options.discord_launch && (path.is_some() || connect.is_some() || options.check);
    bad |= options.bench.is_some() && (!options.check || path.is_none());
    bad |= (options.window.is_some()
        || options.motd.is_some()
        || (options.size.is_some() && options.bench.is_none())
        || options.ui_scale.is_some())
        && (!options.check || path.is_some() || connect.is_some());
    if options.options_tab.is_some() {
        bad |= !options.check
            || path.is_some()
            || connect.is_some()
            || options
                .window
                .is_some_and(|window| !matches!(window, menu::UtilityKind::Options));
        options.window = Some(menu::UtilityKind::Options);
    }
    options.settings = settings::Settings::load(
        no_vsync,
        language.as_deref().or(options.check.then_some("en")),
    );
    renderer::prefer_backend(options.settings.borrow().get("vid_renderer"));
    if let Some(code) = language {
        let settings = options.settings.borrow();
        if settings.i18n.requested() != "auto"
            && settings.i18n.active_code() != settings.i18n.requested()
        {
            eprintln!("Unknown interface language: {code}");
            bad = true;
        }
    }
    #[cfg(target_os = "linux")]
    let _instance_lock = if !bad && !options.check {
        match single_instance::acquire() {
            Ok(single_instance::Acquire::Primary(lock)) => Some(lock),
            Ok(single_instance::Acquire::AlreadyRunning) => {
                // A map or demo file is for a client of its own.
                let request = match (&path, &connect) {
                    (Some(_), _) => None,
                    (None, Some(address)) => settings::resolve_address(address)
                        .ok()
                        .map(single_instance::Request::Connect),
                    (None, None) => Some(single_instance::Request::Open),
                };
                if request.is_none_or(|request| single_instance::hand_over(request).is_err()) {
                    single_instance::show_already_running();
                }
                return ExitCode::SUCCESS;
            }
            Err(error) => {
                eprintln!("Could not enforce single-instance mode: {error}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };
    if !bad && !options.check {
        let game_dir = game_dir.as_deref().map(std::path::Path::new);
        if let Err(error) = steam::initialize_for_client(game_dir) {
            eprintln!("Steam integration unavailable: {error}");
        }
    }
    let result = match (bad, path, connect) {
        (false, None, None) => run_menu(game_dir.as_deref(), hover, &options),
        (false, None, Some(address)) if !menu && hover.is_none() => {
            run_live(&address, game_dir.as_deref(), &options)
        }
        (false, Some(path), None) if !menu && hover.is_none() && game_dir.is_none() => {
            run(&path, &options)
        }
        _ => {
            eprintln!(
                "usage: rustclient [--check [--shot frame.ppm] [--at SECONDS] [--bench SECONDS [--size WIDTHxHEIGHT]]] [--export-textures DIR] [--novsync] [--lang CODE] [map.bsp | demo.dem | --menu [--hover N] [--size WIDTHxHEIGHT] [--ui-scale SCALE] [--window console|options|servers|create|loading|quit|about|players] [--options-tab multiplayer|network|controls|keyboard|mouse|audio|video|voice|game|hud|crosshair|other|language|windows] | --connect HOST[:PORT]] [--game-dir DIR]"
            );
            return ExitCode::FAILURE;
        }
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("rustclient: {err}");
            ExitCode::FAILURE
        }
    }
}

fn menu_files(game_dir: Option<&str>) -> Result<GameFiles, Box<dyn Error>> {
    let game_dir = match game_dir {
        Some(path) => path.into(),
        None => {
            steam::default_game_dir().ok_or("Could not find a Steam install; pass --game-dir")?
        }
    };
    Ok(GameFiles::for_game_dir(&game_dir))
}

fn run_menu(
    game_dir: Option<&str>,
    hover: Option<usize>,
    options: &Options,
) -> Result<(), Box<dyn Error>> {
    let files = menu_files(game_dir)?;
    if options.check {
        return menu_shell::check(files, hover, options);
    }
    let mut shell = menu_shell::Shell::new(files, hover, options, None);
    EventLoop::new()?.run_app(&mut shell)?;
    shell.finish()
}

fn run_live(
    address: &str,
    game_dir: Option<&str>,
    options: &Options,
) -> Result<(), Box<dyn Error>> {
    let files = menu_files(game_dir)?;
    let address = settings::resolve_address(address)?;
    if !options.check {
        let mut shell = menu_shell::Shell::new(files, None, options, None);
        shell.connect_on_start(address);
        EventLoop::new()?.run_app(&mut shell)?;
        return shell.finish();
    }
    let mut live = live::Live::connect(address, files.clone(), options.settings.clone())?;
    live.enable_check_purchase();
    let mut player = DemoPlayer::live();
    let path = loop {
        live.poll(&mut player, 0.0, live::Input::default())?;
        if let Some(path) = live.map() {
            break path.to_string_lossy().into_owned();
        }
        std::thread::sleep(std::time::Duration::from_millis(4));
    };
    run_map(&path, files, Some(player), Some(live), options)
}

#[derive(Default)]
struct Options {
    settings: settings::Client,
    discord_launch: bool,
    window: Option<menu::UtilityKind>,
    options_tab: Option<usize>,
    /// `--check --menu` shows this file as a message of the day.
    motd: Option<String>,
    /// The frame of `--check --menu` and of `--bench`.
    size: Option<[u32; 2]>,
    ui_scale: Option<f32>,
    /// Print the placed studio models with their pose and light, then quit.
    dump_models: bool,
    /// Render frames without a window, then quit.
    check: bool,
    /// Where `--check` saves its last frame.
    shot: Option<String>,
    /// The camera instead of the spawn point.
    view: Option<Camera>,
    /// Map or demo time to start at.
    start: f32,
    /// `--check` on a map holds the trigger down.
    fire: bool,
    /// `--check` plays this many seconds in real time and reports timings.
    bench: Option<f32>,
    /// Write the map's textures here for upscaling, then quit.
    export_textures: Option<std::path::PathBuf>,
}

/// `"x y z pitch yaw"`.
fn parse_view(text: &str) -> Option<Camera> {
    let values: Vec<f32> = text
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    let [x, y, z, pitch, yaw] = values[..] else {
        return None;
    };

    Some(Camera {
        origin: Vec3::new(x, y, z),
        pitch,
        yaw,
        roll: 0.0,
    })
}

fn run(path: &str, options: &Options) -> Result<(), Box<dyn Error>> {
    if let Some(directory) = &options.export_textures
        && !path.to_ascii_lowercase().ends_with(".bsp")
    {
        let written = asset_export::export(Path::new(path), directory)?;
        println!("exported {written} textures to {}", directory.display());
        return Ok(());
    }
    if !path.to_ascii_lowercase().ends_with(".dem") {
        return run_map(
            path,
            GameFiles::for_map(Path::new(path)),
            None,
            None,
            options,
        );
    }

    let opened = DemoPlayer::open(&std::fs::read(path)?)?;
    // Demos are recorded into the game directory.
    let game_dir = Path::new(path).parent().unwrap_or(Path::new("."));
    let files = GameFiles::for_game_dir(game_dir);
    let map_path = files
        .find(&format!("maps/{}.bsp", opened.map))
        .ok_or_else(|| format!("map {} not found in {}", opened.map, game_dir.display()))?;
    println!(
        "demo: {} on {} ({}), {:.1} s",
        path,
        opened.map,
        opened.game_dir,
        opened.player.duration()
    );

    run_map(
        &map_path.to_string_lossy(),
        files,
        Some(opened.player),
        None,
        options,
    )
}

fn run_map(
    path: &str,
    files: GameFiles,
    demo: Option<DemoPlayer>,
    live: Option<live::Live>,
    options: &Options,
) -> Result<(), Box<dyn Error>> {
    let Some(loaded) = load_map(path, &files, demo, live, options)? else {
        return Ok(());
    };
    if let Some(seconds) = options.bench {
        return bench::run(
            loaded.scene,
            loaded.map,
            loaded.camera,
            &files,
            &bench::Options {
                size: options.size.unwrap_or(app::CHECK_SIZE),
                start: options.start,
                seconds,
                shot: options.shot.as_deref(),
            },
        );
    }
    if options.check {
        return app::check(
            loaded.scene,
            loaded.map,
            loaded.camera,
            options.start,
            CHECK_FRAMES,
            options.shot.as_deref(),
            options.fire,
        );
    }
    let mut shell = menu_shell::Shell::new(files, None, options, Some(loaded.app(options)));
    EventLoop::new()?.run_app(&mut shell)?;
    shell.finish()
}

struct LoadedMap {
    title: String,
    scene: Scene,
    map: MapState,
    camera: Camera,
}

impl LoadedMap {
    fn app(self, options: &Options) -> App {
        App::new(self.title, self.scene, self.map, self.camera, options.start)
    }
}

fn load_map(
    path: &str,
    files: &GameFiles,
    demo: Option<DemoPlayer>,
    live: Option<live::Live>,
    options: &Options,
) -> Result<Option<LoadedMap>, Box<dyn Error>> {
    let data = std::fs::read(path)?;
    let map = Bsp::parse(&data)?;
    if let Some(directory) = &options.export_textures {
        let written = textures::export(&map, files, directory)?;
        println!("exported {written} textures to {}", directory.display());
        return Ok(None);
    }
    let hd_scale = match options.settings.borrow().get("gl_hd_textures") {
        "2" => 2,
        "4" => 4,
        _ => 1,
    };
    hd_textures::set_scale(hd_scale);
    let (gamma, hd_models, custom_addons) = {
        let settings = options.settings.borrow();
        (
            GammaTables::adjusted(settings.number("gamma"), settings.number("brightness")),
            settings.get("cl_hdmodels") == "1",
            settings.get("cl_allowdownload") == "1",
        )
    };
    let files = &files.with_content_flags(hd_models, custom_addons);
    let entity_list = bsp::parse_entities(&map.entities_text());
    let light_styles = LightStyles::for_map(&entity_list);
    // A demo's server places the entities; the map's own are left out.
    let spawned_entities: &[bsp::Entity] = if demo.is_some() { &[] } else { &entity_list };
    let entities = match demo {
        Some(_) => BrushEntities::for_network(&entity_list, &map.models()?),
        None => BrushEntities::spawn(&entity_list, &map.models()?),
    };
    let tex_infos = map.tex_infos()?;
    let camera = match &options.view {
        Some(view) => Camera { ..*view },
        None => spawn_camera(&map),
    };

    let (
        (images, outlines, lightmaps, mesh),
        sky,
        world_light,
        mut studio,
        sprites,
        effects,
        weapons,
        demo,
    ) = std::thread::scope(|scope| -> Result<_, Box<dyn Error>> {
        let map_ref = &map;
        let entities_ref = &entities;
        let tex_infos_ref = &tex_infos;
        let gamma_tex = &gamma.texture;

        let geometry_task = scope.spawn(move || -> Result<_, String> {
            let images =
                textures::load(map_ref, files, gamma_tex, hd_scale).map_err(|e| e.to_string())?;
            let mut parts = vec![Outlines::world(map_ref).map_err(|e| e.to_string())?];
            for entity in &entities_ref.list {
                parts.push(
                    entity_outlines(map_ref, entity, tex_infos_ref, &images)
                        .map_err(|e| e.to_string())?,
                );
            }
            let (outlines, part_faces) = mesh::concat(parts);
            let lightmaps = LightmapAtlas::build(map_ref, &outlines, tex_infos_ref)
                .map_err(|e| e.to_string())?;
            let mesh = Mesh::build(&outlines, &part_faces, tex_infos_ref, &images, &lightmaps)
                .map_err(|e| e.to_string())?;
            Ok((images, outlines, lightmaps, mesh))
        });

        let sky_task = scope.spawn(move || SkyBox::load(map_ref, files));

        let world_light = WorldLight::build(&map, &entity_list)?;
        let mut studio = StudioScene::spawn(spawned_entities, files, &world_light);
        let mut sprites = SpriteScene::spawn(spawned_entities, files);
        let mut demo = demo;
        if let Some(demo) = &mut demo {
            demo.load_models(files, &entities, &mut studio, &mut sprites);
        }
        let mut effects = Effects::load(files, &mut studio, &mut sprites);
        effects.decals.bind_map(&map)?;
        {
            let settings = options.settings.borrow();
            effects.decals.ensure_spray(
                files,
                &mut sprites,
                &settings.get("cl_logofile"),
                &settings.get("cl_logocolor"),
            );
        }
        if !options.check {
            let mut sound =
                Sound::start(files.clone(), options.settings.borrow().get("audio_output"));
            if demo.is_none() && live.is_none() {
                sound.start_map_ambience(&entity_list);
            }
            effects.sound = Some(sound);
        }
        let weapons = demo.is_none().then(|| Weapons::load(files, &mut studio));

        let geometry = geometry_task
            .join()
            .map_err(|_| "map geometry loader panicked")??;
        let (_, outlines, lightmaps, _) = &geometry;
        effects.decals.bind_light(outlines, lightmaps);
        let sky = sky_task.join().map_err(|_| "skybox loader panicked")?;
        Ok((
            geometry,
            sky,
            world_light,
            studio,
            sprites,
            effects,
            weapons,
            demo,
        ))
    })?;
    println!(
        "sprites: {} entities, {} models",
        sprites.entities.len(),
        sprites.models.len()
    );

    println!(
        "{path}: {} faces, {} triangles, {} textures, {} brush entities, lightmaps {}x{}",
        outlines.faces.len(),
        mesh.indices.len() / 3,
        images.len(),
        entities.list.len(),
        lightmaps.width,
        lightmaps.height
    );
    println!(
        "studio models: {} entities, {} models",
        studio.entities.len(),
        studio.models.len()
    );
    if options.dump_models {
        studio.dump(&world_light, &light_styles.values(0.0));
        return Ok(None);
    }
    if let Some(sky) = &sky {
        println!("sky: {} ({}x{})", sky.name, sky.size, sky.size);
    }

    let map_name = Path::new(path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let scene = Scene {
        mesh,
        images,
        lightmaps,
        sky,
        gamma,
    };
    let map_state = MapState {
        settings: options.settings.clone(),
        light_styles,
        entities,
        studio,
        sprites,
        world_light,
        world_trace: WorldTrace::build(&map)?,
        pvs: crate::pvs::Pvs::build(&map)?,
        effects,
        weapons,
        view_model: None,
        view_motion: Default::default(),
        demo,
        live,
        demo_hud: None,
        live_player: Default::default(),
    };
    Ok(Some(LoadedMap {
        title: format!("RustClient - {map_name}"),
        scene,
        map: map_state,
        camera,
    }))
}

/// The faces of an entity's model the engine draws. Of its liquid faces
/// only those of the top surface count: horizontal, and above the bottom
/// of the model as placed.
fn entity_outlines(
    map: &Bsp,
    entity: &brush_entities::BrushEntity,
    tex_infos: &[bsp::TexInfo],
    images: &[Image],
) -> Result<Outlines, bsp::BspError> {
    const PLANE_Z: i32 = 2;

    let mut outlines = Outlines::model(map, entity.model)?;
    let faces = map.faces()?;
    let planes = map.planes()?;
    let bottom = entity.origin.z + map.models()?[entity.model].mins[2];

    outlines.faces.retain(|span| {
        let texture = tex_infos[usize::from(span.tex_info)].texture as usize;
        if !images.get(texture).is_some_and(Image::is_water) {
            return true;
        }

        let plane = &planes[usize::from(faces[span.face as usize].plane)];
        plane.kind == PLANE_Z && bottom < plane.distance
    });

    Ok(outlines)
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
            roll: 0.0,
        };
    };

    camera_at_spawn(spawn)
}

fn camera_at_spawn(spawn: &bsp::Entity) -> Camera {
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
        roll: 0.0,
    }
}
