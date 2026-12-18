//! The Network page: the connection settings on the left, each beside what
//! the analyzer suggests, and the live measurement on the right.

use super::*;
use crate::net_analyzer::{Advice, Analyzer, Failure, Grade, Note};
use i18n::Key;
use std::time::Instant;

/// One id per entry, in `FIELDS` order.
pub const FIELD_BASE: usize = 3430;
pub const FIELD_LAST: usize = FIELD_BASE + FIELDS.len() - 1;
pub const ANALYZE: usize = 3434;
pub const USE_ADVICE: usize = 3435;
pub const AUTO: usize = 3436;

pub const FIELDS: [(&str, Key); 4] = [
    ("rate", Key::NetworkRate),
    ("cl_updaterate", Key::NetworkUpdaterate),
    ("cl_cmdrate", Key::NetworkCmdrate),
    ("ex_interp", Key::NetworkInterp),
];

const GOOD: Color = [120, 200, 90, 255];
const FAIR: Color = [255, 176, 0, 255];
const BAD: Color = [230, 90, 70, 255];

/// The suggested settings as the cvars take them, in `FIELDS` order.
pub fn suggested(advice: &Advice) -> [String; 4] {
    [
        advice.rate.to_string(),
        advice.updaterate.to_string(),
        advice.cmdrate.to_string(),
        format!("{:.3}", advice.interp),
    ]
}

/// Draws the page and returns where the entry being typed in goes.
pub fn draw(
    ui: &mut Widgets<'_>,
    content: Rect,
    draft: &Settings,
    net: &Analyzer,
    editing: &str,
    catalog: &i18n::Catalog,
) -> Option<Rect> {
    let now = Instant::now();
    let left = content.x + 16.0;
    let top = content.y + 10.0;
    let automatic = draft.get("net_auto") == "1";
    // With `net_auto` the arrows show what is in force.
    let playing = net.session.filter(|_| automatic);
    let advice = playing
        .or_else(|| net.report.as_ref().map(|report| report.advice))
        .map(|advice| suggested(&advice));
    let mut field = None;
    let in_force = playing.is_some();
    for (index, (key, label)) in FIELDS.into_iter().enumerate() {
        let y = top + index as f32 * 42.0;
        caption(ui, rect(left, y, 190.0, 20.0), catalog.t(label), GRAY);
        let entry = rect(left, y + 20.0, 104.0, 22.0);
        if editing == key {
            field = Some(entry);
        } else {
            ui.text_entry(FIELD_BASE + index, entry, "");
            let text = rect(entry.x + 5.0, entry.y, entry.w - 10.0, entry.h);
            ui.label(text, draft.get(key), Role::Normal);
        }
        if let Some(advice) = &advice {
            let same = draft.number(key) == advice[index].parse().unwrap_or(f32::NAN);
            let text = format!("-> {}", advice[index]);
            let color = if same || in_force { GOOD } else { GOLD };
            caption(ui, rect(left + 112.0, y + 21.0, 82.0, 20.0), &text, color);
        }
    }
    draw_check(
        ui,
        AUTO,
        rect(left, top + 170.0, 190.0, 20.0),
        catalog.t(Key::NetworkAuto),
        automatic,
        true,
    );
    if advice.is_some() {
        ui.button(
            USE_ADVICE,
            rect(left, top + 194.0, 190.0, 24.0),
            catalog.t(Key::NetworkApply),
            false,
            "",
        );
    }

    let x = content.x + 214.0;
    let width = content.w - 230.0;
    caption(
        ui,
        rect(x, top, width, 20.0),
        catalog.t(Key::NetworkTitle),
        GOLD,
    );
    let running = net.progress(now).filter(|_| net.connected(now));
    let action = match (running, &net.report) {
        (Some(_), _) => Key::NetworkStop,
        (None, Some(_)) => Key::NetworkAgain,
        (None, None) => Key::NetworkAnalyze,
    };
    ui.button_enabled(
        ANALYZE,
        rect(x, top + 24.0, width, 26.0),
        catalog.t(action),
        false,
        "",
        net.connected(now),
        false,
    );

    // Full-width lines at the bottom: what is happening, or what was found.
    let mut lines: Vec<(&str, Color)> = Vec::new();
    if automatic {
        lines.push((catalog.t(Key::NetworkAutoWarning), FAIR));
        if in_force {
            lines.push((catalog.t(Key::NetworkAutoActive), GOOD));
        }
    }
    if let Some(progress) = running {
        let bar = rect(x, top + 58.0, width, 12.0);
        ui.inset(bar);
        ui.fill(
            rect(
                bar.x + 2.0,
                bar.y + 2.0,
                (bar.w - 4.0) * progress,
                bar.h - 4.0,
            ),
            GOLD,
        );
        lines.push((catalog.t(Key::NetworkRunning), GRAY));
    } else if let Some(failure) = net.failure {
        let key = match failure {
            Failure::NoServer => Key::NetworkNoServer,
            Failure::Lost => Key::NetworkLost,
            Failure::TooFewPackets => Key::NetworkTooFew,
        };
        lines.push((catalog.t(key), FAIR));
    } else if net.report.is_none() && !automatic {
        lines.push((catalog.t(Key::NetworkIdle), MUTED));
    }

    if let Some(report) = &net.report {
        let (grade, color) = match report.grade {
            Grade::Excellent => (Key::NetworkExcellent, GOOD),
            Grade::Good => (Key::NetworkGood, GOOD),
            Grade::Fair => (Key::NetworkFair, FAIR),
            Grade::Poor => (Key::NetworkPoor, BAD),
        };
        let headline = i18n::tr!(
            catalog,
            Key::NetworkScore,
            grade = catalog.t(grade),
            score = report.score
        );
        caption(ui, rect(x, top + 58.0, width, 20.0), &headline, color);
        let ms =
            |value: f32| i18n::tr!(catalog, Key::NetworkMs, value = format_args!("{value:.0}"));
        let tiles = [
            (Key::NetworkPing, ms(report.ping)),
            (Key::NetworkJitter, ms(report.jitter)),
            (Key::NetworkLoss, format!("{:.1}%", report.loss)),
            (Key::NetworkUpdates, format!("{:.0}", report.updates)),
        ];
        let step = width / tiles.len() as f32;
        for (index, (label, value)) in tiles.iter().enumerate() {
            let tile = rect(x + index as f32 * step, top + 82.0, step - 4.0, 40.0);
            ui.inset(tile);
            let inner = tile.x + 5.0;
            caption_small(
                ui,
                rect(inner, tile.y + 2.0, tile.w - 8.0, 16.0),
                catalog.t(*label),
                MUTED,
            );
            caption(
                ui,
                rect(inner, tile.y + 19.0, tile.w - 8.0, 18.0),
                value,
                GRAY,
            );
        }
        for note in report
            .notes
            .iter()
            .take(3_usize.saturating_sub(lines.len()))
        {
            let key = match note {
                Note::PacketLoss => Key::NetworkNoteLoss,
                Note::Jitter => Key::NetworkNoteJitter,
                Note::HighPing => Key::NetworkNotePing,
                Note::Choke => Key::NetworkNoteChoke,
                Note::ServerLimit => Key::NetworkNoteServer,
                Note::FpsLimit => Key::NetworkNoteFps,
            };
            lines.push((catalog.t(key), MUTED));
        }
    }

    // The ping graph: the latest samples against the right edge.
    if !net.history.is_empty() {
        let graph = rect(x, top + 130.0, width, 82.0);
        ui.inset(graph);
        let peak = net.history.iter().copied().max().unwrap_or(0).max(50);
        let bar = (graph.w - 4.0) / 120.0;
        let first = graph.x + graph.w - 2.0 - net.history.len() as f32 * bar;
        for (index, &ping) in net.history.iter().enumerate() {
            let height = (graph.h - 20.0) * f32::from(ping) / f32::from(peak);
            let color = match ping {
                0..60 => GOOD,
                60..120 => FAIR,
                _ => BAD,
            };
            ui.fill(
                rect(
                    first + index as f32 * bar,
                    graph.y + graph.h - 2.0 - height,
                    (bar - 0.5).max(1.0),
                    height.max(1.0),
                ),
                color,
            );
        }
        let latest = i18n::tr!(
            catalog,
            Key::NetworkMs,
            value = net.history.back().copied().unwrap_or(0)
        );
        let label = format!("{}: {latest}", catalog.t(Key::NetworkPing));
        caption_small(
            ui,
            rect(graph.x + 5.0, graph.y + 2.0, 140.0, 16.0),
            &label,
            MUTED,
        );
    }

    for (index, (text, color)) in lines.into_iter().enumerate() {
        let y = top + 226.0 + index as f32 * 18.0;
        caption_small(ui, rect(left, y, content.w - 28.0, 18.0), text, color);
    }
    field
}
