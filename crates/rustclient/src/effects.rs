//! The client's own effects, whoever caused them: what guns leave behind
//! when a demo's players or the local player fire.

use glam::Vec3;
use studio::pose::estimate_frame;

use crate::game_files::GameFiles;
use crate::impacts::{Impacts, Material, Materials, WALL_PUFFS};
use crate::particles::{ParticleVertex, Particles};
use crate::render_fx::FxRandom;
use crate::render_fx::{Render, RenderMode};
use crate::sprites::SpriteEntity;
use crate::sprites::SpriteScene;
use crate::studio_models::Attachments;
use crate::studio_models::StudioScene;
use crate::temp_entities::{Palette, read_palette};
use crate::temp_models::TempModels;
use crate::weapon_events::{EventArgs, PlayerBox, ShellModel};
use crate::world_trace::WorldTrace;

pub struct Effects {
    temp_models: TempModels,
    impacts: Impacts,
    materials: Materials,
    /// The loaded wall puff sprites.
    wall_puffs: Vec<usize>,
    /// The loaded shell models, in `ShellModel::ALL` order.
    shells: [Option<usize>; 3],
    /// The loaded `sprites/muzzleflash1..3.spr`.
    muzzle_flashes: [Option<usize>; 3],
    /// When studio events were last looked for.
    events_at: Option<f32>,
    particles: Particles,
    palette: Palette,
    /// Where the view was last drawn from.
    eye: Vec3,
    random: FxRandom,
}

/// `EVENT_CLIENT`: studio events from here on are the client's.
const CLIENT_EVENTS: i32 = 5000;
/// Muzzle flashes on attachments 0 to 3.
const MUZZLE_FLASH_EVENTS: [i32; 4] = [5001, 5011, 5021, 5031];
/// Sparks on attachment 0.
const SPARK_EVENT: i32 = 5002;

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
            events_at: None,
            particles: Particles::default(),
            palette,
            eye: Vec3::ZERO,
            temp_models: TempModels::default(),
            impacts: Impacts::default(),
            materials,
            wall_puffs,
            shells,
            random: FxRandom::default(),
        }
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
        let Some(shot) =
            crate::weapon_events::fire(script, args, local, world, players, &mut self.random)
        else {
            return false;
        };
        for impact in &shot.impacts {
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
                self.temp_models
                    .shell(model, shell.origin, shell.velocity, shell.yaw, time);
            }
        }
        true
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
        self.particles.step(time, gravity);
        self.temp_models.step(time, gravity, world);
        self.temp_models.place(studio);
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

        for (entity, attached) in studio
            .entities
            .iter()
            .chain(&studio.transient)
            .zip(attachments)
        {
            let model = &studio.models[entity.model];
            let Some(sequence) = model.sequences.get(entity.state.sequence) else {
                continue;
            };
            if sequence.events.is_empty() {
                continue;
            }
            let end = estimate_frame(sequence, &entity.state, time);
            let mut start = end - entity.state.frame_rate * elapsed * sequence.fps;
            // A sequence that started since the last look plays from its
            // first frame on.
            if entity.state.anim_time > last && !sequence.is_looping() {
                start = -0.01;
            }
            for event in &sequence.events {
                let frame = event.frame as f32;
                if event.event < CLIENT_EVENTS || frame <= start || frame > end {
                    continue;
                }
                if let Some(slot) = MUZZLE_FLASH_EVENTS.iter().position(|&id| id == event.event)
                    && let Some(&point) = attached.points.get(slot)
                {
                    let kind = crate::c_parse::atoi(&event.options);
                    self.muzzle_flash(point, kind, sprites);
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
    fn muzzle_flash(&mut self, point: Vec3, kind: i32, sprites: &mut SpriteScene) {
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
