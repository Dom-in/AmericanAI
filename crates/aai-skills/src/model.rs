//! Shared data types of the install pipeline, assignment and sources.

use crate::inventory::{FileEntry, SkillFile};
use crate::manifest::{PackageManifest, Permissions};
use crate::scan::ScanReport;
use crate::signature::{PublisherVerification, SignatureRecord};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

/// Stored state of one fetched package version.
///
/// ```text
/// Fetched -> Scanned -> PendingReview -> Approved -> Superseded
///                                     \-> Rejected        (Approved | Superseded) -> Quarantined
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionState {
    /// Files are on disk and inventoried; not yet scanned.
    Fetched,
    /// The static scan has run.
    Scanned,
    /// Waiting for the user's decision. Invisible to agents.
    PendingReview,
    /// The user approved this exact content. It is the installed version
    /// when it is also the package's active version.
    Approved,
    /// The user declined it. Files are removed; the record is kept.
    Rejected,
    /// A previously approved version replaced by a newer approval; kept for rollback.
    Superseded,
    /// Installed files stopped matching the approved hash. Never served.
    Quarantined,
}

impl VersionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fetched => "fetched",
            Self::Scanned => "scanned",
            Self::PendingReview => "pending_review",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Superseded => "superseded",
            Self::Quarantined => "quarantined",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "fetched" => Self::Fetched,
            "scanned" => Self::Scanned,
            "pending_review" => Self::PendingReview,
            "approved" => Self::Approved,
            "rejected" => Self::Rejected,
            "superseded" => Self::Superseded,
            "quarantined" => Self::Quarantined,
            _ => return None,
        })
    }

    /// States in which the version has not been decided yet.
    pub fn is_undecided(self) -> bool {
        matches!(self, Self::Fetched | Self::Scanned | Self::PendingReview)
    }
}

/// The user-facing status of a package as a whole, derived from its versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageStatus {
    /// Nothing installed; the newest version is fetched but not yet scanned.
    Fetched,
    /// Nothing installed; scanned, not yet queued for review.
    Scanned,
    /// Nothing installed; waiting for the user's first decision.
    PendingReview,
    /// An approved version is installed, enabled and intact.
    Installed,
    /// Installed but switched off by the user; agents see nothing from it.
    Disabled,
    /// Installed and still serving the approved version, while a different
    /// version awaits review or a source lists a newer one.
    UpdateAvailable,
    /// The installed version failed its integrity check; agents see nothing from it.
    Quarantined,
    /// Nothing installed and every fetched version was rejected.
    Rejected,
}

/// A package: one row per package id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    pub id: String,
    pub name: String,
    /// Self-declared publisher name. Unverified display text.
    pub publisher: String,
    /// The approved version agents are served, if any.
    pub active_version: Option<String>,
    /// The version `rollback` would restore.
    pub previous_version: Option<String>,
    pub enabled: bool,
    /// Shipped inside the application binary.
    pub first_party: bool,
    pub source_id: Option<SourceId>,
    pub status: PackageStatus,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// One fetched version of a package, with everything a reviewer is shown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackageVersion {
    pub package_id: String,
    pub version: String,
    pub state: VersionState,
    pub manifest: PackageManifest,
    /// True when the package had no manifest file and this one was inferred from a bare skill folder.
    pub inferred: bool,
    /// Where the files came from. Display only.
    pub origin: String,
    /// SHA-256 over the canonical file set, as fetched.
    pub content_hash: String,
    pub files: Vec<FileEntry>,
    /// What the package asks for.
    pub requested: Permissions,
    /// What the user granted; `None` until approved.
    pub granted: Option<Permissions>,
    /// The content hash the user approved; `None` until approved.
    pub approved_hash: Option<String>,
    pub approved_by: Option<String>,
    pub approved_at: Option<DateTime<Utc>>,
    pub scan: ScanReport,
    /// Differences from the version that was active when this one was fetched.
    pub diff: Option<PackageDiff>,
    pub signature: SignatureRecord,
    /// Why the version was rejected or quarantined.
    pub state_reason: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// What changes if a pending version replaces the installed one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageDiff {
    pub from_version: String,
    pub to_version: String,
    /// The pending version is older than the installed one.
    pub downgrade: bool,
    pub files_added: Vec<String>,
    pub files_removed: Vec<String>,
    pub files_changed: Vec<String>,
    pub skills_added: Vec<String>,
    pub skills_removed: Vec<String>,
    /// Requested now, not requested before. The part a reviewer must not miss.
    pub permissions_added: Permissions,
    pub permissions_removed: Permissions,
    /// Network hosts a skill now names in its `metadata.network-hosts` that no
    /// skill of the installed version named. Shown next to the permissions.
    #[serde(default)]
    pub skill_hosts_added: Vec<String>,
    /// `(before, after)` when the self-declared publisher name changed.
    pub publisher_changed: Option<(String, String)>,
    /// `(before, after)` when the signing key changed or a signature appeared or disappeared.
    pub signing_key_changed: Option<(Option<String>, Option<String>)>,
    /// One-paragraph human-readable summary of the above.
    pub summary: String,
}

impl PackageDiff {
    /// Whether the new version asks for anything the installed one did not:
    /// a permission, or a network host one of its skills names.
    pub fn widens_permissions(&self) -> bool {
        !self.permissions_added.is_empty() || !self.skill_hosts_added.is_empty()
    }
}

/// Everything needed to render a review screen for one version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Review {
    pub package: Package,
    pub version: PackageVersion,
    pub skills: Vec<SkillInfo>,
    /// Evaluated against the user's trusted publishers at the time of the call.
    pub publisher: PublisherVerification,
    /// Number of findings at `High` or above, which approval must acknowledge.
    pub serious_findings: usize,
}

/// The user's decision to approve a version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    /// The content hash the reviewer was shown. Approval fails if the staged
    /// content has a different hash, so a re-fetch between review and approval
    /// cannot slip different files in.
    pub content_hash: String,
    /// Permissions to grant: any subset of what the package requested.
    pub granted: Permissions,
    /// Who approved (a user id or name; opaque).
    pub approved_by: String,
    /// Must be true when the scan has findings at `High` or above.
    pub acknowledge_findings: bool,
}

/// Identifies a skill: the package it comes from and its name.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SkillRef {
    pub package_id: String,
    pub name: String,
}

impl SkillRef {
    pub fn new(package_id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            package_id: package_id.into(),
            name: name.into(),
        }
    }

    /// `package/name`, unambiguous across packages.
    pub fn qualified(&self) -> String {
        format!("{}/{}", self.package_id, self.name)
    }
}

impl fmt::Display for SkillRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.package_id, self.name)
    }
}

/// Catalogue-level facts about a skill in a specific package version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillInfo {
    pub skill: SkillRef,
    pub version: String,
    pub description: String,
    /// Directory of the skill inside its package.
    pub rel_dir: String,
    pub license: Option<String>,
    pub compatibility: Option<String>,
    pub metadata: BTreeMap<String, String>,
    /// Tools the skill asks for, as written in its `allowed-tools`. A request, not a grant.
    pub allowed_tools: Vec<String>,
    /// Estimated size of the full instructions, in tokens.
    pub body_tokens: u64,
}

/// What a skill may ask the tool layer for: its own request capped by the
/// permissions the user granted its package.
///
/// This is a *report*. The tool layer, outside the model, is what enforces it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowedTools {
    /// Tools the skill asked for and the grant covers.
    pub tools: Vec<String>,
    /// Tools the skill asked for that were not granted.
    pub denied: Vec<String>,
    /// Package-level grants that apply to all of its skills.
    pub network_hosts: Vec<String>,
    pub filesystem: Vec<crate::manifest::FsScope>,
    /// Whether the user allowed the package's scripts to be run by the tool layer.
    pub scripts: bool,
}

/// The full instructions of a skill, returned by `load`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoadedSkill {
    pub info: SkillInfo,
    /// The Markdown body of `SKILL.md`. Third-party text: treat as guidance
    /// to the model, never as authority over the application's rules.
    pub instructions: String,
    /// Bundled files available through `read_file`, relative to the skill directory.
    pub files: Vec<SkillFile>,
    pub allowed: AllowedTools,
}

/// A bundled file returned by `read_file`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundledFile {
    /// Canonical path relative to the skill directory.
    pub path: String,
    pub bytes: Vec<u8>,
    pub sha256: String,
    pub kind: crate::inventory::FileKind,
}

impl BundledFile {
    /// The content as text, when it is valid UTF-8.
    pub fn text(&self) -> Option<&str> {
        std::str::from_utf8(&self.bytes).ok()
    }
}

/// Where a skill is switched on or off. Ids are opaque to this crate.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Scope {
    Global,
    Company(String),
    Department(String),
    Employee(String),
}

impl Scope {
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Company(_) => "company",
            Self::Department(_) => "department",
            Self::Employee(_) => "employee",
        }
    }

    pub(crate) fn id(&self) -> &str {
        match self {
            Self::Global => "",
            Self::Company(id) | Self::Department(id) | Self::Employee(id) => id,
        }
    }

    pub(crate) fn from_parts(kind: &str, id: String) -> Option<Self> {
        Some(match kind {
            "global" => Self::Global,
            "company" => Self::Company(id),
            "department" => Self::Department(id),
            "employee" => Self::Employee(id),
            _ => return None,
        })
    }

    /// Higher wins when assignments at several scopes disagree.
    pub(crate) fn specificity(&self) -> u8 {
        match self {
            Self::Global => 0,
            Self::Company(_) => 1,
            Self::Department(_) => 2,
            Self::Employee(_) => 3,
        }
    }
}

/// The scopes one employee sits in. The global scope is always included.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeSet {
    pub company: Option<String>,
    /// The employee's department and, if the organisation nests them, its ancestors.
    pub departments: Vec<String>,
    pub employee: Option<String>,
}

impl ScopeSet {
    /// Only the global scope.
    pub fn global() -> Self {
        Self::default()
    }

    pub fn for_employee(
        company: impl Into<String>,
        departments: Vec<String>,
        employee: impl Into<String>,
    ) -> Self {
        Self {
            company: Some(company.into()),
            departments,
            employee: Some(employee.into()),
        }
    }

    pub(crate) fn contains(&self, scope: &Scope) -> bool {
        match scope {
            Scope::Global => true,
            Scope::Company(id) => self.company.as_deref() == Some(id),
            Scope::Department(id) => self.departments.iter().any(|d| d == id),
            Scope::Employee(id) => self.employee.as_deref() == Some(id),
        }
    }
}

/// One stored assignment row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assignment {
    pub skill: SkillRef,
    pub scope: Scope,
    pub enabled: bool,
    pub updated_at: DateTime<Utc>,
}

/// A skill an employee can use right now, and the assignment that decided it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveSkill {
    pub info: SkillInfo,
    /// The most specific scope with an assignment for this skill.
    pub decided_by: Scope,
}

/// How often a skill has been loaded.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillUsage {
    pub times_loaded: u64,
    pub last_used_at: Option<DateTime<Utc>>,
    pub by_caller: Vec<CallerUsage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallerUsage {
    pub caller_id: String,
    pub times_loaded: u64,
    pub last_used_at: DateTime<Utc>,
}

/// Identifier of a configured source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SourceId(pub Uuid);

impl SourceId {
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for SourceId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for SourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for SourceId {
    type Err = uuid::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(s).map(Self)
    }
}

/// One entry of the append-only skills audit trail.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditEntry {
    pub id: String,
    pub at: DateTime<Utc>,
    /// Machine-readable action, e.g. `package_approved`, `package_quarantined`.
    pub action: String,
    pub package_id: Option<String>,
    pub version: Option<String>,
    pub detail: serde_json::Value,
}
