//! Which employees' test commands this app is running now.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard};
use uuid::Uuid;

/// Ids of the test runs in progress. A run recorded as running that is not
/// here was lost (the app closed, or the call was given up).
#[derive(Clone, Default)]
pub struct LiveTests {
    inner: Arc<Mutex<HashSet<Uuid>>>,
}

impl LiveTests {
    fn lock(&self) -> MutexGuard<'_, HashSet<Uuid>> {
        // The set stays valid after a panic.
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(super) fn holds(&self, id: Uuid) -> bool {
        self.lock().contains(&id)
    }

    pub(super) fn track(&self, id: Uuid) -> Tracked {
        self.lock().insert(id);
        Tracked {
            live: self.clone(),
            id,
        }
    }
}

/// Takes the run off the list when it ends, also when its call is given up.
pub(super) struct Tracked {
    live: LiveTests,
    id: Uuid,
}

impl Tracked {
    pub(super) fn id(&self) -> Uuid {
        self.id
    }
}

impl Drop for Tracked {
    fn drop(&mut self) {
        self.live.lock().remove(&self.id);
    }
}
