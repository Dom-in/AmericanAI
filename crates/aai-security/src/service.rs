//! [`SecurityService`]: the handle the rest of the application uses.
//!
//! Rule followed by every method here that changes something:
//! **authorise, then audit, then act.** If the audit entry cannot be written
//! the action is refused. The one exception is the emergency stop, which is
//! never blocked by anything.

use crate::actor::Actor;
use crate::audit::events::{SELF_SOURCE, spawn_event_recorder};
use crate::audit::{
    AuditEntry, AuditLog, AuditOutcome, AuditPage, AuditQuery, AuditRecord, SealedSegment,
};
use crate::authority::SessionAuthority;
use crate::authz::{self, Action, Decision, Resource};
use crate::clock::{Clock, SystemClock};
use crate::error::{SecurityError, SecurityResult};
use crate::ids::SegmentId;
use crate::keys::KeyProvider;
use crate::password::PasswordParams;
use crate::policy::{self, PolicyStore, PolicyVersion, SecurityPolicy};
use crate::sessions::{AuthMode, Session, SessionStore};
use crate::users::UserStore;
use aai_core::{Event, EventBus, EventKind};
use aai_storage::{Db, ts};
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::task::JoinHandle;

mod audit_trail;
mod authorize;
mod policy_api;

pub(crate) struct Inner {
    pub db: Db,
    pub bus: EventBus,
    pub clock: Arc<dyn Clock>,
    pub audit: AuditLog,
    pub users: UserStore,
    pub sessions: SessionStore,
    pub policies: PolicyStore,
    pub params: PasswordParams,
    authority_taken: AtomicBool,
}

/// Users, sessions, authorisation, policy and audit behind one cloneable handle.
#[derive(Clone)]
pub struct SecurityService {
    pub(crate) inner: Arc<Inner>,
}

/// What [`SecurityService::record_emergency_stop`] returns. The stop itself is
/// always allowed; this only says whether the audit entry could be written.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StopReceipt {
    /// Always [`Decision::Allow`].
    pub decision: Decision,
    pub recorded: Option<AuditRecord>,
    /// Why the audit entry is missing, if it is. Also logged at error level.
    pub audit_error: Option<String>,
}

impl SecurityService {
    /// Production constructor: wall clock, current Argon2id parameters.
    pub fn new(db: Db, bus: EventBus, keys: Arc<dyn KeyProvider>) -> Self {
        Self::build(
            db,
            bus,
            keys,
            Arc::new(SystemClock),
            PasswordParams::CURRENT,
        )
    }

    /// As [`SecurityService::new`] with an injected clock.
    pub fn with_clock(
        db: Db,
        bus: EventBus,
        keys: Arc<dyn KeyProvider>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self::build(db, bus, keys, clock, PasswordParams::CURRENT)
    }

    /// Fast (weak) password hashing for this crate's own tests.
    #[cfg(test)]
    pub(crate) fn for_tests(
        db: Db,
        bus: EventBus,
        keys: Arc<dyn KeyProvider>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self::build(db, bus, keys, clock, PasswordParams::TEST)
    }

    pub(crate) fn build(
        db: Db,
        bus: EventBus,
        keys: Arc<dyn KeyProvider>,
        clock: Arc<dyn Clock>,
        params: PasswordParams,
    ) -> Self {
        let pool = db.pool().clone();
        let users = UserStore::new(pool.clone());
        Self {
            inner: Arc::new(Inner {
                audit: AuditLog::new(pool.clone(), keys, clock.clone()),
                sessions: SessionStore::new(pool.clone(), users.clone()),
                policies: PolicyStore::new(pool),
                users,
                db,
                bus,
                clock,
                params,
                authority_taken: AtomicBool::new(false),
            }),
        }
    }

    /// The one handle that can create sessions, and therefore human actors.
    ///
    /// Returns `Some` exactly once per service (all clones share the flag).
    /// The desktop command layer takes it at startup and keeps it private;
    /// every other part of the process, including anything running on behalf
    /// of an AI employee, gets `None` and so has no way to sign a human in.
    pub fn take_session_authority(&self) -> Option<SessionAuthority> {
        if self.inner.authority_taken.swap(true, Ordering::SeqCst) {
            None
        } else {
            Some(SessionAuthority::new(self.clone()))
        }
    }

    /// The audit trail, for recording entries of other subsystems and for
    /// verification. Reading it on behalf of a user goes through
    /// [`SecurityService::query_audit`], which checks permission.
    pub fn audit(&self) -> &AuditLog {
        &self.inner.audit
    }

    /// Start copying security-relevant bus events into the audit trail.
    /// See [`crate::audit::events`] for the list.
    pub fn spawn_event_recorder(&self) -> JoinHandle<()> {
        spawn_event_recorder(self.inner.audit.clone(), &self.inner.bus)
    }

    /// Whether the app lock is on; `None` before the owner was created.
    pub async fn auth_mode(&self) -> SecurityResult<Option<AuthMode>> {
        let row: Option<(String,)> =
            sqlx::query_as("SELECT auth_mode FROM security_state WHERE id = 1")
                .fetch_optional(self.inner.db.pool())
                .await?;
        Ok(match row.as_ref().map(|r| r.0.as_str()) {
            None => None,
            Some("unlocked") => Some(AuthMode::Unlocked),
            Some("locked") => Some(AuthMode::Locked),
            Some(other) => {
                return Err(
                    aai_storage::StorageError::Corrupt(format!("auth mode {other:?}")).into(),
                );
            }
        })
    }

    pub(crate) async fn set_auth_mode(&self, mode: AuthMode) -> SecurityResult<()> {
        sqlx::query(
            "INSERT INTO security_state (id, auth_mode, updated_at) VALUES (1, ?1, ?2)
             ON CONFLICT(id) DO UPDATE SET auth_mode = excluded.auth_mode, updated_at = excluded.updated_at",
        )
        .bind(mode.as_str())
        .bind(ts(self.inner.clock.now()))
        .execute(self.inner.db.pool())
        .await?;
        Ok(())
    }
}
