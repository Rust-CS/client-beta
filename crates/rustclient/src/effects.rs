//! The client's own effects, whoever caused them: what guns leave behind
//! when a demo's players or the local player fire.

use glam::Vec3;
use protocol::temp_entity::{TempEntity, kind};
use std::collections::HashMap;
use studio::Sequence;
use studio::pose::AnimationState;

use crate::brush_entities::BrushEntities;
use crate::decals::Decals;
use crate::dlights::Dlights;
use crate::game_files::GameFiles;
use crate::impacts::{Impacts, Material, Materials, WALL_PUFFS};
use crate::particles::{ParticleVertex, Particles};
use crate::rain::Rain;
use crate::render_fx::FxRandom;
use crate::render_fx::{Render, RenderMode};
use crate::sound::{ATTENUATION_NORMAL, Sound, channel};
use crate::sprites::SpriteEntity;
use crate::sprites::SpriteScene;
use crate::studio_models::Attachments;
use crate::studio_models::StudioScene;
use crate::temp_entities::{Palette, read_palette};
use crate::temp_models::{BOUNCE_SHELL, BOUNCE_SHOTSHELL, Shatter, TempModels};
use crate::weapon_events::{EventArgs, PlayerBox, ShellModel};
use crate::weather::Cover;
use crate::world_trace::WorldTrace;

/// `TE_EXPLFLAG_NODLIGHTS`.
const EXPLOSION_NO_DLIGHTS: i32 = 1 << 1;

pub struct Effects {
    temp_models: TempModels,
    pub dlights: Dlights,
    pub decals: Decals,
    impacts: Impacts,
    materials: Materials,
    /// The loaded wall puff sprites.
    wall_puffs: Vec<usize>,
    /// The grenade's clouds, their sprite and that of its later puffs.
    grenade_smoke: crate::smoke::Smoke,
    new_round: bool,
    cloud: Option<usize>,
    smoke_puffs: Vec<usize>,
    /// The loaded `sprites/richo1.spr`.
    pub ricochet: Option<usize>,
    /// The loaded shell models, in `ShellModel::ALL` order.
    shells: [Option<usize>; 3],
    /// The loaded `sprites/muzzleflash1..3.spr`.
    muzzle_flashes: [Option<usize>; 3],
    /// When studio events were last looked for.
    events_at: Option<f32>,
    /// The start of each entity's animation whose events were played from.
    seen_starts: HashMap<usize, u32>,
    /// What the weather does not fall through.
    cover: Cover,
    particles: Particles,
    rain: Rain,
    palette: Palette,
    /// Where the view was last drawn from.
    eye: Vec3,
    /// Silent until a window opens one.
    pub sound: Option<Sound>,
    random: FxRandom,
    /// Gameplay-opaque smoke clouds: (origin, radius, die_time).
    smoke: Vec<(Vec3, f32, f32)>,
    /// Entity numbers whose muzzle flashes are suppressed until this time
    /// (silenced USP / M4A1).
    silenced_muzzle: Vec<(usize, f32)>,
    view_silenced_until: f32,
    left_step: bool,
}

/// The firing sounds of a gun's event script, one picked at random.
fn fire_sounds(script: &str, silenced: bool) -> &'static [&'static str] {
    match script.trim_start_matches("events/").trim_end_matches(".sc") {
        "ak47" => &["weapons/ak47-1.wav", "weapons/ak47-2.wav"],
        "m4a1" if silenced => &["weapons/m4a1-1.wav"],
        "m4a1" => &["weapons/m4a1_unsil-1.wav", "weapons/m4a1_unsil-2.wav"],
        "sg552" => &["weapons/sg552-1.wav", "weapons/sg552-2.wav"],
        "galil" => &["weapons/galil-1.wav", "weapons/galil-2.wav"],
        "aug" => &["weapons/aug-1.wav"],
        "famas" => &["weapons/famas-1.wav", "weapons/famas-2.wav"],
        "m249" => &["weapons/m249-1.wav", "weapons/m249-2.wav"],
        "g3sg1" => &["weapons/g3sg1-1.wav"],
        "sg550" => &["weapons/sg550-1.wav"],
        "awp" => &["weapons/awp1.wav"],
        "scout" => &["weapons/scout_fire-1.wav"],
        "deagle" => &["weapons/deagle-1.wav", "weapons/deagle-2.wav"],
        "usp" if silenced => &["weapons/usp1.wav", "weapons/usp2.wav"],
        "usp" => &["weapons/usp_unsil-1.wav"],
        "glock18" => &["weapons/glock18-1.wav", "weapons/glock18-2.wav"],
        "p228" => &["weapons/p228-1.wav"],
        "fiveseven" => &["weapons/fiveseven-1.wav"],
        "elite_left" | "elite_right" => &["weapons/elite_fire.wav"],
        "mac10" => &["weapons/mac10-1.wav"],
        "tmp" => &["weapons/tmp-1.wav", "weapons/tmp-2.wav"],
        "mp5n" => &["weapons/mp5-1.wav", "weapons/mp5-2.wav"],
        "ump45" => &["weapons/ump45-1.wav"],
        "p90" => &["weapons/p90-1.wav"],
        "m3" => &["weapons/m3-1.wav"],
        "xm1014" => &["weapons/xm1014-1.wav"],
        _ => &[],
    }
}

/// Empty-chamber click for a gun that still has a magazine.
pub fn dryfire_sound(script: &str) -> Option<&'static str> {
    match script.trim_start_matches("events/").trim_end_matches(".sc") {
        "usp" | "glock18" | "p228" | "fiveseven" | "deagle" | "elite_left" | "elite_right" => {
            Some("weapons/dryfire_pistol.wav")
        }
        _ => Some("weapons/dryfire_rifle.wav"),
    }
}

/// Knife swing sounds from the installed game.
pub fn knife_slash_sounds() -> &'static [&'static str] {
    &["weapons/knife_slash1.wav", "weapons/knife_slash2.wav"]
}

pub fn knife_deploy_sound() -> &'static str {
    "weapons/knife_deploy1.wav"
}

pub fn knife_stab_sound() -> &'static str {
    "weapons/knife_stab.wav"
}

pub fn knife_hitwall_sound() -> &'static str {
    "weapons/knife_hitwall1.wav"
}

/// The footstep sounds of a material.
fn step_sounds(material: Material) -> &'static [&'static str] {
    match material {
        Material::Metal => &[
            "player/pl_metal1.wav",
            "player/pl_metal2.wav",
            "player/pl_metal3.wav",
            "player/pl_metal4.wav",
        ],
        Material::Dirt => &[
            "player/pl_dirt1.wav",
            "player/pl_dirt2.wav",
            "player/pl_dirt3.wav",
            "player/pl_dirt4.wav",
        ],
        Material::Vent => &[
            "player/pl_duct1.wav",
            "player/pl_duct2.wav",
            "player/pl_duct3.wav",
            "player/pl_duct4.wav",
        ],
        Material::Grate => &[
            "player/pl_grate1.wav",
            "player/pl_grate2.wav",
            "player/pl_grate3.wav",
            "player/pl_grate4.wav",
        ],
        Material::Tile => &[
            "player/pl_tile1.wav",
            "player/pl_tile2.wav",
            "player/pl_tile3.wav",
            "player/pl_tile4.wav",
        ],
        Material::Slosh => &[
            "player/pl_slosh1.wav",
            "player/pl_slosh2.wav",
            "player/pl_slosh3.wav",
            "player/pl_slosh4.wav",
        ],
        Material::Snow => &[
            "player/pl_snow1.wav",
            "player/pl_snow2.wav",
            "player/pl_snow3.wav",
            "player/pl_snow4.wav",
        ],
        _ => &[
            "player/pl_step1.wav",
            "player/pl_step2.wav",
            "player/pl_step3.wav",
            "player/pl_step4.wav",
        ],
    }
}

enum StepSurface {
    Ground(Material),
    Ladder,
    Wade,
}

impl StepSurface {
    fn profile(self) -> (&'static [&'static str], f32, f32) {
        match self {
            Self::Ground(material) => {
                let volume = match material {
                    Material::Dirt => 0.55,
                    Material::Vent => 0.7,
                    _ => 0.5,
                };
                (step_sounds(material), volume, 0.3)
            }
            Self::Ladder => (
                &[
                    "player/pl_ladder1.wav",
                    "player/pl_ladder2.wav",
                    "player/pl_ladder3.wav",
                    "player/pl_ladder4.wav",
                ],
                0.35,
                0.35,
            ),
            Self::Wade => (
                &[
                    "player/pl_wade1.wav",
                    "player/pl_wade2.wav",
                    "player/pl_wade3.wav",
                    "player/pl_wade4.wav",
                ],
                0.65,
                0.6,
            ),
        }
    }
}

/// `EVENT_CLIENT`: studio events from here on are the client's.
const CLIENT_EVENTS: i32 = 5000;
/// Muzzle flashes on attachments 0 to 3.
const MUZZLE_FLASH_EVENTS: [i32; 4] = [5001, 5011, 5021, 5031];
/// Sparks on attachment 0.
const SPARK_EVENT: i32 = 5002;
/// A sound named in the options, such as a magazine going in.
const SOUND_EVENT: i32 = 5004;

impl Effects {
    /// Loads the models, sprites and materials the effects use.
    pub fn load(files: &GameFiles, studio: &mut StudioScene, sprites: &mut SpriteScene) -> Self {
        let shells = ShellModel::ALL.map(|shell| studio.load(files, shell.path()));
        let wall_puffs = WALL_PUFFS
            .iter()
            .filter_map(|path| sprites.load(files, path))
            .collect();
        let materials = files
            .find("sound/materials.txt")
            .and_then(|path| std::fs::read(path).ok())
            .map(|text| Materials::parse(&String::from_utf8_lossy(&text)))
            .unwrap_or_default();
        let muzzle_flashes =
            [1, 2, 3].map(|index| sprites.load(files, &format!("sprites/muzzleflash{index}.spr")));
        let palette = read_palette(
            files
                .find("gfx/palette.lmp")
                .and_then(|path| std::fs::read(path).ok()),
        );
        Effects {
            muzzle_flashes,
            ricochet: sprites.load(files, "sprites/richo1.spr"),
            events_at: None,
            seen_starts: HashMap::new(),
            cover: Cover::default(),
            particles: Particles::default(),
            rain: Rain::load(files, sprites),
            palette,
            eye: Vec3::ZERO,
            sound: None,
            temp_models: TempModels::default(),
            dlights: Dlights::default(),
            decals: Decals::load(files, sprites),
            impacts: Impacts::default(),
            materials,
            wall_puffs,
            grenade_smoke: Default::default(),
            new_round: false,
            cloud: sprites.load(files, "sprites/gas_puff_01.spr"),
            smoke_puffs: (1..=4)
                .filter_map(|index| sprites.load(files, &format!("sprites/black_smoke{index}.spr")))
                .collect(),
            shells,
            random: FxRandom::default(),
            smoke: Vec::new(),
            silenced_muzzle: Vec::new(),
            view_silenced_until: 0.0,
            left_step: false,
        }
    }

    /// The grenade going off, or with `bparam2` one of the puffs it lets
    /// out each second after: which way in `fparam`, how fast in `iparam1`.
    fn smoke_grenade(&mut self, args: &EventArgs, time: f32, sprites: &SpriteScene) {
        if args.bool_params[1] {
            let speed = (args.int_params[0] / 100) as f32;
            let [x, y] = args.float_params;
            let velocity = Vec3::new(x, y, 0.0) * speed;
            self.impacts
                .grenade_smoke(args.origin, velocity, &self.smoke_puffs, sprites);
        } else {
            self.grenade_smoke
                .explode(args.origin, time, &mut self.random);
            self.note_smoke(args.origin, 4.0, time);
        }
    }

    /// Whether a round has started since last asked.
    pub fn take_new_round(&mut self) -> bool {
        std::mem::take(&mut self.new_round)
    }

    /// The game's `gfx/palette.lmp`, for the color numbers in messages.
    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    /// Register a CS-style opaque smoke volume from `TE_SMOKE` / grenade FX.
    pub fn note_smoke(&mut self, origin: Vec3, scale: f32, time: f32) {
        let radius = (scale * 40.0).clamp(80.0, 220.0);
        self.smoke.retain(|&(_, _, die)| die > time);
        self.smoke.push((origin, radius, time + 18.0));
    }

    /// First point where the segment enters opaque smoke, if any.
    pub fn smoke_hit(&self, start: Vec3, end: Vec3, time: f32) -> Option<Vec3> {
        let delta = end - start;
        let len = delta.length();
        if len < 1e-3 {
            return None;
        }
        let dir = delta / len;
        let mut best = None;
        let mut best_t = f32::INFINITY;
        for &(origin, radius, die) in &self.smoke {
            if die <= time {
                continue;
            }
            // Ray–sphere entry.
            let oc = start - origin;
            let b = oc.dot(dir);
            let c = oc.length_squared() - radius * radius;
            let disc = b * b - c;
            if disc < 0.0 {
                continue;
            }
            let t = -b - disc.sqrt();
            if t >= 0.0 && t < best_t && t <= len {
                best_t = t;
                best = Some(start + dir * t);
            } else if c < 0.0 {
                // Already inside.
                return Some(start);
            }
        }
        best
    }

    /// Plays the event script `script` at `time`; false when it is not a
    /// gun's. `local` is set for the player whose eyes the view is.
    #[allow(clippy::too_many_arguments)]
    pub fn fire(
        &mut self,
        script: &str,
        args: &EventArgs,
        local: bool,
        world: &WorldTrace,
        players: &[PlayerBox],
        time: f32,
        sprites: &SpriteScene,
    ) -> bool {
        // What the server plays for everyone as a round starts.
        if script.ends_with("decal_reset.sc") {
            self.decals.new_round();
            self.grenade_smoke.clear();
            self.smoke.clear();
            self.new_round = true;
            return false;
        }
        if script.ends_with("createsmoke.sc") {
            self.smoke_grenade(args, time, sprites);
            return false;
        }
        let Some(mut shot) =
            crate::weapon_events::fire(script, args, local, world, players, &mut self.random)
        else {
            return false;
        };
        if let Some(first) = shot.impacts.first()
            && let Some(hit) = self.smoke_hit(args.origin, first.point, time)
        {
            // Smoke occludes further impacts past the cloud surface.
            shot.impacts.retain(|impact| {
                (impact.point - args.origin).length_squared()
                    <= (hit - args.origin).length_squared() + 1.0
            });
        }
        let silenced = crate::weapon_events::ShotFlags::from_event(script, args).silenced;
        self.silenced_muzzle
            .retain(|&(owner, until)| owner != args.entity && until > time);
        if silenced {
            self.silenced_muzzle.push((args.entity, time + 0.2));
        }
        if local {
            self.view_silenced_until = if silenced { time + 0.2 } else { time };
        }
        let sounds = fire_sounds(script, silenced);
        if let Some(sound) = &mut self.sound
            && !sounds.is_empty()
        {
            let name = sounds[self.random.long(0, sounds.len() as i32 - 1) as usize];
            let pitch = 94 + self.random.long(0, 15);
            let origin = (!local).then_some(args.origin);
            sound.play(
                name,
                args.entity,
                channel::WEAPON,
                origin,
                1.0,
                ATTENUATION_NORMAL,
                pitch,
            );
        }
        for impact in &shot.impacts {
            if impact
                .texture
                .as_deref()
                .is_some_and(|name| !name.eq_ignore_ascii_case("sky"))
            {
                self.decals
                    .bullet(self.random.next() as usize, impact.point, impact.normal);
            }
            let Some(material) =
                self.impacts
                    .strike(impact, &self.materials, &self.wall_puffs, sprites)
            else {
                continue;
            };
            self.particles
                .bullet_impact(impact.point, self.eye, &self.palette, time);
            // Wood does not spark. The splash goes along the normal's
            // squares, its speed the upward part, as the client library
            // works it out.
            if material != Material::Wood {
                let direction = impact.normal * impact.normal * self.random.float(4.0, 12.0);
                let count = self.random.long(5, 7);
                self.particles.streak_splash(
                    impact.point,
                    direction,
                    4,
                    count,
                    direction.z,
                    -75.0,
                    75.0,
                    time,
                );
            }
        }
        if let Some(shell) = shot.shell {
            let slot = ShellModel::ALL
                .iter()
                .position(|&model| model == shell.model);
            if let Some(model) = slot.and_then(|slot| self.shells[slot]) {
                if shell.model == ShellModel::Shotgun {
                    self.temp_models.shotshell(
                        model,
                        shell.origin,
                        shell.velocity,
                        shell.yaw,
                        time,
                    );
                } else {
                    self.temp_models
                        .shell(model, shell.origin, shell.velocity, shell.yaw, time);
                }
            }
        }
        true
    }

    /// Particle / splash temp entities that are not sprites.
    pub fn temp_particles(&mut self, te: &TempEntity, time: f32) {
        let origin = Vec3::from_array(te.origin);
        let end = Vec3::from_array(te.end);
        match te.kind {
            kind::TRACER => self.particles.tracer(origin, end, time),
            kind::USER_TRACER => {
                self.particles
                    .user_tracer(origin, end, te.life, usize::from(te.color[0]), time)
            }
            kind::GUNSHOT => self.particles.gunshot(origin, &self.palette, time),
            kind::SPARKS => self.particles.sparks(origin, time),
            kind::PARTICLE_BURST => self.particles.particle_burst(
                origin,
                te.scale,
                usize::from(te.color[0]),
                te.life,
                &self.palette,
                time,
            ),
            kind::MULTI_GUNSHOT => self.particles.multi_gunshot(
                origin,
                end,
                Vec3::from_array(te.angles),
                te.count,
                &self.palette,
                time,
            ),
            kind::TAR_EXPLOSION => self.particles.tar_explosion(origin, &self.palette, time),
            kind::TELEPORT => self.particles.teleport_splash(origin, &self.palette, time),
            kind::LAVA_SPLASH => self.particles.lava_splash(origin, &self.palette, time),
            kind::LINE | kind::BOX => {
                let color = [te.color[0], te.color[1], te.color[2]];
                if te.kind == kind::LINE {
                    self.particles.line(origin, end, 2.0, color, time + te.life);
                } else {
                    self.particles.outline(origin, end, color, time + te.life);
                }
            }
            kind::SHOW_LINE => self
                .particles
                .line(origin, end, 5.0, self.palette[75], time + 30.0),
            kind::LARGE_FUNNEL => {
                self.particles
                    .funnel(origin, te.flags != 0, self.palette[244], time)
            }
            kind::EXPLOSION_2 => {
                self.particles
                    .explosion2(origin, te.color[0], te.count, &self.palette, time);
                self.dlights
                    .alloc_dynamic(0, origin, 350.0, [255, 255, 200], time + 0.5, 300.0);
            }
            kind::IMPLOSION => self
                .particles
                .implosion(origin, te.scale, te.count, te.life, time),
            kind::STREAK_SPLASH => self.particles.streak_splash(
                origin,
                end,
                usize::from(te.color[0]),
                te.count,
                te.speed,
                -te.random,
                te.random,
                time,
            ),
            _ => {}
        }
    }

    pub fn blood(&mut self, te: &TempEntity, time: f32) {
        if matches!(te.kind, kind::BLOOD_STREAM | kind::BLOOD) {
            self.particles.blood(
                Vec3::from_array(te.origin),
                Vec3::from_array(te.end),
                te.count,
                self.palette[usize::from(te.color[0])],
                time,
            );
        }
    }

    /// `TE_MODEL` / `R_TempModel`: a bouncing studio tempent.
    pub fn temp_model(
        &mut self,
        model: usize,
        origin: Vec3,
        velocity: Vec3,
        yaw: f32,
        life: f32,
        bounce: i32,
        time: f32,
    ) {
        self.temp_models
            .spawn(model, origin, velocity, yaw, life, bounce, time);
    }

    /// `TE_EXPLODEMODEL` with the server's model loaded as `model`.
    pub fn explode_model(
        &mut self,
        te: &TempEntity,
        model: usize,
        studio: &StudioScene,
        time: f32,
    ) {
        let bodies = studio.models[model]
            .body_parts
            .first()
            .map_or(1, |part| part.models.len());
        self.temp_models.sphere(
            model,
            Vec3::from_array(te.origin),
            te.speed,
            te.life,
            te.count.max(0) as usize,
            bodies,
            time,
        );
    }

    /// `TE_PROJECTILE` with a studio model.
    pub fn projectile(&mut self, te: &TempEntity, model: usize, time: f32) {
        self.temp_models.projectile(
            model,
            Vec3::from_array(te.origin),
            Vec3::from_array(te.end),
            te.life,
            time,
        );
    }

    /// The sound of `TE_ARMOR_RICOCHET`.
    pub fn ricochet_sound(&mut self, origin: Vec3) {
        let name = format!("weapons/ric{}.wav", self.random.long(1, 5));
        self.play(
            &name,
            0,
            channel::AUTO,
            Some(origin),
            1.0,
            ATTENUATION_NORMAL,
            100,
        );
    }

    /// Spawns lights from `TE_DYNAMIC_LIGHT`, `TE_ENTITY_LIGHT` and
    /// explosion flashes.
    pub fn temp_lights(&mut self, te: &TempEntity, time: f32) {
        match te.kind {
            kind::DYNAMIC_LIGHT => {
                self.dlights.alloc_dynamic(
                    0,
                    Vec3::from_array(te.origin),
                    te.scale,
                    [te.color[0], te.color[1], te.color[2]],
                    time + te.life,
                    te.speed,
                );
            }
            kind::ENTITY_LIGHT => {
                let decay = if te.life != 0.0 {
                    te.speed / te.life
                } else {
                    te.speed
                };
                self.dlights.alloc_entity(
                    te.start_entity,
                    Vec3::from_array(te.origin),
                    te.scale,
                    [te.color[0], te.color[1], te.color[2]],
                    time + te.life,
                    decay,
                );
            }
            kind::EXPLOSION if te.flags & EXPLOSION_NO_DLIGHTS == 0 => {
                let origin = Vec3::from_array(te.origin);
                self.dlights
                    .alloc_dynamic(0, origin, 200.0, [250, 250, 150], time + 0.01, 800.0);
                self.dlights
                    .alloc_dynamic(0, origin, 150.0, [255, 190, 40], time + 1.0, 200.0);
            }
            _ => {}
        }
    }

    /// `mp_decals`, `max_shells` and `max_smokepuffs`.
    pub fn set_limits(&mut self, decals: usize, shells: usize, puffs: usize) {
        self.decals.set_mark_limit(decals);
        self.temp_models.set_shell_limit(shells);
        self.impacts.set_puff_limit(puffs);
    }

    pub fn set_weather_cover(&mut self, entities: &BrushEntities) {
        self.cover.update(entities);
    }

    pub fn set_weather_amount(&mut self, amount: f32) {
        self.particles.weather_amount = amount;
    }

    /// CS `ReceiveW` rain/snow around the camera.
    pub fn weather(&mut self, eye: Vec3, kind: u8, time: f32, world: &WorldTrace) {
        let cover = &self.cover;
        let fall = |origin: Vec3, velocity: Vec3| cover.fall(world, origin, velocity);
        self.particles.weather(eye, kind, time, fall);
        if kind == 1 {
            let amount = self.particles.weather_amount;
            self.rain.spawn(eye, time, amount, world, fall);
        }
    }

    /// `TE_BREAKMODEL` with the server's model loaded as `model`.
    pub fn shatter(&mut self, te: &TempEntity, model: usize, studio: &StudioScene, time: f32) {
        /// `BREAK_GLASS`.
        const GLASS: i32 = 1;
        let pieces = studio.models[model]
            .body_parts
            .first()
            .map_or(1, |part| part.models.len());
        let shatter = Shatter {
            center: Vec3::from_array(te.origin),
            size: Vec3::from_array(te.end),
            velocity: Vec3::from_array(te.angles),
            random: te.random,
            count: usize::try_from(te.count).unwrap_or(0),
            life: te.life,
            glass: te.flags & GLASS != 0,
        };
        self.temp_models.shatter(&shatter, model, pieces, time);
    }

    /// Moves everything on to `time` and puts it into the scenes' lists of
    /// this frame.
    pub fn place(
        &mut self,
        time: f32,
        gravity: f32,
        world: &WorldTrace,
        studio: &mut StudioScene,
        sprites: &mut SpriteScene,
    ) {
        self.impacts.place(time, sprites);
        if let Some(cloud) = self.cloud {
            self.grenade_smoke.place(time, cloud, world, sprites);
        }
        self.rain.step(time);
        self.rain.place(time, sprites);
        let cover = &self.cover;
        self.particles
            .step(time, gravity, |point| cover.open(world, point));
        let mut bounces = Vec::new();
        self.temp_models.step(time, gravity, world, &mut bounces);
        for bounce in bounces {
            self.play_shell_bounce(bounce.origin, bounce.bounce, bounce.speed);
        }
        self.temp_models.place(time, studio);
        self.dlights.decay(time);
        self.silenced_muzzle.retain(|&(_, until)| until > time);
    }

    fn play_shell_bounce(&mut self, origin: Vec3, bounce: i32, speed: f32) {
        let Some(sound) = &mut self.sound else {
            return;
        };
        let names: &[&str] = match bounce {
            BOUNCE_SHELL => &[
                "player/pl_shell1.wav",
                "player/pl_shell2.wav",
                "player/pl_shell3.wav",
            ],
            BOUNCE_SHOTSHELL => &[
                "weapons/sshell1.wav",
                "weapons/sshell2.wav",
                "weapons/sshell3.wav",
            ],
            _ => return,
        };
        let name = names[self.random.long(0, names.len() as i32 - 1) as usize];
        let volume = match bounce {
            BOUNCE_SHOTSHELL => 0.5 * (speed / 350.0).min(1.0),
            _ => 0.8 * (speed / 350.0).min(1.0),
        };
        sound.play(
            name,
            0,
            channel::AUTO,
            Some(origin),
            volume.max(0.1),
            ATTENUATION_NORMAL,
            100,
        );
    }

    /// Plays the appropriate surface sample and returns the step interval.
    pub fn footstep(
        &mut self,
        world: &WorldTrace,
        feet: Vec3,
        ladder: bool,
        water_level: u8,
        ducked: bool,
        impact_volume: Option<f32>,
    ) -> f32 {
        let surface = if ladder {
            StepSurface::Ladder
        } else if water_level >= 2 {
            StepSurface::Wade
        } else if water_level == 1 {
            StepSurface::Ground(Material::Slosh)
        } else {
            let material = world
                .texture(feet, feet - Vec3::Z * 64.0)
                .map_or(Material::Concrete, |texture| self.materials.of(texture));
            StepSurface::Ground(material)
        };
        let (samples, mut volume, mut interval) = surface.profile();
        if ladder || ducked {
            interval += 0.1;
        }
        if ducked {
            volume *= 0.35;
        }
        if let Some(sound) = &mut self.sound {
            self.left_step = !self.left_step;
            let foot = usize::from(self.left_step);
            let sample = self.random.long(0, 1) as usize * 2 + foot;
            sound.play(
                samples[sample],
                crate::weapons::LOCAL_PLAYER,
                channel::BODY,
                None,
                impact_volume.unwrap_or(volume),
                ATTENUATION_NORMAL,
                100,
            );
        }
        interval
    }

    /// Plays `sound/<name>`, if there is sound.
    #[allow(clippy::too_many_arguments)]
    pub fn play(
        &mut self,
        name: &str,
        entity: usize,
        channel: i32,
        origin: Option<Vec3>,
        volume: f32,
        attenuation: f32,
        pitch: i32,
    ) {
        if let Some(sound) = &mut self.sound {
            sound.play(name, entity, channel, origin, volume, attenuation, pitch);
        }
    }

    /// Where the listener is, for the sounds.
    pub fn listen(&self, eye: Vec3, right: Vec3) {
        if let Some(sound) = &self.sound {
            sound.set_listener(eye, right);
        }
    }

    /// The particles' triangles seen from `eye`, which also sets where the
    /// view is for the effects made next.
    pub fn particle_vertices(
        &mut self,
        eye: Vec3,
        forward: Vec3,
        right: Vec3,
        up: Vec3,
    ) -> Vec<ParticleVertex> {
        self.eye = eye;
        self.particles.vertices(eye, forward, right, up)
    }

    /// `R_StudioClientEvents`: plays the client events of the models'
    /// sequences whose frames went by since the last call, such as muzzle
    /// flashes. The flashes go into this frame's sprites only.
    pub fn studio_events(
        &mut self,
        studio: &StudioScene,
        attachments: &[Attachments],
        time: f32,
        sprites: &mut SpriteScene,
    ) {
        let last = self.events_at.replace(time);
        let Some(last) = last.filter(|&last| last < time) else {
            return;
        };
        let elapsed = time - last;

        for attached in attachments {
            let index = attached.studio_index;
            let entity = if index < studio.entities.len() {
                &studio.entities[index]
            } else {
                &studio.transient[index - studio.entities.len()]
            };
            let model = &studio.models[entity.model];
            let Some(sequence) = model.sequences.get(entity.state.sequence) else {
                continue;
            };
            if sequence.events.is_empty() || time < entity.state.anim_time {
                continue;
            }
            let started = match (entity.number, entity.starts) {
                (Some(number), Some(starts)) => self
                    .seen_starts
                    .insert(number, starts)
                    .is_some_and(|seen| seen != starts),
                _ => entity.state.anim_time > last,
            };
            let frames = EventFrames::new(sequence, &entity.state, started, time, elapsed);
            for event in &sequence.events {
                if event.event < CLIENT_EVENTS || !frames.passed(event.frame as f32) {
                    continue;
                }
                if let Some(slot) = MUZZLE_FLASH_EVENTS.iter().position(|&id| id == event.event)
                    && let Some(&point) = attached.points.get(slot)
                {
                    let silenced = if entity.view_model {
                        self.view_silenced_until > time
                    } else {
                        self.silenced_muzzle
                            .iter()
                            .any(|&(owner, until)| entity.number == Some(owner) && until > time)
                    };
                    if !silenced {
                        let kind = crate::c_parse::atoi(&event.options);
                        self.muzzle_flash(point, kind, time, sprites);
                    }
                } else if event.event == SOUND_EVENT
                    && let Some(sound) = &mut self.sound
                {
                    let name = event.options.trim();
                    let origin = (!entity.view_model).then_some(entity.origin);
                    let number = entity.number.unwrap_or(0);
                    sound.play(
                        name,
                        number,
                        channel::AUTO,
                        origin,
                        1.0,
                        ATTENUATION_NORMAL,
                        100,
                    );
                } else if event.event == SPARK_EVENT
                    && let Some(&point) = attached.points.first()
                {
                    // `R_SparkEffect`.
                    let count = crate::c_parse::atoi(&event.options).max(0) as u32;
                    self.particles
                        .spark_streaks(point, count, -100.0, 100.0, time);
                }
            }
        }
    }

    /// `R_MuzzleFlash`: a flash of kind `kind` at `point`, for one frame.
    /// The kind's ones digit picks the sprite and its tens the scale.
    fn muzzle_flash(&mut self, point: Vec3, kind: i32, time: f32, sprites: &mut SpriteScene) {
        let index = (kind % 10 % 3) as usize;
        let Some(model) = self.muzzle_flashes[index] else {
            return;
        };
        let scale = match kind / 10 {
            0 => 0.5,
            tens => tens as f32 * 0.1,
        };
        let frame_max = sprites.models[model].frames.len().saturating_sub(1) as i32;
        let frame = self.random.long(0, frame_max) as f32;
        let roll = if index == 0 {
            self.random.long(0, 20)
        } else {
            self.random.long(0, 359)
        } as f32;
        // A short elight at the flash, as the client library leaves one.
        self.dlights.alloc_entity(
            0,
            point,
            40.0 + scale * 40.0,
            [255, 192, 64],
            time + 0.05,
            200.0,
        );
        sprites.transient.push(SpriteEntity::network(
            0,
            model,
            point,
            Vec3::new(0.0, 0.0, roll),
            scale,
            Render {
                mode: RenderMode::TransAdd,
                amount: 255,
                ..Render::default()
            },
            frame,
        ));
    }
}

struct EventFrames {
    start: f32,
    end: f32,
    period: Option<f32>,
}

impl EventFrames {
    fn new(
        sequence: &Sequence,
        state: &AnimationState,
        started: bool,
        time: f32,
        elapsed: f32,
    ) -> Self {
        let final_frame = sequence.frame_count.saturating_sub(1) as f32;
        let rate = state.frame_rate * sequence.fps;
        let end = state.frame * final_frame / 256.0 + (time - state.anim_time).max(0.0) * rate;
        let period = (sequence.is_looping() && final_frame > 0.0).then_some(final_frame);
        let start = if started && period.is_none() {
            -f32::EPSILON
        } else {
            end - rate * elapsed
        };
        Self { start, end, period }
    }

    fn passed(&self, frame: f32) -> bool {
        if let Some(period) = self.period {
            ((self.end - frame) / period).floor() > ((self.start - frame) / period).floor()
        } else {
            self.start < frame && frame <= self.end
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weapon_events::ShotFlags;

    #[test]
    fn studio_events_cross_loop_and_terminal_frames_once() {
        let looping = EventFrames {
            start: 29.8,
            end: 30.1,
            period: Some(30.0),
        };
        assert!(looping.passed(0.0));
        assert!(!looping.passed(1.0));
        let finishing = EventFrames {
            start: 29.8,
            end: 31.0,
            period: None,
        };
        assert!(finishing.passed(30.0));
        let settled = EventFrames {
            start: 31.0,
            end: 32.0,
            period: None,
        };
        assert!(!settled.passed(30.0));
    }

    #[test]
    fn m4a1_and_usp_select_silenced_samples_from_their_own_event_bits() {
        let args = |bool_params| EventArgs {
            entity: 11,
            origin: Vec3::ZERO,
            angles: Vec3::ZERO,
            velocity: Vec3::ZERO,
            ducking: false,
            float_params: [0.0; 2],
            int_params: [0; 2],
            bool_params,
        };
        let samples =
            |script, bits| fire_sounds(script, ShotFlags::from_event(script, &args(bits)).silenced);
        assert_eq!(
            samples("events/m4a1.sc", [true, false]),
            ["weapons/m4a1-1.wav"]
        );
        assert_eq!(
            samples("events/m4a1.sc", [false, false])[0],
            "weapons/m4a1_unsil-1.wav"
        );
        assert_eq!(
            samples("events/usp.sc", [true, false]),
            ["weapons/usp_unsil-1.wav"]
        );
        assert_eq!(
            samples("events/usp.sc", [false, true])[0],
            "weapons/usp1.wav"
        );
    }
}
