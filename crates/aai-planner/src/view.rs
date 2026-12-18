//! The three seams to the rest of the system.
//!
//! The planner depends on no other subsystem. It reads the company through
//! [`CompanyView`], calls a model through [`PlannerModel`] and creates work
//! through [`PlanSink`]; the application implements all three over the
//! organisation, router and task services.
//!
//! All three traits report failures as [`CoreError`], which every subsystem
//! error already converts into.

use crate::ids::{PlanSessionId, ReplanId};
use crate::plan::{OwnerRole, Priority, TaskKind};
use aai_core::CoreResult;
use aai_core::id::{CompanyId, EmployeeId, ProjectId, TaskId};
use aai_gateway::types::{ChatRequest, ChatResponse};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::fmt;

// ---------------------------------------------------------------------------
// PlannerModel
// ---------------------------------------------------------------------------

/// The language model that drafts, critiques and re-plans.
///
/// Implement it over the model router (or a gateway provider). The request's
/// `model` is empty unless [`crate::PlannerConfig::model`] is set, so a router
/// is free to choose. The planner sends one request at a time and does its own
/// bounded repair loop; an implementation should not retry on invalid output.
#[async_trait]
pub trait PlannerModel: Send + Sync {
    async fn complete(&self, request: ChatRequest) -> CoreResult<ChatResponse>;
}

// ---------------------------------------------------------------------------
// CompanyView
// ---------------------------------------------------------------------------

/// What the planner needs to know about a company.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompanyProfile {
    pub id: CompanyId,
    pub name: String,
    pub mission: String,
    pub description: String,
    /// Tool ids the company allows at all. `None`: not known, in which case a
    /// tool is accepted when at least one employed member may use it.
    pub allowed_tools: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberSkill {
    pub name: String,
    /// 1 (novice) to 5 (expert).
    pub level: u8,
}

/// One employee as the planner sees them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RosterMember {
    pub id: EmployeeId,
    pub name: String,
    pub title: String,
    pub role: OwnerRole,
    pub department: Option<String>,
    pub manager: Option<EmployeeId>,
    /// False for retired (and, if the application chooses, suspended)
    /// employees: they are shown to nobody and can own nothing.
    pub employed: bool,
    /// Free-form current status for the prompt ("available", "working").
    pub status: String,
    pub skills: Vec<MemberSkill>,
    /// Tool ids this employee may use.
    pub tools: Vec<String>,
    /// Workload: tasks currently owned and not finished.
    pub open_tasks: u32,
}

/// A project that already exists, so the plan does not duplicate it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExistingProject {
    pub id: ProjectId,
    pub name: String,
    pub status: String,
    pub summary: String,
    pub open_tasks: u32,
}

/// Supporting text: repository notes, a README excerpt, a brief from the
/// owner. Always treated as untrusted data in prompts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextDocument {
    pub title: String,
    pub text: String,
}

/// Read access to a company. Implemented by the application over the
/// organisation and task services.
#[async_trait]
pub trait CompanyView: Send + Sync {
    /// `Ok(None)` when the company does not exist.
    async fn company_profile(&self, company: CompanyId) -> CoreResult<Option<CompanyProfile>>;

    /// Every employee, with skills, permitted tools and current workload.
    async fn roster(&self, company: CompanyId) -> CoreResult<Vec<RosterMember>>;

    async fn existing_projects(&self, company: CompanyId) -> CoreResult<Vec<ExistingProject>>;

    /// Repository or knowledge-base text relevant to the objective. Optional.
    async fn context_documents(
        &self,
        _company: CompanyId,
        _objective: &str,
    ) -> CoreResult<Vec<ContextDocument>> {
        Ok(Vec::new())
    }
}

/// Everything read from a [`CompanyView`] for one planning step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompanySnapshot {
    pub profile: CompanyProfile,
    pub roster: Vec<RosterMember>,
    pub projects: Vec<ExistingProject>,
    pub documents: Vec<ContextDocument>,
}

impl CompanySnapshot {
    pub fn member(&self, id: EmployeeId) -> Option<&RosterMember> {
        self.roster.iter().find(|m| m.id == id)
    }

    pub fn employed(&self) -> impl Iterator<Item = &RosterMember> {
        self.roster.iter().filter(|m| m.employed)
    }

    /// Whether at least one employed member has the skill.
    pub fn has_skill(&self, skill: &str) -> bool {
        self.employed().any(|m| member_has_skill(m, skill))
    }

    /// Whether the company allows the tool and at least one employed member may use it.
    pub fn tool_available(&self, tool: &str) -> bool {
        let allowed = self
            .profile
            .allowed_tools
            .as_ref()
            .is_none_or(|a| a.iter().any(|t| t == tool));
        allowed && self.employed().any(|m| m.tools.iter().any(|t| t == tool))
    }
}

/// Canonical form of a skill name: lower-case words separated by single
/// spaces; `+` and `#` are kept so "C++" and "C#" stay distinct from "C".
/// Same rule as the organisation's skill normalisation.
pub fn normalize_skill(name: &str) -> String {
    let mapped: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '+' || c == '#' {
                c
            } else {
                ' '
            }
        })
        .flat_map(char::to_lowercase)
        .collect();
    mapped.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Two skill names match when their normalised forms are equal, or when every
/// word of one appears in the other ("rust" matches "rust development").
pub fn skills_match(a: &str, b: &str) -> bool {
    let (a, b) = (normalize_skill(a), normalize_skill(b));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    let aw: Vec<&str> = a.split(' ').collect();
    let bw: Vec<&str> = b.split(' ').collect();
    aw.iter().all(|w| bw.contains(w)) || bw.iter().all(|w| aw.contains(w))
}

pub(crate) fn member_has_skill(member: &RosterMember, skill: &str) -> bool {
    member.skills.iter().any(|s| skills_match(&s.name, skill))
}

// ---------------------------------------------------------------------------
// PlanSink
// ---------------------------------------------------------------------------

/// What is being applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "scope", content = "id", rename_all = "snake_case")]
pub enum OriginScope {
    Session(PlanSessionId),
    Replan(ReplanId),
}

impl OriginScope {
    pub(crate) fn kind_str(self) -> &'static str {
        match self {
            OriginScope::Session(_) => "session",
            OriginScope::Replan(_) => "replan",
        }
    }

    pub(crate) fn id_string(self) -> String {
        match self {
            OriginScope::Session(id) => id.to_string(),
            OriginScope::Replan(id) => id.to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Project,
    Milestone,
    Task,
}

impl ItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ItemKind::Project => "project",
            ItemKind::Milestone => "milestone",
            ItemKind::Task => "task",
        }
    }
}

/// Stable identity of one thing a plan creates: which session or replan, and
/// which key in it. The sink must store it with what it creates (for example
/// as an attachment or link whose location is [`Origin::uri`]) and be able to
/// find the created entity again by it: that is what lets an interrupted
/// apply resume without creating anything twice.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Origin {
    pub scope: OriginScope,
    pub kind: ItemKind,
    pub key: String,
}

impl Origin {
    /// `planner://session/<session id>/task/<key>` (or `replan`, `project`, `milestone`).
    pub fn uri(&self) -> String {
        format!(
            "planner://{}/{}/{}/{}",
            self.scope.kind_str(),
            self.scope.id_string(),
            self.kind.as_str(),
            self.key
        )
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.uri())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectDraft {
    pub origin: Origin,
    pub company: CompanyId,
    pub name: String,
    /// The plan summary.
    pub description: String,
    /// The owner's objective.
    pub objectives: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MilestoneDraft {
    pub origin: Origin,
    pub company: CompanyId,
    pub project: ProjectId,
    pub name: String,
    pub description: String,
    pub exit_criteria: Vec<String>,
    /// 0-based position in the plan.
    pub order: u32,
}

/// Why a task must stay held even when its dependencies are complete.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TaskHold {
    /// A human must approve the task before it runs.
    NeedsHumanApproval { reason: String },
}

/// One task to create. Maps field by field onto the task engine's new-task
/// input: `kind` is the category (and `kind.as_str()` the spec's kind label),
/// `estimated_effort` the unit-less effort, `dependencies` and `assignee` the
/// fields of the same name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskDraft {
    pub origin: Origin,
    pub company: CompanyId,
    pub project: Option<ProjectId>,
    /// The id the sink returned for the task's milestone.
    pub milestone: Option<String>,
    pub title: String,
    pub description: String,
    pub kind: TaskKind,
    pub priority: Priority,
    pub acceptance_criteria: Vec<String>,
    pub required_skills: Vec<String>,
    pub required_tools: Vec<String>,
    pub estimated_effort: Option<f64>,
    /// Unit and basis of the estimate, for the task description or a comment.
    pub estimate_note: Option<String>,
    /// Already created tasks that must complete first.
    pub dependencies: Vec<TaskId>,
    /// The proposed owner. Earmarked only: see [`PlanSink::create_task`].
    pub assignee: Option<EmployeeId>,
    pub hold: Option<TaskHold>,
}

/// Creates and changes work on behalf of the planner. Implemented by the
/// application over the task service.
///
/// # Contract
///
/// * **Origins.** Everything created carries its [`Origin`]; `find_*` returns
///   the entity created for an origin, or `None`. The planner calls `find_*`
///   before every `create_*`.
/// * **Nothing runs early.** `create_task` must create the task in a state in
///   which no agent starts it (the task engine's `Planned`), with its
///   dependencies and its assignee merely earmarked. Work may only start after
///   [`PlanSink::release_plan`], and a task with a [`TaskHold`] stays held
///   (the task engine's `Waiting`) until a human lifts the hold.
/// * **Idempotent changes.** `add_dependency`, `remove_dependency`,
///   `assign_task`, `requeue_task`, `supersede_task`, `escalate_to_owner` and
///   `release_plan` may be called again with the same arguments after an
///   interrupted apply and must then have no further effect.
#[async_trait]
pub trait PlanSink: Send + Sync {
    async fn find_project(&self, origin: &Origin) -> CoreResult<Option<ProjectId>>;
    async fn create_project(&self, draft: &ProjectDraft) -> CoreResult<ProjectId>;

    /// Milestone ids are opaque to the planner.
    async fn find_milestone(&self, origin: &Origin) -> CoreResult<Option<String>>;
    async fn create_milestone(&self, draft: &MilestoneDraft) -> CoreResult<String>;

    async fn find_task(&self, origin: &Origin) -> CoreResult<Option<TaskId>>;
    async fn create_task(&self, draft: &TaskDraft) -> CoreResult<TaskId>;

    /// Everything of the plan exists: let the tasks whose dependencies allow
    /// it become runnable. `tasks` lists every task of the plan.
    async fn release_plan(&self, project: ProjectId, tasks: &[TaskId]) -> CoreResult<()>;

    /// `task` must wait for `depends_on`.
    async fn add_dependency(&self, task: TaskId, depends_on: TaskId) -> CoreResult<()>;
    async fn remove_dependency(&self, task: TaskId, depends_on: TaskId) -> CoreResult<()>;
    async fn assign_task(&self, task: TaskId, employee: EmployeeId) -> CoreResult<()>;

    /// Put a blocked or failed task back in the queue (the task engine's
    /// retry), to start once its dependencies allow.
    async fn requeue_task(&self, task: TaskId, reason: &str) -> CoreResult<()>;

    /// `task` was split: `replacements` now stand for it. The sink cancels the
    /// original and makes everything that depended on it depend on the
    /// replacements instead.
    async fn supersede_task(&self, task: TaskId, replacements: &[TaskId]) -> CoreResult<()>;

    /// Put a question about `task` to the owner. The task stays as it is.
    async fn escalate_to_owner(
        &self,
        task: TaskId,
        question: &str,
        options: &[String],
    ) -> CoreResult<()>;
}
