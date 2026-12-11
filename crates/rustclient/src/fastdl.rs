use std::collections::VecDeque;
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crate::game_files::GameFiles;

/// Concurrent FastDL HTTP/HTTPS requests.
const MAX_CONCURRENT: usize = 10;
/// Retries per file on transient network/server errors.
const MAX_RETRIES: u8 = 3;
const CHUNK_SIZE: usize = 64 * 1024;
const MAX_PREALLOC_BYTES: usize = 64 * 1024 * 1024;
/// Stop probing `.bz2` after this many consecutive `.bz2` 404s with plain 200s and zero `.bz2` hits.
const BZ2_SKIP_THRESHOLD: u8 = 3;
const USER_AGENT: &str = "Valve/Steam HTTP Client 1.0 (10)";

#[derive(Default)]
struct Bz2Probe {
    hits: AtomicU8,
    misses: AtomicU8,
}

impl Bz2Probe {
    fn should_try_bz2(&self) -> bool {
        self.hits.load(Ordering::Relaxed) > 0
            || self.misses.load(Ordering::Relaxed) < BZ2_SKIP_THRESHOLD
    }

    fn record_bz2_hit(&self) {
        let _ = self
            .hits
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                Some(v.saturating_add(1))
            });
    }

    fn record_plain_after_bz2_miss(&self) {
        if self.hits.load(Ordering::Relaxed) == 0 {
            let _ = self
                .misses
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                    Some(v.saturating_add(1))
                });
        }
    }
}

#[derive(Clone, Debug)]
pub struct FastDlItem {
    pub name: String,
    pub expected_size: u64,
}

pub enum FastDlOutcome {
    Downloaded { name: String, bytes: Vec<u8> },
    Missing { name: String },
    Failed { name: String, reason: String },
}

#[derive(Clone, Debug)]
pub struct FastDlSnapshot {
    pub total_files: usize,
    pub remaining_files: usize,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_bps: f64,
    pub active_file: Option<ActiveFileProgress>,
}

#[derive(Clone, Debug)]
pub struct ActiveFileProgress {
    pub name: String,
    pub fraction: f32,
    pub seconds_remaining: Option<u64>,
}

struct ActiveTransfer {
    name: String,
    expected_size: u64,
    downloaded: Arc<AtomicU64>,
    content_length: Arc<AtomicU64>,
}

struct WorkerResult {
    item: FastDlItem,
    retry: u8,
    outcome: WorkerOutcome,
}

enum WorkerOutcome {
    Downloaded(Vec<u8>),
    Missing,
    RetryableError(String),
}

pub struct FastDlManager {
    base_url: String,
    agent: ureq::Agent,
    pending: VecDeque<(FastDlItem, u8)>,
    active: Vec<ActiveTransfer>,
    tx: mpsc::Sender<WorkerResult>,
    rx: mpsc::Receiver<WorkerResult>,
    cancel: Arc<AtomicBool>,
    bz2_probe: Arc<Bz2Probe>,
    total_files: usize,
    total_bytes: u64,
    completed_bytes: u64,
    speed_bps: f64,
    last_speed_sample: Instant,
    last_speed_bytes: u64,
}

impl Drop for FastDlManager {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl FastDlManager {
    pub fn new(base_url: String, items: Vec<FastDlItem>) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(5))
            .timeout_read(Duration::from_secs(30))
            .max_idle_connections(32)
            .max_idle_connections_per_host(16)
            .redirects(5)
            .user_agent(USER_AGENT)
            .build();
        let (tx, rx) = mpsc::channel();
        let total_files = items.len();
        let total_bytes = items.iter().map(|item| item.expected_size).sum();
        let pending = items.into_iter().map(|item| (item, 0)).collect();
        let mut manager = Self {
            base_url,
            agent,
            pending,
            active: Vec::new(),
            tx,
            rx,
            cancel: Arc::new(AtomicBool::new(false)),
            bz2_probe: Arc::new(Bz2Probe::default()),
            total_files,
            total_bytes,
            completed_bytes: 0,
            speed_bps: 0.0,
            last_speed_sample: Instant::now(),
            last_speed_bytes: 0,
        };
        manager.fill_slots();
        manager
    }

    pub fn is_finished(&self) -> bool {
        self.pending.is_empty() && self.active.is_empty()
    }

    /// Non-blocking poll of completed downloads; spawns new workers to keep slots full.
    pub fn poll(&mut self) -> Vec<FastDlOutcome> {
        let mut outcomes = Vec::new();
        while let Ok(result) = self.rx.try_recv() {
            if let Some(pos) = self
                .active
                .iter()
                .position(|t| t.name.eq_ignore_ascii_case(&result.item.name))
            {
                let transfer = self.active.remove(pos);
                let downloaded = transfer.downloaded.load(Ordering::Relaxed);
                match result.outcome {
                    WorkerOutcome::Downloaded(bytes) => {
                        self.completed_bytes += downloaded.max(bytes.len() as u64);
                        outcomes.push(FastDlOutcome::Downloaded {
                            name: result.item.name,
                            bytes,
                        });
                    }
                    WorkerOutcome::Missing => {
                        self.total_bytes = self.total_bytes.saturating_sub(transfer.expected_size);
                        outcomes.push(FastDlOutcome::Missing {
                            name: result.item.name,
                        });
                    }
                    WorkerOutcome::RetryableError(reason) => {
                        if result.retry < MAX_RETRIES {
                            self.pending.push_back((result.item, result.retry + 1));
                        } else {
                            self.total_bytes =
                                self.total_bytes.saturating_sub(transfer.expected_size);
                            outcomes.push(FastDlOutcome::Failed {
                                name: result.item.name,
                                reason,
                            });
                        }
                    }
                }
            }
        }
        self.fill_slots();
        self.update_speed();
        outcomes
    }

    pub fn snapshot(&self) -> FastDlSnapshot {
        let remaining_files = self.pending.len() + self.active.len();
        let downloaded_bytes = self.downloaded_bytes();
        let total_bytes = self.total_bytes.max(downloaded_bytes);
        let active_file = self.active.first().map(|transfer| {
            let now = transfer.downloaded.load(Ordering::Relaxed);
            let total = transfer
                .content_length
                .load(Ordering::Relaxed)
                .max(transfer.expected_size);
            let fraction = if total > 0 {
                (now as f32 / total as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let remaining_bytes = total_bytes.saturating_sub(downloaded_bytes);
            let seconds_remaining = (remaining_bytes > 0 && self.speed_bps >= 1024.0)
                .then(|| (remaining_bytes as f64 / self.speed_bps).ceil() as u64);
            ActiveFileProgress {
                name: transfer.name.clone(),
                fraction,
                seconds_remaining,
            }
        });
        FastDlSnapshot {
            total_files: self.total_files,
            remaining_files,
            downloaded_bytes,
            total_bytes,
            speed_bps: self.speed_bps,
            active_file,
        }
    }

    fn downloaded_bytes(&self) -> u64 {
        let in_flight: u64 = self
            .active
            .iter()
            .map(|t| t.downloaded.load(Ordering::Relaxed))
            .sum();
        self.completed_bytes + in_flight
    }

    fn update_speed(&mut self) {
        let elapsed = self.last_speed_sample.elapsed().as_secs_f64();
        if elapsed >= 0.5 {
            let current = self.downloaded_bytes();
            let delta = current.saturating_sub(self.last_speed_bytes) as f64;
            let instant_bps = delta / elapsed;
            if self.speed_bps == 0.0 {
                self.speed_bps = instant_bps;
            } else {
                self.speed_bps = self.speed_bps * 0.65 + instant_bps * 0.35;
            }
            self.last_speed_bytes = current;
            self.last_speed_sample = Instant::now();
        }
    }

    fn fill_slots(&mut self) {
        while self.active.len() < MAX_CONCURRENT {
            let Some((item, retry)) = self.pending.pop_front() else {
                break;
            };
            let downloaded = Arc::new(AtomicU64::new(0));
            let content_length = Arc::new(AtomicU64::new(item.expected_size));
            self.active.push(ActiveTransfer {
                name: item.name.clone(),
                expected_size: item.expected_size,
                downloaded: Arc::clone(&downloaded),
                content_length: Arc::clone(&content_length),
            });

            let base_url = self.base_url.clone();
            let agent = self.agent.clone();
            let tx = self.tx.clone();
            let cancel = Arc::clone(&self.cancel);
            let bz2_probe = Arc::clone(&self.bz2_probe);

            thread::spawn(move || {
                let outcome = fetch_resource(
                    &agent,
                    &base_url,
                    &item.name,
                    &downloaded,
                    &content_length,
                    &cancel,
                    &bz2_probe,
                );
                let _ = tx.send(WorkerResult {
                    item,
                    retry,
                    outcome,
                });
            });
        }
    }
}

/// Validates and normalizes an `http://` or `https://` FastDL base URL.
pub fn normalize_fastdl_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let scheme_len = if lower.starts_with("https://") {
        8
    } else if lower.starts_with("http://") {
        7
    } else {
        return None;
    };
    let rest = &trimmed[scheme_len..];
    if rest.is_empty() || rest.starts_with('/') {
        return None;
    }
    // Fix empty-port typos such as `http://host:/cstrike` -> `http://host/cstrike/`.
    let fixed_rest = if let Some(pos) = rest.find(":/") {
        format!("{}{}", &rest[..pos], &rest[pos + 1..])
    } else {
        rest.to_string()
    };
    let mut url = format!("{}{}", &lower[..scheme_len], fixed_rest);
    if !url.ends_with('/') {
        url.push('/');
    }
    Some(url)
}

/// Encode a gamedir-relative path for FastDL (`$2000$.bsp` -> `%242000%24.bsp`).
pub fn fastdl_encode_path(path: &str) -> String {
    path.split('/')
        .map(|part| {
            let mut out = String::with_capacity(part.len());
            for byte in part.bytes() {
                match byte {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                        out.push(byte as char)
                    }
                    _ => out.push_str(&format!("%{byte:02X}")),
                }
            }
            out
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Format NextClient-style FastDL status line:
/// `Files: 4          4.2/18.5 MB, 2.45 MB/s`
pub fn format_status_line(catalog: &i18n::Catalog, snapshot: &FastDlSnapshot) -> String {
    use i18n::{Key, tr};
    const MB: f64 = 1024.0 * 1024.0;
    let done = snapshot.downloaded_bytes as f64 / MB;
    let total = snapshot.total_bytes as f64 / MB;
    let count = snapshot.remaining_files;
    if snapshot.speed_bps >= MB {
        let speed = snapshot.speed_bps / MB;
        tr!(
            catalog,
            Key::LoadingFilesProgress,
            count = count,
            done = format_args!("{done:.1}"),
            total = format_args!("{total:.1}"),
            speed = format_args!("{speed:.2}")
        )
    } else {
        let speed_bps = snapshot.speed_bps;
        let speed = if (1.0..1024.0).contains(&speed_bps) {
            "~1".to_owned()
        } else {
            ((speed_bps / 1024.0) as u64).to_string()
        };
        tr!(
            catalog,
            Key::LoadingFilesProgressKb,
            count = count,
            done = format_args!("{done:.1}"),
            total = format_args!("{total:.1}"),
            speed = speed
        )
    }
}

pub fn format_eta(catalog: &i18n::Catalog, seconds: u64) -> String {
    use i18n::{Key, tr};
    if seconds < 60 {
        return catalog.plural_n(Key::LoadingSecondsRemaining, seconds);
    }
    let minutes = seconds / 60;
    let seconds = seconds % 60;
    if seconds == 0 {
        catalog.plural_n(Key::LoadingMinutesRemaining, minutes)
    } else {
        tr!(
            catalog,
            Key::LoadingMinutesSecondsRemaining,
            minutes = minutes,
            seconds = seconds
        )
    }
}

fn resource_candidates(name: &str) -> Vec<String> {
    let relative = GameFiles::local_resource_path(name)
        .unwrap_or_else(|| name.replace('\\', "/").trim_start_matches('/').to_string());
    let mut candidates = vec![relative.clone()];
    let lower = relative.to_ascii_lowercase();
    if lower != relative {
        candidates.push(lower);
    }
    let original = name.replace('\\', "/");
    let trimmed = original.trim_start_matches('/').to_string();
    if !trimmed.is_empty() && !trimmed.contains("..") && !candidates.iter().any(|c| c == &trimmed) {
        candidates.push(trimmed.clone());
        let trimmed_lower = trimmed.to_ascii_lowercase();
        if !candidates.iter().any(|c| c == &trimmed_lower) {
            candidates.push(trimmed_lower);
        }
    }
    candidates
}

fn fetch_resource(
    agent: &ureq::Agent,
    base: &str,
    name: &str,
    downloaded: &AtomicU64,
    content_length: &AtomicU64,
    cancel: &AtomicBool,
    bz2_probe: &Bz2Probe,
) -> WorkerOutcome {
    let candidates = resource_candidates(name);

    let mut last_error: Option<String> = None;
    let mut saw_missing = false;
    let try_bz2 = bz2_probe.should_try_bz2();
    let modes: &[bool] = if try_bz2 { &[true, false] } else { &[false] };

    for path in &candidates {
        let encoded = fastdl_encode_path(path);
        let mut bz2_missed_here = false;
        // Try .bz2 first when host supports it, then plain.
        for &compressed in modes {
            if cancel.load(Ordering::Relaxed) {
                return WorkerOutcome::RetryableError("cancelled".into());
            }
            let url = if compressed {
                format!("{base}{encoded}.bz2")
            } else {
                format!("{base}{encoded}")
            };
            downloaded.store(0, Ordering::Relaxed);
            match agent.get(&url).call() {
                Ok(response) if response.status() == 200 => {
                    let is_html = response
                        .header("Content-Type")
                        .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/html"));
                    let prealloc = response
                        .header("Content-Length")
                        .and_then(|v| v.parse::<u64>().ok())
                        .filter(|&len| len > 0)
                        .map(|len| {
                            content_length.store(len, Ordering::Relaxed);
                            (len as usize).min(MAX_PREALLOC_BYTES)
                        })
                        .unwrap_or(0);
                    let mut raw = Vec::with_capacity(prealloc);
                    let mut reader = response.into_reader();
                    let mut buf = [0u8; CHUNK_SIZE];
                    loop {
                        if cancel.load(Ordering::Relaxed) {
                            return WorkerOutcome::RetryableError("cancelled".into());
                        }
                        match reader.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => {
                                raw.extend_from_slice(&buf[..n]);
                                downloaded.fetch_add(n as u64, Ordering::Relaxed);
                            }
                            Err(err) => {
                                last_error = Some(err.to_string());
                                raw.clear();
                                break;
                            }
                        }
                    }
                    if raw.is_empty() {
                        continue;
                    }
                    if is_html || looks_like_html_error(name, &raw) {
                        saw_missing = true;
                        if compressed {
                            bz2_missed_here = true;
                        }
                        continue;
                    }
                    if compressed {
                        let mut decoded = Vec::new();
                        match bzip2::read::BzDecoder::new(std::io::Cursor::new(raw))
                            .read_to_end(&mut decoded)
                        {
                            Ok(_) if !decoded.is_empty() => {
                                bz2_probe.record_bz2_hit();
                                return WorkerOutcome::Downloaded(decoded);
                            }
                            Ok(_) => {
                                saw_missing = true;
                                bz2_missed_here = true;
                            }
                            Err(err) => last_error = Some(format!("bz2 decode: {err}")),
                        }
                    } else {
                        if bz2_missed_here {
                            bz2_probe.record_plain_after_bz2_miss();
                        }
                        return WorkerOutcome::Downloaded(raw);
                    }
                }
                Ok(response) if response.status() == 404 => {
                    saw_missing = true;
                    if compressed {
                        bz2_missed_here = true;
                    }
                }
                Ok(response) => {
                    last_error = Some(format!("HTTP {}", response.status()));
                }
                Err(ureq::Error::Status(404, _)) => {
                    saw_missing = true;
                    if compressed {
                        bz2_missed_here = true;
                    }
                }
                Err(ureq::Error::Status(code, _)) => {
                    last_error = Some(format!("HTTP {code}"));
                }
                Err(err) => {
                    last_error = Some(err.to_string());
                }
            }
        }
    }

    if let Some(err) = last_error {
        WorkerOutcome::RetryableError(err)
    } else if saw_missing {
        WorkerOutcome::Missing
    } else {
        WorkerOutcome::Missing
    }
}

/// Rejects small HTML error pages returned with HTTP 200 by misconfigured FastDL hosts.
fn looks_like_html_error(name: &str, bytes: &[u8]) -> bool {
    let lower_name = name.to_ascii_lowercase();
    if lower_name.ends_with(".html") || lower_name.ends_with(".htm") || lower_name.ends_with(".txt")
    {
        return false;
    }
    if bytes.len() > 2048 {
        return false;
    }
    let prefix = String::from_utf8_lossy(bytes).to_ascii_lowercase();
    let trimmed = prefix.trim_start();
    trimmed.starts_with("<!doctype html")
        || trimmed.starts_with("<html")
        || trimmed.contains("<title>404")
        || trimmed.contains("404 not found")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_http_and_https_fastdl_urls() {
        assert_eq!(
            normalize_fastdl_url("http://dl.example.com/cstrike"),
            Some("http://dl.example.com/cstrike/".into())
        );
        assert_eq!(
            normalize_fastdl_url("HTTPS://dl.example.com/cstrike/"),
            Some("https://dl.example.com/cstrike/".into())
        );
        assert_eq!(
            normalize_fastdl_url("https://dl.example.com:/cstrike"),
            Some("https://dl.example.com/cstrike/".into())
        );
        assert_eq!(normalize_fastdl_url("ftp://dl.example.com/cstrike"), None);
        assert_eq!(normalize_fastdl_url(""), None);
    }

    #[test]
    fn encodes_special_fastdl_characters() {
        assert_eq!(
            fastdl_encode_path("maps/$2000$ test.bsp"),
            "maps/%242000%24%20test.bsp"
        );
    }

    #[test]
    fn rejects_html_200_error_pages_for_binary_resources() {
        assert!(looks_like_html_error(
            "maps/de_test.bsp",
            b"<!DOCTYPE html><html><title>404 Not Found</title></html>"
        ));
        assert!(!looks_like_html_error(
            "overviews/de_test.txt",
            b"<html>not html check for txt</html>"
        ));
        assert!(!looks_like_html_error(
            "maps/de_test.bsp",
            b"\x1e\x00\x00\x00"
        ));
    }

    #[test]
    fn formats_rate_and_eta() {
        let i18n = i18n::I18n::load("en", None);
        let catalog = i18n.active();
        assert_eq!(format_eta(catalog, 5), "5 seconds remaining");
        assert_eq!(format_eta(catalog, 60), "1 minute remaining");
        assert_eq!(format_eta(catalog, 125), "2m 5s remaining");
        let ru = i18n::I18n::load("ru", None);
        assert_eq!(format_eta(ru.active(), 21), "Осталась 21 секунда");
        assert_eq!(format_eta(ru.active(), 2), "Осталось 2 секунды");
        assert_eq!(format_eta(ru.active(), 120), "Осталось 2 минуты");
    }

    #[test]
    fn bz2_probe_skips_after_threshold_unless_hit() {
        let probe = Bz2Probe::default();
        assert!(probe.should_try_bz2());
        probe.record_plain_after_bz2_miss();
        probe.record_plain_after_bz2_miss();
        assert!(probe.should_try_bz2());
        probe.record_plain_after_bz2_miss();
        assert!(!probe.should_try_bz2());

        let with_hit = Bz2Probe::default();
        with_hit.record_bz2_hit();
        for _ in 0..5 {
            with_hit.record_plain_after_bz2_miss();
        }
        assert!(with_hit.should_try_bz2());
    }

    #[test]
    fn mixed_case_resources_try_both_lowercase_and_original_case() {
        assert_eq!(
            resource_candidates("maps/Jb_mini.bsp"),
            vec!["maps/jb_mini.bsp", "maps/Jb_mini.bsp"]
        );
        assert_eq!(
            resource_candidates("maps/de_dust2.bsp"),
            vec!["maps/de_dust2.bsp"]
        );
    }
}
