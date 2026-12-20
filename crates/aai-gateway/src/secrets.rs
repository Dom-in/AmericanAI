//! Credential storage.
//!
//! Secrets live in the operating system's credential store (Windows Credential
//! Manager on Windows), never in the database or config files. The database only
//! holds an opaque reference. Agents never receive secrets: providers read them
//! inside the gateway.

use parking_lot::Mutex;
use std::collections::HashMap;
use thiserror::Error;

mod long;
pub use long::{delete_long, get_long, set_long};

#[derive(Debug, Error)]
pub enum SecretError {
    #[error("credential store error: {0}")]
    Store(String),
}

pub trait SecretStore: Send + Sync {
    fn get(&self, reference: &str) -> Result<Option<String>, SecretError>;
    fn set(&self, reference: &str, secret: &str) -> Result<(), SecretError>;
    fn delete(&self, reference: &str) -> Result<(), SecretError>;
}

/// OS credential store (Windows Credential Manager / macOS Keychain / Secret Service).
pub struct KeyringStore {
    service: String,
}

impl KeyringStore {
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }

    fn entry(&self, reference: &str) -> Result<keyring::Entry, SecretError> {
        keyring::Entry::new(&self.service, reference).map_err(|e| SecretError::Store(e.to_string()))
    }
}

impl SecretStore for KeyringStore {
    fn get(&self, reference: &str) -> Result<Option<String>, SecretError> {
        match self.entry(reference)?.get_password() {
            Ok(s) => Ok(Some(s)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(SecretError::Store(e.to_string())),
        }
    }

    fn set(&self, reference: &str, secret: &str) -> Result<(), SecretError> {
        self.entry(reference)?
            .set_password(secret)
            .map_err(|e| SecretError::Store(e.to_string()))
    }

    fn delete(&self, reference: &str) -> Result<(), SecretError> {
        match self.entry(reference)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(SecretError::Store(e.to_string())),
        }
    }
}

/// In-memory store for tests.
#[derive(Default)]
pub struct MemorySecretStore {
    map: Mutex<HashMap<String, String>>,
}

impl SecretStore for MemorySecretStore {
    fn get(&self, reference: &str) -> Result<Option<String>, SecretError> {
        Ok(self.map.lock().get(reference).cloned())
    }
    fn set(&self, reference: &str, secret: &str) -> Result<(), SecretError> {
        self.map.lock().insert(reference.into(), secret.into());
        Ok(())
    }
    fn delete(&self, reference: &str) -> Result<(), SecretError> {
        self.map.lock().remove(reference);
        Ok(())
    }
}
