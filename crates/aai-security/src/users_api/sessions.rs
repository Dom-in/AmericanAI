//! Session listing and revocation, and the app lock.

use super::*;

impl SecurityService {
    /// Sessions of one user, or of everyone. A user may list their own;
    /// listing others' needs `UserManage` for that user (or for owners when
    /// listing everyone).
    pub async fn list_sessions(
        &self,
        actor: &Actor,
        user: Option<UserId>,
        only_live: bool,
    ) -> SecurityResult<Vec<SessionInfo>> {
        let own = matches!((actor.human(), user), (Some(h), Some(u)) if h.user_id() == u);
        if own {
            // Still checked, so that an ended session cannot list anything.
            self.require(actor, Action::UserView, &Resource::App)
                .await?;
        } else {
            let resource = match user {
                Some(u) => user_resource(&self.inner.users.require(u).await?),
                None => Resource::User {
                    user: None,
                    role: Role::Owner,
                },
            };
            self.require(actor, Action::UserManage, &resource).await?;
        }
        self.inner.sessions.list(user, only_live).await
    }

    /// Revoke one session. A user may revoke their own sessions; revoking
    /// someone else's needs `UserManage` for that user.
    pub async fn revoke_session(&self, actor: &Actor, id: SessionId) -> SecurityResult<()> {
        let info = self
            .inner
            .sessions
            .get_info(id)
            .await?
            .ok_or_else(|| SecurityError::not_found("session", id))?;
        self.authorize_session_admin(actor, info.user_id).await?;
        self.inner
            .audit
            .record(
                AuditEntry::custom(
                    actor,
                    "auth.session_revoke",
                    "session",
                    AuditOutcome::Allowed,
                )
                .with_resource_id(id.to_string())
                .with_risk(aai_core::RiskLevel::Medium)
                .with_details(json!({ "user_id": info.user_id })),
            )
            .await?;
        self.inner
            .sessions
            .revoke(id, "revoked", self.inner.clock.now())
            .await?;
        Ok(())
    }

    /// Revoke every session of one user ("sign out everywhere"). Returns how many.
    pub async fn revoke_user_sessions(&self, actor: &Actor, user: UserId) -> SecurityResult<u64> {
        self.authorize_session_admin(actor, user).await?;
        self.inner
            .audit
            .record(
                AuditEntry::custom(
                    actor,
                    "auth.session_revoke_all",
                    "user",
                    AuditOutcome::Allowed,
                )
                .with_resource_id(user.to_string())
                .with_risk(aai_core::RiskLevel::Medium),
            )
            .await?;
        self.inner
            .sessions
            .revoke_user(user, None, "all sessions revoked", self.inner.clock.now())
            .await
    }

    /// Turn the app lock on: give the owner a password or PIN. Needs
    /// `AppLockChange` (owners). Returns the recovery code, shown once. Every
    /// session ends; the owner signs in with the new password.
    pub async fn enable_app_lock(
        &self,
        session: &Session,
        credential: NewCredential,
    ) -> SecurityResult<Secret<String>> {
        let actor = session.actor();
        self.require(&actor, Action::AppLockChange, &Resource::App)
            .await?;
        if self.auth_mode().await? == Some(AuthMode::Locked) {
            return Err(SecurityError::Conflict("the app lock is already on".into()));
        }
        credential.validate()?;
        let hash = password::hash_blocking(self.inner.params, credential.secret().clone()).await?;
        let code = password::new_recovery_code()?;
        let code_hash = password::hash_blocking(
            self.inner.params,
            password::normalize_recovery_code(code.expose()),
        )
        .await?;
        self.inner
            .audit
            .record(
                AuditEntry::new(&actor, Action::AppLockChange, &Resource::App, AuditOutcome::Allowed)
                    .with_details(json!({ "old": AuthMode::Unlocked, "new": AuthMode::Locked, "credential_kind": credential.kind() })),
            )
            .await?;
        let now = self.inner.clock.now();
        self.inner
            .users
            .set_password(session.user_id(), credential.kind(), &hash, now)
            .await?;
        self.inner
            .users
            .set_recovery_hash(session.user_id(), Some(&code_hash), now)
            .await?;
        self.set_auth_mode(AuthMode::Locked).await?;
        self.inner
            .sessions
            .revoke_all("app lock enabled", now)
            .await?;
        Ok(code)
    }

    /// Turn the app lock off (`AuthMode::Unlocked`). Needs `AppLockChange`
    /// within the re-authentication window, and the acting owner must be the
    /// only active user: without passwords everyone at the keyboard is that
    /// owner. Passwords and recovery codes are deleted; every session ends.
    pub async fn disable_app_lock(&self, session: &Session) -> SecurityResult<()> {
        let actor = session.actor();
        self.require(&actor, Action::AppLockChange, &Resource::App)
            .await?;
        if self.auth_mode().await? != Some(AuthMode::Locked) {
            return Err(SecurityError::Conflict(
                "the app lock is already off".into(),
            ));
        }
        if self.inner.users.count_active(None).await? != 1 {
            return Err(SecurityError::Conflict(
                "disable every other user first: without the app lock there can be only the owner"
                    .into(),
            ));
        }
        self.inner
            .audit
            .record(
                AuditEntry::new(
                    &actor,
                    Action::AppLockChange,
                    &Resource::App,
                    AuditOutcome::Allowed,
                )
                .with_details(json!({ "old": AuthMode::Locked, "new": AuthMode::Unlocked })),
            )
            .await?;
        let now = self.inner.clock.now();
        self.inner
            .users
            .clear_credentials(session.user_id(), now)
            .await?;
        self.set_auth_mode(AuthMode::Unlocked).await?;
        self.inner
            .sessions
            .revoke_all("app lock disabled", now)
            .await?;
        Ok(())
    }
}
