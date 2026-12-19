//! Reading and changing the security policy.

use super::*;

impl SecurityService {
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
}
