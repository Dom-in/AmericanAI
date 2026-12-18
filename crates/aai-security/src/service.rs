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

    // ---------------------------------------------------------------- policy

    /// The security policy in force.
    pub async fn policy(&self) -> SecurityResult<SecurityPolicy> {
        Ok(self.inner.policies.current().await?.policy)
    }

    /// The policy in force with its version and author.
    pub async fn policy_version(&self) -> SecurityResult<PolicyVersion> {
        self.inner.policies.current().await
    }

    /// Earlier versions, newest first. Needs `PolicyView`.
    pub async fn policy_history(
        &self,
        actor: &Actor,
        limit: i64,
    ) -> SecurityResult<Vec<PolicyVersion>> {
        self.require(actor, Action::PolicyView, &Resource::Policy)
            .await?;
        self.inner.policies.history(limit).await
    }

    /// Replace the security policy.
    ///
    /// Only an authorised human can do this (`PolicyChange`: owners, within
    /// the re-authentication window). The change is validated, audited with
    /// every changed setting (old and new value), stored as a new version and
    /// announced as `SettingsChanged`. A policy identical to the current one
    /// is a no-op.
    pub async fn set_policy(
        &self,
        actor: &Actor,
        new: SecurityPolicy,
        reason: &str,
    ) -> SecurityResult<PolicyVersion> {
        self.require(actor, Action::PolicyChange, &Resource::Policy)
            .await?;
        new.validate()?;
        let current = self.inner.policies.current().await?;
        let changes = policy::diff(&current.policy, &new)?;
        if changes.is_empty() {
            return Ok(current);
        }
        let next = current.version + 1;
        self.inner
            .audit
            .record(
                AuditEntry::new(actor, Action::PolicyChange, &Resource::Policy, AuditOutcome::Allowed)
                    .with_reason(reason)
                    .with_details(json!({ "from_version": current.version, "to_version": next, "changes": changes })),
            )
            .await?;
        let at = self.inner.clock.now();
        if let Err(e) = self
            .inner
            .policies
            .insert(current.version, &new, &actor.to_ref(), at, reason)
            .await
        {
            self.inner
                .audit
                .record(
                    AuditEntry::new(
                        actor,
                        Action::PolicyChange,
                        &Resource::Policy,
                        AuditOutcome::Failed,
                    )
                    .with_reason(format!("version {next} was not stored: {e}")),
                )
                .await?;
            return Err(e);
        }
        self.inner.bus.publish(Event::new(
            EventKind::SettingsChanged,
            format!("Security policy changed (version {next})"),
            json!({ "source": SELF_SOURCE, "setting": "security_policy", "version": next }),
        ));
        self.inner.policies.current().await
    }

    /// As [`SecurityService::set_policy`], from an untyped document (what the
    /// UI sends).
    ///
    /// Who is acting comes from `actor` and from nowhere else. The document is
    /// parsed strictly (`deny_unknown_fields`): it cannot carry an author, a
    /// role or an approval, and anything of that sort makes it invalid.
    pub async fn set_policy_from_json(
        &self,
        actor: &Actor,
        document: &Value,
        reason: &str,
    ) -> SecurityResult<PolicyVersion> {
        // Authorise before parsing: an unauthorised caller learns nothing
        // about what a valid document looks like, and the refusal is audited.
        self.require(actor, Action::PolicyChange, &Resource::Policy)
            .await?;
        let new: SecurityPolicy = serde_json::from_value(document.clone())
            .map_err(|e| SecurityError::Invalid(format!("not a security policy document: {e}")))?;
        self.set_policy(actor, new, reason).await
    }

    // --------------------------------------------------------- authorisation

    /// Decide whether `actor` may perform `action` on `resource` right now.
    ///
    /// Adds two things to the pure [`crate::authorize`]: the policy in force,
    /// and a check that the session behind a human actor is still live, so an
    /// actor value kept from an earlier command stops working when its
    /// session ends or is revoked.
    ///
    /// The emergency stop is answered before anything is read from the
    /// database: a storage problem cannot stand in the way of stopping.
    pub async fn authorize(
        &self,
        actor: &Actor,
        action: Action,
        resource: &Resource,
    ) -> SecurityResult<Decision> {
        if action == Action::EmergencyStop && matches!(actor, Actor::Human(_) | Actor::System) {
            return Ok(Decision::Allow);
        }
        let policy = self.policy().await?;
        let now = self.inner.clock.now();
        if let Actor::Human(h) = actor
            && !self
                .inner
                .sessions
                .is_live(h.session_id(), &policy.session, now)
                .await?
        {
            return Ok(Decision::Deny {
                reason: "the session has ended; sign in again".into(),
            });
        }
        Ok(authz::authorize(&policy, now, actor, action, resource))
    }

    /// [`SecurityService::authorize`] as a `Result`. Every refusal is written
    /// to the audit trail; an allowed check writes nothing (use
    /// [`SecurityService::require_and_record`] when the action itself should
    /// be on record).
    pub async fn require(
        &self,
        actor: &Actor,
        action: Action,
        resource: &Resource,
    ) -> SecurityResult<()> {
        let decision = self.authorize(actor, action, resource).await?;
        let (reason, err) = match decision {
            Decision::Allow => return Ok(()),
            Decision::Deny { reason } => (reason.clone(), SecurityError::Denied(reason)),
            Decision::RequiresApproval { by } => (
                format!("requires approval by {by}"),
                SecurityError::RequiresApproval {
                    by,
                    action: action.as_str().to_string(),
                },
            ),
            Decision::RequiresReauth => (
                "re-authentication required".to_string(),
                SecurityError::RequiresReauth,
            ),
        };
        self.inner
            .audit
            .record(
                AuditEntry::new(actor, action, resource, AuditOutcome::Denied).with_reason(reason),
            )
            .await?;
        Err(err)
    }

    /// Authorise and, when allowed, record the action with `details` before
    /// the caller carries it out. Returns the audit row. If the action then
    /// fails, record a second entry with [`AuditOutcome::Failed`].
    pub async fn require_and_record(
        &self,
        actor: &Actor,
        action: Action,
        resource: &Resource,
        details: Value,
    ) -> SecurityResult<AuditRecord> {
        self.require(actor, action, resource).await?;
        self.inner
            .audit
            .record(
                AuditEntry::new(actor, action, resource, AuditOutcome::Allowed)
                    .with_details(details),
            )
            .await
    }

    /// Put an emergency stop on record. **Never fails and never refuses.**
    ///
    /// `session` is the signed-in user, or `None` when the stop comes from
    /// the lock screen or a system watchdog (recorded as `System`). The caller
    /// engages the actual stop (`AppCore::set_emergency_stop`) regardless of
    /// what this returns, and should do so *before* calling this.
    pub async fn record_emergency_stop(
        &self,
        session: Option<&Session>,
        reason: &str,
    ) -> StopReceipt {
        let actor = session.map(Session::actor).unwrap_or(Actor::System);
        let mut entry = AuditEntry::new(
            &actor,
            Action::EmergencyStop,
            &Resource::App,
            AuditOutcome::Allowed,
        )
        .with_reason(reason);
        if session.is_none() {
            entry = entry.with_details(json!({ "origin": "no session (lock screen or system)" }));
        }
        match self.inner.audit.record(entry).await {
            Ok(record) => StopReceipt {
                decision: Decision::Allow,
                recorded: Some(record),
                audit_error: None,
            },
            Err(e) => {
                tracing::error!(error = %e, "emergency stop could not be written to the audit trail");
                StopReceipt {
                    decision: Decision::Allow,
                    recorded: None,
                    audit_error: Some(e.to_string()),
                }
            }
        }
    }

    // ----------------------------------------------------------------- audit

    /// A page of the audit trail for a user. Needs `AuditView`; a user limited
    /// to certain companies must name one of them in `query.company_id`.
    pub async fn query_audit(
        &self,
        actor: &Actor,
        query: &AuditQuery,
    ) -> SecurityResult<AuditPage> {
        self.require(
            actor,
            Action::AuditView,
            &Resource::AuditLog {
                company: query.company_id,
            },
        )
        .await?;
        self.inner.audit.query(query).await
    }

    /// Export matching entries as JSON. Needs `AuditExport`; the export is itself audited.
    pub async fn export_audit_json(
        &self,
        actor: &Actor,
        query: &AuditQuery,
    ) -> SecurityResult<String> {
        self.require_and_record(
            actor,
            Action::AuditExport,
            &Resource::AuditLog {
                company: query.company_id,
            },
            json!({ "format": "json" }),
        )
        .await?;
        self.inner.audit.export_json(query).await
    }

    /// Export matching entries as CSV. Needs `AuditExport`; the export is itself audited.
    pub async fn export_audit_csv(
        &self,
        actor: &Actor,
        query: &AuditQuery,
    ) -> SecurityResult<String> {
        self.require_and_record(
            actor,
            Action::AuditExport,
            &Resource::AuditLog {
                company: query.company_id,
            },
            json!({ "format": "csv" }),
        )
        .await?;
        self.inner.audit.export_csv(query).await
    }

    /// Seal the oldest unsealed rows up to `through_seq` into an archive
    /// segment. Needs `AuditArchive`. Deletes nothing.
    pub async fn seal_audit_segment(
        &self,
        actor: &Actor,
        through_seq: i64,
    ) -> SecurityResult<SealedSegment> {
        let resource = Resource::AuditLog { company: None };
        self.require(actor, Action::AuditArchive, &resource).await?;
        let sealed = self
            .inner
            .audit
            .seal_segment(through_seq, &actor.to_ref())
            .await?;
        self.inner
            .audit
            .record(
                AuditEntry::new(
                    actor,
                    Action::AuditArchive,
                    &resource,
                    AuditOutcome::Allowed,
                )
                .with_details(json!({
                    "step": "seal",
                    "segment_id": sealed.info.id,
                    "first_seq": sealed.info.first_seq,
                    "last_seq": sealed.info.last_seq,
                    "export_sha256": sealed.info.export_sha256,
                })),
            )
            .await?;
        Ok(sealed)
    }

    /// Remove the rows of a sealed segment after its export was stored.
    /// Needs `AuditArchive` and the SHA-256 of the stored export.
    pub async fn prune_audit_segment(
        &self,
        actor: &Actor,
        segment: SegmentId,
        export_sha256: &str,
    ) -> SecurityResult<u64> {
        let resource = Resource::AuditLog { company: None };
        self.require(actor, Action::AuditArchive, &resource).await?;
        self.inner
            .audit
            .record(
                AuditEntry::new(
                    actor,
                    Action::AuditArchive,
                    &resource,
                    AuditOutcome::Allowed,
                )
                .with_details(json!({ "step": "prune", "segment_id": segment })),
            )
            .await?;
        match self.inner.audit.prune_segment(segment, export_sha256).await {
            Ok(n) => Ok(n),
            Err(e) => {
                self.inner
                    .audit
                    .record(
                        AuditEntry::new(
                            actor,
                            Action::AuditArchive,
                            &resource,
                            AuditOutcome::Failed,
                        )
                        .with_reason(e.to_string())
                        .with_details(json!({ "step": "prune", "segment_id": segment })),
                    )
                    .await?;
                Err(e)
            }
        }
    }
}
