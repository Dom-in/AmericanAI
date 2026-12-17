//! Resource monitoring of a running process, frame-rate sources and a network
//! reachability probe.
//!
//! Nothing here estimates. CPU and memory come from the kernel's per-process
//! counters. A frame rate is only reported when a [`FpsSource`] can actually
//! measure one; otherwise the answer is [`FpsReading::NotMeasured`] with the
//! reason, never a guessed number.

use crate::error::{Result, WinTestError};
use crate::sys;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Cumulative counters read from the OS in one go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RawCounters {
    /// Kernel + user CPU time consumed so far, in 100 ns units.
    pub cpu_time_100ns: u64,
    pub working_set_bytes: u64,
    pub private_bytes: u64,
    pub handle_count: u32,
    pub thread_count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResourceSample {
    pub at: DateTime<Utc>,
    /// CPU used since the previous sample as a percentage of **total machine
    /// capacity** (all logical processors = 100), like Task Manager. `None`
    /// for the first sample, which has no interval to measure over.
    pub cpu_percent: Option<f64>,
    pub working_set_bytes: u64,
    /// Private commit charge.
    pub private_bytes: u64,
    pub handle_count: u32,
    pub thread_count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Stat {
    pub min: f64,
    pub avg: f64,
    pub max: f64,
}

impl Stat {
    fn of(values: impl Iterator<Item = f64>) -> Option<Stat> {
        let (mut min, mut max, mut sum, mut n) = (f64::INFINITY, f64::NEG_INFINITY, 0.0, 0u64);
        for v in values {
            min = min.min(v);
            max = max.max(v);
            sum += v;
            n += 1;
        }
        (n > 0).then(|| Stat {
            min,
            avg: sum / n as f64,
            max,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResourceSummary {
    pub sample_count: usize,
    pub duration_ms: u64,
    /// `None` when fewer than two samples were taken.
    pub cpu_percent: Option<Stat>,
    pub working_set_bytes: Option<Stat>,
    pub private_bytes: Option<Stat>,
    pub handle_count: Option<Stat>,
    pub thread_count: Option<Stat>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResourceSeries {
    pub pid: u32,
    pub interval_ms: u64,
    pub samples: Vec<ResourceSample>,
    pub summary: ResourceSummary,
    /// Why sampling ended before it was stopped (normally: the process exited).
    pub ended_early: Option<String>,
}

fn summarise(samples: &[ResourceSample], duration: Duration) -> ResourceSummary {
    ResourceSummary {
        sample_count: samples.len(),
        duration_ms: duration.as_millis() as u64,
        cpu_percent: Stat::of(samples.iter().filter_map(|s| s.cpu_percent)),
        working_set_bytes: Stat::of(samples.iter().map(|s| s.working_set_bytes as f64)),
        private_bytes: Stat::of(samples.iter().map(|s| s.private_bytes as f64)),
        handle_count: Stat::of(samples.iter().map(|s| s.handle_count as f64)),
        thread_count: Stat::of(samples.iter().map(|s| s.thread_count as f64)),
    }
}

/// CPU percentage of total machine capacity between two readings.
fn cpu_percent(
    prev_100ns: u64,
    now_100ns: u64,
    elapsed: Duration,
    logical_cpus: u32,
) -> Option<f64> {
    let wall_100ns = elapsed.as_nanos() as f64 / 100.0;
    if wall_100ns <= 0.0 || logical_cpus == 0 {
        return None;
    }
    let used = now_100ns.saturating_sub(prev_100ns) as f64;
    Some((used / (wall_100ns * logical_cpus as f64) * 100.0).clamp(0.0, 100.0))
}

fn to_sample(raw: RawCounters, cpu: Option<f64>) -> ResourceSample {
    ResourceSample {
        at: aai_core::now(),
        cpu_percent: cpu,
        working_set_bytes: raw.working_set_bytes,
        private_bytes: raw.private_bytes,
        handle_count: raw.handle_count,
        thread_count: raw.thread_count,
    }
}

/// Read a process's counters once (no CPU percentage - that needs two readings).
pub fn sample_once(pid: u32) -> Result<ResourceSample> {
    Ok(to_sample(sys::read_counters(pid)?, None))
}

/// A CPU percentage over a shorter wall-clock window than this is noise.
const MIN_CPU_WINDOW: Duration = Duration::from_millis(10);

/// A background sampler. Create with [`ResourceSampler::start`], end with
/// [`ResourceSampler::stop`], which returns the series.
#[derive(Debug)]
pub struct ResourceSampler {
    stop: mpsc::Sender<()>,
    thread: std::thread::JoinHandle<ResourceSeries>,
}

impl ResourceSampler {
    /// Start sampling `pid` every `interval` (minimum 10 ms) on a dedicated
    /// thread. The first sample is taken immediately, and failure to read the
    /// process at all is reported here rather than as an empty series.
    pub fn start(pid: u32, interval: Duration) -> Result<Self> {
        let interval = interval.max(Duration::from_millis(10));
        let first = sys::read_counters(pid)?;
        let cpus = std::thread::available_parallelism().map_or(1, |n| n.get() as u32);
        let (stop, stopped) = mpsc::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("aai-wintest-sampler".into())
            .spawn(move || {
                let started = Instant::now();
                let mut samples = vec![to_sample(first, None)];
                let (mut prev, mut prev_at) = (first, started);
                let mut ended_early = None;
                // `recv_timeout` doubles as the interval timer and the stop
                // signal (a dropped sender also stops). On stop one last
                // sample is taken, so the series covers the whole period and
                // has a CPU reading even if the thread was starved of time.
                loop {
                    let stopping = !matches!(
                        stopped.recv_timeout(interval),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    );
                    let now = Instant::now();
                    if stopping && now - prev_at < MIN_CPU_WINDOW {
                        break;
                    }
                    match sys::read_counters(pid) {
                        Ok(raw) => {
                            let cpu = cpu_percent(
                                prev.cpu_time_100ns,
                                raw.cpu_time_100ns,
                                now - prev_at,
                                cpus,
                            );
                            samples.push(to_sample(raw, cpu));
                            (prev, prev_at) = (raw, now);
                        }
                        Err(e) => {
                            ended_early = Some(e.to_string());
                            break;
                        }
                    }
                    if stopping {
                        break;
                    }
                }
                let summary = summarise(&samples, started.elapsed());
                ResourceSeries {
                    pid,
                    interval_ms: interval.as_millis() as u64,
                    samples,
                    summary,
                    ended_early,
                }
            })
            .map_err(|e| WinTestError::io("spawn sampler thread", e))?;
        Ok(Self { stop, thread })
    }

    /// Stop sampling and return everything collected, after taking one final
    /// sample. Returns promptly; it does not wait for the current interval to
    /// elapse.
    pub fn stop(self) -> Result<ResourceSeries> {
        // A send error only means the thread already ended (process exited).
        let _already_ended = self.stop.send(()).is_err();
        self.thread
            .join()
            .map_err(|_| WinTestError::Io("the sampler thread panicked".into()))
    }
}

/// Sample a process for a fixed duration (blocking the calling thread).
pub fn sample_for(pid: u32, duration: Duration, interval: Duration) -> Result<ResourceSeries> {
    let sampler = ResourceSampler::start(pid, interval)?;
    std::thread::sleep(duration);
    sampler.stop()
}

// ---------------------------------------------------------------- frame rate

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum FpsReading {
    Measured(FpsStats),
    /// No trustworthy measurement exists. Callers must show this as
    /// "not measured", not as zero.
    NotMeasured {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FpsStats {
    pub frames: usize,
    /// Frames divided by the sum of their frame times.
    pub average_fps: f64,
    /// Rate of the slowest single frame.
    pub min_fps: f64,
    /// Rate of the fastest single frame.
    pub max_fps: f64,
    /// Average rate over the slowest 1 % of frames ("1 % low").
    pub one_percent_low_fps: f64,
    pub average_frame_time_ms: f64,
    pub worst_frame_time_ms: f64,
    /// Where the numbers came from, so a report can cite it.
    pub source: String,
}

/// Something that can genuinely measure an application's frame rate.
///
/// Implement this for real instrumentation (an engine's frame-time log, a
/// PresentMon/ETW trace). The crate ships only [`FrameTimeLog`] and
/// [`NoFpsSource`]; it never derives a frame rate from CPU usage, window
/// repaints or anything else that is not a frame time.
pub trait FpsSource: Send + Sync {
    fn read(&self) -> Result<FpsReading>;
}

/// The honest default: no frame rate is available.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoFpsSource;

impl FpsSource for NoFpsSource {
    fn read(&self) -> Result<FpsReading> {
        Ok(FpsReading::NotMeasured {
            reason: "no frame-time source is configured for this application".into(),
        })
    }
}

/// Reads frame times that the application itself wrote to a text file: one
/// frame per line, the frame time in milliseconds being the last number on the
/// line (`16.67`, `frame 1042 16.67`, `1042,16.67`). Lines without a number
/// (headers) are skipped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameTimeLog {
    pub path: PathBuf,
}

impl FrameTimeLog {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }
}

/// Parse frame times in milliseconds, one per line (see [`FrameTimeLog`]).
pub fn parse_frame_times_ms(text: &str) -> Vec<f64> {
    text.lines()
        .filter_map(|line| {
            line.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '='))
                .rev()
                .find(|t| !t.is_empty())
                .and_then(|t| t.trim_end_matches("ms").parse::<f64>().ok())
        })
        .filter(|ms| ms.is_finite() && *ms > 0.0)
        .collect()
}

/// Frame statistics from measured frame times. `None` if there are no frames.
pub fn fps_stats(frame_times_ms: &[f64], source: impl Into<String>) -> Option<FpsStats> {
    if frame_times_ms.is_empty() {
        return None;
    }
    let total: f64 = frame_times_ms.iter().sum();
    let mut sorted = frame_times_ms.to_vec();
    sorted.sort_by(|a, b| b.total_cmp(a)); // slowest first
    let low_n = frame_times_ms.len().div_ceil(100);
    let low_avg_ms = sorted[..low_n].iter().sum::<f64>() / low_n as f64;
    Some(FpsStats {
        frames: frame_times_ms.len(),
        average_fps: frame_times_ms.len() as f64 * 1000.0 / total,
        min_fps: 1000.0 / sorted[0],
        max_fps: 1000.0 / sorted[sorted.len() - 1],
        one_percent_low_fps: 1000.0 / low_avg_ms,
        average_frame_time_ms: total / frame_times_ms.len() as f64,
        worst_frame_time_ms: sorted[0],
        source: source.into(),
    })
}

impl FpsSource for FrameTimeLog {
    fn read(&self) -> Result<FpsReading> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(FpsReading::NotMeasured {
                    reason: format!(
                        "the application wrote no frame-time log at {}",
                        self.path.display()
                    ),
                });
            }
            Err(e) => return Err(WinTestError::io(self.path.display(), e)),
        };
        let source = format!("frame-time log {}", self.path.display());
        Ok(match fps_stats(&parse_frame_times_ms(&text), source) {
            Some(stats) => FpsReading::Measured(stats),
            None => FpsReading::NotMeasured {
                reason: format!(
                    "the frame-time log {} contains no frame times",
                    self.path.display()
                ),
            },
        })
    }
}

// ------------------------------------------------------------------- network

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reachability {
    pub host: String,
    pub port: u16,
    pub reachable: bool,
    /// Time to complete the TCP handshake, when it succeeded.
    pub connect_ms: Option<u64>,
    /// Why the connection failed (refused, timed out, name not resolved...).
    pub error: Option<String>,
}

/// Try to open a TCP connection to `host:port` within `timeout`. A refusal or
/// timeout is a result (`reachable: false`), not an error.
pub async fn tcp_reachable(host: &str, port: u16, timeout: Duration) -> Reachability {
    let started = Instant::now();
    let attempt = tokio::time::timeout(timeout, tokio::net::TcpStream::connect((host, port))).await;
    let (reachable, error) = match attempt {
        Ok(Ok(_stream)) => (true, None),
        Ok(Err(e)) => (false, Some(e.to_string())),
        Err(_) => (
            false,
            Some(format!("no connection within {} ms", timeout.as_millis())),
        ),
    };
    Reachability {
        host: host.to_string(),
        port,
        reachable,
        connect_ms: reachable.then(|| started.elapsed().as_millis() as u64),
        error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_percent_is_normalised_to_all_processors() {
        // One full core busy for one second on an 8-way machine = 12.5 %.
        let one_second = 10_000_000;
        let p = cpu_percent(0, one_second, Duration::from_secs(1), 8).unwrap();
        assert!((p - 12.5).abs() < 1e-9);
        assert_eq!(cpu_percent(5, 5, Duration::from_secs(1), 8), Some(0.0));
        assert_eq!(cpu_percent(0, 1, Duration::ZERO, 8), None);
        // A counter that appears to go backwards never yields a negative value.
        assert_eq!(cpu_percent(10, 5, Duration::from_secs(1), 4), Some(0.0));
    }

    #[test]
    fn summary_gives_min_avg_max_and_skips_missing_cpu() {
        let mk = |cpu, ws| ResourceSample {
            at: aai_core::now(),
            cpu_percent: cpu,
            working_set_bytes: ws,
            private_bytes: ws / 2,
            handle_count: 10,
            thread_count: 3,
        };
        let s = summarise(
            &[mk(None, 100), mk(Some(10.0), 300), mk(Some(30.0), 200)],
            Duration::from_millis(250),
        );
        assert_eq!(s.sample_count, 3);
        assert_eq!(
            s.cpu_percent,
            Some(Stat {
                min: 10.0,
                avg: 20.0,
                max: 30.0
            })
        );
        assert_eq!(
            s.working_set_bytes,
            Some(Stat {
                min: 100.0,
                avg: 200.0,
                max: 300.0
            })
        );
        assert_eq!(summarise(&[mk(None, 1)], Duration::ZERO).cpu_percent, None);
    }

    #[test]
    fn frame_times_parse_from_common_line_shapes() {
        let text = "frame,ms\n1,16.0\n2,20.0\nframe 3 25.0ms\n\nt=10.0\nnot a number\n-5\n";
        assert_eq!(parse_frame_times_ms(text), vec![16.0, 20.0, 25.0, 10.0]);
    }

    #[test]
    fn fps_statistics_are_computed_from_frame_times() {
        let mut times = vec![10.0; 99];
        times.push(50.0);
        let s = fps_stats(&times, "test").unwrap();
        assert_eq!(s.frames, 100);
        assert!((s.average_fps - 100_000.0 / 1040.0).abs() < 1e-9);
        assert!((s.min_fps - 20.0).abs() < 1e-9);
        assert!((s.max_fps - 100.0).abs() < 1e-9);
        assert!((s.one_percent_low_fps - 20.0).abs() < 1e-9);
        assert_eq!(s.worst_frame_time_ms, 50.0);
        assert!(fps_stats(&[], "x").is_none());
    }

    #[test]
    fn missing_or_empty_frame_log_is_not_measured_never_zero() {
        let dir = tempfile::tempdir().unwrap();
        let missing = FrameTimeLog::new(dir.path().join("none.log"));
        assert!(matches!(
            missing.read().unwrap(),
            FpsReading::NotMeasured { .. }
        ));
        let empty = dir.path().join("empty.log");
        std::fs::write(&empty, "frame,ms\n").unwrap();
        assert!(matches!(
            FrameTimeLog::new(&empty).read().unwrap(),
            FpsReading::NotMeasured { .. }
        ));
        assert!(matches!(
            NoFpsSource.read().unwrap(),
            FpsReading::NotMeasured { .. }
        ));
        let real = dir.path().join("frames.log");
        std::fs::write(&real, "16.6\n16.7\n").unwrap();
        match FrameTimeLog::new(&real).read().unwrap() {
            FpsReading::Measured(s) => assert_eq!(s.frames, 2),
            other => panic!("expected a measurement, got {other:?}"),
        }
    }

    #[cfg(all(windows, not(aai_wintest_stub)))]
    #[test]
    fn the_sampler_collects_a_series_for_this_very_process() {
        let pid = std::process::id();
        let sampler = ResourceSampler::start(pid, Duration::from_millis(20)).unwrap();
        // Burn a little CPU so there is something to measure.
        let until = Instant::now() + Duration::from_millis(400);
        let mut spin = 0u64;
        while Instant::now() < until {
            spin = spin.wrapping_add(1);
        }
        let series = sampler.stop().unwrap();
        assert!(spin > 0);
        assert_eq!(series.ended_early, None);
        // The final sample on stop guarantees two, however busy the machine is.
        assert!(
            series.samples.len() >= 2,
            "{} samples",
            series.samples.len()
        );
        assert!(series.samples[0].cpu_percent.is_none() && series.samples[1].cpu_percent.is_some());
        assert!(series.summary.working_set_bytes.unwrap().max > 1_000_000.0);
        assert!(
            series.summary.cpu_percent.unwrap().max > 0.0,
            "a spinning thread uses CPU: {:?}",
            series.summary
        );
        assert!(sample_once(pid).unwrap().thread_count >= 2);
        assert!(matches!(
            sample_once(0x7FFF_FFF0),
            Err(WinTestError::Windows { .. })
        ));
    }

    #[tokio::test]
    async fn tcp_probe_distinguishes_open_and_closed_ports() {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let open = tcp_reachable("127.0.0.1", port, Duration::from_secs(2)).await;
        assert!(open.reachable, "{open:?}");
        assert!(open.connect_ms.is_some() && open.error.is_none());
        drop(listener);
        let closed = tcp_reachable("127.0.0.1", port, Duration::from_secs(2)).await;
        assert!(!closed.reachable);
        assert!(closed.error.is_some() && closed.connect_ms.is_none());
    }
}
