//! The local player's guns: the model in the hands and its animations,
//! firing, reloading, spread and recoil the way Counter-Strike's weapons
//! work them out. A shot becomes a weapon event like a server's.

use glam::Vec3;
use studio::pose::{AnimationState, Transition, sequence_frame};

use crate::game_files::GameFiles;
use crate::render_fx::FxRandom;
use crate::studio_models::{ModelEntity, StudioScene};
use crate::weapon_events::EventArgs;

/// The local player's entity number.
pub const LOCAL_PLAYER: usize = 1;
/// How long the hands fade from the previous sequence into a new one.
const SEQUENCE_BLEND_TIME: f32 = 0.2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spread {
    Rifle,
    Pistol,
    Melee,
}

/// What one kind of weapon is.
#[derive(Debug, Clone, Copy, PartialEq)]
struct WeaponKind {
    view_model: &'static str,
    /// The event script its shots play; none for melee.
    script: Option<&'static str>,
    automatic: bool,
    /// Seconds between shots.
    cycle: f32,
    clip: u32,
    reload_time: f32,
    max_speed: f32,
    idle: usize,
    draw: usize,
    reload: usize,
    shoot: &'static [usize],
    /// The sequence of the last bullet, when it has one.
    shoot_last: Option<usize>,
    spread: Spread,
}

const KINDS: [WeaponKind; 3] = [
    WeaponKind {
        view_model: "models/v_ak47.mdl",
        script: Some("events/ak47.sc"),
        automatic: true,
        cycle: 0.0955,
        clip: 30,
        reload_time: 2.45,
        max_speed: 221.0,
        idle: 0,
        draw: 2,
        reload: 1,
        shoot: &[3, 4, 5],
        shoot_last: None,
        spread: Spread::Rifle,
    },
    WeaponKind {
        view_model: "models/v_usp.mdl",
        script: Some("events/usp.sc"),
        automatic: false,
        cycle: 0.15,
        clip: 12,
        reload_time: 2.7,
        max_speed: 250.0,
        idle: 8,
        draw: 14,
        reload: 13,
        shoot: &[9, 10, 11],
        shoot_last: Some(12),
        spread: Spread::Pistol,
    },
    WeaponKind {
        view_model: "models/v_knife.mdl",
        script: None,
        automatic: true,
        cycle: 0.35,
        clip: 0,
        reload_time: 0.0,
        max_speed: 250.0,
        idle: 0,
        draw: 3,
        reload: 0,
        shoot: &[6, 7],
        shoot_last: None,
        spread: Spread::Melee,
    },
];

/// How long a weapon takes to come out.
const DRAW_TIME: f32 = 0.75;
/// Rifle accuracy grows worse with each shot in a burst, up to this.
const RIFLE_MAX_INACCURACY: f32 = 1.25;
/// A pistol's accuracy between shots, from best to worst.
const PISTOL_ACCURACY: [f32; 2] = [0.92, 0.6];

/// The shooter as the gun sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shooter {
    pub origin: Vec3,
    /// The view angles, pitch down positive.
    pub angles: Vec3,
    pub velocity: Vec3,
    pub ducking: bool,
    pub on_ground: bool,
}

/// What the player does with the gun this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct WeaponInput {
    pub fire: bool,
    pub reload: bool,
    /// A weapon slot to switch to, counted from 0.
    pub select: Option<usize>,
}

/// What a frame of gun play may ask the client to do.
#[derive(Debug, Clone, PartialEq)]
pub enum WeaponEvent {
    Fire {
        script: &'static str,
        args: EventArgs,
    },
    /// A one-shot WAV from the installed game, such as dryfire or a knife slash.
    Sound {
        name: &'static str,
        /// Trace ahead of the eyes for a wall scrape (knife).
        hit_check: bool,
    },
}

pub struct Weapons {
    /// The loaded view model of each kind.
    models: Vec<Option<usize>>,
    current: usize,
    clips: Vec<u32>,
    sequence: usize,
    anim_time: f32,
    /// Sequence left behind when the hands change pose.
    previous: Option<(usize, f32)>,
    blend_started: f32,
    next_attack: f32,
    reload_done: Option<f32>,
    /// Shots in the current burst.
    shots_fired: u32,
    /// Rifles: how far off the shots go; pistols: how true they stay.
    accuracy: f32,
    last_fire: f32,
    fire_held: bool,
    /// The view kick, pitch and yaw in degrees.
    punch: Vec3,
    /// Which way the recoil pulls sideways.
    kick_left: bool,
    random: FxRandom,
}

impl Weapons {
    pub fn load(files: &GameFiles, studio: &mut StudioScene) -> Self {
        let models = KINDS
            .iter()
            .map(|kind| studio.load(files, kind.view_model))
            .collect();
        let mut weapons = Weapons {
            models,
            current: 0,
            clips: KINDS.iter().map(|kind| kind.clip).collect(),
            sequence: 0,
            anim_time: 0.0,
            previous: None,
            blend_started: 0.0,
            next_attack: 0.0,
            reload_done: None,
            shots_fired: 0,
            accuracy: 0.2,
            last_fire: 0.0,
            fire_held: false,
            punch: Vec3::ZERO,
            kick_left: false,
            random: FxRandom::default(),
        };
        weapons.deploy(0, 0.0);
        weapons
    }

    fn kind(&self) -> &'static WeaponKind {
        &KINDS[self.current]
    }

    pub fn max_speed(&self) -> f32 {
        self.kind().max_speed
    }

    /// The view kick to add to the view angles.
    pub fn punch(&self) -> Vec3 {
        self.punch
    }

    /// How far apart the crosshair's lines stand: wider as a burst goes
    /// on.
    pub fn crosshair_gap(&self) -> f32 {
        4.0 + (self.shots_fired as f32 * 1.5).min(10.0)
    }

    /// Rounds in the clip, for a gun that has one.
    pub fn clip(&self) -> Option<u32> {
        (self.kind().clip > 0).then(|| self.clips[self.current])
    }

    fn deploy(&mut self, slot: usize, time: f32) -> Option<WeaponEvent> {
        self.current = slot;
        self.play(self.kind().draw, time);
        self.next_attack = time + DRAW_TIME;
        self.reload_done = None;
        self.shots_fired = 0;
        self.accuracy = match self.kind().spread {
            Spread::Pistol => PISTOL_ACCURACY[0],
            _ => 0.2,
        };
        (self.kind().spread == Spread::Melee).then(|| WeaponEvent::Sound {
            name: crate::effects::knife_deploy_sound(),
            hit_check: false,
        })
    }

    fn play(&mut self, sequence: usize, time: f32) {
        if sequence != self.sequence {
            self.previous = Some((self.sequence, self.anim_time));
            self.blend_started = time;
        }
        self.sequence = sequence;
        self.anim_time = time;
    }

    /// Runs the gun up to `time`; returns the event of a shot fired.
    pub fn update(
        &mut self,
        time: f32,
        frame_time: f32,
        input: WeaponInput,
        shooter: &Shooter,
    ) -> Option<WeaponEvent> {
        self.drop_punch(frame_time);

        if let Some(slot) = input.select
            && slot < KINDS.len()
            && slot != self.current
        {
            return self.deploy(slot, time);
        }
        if let Some(done) = self.reload_done
            && time >= done
        {
            self.reload_done = None;
            self.clips[self.current] = self.kind().clip;
        }

        let kind = self.kind();
        if input.reload
            && self.reload_done.is_none()
            && kind.clip > 0
            && self.clips[self.current] < kind.clip
            && time >= self.next_attack
        {
            self.play(kind.reload, time);
            self.reload_done = Some(time + kind.reload_time);
            self.next_attack = time + kind.reload_time;
            self.shots_fired = 0;
        }

        if !input.fire {
            self.fire_held = false;
            // A burst ends once the trigger is let go.
            if time - self.last_fire > 0.4 {
                self.shots_fired = 0;
            }
            return None;
        }
        if time < self.next_attack || (self.fire_held && !kind.automatic) {
            return None;
        }
        if kind.clip > 0 && self.clips[self.current] == 0 {
            // An empty gun clicks, then reloads by itself.
            if self.reload_done.is_none() {
                self.play(kind.reload, time);
                self.reload_done = Some(time + kind.reload_time);
                self.next_attack = time + kind.reload_time;
                self.fire_held = true;
                if let Some(name) = kind.script.and_then(crate::effects::dryfire_sound) {
                    return Some(WeaponEvent::Sound {
                        name,
                        hit_check: false,
                    });
                }
            }
            return None;
        }

        self.fire_held = true;
        self.next_attack = time + kind.cycle;
        let pick = self.random.long(0, kind.shoot.len() as i32 - 1) as usize;
        let last = kind.clip > 0 && self.clips[self.current] == 1;
        let sequence = match kind.shoot_last {
            Some(sequence) if last => sequence,
            _ => kind.shoot[pick],
        };
        self.play(sequence, time);
        self.last_fire = time;

        if kind.spread == Spread::Melee {
            let sounds = crate::effects::knife_slash_sounds();
            let name = sounds[self.random.long(0, sounds.len() as i32 - 1) as usize];
            return Some(WeaponEvent::Sound {
                name,
                hit_check: true,
            });
        }

        let script = kind.script?;
        self.clips[self.current] -= 1;
        self.shots_fired += 1;
        let spread = self.spread(shooter, time);
        let x = self.random.float(-0.5, 0.5) + self.random.float(-0.5, 0.5);
        let y = self.random.float(-0.5, 0.5) + self.random.float(-0.5, 0.5);
        // The bullet flies along the view as kicked before this shot.
        let kick = self.punch;
        self.kick(shooter);

        Some(WeaponEvent::Fire {
            script,
            args: EventArgs {
                entity: LOCAL_PLAYER,
                origin: shooter.origin,
                angles: shooter.angles,
                velocity: shooter.velocity,
                ducking: shooter.ducking,
                float_params: [x * spread, y * spread],
                int_params: [(kick.x * 100.0) as i32, (kick.y * 100.0) as i32],
                bool_params: [last, false],
            },
        })
    }

    /// The spread of the next shot, from how the shooter moves and how
    /// the burst has gone.
    fn spread(&mut self, shooter: &Shooter, time: f32) -> f32 {
        let speed = shooter.velocity.truncate().length();
        match self.kind().spread {
            Spread::Rifle => {
                let shots = self.shots_fired as f32;
                self.accuracy = (shots * shots * shots / 200.0 + 0.35).min(RIFLE_MAX_INACCURACY);
                if !shooter.on_ground {
                    0.04 + 0.4 * self.accuracy
                } else if speed > 140.0 {
                    0.04 + 0.07 * self.accuracy
                } else {
                    0.0275 * self.accuracy
                }
            }
            Spread::Pistol => {
                if self.shots_fired > 1 {
                    let recovered = time - self.last_fire;
                    self.accuracy -= (0.3 - recovered) * 0.275;
                    self.accuracy = self.accuracy.clamp(PISTOL_ACCURACY[1], PISTOL_ACCURACY[0]);
                }
                let base = if !shooter.on_ground {
                    1.2
                } else if speed > 0.0 {
                    0.225
                } else if shooter.ducking {
                    0.08
                } else {
                    0.1
                };
                base * (1.0 - self.accuracy)
            }
            Spread::Melee => 0.0,
        }
    }

    /// `KickBack`: the view jumps up and drifts sideways, more as the
    /// burst goes on.
    fn kick(&mut self, shooter: &Shooter) {
        match self.kind().spread {
            Spread::Rifle => {
                let moving = shooter.velocity.truncate().length() > 0.0;
                let (up_base, lateral_base, up_step, lateral_step, up_max, lateral_max, change) =
                    if !shooter.on_ground {
                        (2.0, 1.0, 0.5, 0.35, 9.0, 4.0, 5)
                    } else if moving {
                        (1.5, 0.45, 0.225, 0.05, 6.5, 2.5, 7)
                    } else if shooter.ducking {
                        (0.9, 0.35, 0.15, 0.025, 5.5, 1.5, 9)
                    } else {
                        (1.0, 0.375, 0.175, 0.0375, 5.75, 1.75, 8)
                    };
                let shots = self.shots_fired.saturating_sub(1) as f32;
                let up = up_base + shots * up_step;
                let lateral = lateral_base + shots * lateral_step;
                self.punch.x = (self.punch.x - up).max(-up_max);
                if self.kick_left {
                    self.punch.y = (self.punch.y + lateral).min(lateral_max);
                } else {
                    self.punch.y = (self.punch.y - lateral).max(-lateral_max);
                }
                if self.random.long(0, change) == 0 {
                    self.kick_left = !self.kick_left;
                }
            }
            Spread::Pistol => self.punch.x -= 2.0,
            Spread::Melee => {}
        }
    }

    /// `PM_DropPunchAngle`: the kick wears off.
    fn drop_punch(&mut self, frame_time: f32) {
        let length = self.punch.length();
        if length <= 0.0 {
            return;
        }
        let left = (length - (10.0 + length * 0.5) * frame_time).max(0.0);
        self.punch *= left / length;
    }

    /// The model in the hands, seen from `eyes` along `angles`.
    pub fn view_model(
        &self,
        eyes: Vec3,
        angles: Vec3,
        time: f32,
        studio: &StudioScene,
    ) -> Option<ModelEntity> {
        let model = self.models[self.current]?;
        let studio_model = &studio.models[model];
        let sequences = &studio_model.sequences;
        // A finished draw, shot or reload settles into the idle pose.
        let finished_at = sequences.get(self.sequence).and_then(|sequence| {
            let duration = sequence.frame_count as f32 / sequence.fps.max(1.0);
            (time - self.anim_time > duration).then_some(self.anim_time + duration)
        });
        let sequence = if finished_at.is_some() {
            self.kind().idle
        } else {
            self.sequence
        };
        let anim_time = if sequence == self.sequence {
            self.anim_time
        } else {
            finished_at.unwrap_or(time)
        };
        let state = AnimationState {
            sequence,
            frame: 0.0,
            anim_time,
            frame_rate: 1.0,
            ..AnimationState::default()
        };
        let transition = if sequence != self.sequence {
            finished_at.and_then(|finished_at| {
                let weight = 1.0 - (time - finished_at) / SEQUENCE_BLEND_TIME;
                (weight > 0.0).then(|| {
                    let previous_state = AnimationState {
                        sequence: self.sequence,
                        frame: 0.0,
                        anim_time: self.anim_time,
                        frame_rate: 1.0,
                        ..AnimationState::default()
                    };
                    Transition {
                        sequence: self.sequence,
                        frame: sequence_frame(studio_model, &previous_state, finished_at),
                        blending: [0; 2],
                        weight,
                    }
                })
            })
        } else {
            self.previous.and_then(|(previous, previous_time)| {
                let weight = 1.0 - (time - self.blend_started) / SEQUENCE_BLEND_TIME;
                (weight > 0.0).then(|| {
                    let previous_state = AnimationState {
                        sequence: previous,
                        frame: 0.0,
                        anim_time: previous_time,
                        frame_rate: 1.0,
                        ..AnimationState::default()
                    };
                    Transition {
                        sequence: previous,
                        frame: sequence_frame(studio_model, &previous_state, self.blend_started),
                        blending: [0; 2],
                        weight,
                    }
                })
            })
        };
        Some(ModelEntity {
            model,
            origin: eyes,
            // Studio models turn their pitch the other way.
            angles: Vec3::new(-angles.x, angles.y, 0.0),
            skin: 0,
            body: 0,
            state,
            gait: None,
            carried: None,
            transition,
            number: None,
            view_model: true,
            render: Default::default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn weapons() -> Weapons {
        Weapons {
            models: vec![None; KINDS.len()],
            current: 0,
            clips: KINDS.iter().map(|kind| kind.clip).collect(),
            sequence: 0,
            anim_time: 0.0,
            previous: None,
            blend_started: 0.0,
            next_attack: 0.0,
            reload_done: None,
            shots_fired: 0,
            accuracy: 0.2,
            last_fire: 0.0,
            fire_held: false,
            punch: Vec3::ZERO,
            kick_left: false,
            random: FxRandom::default(),
        }
    }

    fn standing() -> Shooter {
        Shooter {
            origin: Vec3::ZERO,
            angles: Vec3::ZERO,
            velocity: Vec3::ZERO,
            ducking: false,
            on_ground: true,
        }
    }

    #[test]
    fn rifles_fire_at_their_rate_and_kick_up() {
        let mut guns = weapons();
        let fire = WeaponInput {
            fire: true,
            ..WeaponInput::default()
        };
        let mut shots = 0;
        let mut time = 0.0;
        while time < 1.0 {
            if matches!(
                guns.update(time, 0.001, fire, &standing()),
                Some(WeaponEvent::Fire { .. })
            ) {
                shots += 1;
            }
            time += 0.001;
        }
        assert_eq!(shots, 11);
        assert_eq!(guns.clip(), Some(19));
        assert!(guns.punch().x < 0.0);
    }

    #[test]
    fn pistols_need_a_press_a_shot() {
        let mut guns = weapons();
        guns.deploy(1, 0.0);
        let fire = WeaponInput {
            fire: true,
            ..WeaponInput::default()
        };
        let mut shots = 0;
        for step in 0..2000 {
            if matches!(
                guns.update(1.0 + step as f32 * 0.001, 0.001, fire, &standing()),
                Some(WeaponEvent::Fire { .. })
            ) {
                shots += 1;
            }
        }
        assert_eq!(shots, 1);
    }

    #[test]
    fn empty_guns_reload() {
        let mut guns = weapons();
        guns.clips[0] = 0;
        let fire = WeaponInput {
            fire: true,
            ..WeaponInput::default()
        };
        assert!(matches!(
            guns.update(1.0, 0.01, fire, &standing()),
            Some(WeaponEvent::Sound { .. })
        ));
        guns.update(4.0, 0.01, WeaponInput::default(), &standing());
        assert_eq!(guns.clip(), Some(30));
    }

    #[test]
    fn knife_swings_play_original_sounds() {
        let mut guns = weapons();
        guns.deploy(2, 0.0);
        let fire = WeaponInput {
            fire: true,
            ..WeaponInput::default()
        };
        assert!(matches!(
            guns.update(1.0, 0.01, fire, &standing()),
            Some(WeaponEvent::Sound {
                name: "weapons/knife_slash1.wav" | "weapons/knife_slash2.wav",
                hit_check: true
            })
        ));
    }
}
