//! [`SessionAuthority`]: the only place sessions come from.
//!
//! # The boundary
//!
//! A human [`Actor`](crate::Actor) exists only as the product of a
//! [`Session`], and every function that returns a `Session` is a method of
//! `SessionAuthority`. There is one authority per [`SecurityService`]
//! ([`SecurityService::take_session_authority`] hands it out once), it cannot
//! be cloned, and it is meant to be owned by the desktop command layer: the
//! code that receives clicks and key presses from the real user.
//!
//! Nothing else in the process needs it. In particular the agent runtime, the
//! tool system, the MCP host and the bridge must never be given a reference to
//! it. They work with `Actor::Employee`, `Actor::System` and `Actor::Device`,
//! which they can build freely and which the permission rules keep away from
//! every human-only action.
//!
//! Integration rules for the command layer:
//!
//! * Take the authority at startup, before any agent code runs, and store it
//!   in command-layer state only.
//! * Per command: `authenticate(token)` -> `Session` -> `session.actor()` ->
//!   pass `&Actor` down. Drop both when the command returns.
//! * Never derive the token, the user id or the password from model output,
//!   tool results or files. They come from the UI process only.

use crate::actor::AuthStrength;
use crate::audit::{AuditEntry, AuditOutcome};
use crate::error::{SecurityError, SecurityResult};
use crate::ids::UserId;
use crate::password::{self, CredentialKind, NewCredential};
use crate::roles::{CompanyScope, Role};
use crate::secret::Secret;
use crate::service::SecurityService;
use crate::sessions::{AuthMode, Session, SessionToken};
use crate::users::{SecretSlot, User, UserStatus};
use aai_core::RiskLevel;
use serde::Serialize;
use serde_json::json;

/// Result of the first-run setup.
#[derive(Debug)]
pub struct Bootstrap {
    pub owner: User,
    pub mode: AuthMode,
    /// Present when a password was set. Show it to the user once; it cannot
    /// be retrieved again.
    pub recovery_code: Option<Secret<String>>,
}

/// A user as shown on the lock screen, before anyone is signed in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LoginCandidate {
    pub id: UserId,
    pub display_name: String,
    pub credential: CredentialKind,
}

/// Creates and verifies sessions. See the module documentation.
pub struct SessionAuthority {
    svc: SecurityService,
}

impl SessionAuthority {
    pub(crate) fn new(svc: SecurityService) -> Self {
        Self { svc }
    }

    /// The service this authority belongs to.
    pub fn service(&self) -> &SecurityService {
        &self.svc
    }

    /// True until the owner has been created.
    pub async fn needs_bootstrap(&self) -> SecurityResult<bool> {
        Ok(self.svc.inner.users.count().await? == 0)
    }

    /// First run: create the owner.
    ///
    /// With a credential the app lock is on (`AuthMode::Locked`) and a
    /// recovery code is returned. With `None` the installation is explicitly
    /// single-user without a password (`AuthMode::Unlocked`). Works exactly
    /// once: when any user exists it fails with `Conflict`.
    pub async fn bootstrap_owner(
        &self,
        display_name: &str,
        credential: Option<NewCredential>,
    ) -> SecurityResult<Bootstrap> {
        let inner = &self.svc.inner;
        if inner.users.count().await? != 0 {
            return Err(SecurityError::Conflict(
                "the owner account already exists".into(),
            ));
        }
        let mode = if credential.is_some() {
            AuthMode::Locked
        } else {
            AuthMode::Unlocked
        };
        let mut recovery_code = None;
        let mut recovery_hash = None;
        let mut stored = None;
        if let Some(c) = &credential {
            c.validate()?;
            stored = Some((
                c.kind(),
                password::hash_blocking(inner.params, c.secret().clone()).await?,
            ));
            let code = password::new_recovery_code()?;
            recovery_hash = Some(
                password::hash_blocking(
                    inner.params,
                    password::normalize_recovery_code(code.expose()),
                )
                .await?,
            );
            recovery_code = Some(code);
        }
        let name = crate::users::validate_name(display_name)?;
        // Audit first: if the trail cannot be written, no owner is created.
        inner
            .audit
            .record(
                AuditEntry::custom(
                    crate::actor::ActorRef::system(),
                    "auth.bootstrap_owner",
                    "user",
                    AuditOutcome::Allowed,
                )
                .with_risk(RiskLevel::Critical)
                .with_details(json!({ "display_name": name, "mode": mode })),
            )
            .await?;
        let now = inner.clock.now();
        // `only_if_empty`: two racing first runs cannot both create an owner.
        let owner = inner
            .users
            .insert(
                &name,
                Role::Owner,
                &CompanyScope::All,
                stored,
                recovery_hash,
                now,
                true,
            )
            .await?;
        self.svc.set_auth_mode(mode).await?;
        Ok(Bootstrap {
            owner,
            mode,
            recovery_code,
        })
    }

    /// `AuthMode::Unlocked` only: the owner's session, created at startup so
    /// that everything downstream runs on the same `Session` code path as a
    /// password login. Fails in `Locked` mode.
    pub async fn start_unlocked_session(&self) -> SecurityResult<(Session, SessionToken)> {
        let inner = &self.svc.inner;
        if self.svc.auth_mode().await? != Some(AuthMode::Unlocked) {
            return Err(SecurityError::Denied(
                "the app lock is on; sign in with a password".into(),
            ));
        }
        let owners: Vec<User> = inner
            .users
            .list()
            .await?
            .into_iter()
            .filter(|u| u.role == Role::Owner && u.status == UserStatus::Active)
            .collect();
        let [owner] = owners.as_slice() else {
            return Err(SecurityError::Conflict(
                "unlocked mode needs exactly one active owner".into(),
            ));
        };
        let policy = self.svc.policy().await?;
        // One unlocked session at a time: a new start ends the previous one.
        inner
            .sessions
            .revoke_user(
                owner.id,
                None,
                "superseded by a new unlocked session",
                inner.clock.now(),
            )
            .await?;
        let (session, token) = inner
            .sessions
            .create(
                owner,
                AuthStrength::Unlocked,
                &policy.session,
                inner.clock.now(),
            )
            .await?;
        inner
            .audit
            .record(
                AuditEntry::custom(
                    &session.actor(),
                    "auth.session_start",
                    "session",
                    AuditOutcome::Allowed,
                )
                .with_resource_id(session.id().to_string())
                .with_risk(RiskLevel::Medium)
                .with_details(json!({ "mode": AuthMode::Unlocked })),
            )
            .await?;
        Ok((session, token))
    }

    /// Who can sign in, for the lock screen. Active users with a credential.
    pub async fn login_candidates(&self) -> SecurityResult<Vec<LoginCandidate>> {
        Ok(self
            .svc
            .inner
            .users
            .list()
            .await?
            .into_iter()
            .filter(|u| u.status == UserStatus::Active)
            .filter_map(|u| {
                Some(LoginCandidate {
                    id: u.id,
                    display_name: u.display_name,
                    credential: u.credential?,
                })
            })
            .collect())
    }

    /// Sign in with a password or PIN.
    ///
    /// Errors: `InvalidCredentials` (wrong secret or unknown/disabled user;
    /// the two are not distinguished) or `LockedOut`. Every attempt is audited.
    pub async fn login(
        &self,
        user: UserId,
        secret: &Secret<String>,
    ) -> SecurityResult<(Session, SessionToken)> {
        let inner = &self.svc.inner;
        if self.svc.auth_mode().await? != Some(AuthMode::Locked) {
            return Err(SecurityError::Denied(
                "password sign-in is not enabled".into(),
            ));
        }
        let policy = self.svc.policy().await?;
        let now = inner.clock.now();
        if let Err(e) = inner
            .users
            .verify_secret(
                user,
                SecretSlot::Password,
                secret,
                inner.params,
                &policy.lockout,
                now,
            )
            .await
        {
            self.record_failed_attempt("auth.login", user, &e).await?;
            return Err(e);
        }
        let account = inner.users.require(user).await?;
        let (session, token) = inner
            .sessions
            .create(&account, AuthStrength::Password, &policy.session, now)
            .await?;
        inner
            .audit
            .record(
                AuditEntry::custom(
                    &session.actor(),
                    "auth.login",
                    "session",
                    AuditOutcome::Allowed,
                )
                .with_resource_id(session.id().to_string())
                .with_risk(RiskLevel::Medium),
            )
            .await?;
        Ok((session, token))
    }

    /// Turn the token a command presented into a [`Session`]. Call this for
    /// every command; do not cache the result.
    pub async fn authenticate(&self, token: &SessionToken) -> SecurityResult<Session> {
        let inner = &self.svc.inner;
        let policy = self.svc.policy().await?;
        inner
            .sessions
            .authenticate(token, &policy.session, inner.clock.now())
            .await
    }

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

    /// Failed sign-in attempts have no session, hence no human actor: they
    /// are recorded as observed by the system, with the targeted user as the
    /// resource.
    async fn record_failed_attempt(
        &self,
        action: &str,
        user: UserId,
        error: &SecurityError,
    ) -> SecurityResult<()> {
        let outcome = if matches!(error, SecurityError::LockedOut { .. }) {
            AuditOutcome::Denied
        } else {
            AuditOutcome::Failed
        };
        self.svc
            .inner
            .audit
            .record(
                AuditEntry::custom(crate::actor::ActorRef::system(), action, "user", outcome)
                    .with_resource_id(user.to_string())
                    .with_risk(RiskLevel::Medium)
                    .with_reason(error.to_string()),
            )
            .await?;
        Ok(())
    }
}
