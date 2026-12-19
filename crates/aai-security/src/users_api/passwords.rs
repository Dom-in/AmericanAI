//! Password resets, changes and recovery codes.

use super::*;

impl SecurityService {
    /// Set a new password or PIN for another user (they forgot theirs). Needs
    /// `UserManage` for that user. Clears their lock and recovery code and
    /// ends their sessions.
    pub async fn reset_password(
        &self,
        actor: &Actor,
        id: UserId,
        new: NewCredential,
    ) -> SecurityResult<()> {
        let user = self.inner.users.require(id).await?;
        self.require(actor, Action::UserManage, &user_resource(&user))
            .await?;
        new.validate()?;
        let hash = password::hash_blocking(self.inner.params, new.secret().clone()).await?;
        self.inner
            .audit
            .record(
                AuditEntry::new(
                    actor,
                    Action::UserManage,
                    &user_resource(&user),
                    AuditOutcome::Allowed,
                )
                .with_details(
                    json!({ "change": "reset_credential", "credential_kind": new.kind() }),
                ),
            )
            .await?;
        let now = self.inner.clock.now();
        self.inner
            .users
            .set_password(id, new.kind(), &hash, now)
            .await?;
        self.inner.users.set_recovery_hash(id, None, now).await?;
        self.inner
            .sessions
            .revoke_user(id, None, "password reset by an administrator", now)
            .await?;
        Ok(())
    }

    /// Change one's own password or PIN. The current one must be given (and
    /// counts towards lockout when wrong). Other sessions of the user end;
    /// this one stays.
    pub async fn change_own_password(
        &self,
        session: &Session,
        current: &Secret<String>,
        new: NewCredential,
    ) -> SecurityResult<()> {
        let actor = session.actor();
        let user = self.inner.users.require(session.user_id()).await?;
        let resource = user_resource(&user);
        new.validate()?;
        let policy = self.policy().await?;
        let now = self.inner.clock.now();
        if let Err(e) = self
            .inner
            .users
            .verify_secret(
                user.id,
                SecretSlot::Password,
                current,
                self.inner.params,
                &policy.lockout,
                now,
            )
            .await
        {
            self.inner
                .audit
                .record(
                    AuditEntry::custom(
                        &actor,
                        "auth.password_change",
                        "user",
                        AuditOutcome::Failed,
                    )
                    .with_resource_id(user.id.to_string())
                    .with_risk(aai_core::RiskLevel::High)
                    .with_reason(e.to_string()),
                )
                .await?;
            return Err(e);
        }
        let hash = password::hash_blocking(self.inner.params, new.secret().clone()).await?;
        self.inner
            .audit
            .record(
                AuditEntry::custom(
                    &actor,
                    "auth.password_change",
                    resource.kind(),
                    AuditOutcome::Allowed,
                )
                .with_resource_id(user.id.to_string())
                .with_risk(aai_core::RiskLevel::High)
                .with_details(json!({ "credential_kind": new.kind() })),
            )
            .await?;
        self.inner
            .users
            .set_password(user.id, new.kind(), &hash, now)
            .await?;
        self.inner
            .sessions
            .mark_reauthenticated(session.id(), now)
            .await?;
        self.inner
            .sessions
            .revoke_user(user.id, Some(session.id()), "password changed", now)
            .await?;
        Ok(())
    }

    /// Issue a new recovery code for the signed-in user, replacing any earlier
    /// one. The current password must be given. The code is returned once and
    /// stored only as a hash.
    pub async fn new_recovery_code(
        &self,
        session: &Session,
        current: &Secret<String>,
    ) -> SecurityResult<Secret<String>> {
        let actor = session.actor();
        let policy = self.policy().await?;
        let now = self.inner.clock.now();
        self.inner
            .users
            .verify_secret(
                session.user_id(),
                SecretSlot::Password,
                current,
                self.inner.params,
                &policy.lockout,
                now,
            )
            .await?;
        let code = password::new_recovery_code()?;
        let hash = password::hash_blocking(
            self.inner.params,
            password::normalize_recovery_code(code.expose()),
        )
        .await?;
        self.inner
            .audit
            .record(
                AuditEntry::custom(
                    &actor,
                    "auth.recovery_code_issued",
                    "user",
                    AuditOutcome::Allowed,
                )
                .with_resource_id(session.user_id().to_string())
                .with_risk(aai_core::RiskLevel::High),
            )
            .await?;
        self.inner
            .users
            .set_recovery_hash(session.user_id(), Some(&hash), now)
            .await?;
        Ok(code)
    }
}
