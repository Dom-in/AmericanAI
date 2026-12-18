//! Starting a server process and guaranteeing it cannot outlive the client.
//!
//! On Windows every server is started suspended and without a console window,
//! placed in a Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, and only
//! then resumed. Whatever it spawns (`npx` starts `cmd.exe`, which starts
//! `node`, which may start more) inherits the job, so closing or terminating
//! the job kills the whole tree: nothing leaks on shutdown, on a crash of the
//! application, or when a connection is simply dropped.
//!
//! On other platforms only the direct child is killed (documented limitation;
//! the product targets Windows first).

use crate::error::{McpError, McpResult};
use crate::transport::env;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};

/// Exactly what to execute. `env` is the complete environment.
#[derive(Debug, Clone)]
pub struct ProcessSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: BTreeMap<String, String>,
}

/// A running server process with its pipes and its tree guard.
pub struct SpawnedProcess {
    pub child: Child,
    pub guard: TreeGuard,
    pub pid: u32,
    pub stdin: ChildStdin,
    pub stdout: ChildStdout,
    pub stderr: ChildStderr,
}

/// Find the file to execute for a configured command.
///
/// A bare name is searched on the child's `PATH` (absolute entries only, never
/// the working directory) trying the usual Windows extensions, so `npx`
/// resolves to `npx.cmd`. A path is used as given, relative to `cwd`.
pub fn resolve_program(
    command: &str,
    child_env: &BTreeMap<String, String>,
    cwd: Option<&Path>,
) -> McpResult<PathBuf> {
    let not_found = || McpError::Spawn(format!("program {command:?} was not found"));
    let has_separator = command.contains(['/', '\\']) || Path::new(command).is_absolute();
    if has_separator {
        let path = Path::new(command);
        let full = match (path.is_absolute(), cwd) {
            (false, Some(cwd)) => cwd.join(path),
            _ => path.to_path_buf(),
        };
        return with_extension(&full).ok_or_else(not_found);
    }
    let path_var = env::lookup(child_env, "PATH").unwrap_or_default();
    for dir in std::env::split_paths(path_var) {
        if !dir.is_absolute() {
            continue;
        }
        if let Some(found) = with_extension(&dir.join(command)) {
            return Ok(found);
        }
    }
    Err(not_found())
}

/// The path itself if it is a file, else (on Windows, when it has no
/// extension) the first of `.exe`, `.cmd`, `.bat`, `.com` that exists.
fn with_extension(path: &Path) -> Option<PathBuf> {
    if path.extension().is_some() && path.is_file() {
        return Some(path.to_path_buf());
    }
    if cfg!(windows) {
        for ext in ["exe", "cmd", "bat", "com"] {
            let mut name = path.as_os_str().to_os_string();
            name.push(".");
            name.push(ext);
            let candidate = PathBuf::from(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    path.is_file().then(|| path.to_path_buf())
}

/// Start the process with piped stdio, confined to a kill-on-close job.
///
/// `.cmd`/`.bat` programs are run through `cmd.exe` by the standard library,
/// which quotes the arguments safely and refuses arguments that cannot be
/// passed to a batch file without being reinterpreted.
pub fn spawn(spec: &ProcessSpec) -> McpResult<SpawnedProcess> {
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args)
        .env_clear()
        .envs(&spec.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(cwd) = &spec.cwd {
        cmd.current_dir(cwd);
    }
    #[cfg(windows)]
    cmd.creation_flags(tree::CREATION_FLAGS);

    let mut child = cmd
        .spawn()
        .map_err(|e| McpError::Spawn(format!("{}: {e}", spec.program.display())))?;
    let guard = match TreeGuard::attach(&child) {
        Ok(guard) => guard,
        Err(error) => {
            // Never let a server run outside a job: kill it while it is still suspended.
            if let Err(kill_error) = child.start_kill() {
                tracing::error!(error = %kill_error, "failed to kill a server process that could not be confined to a job");
            }
            return Err(error);
        }
    };
    let pid = child
        .id()
        .ok_or_else(|| McpError::Spawn("server process exited immediately".into()))?;
    let missing = |what: &str| McpError::Spawn(format!("server {what} was not captured"));
    let stdin = child.stdin.take().ok_or_else(|| missing("stdin"))?;
    let stdout = child.stdout.take().ok_or_else(|| missing("stdout"))?;
    let stderr = child.stderr.take().ok_or_else(|| missing("stderr"))?;
    Ok(SpawnedProcess {
        child,
        guard,
        pid,
        stdin,
        stdout,
        stderr,
    })
}

pub use tree::TreeGuard;

#[cfg(windows)]
mod tree {
    use crate::error::{McpError, McpResult};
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

    fn last_error(what: &str) -> McpError {
        McpError::Spawn(format!("{what}: {}", std::io::Error::last_os_error()))
    }

    impl TreeGuard {
        pub fn attach(child: &tokio::process::Child) -> McpResult<Self> {
            let process = child.raw_handle().ok_or_else(|| {
                McpError::Spawn("server process exited before it could be confined".into())
            })?;
            let pid = child
                .id()
                .ok_or_else(|| McpError::Spawn("server process has no id".into()))?;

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
    fn resume_process(pid: u32) -> McpResult<()> {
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
            return Err(McpError::Spawn(
                "could not resume the suspended server process".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod tree {
    use crate::error::McpResult;

    /// No process-tree control on this platform; the direct child is killed on drop by tokio.
    pub struct TreeGuard;

    impl TreeGuard {
        pub fn attach(_child: &tokio::process::Child) -> McpResult<Self> {
            Ok(Self)
        }
        pub fn terminate(&self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_names_are_found_on_the_child_path_only() {
        let dir = tempfile::tempdir().unwrap();
        let ext = if cfg!(windows) { "cmd" } else { "sh" };
        let shim = dir.path().join(format!("mytool.{ext}"));
        std::fs::write(&shim, "@echo off\r\n").unwrap();
        let name = if cfg!(windows) {
            "mytool".to_string()
        } else {
            format!("mytool.{ext}")
        };

        let env: BTreeMap<String, String> =
            [("PATH".to_string(), dir.path().display().to_string())].into();
        assert_eq!(resolve_program(&name, &env, None).unwrap(), shim);

        // Not on PATH: not found, even though the working directory contains it.
        let empty: BTreeMap<String, String> = [("PATH".to_string(), String::new())].into();
        assert!(matches!(
            resolve_program(&name, &empty, Some(dir.path())),
            Err(McpError::Spawn(_))
        ));

        // Relative PATH entries are ignored.
        let relative: BTreeMap<String, String> = [("PATH".to_string(), ".".to_string())].into();
        assert!(resolve_program(&name, &relative, Some(dir.path())).is_err());
    }

    #[test]
    fn explicit_paths_resolve_against_the_working_directory() {
        let dir = tempfile::tempdir().unwrap();
        let ext = if cfg!(windows) { "bat" } else { "sh" };
        std::fs::create_dir(dir.path().join("bin")).unwrap();
        let file = dir.path().join("bin").join(format!("run.{ext}"));
        std::fs::write(&file, "").unwrap();
        let env = BTreeMap::new();
        assert_eq!(
            resolve_program(&format!("bin/run.{ext}"), &env, Some(dir.path())).unwrap(),
            dir.path().join(format!("bin/run.{ext}"))
        );
        assert_eq!(
            resolve_program(file.to_str().unwrap(), &env, None).unwrap(),
            file
        );
        if cfg!(windows) {
            assert_eq!(
                resolve_program("bin/run", &env, Some(dir.path())).unwrap(),
                dir.path().join("bin/run.bat")
            );
        }
        assert!(resolve_program("bin/absent", &env, Some(dir.path())).is_err());
    }
}
