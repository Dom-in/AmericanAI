//! Credential storage seam.
//!
//! Provider tokens live in the operating system's credential store, never in
//! the database, in git configuration or on a command line. The database holds
//! only an opaque reference (`git-account:<id>`). The application adapts its
//! keyring-backed secret store to [`TokenStore`]; [`MemoryTokenStore`] is for tests.

use crate::error::{GitError, GitResult};
use crate::ids::GitAccountId;
use std::collections::HashMap;
use std::sync::Mutex;

pub trait TokenStore: Send + Sync {
    fn get(&self, reference: &str) -> GitResult<Option<String>>;
    fn set(&self, reference: &str, token: &str) -> GitResult<()>;
    fn delete(&self, reference: &str) -> GitResult<()>;
}

/// The reference under which an account's token is stored.
pub fn token_ref(id: GitAccountId) -> String {
    format!("git-account:{id}")
}

/// In-memory store for tests.
#[derive(Default)]
pub struct MemoryTokenStore {
    map: Mutex<HashMap<String, String>>,
}

impl MemoryTokenStore {
    fn lock(&self) -> GitResult<std::sync::MutexGuard<'_, HashMap<String, String>>> {
        self.map
            .lock()
            .map_err(|_| GitError::TokenStore("token store lock poisoned".into()))
    }
}

impl TokenStore for MemoryTokenStore {
    fn get(&self, reference: &str) -> GitResult<Option<String>> {
        Ok(self.lock()?.get(reference).cloned())
    }
    fn set(&self, reference: &str, token: &str) -> GitResult<()> {
        self.lock()?.insert(reference.into(), token.into());
        Ok(())
    }
    fn delete(&self, reference: &str) -> GitResult<()> {
        self.lock()?.remove(reference);
        Ok(())
    }
}
