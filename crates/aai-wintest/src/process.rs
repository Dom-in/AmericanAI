//! Launching and supervising the application under test.
//!
//! Every launched process lives in its own Job Object configured with
//! kill-on-job-close. The job handle is owned by [`LaunchedProcess`], so the
//! whole process tree dies when that value is dropped - including when a test
//! panics or the harness itself is killed. A Job Object groups and limits
//! processes; it is **not** a sandbox (no file or network isolation).

use crate::error::{Result, WinTestError};
use crate::sys;
use crate::types::{CancelFlag, Deadline};
use crate::window::{self, WindowInfo};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Exit code used when the harness terminates the job. Chosen to be
/// recognisable in logs; never interpreted as a crash.
pub const HARNESS_KILL_EXIT_CODE: u32 = 0x00AA_1001;

/// Captured output is capped per stream; the pipe keeps being drained past the
/// cap so the application never blocks on a full pipe.
pub const MAX_CAPTURED_OUTPUT_BYTES: usize = 1024 * 1024;

/// Optional resource limits enforced by the Job Object.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobLimits {
    /// Commit limit for the whole process tree, in bytes.
    #[serde(default)]
    pub memory_bytes: Option<u64>,
    /// Hard CPU cap for the whole tree as a percentage of total machine
    /// capacity (1..=100).
    #[serde(default)]
    pub cpu_percent: Option<u8>,
}

/// What to launch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchSpec {
    pub program: PathBuf,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub working_dir: Option<PathBuf>,
    /// Added to (or overriding) the child's environment. The child does not
    /// inherit the app's environment: it starts from a short allow-list of
    /// system variables (no API keys or tokens) and these entries.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Redirect stdout/stderr into pipes and keep what the application prints.
    #[serde(default)]
    pub capture_output: bool,
    #[serde(default)]
    pub limits: JobLimits,
    /// Ask the application to show its first window without activating it, so
    /// launching it does not take the foreground. This sets the start-up show
    /// command; applications that ignore that command come forward anyway.
    #[serde(default)]
    pub start_in_background: bool,
}

impl LaunchSpec {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            ..Self::default()
        }
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn start_in_background(mut self, yes: bool) -> Self {
        self.start_in_background = yes;
        self
    }

    pub fn capture_output(mut self, yes: bool) -> Self {
        self.capture_output = yes;
        self
    }
}

/// How a process ended, classified from its exit code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ExitKind {
    /// Exit code 0.
    Clean,
    /// A non-zero exit code chosen by the application.
    NonZero,
    /// The exit code is an NTSTATUS failure (unhandled exception, fail-fast).
    Exception { name: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExitInfo {
    pub code: u32,
    #[serde(flatten)]
    pub kind: ExitKind,
    /// The harness ended the process (forced kill, or a requested close).
    /// Such an exit is never reported as a crash.
    pub terminated_by_harness: bool,
}

impl ExitInfo {
    pub fn classify(code: u32, terminated_by_harness: bool) -> Self {
        let kind = match code {
            0 => ExitKind::Clean,
            c if c >= 0xC000_0000 => ExitKind::Exception {
                name: ntstatus_name(c).to_string(),
            },
            _ => ExitKind::NonZero,
        };
        Self {
            code,
            kind,
            terminated_by_harness,
        }
    }

    /// The application ended abnormally on its own: a non-zero exit code or an
    /// unhandled exception that the harness did not cause.
    pub fn crashed(&self) -> bool {
        !self.terminated_by_harness && self.kind != ExitKind::Clean
    }
}

fn ntstatus_name(code: u32) -> &'static str {
    match code {
        0xC000_0005 => "STATUS_ACCESS_VIOLATION",
        0xC000_001D => "STATUS_ILLEGAL_INSTRUCTION",
        0xC000_0094 => "STATUS_INTEGER_DIVIDE_BY_ZERO",
        0xC000_00FD => "STATUS_STACK_OVERFLOW",
        0xC000_0135 => "STATUS_DLL_NOT_FOUND",
        0xC000_0139 => "STATUS_ENTRYPOINT_NOT_FOUND",
        0xC000_0142 => "STATUS_DLL_INIT_FAILED",
        0xC000_013A => "STATUS_CONTROL_C_EXIT",
        0xC000_0374 => "STATUS_HEAP_CORRUPTION",
        0xC000_0409 => "STATUS_STACK_BUFFER_OVERRUN (fail-fast / abort)",
        0xC000_0417 => "STATUS_INVALID_CRUNTIME_PARAMETER",
        0xC000_041D => "STATUS_FATAL_USER_CALLBACK_EXCEPTION",
        0xE06D_7363 => "C++ exception (unhandled)",
        _ => "unrecognised NTSTATUS failure",
    }
}

#[derive(Debug, Clone, Default)]
struct OutputBuffer(Arc<Mutex<Vec<u8>>>);

impl OutputBuffer {
    fn pump(&self, mut source: impl Read + Send + 'static) {
        let sink = self.0.clone();
        std::thread::spawn(move || {
            let mut chunk = [0u8; 4096];
            // The loop ends when the pipe closes (process exit) or errors.
            while let Ok(n) = source.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                let mut buf = sink.lock().unwrap_or_else(|p| p.into_inner());
                let room = MAX_CAPTURED_OUTPUT_BYTES.saturating_sub(buf.len());
                buf.extend_from_slice(&chunk[..n.min(room)]);
            }
        });
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap_or_else(|p| p.into_inner())).into_owned()
    }
}

/// A running (or finished) application under test and the Job Object that
/// contains its whole process tree. Dropping it kills the tree.
#[derive(Debug)]
pub struct LaunchedProcess {
    spawned: sys::Spawned,
    spec: LaunchSpec,
    stdout: OutputBuffer,
    stderr: OutputBuffer,
    ended_by_harness: AtomicBool,
}

impl LaunchedProcess {
    /// Start the application suspended, place it in a fresh Job Object, then
    /// let it run - so no child it spawns can escape the job.
    pub fn launch(spec: &LaunchSpec) -> Result<Self> {
        if let Some(p) = spec.limits.cpu_percent
            && !(1..=100).contains(&p)
        {
            return Err(WinTestError::Invalid(format!(
                "cpu_percent must be 1..=100, got {p}"
            )));
        }
        let (spawned, out, err) = sys::spawn(spec)?;
        let this = Self {
            spawned,
            spec: spec.clone(),
            stdout: OutputBuffer::default(),
            stderr: OutputBuffer::default(),
            ended_by_harness: AtomicBool::new(false),
        };
        if let Some(out) = out {
            this.stdout.pump(out);
        }
        if let Some(err) = err {
            this.stderr.pump(err);
        }
        tracing::debug!(pid = this.pid(), program = %spec.program.display(), "launched application under test");
        Ok(this)
    }

    pub fn pid(&self) -> u32 {
        self.spawned.pid()
    }

    pub fn spec(&self) -> &LaunchSpec {
        &self.spec
    }

    /// Exit information if the root process has ended, without blocking.
    pub fn try_exit(&self) -> Result<Option<ExitInfo>> {
        self.wait_exit(Duration::ZERO)
    }

    /// Wait up to `timeout` for the root process to end.
    pub fn wait_exit(&self, timeout: Duration) -> Result<Option<ExitInfo>> {
        Ok(self
            .spawned
            .wait(timeout)?
            .map(|code| ExitInfo::classify(code, self.ended_by_harness.load(Ordering::SeqCst))))
    }

    pub fn is_running(&self) -> Result<bool> {
        Ok(self.try_exit()?.is_none())
    }

    /// Top-level windows owned by the root process.
    pub fn windows(&self) -> Result<Vec<WindowInfo>> {
        window::windows_of_process(self.pid())
    }

    /// Wait for the application's main window: its first visible, unowned,
    /// non-empty top-level window. Fails early if the process exits first.
    pub fn wait_for_main_window(&self, timeout: Duration) -> Result<WindowInfo> {
        self.wait_for_main_window_until(&Deadline::after(timeout))
    }

    pub(crate) fn wait_for_main_window_until(&self, deadline: &Deadline) -> Result<WindowInfo> {
        deadline.poll(
            "the application's main window",
            Duration::from_millis(50),
            || {
                if let Some(w) = window::main_window_of(&self.windows()?) {
                    return Ok(Some(w));
                }
                match self.try_exit()? {
                    Some(exit) => Err(WinTestError::ProcessExited { code: exit.code }),
                    None => Ok(None),
                }
            },
        )
    }

    /// Process ids of every other process in the job (children, grandchildren).
    pub fn child_pids(&self) -> Result<Vec<u32>> {
        let root = self.pid();
        Ok(self
            .spawned
            .job_pids()?
            .into_iter()
            .filter(|p| *p != root)
            .collect())
    }

    /// Ask the application to close (`WM_CLOSE` to its top-level windows), wait
    /// up to `grace`, then kill whatever is left of the process tree.
    ///
    /// `WM_CLOSE` is posted, not sent, and only to windows of this process.
    pub fn close_gracefully(&self, grace: Duration) -> Result<ExitInfo> {
        self.close_gracefully_until(grace, &CancelFlag::new())
    }

    pub(crate) fn close_gracefully_until(
        &self,
        grace: Duration,
        cancel: &CancelFlag,
    ) -> Result<ExitInfo> {
        if let Some(exit) = self.try_exit()? {
            // Already gone on its own; still reap any surviving children.
            self.spawned.kill_job(HARNESS_KILL_EXIT_CODE)?;
            return Ok(exit);
        }
        // From here on the exit is something the harness asked for.
        self.ended_by_harness.store(true, Ordering::SeqCst);
        for w in self.windows()? {
            if let Err(e) = window::request_close(w.handle) {
                tracing::debug!(error = %e, "WM_CLOSE could not be posted");
            }
        }
        let waited =
            Deadline::new(grace, cancel).poll("graceful exit", Duration::from_millis(25), || {
                self.try_exit()
            });
        match waited {
            Ok(exit) => {
                self.spawned.kill_job(HARNESS_KILL_EXIT_CODE)?;
                Ok(exit)
            }
            Err(WinTestError::Timeout { .. } | WinTestError::Cancelled) => self.kill(),
            Err(e) => Err(e),
        }
    }

    /// Terminate the whole process tree immediately.
    pub fn kill(&self) -> Result<ExitInfo> {
        if let Some(exit) = self.try_exit()? {
            self.spawned.kill_job(HARNESS_KILL_EXIT_CODE)?;
            return Ok(exit);
        }
        self.ended_by_harness.store(true, Ordering::SeqCst);
        self.spawned.kill_job(HARNESS_KILL_EXIT_CODE)?;
        match self.wait_exit(Duration::from_secs(5))? {
            Some(exit) => Ok(exit),
            None => Err(WinTestError::Timeout {
                what: "process termination".into(),
                waited_ms: 5000,
            }),
        }
    }

    /// Everything the application wrote to stdout so far (empty unless
    /// launched with `capture_output`).
    pub fn stdout(&self) -> String {
        self.stdout.text()
    }

    pub fn stderr(&self) -> String {
        self.stderr.text()
    }
}

/// Whether a process with this id currently exists and has not exited.
pub fn process_is_running(pid: u32) -> Result<bool> {
    sys::process_is_running(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_are_classified() {
        assert!(!ExitInfo::classify(0, false).crashed());
        let nz = ExitInfo::classify(3, false);
        assert_eq!(nz.kind, ExitKind::NonZero);
        assert!(nz.crashed());
        let av = ExitInfo::classify(0xC000_0005, false);
        assert_eq!(
            av.kind,
            ExitKind::Exception {
                name: "STATUS_ACCESS_VIOLATION".into()
            }
        );
        assert!(av.crashed());
    }

    #[test]
    fn a_harness_kill_is_never_a_crash() {
        let killed = ExitInfo::classify(HARNESS_KILL_EXIT_CODE, true);
        assert_eq!(killed.kind, ExitKind::NonZero);
        assert!(!killed.crashed());
    }

    #[test]
    fn exit_info_serialises_flat() {
        let v = serde_json::to_value(ExitInfo::classify(0xC000_0409, false)).unwrap();
        assert_eq!(v["kind"], "exception");
        assert_eq!(v["code"], 0xC000_0409u32);
        let back: ExitInfo = serde_json::from_value(v).unwrap();
        assert!(back.crashed());
    }

    #[test]
    fn launch_rejects_an_impossible_cpu_limit() {
        let mut spec = LaunchSpec::new("whatever.exe");
        spec.limits.cpu_percent = Some(0);
        assert!(matches!(
            LaunchedProcess::launch(&spec),
            Err(WinTestError::Invalid(_))
        ));
    }
}
