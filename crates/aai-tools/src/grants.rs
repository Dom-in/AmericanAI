//! Standing and run grants, as the gatekeeper asks about them.
//!
//! `aai-tools` does not depend on the security crate. The gatekeeper asks
//! through [`GrantCheck`], which the application implements with its grant
//! policy (see `aai-security/src/grants/WIRING.md`). The question is built in
//! code from the vetted call and the [`ToolContext`](crate::ToolContext):
//! never from model text.

use crate::descriptor::{Effect, ExecEnvironment, ToolDescriptor};
use crate::output::ToolResult;
use aai_core::RiskLevel;
use aai_core::id::{CompanyId, EmployeeId, RunId};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What a call does, as far as grants are concerned. Mirrors the security
/// crate's `ActionKind` for the kinds a tool call can have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantAction {
    Read,
    Write,
    /// Deletes data. Never covered by a grant.
    Delete,
    Execute,
    Network,
    Install,
    Publish,
}

impl GrantAction {
    /// Classify a tool by its descriptor. When unsure, the more dangerous
    /// kind wins: a write whose id names deletion is `Delete`, an external
    /// tool that installs or publishes is `Install` / `Publish`.
    pub fn for_tool(d: &ToolDescriptor) -> Self {
        let words: Vec<&str> = d.id.split(['.', '_']).collect();
        let has = |list: &[&str]| words.iter().any(|w| list.contains(w));
        if has(&["delete", "remove", "rm", "purge", "wipe", "erase"]) {
            return Self::Delete;
        }
        match d.effect {
            // A network fetch observes, but it reaches outside the machine.
            Effect::Read if d.environment == ExecEnvironment::Network => Self::Network,
            Effect::Read => Self::Read,
            Effect::Write => Self::Write,
            Effect::External => {
                if has(&["install", "add", "uninstall"]) {
                    Self::Install
                } else if has(&["push", "publish", "send", "post", "release", "deploy"]) {
                    Self::Publish
                } else if d.environment == ExecEnvironment::Network {
                    Self::Network
                } else {
                    Self::Execute
                }
            }
        }
    }
}

/// Whether a person can answer an approval request for this run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Attendance {
    /// Started by, or watched by, a person in the app.
    #[default]
    Attended,
    /// Scheduled, webhook or other unattended work. `approver_reachable` is
    /// true only when a paired remote approval channel is connected.
    Unattended { approver_reachable: bool },
}

/// What the gatekeeper found out about a call before asking about grants. The
/// grant check needs it to tell which reading unattended work may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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

/// One vetted call, as the grant check sees it. Carries no authority.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GrantCall {
    pub company: Option<CompanyId>,
    pub employee: EmployeeId,
    pub run: RunId,
    /// Tool id, e.g. `shell.run`.
    pub tool: String,
    pub action: GrantAction,
    /// The tool reaches outside this computer (`ExecEnvironment::Network`),
    /// whatever its `action`: a connected app's `remove_label` is a delete
    /// that also goes online.
    pub goes_online: bool,
    /// The higher of the tool's and the call's assessed risk.
    pub risk: RiskLevel,
    /// The exact, schema-validated arguments that will run (untrusted data).
    pub arguments: Value,
    /// The workspace root.
    pub working_folder: String,
    pub summary: String,
    /// Who delegated this work, nearest first.
    pub delegated_by: Vec<EmployeeId>,
    pub attendance: Attendance,
    /// `None`: not known here, so unattended work gets nothing by it.
    pub standing: Option<CallStanding>,
}

/// Why a call was refused outright.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantRefusal {
    /// On the fixed hard-refused list: never run, never offered for approval.
    HardRefused,
    /// Needs a person and none can answer.
    NoApproverAvailable,
    /// The request was malformed (a bug in the caller).
    InvalidRequest,
}

/// The grant check's answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "outcome")]
pub enum GrantAnswer {
    /// A grant covers this exact call; its use has been audited.
    Allowed { grant_id: String },
    /// No grant covers it; the approval policy decides as usual.
    NeedsHuman { reason: String },
    /// A person must decide this call even if the approval policy would let
    /// it run: it is held. Only ever stricter than `NeedsHuman`.
    MustAsk { reason: String },
    /// Never run it.
    Refused { kind: GrantRefusal, reason: String },
}

/// Implemented by the application over the security crate's grant policy.
#[async_trait]
pub trait GrantCheck: Send + Sync {
    /// `Allowed` only when a grant covers the call and its use is audited.
    /// An `Err` is treated as "not allowed".
    async fn check(&self, call: &GrantCall) -> Result<GrantAnswer, String>;

    /// The answer `check` would give, for a screen: no use of a grant is
    /// counted, no one-time grant is used up and nothing is audited. A check
    /// that wraps another has to pass this on, so there is no default.
    async fn look(&self, call: &GrantCall) -> Result<GrantAnswer, String>;

    /// The fixed hard-refused list alone, without consulting any grant. Used
    /// as a second line when a person-approved call is executed.
    fn hard_refusal(&self, call: &GrantCall) -> Option<String>;

    /// The run has finished, failed or been cancelled: grants made "for this
    /// run" end now. Errors are the implementation's to log.
    async fn run_ended(&self, _run: RunId) {}

    /// A call that `check` allowed under `grant_id` has run; `result` is what
    /// the gatekeeper returned (status, content and data, e.g. a command's
    /// exit code). Called once per granted run, after its audit row is
    /// written. Used where a grant stands for a one-time pre-approval whose
    /// outcome must be recorded. Errors are the implementation's to log.
    async fn call_finished(&self, _grant_id: &str, _result: &ToolResult) {}
}
