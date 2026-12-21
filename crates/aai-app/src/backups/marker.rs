//! The key that signs the restore marker (`restore-pending.json`).
//!
//! The marker tells the next start which files to swap into place, so
//! `aai-backup` signs it (HMAC) and refuses a marker that does not verify.
//! The secret behind the key lives in the credential store, not in the data
//! folder: something that can write to the data folder cannot plant a marker.
//! It is created at random on first use and is the same at startup and when a
//! restore is staged. It is never logged.

use aai_backup::MarkerKey;
use aai_core::{CoreError, CoreResult};
use aai_gateway::SecretStore;

/// Credential store entry holding the secret.
pub const MARKER_SECRET_NAME: &str = "backup.restore-marker-key";
/// Random bytes in a new secret (stored as hex).
const SECRET_BYTES: usize = 32;

/// The marker key, creating and storing its secret on first use.
pub fn marker_key(secrets: &dyn SecretStore) -> CoreResult<MarkerKey> {
    let stored = secrets.get(MARKER_SECRET_NAME).map_err(|e| {
        CoreError::Storage(format!(
            "the restore marker key could not be read from the credential store: {e}"
        ))
    })?;
    let secret = match stored {
        Some(secret) => secret,
        None => {
            let secret = new_secret()?;
            secrets.set(MARKER_SECRET_NAME, &secret).map_err(|e| {
                CoreError::Storage(format!(
                    "the restore marker key could not be saved in the credential store: {e}"
                ))
            })?;
            secret
        }
    };
    MarkerKey::derive(secret.as_bytes()).map_err(|e| {
        CoreError::Storage(format!(
            "the stored restore marker key is unusable ({e}); remove the {MARKER_SECRET_NAME} entry from the credential store and start again"
        ))
    })
}

/// Credential store entry naming the one staged restore the next start may
/// apply. A signed marker alone is not enough: a copy of an old one, put back
/// with its staged data, would verify too and roll the data back.
pub const EXPECTED_RESTORE_NAME: &str = "backup.restore-expected";

/// Allow the next start to apply the restore just staged, and only that one.
pub fn expect_restore(secrets: &dyn SecretStore, restore_id: &str) -> CoreResult<()> {
    secrets.set(EXPECTED_RESTORE_NAME, restore_id).map_err(|e| {
        CoreError::Storage(format!(
            "the staged restore could not be noted in the credential store: {e}"
        ))
    })
}

/// The restore the next start may apply, if any.
pub fn expected_restore(secrets: &dyn SecretStore) -> CoreResult<Option<String>> {
    secrets.get(EXPECTED_RESTORE_NAME).map_err(|e| {
        CoreError::Storage(format!(
            "the staged restore could not be looked up in the credential store: {e}"
        ))
    })
}

/// No restore may be applied any more: it was applied, undone or cancelled.
pub fn clear_expected_restore(secrets: &dyn SecretStore) -> CoreResult<()> {
    secrets.delete(EXPECTED_RESTORE_NAME).map_err(|e| {
        CoreError::Storage(format!(
            "the finished restore could not be removed from the credential store, so a copy of its marker could still be applied: {e}"
        ))
    })
}

fn new_secret() -> CoreResult<String> {
    let mut bytes = [0u8; SECRET_BYTES];
    getrandom::fill(&mut bytes).map_err(|e| CoreError::Internal(format!("random source: {e}")))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_gateway::MemorySecretStore;

    #[test]
    fn the_secret_is_created_once_and_reused() {
        let store = MemorySecretStore::default();
        marker_key(&store).unwrap();
        let first = store.get(MARKER_SECRET_NAME).unwrap().expect("stored");
        assert_eq!(first.len(), SECRET_BYTES * 2);
        marker_key(&store).unwrap();
        assert_eq!(store.get(MARKER_SECRET_NAME).unwrap(), Some(first));
    }

    #[test]
    fn a_too_short_stored_secret_is_refused() {
        let store = MemorySecretStore::default();
        store.set(MARKER_SECRET_NAME, "short").unwrap();
        let err = marker_key(&store).unwrap_err();
        assert!(matches!(err, CoreError::Storage(_)), "{err:?}");
        assert!(!err.to_string().contains("short"));
    }
}
