//! One running app per data folder.
//!
//! With the window hidden behind the tray icon it is easy to start the app a
//! second time. Two processes over one database would each recover and run
//! the same work, so the second start shows the first one's window and ends.
//! A named Windows event does both: whoever creates it is the running app,
//! and signalling it asks that app to show its window.

use std::time::{Duration, Instant};

/// How long a start waits for the previous process to end. An update or a
/// restore starts the new process while the old one is still closing.
pub const PATIENCE: Duration = Duration::from_secs(8);
const RETRY: Duration = Duration::from_millis(250);

/// The event's name for a data folder: FNV-1a, so it stays the same between
/// versions and holds no path.
pub fn event_name(data: &str) -> String {
    let hash = data
        .to_lowercase()
        .replace('/', "\\")
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
        });
    format!("Local\\AmericanAI.show.{hash:016x}")
}

#[cfg(windows)]
mod platform {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::sync::Arc;
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        CreateEventW, INFINITE, SetEvent, WaitForSingleObject,
    };

    #[derive(Clone)]
    pub struct Event(Arc<OwnedHandle>);

    impl Event {
        /// The event, and whether it existed before.
        pub fn open(name: &str) -> std::io::Result<(Self, bool)> {
            let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            // SAFETY: default security attributes; the name is a
            // NUL-terminated buffer that outlives the call.
            let raw = unsafe { CreateEventW(std::ptr::null(), 0, 0, wide.as_ptr()) };
            let error = std::io::Error::last_os_error();
            if raw.is_null() {
                return Err(error);
            }
            let existed = error.raw_os_error() == Some(ERROR_ALREADY_EXISTS as i32);
            // SAFETY: a fresh, valid handle that nothing else owns.
            let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
            Ok((Self(Arc::new(handle)), existed))
        }

        pub fn signal(&self) {
            // SAFETY: the handle is a live event.
            if unsafe { SetEvent(self.0.as_raw_handle()) } == 0 {
                tracing::warn!(error = %std::io::Error::last_os_error(), "could not signal the running app");
            }
        }

        /// Block until signalled; false when waiting failed.
        pub fn wait(&self) -> bool {
            // SAFETY: the handle is a live event, kept alive by this Arc.
            unsafe { WaitForSingleObject(self.0.as_raw_handle(), INFINITE) == WAIT_OBJECT_0 }
        }
    }
}

/// Holds the place of "the running app" until released or the process ends.
pub struct InstanceGuard {
    #[cfg(windows)]
    event: std::sync::Mutex<Option<platform::Event>>,
    released: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(windows)]
impl InstanceGuard {
    /// Become the running app for `name`. `None`: another one is running
    /// (it was asked to show its window) and did not end within `patience`.
    /// When the event cannot be created the app starts anyway, unguarded.
    pub fn acquire(name: &str, patience: Duration) -> Option<Self> {
        let started = Instant::now();
        let mut signalled = false;
        loop {
            let event = match platform::Event::open(name) {
                Ok((event, false)) => Some(event),
                Ok((other, true)) => {
                    if !signalled {
                        other.signal();
                        signalled = true;
                    }
                    drop(other);
                    if started.elapsed() >= patience {
                        return None;
                    }
                    std::thread::sleep(RETRY);
                    continue;
                }
                Err(e) => {
                    eprintln!("AmericanAI could not check for another running copy: {e}");
                    None
                }
            };
            return Some(Self {
                event: std::sync::Mutex::new(event),
                released: Default::default(),
            });
        }
    }

    /// Call `show` whenever another start asks for this app's window.
    pub fn watch(&self, show: impl Fn() + Send + 'static) {
        let event = self.lock().clone();
        let Some(event) = event else { return };
        let released = self.released.clone();
        let spawned = std::thread::Builder::new()
            .name("second-start".into())
            .spawn(move || {
                while event.wait() && !released.load(std::sync::atomic::Ordering::SeqCst) {
                    show();
                }
            });
        if let Err(e) = spawned {
            tracing::error!(error = %e, "could not watch for a second start; it will end without showing this window");
        }
    }

    /// Let the next process take over: the app is closing.
    pub fn release(&self) {
        self.released
            .store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(event) = self.lock().take() {
            // Wakes the watcher, which lets go of its handle.
            event.signal();
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<platform::Event>> {
        self.event
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(not(windows))]
impl InstanceGuard {
    pub fn acquire(_name: &str, _patience: Duration) -> Option<Self> {
        Some(Self {
            released: Default::default(),
        })
    }
    pub fn watch(&self, _show: impl Fn() + Send + 'static) {}
    pub fn release(&self) {
        self.released
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_is_stable_and_differs_per_data_folder() {
        let a = event_name("C:\\Users\\a\\AppData\\Roaming\\com.americanai.desktop");
        assert_eq!(
            a,
            event_name("c:/users/A/appdata/roaming/com.americanai.desktop")
        );
        assert_ne!(a, event_name("E:\\other"));
        assert!(!a.trim_start_matches("Local\\").contains('\\'), "{a}");
    }

    #[cfg(windows)]
    #[test]
    fn a_second_start_shows_the_first_and_takes_over_only_once_it_has_ended() {
        let name = event_name(&format!("test-{}", std::process::id()));
        let first = InstanceGuard::acquire(&name, Duration::ZERO).expect("the first start");
        let (tx, rx) = std::sync::mpsc::channel();
        first.watch(move || tx.send(()).unwrap());

        assert!(InstanceGuard::acquire(&name, Duration::ZERO).is_none());
        rx.recv_timeout(Duration::from_secs(10))
            .expect("the first app was asked to show its window");

        // A restart: the old app closes while the new one waits.
        let waiting = std::thread::spawn({
            let name = name.clone();
            move || InstanceGuard::acquire(&name, Duration::from_secs(20)).is_some()
        });
        std::thread::sleep(Duration::from_millis(300));
        first.release();
        assert!(waiting.join().unwrap(), "the new app took over");
    }
}
