//! Re-planning: a proposal for getting one blocked or failed task moving
//! again, the data it is made from, and its deterministic validation.

use crate::graph::Graph;
use crate::ids::ReplanId;
use crate::plan::{OwnerSource, PlanTask, Priority, SuggestedOwner, TaskKind};
use crate::resolve::{resolve_owner, resolve_task_owner};
use crate::rules::{vague_reason, words};
use crate::session::{ApprovalRecord, OwnerApproval, PlannerActor};
use crate::validate::{
    IssueCode, PlanLimits, TaskScope, ValidationIssue, ValidationReport, check_tasks,
};
use crate::view::CompanySnapshot;
use aai_core::id::{CompanyId, EmployeeId, ProjectId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::str::FromStr;

/// An escalation question needs at least this many words to be specific.
pub const MIN_ESCALATION_WORDS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplanTrigger {
    Blocked,
    Failed,
}

/// The task being re-planned, as the task engine has it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskSnapshot {
    pub id: TaskId,
    pub project: Option<ProjectId>,
    /// The sink's id of the task's milestone; new tasks join it.
    pub milestone: Option<String>,
    pub title: String,
    pub description: String,
    /// Free-form status label for the prompt.
    pub status: String,
    pub kind: TaskKind,
    pub priority: Priority,
    pub acceptance_criteria: Vec<String>,
    pub required_skills: Vec<String>,
    pub required_tools: Vec<String>,
    pub depends_on: Vec<TaskId>,
    pub assignee: Option<EmployeeId>,
}

/// Another task of the same project, for context and for dependency checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelatedTask {
    pub id: TaskId,
    pub title: String,
    pub status: String,
    pub depends_on: Vec<TaskId>,
    pub assignee: Option<EmployeeId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailureReport {
    /// Root-cause bucket as the task engine names it ("tool", "planning", ...).
    pub category: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub at: DateTime<Utc>,
    pub event: String,
}

/// Input for `PlannerService::propose_replan`. Everything about the task is
/// passed in as data; the planner looks nothing up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplanRequest {
    pub company: CompanyId,
    pub requested_by: PlannerActor,
    pub trigger: ReplanTrigger,
    pub task: TaskSnapshot,
    pub failure: FailureReport,
    /// Oldest first.
    #[serde(default)]
    pub history: Vec<HistoryEntry>,
    /// The other tasks the change may refer to.
    #[serde(default)]
    pub related: Vec<RelatedTask>,
}

/// The one change a replan makes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReplanChange {
    /// Replace the task with smaller tasks. The original is superseded.
    Split { subtasks: Vec<PlanTask> },
    /// Add new tasks the blocked task must wait for.
    AddPrerequisite { prerequisites: Vec<PlanTask> },
    /// Change which existing tasks the blocked task waits for.
    Reorder {
        #[serde(default)]
        add_dependencies: Vec<TaskId>,
        #[serde(default)]
        remove_dependencies: Vec<TaskId>,
    },
    /// Give the task to someone else.
    Reassign { owner: SuggestedOwner },
    /// Ask the owner one specific question.
    Escalate {
        question: String,
        #[serde(default)]
        options: Vec<String>,
    },
}

impl ReplanChange {
    pub fn action(&self) -> &'static str {
        match self {
            ReplanChange::Split { .. } => "split",
            ReplanChange::AddPrerequisite { .. } => "add_prerequisite",
            ReplanChange::Reorder { .. } => "reorder",
            ReplanChange::Reassign { .. } => "reassign",
            ReplanChange::Escalate { .. } => "escalate",
        }
    }

    /// The tasks the change creates.
    pub fn new_tasks(&self) -> &[PlanTask] {
        match self {
            ReplanChange::Split { subtasks } => subtasks,
            ReplanChange::AddPrerequisite { prerequisites } => prerequisites,
            _ => &[],
        }
    }

    fn new_tasks_mut(&mut self) -> &mut [PlanTask] {
        match self {
            ReplanChange::Split { subtasks } => subtasks,
            ReplanChange::AddPrerequisite { prerequisites } => prerequisites,
            _ => &mut [],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Replan {
    /// Why this change addresses the stated cause.
    pub rationale: String,
    pub change: ReplanChange,
}

impl Replan {
    /// Whether the owner must approve this replan under the given policy.
    pub fn requires_owner_approval(&self, policy: OwnerApproval) -> bool {
        policy == OwnerApproval::Required
            || self
                .change
                .new_tasks()
                .iter()
                .any(|t| t.needs_human_approval)
    }

    /// Canonical form of what the change does, ignoring wording that does not
    /// alter it (rationale, reasons, case, punctuation, order of lists). Two
    /// proposals with the same fingerprint are the same proposal.
    pub fn fingerprint(&self) -> String {
        let norm = |s: &str| words(s).join(" ");
        let tasks = |ts: &[PlanTask]| {
            let mut parts: Vec<String> = ts
                .iter()
                .map(|t| {
                    let mut criteria: Vec<String> =
                        t.acceptance_criteria.iter().map(|c| norm(c)).collect();
                    criteria.sort();
                    format!("{}#{}", norm(&t.title), criteria.join("&"))
                })
                .collect();
            parts.sort();
            parts.join("|")
        };
        let ids = |v: &[TaskId]| {
            let mut s: Vec<String> = v.iter().map(ToString::to_string).collect();
            s.sort();
            s.join(",")
        };
        match &self.change {
            ReplanChange::Split { subtasks } => format!("split:{}", tasks(subtasks)),
            ReplanChange::AddPrerequisite { prerequisites } => {
                format!("add_prerequisite:{}", tasks(prerequisites))
            }
            ReplanChange::Reorder {
                add_dependencies,
                remove_dependencies,
            } => format!(
                "reorder:+{}:-{}",
                ids(add_dependencies),
                ids(remove_dependencies)
            ),
            ReplanChange::Reassign { owner } => format!(
                "reassign:{}",
                owner.employee_id.map(|e| e.to_string()).unwrap_or_default()
            ),
            ReplanChange::Escalate { question, .. } => format!("escalate:{}", norm(question)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplanStatus {
    /// A valid proposal waits for approval.
    Proposed,
    Approved,
    /// Terminal.
    Applied,
    /// Terminal.
    Rejected,
    /// No valid proposal could be produced. Terminal.
    Failed,
}

impl ReplanStatus {
    pub const ALL: [ReplanStatus; 5] = [
        ReplanStatus::Proposed,
        ReplanStatus::Approved,
        ReplanStatus::Applied,
        ReplanStatus::Rejected,
        ReplanStatus::Failed,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ReplanStatus::Proposed => "proposed",
            ReplanStatus::Approved => "approved",
            ReplanStatus::Applied => "applied",
            ReplanStatus::Rejected => "rejected",
            ReplanStatus::Failed => "failed",
        }
    }
}

impl fmt::Display for ReplanStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ReplanStatus {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|v| v.as_str() == s)
            .ok_or_else(|| format!("unknown replan status {s:?}"))
    }
}

/// A persisted re-planning attempt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplanRecord {
    pub id: ReplanId,
    pub company: CompanyId,
    pub task: TaskId,
    pub status: ReplanStatus,
    pub request: ReplanRequest,
    /// `None` when no valid proposal was produced (`Failed`).
    pub proposal: Option<Replan>,
    pub warnings: Vec<ValidationIssue>,
    pub model: Option<String>,
    pub attempts: u32,
    pub failure_reason: Option<String>,
    pub approval: Option<ApprovalRecord>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// What applying a replan did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplanApplyReport {
    pub replan: ReplanId,
    pub task: TaskId,
    pub action: String,
    /// New task key -> created task.
    pub created: BTreeMap<String, TaskId>,
    /// True when the replan had been applied completely before this call.
    pub already_applied: bool,
}

/// Deterministic completion of a parsed proposal: resolve owners against the
/// roster and clear fields the model does not control.
pub fn resolve_replan(replan: &mut Replan, request: &ReplanRequest, company: &CompanySnapshot) {
    for t in replan.change.new_tasks_mut() {
        // New tasks join the original task's milestone; the model names none.
        t.milestone = String::new();
        resolve_task_owner(t, company);
    }
    if let ReplanChange::Reassign { owner } = &mut replan.change {
        if owner.employee_id.is_some() {
            owner.resolved_by = Some(OwnerSource::Model);
        } else {
            owner.resolved_by = None;
            if let Some(m) = resolve_owner(
                owner,
                &request.task.required_skills,
                &request.task.required_tools,
                company,
            ) {
                owner.employee_id = Some(m.id);
                owner.resolved_by = Some(OwnerSource::Resolver);
            }
        }
    }
}

/// Validate a (resolved) proposal. `previous` holds the fingerprints of the
/// proposals already made for the same task.
pub fn validate_replan(
    replan: &Replan,
    request: &ReplanRequest,
    company: &CompanySnapshot,
    limits: &PlanLimits,
    previous: &[String],
) -> ValidationReport {
    let mut report = ValidationReport::default();
    let task = &request.task;
    let subject = format!("replan for task {}", task.id);

    if replan.rationale.trim().is_empty() {
        report.error(IssueCode::MissingText, &subject, "the rationale is empty");
    }

    let related_ids: HashSet<TaskId> = request.related.iter().map(|r| r.id).collect();
    // Existing tasks a new task may depend on: everything related except the task itself.
    let mut external: HashSet<String> = related_ids
        .iter()
        .filter(|id| **id != task.id)
        .map(ToString::to_string)
        .collect();
    for d in &task.depends_on {
        if *d != task.id {
            external.insert(d.to_string());
        }
    }

    // The existing graph plus what the change adds, for cycle detection.
    let task_key = task.id.to_string();
    let existing: Vec<(String, Vec<String>)> = request
        .related
        .iter()
        .filter(|r| r.id != task.id)
        .map(|r| {
            (
                r.id.to_string(),
                r.depends_on.iter().map(ToString::to_string).collect(),
            )
        })
        .collect();
    let mut task_deps: Vec<String> = task.depends_on.iter().map(ToString::to_string).collect();
    let mut new_edges: Vec<(String, Vec<String>)> = Vec::new();

    match &replan.change {
        ReplanChange::Split { subtasks } => {
            if subtasks.len() < 2 {
                report.error(
                    IssueCode::InvalidReplan,
                    &subject,
                    "a split needs at least two subtasks",
                );
            }
            check_new_tasks(subtasks, &external, company, limits, &mut report);
            for t in subtasks {
                let mut deps = t.depends_on.clone();
                // Subtasks inherit what the original waited for.
                deps.extend(task_deps.iter().cloned());
                new_edges.push((t.key.clone(), deps));
            }
        }
        ReplanChange::AddPrerequisite { prerequisites } => {
            if prerequisites.is_empty() {
                report.error(
                    IssueCode::InvalidReplan,
                    &subject,
                    "add_prerequisite needs at least one new task",
                );
            }
            check_new_tasks(prerequisites, &external, company, limits, &mut report);
            for t in prerequisites {
                new_edges.push((t.key.clone(), t.depends_on.clone()));
                task_deps.push(t.key.clone());
            }
        }
        ReplanChange::Reorder {
            add_dependencies,
            remove_dependencies,
        } => {
            if add_dependencies.is_empty() && remove_dependencies.is_empty() {
                report.error(
                    IssueCode::InvalidReplan,
                    &subject,
                    "a reorder must add or remove at least one dependency",
                );
            }
            for id in add_dependencies {
                if *id == task.id {
                    report.error(IssueCode::SelfDependency, &subject, "the task cannot depend on itself");
                } else if !related_ids.contains(id) {
                    report.error(
                        IssueCode::UnknownTaskReference,
                        &subject,
                        format!("add_dependencies names task {id}, which is not among the existing tasks in the context"),
                    );
                } else if task.depends_on.contains(id) {
                    report.error(
                        IssueCode::InvalidReplan,
                        &subject,
                        format!("the task already depends on {id}"),
                    );
                } else if remove_dependencies.contains(id) {
                    report.error(
                        IssueCode::InvalidReplan,
                        &subject,
                        format!("task {id} is both added and removed"),
                    );
                } else {
                    task_deps.push(id.to_string());
                }
            }
            for id in remove_dependencies {
                if !task.depends_on.contains(id) {
                    report.error(
                        IssueCode::InvalidReplan,
                        &subject,
                        format!("remove_dependencies names task {id}, which the task does not depend on"),
                    );
                }
                let gone = id.to_string();
                task_deps.retain(|d| *d != gone);
            }
        }
        ReplanChange::Reassign { owner } => match owner.employee_id {
            None => report.error(
                IssueCode::UnknownOwner,
                &subject,
                "no employed roster member matches the proposed role and skills and may use the task's tools",
            ),
            Some(id) => match company.member(id) {
                None => report.error(
                    IssueCode::UnknownOwner,
                    &subject,
                    format!("proposed owner {id} is not on the company roster"),
                ),
                Some(m) if !m.employed => report.error(
                    IssueCode::OwnerNotEmployed,
                    &subject,
                    format!("proposed owner {} ({id}) is no longer employed", m.name),
                ),
                Some(m) => {
                    if task.assignee == Some(id) {
                        report.error(
                            IssueCode::InvalidReplan,
                            &subject,
                            format!("{} already owns the task; a reassignment must name someone else", m.name),
                        );
                    }
                    for tool in &task.required_tools {
                        if !m.tools.iter().any(|x| x == tool) {
                            report.error(
                                IssueCode::ToolNotPermitted,
                                &subject,
                                format!("the task requires tool '{tool}', which {} may not use", m.name),
                            );
                        }
                    }
                }
            },
        },
        ReplanChange::Escalate { question, options } => {
            let n = words(question).len();
            if let Some(reason) = vague_reason(question) {
                report.error(
                    IssueCode::InvalidReplan,
                    &subject,
                    format!("the escalation question is not specific: {}", reason.explain()),
                );
            } else if n < MIN_ESCALATION_WORDS {
                report.error(
                    IssueCode::InvalidReplan,
                    &subject,
                    format!(
                        "the escalation question has {n} words; ask a specific question of at least {MIN_ESCALATION_WORDS} words that the owner can answer in a sentence"
                    ),
                );
            }
            if options.iter().any(|o| o.trim().is_empty()) {
                report.error(IssueCode::MissingText, &subject, "an escalation option is empty");
            }
        }
    }

    // Cycles across the existing tasks and the change.
    let mut graph = Graph::new();
    for (k, deps) in &existing {
        graph.add(k.as_str(), deps.iter().map(String::as_str));
    }
    if !matches!(replan.change, ReplanChange::Split { .. }) {
        graph.add(task_key.as_str(), task_deps.iter().map(String::as_str));
    }
    for (k, deps) in &new_edges {
        graph.add(k.as_str(), deps.iter().map(String::as_str));
    }
    for cycle in graph.cycles() {
        // Cycles among the new tasks alone were already reported by the task checks.
        if cycle.iter().all(|k| new_edges.iter().any(|(n, _)| n == k)) {
            continue;
        }
        report.error_with(
            IssueCode::DependencyCycle,
            &subject,
            format!(
                "the change would create a dependency cycle: {}",
                cycle.join(" -> ")
            ),
            cycle,
        );
    }

    let fingerprint = replan.fingerprint();
    if let Some(pos) = previous.iter().position(|p| *p == fingerprint) {
        report.error(
            IssueCode::RepeatedReplan,
            &subject,
            format!(
                "this is the same change as earlier proposal #{} for the task, which did not resolve the problem; propose a different change or escalate to the owner",
                pos + 1
            ),
        );
    }

    report
}

fn check_new_tasks(
    tasks: &[PlanTask],
    external: &HashSet<String>,
    company: &CompanySnapshot,
    limits: &PlanLimits,
    report: &mut ValidationReport,
) {
    if tasks.len() > limits.max_tasks {
        report.error(
            IssueCode::TooManyTasks,
            "replan",
            format!("{} new tasks (limit {})", tasks.len(), limits.max_tasks),
        );
        return;
    }
    check_tasks(
        &TaskScope {
            tasks,
            external,
            milestones: None,
            company,
            limits,
        },
        report,
    );
    for t in tasks {
        for s in &t.required_skills {
            if !company.has_skill(s) {
                report.warn(
                    IssueCode::MissingStaffingGap,
                    format!("task '{}'", t.key),
                    format!("requires skill '{s}', which nobody employed has"),
                );
            }
        }
    }
}
