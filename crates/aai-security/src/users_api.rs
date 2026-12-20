//! User and session administration on [`SecurityService`].
//!
//! Every method takes the acting [`Actor`] (or [`Session`]) and authorises it
//! first. Non-human actors are refused by the permission rules, so an AI
//! employee can neither create users nor change roles, whatever it sends.

use crate::actor::{Actor, HumanActor};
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

mod passwords;
mod sessions;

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

    /// The name of the person acting. Their own, so it needs no right.
    pub async fn own_name(&self, person: &HumanActor) -> SecurityResult<String> {
        let user = self.inner.users.require(person.user_id()).await?;
        Ok(user.display_name)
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
