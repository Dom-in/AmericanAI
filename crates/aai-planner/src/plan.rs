//! The plan: the planner's own typed, versioned description of the work.
//!
//! These types are what the model is asked to produce (see [`crate::schema`]),
//! what the owner reviews, and what is applied through [`crate::PlanSink`].
//! They deliberately mirror what the task engine accepts (title, description,
//! priority, category, acceptance criteria, skills, tools, effort,
//! dependencies, milestone, assignee) without depending on it.
//!
//! Model output is parsed strictly: unknown fields are rejected.

use aai_core::id::EmployeeId;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Version of the [`Plan`] document format. Stored with every plan.
pub const PLAN_VERSION: u32 = 1;

fn plan_version() -> u32 {
    PLAN_VERSION
}

/// A reviewable plan for one objective.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    /// Format version; always [`PLAN_VERSION`] for plans produced by this build.
    #[serde(default = "plan_version")]
    pub version: u32,
    /// The owner's objective, verbatim. Set by the planner, never by the model.
    #[serde(default)]
    pub objective: String,
    /// Short name for the project the plan creates.
    pub project_name: String,
    /// What will be built and how, in a few sentences.
    pub summary: String,
    /// Things taken as true without confirmation.
    #[serde(default)]
    pub assumptions: Vec<String>,
    /// Things only the owner can answer.
    #[serde(default)]
    pub open_questions: Vec<OpenQuestion>,
    #[serde(default)]
    pub risks: Vec<Risk>,
    /// In delivery order.
    pub milestones: Vec<Milestone>,
    pub tasks: Vec<PlanTask>,
    /// Skills the plan needs that nobody employed has. Suggestions only:
    /// the planner never hires.
    #[serde(default)]
    pub staffing_gaps: Vec<StaffingGap>,
}

impl Plan {
    pub fn task(&self, key: &str) -> Option<&PlanTask> {
        self.tasks.iter().find(|t| t.key == key)
    }

    /// Questions that have no answer yet and block at least one task.
    pub fn blocking_questions(&self) -> impl Iterator<Item = &OpenQuestion> {
        self.open_questions
            .iter()
            .filter(|q| q.answer.is_none() && !q.blocks.is_empty())
    }

    /// Whether any task was marked as needing a human's approval.
    pub fn has_human_approval_tasks(&self) -> bool {
        self.tasks.iter().any(|t| t.needs_human_approval)
    }
}

/// A question for the owner, and the tasks that cannot start without the answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenQuestion {
    pub key: String,
    pub question: String,
    /// Keys of the tasks the question blocks. Empty: nice to know, blocks nothing.
    #[serde(default)]
    pub blocks: Vec<String>,
    /// The owner's answer once given. Filled in by the planner from recorded answers.
    #[serde(default)]
    pub answer: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Risk {
    pub description: String,
    pub severity: Severity,
    #[serde(default)]
    pub mitigation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Milestone {
    pub key: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// What must be true for the milestone to count as reached.
    pub exit_criteria: Vec<String>,
}

/// What kind of work a task is. Mirrors the task engine's categories; the
/// snake_case name is also the value to use for its free-form `kind` label.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    Feature,
    Bug,
    Improvement,
    Research,
    TechDebt,
    Infrastructure,
    Documentation,
    Testing,
    Release,
    #[default]
    Other,
}

impl TaskKind {
    pub const ALL: [TaskKind; 10] = [
        TaskKind::Feature,
        TaskKind::Bug,
        TaskKind::Improvement,
        TaskKind::Research,
        TaskKind::TechDebt,
        TaskKind::Infrastructure,
        TaskKind::Documentation,
        TaskKind::Testing,
        TaskKind::Release,
        TaskKind::Other,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            TaskKind::Feature => "feature",
            TaskKind::Bug => "bug",
            TaskKind::Improvement => "improvement",
            TaskKind::Research => "research",
            TaskKind::TechDebt => "tech_debt",
            TaskKind::Infrastructure => "infrastructure",
            TaskKind::Documentation => "documentation",
            TaskKind::Testing => "testing",
            TaskKind::Release => "release",
            TaskKind::Other => "other",
        }
    }
}

impl fmt::Display for TaskKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Mirrors the task engine's priorities.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Low,
    #[default]
    Normal,
    High,
    Critical,
}

impl Priority {
    pub fn as_str(self) -> &'static str {
        match self {
            Priority::Low => "low",
            Priority::Normal => "normal",
            Priority::High => "high",
            Priority::Critical => "critical",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EstimateUnit {
    Points,
    Hours,
    Days,
}

/// A size estimate. Optional on a task, and when present it must say what it
/// is based on: a number without a basis is rejected rather than stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Estimate {
    pub value: f64,
    pub unit: EstimateUnit,
    /// Where the number comes from (a comparable finished task, a count of
    /// screens or endpoints, a measured rate).
    pub basis: String,
}

/// Position in the company hierarchy. Mirrors the organisation's role kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnerRole {
    Ceo,
    Director,
    Manager,
    Specialist,
}

impl OwnerRole {
    pub fn as_str(self) -> &'static str {
        match self {
            OwnerRole::Ceo => "ceo",
            OwnerRole::Director => "director",
            OwnerRole::Manager => "manager",
            OwnerRole::Specialist => "specialist",
        }
    }

    /// Seniority: higher outranks lower.
    pub fn rank(self) -> u8 {
        match self {
            OwnerRole::Ceo => 3,
            OwnerRole::Director => 2,
            OwnerRole::Manager => 1,
            OwnerRole::Specialist => 0,
        }
    }
}

/// Who picked the concrete employee of a [`SuggestedOwner`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnerSource {
    /// The model named an employee from the roster it was shown.
    Model,
    /// The deterministic resolver matched role and skills against the roster.
    Resolver,
}

/// Who should own a task. Either a roster member named by id, or a
/// description (role and/or skills) that the planner resolves against the
/// roster. A proposal only: nothing is assigned before the plan is applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuggestedOwner {
    #[serde(default)]
    pub employee_id: Option<EmployeeId>,
    #[serde(default)]
    pub role: Option<OwnerRole>,
    #[serde(default)]
    pub skills: Vec<String>,
    /// Why this owner fits.
    #[serde(default)]
    pub reason: String,
    /// Set by the planner after parsing; never trusted from model output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_by: Option<OwnerSource>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanTask {
    /// Short identifier, unique in the plan, used by `depends_on` and questions.
    pub key: String,
    pub title: String,
    pub description: String,
    pub kind: TaskKind,
    /// Each must be objectively checkable: completion is gated on evidence per criterion.
    pub acceptance_criteria: Vec<String>,
    #[serde(default)]
    pub required_skills: Vec<String>,
    #[serde(default)]
    pub required_tools: Vec<String>,
    #[serde(default)]
    pub priority: Priority,
    #[serde(default)]
    pub estimate: Option<Estimate>,
    /// Keys of the tasks that must be completed first.
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// Key of the milestone the task counts towards.
    #[serde(default)]
    pub milestone: String,
    #[serde(default)]
    pub suggested_owner: Option<SuggestedOwner>,
    /// The task may only run after a human has approved it.
    #[serde(default)]
    pub needs_human_approval: bool,
    /// Why approval is needed. Required when `needs_human_approval` is set.
    #[serde(default)]
    pub approval_reason: Option<String>,
}

impl PlanTask {
    /// The employee the task would be assigned to, if one is known.
    pub fn owner_id(&self) -> Option<EmployeeId> {
        self.suggested_owner.as_ref().and_then(|o| o.employee_id)
    }

    /// Title, description and criteria as one text, for rule matching.
    pub(crate) fn searchable_text(&self) -> String {
        let mut s = String::with_capacity(self.title.len() + self.description.len() + 64);
        s.push_str(&self.title);
        s.push('\n');
        s.push_str(&self.description);
        for c in &self.acceptance_criteria {
            s.push('\n');
            s.push_str(c);
        }
        s
    }
}

/// A skill the plan needs and nobody employed has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaffingGap {
    pub skill: String,
    /// Keys of the tasks that need the skill.
    #[serde(default)]
    pub needed_by: Vec<String>,
    /// A recruitment or training suggestion for the owner to decide on.
    pub suggestion: String,
}
