use crate::error::ToolError;
use std::ffi::c_void;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOB_OBJECT_UILIMIT_DESKTOP, JOB_OBJECT_UILIMIT_DISPLAYSETTINGS, JOB_OBJECT_UILIMIT_EXITWINDOWS,
    JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES, JOB_OBJECT_UILIMIT_READCLIPBOARD,
    JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS, JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
    JOBOBJECT_BASIC_UI_RESTRICTIONS, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicUIRestrictions, JobObjectExtendedLimitInformation, SetInformationJobObject,
    TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
};

/// Start suspended (so the job is attached before any code runs) and without a console window.
pub const CREATION_FLAGS: u32 = CREATE_SUSPENDED | CREATE_NO_WINDOW;

/// Job limits. Breakaway is *not* allowed (neither `BREAKAWAY_OK` nor
/// `SILENT_BREAKAWAY_OK` is set), so nothing in the tree can start a
/// process outside the job. A crash ends the process instead of waiting
/// on an error-report dialog, and the tree is capped in size (fork bombs).
pub const LIMIT_FLAGS: u32 = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
    | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION
    | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;

/// Generous enough for parallel builds (cargo runs a rustc per core plus build scripts and linkers).
pub const MAX_ACTIVE_PROCESSES: u32 = 512;

/// The tree may not touch the user's desktop session: no clipboard
/// (which often holds passwords), no window messages or USER handles of
/// processes outside the job (no driving or keylogging the user's
/// apps), no global atoms, desktop switching, system or display
/// settings, and no logoff/shutdown.
pub const UI_RESTRICTIONS: u32 = JOB_OBJECT_UILIMIT_HANDLES
    | JOB_OBJECT_UILIMIT_READCLIPBOARD
    | JOB_OBJECT_UILIMIT_WRITECLIPBOARD
    | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
    | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
    | JOB_OBJECT_UILIMIT_GLOBALATOMS
    | JOB_OBJECT_UILIMIT_DESKTOP
    | JOB_OBJECT_UILIMIT_EXITWINDOWS;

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
            return Err(last_error("SetInformationJobObject failed"));
        }
        let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS {
            UIRestrictionsClass: UI_RESTRICTIONS,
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
            return Err(last_error(
                "SetInformationJobObject (UI restrictions) failed",
            ));
        }
        // SAFETY: both handles are valid for the duration of the call.
        if unsafe { AssignProcessToJobObject(guard.job, process as HANDLE) } == 0 {
            return Err(last_error("AssignProcessToJobObject failed"));
        }
        resume_process(pid)?;
        Ok(guard)
    }

    /// (limit flags, active process limit, UI restrictions) as the OS reports them.
    #[cfg(test)]
    pub fn limits(&self) -> (u32, u32, u32) {
        use windows_sys::Win32::System::JobObjects::QueryInformationJobObject;
        // SAFETY: plain data; all-zero is valid.
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        let mut ui = JOBOBJECT_BASIC_UI_RESTRICTIONS {
            UIRestrictionsClass: 0,
        };
        // SAFETY: valid job handle and correctly sized output buffers.
        let ok = unsafe {
            QueryInformationJobObject(
                self.job,
                JobObjectExtendedLimitInformation,
                (&raw mut info).cast::<c_void>(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                std::ptr::null_mut(),
            ) != 0
                && QueryInformationJobObject(
                    self.job,
                    JobObjectBasicUIRestrictions,
                    (&raw mut ui).cast::<c_void>(),
                    std::mem::size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>() as u32,
                    std::ptr::null_mut(),
                ) != 0
        };
        assert!(ok, "{}", std::io::Error::last_os_error());
        (
            info.BasicLimitInformation.LimitFlags,
            info.BasicLimitInformation.ActiveProcessLimit,
            ui.UIRestrictionsClass,
        )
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
