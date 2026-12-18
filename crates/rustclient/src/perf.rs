//! Frame timings for `--bench`. Off, as in the game, a stage costs one
//! thread-local read.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Messages,
    Entities,
    Bones,
    Effects,
    HudBuild,
    HudUpload,
    SceneUpload,
    Record,
    Submit,
    GpuWait,
}

impl Stage {
    pub const ALL: [Stage; 10] = [
        Stage::Messages,
        Stage::Entities,
        Stage::Bones,
        Stage::Effects,
        Stage::HudBuild,
        Stage::HudUpload,
        Stage::SceneUpload,
        Stage::Record,
        Stage::Submit,
        Stage::GpuWait,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Stage::Messages => "messages",
            Stage::Entities => "entities",
            Stage::Bones => "model bones and light",
            Stage::Effects => "particles and decals",
            Stage::HudBuild => "HUD build",
            Stage::HudUpload => "HUD upload",
            Stage::SceneUpload => "scene upload",
            Stage::Record => "command recording",
            Stage::Submit => "submit",
            Stage::GpuWait => "GPU wait",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Counter {
    HudRects,
    SpriteQuads,
    Models,
    LightmapBakes,
}

impl Counter {
    pub const ALL: [Counter; 4] = [
        Counter::HudRects,
        Counter::SpriteQuads,
        Counter::Models,
        Counter::LightmapBakes,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Counter::HudRects => "HUD rects",
            Counter::SpriteQuads => "sprite quads",
            Counter::Models => "models",
            Counter::LightmapBakes => "lightmap bakes",
        }
    }
}

/// What one frame spent and drew, by `Stage` and `Counter` order.
#[derive(Debug, Default, Clone, Copy)]
pub struct Frame {
    pub stages: [Duration; Stage::ALL.len()],
    pub counters: [usize; Counter::ALL.len()],
}

thread_local! {
    static ENABLED: Cell<bool> = const { Cell::new(false) };
    static FRAME: RefCell<Frame> = RefCell::default();
}

/// Starts collecting on this thread.
pub fn enable() {
    ENABLED.set(true);
}

/// Times `stage` until the guard is dropped.
#[must_use]
pub fn stage(stage: Stage) -> Timer {
    Timer(ENABLED.get().then(|| (stage, Instant::now())))
}

pub struct Timer(Option<(Stage, Instant)>);

impl Drop for Timer {
    fn drop(&mut self) {
        if let Some((stage, start)) = self.0 {
            let elapsed = start.elapsed();
            FRAME.with_borrow_mut(|frame| frame.stages[stage as usize] += elapsed);
        }
    }
}

pub fn count(counter: Counter, amount: usize) {
    if ENABLED.get() {
        FRAME.with_borrow_mut(|frame| frame.counters[counter as usize] += amount);
    }
}

/// The frame collected since the last call.
pub fn take() -> Frame {
    FRAME.take()
}
