//! Process creation inside a kill-on-close Job Object.

use super::{Handle, last_err, win_err};
use crate::error::{Result, WinTestError};
use crate::process::LaunchSpec;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStderr, ChildStdout, Command, Stdio};
use std::time::Duration;
use windows::Win32::Foundation::{ERROR_INVALID_PARAMETER, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_CPU_RATE_CONTROL_ENABLE,
    JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP, JOB_OBJECT_LIMIT_JOB_MEMORY,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_CPU_RATE_CONTROL_INFORMATION,
    JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicProcessIdList, JobObjectCpuRateControlInformation,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    TerminateJobObject,
};
use windows::Win32::System::Threading::{
    CREATE_SUSPENDED, GetExitCodeProcess, OpenProcess, OpenThread,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, ResumeThread, THREAD_SUSPEND_RESUME,
    WaitForSingleObject,
};
use windows::core::PCWSTR;

/// A child process together with the Job Object that owns its process tree.
///
/// Dropping this closes the only handle to the kill-on-close job, which
/// terminates every process in it.
#[derive(Debug)]
pub(crate) struct Spawned {
    child: Child,
    job: Handle,
}

fn process_handle(child: &Child) -> HANDLE {
    HANDLE(child.as_raw_handle())
}

fn create_job(spec: &LaunchSpec) -> Result<Handle> {
    // SAFETY: no security attributes and no name; returns a new handle we own.
    let job = Handle::new(
        unsafe { CreateJobObjectW(None, PCWSTR::null()) }
            .map_err(|e| win_err("CreateJobObject", e))?,
    );

    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if let Some(bytes) = spec.limits.memory_bytes {
        limits.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
        limits.JobMemoryLimit = usize::try_from(bytes).unwrap_or(usize::MAX);
    }
    // SAFETY: `limits` is a fully initialised JOBOBJECT_EXTENDED_LIMIT_INFORMATION
    // that outlives the call, and the size passed is its exact size.
    unsafe {
        SetInformationJobObject(
            job.raw(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    }
    .map_err(|e| win_err("SetInformationJobObject(limits)", e))?;

    if let Some(percent) = spec.limits.cpu_percent {
        let cpu = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION {
            ControlFlags: JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
            // The rate is expressed in 1/100ths of a percent.
            Anonymous: JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0 {
                CpuRate: u32::from(percent) * 100,
            },
        };
        // SAFETY: `cpu` is fully initialised, outlives the call and the size
        // passed is its exact size.
        unsafe {
            SetInformationJobObject(
                job.raw(),
                JobObjectCpuRateControlInformation,
                (&raw const cpu).cast(),
                size_of::<JOBOBJECT_CPU_RATE_CONTROL_INFORMATION>() as u32,
            )
        }
        .map_err(|e| win_err("SetInformationJobObject(cpu rate)", e))?;
    }
    Ok(job)
}

/// Resume every thread of a process that was created suspended.
fn resume_process(pid: u32) -> Result<()> {
    // SAFETY: creates a snapshot handle that we own and close via `Handle`.
    let snapshot = Handle::new(
        unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }
            .map_err(|e| win_err("CreateToolhelp32Snapshot", e))?,
    );
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut resumed = 0u32;
    // SAFETY: `entry.dwSize` is initialised as the API requires and `entry`
    // is valid for writes for the duration of each call.
    let mut more = unsafe { Thread32First(snapshot.raw(), &mut entry) }.is_ok();
    while more {
        if entry.th32OwnerProcessID == pid {
            // SAFETY: opens a thread of our own suspended child; the handle is
            // owned by `Handle` and closed after the resume.
            let thread = Handle::new(
                unsafe { OpenThread(THREAD_SUSPEND_RESUME, false, entry.th32ThreadID) }
                    .map_err(|e| win_err("OpenThread", e))?,
            );
            // SAFETY: `thread` is a valid thread handle with suspend/resume access.
            if unsafe { ResumeThread(thread.raw()) } == u32::MAX {
                return Err(last_err("ResumeThread"));
            }
            resumed += 1;
        }
        // SAFETY: as for Thread32First.
        more = unsafe { Thread32Next(snapshot.raw(), &mut entry) }.is_ok();
    }
    if resumed == 0 {
        return Err(WinTestError::Windows {
            op: "resume process",
            message: format!("process {pid} has no threads to resume"),
        });
    }
    Ok(())
}

pub(crate) fn spawn(
    spec: &LaunchSpec,
) -> Result<(Spawned, Option<ChildStdout>, Option<ChildStderr>)> {
    let mut cmd = Command::new(&spec.program);
    // Never pass the app's own environment (API keys, tokens): the program may
    // come from a repository. Start from a cleared environment plus an allow-list.
    cmd.args(&spec.args)
        .env_clear()
        .envs(crate::launch_env::launch_env(std::env::vars_os()))
        .envs(&spec.env)
        .stdin(Stdio::null());
    if let Some(dir) = &spec.working_dir {
        cmd.current_dir(dir);
    }
    let output = || {
        if spec.capture_output {
            Stdio::piped()
        } else {
            Stdio::null()
        }
    };
    cmd.stdout(output()).stderr(output());
    // Suspended, so the process cannot run (or spawn children) before it is in the job.
    cmd.creation_flags(CREATE_SUSPENDED.0);
    if spec.start_in_background {
        const SW_SHOWNOACTIVATE: u16 = 4;
        cmd.show_window(SW_SHOWNOACTIVATE);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| WinTestError::io(format!("launch {}", spec.program.display()), e))?;
    let contained = create_job(spec).and_then(|job| {
        // SAFETY: both handles are valid and owned by us for the whole call.
        unsafe { AssignProcessToJobObject(job.raw(), process_handle(&child)) }
            .map_err(|e| win_err("AssignProcessToJobObject", e))?;
        resume_process(child.id())?;
        Ok(job)
    });
    let job = match contained {
        Ok(job) => job,
        Err(e) => {
            // Never leave a suspended, uncontained process behind.
            if let Err(kill) = child.kill() {
                tracing::error!(pid = child.id(), error = %kill, "could not kill a process that failed to enter its job");
            }
            return Err(e);
        }
    };
    let (out, err) = (child.stdout.take(), child.stderr.take());
    Ok((Spawned { child, job }, out, err))
}

/// Exit code of a process handle if it has ended within `timeout`.
pub(super) fn wait_handle(process: HANDLE, timeout: Duration) -> Result<Option<u32>> {
    let ms = u32::try_from(timeout.as_millis())
        .unwrap_or(u32::MAX - 1)
        .min(u32::MAX - 1);
    // SAFETY: `process` is a valid process handle with SYNCHRONIZE access.
    let waited = unsafe { WaitForSingleObject(process, ms) };
    if waited == WAIT_TIMEOUT {
        return Ok(None);
    }
    if waited != WAIT_OBJECT_0 {
        return Err(last_err("WaitForSingleObject"));
    }
    let mut code = 0u32;
    // SAFETY: valid handle with query access; `code` is valid for writes.
    unsafe { GetExitCodeProcess(process, &mut code) }
        .map_err(|e| win_err("GetExitCodeProcess", e))?;
    Ok(Some(code))
}

impl Spawned {
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn wait(&self, timeout: Duration) -> Result<Option<u32>> {
        wait_handle(process_handle(&self.child), timeout)
    }

    /// Ids of every process currently in the job.
    pub fn job_pids(&self) -> Result<Vec<u32>> {
        const CAPACITY: usize = 1024;
        /// Layout of JOBOBJECT_BASIC_PROCESS_ID_LIST with room for CAPACITY ids.
        #[repr(C)]
        struct IdList {
            assigned: u32,
            in_list: u32,
            ids: [usize; CAPACITY],
        }
        let mut list = IdList {
            assigned: 0,
            in_list: 0,
            ids: [0; CAPACITY],
        };
        // SAFETY: `list` has the documented layout of the requested
        // information class, is valid for writes and its exact size is passed.
        unsafe {
            QueryInformationJobObject(
                Some(self.job.raw()),
                JobObjectBasicProcessIdList,
                (&raw mut list).cast(),
                size_of::<IdList>() as u32,
                None,
            )
        }
        .map_err(|e| win_err("QueryInformationJobObject", e))?;
        let n = (list.in_list as usize).min(CAPACITY);
        Ok(list.ids[..n].iter().map(|&id| id as u32).collect())
    }

    /// Terminate every process in the job with `exit_code`.
    pub fn kill_job(&self, exit_code: u32) -> Result<()> {
        // SAFETY: valid job handle owned by `self`.
        unsafe { TerminateJobObject(self.job.raw(), exit_code) }
            .map_err(|e| win_err("TerminateJobObject", e))
    }
}

pub(crate) fn process_is_running(pid: u32) -> Result<bool> {
    // SAFETY: requests a new handle; ownership goes to `Handle`.
    let opened = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            false,
            pid,
        )
    };
    match opened {
        Ok(raw) => {
            let process = Handle::new(raw);
            Ok(wait_handle(process.raw(), Duration::ZERO)?.is_none())
        }
        // No process has this id.
        Err(e) if e.code() == ERROR_INVALID_PARAMETER.to_hresult() => Ok(false),
        Err(e) => Err(win_err("OpenProcess", e)),
    }
}
