//! The audit MAC key and the chain anchor, kept by the key provider.

use super::*;

impl AuditLog {
    pub(super) async fn provider_get(
        &self,
        name: &'static str,
    ) -> SecurityResult<Option<Secret<String>>> {
        let keys = self.keys.clone();
        tokio::task::spawn_blocking(move || keys.get(name))
            .await
            .map_err(|e| SecurityError::Internal(format!("key store task: {e}")))?
            .map_err(|e| SecurityError::KeyStore(e.0))
    }

    pub(super) async fn provider_set(
        &self,
        name: &'static str,
        value: Secret<String>,
    ) -> SecurityResult<()> {
        let keys = self.keys.clone();
        tokio::task::spawn_blocking(move || keys.set(name, &value))
            .await
            .map_err(|e| SecurityError::Internal(format!("key store task: {e}")))?
            .map_err(|e| SecurityError::KeyStore(e.0))
    }

    /// The HMAC key, loaded from the key store or created on first use.
    ///
    /// If the key store has no key although audit rows exist, a new key is
    /// created (the app must keep working) and verification will report the
    /// old rows as `UnknownKey`. The event is logged at error level.
    pub(crate) async fn key(&self) -> SecurityResult<Arc<AuditKey>> {
        let key = self
            .key
            .get_or_try_init(|| async {
                if let Some(stored) = self.provider_get(AUDIT_KEY_NAME).await? {
                    let bytes = unhex(stored.expose())
                        .filter(|b| b.len() == 32)
                        .ok_or_else(|| SecurityError::KeyStore("the stored audit key is malformed".into()))?;
                    let id = chain::key_id(&bytes);
                    return Ok::<_, SecurityError>(Arc::new(AuditKey { bytes: Secret::new(bytes), id }));
                }
                let fresh: [u8; 32] = random_bytes()?;
                self.provider_set(AUDIT_KEY_NAME, Secret::new(hex(&fresh))).await?;
                let (rows,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM security_audit").fetch_one(&self.pool).await?;
                if rows > 0 {
                    tracing::error!(rows, "audit HMAC key was missing from the key store; a new key was created and existing rows can no longer be authenticated");
                }
                let id = chain::key_id(&fresh);
                Ok(Arc::new(AuditKey { bytes: Secret::new(fresh.to_vec()), id }))
            })
            .await?;
        Ok(key.clone())
    }

    /// Where the chain currently ends: `(seq, hash)` of the newest row, or of
    /// the newest sealed segment when the table is empty, or genesis.
    pub(crate) async fn head(
        &self,
        conn: &mut sqlx::SqliteConnection,
    ) -> SecurityResult<(i64, String)> {
        let row: Option<(i64, String)> =
            sqlx::query_as("SELECT seq, hash FROM security_audit ORDER BY seq DESC LIMIT 1")
                .fetch_optional(&mut *conn)
                .await?;
        if let Some(head) = row {
            return Ok(head);
        }
        let seg: Option<(i64, String)> =
            sqlx::query_as("SELECT last_seq, last_hash FROM security_audit_segments ORDER BY last_seq DESC LIMIT 1")
                .fetch_optional(&mut *conn)
                .await?;
        Ok(seg.unwrap_or((0, GENESIS_HASH.to_string())))
    }

    pub(super) async fn read_anchor(&self) -> SecurityResult<Option<(i64, String)>> {
        let Some(stored) = self.provider_get(AUDIT_ANCHOR_NAME).await? else {
            return Ok(None);
        };
        let parsed = stored
            .expose()
            .split_once(':')
            .and_then(|(seq, hash)| Some((seq.parse::<i64>().ok()?, hash.to_string())));
        parsed
            .map(Some)
            .ok_or_else(|| SecurityError::KeyStore("the stored audit anchor is malformed".into()))
    }
}
