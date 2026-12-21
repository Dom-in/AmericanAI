//! The values the grant policy works with. No I/O here.

use aai_core::RiskLevel;
use aai_core::id::{CompanyId, EmployeeId, RunId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

use super::scope::ArgPattern;

/// Standing grants last this long unless the person picks otherwise.
pub const DEFAULT_EXPIRY_DAYS: u32 = 30;
/// Standing grants never last longer than this.
pub const MAX_EXPIRY_DAYS: u32 = 90;
/// A run grant also lapses after this long, in case the run's end is never
/// reported (crash, lost event).
pub const RUN_GRANT_MAX_HOURS: u64 = 24;
/// How long "Allow for 24 hours" lasts.
pub const DAY_GRANT_HOURS: u32 = 24;
/// Identical one-time approvals before a standing grant is proposed.
pub const DEFAULT_SUGGEST_AFTER: u32 = 3;

/// One standing or run grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GrantId(pub Uuid);

impl GrantId {
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for GrantId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for GrantId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for GrantId {
    type Err = uuid::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(s).map(Self)
    }
}

/// What a tool call does, as the tool layer classifies it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    /// Observes only.
    Read,
    /// Changes files in the workspace.
    Write,
    /// Starts a process.
    Execute,
    /// Reaches the network.
    Network,
    /// Installs software or packages.
    Install,
    /// Sends something outside (push, publish, send a message).
    Publish,
    /// Deletes data. Destructive.
    Delete,
    /// Spends money.
    Spend,
    /// Reads or changes stored credentials.
    Credentials,
    /// Changes what an AI employee may do.
    Permissions,
    /// Changes the security policy.
    SecurityPolicy,
    /// Touches the audit trail.
    AuditLog,
}

impl ActionKind {
    pub const ALL: [ActionKind; 12] = [
        ActionKind::Read,
        ActionKind::Write,
        ActionKind::Execute,
        ActionKind::Network,
        ActionKind::Install,
        ActionKind::Publish,
        ActionKind::Delete,
        ActionKind::Spend,
        ActionKind::Credentials,
        ActionKind::Permissions,
        ActionKind::SecurityPolicy,
        ActionKind::AuditLog,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ActionKind::Read => "read",
            ActionKind::Write => "write",
            ActionKind::Execute => "execute",
            ActionKind::Network => "network",
            ActionKind::Install => "install",
            ActionKind::Publish => "publish",
            ActionKind::Delete => "delete",
            ActionKind::Spend => "spend",
            ActionKind::Credentials => "credentials",
            ActionKind::Permissions => "permissions",
            ActionKind::SecurityPolicy => "security_policy",
            ActionKind::AuditLog => "audit_log",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// Only read-only calls may be granted by an argument pattern.
    pub fn is_read_only(self) -> bool {
        self == ActionKind::Read
    }

    /// Destructive or critical kinds: never a standing or run grant, only a
    /// one-time human approval (or a hard refusal, see `hard_refused`).
    pub fn one_time_only(self) -> bool {
        matches!(
            self,
            ActionKind::Delete
                | ActionKind::Spend
                | ActionKind::Credentials
                | ActionKind::Permissions
                | ActionKind::SecurityPolicy
                | ActionKind::AuditLog
        )
    }
}

/// How long a grant lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantKind {
    /// "Always allow" until it expires or is revoked.
    Standing,
    /// "Allow for this run": ends when the run ends.
    Run,
    /// "Allow for 24 hours": ends then, whichever run asks, and at once when
    /// the computer's clock is set back.
    Day,
}

impl GrantKind {
    pub fn as_str(self) -> &'static str {
        match self {
            GrantKind::Standing => "standing",
            GrantKind::Run => "run",
            GrantKind::Day => "day",
        }
    }
}

/// Which arguments a grant covers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum ArgScope {
    /// Exactly these arguments (SHA-256 of their canonical form).
    Exact,
    /// A narrower pattern; read-only, low-risk calls only.
    ReadPattern { pattern: ArgPattern },
}

/// One tool call, as the tool layer sees it. Describes the call; carries no
/// authority. Arguments are the model's output: untrusted data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallScope {
    pub company: CompanyId,
    /// The AI employee making the call.
    pub employee: EmployeeId,
    /// Tool id, e.g. `shell.run`.
    pub tool: String,
    pub action: ActionKind,
    /// The call's assessed risk (the higher of the tool's and the call's).
    pub risk: RiskLevel,
    pub arguments: Value,
    /// The workspace the call runs in.
    pub working_folder: String,
    /// One line for people; redacted before it is audited.
    pub summary: String,
}

/// Whether a person can answer an approval request for this run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Attendance {
    /// Started by, or watched by, a person in the app.
    Attended,
    /// Scheduled, webhook or other unattended work.
    Unattended { approver_reachable: bool },
}

/// What the tool gatekeeper found out about a call before it asked. Mirrors
/// the tool layer's `CallStanding`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallStanding {
    /// The approval policy lets the call run without a person, also after the
    /// tool's own demand for one and the destructive-command guard.
    pub policy_allows: bool,
    /// The stricter policy of company and employee is "always ask", which
    /// lets low-risk calls run too.
    pub always_ask: bool,
    /// The tool only reads, and only inside the workspace.
    pub reads_workspace: bool,
    /// The employee may read files that usually hold credentials.
    pub reads_sensitive: bool,
    /// Attendance and delegation were read from the work's records, not
    /// assumed because they could not be read.
    pub origin_known: bool,
}

/// What [`super::GrantPolicy::evaluate`] is asked about.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GrantRequest {
    pub call: CallScope,
    pub run: RunId,
    /// Who asked for this work, nearest first (the manager or CEO that
    /// delegated it, then whoever delegated to them). Empty when the work was
    /// not delegated by another AI employee.
    pub delegated_by: Vec<EmployeeId>,
    pub attendance: Attendance,
    /// `None`: not known, so unattended work gets nothing by it.
    #[serde(default)]
    pub standing: Option<CallStanding>,
}

/// Why a call was refused outright.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefusalKind {
    /// On the fixed hard-refused list.
    HardRefused,
    /// Needed a person, and none can answer (unattended run).
    NoApproverAvailable,
    /// The request itself is malformed.
    InvalidRequest,
}

/// The answer of [`super::GrantPolicy::evaluate`].
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "outcome")]
pub enum Outcome {
    /// A grant covers the call; its use is in the audit trail.
    Allowed { grant_id: GrantId },
    /// No grant covers it: hold it for a one-time human approval.
    NeedsHuman { reason: String },
    /// Never run it and never offer it for approval.
    Refused { kind: RefusalKind, reason: String },
}

/// A grant as stored.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Grant {
    pub id: GrantId,
    pub kind: GrantKind,
    pub company: CompanyId,
    pub employee: EmployeeId,
    pub run: Option<RunId>,
    pub tool: String,
    pub action: ActionKind,
    pub max_risk: RiskLevel,
    pub arg_scope: ArgScope,
    pub arg_fingerprint: Option<String>,
    pub working_folder: String,
    pub summary: String,
    /// `user:<uuid>` of the person who created it.
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub create_audit_seq: i64,
    pub revoked_at: Option<DateTime<Utc>>,
    pub revoked_by: Option<String>,
    pub revoke_reason: Option<String>,
    pub use_count: i64,
    pub last_used_at: Option<DateTime<Utc>>,
}

impl Grant {
    /// Not revoked and not expired at `now`.
    pub fn is_active(&self, now: DateTime<Utc>) -> bool {
        self.revoked_at.is_none() && now < self.expires_at
    }
}

/// A suggested standing grant. Never applied by itself: a person must pass
/// it to [`super::GrantPolicy::create_standing`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GrantProposal {
    pub call: CallScope,
    pub arg_scope: ArgScope,
    pub expires_in_days: u32,
    /// Identical one-time approvals seen.
    pub approvals_seen: u32,
    /// Plain-language explanation for the card.
    pub explanation: String,
}
