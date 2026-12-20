//! Keeping and renewing one account's tokens. They are longer than one
//! Windows Credential Manager entry, so `secrets::set_long` splits them.

use super::ChatGptEndpoints;
use super::oauth::{OAuth, RefreshError};
use super::store::PlanStore;
use crate::accounts::secret_ref;
use crate::error::ProviderError;
use crate::secrets::{SecretError, SecretStore, delete_long, get_long, set_long};
use aai_core::id::AccountId;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

/// Renew this long before the access token ends.
const RENEW_BEFORE_SECS: i64 = 300;

/// Deliberately not `Debug`: nothing can print it by accident.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct TokenSet {
    pub access_token: String,
    pub refresh_token: String,
    /// Unix seconds, from this computer's clock when the answer arrived.
    pub expires_at: i64,
}

#[derive(Clone)]
pub(super) struct TokenVault {
    secrets: Arc<dyn SecretStore>,
}

impl TokenVault {
    pub fn new(secrets: Arc<dyn SecretStore>) -> Self {
        Self { secrets }
    }

    pub fn load(&self, id: AccountId) -> Result<Option<TokenSet>, SecretError> {
        let Some(text) = get_long(&*self.secrets, &secret_ref(id))? else {
            return Ok(None);
        };
        // The parse error could quote a token, so it is not passed on.
        serde_json::from_str(&text)
            .map(Some)
            .map_err(|_| SecretError::Store("the saved ChatGPT sign-in is damaged".into()))
    }

    pub fn save(&self, id: AccountId, set: &TokenSet) -> Result<(), SecretError> {
        let text = serde_json::to_string(set)
            .map_err(|_| SecretError::Store("the sign-in could not be saved".into()))?;
        set_long(&*self.secrets, &secret_ref(id), &text)
    }

    pub fn clear(&self, id: AccountId) -> Result<(), SecretError> {
        delete_long(&*self.secrets, &secret_ref(id))
    }
}

/// Hands out a valid access token, renewing it when needed. One per gateway,
/// so two requests can never spend the same refresh token.
#[derive(Clone)]
pub(crate) struct TokenSource {
    pub(super) vault: TokenVault,
    pub(super) store: PlanStore,
    pub(super) oauth: OAuth,
    locks: Arc<Mutex<HashMap<AccountId, Arc<tokio::sync::Mutex<()>>>>>,
    /// Renewed sets the credential store refused to save. The old refresh
    /// token is already spent, so dropping the new one would sign the user out.
    unsaved: Arc<Mutex<HashMap<AccountId, TokenSet>>>,
}

pub(super) fn sign_in_again() -> ProviderError {
    ProviderError::MissingCredential(
        "you are signed out of this ChatGPT account; sign in again with Continue with ChatGPT"
            .into(),
    )
}

fn store_error(e: impl std::fmt::Display) -> ProviderError {
    ProviderError::MissingCredential(format!("the saved ChatGPT sign-in could not be used: {e}"))
}

impl TokenSource {
    pub(super) fn new(vault: TokenVault, store: PlanStore, oauth: OAuth) -> Self {
        Self {
            vault,
            store,
            oauth,
            locks: Arc::default(),
            unsaved: Arc::default(),
        }
    }

    pub fn endpoints(&self) -> &ChatGptEndpoints {
        &self.oauth.endpoints
    }

    /// Serialises everything that reads or replaces this account's tokens.
    pub(super) async fn lock(&self, id: AccountId) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = self.locks.lock().entry(id).or_default().clone();
        lock.lock_owned().await
    }

    /// Current tokens. Call while holding [`TokenSource::lock`].
    pub(super) fn current(&self, id: AccountId) -> Result<Option<TokenSet>, SecretError> {
        if let Some(set) = self.unsaved.lock().get(&id) {
            return Ok(Some(set.clone()));
        }
        self.vault.load(id)
    }

    /// Replace the tokens. Call while holding [`TokenSource::lock`].
    pub(super) fn replace(&self, id: AccountId, set: &TokenSet) -> Result<(), SecretError> {
        self.vault.save(id, set)?;
        self.unsaved.lock().remove(&id);
        Ok(())
    }

    /// Forget the tokens. Call while holding [`TokenSource::lock`].
    pub(super) fn forget(&self, id: AccountId) -> Result<(), SecretError> {
        self.unsaved.lock().remove(&id);
        self.vault.clear(id)
    }

    /// A valid access token for `id`.
    pub async fn access_token(&self, id: AccountId) -> Result<String, ProviderError> {
        let _guard = self.lock(id).await;
        let set = self
            .current(id)
            .map_err(store_error)?
            .ok_or_else(sign_in_again)?;
        let now = aai_core::now().timestamp();
        if set.expires_at - now > RENEW_BEFORE_SECS {
            return Ok(set.access_token);
        }
        let record = self
            .store
            .get(id)
            .await
            .map_err(store_error)?
            .ok_or_else(sign_in_again)?;
        match self
            .oauth
            .refresh(&record.client_id, &set.refresh_token)
            .await
        {
            Ok(response) => {
                let next = TokenSet::from_response(response, Some(&set)).unwrap_or(set);
                if let Err(e) = self.replace(id, &next) {
                    tracing::error!(error = %e, "the renewed ChatGPT sign-in could not be saved; it is kept until the app closes");
                    self.unsaved.lock().insert(id, next.clone());
                }
                Ok(next.access_token)
            }
            Err(RefreshError::Unusable(code)) => {
                tracing::info!(code, "the ChatGPT sign-in has ended");
                self.forget(id).map_err(store_error)?;
                Err(sign_in_again())
            }
            // OpenAI is unreachable, but the token we have still works.
            Err(RefreshError::Other(_)) if set.expires_at > now + 5 => Ok(set.access_token),
            Err(RefreshError::Other(e)) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemorySecretStore;

    #[test]
    fn a_damaged_entry_is_reported_without_its_content() {
        let mem = Arc::new(MemorySecretStore::default());
        let vault = TokenVault::new(mem.clone());
        let id = AccountId::new();
        set_long(&*mem, &secret_ref(id), "{\"access_token\": \"s3cret").unwrap();
        let Err(e) = vault.load(id) else {
            panic!("damaged data was accepted")
        };
        assert!(!e.to_string().contains("s3cret"));
        vault.clear(id).unwrap();
        assert!(vault.load(id).unwrap().is_none());
    }
}
