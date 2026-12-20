//! The Windows power request behind "keep this computer awake"
//! (`PowerCreateRequest` / `PowerSetRequest`). It only stops Windows from
//! going to sleep by itself: the screen may turn off, and closing the lid or
//! choosing Sleep still works. Windows drops the request when the process
//! ends, however it ends; `powercfg /requests` (as administrator) lists it.

use super::awake::Power;

#[cfg(windows)]
#[derive(Default)]
pub struct SystemPower {
    request: Option<std::os::windows::io::OwnedHandle>,
}

#[cfg(windows)]
impl Power for SystemPower {
    fn on_mains(&self) -> bool {
        use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        // SAFETY: an all-zero SYSTEM_POWER_STATUS is valid (plain integers),
        // and the pointer is to a live local.
        let (ok, status) = unsafe {
            let mut status: SYSTEM_POWER_STATUS = std::mem::zeroed();
            (GetSystemPowerStatus(&mut status), status)
        };
        // 0 battery, 1 mains, 255 unknown.
        ok != 0 && status.ACLineStatus == 1
    }

    fn hold(&mut self) -> Result<(), String> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::System::Power::{
            PowerCreateRequest, PowerRequestSystemRequired, PowerSetRequest,
        };
        use windows_sys::Win32::System::Threading::{
            POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0,
        };
        /// POWER_REQUEST_CONTEXT_VERSION.
        const VERSION: u32 = 0;
        let mut reason: Vec<u16> = "AmericanAI employees are working"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let context = REASON_CONTEXT {
            Version: VERSION,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 {
                SimpleReasonString: reason.as_mut_ptr(),
            },
        };
        // SAFETY: `context` and the NUL-terminated string it points to
        // outlive the call, which copies them.
        let raw = unsafe { PowerCreateRequest(&context) };
        if raw == INVALID_HANDLE_VALUE || raw.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        // SAFETY: a fresh, valid handle that nothing else owns.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        // SAFETY: the handle is a live power request.
        if unsafe { PowerSetRequest(handle.as_raw_handle(), PowerRequestSystemRequired) } == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        self.request = Some(handle);
        Ok(())
    }

    fn release(&mut self) -> Result<(), String> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Power::{PowerClearRequest, PowerRequestSystemRequired};
        let Some(handle) = self.request.take() else {
            return Ok(());
        };
        // SAFETY: the handle is a live power request.
        let cleared =
            unsafe { PowerClearRequest(handle.as_raw_handle(), PowerRequestSystemRequired) };
        if cleared == 0 {
            // Closing the handle (drop) removes the request as well.
            tracing::warn!(error = %std::io::Error::last_os_error(), "the power request could not be cleared; closing it instead");
        }
        Ok(())
    }
}

#[cfg(not(windows))]
#[derive(Default)]
pub struct SystemPower;

#[cfg(not(windows))]
impl Power for SystemPower {
    fn on_mains(&self) -> bool {
        false
    }
    fn hold(&mut self) -> Result<(), String> {
        Err("keeping the computer awake works on Windows only".into())
    }
    fn release(&mut self) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn windows_accepts_the_request_and_its_release() {
        let mut power = SystemPower::default();
        power.hold().expect("PowerSetRequest");
        assert!(power.request.is_some());
        power.release().expect("PowerClearRequest");
        assert!(power.request.is_none());
        // Again: nothing is left over from the first time.
        power.hold().expect("a second request");
        power.release().unwrap();
    }
}
