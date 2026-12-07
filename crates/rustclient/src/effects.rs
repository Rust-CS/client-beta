//! The client's own effects, whoever caused them: what guns leave behind
//! when a demo's players or the local player fire.

use crate::game_files::GameFiles;
use crate::impacts::{Impacts, Materials, WALL_PUFFS};
use crate::render_fx::FxRandom;
use crate::sprites::SpriteScene;
use crate::studio_models::StudioScene;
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
    random: FxRandom,
}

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
        Effects {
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
            self.impacts
                .strike(impact, &self.materials, &self.wall_puffs, sprites);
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
        self.temp_models.step(time, gravity, world);
        self.temp_models.place(studio);
    }
}
