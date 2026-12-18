//! User and session administration on [`SecurityService`].
//!
//! Every method takes the acting [`Actor`] (or [`Session`]) and authorises it
//! first. Non-human actors are refused by the permission rules, so an AI
//! employee can neither create users nor change roles, whatever it sends.

use crate::actor::Actor;
use crate::audit::{AuditEntry, AuditOutcome};
use crate::authz::{Action, Resource};
use crate::error::{SecurityError, SecurityResult};
use crate::ids::{SessionId, UserId};
use crate::password::{self, NewCredential};
use crate::roles::{CompanyScope, Role};
use crate::secret::Secret;
use crate::service::SecurityService;
use crate::sessions::{AuthMode, Session, SessionInfo};
use crate::users::{NewUser, SecretSlot, User, UserStatus};
use serde_json::json;

fn user_resource(user: &User) -> Resource {
    Resource::User {
        user: Some(user.id),
        role: user.role,
    }
}

impl SecurityService {
    /// All local users. Needs `UserView`.
    pub async fn list_users(&self, actor: &Actor) -> SecurityResult<Vec<User>> {
        self.require(actor, Action::UserView, &Resource::App)
            .await?;
        self.inner.users.list().await
    }

    /// One user. Needs `UserView`.
    pub async fn get_user(&self, actor: &Actor, id: UserId) -> SecurityResult<User> {
        self.require(actor, Action::UserView, &Resource::App)
            .await?;
        self.inner.users.require(id).await
    }

    /// Create an additional local user. Needs `UserManage` for the new role
    /// (admins create managers, members and viewers; owners create anyone).
    /// Only possible while the app lock is on: without passwords there is no
    /// telling users apart.
    pub async fn create_user(&self, actor: &Actor, new: NewUser) -> SecurityResult<User> {
        let resource = Resource::User {
            user: None,
            role: new.role,
        };
        self.require(actor, Action::UserManage, &resource).await?;
        if self.auth_mode().await? != Some(AuthMode::Locked) {
            return Err(SecurityError::Conflict(
                "additional users need the app lock; set a password for the owner first".into(),
            ));
        }
        new.credential.validate()?;
        crate::users::validate_name(&new.display_name)?;
        crate::users::validate_scope(new.role, &new.scope)?;
        let hash =
            password::hash_blocking(self.inner.params, new.credential.secret().clone()).await?;
        self.inner
            .audit
            .record(
                AuditEntry::new(actor, Action::UserManage, &resource, AuditOutcome::Allowed)
                    .with_details(json!({
                        "change": "create",
                        "display_name": new.display_name,
                        "role": new.role,
                        "scope": new.scope,
                    })),
            )
            .await?;
        let now = self.inner.clock.now();
        match self
            .inner
            .users
            .insert(
                &new.display_name,
                new.role,
                &new.scope,
                Some((new.credential.kind(), hash)),
                None,
                now,
                false,
            )
            .await
        {
            Ok(user) => Ok(user),
            Err(e) => {
                self.inner
                    .audit
                    .record(
                        AuditEntry::new(actor, Action::UserManage, &resource, AuditOutcome::Failed)
                            .with_reason(e.to_string())
                            .with_details(json!({ "change": "create" })),
                    )
                    .await?;
                Err(e)
            }
        }
    }

    /// Change a user's role and company scope. Needs `UserManage` for both the
    /// role the user has and the role they would get, so nobody can promote
    /// anyone (themselves included) to their own level or above. The last
    /// active owner cannot be demoted. The user's sessions are revoked.
    pub async fn set_user_role(
        &self,
        actor: &Actor,
        id: UserId,
        role: Role,
        scope: CompanyScope,
    ) -> SecurityResult<User> {
        let user = self.inner.users.require(id).await?;
        self.require(actor, Action::UserManage, &user_resource(&user))
            .await?;
        self.require(
            actor,
            Action::UserManage,
            &Resource::User {
                user: Some(id),
                role,
            },
        )
        .await?;
        crate::users::validate_scope(role, &scope)?;
        if user.role == Role::Owner && role != Role::Owner && user.status == UserStatus::Active {
            self.ensure_another_owner().await?;
        }
        self.inner
            .audit
            .record(
                AuditEntry::new(
                    actor,
                    Action::UserManage,
                    &user_resource(&user),
                    AuditOutcome::Allowed,
                )
                .with_details(json!({
                    "change": "role",
                    "old": { "role": user.role, "scope": user.scope },
                    "new": { "role": role, "scope": scope },
                })),
            )
            .await?;
        let now = self.inner.clock.now();
        self.inner
            .users
            .set_role_and_scope(id, role, &scope, now)
            .await?;
        self.inner
            .sessions
            .revoke_user(id, None, "role changed", now)
            .await?;
        self.inner.users.require(id).await
    }

    /// Disable a user: they can no longer sign in and their sessions end.
    /// The last active owner cannot be disabled.
    pub async fn disable_user(&self, actor: &Actor, id: UserId) -> SecurityResult<User> {
        let user = self.inner.users.require(id).await?;
        self.require(actor, Action::UserManage, &user_resource(&user))
            .await?;
        if user.role == Role::Owner && user.status == UserStatus::Active {
            self.ensure_another_owner().await?;
        }
        self.inner
            .audit
            .record(
                AuditEntry::new(
                    actor,
                    Action::UserManage,
                    &user_resource(&user),
                    AuditOutcome::Allowed,
                )
                .with_details(json!({ "change": "disable" })),
            )
            .await?;
        let now = self.inner.clock.now();
        self.inner
            .users
            .set_status(id, UserStatus::Disabled, now)
            .await?;
        self.inner
            .sessions
            .revoke_user(id, None, "user disabled", now)
            .await?;
        self.inner.users.require(id).await
    }

    /// Re-enable a disabled user.
    pub async fn enable_user(&self, actor: &Actor, id: UserId) -> SecurityResult<User> {
        let user = self.inner.users.require(id).await?;
        self.require(actor, Action::UserManage, &user_resource(&user))
            .await?;
        self.inner
            .audit
            .record(
                AuditEntry::new(
                    actor,
                    Action::UserManage,
                    &user_resource(&user),
                    AuditOutcome::Allowed,
                )
                .with_details(json!({ "change": "enable" })),
            )
            .await?;
        self.inner
            .users
            .set_status(id, UserStatus::Active, self.inner.clock.now())
            .await?;
        self.inner.users.require(id).await
    }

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

    async fn authorize_session_admin(&self, actor: &Actor, target: UserId) -> SecurityResult<()> {
        if actor.human().is_some_and(|h| h.user_id() == target) {
            // Ending one's own sessions is always allowed for a live session.
            return self.require(actor, Action::UserView, &Resource::App).await;
        }
        let user = self.inner.users.require(target).await?;
        self.require(actor, Action::UserManage, &user_resource(&user))
            .await
    }

    async fn ensure_another_owner(&self) -> SecurityResult<()> {
        if self.inner.users.count_active(Some(Role::Owner)).await? <= 1 {
            return Err(SecurityError::Conflict(
                "this is the last active owner; make someone else an owner first".into(),
            ));
        }
        Ok(())
    }
}
