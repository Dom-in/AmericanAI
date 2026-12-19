#![allow(clippy::field_reassign_with_default)] // "the default, except ..." reads best as mutation

//! Crate-level tests. They live inside the crate (not in `tests/`) because
//! they need two things that are deliberately not public: cheap Argon2
//! parameters, and `HumanActor::new` for the pure authorisation tests.

mod approvals;
mod audit;
mod authz;
mod owner_channel;
mod policy;
mod redact;
mod sessions;
mod users;

use crate::actor::{Actor, AuthStrength, HumanActor};
use crate::clock::{Clock, ManualClock};
use crate::ids::{SessionId, UserId};
use crate::keys::MemoryKeyProvider;
use crate::password::NewCredential;
use crate::roles::{CompanyScope, Role};
use crate::secret::Secret;
use crate::sessions::{Session, SessionToken};
use crate::users::{NewUser, User};
use crate::{SecurityService, SessionAuthority};
use aai_core::EventBus;
use aai_storage::Db;
use chrono::{DateTime, TimeZone, Utc};
use std::sync::Arc;

pub(crate) const OWNER_PW: &str = "owner-Passw0rd-long";

pub(crate) fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 6, 1, 9, 0, 0)
        .single()
        .expect("valid date")
}

pub(crate) struct Env {
    pub db: Db,
    pub bus: EventBus,
    pub clock: ManualClock,
    pub keys: Arc<MemoryKeyProvider>,
    pub svc: SecurityService,
    pub authority: SessionAuthority,
}

pub(crate) async fn env() -> Env {
    let db = Db::open_in_memory().await.expect("in-memory database");
    let bus = EventBus::new(64);
    let clock = ManualClock::new(t0());
    let keys = Arc::new(MemoryKeyProvider::new());
    let svc = SecurityService::for_tests(
        db.clone(),
        bus.clone(),
        keys.clone(),
        Arc::new(clock.clone()),
    );
    let authority = svc.take_session_authority().expect("first take");
    Env {
        db,
        bus,
        clock,
        keys,
        svc,
        authority,
    }
}

pub(crate) fn pw(s: &str) -> Secret<String> {
    Secret::new(s.to_string())
}

impl Env {
    pub fn now(&self) -> DateTime<Utc> {
        self.clock.now()
    }

    /// Bootstrap a password-protected owner and sign them in.
    pub async fn locked_owner(&self) -> (User, Session, SessionToken) {
        let boot = self
            .authority
            .bootstrap_owner("Olivia Owner", Some(NewCredential::password(OWNER_PW)))
            .await
            .expect("bootstrap");
        let (session, token) = self
            .authority
            .login(boot.owner.id, &pw(OWNER_PW))
            .await
            .expect("owner login");
        (boot.owner, session, token)
    }

    /// Create a user as `by` (password is `<name>-Passw0rd`).
    pub async fn add_user(&self, by: &Actor, name: &str, role: Role, scope: CompanyScope) -> User {
        self.svc
            .create_user(
                by,
                NewUser {
                    display_name: name.into(),
                    role,
                    scope,
                    credential: NewCredential::password(user_pw(name)),
                },
            )
            .await
            .expect("create user")
    }

    pub async fn login(&self, user: &User) -> (Session, SessionToken) {
        self.authority
            .login(user.id, &pw(&user_pw(&user.display_name)))
            .await
            .expect("login")
    }

    /// Run SQL the way someone editing the database file would: with the
    /// append-only triggers removed first.
    pub async fn tamper(&self, sql: &'static str) {
        for trigger in ["security_audit_no_update", "security_audit_no_delete"] {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "DROP TRIGGER IF EXISTS {trigger}"
            )))
            .execute(self.db.pool())
            .await
            .expect("drop trigger");
        }
        sqlx::query(sql)
            .execute(self.db.pool())
            .await
            .expect("tamper statement");
    }
}

pub(crate) fn user_pw(name: &str) -> String {
    format!("{name}-Passw0rd")
}

/// A human actor for the pure authorisation tests. Only possible inside the
/// crate; `actor.rs` holds the compile-fail proof that it is impossible outside.
pub(crate) fn human(
    role: Role,
    scope: CompanyScope,
    auth: AuthStrength,
    last_auth_at: DateTime<Utc>,
) -> Actor {
    Actor::Human(HumanActor::new(
        UserId::new(),
        SessionId::new(),
        role,
        scope,
        auth,
        last_auth_at,
    ))
}
