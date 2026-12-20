//! Starting a vendor CLI: no shell, exact environment, controlled stdin,
//! bounded output, a timeout, and a killable process tree.

use crate::error::{ExtAgentError, ExtResult};
use crate::job::TreeGuard;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};
use tokio_util::sync::CancellationToken;

/// Stdin of the child.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StdinSource {
    /// Closed: the CLI reads EOF.
    Null,
    /// Read-only handle to this file (the prompt), then EOF.
    File(PathBuf),
}

/// Everything needed to start one process. Built by the runner from a
/// validated spec; never from model output.
#[derive(Debug, Clone)]
pub struct LaunchPlan {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    /// The complete environment; nothing else is inherited.
    pub env: Vec<(OsString, OsString)>,
    pub stdin: StdinSource,
    pub timeout: Duration,
    /// Cap on retained stdout; beyond it the head and tail are kept.
    pub max_stdout_bytes: usize,
    pub max_stderr_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExitKind {
    /// Exited by itself with this code (`None` if killed by a signal).
    Exited(Option<i32>),
    /// The time limit was hit; the tree was killed.
    TimedOut,
    /// The line watcher asked to stop (a usage limit), or a protocol client
    /// gave up; the tree was killed.
    Stopped { reason: String },
    /// A protocol agent reported the end of its task and was then shut down.
    TurnEnded,
}

/// Called with each complete stdout line while the CLI runs. Returning
/// `Some(reason)` kills the tree and ends the run with [`ExitKind::Stopped`].
pub type LineWatch = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// Longest line handed to a [`LineWatch`]; longer lines are skipped.
const MAX_WATCHED_LINE: usize = 1024 * 1024;

#[derive(Debug, Clone)]
pub struct LaunchOutcome {
    pub exit: ExitKind,
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    pub duration: Duration,
}

impl LaunchOutcome {
    pub fn success(&self) -> bool {
        self.exit == ExitKind::Exited(Some(0))
    }
}

/// Run to completion, the time limit, or cancellation (which returns
/// [`ExtAgentError::Cancelled`] after the whole tree is dead).
pub async fn launch(plan: &LaunchPlan, cancel: &CancellationToken) -> ExtResult<LaunchOutcome> {
    launch_watched(plan, cancel, None).await
}

/// A started process and the guard that can kill its whole tree.
pub(crate) struct Confined {
    pub child: Child,
    pub guard: TreeGuard,
}

/// Start the program with no shell, the plan's exact environment and this
/// stdin, inside a killable process tree. `plan.stdin` is the caller's concern.
pub(crate) fn spawn_confined(plan: &LaunchPlan, stdin: Stdio) -> ExtResult<Confined> {
    let mut cmd = Command::new(&plan.program);
    cmd.args(&plan.args)
        .current_dir(&plan.cwd)
        .env_clear()
        .envs(plan.env.iter().map(|(k, v)| (k, v)))
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(crate::job::CREATION_FLAGS);
    #[cfg(unix)]
    cmd.process_group(0);

    let mut child = cmd.spawn().map_err(|e| ExtAgentError::Spawn {
        program: plan.program.display().to_string(),
        message: e.to_string(),
    })?;
    match TreeGuard::attach(&child) {
        Ok(guard) => Ok(Confined { child, guard }),
        Err(e) => {
            // Never let it run unconfined: kill it while still suspended.
            if let Err(kill) = child.start_kill() {
                tracing::error!(error = %kill, "failed to kill an unconfined child");
            }
            Err(e)
        }
    }
}

/// [`launch`] with a watcher on stdout lines.
pub async fn launch_watched(
    plan: &LaunchPlan,
    cancel: &CancellationToken,
    watch: Option<LineWatch>,
) -> ExtResult<LaunchOutcome> {
    if cancel.is_cancelled() {
        return Err(ExtAgentError::Cancelled);
    }
    let started = Instant::now();
    let stdin = match &plan.stdin {
        StdinSource::Null => Stdio::null(),
        StdinSource::File(path) => Stdio::from(
            std::fs::File::open(path)
                .map_err(|e| ExtAgentError::io("opening the prompt file", e))?,
        ),
    };
    let Confined { mut child, guard } = spawn_confined(plan, stdin)?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| ExtAgentError::ProcessControl("stdout was not captured".into()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| ExtAgentError::ProcessControl("stderr was not captured".into()))?;
    let stop = CancellationToken::new();
    let stop_reason: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let watcher = watch.map(|w| Watcher {
        watch: w,
        stop: stop.clone(),
        reason: stop_reason.clone(),
    });
    let out_task = tokio::spawn(capture(stdout, plan.max_stdout_bytes, watcher));
    let err_task = tokio::spawn(capture(stderr, plan.max_stderr_bytes, None));

    enum End {
        Exited(std::process::ExitStatus),
        TimedOut,
        Cancelled,
        Stopped,
    }
    let end = tokio::select! {
        biased;
        _ = cancel.cancelled() => End::Cancelled,
        _ = stop.cancelled() => End::Stopped,
        waited = tokio::time::timeout(plan.timeout, child.wait()) => match waited {
            Ok(Ok(status)) => End::Exited(status),
            Ok(Err(e)) => {
                guard.terminate();
                return Err(ExtAgentError::io("waiting for the CLI", e));
            }
            Err(_) => End::TimedOut,
        },
    };
    // Always tear the tree down: on timeout or cancel this is the kill; after
    // a normal exit it removes leftovers that would hold the pipes open.
    guard.terminate();
    if !matches!(end, End::Exited(_)) {
        if let Err(e) = child.start_kill() {
            tracing::debug!(error = %e, "direct child kill after job termination");
        }
        child
            .wait()
            .await
            .map_err(|e| ExtAgentError::io("reaping the killed CLI", e))?;
    }
    let out = join(out_task).await?;
    let err = join(err_task).await?;
    drop(guard);
    let exit = match end {
        End::Cancelled => return Err(ExtAgentError::Cancelled),
        End::Exited(status) => ExitKind::Exited(status.code()),
        End::TimedOut => ExitKind::TimedOut,
        End::Stopped => ExitKind::Stopped {
            reason: stop_reason
                .lock()
                .map_err(|_| ExtAgentError::ProcessControl("stop reason lock poisoned".into()))?
                .clone()
                .unwrap_or_else(|| "stopped by the output watcher".into()),
        },
    };
    Ok(LaunchOutcome {
        exit,
        stdout: out.text,
        stderr: err.text,
        stdout_truncated: out.truncated,
        stderr_truncated: err.truncated,
        duration: started.elapsed(),
    })
}

pub(crate) async fn join(
    task: tokio::task::JoinHandle<std::io::Result<Captured>>,
) -> ExtResult<Captured> {
    task.await
        .map_err(|e| ExtAgentError::ProcessControl(format!("output reader failed: {e}")))?
        .map_err(|e| ExtAgentError::io("reading CLI output", e))
}

pub(crate) struct Captured {
    pub text: String,
    pub truncated: bool,
}

/// Keeps at most `cap` bytes of a stream: the first half and the latest half.
/// The cut is reported in the text, on its own line, so line-based parsers
/// see at most one damaged line on each side of it.
pub(crate) struct HeadTail {
    head_cap: usize,
    tail_cap: usize,
    head: Vec<u8>,
    tail: VecDeque<u8>,
    dropped: u64,
}

impl HeadTail {
    pub(crate) fn new(cap: usize) -> Self {
        Self {
            head_cap: cap / 2,
            tail_cap: cap - cap / 2,
            head: Vec::new(),
            tail: VecDeque::new(),
            dropped: 0,
        }
    }

    pub(crate) fn push(&mut self, mut chunk: &[u8]) {
        if self.head.len() < self.head_cap {
            let take = (self.head_cap - self.head.len()).min(chunk.len());
            self.head.extend_from_slice(&chunk[..take]);
            chunk = &chunk[take..];
        }
        self.tail.extend(chunk.iter().copied());
        if self.tail.len() > self.tail_cap {
            let excess = self.tail.len() - self.tail_cap;
            self.tail.drain(..excess);
            self.dropped += excess as u64;
        }
    }

    pub(crate) fn push_line(&mut self, line: &str) {
        self.push(line.as_bytes());
        self.push(b"\n");
    }

    pub(crate) fn finish(self) -> Captured {
        let tail: Vec<u8> = self.tail.into_iter().collect();
        let mut text = String::from_utf8_lossy(&self.head).into_owned();
        if self.dropped > 0 {
            text.push_str(&format!(
                "\n[... {} bytes of output omitted ...]\n",
                self.dropped
            ));
        }
        text.push_str(&String::from_utf8_lossy(&tail));
        Captured {
            text,
            truncated: self.dropped > 0,
        }
    }
}

pub(crate) struct Watcher {
    watch: LineWatch,
    stop: CancellationToken,
    reason: Arc<Mutex<Option<String>>>,
}

impl Watcher {
    /// Feed bytes; complete lines go to the watch function until it fires.
    fn feed(&self, pending: &mut Vec<u8>, skipping: &mut bool, chunk: &[u8]) {
        for &b in chunk {
            if self.stop.is_cancelled() {
                return;
            }
            if b == b'\n' {
                if !*skipping && let Some(reason) = (self.watch)(&String::from_utf8_lossy(pending))
                {
                    match self.reason.lock() {
                        Ok(mut slot) => *slot = Some(reason),
                        Err(_) => tracing::error!("stop reason lock poisoned"),
                    }
                    self.stop.cancel();
                }
                pending.clear();
                *skipping = false;
            } else if pending.len() >= MAX_WATCHED_LINE {
                pending.clear();
                *skipping = true;
            } else if !*skipping {
                pending.push(b);
            }
        }
    }
}

/// Drain a stream completely (so the child never blocks on a full pipe)
/// while retaining at most `cap` bytes of it.
pub(crate) async fn capture<R: AsyncRead + Unpin>(
    mut reader: R,
    cap: usize,
    watcher: Option<Watcher>,
) -> std::io::Result<Captured> {
    let mut pending: Vec<u8> = Vec::new();
    let mut skipping = false;
    let mut kept = HeadTail::new(cap);
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        if let Some(w) = &watcher {
            w.feed(&mut pending, &mut skipping, &buf[..n]);
        }
        kept.push(&buf[..n]);
    }
    Ok(kept.finish())
}
