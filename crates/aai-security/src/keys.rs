//! Where this crate keeps the two values that must NOT live in the database:
//! the audit HMAC key and the audit chain anchor.
//!
//! Production: [`SecretStoreKeyProvider`] over the application's OS credential
//! store (Windows Credential Manager, `aai_gateway::secrets::KeyringStore`).
//! This crate does not depend on `aai-gateway` (domain crates do not depend on
//! each other), so the adapter takes the store's `get` / `set` as two closures;
//! see `INTEGRATION.md` for the exact wiring.
//!
//! Tests only: `MemoryKeyProvider`, compiled for this crate's own tests and
//! behind the `test-support` feature. It is not durable and must never be
//! used by the application.

use crate::secret::Secret;
#[cfg(any(test, feature = "test-support"))]
use std::collections::HashMap;
#[cfg(any(test, feature = "test-support"))]
use std::sync::{Mutex, PoisonError};

/// Name of the audit HMAC key entry.
pub const AUDIT_KEY_NAME: &str = "security.audit.hmac-key.v1";
/// Name of the audit chain anchor entry (`<seq>:<hash>` of the newest row).
pub const AUDIT_ANCHOR_NAME: &str = "security.audit.anchor.v1";
/// Every entry this crate reads or writes starts with this prefix.
/// [`SecretStoreKeyProvider`] refuses any other name, so handing it the
/// application's credential store cannot be used to read provider API keys
/// or other credentials through this crate.
pub const KEY_NAMESPACE: &str = "security.";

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

type GetFn = dyn Fn(&str) -> Result<Option<String>, String> + Send + Sync;
type SetFn = dyn Fn(&str, &str) -> Result<(), String> + Send + Sync;

/// [`KeyProvider`] over the application's secret store (the OS credential
/// store in production).
///
/// ```
/// use aai_security::{KeyProvider, SecretStoreKeyProvider};
/// use std::sync::Arc;
/// # use std::collections::HashMap; use std::sync::Mutex;
/// # struct Store(Mutex<HashMap<String, String>>);
/// # impl Store {
/// #   fn get(&self, r: &str) -> Result<Option<String>, String> { Ok(self.0.lock().unwrap().get(r).cloned()) }
/// #   fn set(&self, r: &str, v: &str) -> Result<(), String> { self.0.lock().unwrap().insert(r.into(), v.into()); Ok(()) }
/// # }
/// // `secrets` is the app's `Arc<dyn aai_gateway::secrets::SecretStore>`.
/// # let secrets = Arc::new(Store(Mutex::new(HashMap::new())));
/// let (g, s) = (secrets.clone(), secrets.clone());
/// let keys: Arc<dyn KeyProvider> = Arc::new(SecretStoreKeyProvider::new(
///     move |name| g.get(name).map_err(|e| e.to_string()),
///     move |name, value| s.set(name, value).map_err(|e| e.to_string()),
/// ));
/// assert!(keys.get("gateway.account.openai").is_err(), "outside the security namespace");
/// ```
pub struct SecretStoreKeyProvider {
    get: Box<GetFn>,
    set: Box<SetFn>,
}

impl SecretStoreKeyProvider {
    pub fn new<G, S>(get: G, set: S) -> Self
    where
        G: Fn(&str) -> Result<Option<String>, String> + Send + Sync + 'static,
        S: Fn(&str, &str) -> Result<(), String> + Send + Sync + 'static,
    {
        Self {
            get: Box::new(get),
            set: Box::new(set),
        }
    }

    fn check(name: &str) -> Result<(), KeyError> {
        if name.starts_with(KEY_NAMESPACE) && name.len() > KEY_NAMESPACE.len() {
            Ok(())
        } else {
            Err(KeyError(format!(
                "entry {name:?} is outside the {KEY_NAMESPACE}* namespace of the security key store"
            )))
        }
    }
}

impl KeyProvider for SecretStoreKeyProvider {
    fn get(&self, name: &str) -> Result<Option<Secret<String>>, KeyError> {
        Self::check(name)?;
        (self.get)(name)
            .map(|v| v.map(Secret::new))
            .map_err(KeyError)
    }

    fn set(&self, name: &str, value: &Secret<String>) -> Result<(), KeyError> {
        Self::check(name)?;
        (self.set)(name, value.expose()).map_err(KeyError)
    }
}

/// **Tests only.** In-memory provider: not durable, so an application using
/// it would lose the audit key at every restart and could no longer verify
/// its own audit trail. Compiled only for this crate's tests and with the
/// `test-support` feature (for other crates' dev-dependencies).
#[cfg(any(test, feature = "test-support"))]
#[derive(Default)]
pub struct MemoryKeyProvider {
    entries: Mutex<HashMap<String, String>>,
}

#[cfg(any(test, feature = "test-support"))]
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

#[cfg(any(test, feature = "test-support"))]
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// Stands in for the application's `SecretStore` (Credential Manager).
    #[derive(Default)]
    struct FakeStore(Mutex<HashMap<String, String>>);

    fn adapter(store: &Arc<FakeStore>) -> SecretStoreKeyProvider {
        let (g, s) = (store.clone(), store.clone());
        SecretStoreKeyProvider::new(
            move |name| Ok(g.0.lock().unwrap().get(name).cloned()),
            move |name, value| {
                if value.is_empty() {
                    return Err("empty values are refused by this store".into());
                }
                s.0.lock().unwrap().insert(name.into(), value.into());
                Ok(())
            },
        )
    }

    #[test]
    fn adapter_reads_and_writes_through_the_secret_store() {
        let store = Arc::new(FakeStore::default());
        let keys = adapter(&store);
        assert!(keys.get(AUDIT_KEY_NAME).unwrap().is_none());
        keys.set(AUDIT_KEY_NAME, &Secret::new("k".repeat(64)))
            .unwrap();
        assert_eq!(
            keys.get(AUDIT_KEY_NAME).unwrap().unwrap().expose(),
            &"k".repeat(64)
        );
        assert_eq!(
            store.0.lock().unwrap().get(AUDIT_KEY_NAME).unwrap(),
            &"k".repeat(64)
        );
        // Store errors come back as KeyError.
        assert!(
            keys.set(AUDIT_ANCHOR_NAME, &Secret::new(String::new()))
                .is_err()
        );
    }

    #[test]
    fn adapter_refuses_names_outside_the_security_namespace() {
        let store = Arc::new(FakeStore::default());
        store
            .0
            .lock()
            .unwrap()
            .insert("account:openai".into(), "provider-api-key".into());
        let keys = adapter(&store);
        for name in [
            "account:openai",
            "",
            "security.",
            "securityX.audit",
            "gateway.security.x",
        ] {
            assert!(keys.get(name).is_err(), "{name}");
            assert!(keys.set(name, &Secret::new("v".into())).is_err(), "{name}");
        }
        assert_eq!(
            store.0.lock().unwrap().get("account:openai").unwrap(),
            "provider-api-key",
            "untouched"
        );
    }

    #[tokio::test]
    async fn the_audit_trail_runs_on_the_adapter() {
        let store = Arc::new(FakeStore::default());
        let db = aai_storage::Db::open_in_memory().await.unwrap();
        let svc =
            crate::SecurityService::new(db, aai_core::EventBus::new(8), Arc::new(adapter(&store)));
        svc.audit()
            .record(crate::AuditEntry::custom(
                crate::ActorRef::system(),
                "test.thing",
                "thing",
                crate::AuditOutcome::Allowed,
            ))
            .await
            .unwrap();
        assert!(svc.audit().verify_chain().await.unwrap().ok);
        let entries = store.0.lock().unwrap();
        assert!(entries.contains_key(AUDIT_KEY_NAME));
        assert!(entries.contains_key(AUDIT_ANCHOR_NAME));
        assert!(entries.keys().all(|k| k.starts_with(KEY_NAMESPACE)));
    }
}
