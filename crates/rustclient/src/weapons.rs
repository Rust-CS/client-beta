//! The local player's guns: the model in the hands and its animations,
//! firing, reloading, spread and recoil the way Counter-Strike's weapons
//! work them out. A shot becomes a weapon event like a server's.

use glam::Vec3;
use studio::pose::AnimationState;

use crate::game_files::GameFiles;
use crate::render_fx::FxRandom;
use crate::studio_models::{ModelEntity, StudioScene};
use crate::weapon_events::EventArgs;

/// The local player's entity number.
pub const LOCAL_PLAYER: usize = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spread {
    Rifle,
    Pistol,
    Shotgun,
    Sniper,
    Melee,
}

/// Secondary-fire behaviour (`+attack2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Secondary {
    None,
    Silencer,
    Scope,
    Burst,
    /// Alternate left/right Elite scripts.
    Dual,
    /// Knife stab on `+attack2`.
    Stab,
}

/// Shotgun tube-reload steps (M3 / XM1014).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ReloadPhase {
    #[default]
    None,
    Start,
    Insert,
    After,
}

/// Sequences used while a silencer is attached.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SilencerAnims {
    idle: usize,
    draw: usize,
    reload: usize,
    shoot: &'static [usize],
    shoot_last: Option<usize>,
    attach: usize,
    detach: usize,
    /// Seconds the attach/detach anim blocks firing.
    adjust_time: f32,
}

/// What one kind of weapon is.
#[derive(Debug, Clone, Copy, PartialEq)]
struct WeaponKind {
    view_model: &'static str,
    /// The event script its shots play; none for melee.
    script: Option<&'static str>,
    /// Alternate script when Dual / silenced variants need one.
    script_alt: Option<&'static str>,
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
    /// Knife stab sequences (`Secondary::Stab`).
    stab: Option<&'static [usize]>,
    /// Silencer on/off sequence packs (`Secondary::Silencer`).
    silencer: Option<SilencerAnims>,
    /// Shotgun: start_reload / after_reload sequence indices.
    reload_start: Option<usize>,
    reload_after: Option<usize>,
    /// Shotgun: seconds per shell insert; start/after use fixed CS timings.
    insert_time: Option<f32>,
    spread: Spread,
    secondary: Secondary,
}

macro_rules! gun {
    ($model:expr, $script:expr, $auto:expr, $cycle:expr, $clip:expr, $reload:expr, $speed:expr, $spread:expr, $sec:expr) => {
        WeaponKind {
            view_model: $model,
            script: Some($script),
            script_alt: None,
            automatic: $auto,
            cycle: $cycle,
            clip: $clip,
            reload_time: $reload,
            max_speed: $speed,
            idle: 0,
            draw: 2,
            reload: 1,
            shoot: &[3, 4, 5],
            shoot_last: None,
            stab: None,
            silencer: None,
            reload_start: None,
            reload_after: None,
            insert_time: None,
            spread: $spread,
            secondary: $sec,
        }
    };
}

/// Full CS 1.6 arsenal (offline prediction / free-play). Live play uses the
/// server's viewmodel; this table still drives local fire when not connected.
const KINDS: &[WeaponKind] = &[
    WeaponKind {
        // `shoot` and `shoot2` show three rounds; `shoot3` shows one.
        shoot: &[5],
        shoot_last: Some(6),
        ..gun!(
            "models/v_glock18.mdl",
            "events/glock18.sc",
            false,
            0.15,
            20,
            2.2,
            250.0,
            Spread::Pistol,
            Secondary::Burst
        )
    },
    WeaponKind {
        view_model: "models/v_usp.mdl",
        script: Some("events/usp.sc"),
        script_alt: None,
        automatic: false,
        cycle: 0.15,
        clip: 12,
        reload_time: 2.7,
        max_speed: 250.0,
        // Unsilenced defaults; silenced pack below.
        idle: 8,
        draw: 14,
        reload: 13,
        shoot: &[9, 10, 11],
        shoot_last: Some(12),
        stab: None,
        silencer: Some(SilencerAnims {
            idle: 0,
            draw: 6,
            reload: 5,
            shoot: &[1, 2, 3],
            shoot_last: Some(4),
            attach: 7,
            detach: 15,
            adjust_time: 3.0,
        }),
        reload_start: None,
        reload_after: None,
        insert_time: None,
        spread: Spread::Pistol,
        secondary: Secondary::Silencer,
    },
    gun!(
        "models/v_p228.mdl",
        "events/p228.sc",
        false,
        0.15,
        13,
        2.7,
        250.0,
        Spread::Pistol,
        Secondary::None
    ),
    gun!(
        "models/v_deagle.mdl",
        "events/deagle.sc",
        false,
        0.225,
        7,
        2.2,
        250.0,
        Spread::Pistol,
        Secondary::None
    ),
    gun!(
        "models/v_fiveseven.mdl",
        "events/fiveseven.sc",
        false,
        0.15,
        20,
        2.7,
        250.0,
        Spread::Pistol,
        Secondary::None
    ),
    WeaponKind {
        view_model: "models/v_elite.mdl",
        script: Some("events/elite_right.sc"),
        script_alt: Some("events/elite_left.sc"),
        automatic: false,
        cycle: 0.12,
        clip: 30,
        reload_time: 4.5,
        max_speed: 250.0,
        idle: 0,
        draw: 2,
        reload: 1,
        shoot: &[3, 4],
        shoot_last: None,
        stab: None,
        silencer: None,
        reload_start: None,
        reload_after: None,
        insert_time: None,
        spread: Spread::Pistol,
        secondary: Secondary::Dual,
    },
    gun!(
        "models/v_mac10.mdl",
        "events/mac10.sc",
        true,
        0.07,
        30,
        3.15,
        250.0,
        Spread::Rifle,
        Secondary::None
    ),
    gun!(
        "models/v_tmp.mdl",
        "events/tmp.sc",
        true,
        0.07,
        30,
        2.15,
        250.0,
        Spread::Rifle,
        Secondary::None
    ),
    gun!(
        "models/v_mp5.mdl",
        "events/mp5n.sc",
        true,
        0.08,
        30,
        2.65,
        250.0,
        Spread::Rifle,
        Secondary::None
    ),
    gun!(
        "models/v_ump45.mdl",
        "events/ump45.sc",
        true,
        0.105,
        25,
        3.5,
        250.0,
        Spread::Rifle,
        Secondary::None
    ),
    gun!(
        "models/v_p90.mdl",
        "events/p90.sc",
        true,
        0.07,
        50,
        3.4,
        245.0,
        Spread::Rifle,
        Secondary::None
    ),
    gun!(
        "models/v_ak47.mdl",
        "events/ak47.sc",
        true,
        0.0955,
        30,
        2.45,
        221.0,
        Spread::Rifle,
        Secondary::None
    ),
    WeaponKind {
        view_model: "models/v_m4a1.mdl",
        script: Some("events/m4a1.sc"),
        script_alt: None,
        automatic: true,
        cycle: 0.0875,
        clip: 30,
        reload_time: 3.05,
        max_speed: 230.0,
        idle: 7,
        draw: 12,
        reload: 11,
        shoot: &[8, 9, 10],
        shoot_last: None,
        stab: None,
        silencer: Some(SilencerAnims {
            idle: 0,
            draw: 5,
            reload: 4,
            shoot: &[1, 2, 3],
            shoot_last: None,
            attach: 6,
            detach: 13,
            adjust_time: 2.0,
        }),
        reload_start: None,
        reload_after: None,
        insert_time: None,
        spread: Spread::Rifle,
        secondary: Secondary::Silencer,
    },
    gun!(
        "models/v_galil.mdl",
        "events/galil.sc",
        true,
        0.09,
        35,
        2.45,
        240.0,
        Spread::Rifle,
        Secondary::None
    ),
    gun!(
        "models/v_famas.mdl",
        "events/famas.sc",
        true,
        0.09,
        25,
        3.3,
        240.0,
        Spread::Rifle,
        Secondary::Burst
    ),
    gun!(
        "models/v_aug.mdl",
        "events/aug.sc",
        true,
        0.09,
        30,
        3.3,
        240.0,
        Spread::Rifle,
        Secondary::Scope
    ),
    gun!(
        "models/v_sg552.mdl",
        "events/sg552.sc",
        true,
        0.09,
        30,
        3.0,
        235.0,
        Spread::Rifle,
        Secondary::Scope
    ),
    gun!(
        "models/v_scout.mdl",
        "events/scout.sc",
        false,
        1.25,
        10,
        2.0,
        260.0,
        Spread::Sniper,
        Secondary::Scope
    ),
    gun!(
        "models/v_awp.mdl",
        "events/awp.sc",
        false,
        1.45,
        10,
        2.5,
        210.0,
        Spread::Sniper,
        Secondary::Scope
    ),
    gun!(
        "models/v_g3sg1.mdl",
        "events/g3sg1.sc",
        true,
        0.25,
        20,
        4.6,
        210.0,
        Spread::Sniper,
        Secondary::Scope
    ),
    gun!(
        "models/v_sg550.mdl",
        "events/sg550.sc",
        true,
        0.25,
        30,
        3.35,
        210.0,
        Spread::Sniper,
        Secondary::Scope
    ),
    WeaponKind {
        view_model: "models/v_m3.mdl",
        script: Some("events/m3.sc"),
        script_alt: None,
        automatic: false,
        cycle: 0.875,
        clip: 8,
        reload_time: 0.45,
        max_speed: 230.0,
        idle: 0,
        draw: 6,
        reload: 3,
        shoot: &[1, 2],
        shoot_last: None,
        stab: None,
        silencer: None,
        reload_start: Some(5),
        reload_after: Some(4),
        insert_time: Some(0.45),
        spread: Spread::Shotgun,
        secondary: Secondary::None,
    },
    WeaponKind {
        view_model: "models/v_xm1014.mdl",
        script: Some("events/xm1014.sc"),
        script_alt: None,
        automatic: true,
        cycle: 0.25,
        clip: 7,
        reload_time: 0.3,
        max_speed: 240.0,
        idle: 0,
        draw: 6,
        reload: 3,
        shoot: &[1, 2],
        shoot_last: None,
        stab: None,
        silencer: None,
        reload_start: Some(5),
        reload_after: Some(4),
        insert_time: Some(0.3),
        spread: Spread::Shotgun,
        secondary: Secondary::None,
    },
    gun!(
        "models/v_m249.mdl",
        "events/m249.sc",
        true,
        0.08,
        100,
        4.7,
        220.0,
        Spread::Rifle,
        Secondary::None
    ),
    WeaponKind {
        view_model: "models/v_knife.mdl",
        script: None,
        script_alt: None,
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
        stab: Some(&[4, 5]),
        silencer: None,
        reload_start: None,
        reload_after: None,
        insert_time: None,
        spread: Spread::Melee,
        secondary: Secondary::Stab,
    },
];

/// Start-reload wait before the first shell (CS M3/XM1014).
const SHOTGUN_START_TIME: f32 = 0.55;
/// After-reload (pump) hold before idle.
const SHOTGUN_AFTER_TIME: f32 = 1.5;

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
    /// Secondary fire (`+attack2`): silencer / scope / burst toggle.
    pub secondary: bool,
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
    next_attack: f32,
    reload_done: Option<f32>,
    /// Shotgun shell-reload state machine.
    reload_phase: ReloadPhase,
    reload_next: Option<f32>,
    /// Shots in the current burst.
    shots_fired: u32,
    /// Rifles: how far off the shots go; pistols: how true they stay.
    accuracy: f32,
    last_fire: Option<f32>,
    fire_held: bool,
    secondary_held: bool,
    /// True once a finished shoot/reload has settled into an idle.
    settled_idle: bool,
    /// The view kick, pitch and yaw in degrees.
    punch: Vec3,
    /// Which way the recoil pulls sideways.
    kick_left: bool,
    /// Silencer attached / scoped in / burst mode for the active weapon.
    mode_on: bool,
    stored_modes: [bool; KINDS.len()],
    /// Elite: next shot uses the left script.
    elite_left: bool,
    /// Burst shots still queued (Glock/FAMAS).
    burst_left: u32,
    random: FxRandom,
}

impl Weapons {
    pub fn count() -> usize {
        KINDS.len()
    }

    /// True while a scope secondary is active (FOV should drop).
    pub fn scoped(&self) -> bool {
        self.mode_on && self.kind().secondary == Secondary::Scope
    }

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
            next_attack: 0.0,
            reload_done: None,
            reload_phase: ReloadPhase::None,
            reload_next: None,
            shots_fired: 0,
            accuracy: 0.2,
            last_fire: None,
            fire_held: false,
            secondary_held: false,
            settled_idle: false,
            punch: Vec3::ZERO,
            kick_left: false,
            mode_on: false,
            stored_modes: [false; KINDS.len()],
            elite_left: false,
            burst_left: 0,
            random: FxRandom::default(),
        };
        // Default to AK for free-play feel.
        let ak = KINDS
            .iter()
            .position(|k| k.view_model.contains("ak47"))
            .unwrap_or(0);
        weapons.deploy(ak, 0.0);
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

    /// Studio body value: silencer bodygroup bit when attached.
    pub fn body(&self) -> i32 {
        if self.mode_on && self.kind().secondary == Secondary::Silencer {
            1
        } else {
            0
        }
    }

    fn idle_seq(&self) -> usize {
        if self.mode_on
            && let Some(sil) = self.kind().silencer
        {
            sil.idle
        } else {
            self.kind().idle
        }
    }

    fn draw_seq(&self) -> usize {
        if self.mode_on
            && let Some(sil) = self.kind().silencer
        {
            sil.draw
        } else {
            self.kind().draw
        }
    }

    fn reload_seq(&self) -> usize {
        if self.mode_on
            && let Some(sil) = self.kind().silencer
        {
            sil.reload
        } else {
            self.kind().reload
        }
    }

    fn shoot_seqs(&self) -> &'static [usize] {
        if self.mode_on
            && let Some(sil) = self.kind().silencer
        {
            sil.shoot
        } else {
            self.kind().shoot
        }
    }

    fn shoot_last_seq(&self) -> Option<usize> {
        if self.mode_on
            && let Some(sil) = self.kind().silencer
        {
            sil.shoot_last
        } else {
            self.kind().shoot_last
        }
    }

    fn deploy(&mut self, slot: usize, time: f32) -> Option<WeaponEvent> {
        self.current = slot;
        self.mode_on = self.stored_modes[slot];
        self.play(self.draw_seq(), time);
        self.next_attack = time + DRAW_TIME;
        self.reload_done = None;
        self.reload_phase = ReloadPhase::None;
        self.reload_next = None;
        self.shots_fired = 0;
        self.last_fire = None;
        self.fire_held = false;
        self.elite_left = false;
        self.burst_left = 0;
        self.secondary_held = false;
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
        self.sequence = sequence;
        self.anim_time = time;
        self.settled_idle = false;
    }

    fn pick_idle(&mut self, sequence_count: usize) -> usize {
        let base = self.idle_seq();
        let alt = base + 1;
        // Randomly fidget with idle+1 when that slot is not a combat anim.
        if alt < sequence_count {
            let combat = self.shoot_seqs().contains(&alt)
                || self.shoot_last_seq() == Some(alt)
                || alt == self.reload_seq()
                || alt == self.draw_seq()
                || self.kind().reload_start == Some(alt)
                || self.kind().reload_after == Some(alt)
                || self
                    .kind()
                    .silencer
                    .is_some_and(|s| s.attach == alt || s.detach == alt)
                || self.kind().stab.is_some_and(|s| s.contains(&alt));
            if !combat && self.random.long(0, 1) == 1 {
                return alt;
            }
        }
        base
    }

    fn cancel_reload(&mut self) {
        self.reload_done = None;
        self.reload_phase = ReloadPhase::None;
        self.reload_next = None;
    }

    fn begin_reload(&mut self, time: f32) {
        let kind = self.kind();
        if kind.reload_start.is_some() {
            self.play(kind.reload_start.unwrap_or(kind.reload), time);
            self.reload_phase = ReloadPhase::Start;
            self.reload_next = Some(time + SHOTGUN_START_TIME);
            self.next_attack = time + SHOTGUN_START_TIME;
            self.reload_done = None;
        } else {
            self.play(self.reload_seq(), time);
            self.reload_done = Some(time + kind.reload_time);
            self.next_attack = time + kind.reload_time;
            self.reload_phase = ReloadPhase::None;
            self.reload_next = None;
        }
        self.shots_fired = 0;
    }

    fn tick_shotgun_reload(&mut self, time: f32, input: WeaponInput) {
        let kind = self.kind();
        let Some(insert_time) = kind.insert_time else {
            return;
        };
        // Interrupt shell reload with fire once at least one shell is in.
        if input.fire
            && self.clips[self.current] > 0
            && matches!(
                self.reload_phase,
                ReloadPhase::Start | ReloadPhase::Insert | ReloadPhase::After
            )
        {
            self.cancel_reload();
            return;
        }
        let Some(next) = self.reload_next else {
            return;
        };
        if time < next {
            return;
        }
        match self.reload_phase {
            ReloadPhase::Start => {
                self.play(kind.reload, time);
                self.reload_phase = ReloadPhase::Insert;
                self.reload_next = Some(time + insert_time);
                self.next_attack = time + insert_time;
            }
            ReloadPhase::Insert => {
                self.clips[self.current] = (self.clips[self.current] + 1).min(kind.clip);
                if self.clips[self.current] >= kind.clip {
                    // Tube full: after_reload (pump) then idle.
                    if let Some(after) = kind.reload_after {
                        self.play(after, time);
                        self.reload_phase = ReloadPhase::After;
                        self.reload_next = Some(time + SHOTGUN_AFTER_TIME);
                        self.next_attack = time + SHOTGUN_AFTER_TIME;
                    } else {
                        self.cancel_reload();
                    }
                } else {
                    // Another shell.
                    self.play(kind.reload, time);
                    self.reload_phase = ReloadPhase::Insert;
                    self.reload_next = Some(time + insert_time);
                    self.next_attack = time + insert_time;
                }
            }
            ReloadPhase::After => {
                self.cancel_reload();
            }
            ReloadPhase::None => {}
        }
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
        self.tick_shotgun_reload(time, input);

        let kind = self.kind();
        let secondary_pressed = input.secondary && !self.secondary_held;
        self.secondary_held = input.secondary;

        if secondary_pressed && time >= self.next_attack {
            match kind.secondary {
                Secondary::Silencer => {
                    if let Some(sil) = kind.silencer {
                        self.mode_on = !self.mode_on;
                        self.stored_modes[self.current] = self.mode_on;
                        let seq = if self.mode_on { sil.attach } else { sil.detach };
                        self.play(seq, time);
                        self.next_attack = time + sil.adjust_time;
                        self.cancel_reload();
                    }
                    return None;
                }
                Secondary::Scope | Secondary::Burst => {
                    self.mode_on = !self.mode_on;
                    if kind.secondary == Secondary::Burst {
                        self.stored_modes[self.current] = self.mode_on;
                    }
                    self.next_attack = time + 0.3;
                    return None;
                }
                Secondary::Stab | Secondary::Dual | Secondary::None => {}
            }
        }

        let shotgun_reloading = self.reload_phase != ReloadPhase::None;
        if input.reload
            && !shotgun_reloading
            && self.reload_done.is_none()
            && kind.clip > 0
            && self.clips[self.current] < kind.clip
            && time >= self.next_attack
        {
            self.begin_reload(time);
        }

        let stabbing = kind.secondary == Secondary::Stab && input.secondary;
        // Continue a burst without holding fire.
        let bursting = self.burst_left > 0;
        if !input.fire && !stabbing && !bursting {
            self.fire_held = false;
            // A burst ends once the trigger is let go.
            if self.last_fire.is_none_or(|last| time - last > 0.4) {
                self.shots_fired = 0;
            }
            return None;
        }
        if shotgun_reloading {
            return None;
        }
        if time < self.next_attack || (self.fire_held && !kind.automatic && !bursting && !stabbing)
        {
            return None;
        }
        if kind.clip > 0 && self.clips[self.current] == 0 {
            // An empty gun clicks, then reloads by itself.
            if self.reload_done.is_none() && self.reload_phase == ReloadPhase::None {
                self.begin_reload(time);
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

        let continuing = self.fire_held;
        self.fire_held = true;
        if stabbing {
            let stabs = kind.stab.unwrap_or(kind.shoot);
            let pick = self.random.long(0, stabs.len() as i32 - 1) as usize;
            self.play(stabs[pick], time);
            self.next_attack = time + 1.0;
            self.last_fire = Some(time);
            return Some(WeaponEvent::Sound {
                name: crate::effects::knife_stab_sound(),
                hit_check: true,
            });
        }

        let frame_lateness = if continuing && kind.automatic {
            (time - self.next_attack).clamp(0.0, frame_time)
        } else {
            0.0
        };
        self.next_attack = time + kind.cycle - frame_lateness;
        let shoots = self.shoot_seqs();
        let pick = self.random.long(0, shoots.len() as i32 - 1) as usize;
        let last = kind.clip > 0 && self.clips[self.current] == 1;
        let sequence = match self.shoot_last_seq() {
            Some(sequence) if last => sequence,
            _ => shoots[pick],
        };
        self.play(sequence, time);

        if kind.spread == Spread::Melee {
            self.last_fire = Some(time);
            let sounds = crate::effects::knife_slash_sounds();
            let name = sounds[self.random.long(0, sounds.len() as i32 - 1) as usize];
            return Some(WeaponEvent::Sound {
                name,
                hit_check: true,
            });
        }

        let silenced = self.mode_on && kind.secondary == Secondary::Silencer;
        let script = if kind.secondary == Secondary::Dual {
            self.elite_left = !self.elite_left;
            if self.elite_left {
                kind.script_alt.or(kind.script)?
            } else {
                kind.script?
            }
        } else {
            kind.script?
        };
        self.clips[self.current] -= 1;
        self.shots_fired += 1;
        if kind.secondary == Secondary::Burst && self.mode_on {
            if self.burst_left == 0 {
                self.burst_left = 2; // two more after this one
            } else {
                self.burst_left -= 1;
            }
        }
        let spread = self.spread(shooter, time);
        self.last_fire = Some(time);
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
                bool_params: crate::weapon_events::ShotFlags {
                    empty: last,
                    silenced,
                }
                .event_bools(script),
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
                if let Some(last) = self.last_fire {
                    let recovered = time - last;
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
            Spread::Shotgun => {
                if !shooter.on_ground {
                    0.075
                } else if speed > 140.0 {
                    0.05
                } else {
                    0.04
                }
            }
            Spread::Sniper => {
                let scoped = self.mode_on;
                if !shooter.on_ground {
                    if scoped { 0.05 } else { 0.2 }
                } else if speed > 140.0 {
                    if scoped { 0.02 } else { 0.1 }
                } else if scoped {
                    0.001
                } else {
                    0.04
                }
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
            Spread::Shotgun => self.punch.x -= 4.0,
            Spread::Sniper => self.punch.x -= if self.mode_on { 2.0 } else { 3.5 },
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
        &mut self,
        eyes: Vec3,
        angles: Vec3,
        time: f32,
        studio: &StudioScene,
        right_hand: bool,
    ) -> Option<ModelEntity> {
        let model = self.models[self.current]?;
        let studio_model = &studio.models[model];
        let sequences = &studio_model.sequences;
        let reloading = self.reload_done.is_some() || self.reload_phase != ReloadPhase::None;
        // A finished draw, shot or reload settles into a (possibly fidget) idle.
        let finished_at = sequences.get(self.sequence).and_then(|sequence| {
            let duration = sequence.frame_count as f32 / sequence.fps.max(1.0);
            (time - self.anim_time > duration).then_some(self.anim_time + duration)
        });
        if let Some(finished_at) = finished_at
            && !reloading
            && !self.settled_idle
        {
            self.sequence = self.pick_idle(sequences.len());
            self.anim_time = finished_at;
            self.settled_idle = true;
        }
        let state = AnimationState {
            sequence: self.sequence,
            frame: 0.0,
            anim_time: self.anim_time,
            frame_rate: 1.0,
            ..AnimationState::default()
        };
        Some(ModelEntity {
            model,
            origin: eyes,
            // Studio models turn their pitch the other way.
            angles: Vec3::new(-angles.x, angles.y, 0.0),
            skin: 0,
            body: self.body(),
            state,
            gait: None,
            carried: None,
            worn: Vec::new(),
            transition: None,
            number: None,
            starts: None,
            view_model: true,
            mirror_view: right_hand
                != crate::demo_player::built_right_handed(self.kind().view_model),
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
            next_attack: 0.0,
            reload_done: None,
            reload_phase: ReloadPhase::None,
            reload_next: None,
            shots_fired: 0,
            accuracy: 0.2,
            last_fire: None,
            fire_held: false,
            secondary_held: false,
            settled_idle: false,
            punch: Vec3::ZERO,
            kick_left: false,
            mode_on: false,
            stored_modes: [false; KINDS.len()],
            elite_left: false,
            burst_left: 0,
            random: FxRandom::default(),
        }
    }

    fn slot(name: &str) -> usize {
        KINDS
            .iter()
            .position(|kind| kind.view_model.contains(name))
            .unwrap()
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
        guns.deploy(slot("ak47"), 0.0);
        let fire = WeaponInput {
            fire: true,
            ..WeaponInput::default()
        };
        let mut shots = 0;
        let mut time = 1.0;
        while time < 2.0 {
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
        guns.deploy(slot("usp"), 0.0);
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
        guns.deploy(slot("ak47"), 0.0);
        guns.clips[guns.current] = 0;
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
        guns.deploy(slot("knife"), 0.0);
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

    #[test]
    fn knife_secondary_stabs() {
        let mut guns = weapons();
        guns.deploy(slot("knife"), 0.0);
        let stab = WeaponInput {
            secondary: true,
            ..WeaponInput::default()
        };
        assert!(matches!(
            guns.update(1.0, 0.01, stab, &standing()),
            Some(WeaponEvent::Sound {
                name: "weapons/knife_stab.wav",
                hit_check: true
            })
        ));
        assert!(guns.sequence == 4 || guns.sequence == 5);
    }

    #[test]
    fn pistol_accuracy_recovers_using_the_previous_round_timestamp() {
        let mut guns = weapons();
        guns.deploy(slot("usp"), 0.0);
        let fire = WeaponInput {
            fire: true,
            ..WeaponInput::default()
        };
        guns.update(1.0, 0.01, fire, &standing()).unwrap();
        let initial = guns.accuracy;
        guns.update(1.08, 0.01, WeaponInput::default(), &standing());
        guns.update(1.16, 0.01, fire, &standing()).unwrap();
        assert!(guns.accuracy < initial);
        guns.update(1.5, 0.01, WeaponInput::default(), &standing());
        guns.update(1.8, 0.01, fire, &standing()).unwrap();
        assert!((guns.accuracy - initial).abs() < 0.001);
    }

    #[test]
    fn automatic_fire_does_not_lose_its_fractional_cadence_every_frame() {
        let mut guns = weapons();
        guns.deploy(slot("m4a1"), 0.0);
        let fire = WeaponInput {
            fire: true,
            ..WeaponInput::default()
        };
        let step = 1.0 / 60.0;
        let shots = (0..60)
            .filter(|frame| {
                guns.update(1.0 + *frame as f32 * step, step, fire, &standing())
                    .is_some()
            })
            .count();
        assert_eq!(shots, 12);
    }

    #[test]
    fn m4a1_keeps_its_silencer_across_switches_and_encodes_each_fire_mode() {
        let mut guns = weapons();
        let m4a1 = slot("m4a1");
        guns.deploy(m4a1, 0.0);
        let fire = WeaponInput {
            fire: true,
            ..WeaponInput::default()
        };
        let secondary = WeaponInput {
            secondary: true,
            ..WeaponInput::default()
        };

        let Some(WeaponEvent::Fire { args, .. }) = guns.update(1.0, 0.01, fire, &standing()) else {
            panic!("unsilenced M4A1 should fire");
        };
        assert_eq!(args.bool_params, [false, false]);
        assert!((8..=10).contains(&guns.sequence));

        assert!(guns.update(2.0, 0.01, secondary, &standing()).is_none());
        assert_eq!(guns.sequence, 6);
        assert!(guns.update(3.0, 0.01, fire, &standing()).is_none());

        guns.deploy(slot("knife"), 4.0);
        guns.deploy(m4a1, 5.0);
        assert_eq!(guns.sequence, 5);
        let Some(WeaponEvent::Fire { args, .. }) = guns.update(6.0, 0.01, fire, &standing()) else {
            panic!("silenced M4A1 should fire");
        };
        assert_eq!(args.bool_params, [true, false]);
        assert!((1..=3).contains(&guns.sequence));

        guns.update(7.0, 0.01, secondary, &standing());
        assert_eq!(guns.sequence, 13);
        assert!(guns.update(8.0, 0.01, fire, &standing()).is_none());
        let Some(WeaponEvent::Fire { args, .. }) = guns.update(9.0, 0.01, fire, &standing()) else {
            panic!("M4A1 should fire after detaching the silencer");
        };
        assert_eq!(args.bool_params, [false, false]);
        assert!((8..=10).contains(&guns.sequence));
    }

    #[test]
    fn usp_silencer_toggles_body_and_anim() {
        let mut guns = weapons();
        guns.deploy(slot("usp"), 0.0);
        assert_eq!(guns.body(), 0);
        let secondary = WeaponInput {
            secondary: true,
            ..WeaponInput::default()
        };
        assert!(guns.update(1.0, 0.01, secondary, &standing()).is_none());
        assert!(guns.mode_on);
        assert_eq!(guns.body(), 1);
        assert_eq!(guns.sequence, 7); // add_silencer
    }
}
