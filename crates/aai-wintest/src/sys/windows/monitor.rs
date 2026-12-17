//! Per-process resource counters.

use super::{Handle, process::wait_handle, win_err};
use crate::error::{Result, WinTestError};
use crate::monitor::RawCounters;
use std::time::Duration;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{
    GetProcessHandleCount, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE,
};

fn filetime_100ns(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

fn thread_count(pid: u32) -> Result<u32> {
    // SAFETY: creates a snapshot handle that `Handle` owns and closes.
    let snapshot = Handle::new(
        unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
            .map_err(|e| win_err("CreateToolhelp32Snapshot", e))?,
    );
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: `entry.dwSize` is set as required and `entry` is valid for writes.
    let mut more = unsafe { Process32FirstW(snapshot.raw(), &mut entry) }.is_ok();
    while more {
        if entry.th32ProcessID == pid {
            return Ok(entry.cntThreads);
        }
        // SAFETY: as for Process32FirstW.
        more = unsafe { Process32NextW(snapshot.raw(), &mut entry) }.is_ok();
    }
    Err(WinTestError::NotFound(format!("process {pid}")))
}

pub(crate) fn read_counters(pid: u32) -> Result<RawCounters> {
    // SAFETY: requests a new process handle, owned and closed by `Handle`.
    let process = Handle::new(
        unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                false,
                pid,
            )
        }
        .map_err(|e| win_err("OpenProcess", e))?,
    );
    if let Some(code) = wait_handle(process.raw(), Duration::ZERO)? {
        return Err(WinTestError::ProcessExited { code });
    }

    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    // SAFETY: valid handle with query access; all four out-pointers are valid.
    unsafe {
        GetProcessTimes(
            process.raw(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    }
    .map_err(|e| win_err("GetProcessTimes", e))?;

    let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
    // SAFETY: PROCESS_MEMORY_COUNTERS_EX extends PROCESS_MEMORY_COUNTERS and
    // the API accepts either when given the matching size, which is passed.
    unsafe {
        GetProcessMemoryInfo(
            process.raw(),
            (&raw mut memory).cast(),
            size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        )
    }
    .map_err(|e| win_err("GetProcessMemoryInfo", e))?;

    let mut handles = 0u32;
    // SAFETY: valid handle; `handles` is valid for writes.
    unsafe { GetProcessHandleCount(process.raw(), &mut handles) }
        .map_err(|e| win_err("GetProcessHandleCount", e))?;

    Ok(RawCounters {
        cpu_time_100ns: filetime_100ns(kernel) + filetime_100ns(user),
        working_set_bytes: memory.WorkingSetSize as u64,
        private_bytes: memory.PrivateUsage as u64,
        handle_count: handles,
        thread_count: thread_count(pid)?,
    })
}
