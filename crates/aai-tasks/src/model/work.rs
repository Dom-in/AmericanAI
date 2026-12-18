//! What a task asks for and what it produced: specs, results, deliverables,
//! evidence and failures.

use super::*;

/// What a task must achieve and what it needs. Stored as JSON in `tasks.spec`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskSpec {
    /// Free-form label such as "rust_development", "research" or "testing";
    /// the key for per-kind performance learning.
    pub kind: Option<String>,
    /// Each criterion must be backed by passing evidence before the task can complete.
    pub acceptance_criteria: Vec<String>,
    pub required_skills: Vec<String>,
    pub required_tools: Vec<String>,
    pub required_capabilities: Vec<String>,
    /// Relative size of the work. Unit-less: use one unit (points, minutes)
    /// consistently within a project, because progress is weighted by it.
    pub estimated_effort: Option<f64>,
    pub budget_usd: Option<f64>,
    /// Opaque hint for the model router; this crate never interprets it.
    pub model_policy: Option<serde_json::Value>,
    pub attachments: Vec<Attachment>,
}

/// A reference to supporting material (file path, URL, document id).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub name: String,
    pub location: String,
    #[serde(default)]
    pub media_type: Option<String>,
}

/// What a task produced and the proof that it meets its criteria. Stored as JSON in `tasks.result`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskResult {
    pub summary: String,
    pub deliverables: Vec<Deliverable>,
    pub evidence: Vec<Evidence>,
    pub test_results: Option<TestResults>,
    pub failure: Option<FailureInfo>,
    /// The structured hand-in written when the work was finished.
    pub completion_report: Option<CompletionReport>,
}

/// What was done, in a form a manager can act on. Stored with the result.
/// It documents the work; it is not evidence and verifies nothing by itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompletionReport {
    pub summary: String,
    /// What changed (files, behaviour, configuration).
    pub what_changed: Vec<String>,
    /// How the outcome was checked.
    pub how_verified: Vec<String>,
    /// Work this task uncovered but did not do.
    pub follow_ups: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deliverable {
    pub name: String,
    /// Free-form type label: "code", "document", "dataset", ...
    pub kind: String,
    pub location: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    Test,
    Review,
    Artifact,
    Measurement,
    Manual,
}

/// One piece of proof about a task's outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    /// Index into `TaskSpec::acceptance_criteria` this evidence speaks to.
    /// `None` is general evidence that verifies no specific criterion.
    #[serde(default)]
    pub criterion_index: Option<usize>,
    pub kind: EvidenceKind,
    pub description: String,
    pub passed: bool,
    #[serde(default)]
    pub verified_by: Option<EmployeeId>,
    /// Where the proof lives: test run id, review link, artifact path.
    #[serde(default)]
    pub reference: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TestResults {
    pub passed: u32,
    pub failed: u32,
    pub skipped: u32,
    pub details: Option<String>,
}

/// Root-cause bucket for a failed attempt, used for performance learning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCategory {
    Model,
    Instruction,
    Tool,
    Environment,
    Planning,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailureInfo {
    pub category: FailureCategory,
    pub message: String,
}

impl FailureCategory {
    pub const ALL: [FailureCategory; 6] = [
        FailureCategory::Model,
        FailureCategory::Instruction,
        FailureCategory::Tool,
        FailureCategory::Environment,
        FailureCategory::Planning,
        FailureCategory::Unknown,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            FailureCategory::Model => "model",
            FailureCategory::Instruction => "instruction",
            FailureCategory::Tool => "tool",
            FailureCategory::Environment => "environment",
            FailureCategory::Planning => "planning",
            FailureCategory::Unknown => "unknown",
        }
    }
}

impl FromStr for FailureCategory {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        FailureCategory::ALL
            .into_iter()
            .find(|v| v.as_str() == s)
            .ok_or_else(|| format!("unknown failure category {s:?}"))
    }
}
