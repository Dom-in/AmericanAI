//! The report's types. Every field holds something that was recorded, or says
//! plainly that it was not (`None`, an explicit "not recorded" variant, or an
//! entry in [`RunReport::not_recorded`]).

use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_runtime::{AgentStatus, ExecutionStatus};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// A fact-based account of one run, assembled from the database only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunReport {
    pub run_id: RunId,
    pub employee_id: EmployeeId,
    pub employee_name: String,
    pub company_id: Option<CompanyId>,
    pub task_id: Option<TaskId>,
    pub objective: String,
    pub outcome: Outcome,
    pub timing: Timing,
    pub models: ModelSection,
    pub usage: UsageSection,
    pub tool_calls: ToolCallTally,
    pub files: Vec<FileRecord>,
    pub commands: Vec<CommandRecord>,
    pub checks: Vec<CheckRecord>,
    pub approvals: Vec<ApprovalRecord>,
    /// Calls with side effects whose outcome is not known (started and never
    /// finished, cancelled mid-way, or still held for a decision).
    pub unconfirmed: Vec<UnconfirmedCall>,
    /// The employee's own words. A claim, not evidence.
    pub employee_claim: Option<EmployeeClaim>,
    pub claims_vs_evidence: Vec<ClaimCheck>,
    /// Things this report could not establish from the record.
    pub not_recorded: Vec<String>,
    /// Lists that hit their read limit; the report shows only the first rows.
    pub truncated: Vec<String>,
    pub generated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    pub status: AgentStatus,
    /// `true` when the run has ended (completed or failed) and will not continue.
    pub finished: bool,
    /// The recorded reason for the status (why it stopped, waits or failed).
    pub stop_reason: Option<String>,
    pub steps: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Timing {
    pub started_at: DateTime<Utc>,
    /// When the run ended; `None` while it has not ended.
    pub finished_at: Option<DateTime<Utc>>,
    /// Last recorded change, for a run that has not ended.
    pub last_update_at: DateTime<Utc>,
    /// Wall-clock seconds from start to end (or to the last update when the
    /// run has not ended). Includes time spent waiting.
    pub wall_clock_secs: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ModelLabel {
    pub provider: Option<String>,
    pub model_id: String,
    pub account_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelSection {
    /// The model serving the run when it was last saved.
    pub last_model: Option<ModelLabel>,
    /// Model switches as counted by the runtime.
    pub switches_counted: u32,
    /// Handover reports, in order: each names the outgoing model and why.
    pub handovers: Vec<HandoverEntry>,
    /// Models that served requests in this run's window, from the usage log.
    pub models_seen: Vec<ModelUsage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HandoverEntry {
    pub at: DateTime<Utc>,
    pub reason: String,
    /// `true` when the reason moves work to another model (usage limit,
    /// provider outage, incompatible model), `false` for a pause or restart.
    pub is_fallback: bool,
    pub from_model: Option<ModelLabel>,
    /// The next model known to have served the run, when one was recorded.
    pub next_model: Option<ModelLabel>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelUsage {
    pub model: ModelLabel,
    pub requests: i64,
    pub failed_requests: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageSection {
    /// Provider-reported tokens summed by the runtime. A response without a
    /// count adds nothing, so these are a floor.
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub requests: Option<RequestTotals>,
    pub cost: Cost,
    /// How usage rows were matched to the run.
    pub attribution: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequestTotals {
    pub requests: i64,
    pub failed: i64,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Cost {
    /// No usage row matched the run.
    NotRecorded,
    /// Requests were recorded but none had a known price.
    Unpriced {
        requests: i64,
    },
    /// Some requests had a price; the rest did not, so the sum is a floor.
    PartlyPriced {
        known_usd: f64,
        unpriced_requests: i64,
    },
    Priced {
        usd: f64,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallTally {
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub uncertain: usize,
    pub cancelled: usize,
    pub awaiting_approval: usize,
    pub started: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileChangeKind {
    Created,
    /// Replaced or edited in place.
    Changed,
    /// Written, but the record does not say whether it existed before.
    Written,
    Deleted,
    MovedAway,
    MovedHere,
    /// Reported changed by a tool that does not say how.
    Modified,
}

/// One path and every recorded change to it, in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileRecord {
    pub path: String,
    pub changes: Vec<FileChangeKind>,
    /// `tool [call id]` of each change, in the same order.
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CommandOutcome {
    /// The process ended with this code.
    Exited { code: i32 },
    /// The record says the process was killed (no exit code).
    Killed,
    /// The tool layer reported an error (timeout, denied, invalid arguments...).
    Errored { code: String },
    /// Refused before it ran (denied by policy or permissions, invalid arguments).
    Refused { code: String },
    /// Held for approval and never run, or rejected.
    NotRun,
    /// No outcome in the record (never finished, cancelled, or output not kept).
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandRecord {
    pub call_id: String,
    pub tool: String,
    pub command: String,
    pub status: ExecutionStatus,
    pub outcome: CommandOutcome,
    pub started_at: DateTime<Utc>,
    pub duration_ms: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckKind {
    Test,
    Lint,
    Build,
    FormatCheck,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckVerdict {
    Passed,
    Failed,
    /// The check did not finish, or its output does not show the result.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckRecord {
    pub call_id: String,
    pub kind: CheckKind,
    pub command: String,
    pub verdict: CheckVerdict,
    /// Counts from the recorded test summary, when it had one.
    pub passed: Option<u32>,
    pub failed: Option<u32>,
    pub ignored: Option<u32>,
    /// What in the record the verdict rests on.
    pub basis: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalRecord {
    pub id: String,
    pub tool: String,
    pub summary: String,
    pub risk: String,
    /// pending | approved | rejected | executed
    pub status: String,
    pub decided_by: Option<String>,
    pub decision_note: Option<String>,
    /// Audit outcome of the single approved execution, when it ran.
    pub outcome: Option<String>,
    pub requested_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnconfirmedCall {
    pub call_id: String,
    pub tool: String,
    pub status: ExecutionStatus,
    pub arguments: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimSource {
    /// The final answer the run delivered when it completed.
    FinalResult,
    /// The last thing the employee said; the run did not deliver a final answer.
    LastMessage,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmployeeClaim {
    pub source: ClaimSource,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimKind {
    TestsPass,
    BuildPasses,
    LintClean,
    Done,
    /// A file the progress notes list as modified with no recorded change.
    FileModified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Support {
    /// A recorded check or change backs the claim.
    Supported,
    /// The record shows the opposite.
    Contradicted,
    /// Nothing recorded backs it.
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClaimCheck {
    pub kind: ClaimKind,
    /// The words of the claim (an excerpt, or the file path).
    pub quote: String,
    pub support: Support,
    /// Why, citing call ids where there are any.
    pub explanation: String,
}
