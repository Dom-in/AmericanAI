//! Where this crate keeps the two values that must NOT live in the database:
//! the audit HMAC key and the audit chain anchor.
//!
//! [`KeyProvider`] has the same shape as `aai_gateway::secrets::SecretStore`
//! (get / set by reference name), so the desktop layer adapts the existing
//! Windows Credential Manager store in a few lines. This crate does not depend
//! on `aai-gateway`.

use crate::secret::Secret;
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

/// Name of the audit HMAC key entry.
pub const AUDIT_KEY_NAME: &str = "security.audit.hmac-key.v1";
/// Name of the audit chain anchor entry (`<seq>:<hash>` of the newest row).
pub const AUDIT_ANCHOR_NAME: &str = "security.audit.anchor.v1";

#[derive(Debug, thiserror::Error)]
#[error("key store error: {0}")]
pub struct KeyError(pub String);

/// A small secret store outside the database file.
///
/// Implementations must be durable (survive restarts) in production: losing
/// the audit key makes existing audit rows unverifiable.
pub trait KeyProvider: Send + Sync + 'static {
    fn get(&self, name: &str) -> Result<Option<Secret<String>>, KeyError>;
    fn set(&self, name: &str, value: &Secret<String>) -> Result<(), KeyError>;
}

/// In-memory provider for tests and ephemeral runs. Not durable.
#[derive(Default)]
pub struct MemoryKeyProvider {
    entries: Mutex<HashMap<String, String>>,
}

impl MemoryKeyProvider {
    pub fn new() -> Self {
        Self::default()
    }

    /// Remove an entry; used by tests that simulate a lost key store.
    pub fn remove(&self, name: &str) {
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(name);
    }
}

impl KeyProvider for MemoryKeyProvider {
    fn get(&self, name: &str) -> Result<Option<Secret<String>>, KeyError> {
        Ok(self
            .entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
            .cloned()
            .map(Secret::new))
    }

    fn set(&self, name: &str, value: &Secret<String>) -> Result<(), KeyError> {
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(name.to_string(), value.expose().clone());
        Ok(())
    }
}
