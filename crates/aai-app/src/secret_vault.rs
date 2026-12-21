//! The credentials stored in the app, for the check on what employees send
//! out ([`aai_tools::CredentialVault`]).
//!
//! [`SecretVault`] stands in front of the credential store: every part of the
//! app reads and writes through it, so it knows what is stored without a list
//! of its own. What was stored before this start is read once, from the
//! references in the database, when the first call is checked.
//!
//! It also keeps what is cut out of a held call until a person decides. The
//! database holds the call without it, and a list of what is kept, so that
//! [`SecretVault::sweep`] finds what nobody can decide any more.

use aai_gateway::SecretStore;
use aai_gateway::secrets::{SecretError, delete_long, get_long, set_long};
use aai_security::KnownSecrets;
use aai_storage::sqlx::{self, SqlitePool};
use aai_tools::{ApprovalId, CredentialVault};
use async_trait::async_trait;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use zeroize::Zeroizing;

/// Name in the credential store of what was cut out of a held call.
const HELD: &str = "held-call.";
/// Begins the entry of a secret that is split over several.
const SPLIT: &str = "parts/1 ";

#[derive(Default)]
struct Seen {
    /// By reference: the entry as stored, and the whole secret.
    values: BTreeMap<String, (Zeroizing<String>, Zeroizing<String>)>,
    /// Built from `values`; dropped when they change.
    finder: Option<Arc<KnownSecrets>>,
}

struct Shared {
    store: Arc<dyn SecretStore>,
    seen: Mutex<Seen>,
}

impl Shared {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        // Every change is one insert or remove, so a poisoned map is whole.
        self.seen.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn note(&self, reference: &str, entry: &str) -> Result<(), SecretError> {
        if reference.starts_with(HELD) || is_part(reference) {
            return Ok(());
        }
        if self
            .seen()
            .values
            .get(reference)
            .is_some_and(|(e, _)| e.as_str() == entry)
        {
            return Ok(());
        }
        let whole = if entry.starts_with(SPLIT) {
            get_long(&*self.store, reference)?.unwrap_or_default()
        } else {
            entry.to_string()
        };
        let mut seen = self.seen();
        seen.finder = None;
        seen.values.insert(
            reference.to_string(),
            (Zeroizing::new(entry.to_string()), Zeroizing::new(whole)),
        );
        Ok(())
    }
}

/// One part of a split secret: `<reference>.a0`. Its first entry stands for
/// the whole.
fn is_part(reference: &str) -> bool {
    reference.rsplit_once('.').is_some_and(|(_, tail)| {
        tail.strip_prefix(['a', 'b'])
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}

pub(crate) struct SecretVault {
    shared: Arc<Shared>,
    db: SqlitePool,
    /// Set once what was stored earlier has been read.
    loaded: tokio::sync::OnceCell<()>,
}

impl SecretVault {
    pub(crate) fn new(store: Arc<dyn SecretStore>, db: SqlitePool) -> Self {
        Self {
            shared: Arc::new(Shared {
                store,
                seen: Mutex::default(),
            }),
            db,
            loaded: tokio::sync::OnceCell::new(),
        }
    }

    async fn load(&self) -> Result<(), String> {
        let references = aai_backup::secret_references(&self.db)
            .await
            .map_err(|e| e.to_string())?;
        self.blocking(move |shared| {
            for r in references {
                if let Some(entry) = shared.store.get(&r)? {
                    shared.note(&r, &entry)?;
                }
            }
            Ok(())
        })
        .await
    }

    /// Delete the hidden part of every held call that was decided, or that
    /// cannot run any more: its run has ended, or it is gone together with
    /// its employee or company. Returns how many.
    pub(crate) async fn sweep(&self) -> Result<usize, String> {
        let now = aai_core::now();
        // Not what is being held or allowed at this moment.
        let recent = aai_storage::ts(now - chrono::Duration::minutes(10));
        let done: Vec<(String,)> = sqlx::query_as(
            "SELECT h.approval_id FROM held_secrets h
             LEFT JOIN tool_approvals a ON a.id = h.approval_id
             LEFT JOIN agent_runs r ON r.id = a.run_id
             LEFT JOIN employees e ON e.id = a.employee_id
             WHERE h.created_at < ?1 AND (
                 a.id IS NULL OR e.id IS NULL OR e.status = 'retired'
                 OR a.status IN ('rejected', 'executed')
                 OR (a.status = 'approved' AND a.decided_at < ?1)
                 OR r.finished_at IS NOT NULL)",
        )
        .bind(&recent)
        .fetch_all(&self.db)
        .await
        .map_err(|e| e.to_string())?;
        for (id,) in &done {
            let id = id
                .parse()
                .map_err(|_| "a held call has a damaged id".to_string())?;
            self.discard(id).await?;
        }
        Ok(done.len())
    }

    /// The credential store of the system can take its time.
    async fn blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Shared) -> Result<T, SecretError> + Send + 'static,
    ) -> Result<T, String> {
        let shared = self.shared.clone();
        tokio::task::spawn_blocking(move || f(&shared))
            .await
            .map_err(|e| format!("the credential store did not answer: {e}"))?
            .map_err(|e| e.to_string())
    }
}

impl SecretStore for SecretVault {
    fn get(&self, reference: &str) -> Result<Option<String>, SecretError> {
        let entry = self.shared.store.get(reference)?;
        if let Some(e) = &entry {
            self.shared.note(reference, e)?;
        }
        Ok(entry)
    }

    fn set(&self, reference: &str, secret: &str) -> Result<(), SecretError> {
        self.shared.store.set(reference, secret)?;
        self.shared.note(reference, secret)
    }

    fn delete(&self, reference: &str) -> Result<(), SecretError> {
        self.shared.store.delete(reference)?;
        let mut seen = self.shared.seen();
        if seen.values.remove(reference).is_some() {
            seen.finder = None;
        }
        Ok(())
    }
}

fn held(id: ApprovalId) -> String {
    format!("{HELD}{id}")
}

#[async_trait]
impl CredentialVault for SecretVault {
    async fn known(&self) -> Result<Arc<KnownSecrets>, String> {
        self.loaded.get_or_try_init(|| self.load()).await?;
        let mut seen = self.shared.seen();
        if let Some(finder) = &seen.finder {
            return Ok(finder.clone());
        }
        let finder = Arc::new(KnownSecrets::new(
            seen.values.values().map(|(_, whole)| whole.as_str()),
        ));
        seen.finder = Some(finder.clone());
        Ok(finder)
    }

    async fn seal(&self, id: ApprovalId, hidden: &str) -> Result<(), String> {
        sqlx::query("INSERT OR REPLACE INTO held_secrets (approval_id, created_at) VALUES (?, ?)")
            .bind(id.to_string())
            .bind(aai_storage::ts(aai_core::now()))
            .execute(&self.db)
            .await
            .map_err(|e| e.to_string())?;
        let hidden = Zeroizing::new(hidden.to_string());
        self.blocking(move |s| set_long(&*s.store, &held(id), &hidden))
            .await
    }

    async fn open(&self, id: ApprovalId) -> Result<Option<String>, String> {
        self.blocking(move |s| get_long(&*s.store, &held(id))).await
    }

    async fn discard(&self, id: ApprovalId) -> Result<(), String> {
        self.blocking(move |s| delete_long(&*s.store, &held(id)))
            .await?;
        sqlx::query("DELETE FROM held_secrets WHERE approval_id = ?")
            .bind(id.to_string())
            .execute(&self.db)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[async_trait]
impl aai_git::StoredCredentials for SecretVault {
    async fn stored(&self) -> Result<Arc<KnownSecrets>, String> {
        self.known().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_gateway::MemorySecretStore;
    use aai_security::find_outgoing_secrets;

    async fn finds(vault: &SecretVault, text: &str) -> bool {
        !find_outgoing_secrets(text, &vault.known().await.unwrap()).is_empty()
    }

    #[tokio::test]
    async fn it_knows_what_is_stored_and_forgets_what_is_deleted() {
        let db = aai_storage::Db::open_in_memory().await.unwrap();
        let store = Arc::new(MemorySecretStore::default());
        let vault = SecretVault::new(store.clone(), db.pool().clone());
        let odd = "plum7Harbour2Violet9Ostrich4Kettle";
        let text = format!("see {odd} there");
        assert!(!finds(&vault, &text).await);
        vault.set("account/1", odd).unwrap();
        assert!(finds(&vault, &text).await);
        vault.delete("account/1").unwrap();
        assert!(!finds(&vault, &text).await);

        // Split over several entries: known as a whole, and nothing of the
        // description of the parts.
        let long = format!(
            "{{\"access_token\": \"{odd}{}\"}}",
            "k3Lm9Qx7Vb2".repeat(200)
        );
        set_long(&vault, "account/2", &long).unwrap();
        assert!(finds(&vault, &text).await);
        assert!(!finds(&vault, "parts/1 a 3").await);
    }

    #[tokio::test]
    async fn the_hidden_part_of_a_held_call_survives_until_it_is_discarded() {
        let db = aai_storage::Db::open_in_memory().await.unwrap();
        let store = Arc::new(MemorySecretStore::default());
        let id = ApprovalId::new();
        SecretVault::new(store.clone(), db.pool().clone())
            .seal(id, &"x9".repeat(3000))
            .await
            .unwrap();
        let again = SecretVault::new(store.clone(), db.pool().clone());
        assert_eq!(again.open(id).await.unwrap(), Some("x9".repeat(3000)));
        again.discard(id).await.unwrap();
        assert_eq!(again.open(id).await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_hidden_part_that_nobody_can_decide_is_swept() {
        let db = aai_storage::Db::open_in_memory().await.unwrap();
        let store = Arc::new(MemorySecretStore::default());
        let vault = SecretVault::new(store, db.pool().clone());
        let id = ApprovalId::new();
        vault.seal(id, "x9").await.unwrap();
        // It may only just have been held.
        assert_eq!(vault.sweep().await.unwrap(), 0);
        sqlx::query("UPDATE held_secrets SET created_at = '2026-01-01T00:00:00.000Z'")
            .execute(db.pool())
            .await
            .unwrap();
        // Its request went together with the company.
        assert_eq!(vault.sweep().await.unwrap(), 1);
        assert_eq!(vault.open(id).await.unwrap(), None);
        assert_eq!(vault.sweep().await.unwrap(), 0);
    }
}
