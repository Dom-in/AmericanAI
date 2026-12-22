//! AmericanAI human-side security.
//!
//! * [`Actor`]: who did something. A human actor can only come from a verified
//!   [`Session`]; see [`actor`] and [`authority`] for the boundary.
//! * Local users and roles ([`Role`], [`User`]), optional app lock with
//!   Argon2id passwords or PINs, lockout, sessions, re-authentication.
//! * [`authorize`]: one function over one permission table ([`MATRIX`]).
//! * [`AuditLog`]: append-only, hash-chained, MACed audit trail with redaction.
//! * [`SecurityPolicy`]: versioned settings, changeable only by an authorised human.
//! * Secret hygiene: [`redact`], [`redact_json`], [`find_secrets`], [`Secret`].
//! * [`SecurityService`] ties it together.
//! * [`GrantPolicy`]: scoped standing / per-run approval grants and the fixed
//!   hard-refused list for AI employees' tool calls (see [`grants`]).
//!
//! Tool permissions of AI employees are enforced in `aai-tools`; device
//! authentication is in `aai-bridge`. This crate depends on neither.
//!
//! The README states the threat model and, just as important, its limits.

pub mod actor;
pub mod approvals;
pub mod audit;
pub mod authority;
pub mod authz;
pub mod clock;
mod crypto;
pub mod error;
pub mod grants;
pub mod ids;
pub mod injection;
pub mod keys;
pub mod outgoing;
pub mod password;
pub mod policy;
pub mod redact;
pub mod roles;
pub mod secret;
mod service;
pub mod sessions;
pub mod users;
mod users_api;

#[cfg(test)]
mod tests;

pub use actor::{Actor, ActorKind, ActorRef, AuthStrength, HumanActor};
pub use approvals::{ApprovalDecision, ApproverRequirement, HeldAction, PermissionGrant, Verdict};
pub use audit::{
    AnchorStatus, AuditEntry, AuditLog, AuditOutcome, AuditPage, AuditQuery, AuditRecord,
    BreakKind, ChainBreak, ChainReport, LostEntry, SealedSegment, SegmentInfo,
    verify_segment_export,
};
pub use authority::{Bootstrap, LoginCandidate, SessionAuthority};
pub use authz::{Action, Cell, Decision, MATRIX, Resource, Row, authorize};
pub use clock::{Clock, ManualClock, SystemClock};
pub use error::{SecurityError, SecurityResult};
pub use grants::{GrantPolicy, GrantRequest, Outcome};
pub use ids::{AuditId, SegmentId, SessionId, UserId};
#[cfg(any(test, feature = "test-support"))]
pub use keys::MemoryKeyProvider;
pub use keys::{
    AUDIT_ANCHOR_NAME, AUDIT_KEY_NAME, KEY_NAMESPACE, KeyError, KeyProvider, SecretStoreKeyProvider,
};
pub use outgoing::{KnownSecrets, find_outgoing_secrets};
pub use password::{CredentialKind, NewCredential, PasswordParams};
pub use policy::{
    AgentAutonomy, EgressDefault, EgressPolicy, LockoutPolicy, PackageInstallPolicy, PolicyChange,
    PolicyVersion, RiskRequirement, RiskRequirements, SecurityPolicy, SessionPolicy,
};
pub use redact::{Confidence, Finding, find_secrets, is_sensitive_name, redact, redact_json};
pub use roles::{CompanyScope, Role};
pub use secret::{REDACTED, Secret};
pub use service::{SecurityService, StopReceipt};
pub use sessions::{AuthMode, Session, SessionInfo, SessionToken};
pub use users::{NewUser, User, UserStatus};
