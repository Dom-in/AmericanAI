//! Identifiers owned by this crate.
//!
//! Same scheme as `aai_core::id` (UUIDv7, transparent serde). `UserId` belongs
//! in `aai-core` next to `EmployeeId`; it lives here only because this crate
//! may not edit `aai-core`.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

macro_rules! typed_id {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            /// Generate a fresh, time-ordered id.
            pub fn new() -> Self { Self(Uuid::now_v7()) }
            pub fn as_uuid(&self) -> Uuid { self.0 }
        }

        impl Default for $name {
            fn default() -> Self { Self::new() }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { self.0.fmt(f) }
        }

        impl FromStr for $name {
            type Err = uuid::Error;
            fn from_str(s: &str) -> Result<Self, Self::Err> { Uuid::parse_str(s).map(Self) }
        }
    )*};
}

typed_id!(
    /// A local human user of this installation.
    UserId,
    /// A login session. Not secret: the secret is the session token.
    SessionId,
    /// One row of the audit trail.
    AuditId,
    /// One sealed archive segment of the audit trail.
    SegmentId,
);
