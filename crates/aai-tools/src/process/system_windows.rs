//! What only Windows itself can say. Reads only.

use std::path::PathBuf;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HANDLE, INVALID_HANDLE_VALUE,
    WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
};
use windows_sys::Win32::Storage::Packaging::Appx::{
    GetPackagePathByFullName, GetPackagesByPackageFamily,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenMutexW, OpenProcessToken, ReleaseMutex, WaitForSingleObject,
};

/// The package that contains winget. The part after `_` is derived from the
/// publisher's certificate name (Microsoft), so another publisher's package
/// cannot have this family name.
const WINGET_FAMILY: &str = "Microsoft.DesktopAppInstaller_8wekyb3d8bbwe";
/// Held by Windows Installer while an MSI is being installed.
const MSI_MUTEX: &str = "Global\\_MSIExecute";
/// `SYNCHRONIZE`, to wait for a mutex.
const SYNCHRONIZE: u32 = 0x0010_0000;

/// Closes the handle.
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by this module and is closed once.
        unsafe { CloseHandle(self.0) };
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Whether this process runs with administrator rights. `true` when Windows
/// does not say, so nothing is promised that may not hold.
pub fn is_elevated() -> bool {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: the pseudo handle needs no closing; `token` is a valid out pointer.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return true;
    }
    let token = Owned(token);
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 1 };
    let mut size = 0;
    // SAFETY: the buffer is a TOKEN_ELEVATION and its size is given.
    let ok = unsafe {
        GetTokenInformation(
            token.0,
            TokenElevation,
            (&raw mut elevation).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        )
    };
    ok == 0 || elevation.TokenIsElevated != 0
}

/// winget inside Microsoft's own package, as Windows registered it for this
/// user. Never a file that merely lies on `PATH`: the folder of winget's
/// usual alias can be written to by any program of the user.
pub fn winget_path() -> Option<PathBuf> {
    let family = wide(WINGET_FAMILY);
    let (mut count, mut length) = (0u32, 0u32);
    // SAFETY: with zero sizes the function only reports the sizes needed.
    let rc = unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            std::ptr::null_mut(),
            &mut length,
            std::ptr::null_mut(),
        )
    };
    if rc != ERROR_INSUFFICIENT_BUFFER || count == 0 {
        return None;
    }
    let mut names = vec![std::ptr::null_mut::<u16>(); count as usize];
    let mut text = vec![0u16; length as usize];
    // SAFETY: both buffers have the sizes passed; `names` then points into `text`.
    let rc = unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            names.as_mut_ptr(),
            &mut length,
            text.as_mut_ptr(),
        )
    };
    if rc != ERROR_SUCCESS {
        return None;
    }
    names
        .iter()
        .take(count as usize)
        .filter_map(|&name| package_folder(name))
        .map(|folder| folder.join("winget.exe"))
        .find(|exe| exe.is_file())
}

/// `name`: a full package name from Windows, in a buffer that is still alive.
fn package_folder(name: *const u16) -> Option<PathBuf> {
    let mut length = 0u32;
    // SAFETY: with a zero length only the length needed is reported.
    let rc = unsafe { GetPackagePathByFullName(name, &mut length, std::ptr::null_mut()) };
    if rc != ERROR_INSUFFICIENT_BUFFER {
        return None;
    }
    let mut path = vec![0u16; length as usize];
    // SAFETY: the buffer has the length passed.
    let rc = unsafe { GetPackagePathByFullName(name, &mut length, path.as_mut_ptr()) };
    (rc == ERROR_SUCCESS).then(|| PathBuf::from(text_of(&path)))
}

fn text_of(wide: &[u16]) -> String {
    let end = wide.iter().position(|c| *c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

/// The file names of all running programs, also of those with administrator
/// rights. Empty when Windows does not list them.
pub fn running_programs() -> Vec<String> {
    // SAFETY: a snapshot of all processes; the handle is checked and closed.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    let snapshot = Owned(snapshot);
    // SAFETY: plain data for which all zeros is valid.
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut out = Vec::new();
    // SAFETY: the snapshot is open and `dwSize` is set.
    let mut more = unsafe { Process32FirstW(snapshot.0, &mut entry) };
    while more != 0 {
        out.push(text_of(&entry.szExeFile));
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot.0, &mut entry) };
    }
    out
}

/// Whether Windows Installer is installing an MSI right now, whoever started
/// it. `false` too when Windows does not say.
pub fn msi_is_installing() -> bool {
    let name = wide(MSI_MUTEX);
    // SAFETY: a valid, terminated name; a null handle is checked.
    let mutex = unsafe { OpenMutexW(SYNCHRONIZE, 0, name.as_ptr()) };
    if mutex.is_null() {
        return false;
    }
    let mutex = Owned(mutex);
    // The mutex can outlive an install, so whether it is held counts.
    // SAFETY: the handle is open; when the wait took it, it is given back at
    // once by the same thread.
    match unsafe { WaitForSingleObject(mutex.0, 0) } {
        WAIT_OBJECT_0 | WAIT_ABANDONED => {
            // SAFETY: this thread owns the mutex now.
            unsafe { ReleaseMutex(mutex.0) };
            false
        }
        WAIT_TIMEOUT => true,
        _ => false,
    }
}
