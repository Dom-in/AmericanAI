//! The owner's paired phone (aai-ownerlink): a human actor for one decision.
//!
//! The owner link has already checked that a button press came from the one
//! paired sender, carried an unused, unexpired token and belongs to that
//! approval. Pairing itself needed a verified person at the desk. What is
//! left is to say *who* decides: the owner, through a channel that is
//! weaker than the desk. So the actor made here:
//!
//! * belongs to the one active owner (with several owners nothing is made);
//! * has [`AuthStrength::PairedChannel`], which the permission check limits
//!   to deciding held actions below Critical (see `authz::paired_channel_may`);
//! * stands on a real, audited session row, so `authorize` sees a live
//!   session, but that session has no token anyone could present again;
//! * should be ended with [`SessionAuthority::end_owner_channel_actor`] as
//!   soon as the decision is applied. If that is missed, the idle limit ends it.

use super::*;
use crate::actor::Actor;

/// Channels that may stand behind an owner-channel actor.
const CHANNELS: &[&str] = &["telegram", "phone_app"];
/// The owner link's salted sender digests are 64 hex characters.
const MAX_SENDER_HASH: usize = 128;

impl SessionAuthority {
    /// The owner, deciding from the paired `channel` (`telegram`,
    /// `phone_app`). `sender_hash` is the owner link's salted digest of the
    /// sender; it is recorded in the audit trail, never a raw chat id.
    pub async fn owner_channel_actor(
        &self,
        channel: &str,
        sender_hash: &str,
    ) -> SecurityResult<Actor> {
        if !CHANNELS.contains(&channel) {
            return Err(SecurityError::Invalid(format!(
                "{channel:?} is not an owner channel"
            )));
        }
        if sender_hash.is_empty()
            || sender_hash.len() > MAX_SENDER_HASH
            || !sender_hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(SecurityError::Invalid(
                "the sender digest is not valid".into(),
            ));
        }
        let inner = &self.svc.inner;
        let owners: Vec<User> = inner
            .users
            .list()
            .await?
            .into_iter()
            .filter(|u| u.role == Role::Owner && u.status == UserStatus::Active)
            .collect();
        let [owner] = owners.as_slice() else {
            return Err(SecurityError::Denied(
                "phone decisions need exactly one active owner".into(),
            ));
        };
        let policy = self.svc.policy().await?;
        let now = inner.clock.now();
        // The token is dropped here: nobody can present this session again.
        let (session, _token) = inner
            .sessions
            .create(owner, AuthStrength::PairedChannel, &policy.session, now)
            .await?;
        let actor = session.actor();
        let audited = inner
            .audit
            .record(
                AuditEntry::custom(
                    &actor,
                    "auth.owner_channel_session",
                    "session",
                    AuditOutcome::Allowed,
                )
                .with_resource_id(session.id().to_string())
                .with_risk(RiskLevel::Medium)
                .with_details(json!({ "channel": channel, "sender_hash": sender_hash })),
            )
            .await;
        if let Err(e) = audited {
            // Not on record: the session must not be usable either.
            inner
                .sessions
                .revoke(session.id(), "not audited", now)
                .await?;
            return Err(e);
        }
        Ok(actor)
    }

    /// End the session behind an owner-channel actor. Anything else is refused,
    /// so this cannot be used to sign the desk out.
    pub async fn end_owner_channel_actor(&self, actor: &Actor) -> SecurityResult<()> {
        let Some(human) = actor.human() else {
            return Err(SecurityError::Invalid("not an owner-channel actor".into()));
        };
        if human.auth() != AuthStrength::PairedChannel {
            return Err(SecurityError::Invalid("not an owner-channel actor".into()));
        }
        let inner = &self.svc.inner;
        inner
            .sessions
            .revoke(
                human.session_id(),
                "phone decision applied",
                inner.clock.now(),
            )
            .await?;
        Ok(())
    }
}
