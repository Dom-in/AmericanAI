//! Stored credentials: passwords, recovery codes, verification and rehashing.

use super::*;

impl UserStore {
    /// Remove password and recovery code (switching to `AuthMode::Unlocked`).
    pub(crate) async fn clear_credentials(
        &self,
        id: UserId,
        now: DateTime<Utc>,
    ) -> SecurityResult<()> {
        sqlx::query(
            "UPDATE security_users SET password_hash = NULL, credential_kind = NULL, recovery_hash = NULL,
                                       failed_attempts = 0, locked_until = NULL, updated_at = ?
             WHERE id = ?",
        )
        .bind(ts(now))
        .bind(id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub(crate) async fn set_recovery_hash(
        &self,
        id: UserId,
        phc: Option<&str>,
        now: DateTime<Utc>,
    ) -> SecurityResult<()> {
        sqlx::query("UPDATE security_users SET recovery_hash = ?, updated_at = ? WHERE id = ?")
            .bind(phc)
            .bind(ts(now))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Replace a hash made with outdated parameters, but only if it is still
    /// the hash that was just verified (a concurrent password change wins).
    async fn rehash(
        &self,
        id: UserId,
        slot: SecretSlot,
        old: &str,
        new: &str,
    ) -> SecurityResult<()> {
        let sql = match slot {
            SecretSlot::Password => {
                "UPDATE security_users SET password_hash = ?1 WHERE id = ?2 AND password_hash = ?3"
            }
            SecretSlot::Recovery => {
                "UPDATE security_users SET recovery_hash = ?1 WHERE id = ?2 AND recovery_hash = ?3"
            }
        };
        sqlx::query(sql)
            .bind(new)
            .bind(id.to_string())
            .bind(old)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Check a password, PIN or recovery code, with lockout.
    ///
    /// Checks run one at a time (a process-wide lock), and each attempt is
    /// *counted before it is checked*: one atomic `UPDATE` increments the
    /// failure counter, and only succeeds while the user is active and not
    /// locked. A correct secret then resets the counter. Together this means
    /// parallel guesses get exactly as many tries as sequential ones: the
    /// guess that reaches the threshold sets the lock before the next guess
    /// is even counted.
    ///
    /// Errors: `InvalidCredentials` (wrong secret, unknown or disabled user,
    /// or no such secret set — deliberately indistinguishable) and
    /// `LockedOut`. While locked, the secret is not even looked at.
    pub(crate) async fn verify_secret(
        &self,
        id: UserId,
        slot: SecretSlot,
        secret: &Secret<String>,
        params: PasswordParams,
        lockout: &LockoutPolicy,
        now: DateTime<Utc>,
    ) -> SecurityResult<()> {
        if secret.expose().len() > password::MAX_SECRET_BYTES {
            return Err(SecurityError::InvalidCredentials);
        }
        let _one_at_a_time = self.verifying.lock().await;
        let reserved = sqlx::query(
            "UPDATE security_users SET failed_attempts = failed_attempts + 1, last_failed_at = ?1
             WHERE id = ?2 AND status = 'active' AND (locked_until IS NULL OR locked_until <= ?1)
             RETURNING failed_attempts, password_hash, recovery_hash",
        )
        .bind(ts(now))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = reserved else {
            // Unknown, disabled or locked. Only a lock is reported as such.
            let locked: Option<(Option<String>,)> = sqlx::query_as(
                "SELECT locked_until FROM security_users WHERE id = ? AND status = 'active'",
            )
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?;
            if let Some((Some(until),)) = locked {
                let until = parse_ts(&until)?;
                if until > now {
                    return Err(SecurityError::LockedOut { until });
                }
            }
            return Err(SecurityError::InvalidCredentials);
        };
        let failures = u32::try_from(row.get::<i64, _>("failed_attempts")).unwrap_or(u32::MAX);
        let stored: Option<String> = match slot {
            SecretSlot::Password => row.get("password_hash"),
            SecretSlot::Recovery => row.get("recovery_hash"),
        };
        let verified = match &stored {
            Some(phc) => password::verify_blocking(params, phc.clone(), secret.clone()).await?,
            None => None,
        };
        match (verified, stored) {
            (Some(v), Some(old)) => {
                sqlx::query("UPDATE security_users SET failed_attempts = 0, locked_until = NULL WHERE id = ?")
                    .bind(id.to_string())
                    .execute(&self.pool)
                    .await?;
                if v.needs_rehash {
                    let new = password::hash_blocking(params, secret.clone()).await?;
                    self.rehash(id, slot, &old, &new).await?;
                }
                Ok(())
            }
            _ => {
                if let Some(secs) = lockout.lock_secs(failures) {
                    let until = add_secs(now, secs);
                    sqlx::query("UPDATE security_users SET locked_until = ? WHERE id = ?")
                        .bind(ts(until))
                        .bind(id.to_string())
                        .execute(&self.pool)
                        .await?;
                }
                Err(SecurityError::InvalidCredentials)
            }
        }
    }

    /// Stored PHC string of the password; test support for rehash checks.
    #[cfg(test)]
    pub(crate) async fn password_hash(&self, id: UserId) -> SecurityResult<Option<String>> {
        let row: Option<(Option<String>,)> =
            sqlx::query_as("SELECT password_hash FROM security_users WHERE id = ?")
                .bind(id.to_string())
                .fetch_optional(&self.pool)
                .await?;
        Ok(row.and_then(|r| r.0))
    }
}
