//! Local users: the table, credential checks and lockout.
//!
//! This is the storage layer. It does not authorise anything: every public
//! entry point that changes users lives on [`crate::SecurityService`] and
//! checks the acting human first.

use crate::clock::add_secs;
use crate::error::{SecurityError, SecurityResult};
use crate::ids::UserId;
use crate::password::{self, CredentialKind, NewCredential, PasswordParams};
use crate::policy::LockoutPolicy;
use crate::roles::{CompanyScope, Role};
use crate::secret::Secret;
use aai_core::id::CompanyId;
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserStatus {
    Active,
    Disabled,
}

/// A local user as shown to the UI. Carries no hash and no secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct User {
    pub id: UserId,
    pub display_name: String,
    pub role: Role,
    pub scope: CompanyScope,
    pub status: UserStatus,
    /// Whether a password or PIN is set, and which.
    pub credential: Option<CredentialKind>,
    pub has_recovery_code: bool,
    pub failed_attempts: u32,
    pub locked_until: Option<DateTime<Utc>>,
    pub password_changed_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Input for creating a user.
#[derive(Debug, Clone)]
pub struct NewUser {
    pub display_name: String,
    pub role: Role,
    pub scope: CompanyScope,
    pub credential: NewCredential,
}

/// Which stored secret an attempt is checked against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SecretSlot {
    Password,
    Recovery,
}

#[derive(Clone)]
pub(crate) struct UserStore {
    pool: SqlitePool,
    /// One credential check at a time. See [`UserStore::verify_secret`].
    verifying: std::sync::Arc<tokio::sync::Mutex<()>>,
}

const COLS: &str = "id, display_name, role, scope_all, status, credential_kind, password_hash IS NOT NULL AS has_password, \
                    recovery_hash IS NOT NULL AS has_recovery, failed_attempts, locked_until, password_changed_at, created_at, updated_at";

fn name_key(display_name: &str) -> String {
    display_name.trim().to_lowercase()
}

pub(crate) fn validate_name(display_name: &str) -> SecurityResult<String> {
    let name = display_name.trim();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err(SecurityError::Invalid(
            "a user name is 1 to 80 printable characters".into(),
        ));
    }
    Ok(name.to_string())
}

/// Owners and admins always cover every company; managers are always limited
/// to a list (possibly empty until companies are assigned).
pub(crate) fn validate_scope(role: Role, scope: &CompanyScope) -> SecurityResult<()> {
    match (role, scope) {
        (Role::Owner | Role::Admin, CompanyScope::Only(_)) => Err(SecurityError::Invalid(format!(
            "a {role} always covers every company"
        ))),
        (Role::Manager, CompanyScope::All) => Err(SecurityError::Invalid(
            "a manager is scoped to listed companies; use admin for every company".into(),
        )),
        _ => Ok(()),
    }
}

impl UserStore {
    pub(crate) fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            verifying: std::sync::Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    pub(crate) async fn count(&self) -> SecurityResult<i64> {
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM security_users")
            .fetch_one(&self.pool)
            .await?;
        Ok(n)
    }

    pub(crate) async fn count_active(&self, role: Option<Role>) -> SecurityResult<i64> {
        let (n,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM security_users WHERE status = 'active' AND (?1 IS NULL OR role = ?1)")
                .bind(role.map(Role::as_str))
                .fetch_one(&self.pool)
                .await?;
        Ok(n)
    }

    /// Insert a user. `password_hash` / `recovery_hash` are PHC strings.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn insert(
        &self,
        display_name: &str,
        role: Role,
        scope: &CompanyScope,
        credential: Option<(CredentialKind, String)>,
        recovery_hash: Option<String>,
        now: DateTime<Utc>,
        only_if_empty: bool,
    ) -> SecurityResult<User> {
        let name = validate_name(display_name)?;
        validate_scope(role, scope)?;
        let id = UserId::new();
        let (kind, hash) = match credential {
            Some((k, h)) => (Some(k.as_str()), Some(h)),
            None => (None, None),
        };
        let mut tx = self.pool.begin().await?;
        let res = sqlx::query(
            "INSERT INTO security_users (id, display_name, name_key, role, scope_all, status, password_hash, credential_kind,
                                         recovery_hash, password_changed_at, created_at, updated_at)
             SELECT ?1, ?2, ?3, ?4, ?5, 'active', ?6, ?7, ?8, ?9, ?10, ?10
             WHERE ?11 = 0 OR NOT EXISTS (SELECT 1 FROM security_users)",
        )
        .bind(id.to_string())
        .bind(&name)
        .bind(name_key(&name))
        .bind(role.as_str())
        .bind(matches!(scope, CompanyScope::All))
        .bind(&hash)
        .bind(kind)
        .bind(recovery_hash)
        .bind(hash.as_ref().map(|_| ts(now)))
        .bind(ts(now))
        .bind(only_if_empty)
        .execute(&mut *tx)
        .await;
        let res = match res {
            Ok(r) => r,
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                return Err(SecurityError::Conflict(format!(
                    "a user named {name:?} already exists"
                )));
            }
            Err(e) => return Err(e.into()),
        };
        if res.rows_affected() != 1 {
            return Err(SecurityError::Conflict(
                "the owner account already exists".into(),
            ));
        }
        write_scope(&mut tx, id, scope).await?;
        tx.commit().await?;
        self.require(id).await
    }

    pub(crate) async fn get(&self, id: UserId) -> SecurityResult<Option<User>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM security_users WHERE id = ?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        match row {
            Some(r) => Ok(Some(self.hydrate(&r).await?)),
            None => Ok(None),
        }
    }

    pub(crate) async fn require(&self, id: UserId) -> SecurityResult<User> {
        self.get(id)
            .await?
            .ok_or_else(|| SecurityError::not_found("user", id))
    }

    pub(crate) async fn list(&self) -> SecurityResult<Vec<User>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM security_users ORDER BY created_at, id"
        )))
        .fetch_all(&self.pool)
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            out.push(self.hydrate(r).await?);
        }
        Ok(out)
    }

    async fn hydrate(&self, r: &sqlx::sqlite::SqliteRow) -> SecurityResult<User> {
        let id: String = r.get("id");
        let scope = if r.get::<bool, _>("scope_all") {
            CompanyScope::All
        } else {
            let rows: Vec<(String,)> =
                sqlx::query_as("SELECT company_id FROM security_user_companies WHERE user_id = ?")
                    .bind(&id)
                    .fetch_all(&self.pool)
                    .await?;
            let mut set = std::collections::BTreeSet::new();
            for (c,) in rows {
                set.insert(
                    c.parse::<CompanyId>()
                        .map_err(|_| StorageError::Corrupt(format!("company id {c:?}")))?,
                );
            }
            CompanyScope::Only(set)
        };
        let role: String = r.get("role");
        let status: String = r.get("status");
        let kind: Option<String> = r.get("credential_kind");
        let has_password: bool = r.get("has_password");
        let opt_ts = |col: &str| {
            r.get::<Option<String>, _>(col)
                .map(|s| parse_ts(&s))
                .transpose()
        };
        Ok(User {
            id: id
                .parse()
                .map_err(|_| StorageError::Corrupt(format!("user id {id:?}")))?,
            display_name: r.get("display_name"),
            role: Role::parse(&role)
                .ok_or_else(|| StorageError::Corrupt(format!("role {role:?}")))?,
            scope,
            status: match status.as_str() {
                "active" => UserStatus::Active,
                "disabled" => UserStatus::Disabled,
                other => return Err(StorageError::Corrupt(format!("user status {other:?}")).into()),
            },
            credential: if has_password {
                kind.as_deref().and_then(CredentialKind::parse)
            } else {
                None
            },
            has_recovery_code: r.get("has_recovery"),
            failed_attempts: u32::try_from(r.get::<i64, _>("failed_attempts")).unwrap_or(u32::MAX),
            locked_until: opt_ts("locked_until")?,
            password_changed_at: opt_ts("password_changed_at")?,
            created_at: parse_ts(r.get("created_at"))?,
            updated_at: parse_ts(r.get("updated_at"))?,
        })
    }

    pub(crate) async fn set_role_and_scope(
        &self,
        id: UserId,
        role: Role,
        scope: &CompanyScope,
        now: DateTime<Utc>,
    ) -> SecurityResult<()> {
        validate_scope(role, scope)?;
        let mut tx = self.pool.begin().await?;
        let n = sqlx::query(
            "UPDATE security_users SET role = ?, scope_all = ?, updated_at = ? WHERE id = ?",
        )
        .bind(role.as_str())
        .bind(matches!(scope, CompanyScope::All))
        .bind(ts(now))
        .bind(id.to_string())
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if n != 1 {
            return Err(SecurityError::not_found("user", id));
        }
        sqlx::query("DELETE FROM security_user_companies WHERE user_id = ?")
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        write_scope(&mut tx, id, scope).await?;
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn set_status(
        &self,
        id: UserId,
        status: UserStatus,
        now: DateTime<Utc>,
    ) -> SecurityResult<()> {
        let s = match status {
            UserStatus::Active => "active",
            UserStatus::Disabled => "disabled",
        };
        let n = sqlx::query("UPDATE security_users SET status = ?, updated_at = ? WHERE id = ?")
            .bind(s)
            .bind(ts(now))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?
            .rows_affected();
        if n != 1 {
            return Err(SecurityError::not_found("user", id));
        }
        Ok(())
    }

    /// Replace the password hash and clear any lock.
    pub(crate) async fn set_password(
        &self,
        id: UserId,
        kind: CredentialKind,
        phc: &str,
        now: DateTime<Utc>,
    ) -> SecurityResult<()> {
        let n = sqlx::query(
            "UPDATE security_users SET password_hash = ?, credential_kind = ?, password_changed_at = ?, updated_at = ?,
                                       failed_attempts = 0, locked_until = NULL
             WHERE id = ?",
        )
        .bind(phc)
        .bind(kind.as_str())
        .bind(ts(now))
        .bind(ts(now))
        .bind(id.to_string())
        .execute(&self.pool)
        .await?
        .rows_affected();
        if n != 1 {
            return Err(SecurityError::not_found("user", id));
        }
        Ok(())
    }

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

async fn write_scope(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    id: UserId,
    scope: &CompanyScope,
) -> SecurityResult<()> {
    if let CompanyScope::Only(companies) = scope {
        for c in companies {
            sqlx::query("INSERT INTO security_user_companies (user_id, company_id) VALUES (?, ?)")
                .bind(id.to_string())
                .bind(c.to_string())
                .execute(&mut **tx)
                .await?;
        }
    }
    Ok(())
}
