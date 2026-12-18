//! Re-authentication, sign-out and recovery codes.

use super::*;

impl SessionAuthority {
    /// Re-enter the password for a live session, opening the
    /// re-authentication window for the most sensitive actions. A wrong
    /// password counts towards lockout.
    pub async fn reauthenticate(
        &self,
        token: &SessionToken,
        secret: &Secret<String>,
    ) -> SecurityResult<Session> {
        let inner = &self.svc.inner;
        let session = self.authenticate(token).await?;
        if session.auth() == AuthStrength::Unlocked {
            // Nothing to re-enter; unlocked sessions are never asked to.
            return Ok(session);
        }
        let policy = self.svc.policy().await?;
        let now = inner.clock.now();
        if let Err(e) = inner
            .users
            .verify_secret(
                session.user_id(),
                SecretSlot::Password,
                secret,
                inner.params,
                &policy.lockout,
                now,
            )
            .await
        {
            self.record_failed_attempt("auth.reauth", session.user_id(), &e)
                .await?;
            return Err(e);
        }
        inner
            .sessions
            .mark_reauthenticated(session.id(), now)
            .await?;
        inner
            .audit
            .record(
                AuditEntry::custom(
                    &session.actor(),
                    "auth.reauth",
                    "session",
                    AuditOutcome::Allowed,
                )
                .with_resource_id(session.id().to_string())
                .with_risk(RiskLevel::Medium),
            )
            .await?;
        self.authenticate(token).await
    }

    /// End the session the token belongs to. Unknown or already ended
    /// sessions are not an error.
    pub async fn logout(&self, token: &SessionToken) -> SecurityResult<()> {
        let inner = &self.svc.inner;
        let session = match self.authenticate(token).await {
            Ok(s) => s,
            Err(SecurityError::SessionInvalid(_)) => return Ok(()),
            Err(e) => return Err(e),
        };
        inner
            .audit
            .record(
                AuditEntry::custom(
                    &session.actor(),
                    "auth.logout",
                    "session",
                    AuditOutcome::Allowed,
                )
                .with_resource_id(session.id().to_string())
                .with_risk(RiskLevel::Low),
            )
            .await?;
        inner
            .sessions
            .revoke(session.id(), "logout", inner.clock.now())
            .await?;
        Ok(())
    }

    /// Forgotten password: set a new one with the recovery code.
    ///
    /// The code is single-use: on success it is replaced and the new code is
    /// returned (show it once). All of the user's sessions end. Wrong codes
    /// count towards the same lockout as wrong passwords.
    pub async fn recover_with_code(
        &self,
        user: UserId,
        code: &str,
        new: NewCredential,
    ) -> SecurityResult<Secret<String>> {
        let inner = &self.svc.inner;
        new.validate()?;
        let policy = self.svc.policy().await?;
        let now = inner.clock.now();
        let normalized = password::normalize_recovery_code(code);
        if let Err(e) = inner
            .users
            .verify_secret(
                user,
                SecretSlot::Recovery,
                &normalized,
                inner.params,
                &policy.lockout,
                now,
            )
            .await
        {
            self.record_failed_attempt("auth.recover", user, &e).await?;
            return Err(e);
        }
        let hash = password::hash_blocking(inner.params, new.secret().clone()).await?;
        let next_code = password::new_recovery_code()?;
        let next_hash = password::hash_blocking(
            inner.params,
            password::normalize_recovery_code(next_code.expose()),
        )
        .await?;
        inner
            .audit
            .record(
                AuditEntry::custom(
                    crate::actor::ActorRef::system(),
                    "auth.recover",
                    "user",
                    AuditOutcome::Allowed,
                )
                .with_resource_id(user.to_string())
                .with_risk(RiskLevel::Critical)
                .with_reason("password replaced using the recovery code")
                .with_details(json!({ "credential_kind": new.kind() })),
            )
            .await?;
        inner
            .users
            .set_password(user, new.kind(), &hash, now)
            .await?;
        inner
            .users
            .set_recovery_hash(user, Some(&next_hash), now)
            .await?;
        inner
            .sessions
            .revoke_user(user, None, "password recovered", now)
            .await?;
        Ok(next_code)
    }
}
