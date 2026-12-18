//! Deterministic plan validation. No model is involved: these are the checks
//! a plan must pass whoever (or whatever) wrote it.
//!
//! Errors make a plan unacceptable; warnings are attached to the revision for
//! the reviewer. Every issue names the rule ([`IssueCode`]), the thing it is
//! about and, where there is one, the path or list of keys involved.

use crate::graph::Graph;
use crate::plan::{EstimateUnit, Milestone, Plan, PlanTask};
use crate::rules::{sensitive_matches, vague_reason};
use crate::view::{CompanySnapshot, member_has_skill};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;

/// Size bounds (errors) and granularity thresholds (warnings).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanLimits {
    /// Error above this many tasks.
    pub max_tasks: usize,
    /// Error above this many milestones.
    pub max_milestones: usize,
    /// Error when the longest dependency chain has more tasks than this.
    pub max_depth: usize,
    /// Warning: a task with more acceptance criteria than this is probably several tasks.
    pub warn_criteria_per_task: usize,
    /// Warning: a task with more direct dependencies than this is probably an integration step that needs splitting.
    pub warn_dependencies_per_task: usize,
    /// Warning: a title longer than this many characters usually describes more than one thing.
    pub warn_title_chars: usize,
    /// Warning: a description shorter than this many characters gives the assignee too little to work from.
    pub warn_min_description_chars: usize,
    /// Warning: an estimate above this value (in the plan's unit) suggests the task is too coarse.
    pub warn_estimate_above: f64,
    /// Warning: a milestone with more tasks than this is probably two milestones.
    pub warn_tasks_per_milestone: usize,
}

impl Default for PlanLimits {
    fn default() -> Self {
        Self {
            max_tasks: 60,
            max_milestones: 12,
            max_depth: 12,
            warn_criteria_per_task: 8,
            warn_dependencies_per_task: 6,
            warn_title_chars: 120,
            warn_min_description_chars: 20,
            warn_estimate_above: 40.0,
            warn_tasks_per_milestone: 20,
        }
    }
}

/// The rule an issue comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueCode {
    // --- errors ---
    /// A required text (project name, summary, title, question) is empty.
    MissingText,
    /// The plan has no tasks or no milestones.
    EmptyPlan,
    /// A key is empty, too long, has characters outside `[A-Za-z0-9._-]` or looks like a UUID.
    InvalidKey,
    /// Two tasks, milestones or questions share a key.
    DuplicateKey,
    /// `depends_on` names a task that does not exist.
    DanglingDependency,
    /// A task depends on itself.
    SelfDependency,
    /// Tasks depend on each other in a loop; `related` is the loop.
    DependencyCycle,
    /// A task has no acceptance criteria.
    NoAcceptanceCriteria,
    /// A criterion is empty, too short or a known vague phrase.
    VagueCriterion,
    /// A task names no milestone.
    MissingMilestone,
    /// A task names a milestone that does not exist.
    UnknownMilestone,
    /// A milestone has no exit criteria, or a vague one.
    MilestoneExitCriteria,
    /// A task depends on a task of a later milestone.
    MilestoneOrder,
    TooManyTasks,
    TooManyMilestones,
    /// The longest dependency chain exceeds the limit; `related` is the chain.
    TooDeep,
    /// The suggested owner is not on the roster.
    UnknownOwner,
    /// The suggested owner is no longer employed.
    OwnerNotEmployed,
    /// A required tool is not among those the suggested owner may use.
    ToolNotPermitted,
    /// A required tool is not allowed in the company, or nobody employed may use it.
    ToolUnavailable,
    /// The task grants permissions, hires people or changes security policy
    /// and is not marked `needs_human_approval`.
    SensitiveWithoutApproval,
    /// `needs_human_approval` without a reason.
    ApprovalWithoutReason,
    /// An estimate that is not a positive finite number.
    InvalidEstimate,
    /// An estimate with no stated basis.
    EstimateWithoutBasis,
    /// Estimates in one plan use different units.
    MixedEstimateUnits,
    /// A question, staffing gap or change refers to a task that does not exist.
    UnknownTaskReference,
    /// A required skill nobody employed has is missing from `staffing_gaps`.
    MissingStaffingGap,
    /// A re-planning proposal that is not allowed as it stands.
    InvalidReplan,
    /// A re-planning proposal identical to one already tried for the task.
    RepeatedReplan,

    // --- warnings ---
    /// Granularity: too many acceptance criteria for one task.
    TooManyCriteria,
    /// Granularity: too many direct dependencies.
    TooManyDependencies,
    /// Granularity: title too long.
    LongTitle,
    /// Granularity: description too short to act on.
    ThinDescription,
    /// Granularity: estimate so large the task should be split.
    LargeEstimate,
    /// Granularity: a milestone holds too many tasks.
    CrowdedMilestone,
    /// A milestone no task counts towards.
    EmptyMilestone,
    /// The same criterion twice in one task.
    DuplicateCriterion,
    /// No owner was suggested, or none could be resolved.
    Unowned,
    /// The suggested owner's role differs from the role the plan asked for.
    OwnerRoleMismatch,
    /// The suggested owner has none of the task's required skills.
    OwnerLacksSkills,
    /// A staffing gap names a skill somebody employed already has.
    UnneededStaffingGap,
    /// The task was marked for human approval; nothing is wrong, the reviewer should know.
    NeedsHumanApproval,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationIssue {
    pub code: IssueCode,
    /// What the issue is about: `task 'key'`, `milestone 'key'`, `plan`.
    pub subject: String,
    pub message: String,
    /// Keys involved, in order (the cycle path, the too-long chain).
    #[serde(default)]
    pub related: Vec<String>,
}

impl fmt::Display for ValidationIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.subject, self.message)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationReport {
    pub errors: Vec<ValidationIssue>,
    pub warnings: Vec<ValidationIssue>,
}

impl ValidationReport {
    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
    }

    pub fn has_error(&self, code: IssueCode) -> bool {
        self.errors.iter().any(|i| i.code == code)
    }

    pub fn has_warning(&self, code: IssueCode) -> bool {
        self.warnings.iter().any(|i| i.code == code)
    }

    pub(crate) fn error(
        &mut self,
        code: IssueCode,
        subject: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.errors.push(ValidationIssue {
            code,
            subject: subject.into(),
            message: message.into(),
            related: Vec::new(),
        });
    }

    pub(crate) fn error_with(
        &mut self,
        code: IssueCode,
        subject: impl Into<String>,
        message: impl Into<String>,
        related: Vec<String>,
    ) {
        self.errors.push(ValidationIssue {
            code,
            subject: subject.into(),
            message: message.into(),
            related,
        });
    }

    pub(crate) fn warn(
        &mut self,
        code: IssueCode,
        subject: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.warnings.push(ValidationIssue {
            code,
            subject: subject.into(),
            message: message.into(),
            related: Vec::new(),
        });
    }

    /// The errors as the numbered list fed back to the model.
    pub fn render_errors(&self) -> Vec<String> {
        self.errors.iter().map(|e| e.to_string()).collect()
    }
}

pub(crate) const MAX_KEY_CHARS: usize = 64;

/// Why a key is not acceptable, if it is not.
pub(crate) fn key_problem(key: &str) -> Option<String> {
    if key.is_empty() {
        return Some("the key is empty".into());
    }
    if key.chars().count() > MAX_KEY_CHARS {
        return Some(format!("the key is longer than {MAX_KEY_CHARS} characters"));
    }
    if !key
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Some("a key may only contain letters, digits, '.', '_' and '-'".into());
    }
    if uuid::Uuid::parse_str(key).is_ok() {
        return Some("a key must not be a UUID (those are reserved for existing tasks)".into());
    }
    None
}

fn task_subject(key: &str) -> String {
    format!("task '{key}'")
}

/// What a set of tasks is checked against.
pub(crate) struct TaskScope<'a> {
    pub tasks: &'a [PlanTask],
    /// Dependency targets that exist outside the set (existing task ids, for replans).
    pub external: &'a HashSet<String>,
    /// The plan's milestones; `None` when the tasks join an existing
    /// milestone and name none (replans).
    pub milestones: Option<&'a [Milestone]>,
    pub company: &'a CompanySnapshot,
    pub limits: &'a PlanLimits,
}

/// The per-task rules, shared by plans and replans. Returns whether the
/// dependency graph among the tasks is acyclic.
pub(crate) fn check_tasks(scope: &TaskScope<'_>, report: &mut ValidationReport) -> bool {
    let TaskScope {
        tasks,
        external,
        milestones,
        company,
        limits,
    } = scope;

    // Keys.
    let mut seen: HashSet<&str> = HashSet::new();
    for t in *tasks {
        if let Some(problem) = key_problem(&t.key) {
            report.error(IssueCode::InvalidKey, task_subject(&t.key), problem);
        }
        if !seen.insert(t.key.as_str()) {
            report.error(
                IssueCode::DuplicateKey,
                task_subject(&t.key),
                "more than one task has this key",
            );
        }
        if external.contains(&t.key) {
            report.error(
                IssueCode::DuplicateKey,
                task_subject(&t.key),
                "the key is already used by an existing task",
            );
        }
    }

    let milestone_index: Option<HashMap<&str, usize>> = milestones.map(|ms| {
        ms.iter()
            .enumerate()
            .map(|(i, m)| (m.key.as_str(), i))
            .collect()
    });
    let task_milestone: HashMap<&str, usize> = match &milestone_index {
        Some(index) => tasks
            .iter()
            .filter_map(|t| {
                index
                    .get(t.milestone.as_str())
                    .map(|i| (t.key.as_str(), *i))
            })
            .collect(),
        None => HashMap::new(),
    };

    let mut units: Vec<(EstimateUnit, &str)> = Vec::new();
    for t in *tasks {
        let subject = task_subject(&t.key);

        if t.title.trim().is_empty() {
            report.error(IssueCode::MissingText, &subject, "the title is empty");
        }

        // Acceptance criteria.
        if t.acceptance_criteria.is_empty() {
            report.error(
                IssueCode::NoAcceptanceCriteria,
                &subject,
                "the task has no acceptance criteria; add at least one that can be checked objectively",
            );
        }
        let mut criteria_seen: HashSet<String> = HashSet::new();
        for (i, c) in t.acceptance_criteria.iter().enumerate() {
            if let Some(reason) = vague_reason(c) {
                report.error(
                    IssueCode::VagueCriterion,
                    &subject,
                    format!(
                        "acceptance criterion #{} ({:?}) is not checkable: {}",
                        i + 1,
                        c,
                        reason.explain()
                    ),
                );
            } else if !criteria_seen.insert(c.trim().to_lowercase()) {
                report.warn(
                    IssueCode::DuplicateCriterion,
                    &subject,
                    format!("acceptance criterion #{} repeats an earlier one", i + 1),
                );
            }
        }

        // Milestone.
        if let Some(index) = &milestone_index {
            if t.milestone.trim().is_empty() {
                report.error(
                    IssueCode::MissingMilestone,
                    &subject,
                    "the task belongs to no milestone",
                );
            } else if !index.contains_key(t.milestone.as_str()) {
                report.error(
                    IssueCode::UnknownMilestone,
                    &subject,
                    format!("milestone '{}' does not exist in the plan", t.milestone),
                );
            }
        }

        // Dependencies.
        let mut deps_seen: HashSet<&str> = HashSet::new();
        for d in &t.depends_on {
            if !deps_seen.insert(d.as_str()) {
                continue;
            }
            if *d == t.key {
                report.error(
                    IssueCode::SelfDependency,
                    &subject,
                    "the task depends on itself",
                );
            } else if !seen.contains(d.as_str()) && !external.contains(d) {
                report.error(
                    IssueCode::DanglingDependency,
                    &subject,
                    format!("depends on '{d}', which does not exist"),
                );
            } else if let (Some(mine), Some(theirs)) = (
                task_milestone.get(t.key.as_str()),
                task_milestone.get(d.as_str()),
            ) && theirs > mine
            {
                report.error_with(
                    IssueCode::MilestoneOrder,
                    &subject,
                    format!(
                        "depends on '{d}', which belongs to a later milestone; move one of them or reorder the milestones"
                    ),
                    vec![t.key.clone(), d.clone()],
                );
            }
        }

        // Approval.
        if t.needs_human_approval {
            let why = t
                .approval_reason
                .as_deref()
                .map(str::trim)
                .unwrap_or_default();
            if why.is_empty() {
                report.error(
                    IssueCode::ApprovalWithoutReason,
                    &subject,
                    "needs_human_approval is set without approval_reason",
                );
            } else {
                report.warn(
                    IssueCode::NeedsHumanApproval,
                    &subject,
                    format!("needs human approval: {why}"),
                );
            }
        } else {
            for m in sensitive_matches(&t.searchable_text()) {
                report.error(
                    IssueCode::SensitiveWithoutApproval,
                    &subject,
                    format!(
                        "the task {} (matched: {}) and must set needs_human_approval with an approval_reason, or be removed",
                        m.category.describe(),
                        m.evidence
                    ),
                );
            }
        }

        // Estimate.
        if let Some(e) = &t.estimate {
            if !e.value.is_finite() || e.value <= 0.0 {
                report.error(
                    IssueCode::InvalidEstimate,
                    &subject,
                    format!(
                        "the estimate must be a positive finite number, got {}",
                        e.value
                    ),
                );
            } else if e.value > limits.warn_estimate_above {
                report.warn(
                    IssueCode::LargeEstimate,
                    &subject,
                    format!(
                        "the estimate of {} is above {}; consider splitting the task",
                        e.value, limits.warn_estimate_above
                    ),
                );
            }
            if vague_reason(&e.basis).is_some() {
                report.error(
                    IssueCode::EstimateWithoutBasis,
                    &subject,
                    "the estimate does not say what it is based on; state the basis or leave the estimate out",
                );
            }
            units.push((e.unit, t.key.as_str()));
        }

        check_owner_and_tools(t, company, report);

        // Granularity.
        if t.acceptance_criteria.len() > limits.warn_criteria_per_task {
            report.warn(
                IssueCode::TooManyCriteria,
                &subject,
                format!(
                    "{} acceptance criteria (more than {}); the task probably covers several pieces of work",
                    t.acceptance_criteria.len(),
                    limits.warn_criteria_per_task
                ),
            );
        }
        if deps_seen.len() > limits.warn_dependencies_per_task {
            report.warn(
                IssueCode::TooManyDependencies,
                &subject,
                format!(
                    "{} direct dependencies (more than {})",
                    deps_seen.len(),
                    limits.warn_dependencies_per_task
                ),
            );
        }
        if t.title.chars().count() > limits.warn_title_chars {
            report.warn(
                IssueCode::LongTitle,
                &subject,
                format!(
                    "the title is longer than {} characters",
                    limits.warn_title_chars
                ),
            );
        }
        if t.description.trim().chars().count() < limits.warn_min_description_chars {
            report.warn(
                IssueCode::ThinDescription,
                &subject,
                format!(
                    "the description is shorter than {} characters",
                    limits.warn_min_description_chars
                ),
            );
        }
    }

    if let Some((first_unit, first_key)) = units.first().copied()
        && let Some((_, other_key)) = units.iter().find(|(u, _)| *u != first_unit)
    {
        report.error_with(
            IssueCode::MixedEstimateUnits,
            "plan",
            format!(
                "estimates use different units (for example tasks '{first_key}' and '{other_key}'); use one unit throughout because progress is weighted by it"
            ),
            vec![first_key.to_string(), (*other_key).to_string()],
        );
    }

    // Cycles and depth.
    let mut graph = Graph::new();
    for t in *tasks {
        graph.add(t.key.as_str(), t.depends_on.iter().map(String::as_str));
    }
    let cycles = graph.cycles();
    for cycle in &cycles {
        report.error_with(
            IssueCode::DependencyCycle,
            task_subject(cycle.first().map_or("", String::as_str)),
            format!("dependency cycle: {}", cycle.join(" -> ")),
            cycle.clone(),
        );
    }
    if cycles.is_empty()
        && let Some(chain) = graph.longest_chain()
        && chain.len() > limits.max_depth
    {
        report.error_with(
            IssueCode::TooDeep,
            "plan",
            format!(
                "the longest dependency chain has {} tasks (limit {}): {}",
                chain.len(),
                limits.max_depth,
                chain.join(" -> ")
            ),
            chain,
        );
    }
    cycles.is_empty()
}

fn check_owner_and_tools(t: &PlanTask, company: &CompanySnapshot, report: &mut ValidationReport) {
    let subject = task_subject(&t.key);
    let owner = t.suggested_owner.as_ref();
    let member = match owner.and_then(|o| o.employee_id) {
        Some(id) => match company.member(id) {
            None => {
                report.error(
                    IssueCode::UnknownOwner,
                    &subject,
                    format!("suggested owner {id} is not on the company roster"),
                );
                None
            }
            Some(m) if !m.employed => {
                report.error(
                    IssueCode::OwnerNotEmployed,
                    &subject,
                    format!("suggested owner {} ({id}) is no longer employed", m.name),
                );
                None
            }
            Some(m) => Some(m),
        },
        None => {
            report.warn(
                IssueCode::Unowned,
                &subject,
                if owner.is_some() {
                    "no employed roster member matches the suggested role and skills; the task will be created unassigned"
                } else {
                    "no owner was suggested; the task will be created unassigned"
                },
            );
            None
        }
    };

    if let (Some(m), Some(o)) = (member, owner) {
        if let Some(role) = o.role
            && role != m.role
        {
            report.warn(
                IssueCode::OwnerRoleMismatch,
                &subject,
                format!(
                    "the plan asks for a {} but {} is a {}",
                    role.as_str(),
                    m.name,
                    m.role.as_str()
                ),
            );
        }
        if !t.required_skills.is_empty()
            && !t.required_skills.iter().any(|s| member_has_skill(m, s))
        {
            report.warn(
                IssueCode::OwnerLacksSkills,
                &subject,
                format!("{} has none of the task's required skills", m.name),
            );
        }
    }

    for tool in &t.required_tools {
        match member {
            Some(m) => {
                if !m.tools.iter().any(|x| x == tool) {
                    report.error(
                        IssueCode::ToolNotPermitted,
                        &subject,
                        format!(
                            "requires tool '{tool}', which suggested owner {} may not use (permitted: {})",
                            m.name,
                            if m.tools.is_empty() { "none".to_string() } else { m.tools.join(", ") }
                        ),
                    );
                }
            }
            None => {
                if !company.tool_available(tool) {
                    report.error(
                        IssueCode::ToolUnavailable,
                        &subject,
                        format!(
                            "requires tool '{tool}', which is not allowed in the company or which no employed member may use"
                        ),
                    );
                }
            }
        }
    }
}

/// Validate a whole plan against the company and the limits.
pub fn validate_plan(
    plan: &Plan,
    company: &CompanySnapshot,
    limits: &PlanLimits,
) -> ValidationReport {
    let mut report = ValidationReport::default();

    if plan.project_name.trim().is_empty() {
        report.error(IssueCode::MissingText, "plan", "project_name is empty");
    }
    if plan.summary.trim().is_empty() {
        report.error(IssueCode::MissingText, "plan", "summary is empty");
    }
    if plan.tasks.is_empty() {
        report.error(IssueCode::EmptyPlan, "plan", "the plan has no tasks");
    }
    if plan.milestones.is_empty() {
        report.error(IssueCode::EmptyPlan, "plan", "the plan has no milestones");
    }

    // Bounds first: an oversized plan is rejected without analysing it further.
    let mut oversized = false;
    if plan.tasks.len() > limits.max_tasks {
        oversized = true;
        report.error(
            IssueCode::TooManyTasks,
            "plan",
            format!(
                "the plan has {} tasks (limit {}); plan the first deliverable increment and leave the rest to later plans",
                plan.tasks.len(),
                limits.max_tasks
            ),
        );
    }
    if plan.milestones.len() > limits.max_milestones {
        oversized = true;
        report.error(
            IssueCode::TooManyMilestones,
            "plan",
            format!(
                "the plan has {} milestones (limit {})",
                plan.milestones.len(),
                limits.max_milestones
            ),
        );
    }
    if oversized {
        return report;
    }

    // Milestones.
    let mut milestone_keys: HashSet<&str> = HashSet::new();
    for m in &plan.milestones {
        let subject = format!("milestone '{}'", m.key);
        if let Some(problem) = key_problem(&m.key) {
            report.error(IssueCode::InvalidKey, &subject, problem);
        }
        if !milestone_keys.insert(m.key.as_str()) {
            report.error(
                IssueCode::DuplicateKey,
                &subject,
                "more than one milestone has this key",
            );
        }
        if m.title.trim().is_empty() {
            report.error(IssueCode::MissingText, &subject, "the title is empty");
        }
        if m.exit_criteria.is_empty() {
            report.error(
                IssueCode::MilestoneExitCriteria,
                &subject,
                "the milestone has no exit criteria",
            );
        }
        for (i, c) in m.exit_criteria.iter().enumerate() {
            if let Some(reason) = vague_reason(c) {
                report.error(
                    IssueCode::MilestoneExitCriteria,
                    &subject,
                    format!(
                        "exit criterion #{} ({:?}) is not checkable: {}",
                        i + 1,
                        c,
                        reason.explain()
                    ),
                );
            }
        }
        let count = plan.tasks.iter().filter(|t| t.milestone == m.key).count();
        if count == 0 {
            report.warn(
                IssueCode::EmptyMilestone,
                &subject,
                "no task counts towards this milestone",
            );
        } else if count > limits.warn_tasks_per_milestone {
            report.warn(
                IssueCode::CrowdedMilestone,
                &subject,
                format!(
                    "{count} tasks (more than {}); consider splitting the milestone",
                    limits.warn_tasks_per_milestone
                ),
            );
        }
    }

    let external = HashSet::new();
    check_tasks(
        &TaskScope {
            tasks: &plan.tasks,
            external: &external,
            milestones: Some(&plan.milestones),
            company,
            limits,
        },
        &mut report,
    );

    let task_keys: HashSet<&str> = plan.tasks.iter().map(|t| t.key.as_str()).collect();

    // Open questions.
    let mut question_keys: HashSet<&str> = HashSet::new();
    for q in &plan.open_questions {
        let subject = format!("open question '{}'", q.key);
        if let Some(problem) = key_problem(&q.key) {
            report.error(IssueCode::InvalidKey, &subject, problem);
        }
        if !question_keys.insert(q.key.as_str()) {
            report.error(
                IssueCode::DuplicateKey,
                &subject,
                "more than one open question has this key",
            );
        }
        if q.question.trim().is_empty() {
            report.error(IssueCode::MissingText, &subject, "the question is empty");
        }
        for b in &q.blocks {
            if !task_keys.contains(b.as_str()) {
                report.error(
                    IssueCode::UnknownTaskReference,
                    &subject,
                    format!("blocks task '{b}', which does not exist"),
                );
            }
        }
    }

    // Staffing gaps.
    for g in &plan.staffing_gaps {
        let subject = format!("staffing gap '{}'", g.skill);
        if g.skill.trim().is_empty() {
            report.error(IssueCode::MissingText, &subject, "the skill is empty");
        }
        for k in &g.needed_by {
            if !task_keys.contains(k.as_str()) {
                report.error(
                    IssueCode::UnknownTaskReference,
                    &subject,
                    format!("needed by task '{k}', which does not exist"),
                );
            }
        }
        if company.has_skill(&g.skill) {
            report.warn(
                IssueCode::UnneededStaffingGap,
                &subject,
                "an employed member already has this skill",
            );
        }
    }
    for t in &plan.tasks {
        for s in &t.required_skills {
            if !company.has_skill(s)
                && !plan
                    .staffing_gaps
                    .iter()
                    .any(|g| crate::view::skills_match(&g.skill, s))
            {
                report.error(
                    IssueCode::MissingStaffingGap,
                    task_subject(&t.key),
                    format!(
                        "requires skill '{s}', which nobody employed has, and the plan lists no staffing gap for it"
                    ),
                );
            }
        }
    }

    report
}
