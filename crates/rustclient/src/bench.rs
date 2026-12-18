//! `--check --bench SECONDS`: plays a demo or a map in real time into an
//! offscreen target and reports where the frames went.

use std::error::Error;
use std::time::{Duration, Instant};

use protocol::client::{Client, Event};

use crate::app::{MapState, Scene, write_ppm};
use crate::camera::Camera;
use crate::game_files::GameFiles;
use crate::live_hud::LiveHud;
use crate::perf::{self, Counter, Stage};
use crate::renderer::{Output, Renderer};

/// Dropped from the report: pipelines, caches and the jump to `--at`.
const WARM_UP: Duration = Duration::from_secs(2);
const SLOW_FRAMES_MS: [f32; 3] = [10.0, 16.7, 25.0];

pub struct Options<'a> {
    pub size: [u32; 2],
    /// Map or demo time to start at.
    pub start: f32,
    pub seconds: f32,
    pub shot: Option<&'a str>,
}

struct Sample {
    time: Duration,
    frame: perf::Frame,
}

/// Hands the HUD what a live session would: demos play without one, and
/// server menus, chat and messages are what a busy server's frames go to.
pub fn feed_hud(hud: &mut LiveHud, event: &Event, client: &Client) {
    match event {
        Event::UserMessage { name, data } if name == "WeaponList" => {
            if let Some((id, weapon)) = crate::live::parse_weapon_list(data) {
                hud.register_weapon(id, &weapon);
                hud.set_weapon_meta(id, &weapon.name, weapon.ammo_type);
            }
        }
        Event::UserMessage { name, data } => {
            hud.user_message(name, data, client);
            hud.pending_console.clear();
            hud.pending_sounds.clear();
        }
        Event::TempEntity(te) => {
            if let Some(text) = &te.text {
                hud.timed_text(text.clone());
            }
        }
        Event::DirectorMessage(message) => hud.director_text(message.clone()),
        Event::CenterPrint(text) => hud.print(text, true),
        _ => {}
    }
}

pub fn run(
    scene: Scene,
    mut map: MapState,
    mut camera: Camera,
    files: &GameFiles,
    options: &Options,
) -> Result<(), Box<dyn Error>> {
    let [width, height] = options.size;
    let mut renderer = pollster::block_on(Renderer::new(
        Output::Offscreen { width, height },
        &scene,
        &map,
    ))?;
    drop(scene);
    if map.demo.is_some() {
        let mut hud = LiveHud::new(files);
        hud.sync_language(files, &map.settings.borrow().i18n);
        map.demo_hud = Some(hud);
    }
    perf::enable();

    let began = Instant::now();
    let end = WARM_UP + Duration::from_secs_f32(options.seconds);
    let mut samples = Vec::new();
    loop {
        let start = Instant::now();
        let elapsed = start - began;
        if elapsed >= end {
            break;
        }
        let seconds = map.update(options.start + elapsed.as_secs_f32(), &mut camera);
        map.render(&mut renderer, &camera, seconds);
        {
            let _timer = perf::stage(Stage::GpuWait);
            renderer.finish()?;
        }
        let sample = Sample {
            time: start.elapsed(),
            frame: perf::take(),
        };
        if elapsed >= WARM_UP {
            samples.push(sample);
        }
    }
    report(&samples, options.size);

    if let Some(path) = options.shot {
        let (pixels, size) = renderer.read_offscreen()?;
        write_ppm(path, &pixels, size)?;
        println!("saved the last frame to {path}");
    }
    Ok(())
}

/// The value below which `share` of the sorted values lie.
fn percentile(sorted: &[f32], share: f32) -> f32 {
    let last = sorted.len().saturating_sub(1);
    let index = (last as f32 * share).round() as usize;
    sorted.get(index).copied().unwrap_or(0.0)
}

struct Spread {
    mean: f32,
    p50: f32,
    p99: f32,
    max: f32,
}

impl Spread {
    fn of(values: impl Iterator<Item = f32>) -> Self {
        let mut values: Vec<f32> = values.collect();
        values.sort_by(f32::total_cmp);
        Spread {
            mean: values.iter().sum::<f32>() / values.len().max(1) as f32,
            p50: percentile(&values, 0.5),
            p99: percentile(&values, 0.99),
            max: values.last().copied().unwrap_or(0.0),
        }
    }

    fn print(&self, label: &str, digits: usize) {
        println!(
            "{label:<24}{:>10.digits$}{:>10.digits$}{:>10.digits$}{:>10.digits$}",
            self.mean, self.p50, self.p99, self.max
        );
    }
}

fn report(samples: &[Sample], [width, height]: [u32; 2]) {
    if samples.is_empty() {
        println!("bench: no frames after the warm up");
        return;
    }
    let ms = |time: Duration| time.as_secs_f32() * 1000.0;
    let total = Spread::of(samples.iter().map(|sample| ms(sample.time)));
    println!(
        "bench: {} frames at {width}x{height}, {:.0} FPS",
        samples.len(),
        1000.0 / total.mean
    );
    println!(
        "{:<24}{:>10}{:>10}{:>10}{:>10}",
        "ms", "mean", "p50", "p99", "max"
    );
    total.print("frame", 2);
    for stage in Stage::ALL {
        Spread::of(
            samples
                .iter()
                .map(|sample| ms(sample.frame.stages[stage as usize])),
        )
        .print(stage.label(), 2);
    }
    Spread::of(samples.iter().map(|sample| {
        let staged: Duration = sample.frame.stages.iter().sum();
        ms(sample.time.saturating_sub(staged))
    }))
    .print("the rest", 2);
    for counter in Counter::ALL {
        Spread::of(
            samples
                .iter()
                .map(|sample| sample.frame.counters[counter as usize] as f32),
        )
        .print(counter.label(), 1);
    }
    for limit in SLOW_FRAMES_MS {
        let slow = samples
            .iter()
            .filter(|sample| ms(sample.time) > limit)
            .count();
        println!(
            "frames over {limit} ms: {:.1}%",
            slow as f32 * 100.0 / samples.len() as f32
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spread_reports_the_tail() {
        let spread = Spread::of((1..=101).rev().map(|value| value as f32));
        assert_eq!(spread.mean, 51.0);
        assert_eq!(spread.p50, 51.0);
        assert_eq!(spread.p99, 100.0);
        assert_eq!(spread.max, 101.0);
    }
}
