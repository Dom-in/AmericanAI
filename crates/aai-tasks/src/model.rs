//! Domain types: projects, tasks, their specifications and results.

use crate::status::{Priority, ProjectStatus, TaskStatus};
use aai_core::id::{CompanyId, DepartmentId, EmployeeId, ProjectId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// A body of work with stated objectives, made of tasks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: ProjectId,
    pub company: CompanyId,
    pub name: String,
    pub description: String,
    pub objectives: Vec<String>,
    pub status: ProjectStatus,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// The unit of work.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: TaskId,
    pub company: CompanyId,
    pub project: Option<ProjectId>,
    /// Parent task when this is a subtask. Fixed at creation.
    pub parent: Option<TaskId>,
    pub department: Option<DepartmentId>,
    pub assignee: Option<EmployeeId>,
    pub title: String,
    pub description: String,
    pub priority: Priority,
    pub status: TaskStatus,
    /// Why the task is in its current status, when that needs explaining
    /// (blocked by a failed dependency, waiting on input, cancelled with its parent).
    pub status_reason: Option<StatusReason>,
    pub spec: TaskSpec,
    pub result: Option<TaskResult>,
    pub deadline: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
}

impl Task {
    /// Past its deadline and not finished or cancelled.
    pub fn is_overdue(&self, now: DateTime<Utc>) -> bool {
        !self.status.is_terminal() && self.deadline.is_some_and(|d| d < now)
    }
}

/// Who or what put a task into its current status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasonSource {
    /// A caller supplied the reason. Manual holds are never lifted automatically.
    Manual,
    /// Derived from the dependency graph; re-evaluated whenever dependencies change.
    Dependency,
    /// Inherited from the parent task (e.g. cancelled together with it).
    Parent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusReason {
    pub source: ReasonSource,
    pub message: String,
}

impl StatusReason {
    pub fn manual(message: impl Into<String>) -> Self {
        Self {
            source: ReasonSource::Manual,
            message: message.into(),
        }
    }

    pub fn dependency(message: impl Into<String>) -> Self {
        Self {
            source: ReasonSource::Dependency,
            message: message.into(),
        }
    }

    pub fn parent(message: impl Into<String>) -> Self {
        Self {
            source: ReasonSource::Parent,
            message: message.into(),
        }
    }
}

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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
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

/// Compact view of a task for lists of related work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskSummary {
    pub id: TaskId,
    pub title: String,
    pub status: TaskStatus,
    pub priority: Priority,
    pub assignee: Option<EmployeeId>,
}

impl From<&Task> for TaskSummary {
    fn from(t: &Task) -> Self {
        Self {
            id: t.id,
            title: t.title.clone(),
            status: t.status,
            priority: t.priority,
            assignee: t.assignee,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_tolerates_the_empty_default_column_value() {
        let spec: TaskSpec = serde_json::from_str("{}").unwrap();
        assert_eq!(spec, TaskSpec::default());
    }

    #[test]
    fn result_json_uses_snake_case_enums() {
        let r = TaskResult {
            summary: "done".into(),
            evidence: vec![Evidence {
                criterion_index: Some(0),
                kind: EvidenceKind::Measurement,
                description: "p95 under 100ms".into(),
                passed: true,
                verified_by: None,
                reference: None,
            }],
            failure: Some(FailureInfo {
                category: FailureCategory::Environment,
                message: "disk full".into(),
            }),
            ..Default::default()
        };
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["evidence"][0]["kind"], "measurement");
        assert_eq!(v["failure"]["category"], "environment");
        assert_eq!(serde_json::from_value::<TaskResult>(v).unwrap(), r);
    }
}
