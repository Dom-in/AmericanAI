//! Child process execution with a hard, whole-tree timeout.
//!
//! On Windows every child is started suspended, placed in a Job Object with
//! `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, and only then resumed. Anything it
//! spawns inherits the job, so terminating (or merely dropping) the job kills
//! the entire tree: there is no window in which a grandchild can escape, and
//! no orphan survives a timeout, a cancellation or the end of the call.
//!
//! On other platforms only the direct child is killed (documented limitation;
//! the product targets Windows first).

use crate::error::ToolError;
use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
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
    let out_task = tokio::spawn(capture(stdout, cap));
    let err_task = tokio::spawn(capture(stderr, cap));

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
async fn capture<R: AsyncRead + Unpin>(mut reader: R, cap: usize) -> std::io::Result<Captured> {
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

/// True for environment variable names that look like they carry a secret.
pub fn is_secret_env_name(name: &str) -> bool {
    const MARKERS: &[&str] = &[
        "KEY",
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "CREDENTIAL",
        "PRIVATE",
        "AUTH",
    ];
    const SUFFIXES: &[&str] = &["DATABASE_URL", "CONNECTION_STRING", "CONNECTIONSTRING"];
    let upper = name.to_uppercase();
    MARKERS.iter().any(|m| upper.contains(m)) || SUFFIXES.iter().any(|s| upper.ends_with(s))
}

/// The parent environment minus anything whose name looks like a secret.
pub fn scrubbed_env() -> Vec<(OsString, OsString)> {
    scrub_env(std::env::vars_os())
}

pub(crate) fn scrub_env(
    vars: impl Iterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    vars.filter(|(name, _)| !is_secret_env_name(&name.to_string_lossy()))
        .collect()
}

/// Locate a bare program name on `PATH`.
///
/// Only absolute `PATH` entries are searched and never the working directory,
/// so a file planted in the workspace (`cargo.exe`, `git.cmd`) cannot
/// impersonate an allowlisted tool.
pub fn find_program(name: &str) -> Option<PathBuf> {
    find_program_in(name, &std::env::var_os("PATH").unwrap_or_default())
}

pub(crate) fn find_program_in(name: &str, path_var: &OsStr) -> Option<PathBuf> {
    if name.is_empty() || name.contains(['/', '\\', ':']) {
        return None;
    }
    let has_extension = Path::new(name).extension().is_some();
    let candidates: Vec<String> = if cfg!(windows) && !has_extension {
        [".exe", ".cmd", ".bat", ".com"]
            .iter()
            .map(|ext| format!("{name}{ext}"))
            .collect()
    } else {
        vec![name.to_string()]
    };
    for dir in std::env::split_paths(path_var) {
        if !dir.is_absolute() {
            continue;
        }
        for candidate in &candidates {
            let full = dir.join(candidate);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

#[cfg(windows)]
mod tree {
    use crate::error::ToolError;
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Threading::{
        CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
    };

    /// Start suspended (so the job is attached before any code runs) and without a console window.
    pub const CREATION_FLAGS: u32 = CREATE_SUSPENDED | CREATE_NO_WINDOW;

    /// Owns the Job Object. Dropping it closes the handle, and the
    /// kill-on-close limit then terminates every process still in the job.
    pub struct TreeGuard {
        job: HANDLE,
    }

    // SAFETY: a job handle is a process-wide kernel object reference; the
    // Win32 calls made on it are thread-safe.
    unsafe impl Send for TreeGuard {}
    // SAFETY: as above; `&TreeGuard` only exposes thread-safe kernel calls.
    unsafe impl Sync for TreeGuard {}

    fn last_error(what: &str) -> ToolError {
        ToolError::Execution(format!("{what}: {}", std::io::Error::last_os_error()))
    }

    impl TreeGuard {
        pub fn attach(child: &tokio::process::Child) -> Result<Self, ToolError> {
            let process = child.raw_handle().ok_or_else(|| {
                ToolError::Execution("child process exited before it could be confined".into())
            })?;
            let pid = child
                .id()
                .ok_or_else(|| ToolError::Execution("child process has no id".into()))?;

            // SAFETY: null attributes and name are valid arguments; the result is checked.
            let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if job.is_null() {
                return Err(last_error("CreateJobObjectW failed"));
            }
            let guard = Self { job };

            // SAFETY: the struct is plain data for which all-zero is a valid value.
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            // SAFETY: `info` is a live, correctly sized structure of the class being set.
            let ok = unsafe {
                SetInformationJobObject(
                    guard.job,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast::<c_void>(),
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            };
            if ok == 0 {
                return Err(last_error("SetInformationJobObject failed"));
            }
            // SAFETY: both handles are valid for the duration of the call.
            if unsafe { AssignProcessToJobObject(guard.job, process as HANDLE) } == 0 {
                return Err(last_error("AssignProcessToJobObject failed"));
            }
            resume_process(pid)?;
            Ok(guard)
        }

        /// Kill every process in the job now.
        pub fn terminate(&self) {
            // SAFETY: the job handle is valid until drop.
            if unsafe { TerminateJobObject(self.job, 1) } == 0 {
                tracing::error!(error = %std::io::Error::last_os_error(), "TerminateJobObject failed; relying on kill-on-close");
            }
        }
    }

    impl Drop for TreeGuard {
        fn drop(&mut self) {
            // SAFETY: the handle was returned by CreateJobObjectW and is closed exactly once.
            unsafe { CloseHandle(self.job) };
        }
    }

    /// Resume the initial thread of a process created with CREATE_SUSPENDED.
    fn resume_process(pid: u32) -> Result<(), ToolError> {
        // SAFETY: plain snapshot call; the result is checked.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(last_error("CreateToolhelp32Snapshot failed"));
        }
        // SAFETY: plain data; all-zero is valid.
        let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
        entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut resumed = 0u32;
        // SAFETY: `entry` is a correctly sized THREADENTRY32 and the snapshot handle is valid.
        let mut more = unsafe { Thread32First(snapshot, &mut entry) } != 0;
        while more {
            if entry.th32OwnerProcessID == pid {
                // SAFETY: the thread id came from the snapshot; the handle is checked and closed.
                let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
                if !thread.is_null() {
                    // SAFETY: `thread` is a valid handle with suspend/resume access.
                    if unsafe { ResumeThread(thread) } != u32::MAX {
                        resumed += 1;
                    }
                    // SAFETY: closing the handle opened above.
                    unsafe { CloseHandle(thread) };
                }
            }
            // SAFETY: as for Thread32First.
            more = unsafe { Thread32Next(snapshot, &mut entry) } != 0;
        }
        // SAFETY: closing the snapshot handle opened above.
        unsafe { CloseHandle(snapshot) };
        if resumed == 0 {
            return Err(ToolError::Execution(
                "could not resume the suspended child process".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod tree {
    use crate::error::ToolError;

    /// No job objects here: `kill_on_drop` plus the explicit kill in
    /// `run_process` stop the direct child only.
    pub struct TreeGuard;

    impl TreeGuard {
        pub fn attach(_child: &tokio::process::Child) -> Result<Self, ToolError> {
            Ok(Self)
        }

        pub fn terminate(&self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_looking_env_names_are_detected() {
        for name in [
            "OPENAI_API_KEY",
            "github_token",
            "AWS_SECRET_ACCESS_KEY",
            "DB_PASSWORD",
            "MyPasswd",
            "NPM_AUTH",
            "DATABASE_URL",
            "SSH_PRIVATE",
        ] {
            assert!(is_secret_env_name(name), "{name}");
        }
        for name in [
            "PATH",
            "USERPROFILE",
            "CARGO_HOME",
            "TEMP",
            "SystemRoot",
            "HOME",
            "LANG",
            "RUSTUP_TOOLCHAIN",
        ] {
            assert!(!is_secret_env_name(name), "{name}");
        }
    }

    #[test]
    fn scrubbing_drops_only_secret_variables() {
        let vars = vec![
            (OsString::from("PATH"), OsString::from("/bin")),
            (OsString::from("ANTHROPIC_API_KEY"), OsString::from("sk-1")),
            (OsString::from("Gh_Token"), OsString::from("t")),
            (OsString::from("HOME"), OsString::from("/h")),
        ];
        let kept: Vec<String> = scrub_env(vars.into_iter())
            .into_iter()
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        assert_eq!(kept, vec!["PATH", "HOME"]);
    }

    #[test]
    fn program_lookup_ignores_relative_path_entries_and_explicit_paths() {
        let dir = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) {
            "mytool.cmd"
        } else {
            "mytool"
        };
        std::fs::write(dir.path().join(name), "echo hi").unwrap();
        let path_var = std::env::join_paths([
            PathBuf::from("."),
            PathBuf::from("relative"),
            dir.path().to_path_buf(),
        ])
        .unwrap();
        assert_eq!(
            find_program_in("mytool", &path_var),
            Some(dir.path().join(name))
        );
        assert_eq!(find_program_in("missing", &path_var), None);
        assert_eq!(find_program_in("./mytool", &path_var), None);
        assert_eq!(find_program_in("..\\mytool", &path_var), None);
        let only_relative = std::env::join_paths([PathBuf::from(".")]).unwrap();
        assert_eq!(find_program_in("mytool", &only_relative), None);
    }

    #[tokio::test]
    async fn capture_keeps_head_and_tail_of_oversized_output() {
        let data: Vec<u8> = (0..1000u32)
            .flat_map(|i| format!("line{i:04}\n").into_bytes())
            .collect();
        let got = capture(&data[..], 200).await.unwrap();
        assert!(got.truncated);
        assert!(got.text.starts_with("line0000\n"));
        assert!(got.text.ends_with("line0999\n"));
        assert!(got.text.contains("bytes of output omitted"));
        assert!(got.text.len() < 300);

        let small = capture(&b"hello"[..], 200).await.unwrap();
        assert!(!small.truncated);
        assert_eq!(small.text, "hello");
    }
}
