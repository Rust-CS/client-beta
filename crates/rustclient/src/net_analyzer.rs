//! Measures the connection to the current server and suggests `rate`,
//! `cl_updaterate`, `cl_cmdrate` and `ex_interp`.
//!
//! With `net_auto` it instead watches the ordinary traffic all game long and
//! adjusts the values every few seconds.
//!
//! While a run asked for by hand is on, the client asks the server for as much as it can give
//! (the `PROBE_*` values), so what arrives shows the server's limits rather
//! than the player's own settings. The settings come back afterwards.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// The engine's `MAX_RATE`: a stock server sends no faster, so neither the
/// probe nor the advice goes above it. The setting itself has no ceiling.
pub const MAX_SERVER_RATE: u32 = 100_000;
pub const PROBE_RATE: u32 = MAX_SERVER_RATE;
pub const PROBE_UPDATERATE: u32 = 102;
pub const PROBE_CMDRATE: u32 = 101;

/// Time for the server to take up the probe values, left out of the figures.
const WARMUP: Duration = Duration::from_secs(2);
const MEASURE: Duration = Duration::from_secs(12);
/// Without a frame from the game for this long, there is no session.
const STALE: Duration = Duration::from_secs(1);
/// Fewer packets than this say nothing.
const MIN_PACKETS: usize = 100;
/// IP and UDP headers, which the server's `rate` accounting includes.
const UDP_HEADERS: usize = 28;
/// Pings kept for the graph.
const HISTORY: usize = 120;
const HISTORY_STEP: Duration = Duration::from_millis(100);
/// How long in the game before `net_auto` starts watching (the map has
/// settled), and how much traffic each of its adjustments looks at.
const AUTO_DELAY: Duration = Duration::from_secs(5);
const AUTO_WINDOW: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    NoServer,
    Lost,
    TooFewPackets,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grade {
    Excellent,
    Good,
    Fair,
    Poor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    PacketLoss,
    Jitter,
    HighPing,
    Choke,
    ServerLimit,
    FpsLimit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Advice {
    pub rate: u32,
    pub updaterate: u32,
    pub cmdrate: u32,
    pub interp: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// Median round trip, ms.
    pub ping: f32,
    /// Mean change between neighbouring round trips, ms.
    pub jitter: f32,
    /// Percent of the server's packets that never arrived.
    pub loss: f32,
    /// Percent of packets carrying the server's choke notice.
    pub choke: f32,
    /// Packets a second the server delivered.
    pub updates: f32,
    pub fps: f32,
    /// 95th percentile of the packet size, headers included.
    pub packet: usize,
    pub score: u8,
    pub grade: Grade,
    pub advice: Advice,
    pub notes: Vec<Note>,
}

#[derive(Debug, Default)]
struct Run {
    started: Option<Instant>,
    pings: Vec<f32>,
    sizes: Vec<usize>,
    chokes: u32,
    frames: u32,
    measured_from: Option<Instant>,
    /// Netchan's (received, dropped) totals when measuring began and now.
    first: (u32, u32),
    last: (u32, u32),
}

#[derive(Debug, Default)]
pub struct Analyzer {
    fed: Option<Instant>,
    run: Option<Run>,
    pub report: Option<Report>,
    pub failure: Option<Failure>,
    /// Recent round trips, ms, for the graph.
    pub history: VecDeque<u16>,
    history_at: Option<Instant>,
    /// What `net_auto` plays with on this server.
    pub session: Option<Advice>,
    joined: Option<Instant>,
    /// The stretch of play `net_auto` is watching.
    window: Option<Run>,
    /// Adjustments in a row that found no reason to ask for less.
    calm: u8,
}

impl Analyzer {
    pub fn connected(&self, now: Instant) -> bool {
        self.fed
            .is_some_and(|fed| now.saturating_duration_since(fed) < STALE)
    }

    /// Whether the client should ask the server for the probe values.
    pub fn probing(&self) -> bool {
        self.run.is_some()
    }

    /// How far the run has got, 0 to 1.
    pub fn progress(&self, now: Instant) -> Option<f32> {
        let started = self.run.as_ref()?.started?;
        let total = (WARMUP + MEASURE).as_secs_f32();
        Some((now.saturating_duration_since(started).as_secs_f32() / total).min(1.0))
    }

    pub fn start(&mut self, now: Instant) {
        self.report = None;
        self.history.clear();
        if !self.connected(now) {
            self.failure = Some(Failure::NoServer);
            return;
        }
        self.failure = None;
        self.run = Some(Run {
            started: Some(now),
            ..Run::default()
        });
    }

    pub fn cancel(&mut self) {
        self.run = None;
    }

    /// A new connection: the last server's results do not apply to it.
    pub fn new_session(&mut self) {
        *self = Self::default();
    }

    /// Once a frame with `net_auto`, after `frame`: watches the game as it is
    /// played and adjusts `session` after every window.
    pub fn auto(&mut self, now: Instant, totals: (u32, u32)) {
        let settled = self
            .joined
            .is_some_and(|joined| now.saturating_duration_since(joined) >= AUTO_DELAY);
        if !settled || self.run.is_some() {
            self.window = None;
            return;
        }
        let window = self.window.get_or_insert_with(|| Run {
            measured_from: Some(now),
            first: totals,
            ..Run::default()
        });
        window.frames += 1;
        window.last = totals;
        let elapsed = now.saturating_duration_since(window.measured_from.unwrap_or(now));
        if elapsed < AUTO_WINDOW {
            return;
        }
        let window = self.window.take().unwrap_or_default();
        if let Some(report) = report(window, elapsed.as_secs_f32()) {
            self.adjust(report.advice);
            self.failure = None;
            self.report = Some(report);
        }
    }

    /// Moves `session` towards `next`: at once where the line got worse,
    /// carefully where it got better, so the values do not flap.
    fn adjust(&mut self, next: Advice) {
        let Some(now) = self.session else {
            self.session = Some(next);
            return;
        };
        self.calm = if next.updaterate >= now.updaterate {
            self.calm.saturating_add(1)
        } else {
            0
        };
        let updaterate = if next.updaterate < now.updaterate || self.calm >= 2 {
            next.updaterate
        } else {
            now.updaterate
        };
        // Half the way down each time, then the rest once it is close.
        let interp = if next.interp >= now.interp || now.interp - next.interp < 0.002 {
            next.interp
        } else {
            (now.interp + next.interp) / 2.0
        };
        let cmdrate = if next.cmdrate.abs_diff(now.cmdrate) <= 3 {
            now.cmdrate
        } else {
            next.cmdrate
        };
        self.session = Some(Advice {
            // A quiet stretch has small packets; the next fight does not.
            rate: now.rate.max(next.rate),
            updaterate,
            cmdrate,
            interp,
        });
    }

    /// Ends a run whose session stopped feeding it.
    pub fn check(&mut self, now: Instant) {
        if self.run.is_some() && !self.connected(now) {
            self.run = None;
            self.failure = Some(Failure::Lost);
        }
    }

    /// A datagram from the server: its size on the wire without headers, the
    /// round trip it completed, and whether it reported choke.
    pub fn packet(&mut self, now: Instant, bytes: usize, ping: Option<Duration>, choked: bool) {
        let ping = ping.map(|ping| ping.as_secs_f32() * 1000.0);
        if let Some(ping) = ping
            && self
                .history_at
                .is_none_or(|at| now.saturating_duration_since(at) >= HISTORY_STEP)
        {
            if self.history.len() == HISTORY {
                self.history.pop_front();
            }
            self.history.push_back(ping.round() as u16);
            self.history_at = Some(now);
        }
        for run in [&mut self.run, &mut self.window].into_iter().flatten() {
            if run.measured_from.is_some() {
                run.pings.extend(ping);
                run.sizes.push(bytes + UDP_HEADERS);
                run.chokes += u32::from(choked);
            }
        }
    }

    /// Once a frame while in the game, with netchan's (received, dropped).
    pub fn frame(&mut self, now: Instant, totals: (u32, u32)) {
        self.check(now);
        if !self.connected(now) {
            self.joined = Some(now);
            self.window = None;
        }
        self.fed = Some(now);
        let Some(run) = &mut self.run else {
            return;
        };
        let Some(started) = run.started else {
            return;
        };
        if now.saturating_duration_since(started) < WARMUP {
            return;
        }
        let Some(from) = run.measured_from else {
            run.measured_from = Some(now);
            run.first = totals;
            run.last = totals;
            return;
        };
        run.frames += 1;
        run.last = totals;
        let elapsed = now.saturating_duration_since(from);
        if elapsed < MEASURE {
            return;
        }
        let run = self.run.take().unwrap_or_default();
        match report(run, elapsed.as_secs_f32()) {
            Some(report) => {
                self.session = Some(report.advice);
                self.report = Some(report);
            }
            None => self.failure = Some(Failure::TooFewPackets),
        }
    }
}

fn report(mut run: Run, seconds: f32) -> Option<Report> {
    if run.sizes.len() < MIN_PACKETS || run.pings.len() < 2 {
        return None;
    }
    let jitter = run
        .pings
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .sum::<f32>()
        / (run.pings.len() - 1) as f32;
    run.pings.sort_by(f32::total_cmp);
    let ping = run.pings[run.pings.len() / 2];
    run.sizes.sort_unstable();
    let packet = run.sizes[run.sizes.len() * 95 / 100];
    let received = run.last.0.saturating_sub(run.first.0);
    let dropped = run.last.1.saturating_sub(run.first.1);
    let loss = dropped as f32 * 100.0 / (received + dropped).max(1) as f32;
    let choke = run.chokes as f32 * 100.0 / run.sizes.len() as f32;
    let updates = received as f32 / seconds;
    let fps = run.frames as f32 / seconds;
    Some(evaluate(Measured {
        ping,
        jitter,
        loss,
        choke,
        updates,
        fps,
        packet,
    }))
}

#[derive(Clone, Copy)]
struct Measured {
    ping: f32,
    jitter: f32,
    loss: f32,
    choke: f32,
    updates: f32,
    fps: f32,
    packet: usize,
}

/// The formulas.
///
/// * `cl_updaterate`: 102, or 60 on a line that loses over 5 %.
/// * `cl_cmdrate`: one command a frame, within 30–101.
/// * `rate`: large packets (95th percentile) × updates × 1.5 of headroom,
///   rounded up to 5000, from 25000 to 100000.
/// * `ex_interp`: one interval between the updates delivered, two on a lossy or jittery line, plus
///   the jitter; never above 0.1.
/// * score: 100, less 0.35 per ms of ping over 25, 1 per ms of jitter,
///   8 per percent of loss and 1 per percent of choke.
fn evaluate(m: Measured) -> Report {
    // Asking for less than the server can give gets less still: it sends
    // on its own frames, so the maximum is asked for unless the line loses.
    let updaterate = if m.loss > 5.0 { 60 } else { PROBE_UPDATERATE };
    // A steady 60 FPS measures a hair under 60.
    let cmdrate = ((m.fps + 0.5) as u32).clamp(30, PROBE_CMDRATE);
    let need = m.packet as f32 * updaterate as f32 * 1.5;
    let mut rate = ((need / 5000.0).ceil() as u32 * 5000).clamp(25_000, MAX_SERVER_RATE);
    if m.choke > 5.0 {
        rate = MAX_SERVER_RATE;
    }
    // Interpolation has to span the updates that actually arrive.
    let interval = 1.0 / m.updates.clamp(20.0, updaterate as f32);
    let buffers = if m.loss >= 1.0 || m.jitter >= 8.0 {
        2.0
    } else {
        1.0
    };
    let interp = interval * buffers + m.jitter / 1000.0;
    // Round up to a millisecond, forgiving float noise.
    let interp = (((interp * 1000.0 - 0.001).ceil()) / 1000.0).min(0.1);

    let penalty = (m.ping - 25.0).max(0.0) * 0.35 + m.jitter + m.loss * 8.0 + m.choke;
    let score = (100.0 - penalty).clamp(0.0, 100.0).round() as u8;
    let grade = match score {
        85.. => Grade::Excellent,
        65.. => Grade::Good,
        40.. => Grade::Fair,
        _ => Grade::Poor,
    };
    let notes = [
        (m.loss > 2.0, Note::PacketLoss),
        (m.jitter > 15.0, Note::Jitter),
        (m.ping > 100.0, Note::HighPing),
        (m.choke > 5.0, Note::Choke),
        (m.updates < 90.0, Note::ServerLimit),
        (m.fps < 99.0, Note::FpsLimit),
    ]
    .into_iter()
    .filter_map(|(applies, note)| applies.then_some(note))
    .collect();
    Report {
        ping: m.ping,
        jitter: m.jitter,
        loss: m.loss,
        choke: m.choke,
        updates: m.updates,
        fps: m.fps,
        packet: m.packet,
        score,
        grade,
        advice: Advice {
            rate,
            updaterate,
            cmdrate,
            interp,
        },
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLEAN: Measured = Measured {
        ping: 20.0,
        jitter: 1.0,
        loss: 0.0,
        choke: 0.0,
        updates: 100.0,
        fps: 144.0,
        packet: 300,
    };

    #[test]
    fn a_clean_line_gets_the_maximum() {
        let report = evaluate(CLEAN);
        assert_eq!(report.grade, Grade::Excellent);
        assert_eq!(report.advice.updaterate, 102);
        assert_eq!(report.advice.cmdrate, 101);
        assert_eq!(report.advice.rate, 50_000);
        assert!((report.advice.interp - 0.011).abs() < 1e-6);
        assert!(report.notes.is_empty());
    }

    #[test]
    fn a_bad_line_gets_careful_values() {
        let report = evaluate(Measured {
            ping: 140.0,
            jitter: 20.0,
            loss: 8.0,
            updates: 90.0,
            fps: 60.0,
            ..CLEAN
        });
        assert_eq!(report.grade, Grade::Poor);
        assert_eq!(report.advice.updaterate, 60);
        assert_eq!(report.advice.cmdrate, 60);
        assert!((report.advice.interp - 0.054).abs() < 1e-6);
        assert_eq!(
            report.notes,
            [
                Note::PacketLoss,
                Note::Jitter,
                Note::HighPing,
                Note::FpsLimit
            ]
        );
    }

    #[test]
    fn large_packets_stop_at_the_server_cap() {
        let report = evaluate(Measured {
            packet: 1400,
            ..CLEAN
        });
        assert_eq!(report.advice.rate, MAX_SERVER_RATE);
    }

    #[test]
    fn a_run_reports_after_warming_up() {
        let start = Instant::now();
        let mut analyzer = Analyzer::default();
        analyzer.start(start);
        assert_eq!(analyzer.failure, Some(Failure::NoServer));
        analyzer.frame(start, (0, 0));
        analyzer.start(start);
        assert!(analyzer.probing());
        for step in 1..=1500u32 {
            let now = start + Duration::from_millis(u64::from(step) * 10);
            analyzer.packet(now, 200, Some(Duration::from_millis(30)), false);
            analyzer.frame(now, (step, 0));
        }
        assert!(!analyzer.probing());
        let report = analyzer.report.expect("a finished run");
        assert_eq!(report.ping, 30.0);
        assert!((report.updates - 100.0).abs() < 1.0);
        assert_eq!(report.packet, 228);
    }

    #[test]
    fn auto_adjusts_as_the_line_changes() {
        let start = Instant::now();
        let mut analyzer = Analyzer::default();
        let mut totals = (0, 0);
        let mut play = |analyzer: &mut Analyzer, steps: std::ops::Range<u32>, lose: bool| {
            for step in steps {
                let now = start + Duration::from_millis(u64::from(step) * 10);
                totals.0 += 1;
                totals.1 += u32::from(lose && step % 10 == 0);
                analyzer.packet(now, 200, Some(Duration::from_millis(30)), false);
                analyzer.frame(now, totals);
                analyzer.auto(now, totals);
                assert!(!analyzer.probing());
            }
            analyzer.session
        };
        assert_eq!(play(&mut analyzer, 0..1200, false), None);
        let clean = play(&mut analyzer, 1200..1400, false).expect("a window");
        assert_eq!(clean.updaterate, PROBE_UPDATERATE);
        let lossy = play(&mut analyzer, 1400..3000, true).expect("a window");
        assert_eq!(lossy.updaterate, 60);
        assert!(lossy.interp > clean.interp);
        // Recovery takes two calm windows and narrows the delay by halves.
        let recovering = play(&mut analyzer, 3000..3800, false).expect("a window");
        assert!(recovering.interp > clean.interp);
        let recovered = play(&mut analyzer, 3800..9000, false).expect("a window");
        assert_eq!(recovered.updaterate, PROBE_UPDATERATE);
        assert!((recovered.interp - clean.interp).abs() < 0.002);
    }

    #[test]
    fn a_dropped_session_ends_the_run() {
        let start = Instant::now();
        let mut analyzer = Analyzer::default();
        analyzer.frame(start, (0, 0));
        analyzer.start(start);
        analyzer.check(start + Duration::from_secs(3));
        assert!(!analyzer.probing());
        assert_eq!(analyzer.failure, Some(Failure::Lost));
    }
}
