//! Human roles and company scope.

use aai_core::id::CompanyId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;

/// Roles of local human users, lowest to highest. The derived ordering is the
/// rank used when one role must be "at least" another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Read-only access to the companies in scope.
    Viewer,
    /// Day-to-day work: tasks and low/medium approvals.
    Member,
    /// Runs the companies in scope: staff, tasks, high-risk approvals.
    Manager,
    /// Administers the installation, except what is reserved for owners.
    Admin,
    /// Full control. The first user is an owner; there is always at least one.
    Owner,
}

impl Role {
    pub const ALL: [Role; 5] = [
        Role::Owner,
        Role::Admin,
        Role::Manager,
        Role::Member,
        Role::Viewer,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Role::Owner => "owner",
            Role::Admin => "admin",
            Role::Manager => "manager",
            Role::Member => "member",
            Role::Viewer => "viewer",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        Role::ALL.into_iter().find(|r| r.as_str() == s)
    }

    /// Owners and admins always act on every company.
    pub fn is_installation_wide(self) -> bool {
        matches!(self, Role::Owner | Role::Admin)
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Which companies a user's role applies to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompanyScope {
    All,
    /// Only the listed companies. An empty list means no company at all.
    Only(BTreeSet<CompanyId>),
}

impl CompanyScope {
    pub fn only(companies: impl IntoIterator<Item = CompanyId>) -> Self {
        Self::Only(companies.into_iter().collect())
    }

    pub fn contains(&self, company: CompanyId) -> bool {
        match self {
            Self::All => true,
            Self::Only(set) => set.contains(&company),
        }
    }
}
