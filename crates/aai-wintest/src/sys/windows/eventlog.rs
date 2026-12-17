//! Reading crash records from the Application event log.

use super::win_err;
use crate::error::Result;
use chrono::{DateTime, Utc};
use windows::Win32::Foundation::ERROR_NO_MORE_ITEMS;
use windows::Win32::System::EventLog::{
    EVT_HANDLE, EvtClose, EvtNext, EvtQuery, EvtQueryChannelPath, EvtQueryReverseDirection,
    EvtRender, EvtRenderEventXml,
};
use windows::core::{HSTRING, w};

/// Upper bound on records read per query; crash records for one run are few.
const MAX_EVENTS: usize = 200;

struct EvtHandle(EVT_HANDLE);

impl Drop for EvtHandle {
    fn drop(&mut self) {
        // SAFETY: the handle came from EvtQuery/EvtNext and is closed once.
        if let Err(e) = unsafe { EvtClose(self.0) } {
            tracing::warn!(error = %e, "EvtClose failed");
        }
    }
}

fn render_xml(event: &EvtHandle) -> Result<String> {
    let (mut used, mut props) = (0u32, 0u32);
    // First call with no buffer reports the required size (and "fails" with
    // ERROR_INSUFFICIENT_BUFFER, which is the expected outcome).
    // SAFETY: a null buffer of size 0 is the documented way to query the size;
    // the out-pointers are valid for writes.
    let _size_probe = unsafe {
        EvtRender(
            None,
            event.0,
            EvtRenderEventXml.0,
            0,
            None,
            &mut used,
            &mut props,
        )
    };
    if used == 0 {
        return Ok(String::new());
    }
    let mut buffer = vec![0u16; (used as usize).div_ceil(2)];
    // SAFETY: `buffer` is valid for writes of `buffer.len() * 2` bytes, the
    // size passed.
    unsafe {
        EvtRender(
            None,
            event.0,
            EvtRenderEventXml.0,
            (buffer.len() * 2) as u32,
            Some(buffer.as_mut_ptr().cast()),
            &mut used,
            &mut props,
        )
    }
    .map_err(|e| win_err("EvtRender", e))?;
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    Ok(String::from_utf16_lossy(&buffer[..end]))
}

/// XML of every Application Error / Application Hang / Windows Error
/// Reporting record created at or after `since`, newest first.
pub(crate) fn read_crash_event_xml(since: DateTime<Utc>) -> Result<Vec<String>> {
    let query = HSTRING::from(format!(
        "*[System[(Provider[@Name='Application Error'] or Provider[@Name='Application Hang'] or \
         Provider[@Name='Windows Error Reporting']) and TimeCreated[@SystemTime>='{}']]]",
        since.format("%Y-%m-%dT%H:%M:%S%.3fZ")
    ));
    // SAFETY: both strings are valid, NUL-terminated wide strings that outlive
    // the call; the returned handle is owned by `EvtHandle`.
    let results = EvtHandle(
        unsafe {
            EvtQuery(
                None,
                w!("Application"),
                &query,
                EvtQueryChannelPath.0 | EvtQueryReverseDirection.0,
            )
        }
        .map_err(|e| win_err("EvtQuery(Application)", e))?,
    );
    let mut out = Vec::new();
    while out.len() < MAX_EVENTS {
        let mut batch = [0isize; 16];
        let mut returned = 0u32;
        // SAFETY: `batch` is valid for writes of its full length and
        // `returned` receives how many handles were stored.
        match unsafe { EvtNext(results.0, &mut batch, 1000, 0, &mut returned) } {
            Ok(()) => {}
            Err(e) if e.code() == ERROR_NO_MORE_ITEMS.to_hresult() => break,
            Err(e) => return Err(win_err("EvtNext", e)),
        }
        // Take ownership of every returned handle before rendering any, so a
        // render failure cannot leak the rest.
        let events: Vec<EvtHandle> = batch[..returned as usize]
            .iter()
            .map(|&h| EvtHandle(EVT_HANDLE(h)))
            .collect();
        if events.is_empty() {
            break;
        }
        for event in &events {
            out.push(render_xml(event)?);
        }
    }
    Ok(out)
}
