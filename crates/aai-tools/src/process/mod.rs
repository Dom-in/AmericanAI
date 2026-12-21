//! Child process execution with a hard, whole-tree timeout.
//!
//! On Windows every child is started suspended, placed in a Job Object with
//! `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, and only then resumed. Anything it
//! spawns inherits the job, so terminating (or merely dropping) the job kills
//! the entire tree: there is no window in which a grandchild can escape, and
//! no orphan survives a timeout, a cancellation or the end of the call.
//!
//! The job is also a (limited) sandbox: breakaway is forbidden, the tree is
//! capped at 512 live processes, crashes do not hang on
//! error dialogs, and UI restrictions cut the tree off from the user's
//! desktop session (clipboard, other processes' windows and USER handles,
//! global atoms, system/display settings, desktops, logoff). What it does
//! *not* do: the processes still run under the user's own token, so they can
//! read and write anything the user can, use the network, and reach the
//! user's credential stores. Confining the file system would need an
//! AppContainer or a low-integrity token plus relabelled toolchain
//! directories; that is why commands that execute project code are held for
//! approval instead of being treated as contained.
//!
//! On other platforms only the direct child is killed (documented limitation;
//! the product targets Windows first).

use crate::error::ToolError;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

/// One process to run.
#[derive(Debug, Clone)]
pub struct ProcessSpec {
    /// Resolved executable (or `.cmd`/`.bat`) path.
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// The complete environment; nothing else is inherited.
    pub env: Vec<(OsString, OsString)>,
    pub timeout: Duration,
    /// Cap per stream; beyond it the head and tail are kept.
    pub max_output_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessOutput {
    /// `None` when the process was killed.
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    /// True when the time limit was hit and the tree was killed.
    pub timed_out: bool,
    pub duration: Duration,
}

/// Run a process to completion, the time limit, or cancellation. The process
/// gets no stdin, exactly the environment in the spec, and is always confined
/// to a kill-on-close job.
pub async fn run_process(
    spec: ProcessSpec,
    cancel: &CancellationToken,
) -> Result<ProcessOutput, ToolError> {
    run_process_tapped(spec, cancel, None).await
}

/// [`run_process`] that also copies everything printed to `tap` as it
/// arrives. The tap keeps what was printed when the process is cancelled.
pub async fn run_process_tapped(
    spec: ProcessSpec,
    cancel: &CancellationToken,
    tap: Option<&OutputTap>,
) -> Result<ProcessOutput, ToolError> {
    let started = Instant::now();
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args)
        .current_dir(&spec.cwd)
        .env_clear()
        .envs(spec.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(tree::CREATION_FLAGS);

    let mut child = cmd.spawn().map_err(|e| {
        ToolError::Execution(format!("failed to start {}: {e}", spec.program.display()))
    })?;

    let guard = match tree::TreeGuard::attach(&child) {
        Ok(g) => g,
        Err(e) => {
            // Never let a process run outside a job: kill it while still suspended.
            if let Err(kill_error) = child.start_kill() {
                tracing::error!(error = %kill_error, "failed to kill a process that could not be confined to a job");
            }
            return Err(e);
        }
    };

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| ToolError::Execution("child stdout was not captured".into()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| ToolError::Execution("child stderr was not captured".into()))?;
    let cap = spec.max_output_bytes;
    let out_task = tokio::spawn(capture(stdout, cap, tap.cloned()));
    let err_task = tokio::spawn(capture(stderr, cap, tap.cloned()));

    enum End {
        Exited(std::process::ExitStatus),
        TimedOut,
        Cancelled,
    }
    let end = tokio::select! {
        biased;
        _ = cancel.cancelled() => End::Cancelled,
        waited = tokio::time::timeout(spec.timeout, child.wait()) => match waited {
            Ok(Ok(status)) => End::Exited(status),
            Ok(Err(e)) => {
                guard.terminate();
                return Err(ToolError::io("waiting for child process", e));
            }
            Err(_) => End::TimedOut,
        },
    };

    // Always tear the tree down: on timeout this is the kill, and after a
    // normal exit it removes background descendants that would otherwise
    // outlive the call and keep the output pipes open.
    guard.terminate();
    if !matches!(end, End::Exited(_)) {
        if let Err(e) = child.start_kill() {
            // Already dead through the job is the normal case.
            tracing::debug!(error = %e, "direct child kill after job termination");
        }
        child
            .wait()
            .await
            .map_err(|e| ToolError::io("reaping killed child process", e))?;
    }

    let stdout = join_capture(out_task).await?;
    let stderr = join_capture(err_task).await?;
    drop(guard);

    let (exit_code, timed_out) = match end {
        End::Cancelled => return Err(ToolError::Cancelled),
        End::Exited(status) => (status.code(), false),
        End::TimedOut => (None, true),
    };
    Ok(ProcessOutput {
        exit_code,
        stdout: stdout.text,
        stderr: stderr.text,
        stdout_truncated: stdout.truncated,
        stderr_truncated: stderr.truncated,
        timed_out,
        duration: started.elapsed(),
    })
}

async fn join_capture(
    task: tokio::task::JoinHandle<std::io::Result<Captured>>,
) -> Result<Captured, ToolError> {
    task.await
        .map_err(|e| ToolError::Execution(format!("output reader failed: {e}")))?
        .map_err(|e| ToolError::io("reading process output", e))
}

#[derive(Debug)]
struct Captured {
    text: String,
    truncated: bool,
}

/// Drain a stream completely (so the child never blocks on a full pipe) while
/// retaining at most `cap` bytes: the first half and the most recent half.
async fn capture<R: AsyncRead + Unpin>(
    mut reader: R,
    cap: usize,
    tap: Option<OutputTap>,
) -> std::io::Result<Captured> {
    let head_cap = cap / 2;
    let tail_cap = cap - head_cap;
    let mut head: Vec<u8> = Vec::new();
    let mut tail: VecDeque<u8> = VecDeque::new();
    let mut dropped: u64 = 0;
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        let mut chunk = &buf[..n];
        if let Some(tap) = &tap {
            tap.push(chunk);
        }
        if head.len() < head_cap {
            let take = (head_cap - head.len()).min(chunk.len());
            head.extend_from_slice(&chunk[..take]);
            chunk = &chunk[take..];
        }
        tail.extend(chunk.iter().copied());
        if tail.len() > tail_cap {
            let excess = tail.len() - tail_cap;
            tail.drain(..excess);
            dropped += excess as u64;
        }
    }
    let tail: Vec<u8> = tail.into_iter().collect();
    let mut text = String::from_utf8_lossy(&head).into_owned();
    if dropped > 0 {
        text.push_str(&format!("\n[... {dropped} bytes of output omitted ...]\n"));
    }
    text.push_str(&String::from_utf8_lossy(&tail));
    Ok(Captured {
        text,
        truncated: dropped > 0,
    })
}

mod env;
mod home;
mod tap;

pub use home::{employee_home, with_employee_home};
pub use tap::OutputTap;

pub use env::{find_program, is_secret_env_name, scrubbed_env, tool_env};
#[cfg(test)]
use env::{find_program_in, scrub_env, with_anonymous_ssh, with_forced_git_config};

#[cfg(windows)]
#[path = "tree_windows.rs"]
mod tree;

#[cfg(not(windows))]
#[path = "tree_other.rs"]
mod tree;

#[cfg(windows)]
#[path = "system_windows.rs"]
pub mod system;

#[cfg(not(windows))]
#[path = "system_other.rs"]
pub mod system;

#[cfg(test)]
mod tests;
