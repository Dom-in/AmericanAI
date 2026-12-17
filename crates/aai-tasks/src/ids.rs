//! Identifiers for the entities this crate owns beyond the ones defined in
//! `aai_core::id`. Same shape as the core ids: UUIDv7, transparent in JSON.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

macro_rules! local_id {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub uuid::Uuid);

        impl $name {
            /// Generate a fresh, time-ordered id.
            pub fn new() -> Self { Self(uuid::Uuid::now_v7()) }
        }

        impl Default for $name {
            fn default() -> Self { Self::new() }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { self.0.fmt(f) }
        }

        impl FromStr for $name {
            type Err = uuid::Error;
            fn from_str(s: &str) -> Result<Self, Self::Err> { uuid::Uuid::parse_str(s).map(Self) }
        }
    )*};
}

local_id!(
    /// A milestone on a company's roadmap.
    MilestoneId,
    /// A company-defined Kanban column.
    CustomStatusId,
    /// A saved task view (filter + sort + layout).
    SavedViewId,
    /// A link from a task to a file, commit, pull request, URL or run.
    LinkId,
);
