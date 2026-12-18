//! Authorisation checks and the emergency stop.

use super::*;

impl SecurityService {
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
}
