//! Sessions: the only source of human actors.
//!
//! A session is created by [`crate::SessionAuthority`] after a password check
//! (or, in `AuthMode::Unlocked`, at startup). The caller receives a random
//! 256-bit token once; the database stores only its SHA-256 digest. Every
//! later command presents the token, [`SessionStore::authenticate`] checks
//! expiry and revocation and reloads the user's current role, and returns a
//! [`Session`]. [`Session::actor`] is the one place a human [`Actor`] is made.
//!
//! A `Session` value is a snapshot for ONE command. Do not keep it across
//! commands: authenticate the token again, so role changes, disabled users and
//! revoked sessions take effect immediately.

use crate::actor::{Actor, AuthStrength, HumanActor};
use crate::clock::{add_secs, secs_between};
use crate::crypto::{ct_eq, hex, random_bytes, sha256};
use crate::error::{SecurityError, SecurityResult};
use crate::ids::{SessionId, UserId};
use crate::policy::SessionPolicy;
use crate::roles::{CompanyScope, Role};
use crate::secret::Secret;
use crate::users::{User, UserStatus, UserStore};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

/// Whether the app lock is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    /// Single user, no password. Whoever can start the app is the owner. This
    /// is an explicit choice, never a fallback.
    Unlocked,
    /// Users sign in with a password or PIN.
    Locked,
}

impl AuthMode {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            AuthMode::Unlocked => "unlocked",
            AuthMode::Locked => "locked",
        }
    }
}

/// The bearer token of a session. Shown to the caller once, at creation.
pub type SessionToken = Secret<String>;

/// A verified session of a human user. Cannot be constructed outside this
/// module; see [`crate::actor`] for why that matters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Session {
    id: SessionId,
    user_id: UserId,
    display_name: String,
    role: Role,
    scope: CompanyScope,
    auth: AuthStrength,
    created_at: DateTime<Utc>,
    last_auth_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
}

impl Session {
    pub fn id(&self) -> SessionId {
        self.id
    }
    pub fn user_id(&self) -> UserId {
        self.user_id
    }
    pub fn display_name(&self) -> &str {
        &self.display_name
    }
    pub fn role(&self) -> Role {
        self.role
    }
    pub fn scope(&self) -> &CompanyScope {
        &self.scope
    }
    pub fn auth(&self) -> AuthStrength {
        self.auth
    }
    pub fn created_at(&self) -> DateTime<Utc> {
        self.created_at
    }
    /// When the password was last verified for this session.
    pub fn last_auth_at(&self) -> DateTime<Utc> {
        self.last_auth_at
    }
    /// When the session ends if it is not used again (idle or absolute limit,
    /// whichever comes first).
    pub fn expires_at(&self) -> DateTime<Utc> {
        self.expires_at
    }

    /// The human actor this session proves. The only constructor of
    /// [`Actor::Human`] in the code base.
    pub fn actor(&self) -> Actor {
        Actor::Human(HumanActor::new(
            self.user_id,
            self.id,
            self.role,
            self.scope.clone(),
            self.auth,
            self.last_auth_at,
        ))
    }
}

/// A session as listed for administration. No token, no digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionInfo {
    pub id: SessionId,
    pub user_id: UserId,
    pub auth: AuthStrength,
    pub created_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    pub last_auth_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub revoke_reason: Option<String>,
}

/// `last_seen_at` is rewritten at most this often, to avoid a write per command.
const TOUCH_INTERVAL_SECS: u64 = 30;

#[derive(Clone)]
pub(crate) struct SessionStore {
    pool: SqlitePool,
    users: UserStore,
}

fn auth_str(a: AuthStrength) -> &'static str {
    match a {
        AuthStrength::Unlocked => "unlocked",
        AuthStrength::Password => "password",
        AuthStrength::PairedChannel => "paired_channel",
        AuthStrength::PairedChat => "paired_chat",
    }
}

fn parse_auth(s: &str) -> SecurityResult<AuthStrength> {
    match s {
        "unlocked" => Ok(AuthStrength::Unlocked),
        "password" => Ok(AuthStrength::Password),
        "paired_channel" => Ok(AuthStrength::PairedChannel),
        "paired_chat" => Ok(AuthStrength::PairedChat),
        other => Err(StorageError::Corrupt(format!("session auth {other:?}")).into()),
    }
}

fn token_digest(token: &str) -> String {
    hex(&sha256(&[b"aai-session-token-v1", token.as_bytes()]))
}

fn expiry(
    created: DateTime<Utc>,
    last_seen: DateTime<Utc>,
    policy: &SessionPolicy,
) -> DateTime<Utc> {
    add_secs(last_seen, policy.idle_timeout_secs)
        .min(add_secs(created, policy.absolute_timeout_secs))
}

impl SessionStore {
    pub(crate) fn new(pool: SqlitePool, users: UserStore) -> Self {
        Self { pool, users }
    }

    /// Create a session for `user`. Callers have already verified the password
    /// (or established unlocked mode); this function trusts them.
    pub(crate) async fn create(
        &self,
        user: &User,
        auth: AuthStrength,
        policy: &SessionPolicy,
        now: DateTime<Utc>,
    ) -> SecurityResult<(Session, SessionToken)> {
        let raw: [u8; 32] = random_bytes()?;
        let token = Secret::new(data_encoding::BASE64URL_NOPAD.encode(&raw));
        let id = SessionId::new();
        sqlx::query(
            "INSERT INTO security_sessions (id, user_id, token_hash, auth, created_at, last_seen_at, last_auth_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?5)",
        )
        .bind(id.to_string())
        .bind(user.id.to_string())
        .bind(token_digest(token.expose()))
        .bind(auth_str(auth))
        .bind(ts(now))
        .execute(&self.pool)
        .await?;
        let session = Session {
            id,
            user_id: user.id,
            display_name: user.display_name.clone(),
            role: user.role,
            scope: user.scope.clone(),
            auth,
            created_at: now,
            last_auth_at: now,
            expires_at: expiry(now, now, policy),
        };
        Ok((session, token))
    }

    /// Turn a token into a [`Session`], or say why not.
    pub(crate) async fn authenticate(
        &self,
        token: &SessionToken,
        policy: &SessionPolicy,
        now: DateTime<Utc>,
    ) -> SecurityResult<Session> {
        let digest = token_digest(token.expose());
        let row = sqlx::query(
            "SELECT id, user_id, token_hash, auth, created_at, last_seen_at, last_auth_at, revoked_at
             FROM security_sessions WHERE token_hash = ?",
        )
        .bind(&digest)
        .fetch_optional(&self.pool)
        .await?;
        let invalid = |why: &str| SecurityError::SessionInvalid(why.to_string());
        let row = row.ok_or_else(|| invalid("unknown session"))?;
        // The index lookup already matched; compare again in constant time so
        // the decision does not rest on the database's string comparison.
        let stored: String = row.get("token_hash");
        if !ct_eq(stored.as_bytes(), digest.as_bytes()) {
            return Err(invalid("unknown session"));
        }
        if row.get::<Option<String>, _>("revoked_at").is_some() {
            return Err(invalid("session was revoked"));
        }
        let id: String = row.get("id");
        let id: SessionId = id
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("session id {id:?}")))?;
        let created = parse_ts(row.get("created_at"))?;
        let last_seen = parse_ts(row.get("last_seen_at"))?;
        if secs_between(created, now) >= policy.absolute_timeout_secs {
            self.revoke(id, "expired (absolute limit)", now).await?;
            return Err(invalid("session expired"));
        }
        if secs_between(last_seen, now) >= policy.idle_timeout_secs {
            self.revoke(id, "expired (idle)", now).await?;
            return Err(invalid("session expired"));
        }
        let user_id: String = row.get("user_id");
        let user_id: UserId = user_id
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("user id {user_id:?}")))?;
        let user = self
            .users
            .get(user_id)
            .await?
            .ok_or_else(|| invalid("user no longer exists"))?;
        if user.status != UserStatus::Active {
            self.revoke(id, "user disabled", now).await?;
            return Err(invalid("user is disabled"));
        }
        let mut seen = last_seen;
        if secs_between(last_seen, now) >= TOUCH_INTERVAL_SECS {
            sqlx::query("UPDATE security_sessions SET last_seen_at = ? WHERE id = ?")
                .bind(ts(now))
                .bind(id.to_string())
                .execute(&self.pool)
                .await?;
            seen = now;
        }
        Ok(Session {
            id,
            user_id,
            display_name: user.display_name,
            role: user.role,
            scope: user.scope,
            auth: parse_auth(row.get("auth"))?,
            created_at: created,
            last_auth_at: parse_ts(row.get("last_auth_at"))?,
            expires_at: expiry(created, seen, policy),
        })
    }

    /// Record a fresh password check for the session.
    pub(crate) async fn mark_reauthenticated(
        &self,
        id: SessionId,
        now: DateTime<Utc>,
    ) -> SecurityResult<()> {
        sqlx::query("UPDATE security_sessions SET last_auth_at = ?1, last_seen_at = ?1 WHERE id = ?2 AND revoked_at IS NULL")
            .bind(ts(now))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// True while the session exists, is not revoked and has not passed its
    /// limits. Used by `SecurityService::authorize` so a stashed `Actor`
    /// loses its power the moment its session ends.
    pub(crate) async fn is_live(
        &self,
        id: SessionId,
        policy: &SessionPolicy,
        now: DateTime<Utc>,
    ) -> SecurityResult<bool> {
        let row: Option<(String, String, Option<String>)> = sqlx::query_as(
            "SELECT created_at, last_seen_at, revoked_at FROM security_sessions WHERE id = ?",
        )
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        let Some((created, last_seen, revoked)) = row else {
            return Ok(false);
        };
        Ok(revoked.is_none()
            && secs_between(parse_ts(&created)?, now) < policy.absolute_timeout_secs
            && secs_between(parse_ts(&last_seen)?, now) < policy.idle_timeout_secs)
    }

    /// Revoke one session. Returns whether it was live until now.
    pub(crate) async fn revoke(
        &self,
        id: SessionId,
        reason: &str,
        now: DateTime<Utc>,
    ) -> SecurityResult<bool> {
        let n = sqlx::query("UPDATE security_sessions SET revoked_at = ?, revoke_reason = ? WHERE id = ? AND revoked_at IS NULL")
            .bind(ts(now))
            .bind(reason)
            .bind(id.to_string())
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(n == 1)
    }

    /// Revoke every live session of one user, optionally sparing one. Returns how many.
    pub(crate) async fn revoke_user(
        &self,
        user: UserId,
        except: Option<SessionId>,
        reason: &str,
        now: DateTime<Utc>,
    ) -> SecurityResult<u64> {
        let n = sqlx::query(
            "UPDATE security_sessions SET revoked_at = ?1, revoke_reason = ?2
             WHERE user_id = ?3 AND revoked_at IS NULL AND (?4 IS NULL OR id <> ?4)",
        )
        .bind(ts(now))
        .bind(reason)
        .bind(user.to_string())
        .bind(except.map(|s| s.to_string()))
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(n)
    }

    /// Revoke every live session of every user. Returns how many.
    pub(crate) async fn revoke_all(&self, reason: &str, now: DateTime<Utc>) -> SecurityResult<u64> {
        let n = sqlx::query("UPDATE security_sessions SET revoked_at = ?, revoke_reason = ? WHERE revoked_at IS NULL")
            .bind(ts(now))
            .bind(reason)
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(n)
    }

    pub(crate) async fn get_info(&self, id: SessionId) -> SecurityResult<Option<SessionInfo>> {
        let row = sqlx::query(
            "SELECT id, user_id, auth, created_at, last_seen_at, last_auth_at, revoked_at, revoke_reason
             FROM security_sessions WHERE id = ?",
        )
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(info_from_row).transpose()
    }

    /// Sessions, newest first; optionally one user's, optionally only live ones.
    pub(crate) async fn list(
        &self,
        user: Option<UserId>,
        only_live: bool,
    ) -> SecurityResult<Vec<SessionInfo>> {
        let rows = sqlx::query(
            "SELECT id, user_id, auth, created_at, last_seen_at, last_auth_at, revoked_at, revoke_reason
             FROM security_sessions
             WHERE (?1 IS NULL OR user_id = ?1) AND (?2 = 0 OR revoked_at IS NULL)
             ORDER BY created_at DESC, id DESC LIMIT 1000",
        )
        .bind(user.map(|u| u.to_string()))
        .bind(only_live)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(info_from_row).collect()
    }
}

fn info_from_row(r: &sqlx::sqlite::SqliteRow) -> SecurityResult<SessionInfo> {
    let id: String = r.get("id");
    let user: String = r.get("user_id");
    Ok(SessionInfo {
        id: id
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("session id {id:?}")))?,
        user_id: user
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("user id {user:?}")))?,
        auth: parse_auth(r.get("auth"))?,
        created_at: parse_ts(r.get("created_at"))?,
        last_seen_at: parse_ts(r.get("last_seen_at"))?,
        last_auth_at: parse_ts(r.get("last_auth_at"))?,
        revoked_at: r
            .get::<Option<String>, _>("revoked_at")
            .map(|s| parse_ts(&s))
            .transpose()?,
        revoke_reason: r.get("revoke_reason"),
    })
}
