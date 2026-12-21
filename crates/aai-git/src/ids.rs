//! Typed identifiers owned by this crate (same shape as `aai_core::id`).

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
    /// A connection to a Git hosting provider (distinct from model-provider accounts).
    GitAccountId,
    /// A repository connected to a project.
    RepositoryId,
    WorktreeId,
    TraceId,
    WatchId,
    ClaimId,
    /// The pull request prepared for one task branch.
    ProposalId,
);

/// Parse an id column, reporting corruption instead of defaulting.
pub(crate) fn parse_id<T: FromStr>(s: &str, what: &str) -> Result<T, aai_storage::StorageError> {
    s.parse()
        .map_err(|_| aai_storage::StorageError::Corrupt(format!("{what} id {s:?}")))
}

pub(crate) fn parse_opt_id<T: FromStr>(
    s: Option<String>,
    what: &str,
) -> Result<Option<T>, aai_storage::StorageError> {
    s.map(|s| parse_id(&s, what)).transpose()
}

/// Serialize a unit-variant enum to its serde string (`snake_case`) for a TEXT column.
pub(crate) fn enum_str<T: Serialize>(v: &T) -> Result<String, aai_storage::StorageError> {
    match serde_json::to_value(v)? {
        serde_json::Value::String(s) => Ok(s),
        other => Err(aai_storage::StorageError::Corrupt(format!(
            "enum did not serialize to a string: {other}"
        ))),
    }
}

pub(crate) fn enum_parse<T: serde::de::DeserializeOwned>(
    s: String,
) -> Result<T, aai_storage::StorageError> {
    Ok(serde_json::from_value(serde_json::Value::String(s))?)
}
