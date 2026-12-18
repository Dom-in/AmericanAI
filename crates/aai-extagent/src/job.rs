//! Whole-process-tree control for a vendor CLI.
//!
//! On Windows the CLI is started suspended, placed in a Job Object with
//! `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, and only then resumed. Everything it
//! spawns (node, git, shells, language servers) inherits the job and cannot
//! break away, so cancellation, the emergency stop, a timeout, or simply
//! dropping the guard kills the entire tree. The job also cuts the tree off
//! from the clipboard and other processes' windows.
//!
//! What a job does *not* do: the processes still run under the owner's own
//! account token. The vendor CLI can read and write whatever the owner can;
//! the worktree is the working directory, not a file-system sandbox.
//!
//! Elsewhere the CLI leads its own process group and the group is killed
//! (a descendant that starts a new session escapes; Windows is the target).

use crate::error::ExtAgentError;

#[cfg(windows)]
pub use win::{CREATION_FLAGS, TreeGuard};

#[cfg(not(windows))]
pub use other::TreeGuard;

#[cfg(windows)]
mod win {
    use super::ExtAgentError;
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
        JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOB_OBJECT_UILIMIT_DESKTOP, JOB_OBJECT_UILIMIT_DISPLAYSETTINGS,
        JOB_OBJECT_UILIMIT_EXITWINDOWS, JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES,
        JOB_OBJECT_UILIMIT_READCLIPBOARD, JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS,
        JOB_OBJECT_UILIMIT_WRITECLIPBOARD, JOBOBJECT_BASIC_UI_RESTRICTIONS,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicUIRestrictions,
        JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Threading::{
        CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
    };

    /// Start suspended (the job is attached before any code runs), no console window.
    pub const CREATION_FLAGS: u32 = CREATE_SUSPENDED | CREATE_NO_WINDOW;

    /// No breakaway flags are set, so nothing in the tree can leave the job.
    const LIMIT_FLAGS: u32 = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION
        | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;

    /// Coding agents run builds; this is a fork-bomb cap, not a tight limit.
    const MAX_ACTIVE_PROCESSES: u32 = 512;

    const UI_RESTRICTIONS: u32 = JOB_OBJECT_UILIMIT_HANDLES
        | JOB_OBJECT_UILIMIT_READCLIPBOARD
        | JOB_OBJECT_UILIMIT_WRITECLIPBOARD
        | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
        | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
        | JOB_OBJECT_UILIMIT_GLOBALATOMS
        | JOB_OBJECT_UILIMIT_DESKTOP
        | JOB_OBJECT_UILIMIT_EXITWINDOWS;

    /// Owns the Job Object. Dropping it closes the handle, and kill-on-close
    /// then terminates every process still in the job.
    pub struct TreeGuard {
        job: HANDLE,
    }

    // SAFETY: a job handle is a process-wide kernel object reference and the
    // Win32 calls made on it are thread-safe.
    unsafe impl Send for TreeGuard {}
    // SAFETY: as above; `&TreeGuard` only exposes thread-safe kernel calls.
    unsafe impl Sync for TreeGuard {}

    fn os_error(what: &str) -> ExtAgentError {
        ExtAgentError::ProcessControl(format!("{what}: {}", std::io::Error::last_os_error()))
    }

    impl TreeGuard {
        /// Confine a child started with [`CREATION_FLAGS`] and resume it.
        pub fn attach(child: &tokio::process::Child) -> Result<Self, ExtAgentError> {
            let process = child.raw_handle().ok_or_else(|| {
                ExtAgentError::ProcessControl("child exited before it could be confined".into())
            })?;
            let pid = child
                .id()
                .ok_or_else(|| ExtAgentError::ProcessControl("child process has no id".into()))?;
            Self::attach_raw(process as HANDLE, pid, true)
        }

        /// Confine a visible terminal started with `CREATE_SUSPENDED` and
        /// resume it. No UI restrictions: the owner types in it and the CLI
        /// may open the vendor's sign-in page in a browser.
        pub fn attach_std(child: &std::process::Child) -> Result<Self, ExtAgentError> {
            use std::os::windows::io::AsRawHandle;
            Self::attach_raw(child.as_raw_handle() as HANDLE, child.id(), false)
        }

        fn attach_raw(process: HANDLE, pid: u32, restrict_ui: bool) -> Result<Self, ExtAgentError> {
            // SAFETY: null attributes and name are valid; the result is checked.
            let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if job.is_null() {
                return Err(os_error("CreateJobObjectW failed"));
            }
            let guard = Self { job };
            // SAFETY: plain data for which all-zero is valid.
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
            info.BasicLimitInformation.LimitFlags = LIMIT_FLAGS;
            info.BasicLimitInformation.ActiveProcessLimit = MAX_ACTIVE_PROCESSES;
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
                return Err(os_error("SetInformationJobObject failed"));
            }
            let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS {
                UIRestrictionsClass: if restrict_ui { UI_RESTRICTIONS } else { 0 },
            };
            // SAFETY: `ui` is a live, correctly sized structure of the class being set.
            let ok = unsafe {
                SetInformationJobObject(
                    guard.job,
                    JobObjectBasicUIRestrictions,
                    (&raw const ui).cast::<c_void>(),
                    std::mem::size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>() as u32,
                )
            };
            if ok == 0 {
                return Err(os_error("SetInformationJobObject (UI restrictions) failed"));
            }
            // SAFETY: both handles are valid for the duration of the call.
            if unsafe { AssignProcessToJobObject(guard.job, process) } == 0 {
                return Err(os_error("AssignProcessToJobObject failed"));
            }
            resume_process(pid)?;
            Ok(guard)
        }

        /// Stop owning the tree without killing it: kill-on-close is cleared
        /// before the handle closes (a finished login window leaves the
        /// browser it opened alone).
        pub fn release(self) {
            // SAFETY: plain data for which all-zero is valid.
            let info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
            // SAFETY: `info` is a live, correctly sized structure of the class being set.
            let ok = unsafe {
                SetInformationJobObject(
                    self.job,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast::<c_void>(),
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            };
            if ok == 0 {
                tracing::error!(
                    error = %std::io::Error::last_os_error(),
                    "could not clear kill-on-close; closing the job ends its processes"
                );
            }
        }

        /// Kill every process in the job now.
        pub fn terminate(&self) {
            // SAFETY: the job handle is valid until drop.
            if unsafe { TerminateJobObject(self.job, 1) } == 0 {
                tracing::error!(
                    error = %std::io::Error::last_os_error(),
                    "TerminateJobObject failed; relying on kill-on-close"
                );
            }
        }
    }

    impl Drop for TreeGuard {
        fn drop(&mut self) {
            // SAFETY: the handle came from CreateJobObjectW and is closed exactly once.
            unsafe { CloseHandle(self.job) };
        }
    }

    /// Resume the initial thread of a process created suspended.
    fn resume_process(pid: u32) -> Result<(), ExtAgentError> {
        // SAFETY: plain snapshot call; the result is checked.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(os_error("CreateToolhelp32Snapshot failed"));
        }
        // SAFETY: plain data; all-zero is valid.
        let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
        entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut resumed = 0u32;
        // SAFETY: `entry` is correctly sized and the snapshot handle is valid.
        let mut more = unsafe { Thread32First(snapshot, &mut entry) } != 0;
        while more {
            if entry.th32OwnerProcessID == pid {
                // SAFETY: the thread id came from the snapshot; the handle is checked and closed.
                let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
                if !thread.is_null() {
                    // SAFETY: valid handle with suspend/resume access.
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
            return Err(ExtAgentError::ProcessControl(
                "could not resume the suspended child process".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod other {
    use super::ExtAgentError;

    /// The child leads its own process group (the launcher sets
    /// `process_group(0)`), so killing the group kills its descendants,
    /// unless one of them deliberately starts a new session.
    pub struct TreeGuard {
        pgid: i32,
    }

    impl TreeGuard {
        pub fn attach(child: &tokio::process::Child) -> Result<Self, ExtAgentError> {
            let pid = child
                .id()
                .ok_or_else(|| ExtAgentError::ProcessControl("child process has no id".into()))?;
            let pgid = i32::try_from(pid)
                .map_err(|_| ExtAgentError::ProcessControl(format!("pid {pid} out of range")))?;
            Ok(Self { pgid })
        }

        pub fn terminate(&self) {
            // SAFETY: plain syscall on a process group id this guard created.
            if unsafe { libc::killpg(self.pgid, libc::SIGKILL) } != 0 {
                let e = std::io::Error::last_os_error();
                if e.raw_os_error() != Some(libc::ESRCH) {
                    tracing::error!(error = %e, pgid = self.pgid, "killpg failed");
                }
            }
        }
    }
}
