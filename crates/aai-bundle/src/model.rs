//! The bundle format: versioned JSON, every struct closed to unknown fields.
//!
//! Records refer to each other by bundle-local *keys* (`d1`, `e3`, `a2`,
//! `m1`), never by ids of the installation that produced the bundle.
//! Values the importer must supply (local paths, secret references, ids of
//! things that are not part of the bundle) are *placeholders*, listed in
//! [`Payload::placeholders`] and referenced by key.

use aai_core::{ApprovalPolicy, RiskLevel};
use aai_org::RoleKind;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Value of [`Bundle::format`].
pub const BUNDLE_FORMAT: &str = "americanai.company-bundle";
/// The only schema version this build reads and writes.
pub const BUNDLE_SCHEMA_VERSION: u32 = 1;
/// Value of [`Integrity::algorithm`].
pub const INTEGRITY_ALGORITHM: &str = "sha256";
/// Stored next to the digest so whoever opens the file reads what it means.
pub const INTEGRITY_NOTE: &str = "SHA-256 of the canonical payload. Detects corruption or editing \
     after export; it does not prove who made the bundle.";

/// Marker prefix of a placeholder inside automation parameters: `<<aai-fill:KEY>>`.
pub const FILL_PREFIX: &str = "<<aai-fill:";
/// Marker prefix of a reference to a bundle record inside automation parameters: `<<aai-ref:KEY>>`.
pub const REF_PREFIX: &str = "<<aai-ref:";
/// Closing part of both markers.
pub const MARKER_SUFFIX: &str = ">>";
/// Bundle key of the exported company itself.
pub const COMPANY_KEY: &str = "company";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bundle {
    /// Always [`BUNDLE_FORMAT`].
    pub format: String,
    pub schema_version: u32,
    pub exported_at: DateTime<Utc>,
    /// Program and version that wrote the bundle. Display only.
    pub generator: String,
    #[serde(default)]
    pub integrity: Option<Integrity>,
    pub payload: Payload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Integrity {
    /// Always [`INTEGRITY_ALGORITHM`].
    pub algorithm: String,
    /// Lower-case hex digest of the canonical JSON of [`Bundle::payload`].
    pub payload_sha256: String,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Payload {
    pub company: CompanyDef,
    #[serde(default)]
    pub departments: Vec<DepartmentDef>,
    #[serde(default)]
    pub employees: Vec<EmployeeDef>,
    #[serde(default)]
    pub skills: Vec<SkillDef>,
    #[serde(default)]
    pub automations: Vec<AutomationDef>,
    #[serde(default)]
    pub mcp_servers: Vec<McpServerDef>,
    /// Left out when empty, so that a file without documents is the same as
    /// one written before this field existed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub documents: Vec<DocumentDef>,
    #[serde(default)]
    pub placeholders: Vec<Placeholder>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompanyDef {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub mission: String,
    #[serde(default)]
    pub monthly_budget_usd: Option<f64>,
    pub policy: PolicyDef,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyDef {
    pub max_employees: u32,
    pub max_employees_per_department: u32,
    pub recruitment_requires_approval: bool,
    pub max_concurrent_working: u32,
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    pub approval_policy: ApprovalPolicy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DepartmentDef {
    pub key: String,
    #[serde(default)]
    pub parent: Option<String>,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Employee key of the head.
    #[serde(default)]
    pub head: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmployeeDef {
    pub key: String,
    #[serde(default)]
    pub department: Option<String>,
    #[serde(default)]
    pub manager: Option<String>,
    pub name: String,
    pub title: String,
    pub role_kind: RoleKind,
    /// The employee's standing instructions (job description).
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub communication_style: String,
    #[serde(default)]
    pub traits: Vec<String>,
    #[serde(default)]
    pub proficiencies: Vec<ProficiencyDef>,
    #[serde(default)]
    pub responsibilities: Vec<String>,
    #[serde(default)]
    pub tool_permissions: Vec<String>,
    pub decision_authority: RiskLevel,
    /// When the employee asks a person, if set by their job. It never loosens
    /// the company's policy. Absent in files written before this field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_policy: Option<ApprovalPolicy>,
    #[serde(default)]
    pub dotted_line_departments: Vec<String>,
    pub model_hints: ModelHintsDef,
    /// Whether the employee was hired from a marketplace package, whose
    /// network limit then applies to them. Absent in files written before
    /// this field existed: the import then keeps the employee off the network.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<OriginDef>,
}

/// Where an employee's instructions came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum OriginDef {
    /// Hired without a package: no package limits them.
    NoPackage,
    Package {
        package_id: String,
        version: String,
        content_path: String,
        content_hash: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProficiencyDef {
    pub name: String,
    pub level: u8,
}

/// Model preferences. Hints only: no account is attached and the importing
/// installation's router decides what is actually used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelHintsDef {
    pub preferred_tier: u8,
    pub requires_tools: bool,
    pub requires_vision: bool,
    pub requires_long_context: bool,
    /// Model ids such as `claude-sonnet-4-5`. Never account ids.
    #[serde(default)]
    pub preferred_models: Vec<String>,
    #[serde(default)]
    pub max_cost_per_task_usd: Option<f64>,
    pub allow_local_only: bool,
}

/// A skill switched on or off for part of the company at the source. Only
/// the reference travels; the skill package itself is installed separately
/// through the skills review pipeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillDef {
    pub package_id: String,
    pub skill: String,
    #[serde(default)]
    pub package_version: Option<String>,
    #[serde(default)]
    pub content_sha256: Option<String>,
    pub scope: ScopeDef,
    pub enabled_at_source: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "key",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum ScopeDef {
    Company,
    Department(String),
    Employee(String),
}

/// A workflow definition (`aai_automation::WorkflowSpec` as JSON), scrubbed:
/// no company id, no webhook token or secret reference, ids replaced by
/// `<<aai-ref:KEY>>` and local or secret-looking values by `<<aai-fill:KEY>>`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutomationDef {
    pub key: String,
    pub name: String,
    pub spec: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpServerDef {
    pub key: String,
    pub name: String,
    pub transport: McpTransportDef,
    /// Employee keys the server was limited to at the source. Empty means
    /// the whole company.
    #[serde(default)]
    pub employees: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum McpTransportDef {
    Stdio {
        command: ValueDef,
        #[serde(default)]
        args: Vec<ValueDef>,
        /// Variable names; every value is a placeholder.
        #[serde(default)]
        env: Vec<NamedFill>,
        #[serde(default)]
        working_dir: Option<String>,
    },
    Http {
        url: ValueDef,
        /// Header names; every value is a placeholder.
        #[serde(default)]
        headers: Vec<NamedFill>,
        /// Placeholder key of the bearer-token secret reference.
        #[serde(default)]
        bearer_token: Option<String>,
    },
}

/// A Knowledge Base document, most recently saved first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentDef {
    pub key: String,
    pub title: String,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    pub readers: ReadersDef,
}

/// Which employees may read a document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "keys",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum ReadersDef {
    Company,
    Department(String),
    /// Empty: nobody, until the owner chooses readers.
    Employees(Vec<String>),
}

/// Literal text, or the key of a placeholder the importer fills.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum ValueDef {
    Text(String),
    Fill(String),
    /// Literal text followed by a placeholder, e.g. `--token=` + a secret.
    Prefixed {
        prefix: String,
        fill: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamedFill {
    pub name: String,
    pub fill: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placeholder {
    pub key: String,
    pub kind: PlaceholderKind,
    /// What to put here, for the owner. Never contains the original value.
    pub description: String,
    /// Optional placeholders may be left empty (the value is then omitted).
    pub required: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaceholderKind {
    /// A folder or file on the importing machine.
    LocalPath,
    /// The *name* of a secret in the importing installation's secret store.
    SecretReference,
    /// A value that looked secret at export (stored as given; prefer a reference).
    SensitiveValue,
    /// A plain value that was removed because it was environment-specific.
    Value,
    /// An address that carried credentials or query parameters at the source.
    Url,
    /// The id of something that is not part of the bundle (an account, a
    /// project, a channel) in the importing installation.
    ExternalId,
}

/// `<<aai-fill:KEY>>`.
pub fn fill_marker(key: &str) -> String {
    format!("{FILL_PREFIX}{key}{MARKER_SUFFIX}")
}

/// `<<aai-ref:KEY>>`.
pub fn ref_marker(key: &str) -> String {
    format!("{REF_PREFIX}{key}{MARKER_SUFFIX}")
}

/// The key of a whole-string marker with `prefix`, if `s` is one.
pub fn parse_marker<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    s.strip_prefix(prefix)?.strip_suffix(MARKER_SUFFIX)
}
