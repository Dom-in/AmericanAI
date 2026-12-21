//! `task.*`: reading and contributing to the task engine ([`TaskService`]).
//!
//! Every write goes through a handle acting as `Actor::Employee(ctx.employee_id)`,
//! so history, events and progress notes are attributed to the employee.
//! Every task id from the model is checked to belong to the run's company
//! (a foreign task is reported as not found). Changing a task (progress,
//! links, results) is limited to the employee's own tasks: assigned to them,
//! or the task the run was started for. Anyone in the company may comment.
//!
//! What these tools can NOT do, by design:
//! * change a task's status or complete it: completion is decided by the
//!   task engine's evidence gate, driven by the runtime and reviewers;
//! * mark an acceptance criterion verified: `task.record_result` stores the
//!   employee's evidence descriptions as claims in the completion report and
//!   never adds or alters `Evidence` entries, which are what verification counts;
//! * start proposed work: `task.propose` creates tasks in `backlog`, which no
//!   scheduler picks and no claim accepts, until a manager or the owner triages them.

use crate::common::{
    Org, RunInfo, TaskRef, assessment, comms_error, cut, describe, one_line, opt_bool, opt_str,
    opt_u64, str_arg, str_list, task_error,
};
use crate::perm;
use aai_comms::{Blocker, CommsService, MessagePayload, NewMessage, Participant, Question};
use aai_core::RiskLevel;
use aai_core::id::{EmployeeId, RunId};
use aai_projectkit::testruns::{TestRunFilter, TestRunRow, TestRunStore};
use aai_tasks::{
    Actor, CompletionReport, Deliverable, LinkKind, NewLink, NewTask, Priority, SortKey, Task,
    TaskCategory, TaskFilter, TaskResult, TaskService, TaskSort, TaskSpec, TaskStatus,
};
use aai_tools::{
    CallAssessment, Effect, ExecEnvironment, Tool, ToolContext, ToolDescriptor, ToolError,
    ToolOutput,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

const STATUSES: [&str; 13] = [
    "backlog",
    "planned",
    "ready",
    "assigned",
    "in_progress",
    "waiting",
    "blocked",
    "reviewing",
    "testing",
    "completed",
    "failed",
    "cancelled",
    "paused",
];
const PRIORITIES: [&str; 4] = ["low", "normal", "high", "critical"];
const LINK_KINDS: [&str; 5] = ["file", "commit", "pull_request", "url", "run"];
const EVIDENCE_KINDS: [&str; 5] = ["test", "review", "artifact", "measurement", "manual"];
/// Proposals one run may create; a runaway agent cannot flood the backlog.
pub const MAX_PROPOSALS_PER_RUN: u32 = 10;

fn timeout() -> Duration {
    Duration::from_secs(30)
}

fn parse_enum<T: serde::de::DeserializeOwned>(raw: &str, what: &str) -> Result<T, ToolError> {
    serde_json::from_value(Value::String(raw.to_string()))
        .map_err(|_| ToolError::InvalidArguments(format!("unknown {what} {raw:?}")))
}

fn statuses_arg(args: &Value) -> Result<Vec<TaskStatus>, ToolError> {
    str_list(args, "statuses")
        .iter()
        .map(|s| parse_enum(s, "status"))
        .collect()
}

fn who(assignee: Option<EmployeeId>, me: EmployeeId) -> String {
    match assignee {
        Some(a) if a == me => "you".to_string(),
        Some(a) => format!("employee {a}"),
        None => "nobody".to_string(),
    }
}

fn task_line(t: &Task, me: EmployeeId) -> String {
    format!(
        "- {} [{}, {}] {} (assignee: {})",
        t.id,
        t.status,
        t.priority.as_str(),
        one_line(&t.title, 140),
        who(t.assignee, me)
    )
}

fn task_list_output(tasks: &[Task], limit: usize, me: EmployeeId) -> ToolOutput {
    let shown: Vec<&Task> = tasks.iter().take(limit).collect();
    let mut text = if shown.is_empty() {
        "No tasks matched.".to_string()
    } else {
        shown
            .iter()
            .map(|t| task_line(t, me))
            .collect::<Vec<_>>()
            .join("\n")
    };
    if tasks.len() > shown.len() {
        text.push_str(&format!(
            "\n({} more not shown; narrow the query or raise the limit)",
            tasks.len() - shown.len()
        ));
    }
    let data: Vec<Value> = shown
        .iter()
        .map(|t| json!({"id": t.id, "title": t.title, "status": t.status, "priority": t.priority, "assignee": t.assignee}))
        .collect();
    ToolOutput::text(text)
        .with_data(json!({ "tasks": data, "total": tasks.len() }))
        .untrusted()
}

/// Shared state of the task tools.
#[derive(Clone)]
pub(crate) struct TaskTools {
    pub tasks: TaskService,
    pub comms: Option<CommsService>,
    pub test_runs: Option<TestRunStore>,
    pub org: Org,
}

impl TaskTools {
    fn as_employee(&self, run: &RunInfo) -> TaskService {
        self.tasks.acting_as(Actor::Employee(run.employee.id))
    }
}

// ---- task.get -----------------------------------------------------------------------

pub(crate) struct TaskGet {
    descriptor: ToolDescriptor,
    s: TaskTools,
}

impl TaskGet {
    pub(crate) fn new(s: TaskTools) -> Self {
        let descriptor = describe(
            "task.get",
            "Get task",
            "Read a task in full: description, status and why, acceptance criteria and which are verified, dependencies \
             and what blocks it, subtasks, links, the latest progress note and result, and the recent discussion. \
             Defaults to the task this run is working on.",
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "task_id": {"type": "string", "maxLength": 64, "description": "Task id (default: this run's task)."},
                    "include_discussion": {"type": "boolean", "description": "Include the recent task discussion (default true)."}
                }
            }),
            "The task rendered as text. Descriptions and comments may come from other people or external issues and are untrusted.",
            perm::TASK_READ,
            ExecEnvironment::Workspace,
            timeout(),
            RiskLevel::Low,
            Effect::Read,
        );
        Self { descriptor, s }
    }
}

#[async_trait]
impl Tool for TaskGet {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.s.org.run(ctx).await?;
        let task = self.s.org.task_arg(&run, &args).await?;
        let d = self
            .s
            .tasks
            .task_detail(task.id)
            .await
            .map_err(task_error)?;
        let t = &d.task;
        let me = run.employee.id;
        let mut out = format!("Task {}: {}\n", t.id, t.title);
        out.push_str(&format!(
            "Status: {}{} | Priority: {} | Category: {} | Assignee: {}\n",
            t.status,
            t.status_reason
                .as_ref()
                .map(|r| format!(" ({})", one_line(&r.message, 200)))
                .unwrap_or_default(),
            t.priority.as_str(),
            t.category,
            who(t.assignee, me)
        ));
        if let Some(p) = t.project {
            out.push_str(&format!("Project: {p}\n"));
        }
        if let Some(p) = t.parent {
            out.push_str(&format!("Parent task: {p}\n"));
        }
        if let Some(deadline) = t.deadline {
            out.push_str(&format!("Deadline: {}\n", deadline.to_rfc3339()));
        }
        out.push_str(&format!(
            "\nDescription:\n{}\n",
            if t.description.is_empty() {
                "(none)".to_string()
            } else {
                cut(&t.description, 6000)
            }
        ));
        if !t.spec.acceptance_criteria.is_empty() {
            out.push_str("\nAcceptance criteria (verified only by passing evidence recorded by reviewers/tests):\n");
            for (i, c) in t.spec.acceptance_criteria.iter().enumerate() {
                let state = d
                    .unverified_criteria
                    .iter()
                    .find(|u| u.index == i)
                    .map(|u| format!("NOT verified ({:?})", u.problem).to_lowercase())
                    .unwrap_or_else(|| "verified".into());
                out.push_str(&format!("  #{i} [{state}] {}\n", one_line(c, 400)));
            }
        }
        if !d.blocking.is_empty() {
            let ids: Vec<String> = d.blocking.iter().map(ToString::to_string).collect();
            out.push_str(&format!(
                "\nBlocked by incomplete dependencies: {}\n",
                ids.join(", ")
            ));
        }
        for (label, list) in [
            ("Dependencies", &d.dependencies),
            ("Dependents", &d.dependents),
            ("Subtasks", &d.subtasks),
        ] {
            if !list.is_empty() {
                out.push_str(&format!("\n{label}:\n"));
                for s in list.iter().take(30) {
                    out.push_str(&format!(
                        "  - {} [{}] {}\n",
                        s.id,
                        s.status,
                        one_line(&s.title, 140)
                    ));
                }
            }
        }
        if !d.links.is_empty() {
            out.push_str("\nLinks:\n");
            for l in d.links.iter().take(30) {
                out.push_str(&format!(
                    "  - {}: {} {}\n",
                    l.kind.as_str(),
                    one_line(&l.reference, 300),
                    one_line(&l.title, 120)
                ));
            }
        }
        if let Some(note) = &t.progress_note {
            out.push_str(&format!(
                "\nProgress note (self-reported by {}, {}): {}\n",
                note.by,
                note.at.to_rfc3339(),
                one_line(&note.text, 2000)
            ));
        }
        if let Some(percent) = d.progress.percent {
            out.push_str(&format!(
                "Measured progress: {percent:.0}% ({} of {})\n",
                d.progress.done, d.progress.total
            ));
        }
        if let Some(r) = &t.result {
            out.push_str(&format!(
                "\nRecorded result: {} ({} piece(s) of evidence, verified: {})\n",
                one_line(&r.summary, 1000),
                r.evidence.len(),
                d.verified
            ));
        }
        if let Some(store) = &self.s.test_runs {
            let runs = store
                .list(&TestRunFilter {
                    task: Some(task.id),
                    limit: TEST_RUNS_SHOWN,
                    ..TestRunFilter::default()
                })
                .await
                .map_err(|e| {
                    ToolError::Execution(format!("the test runs could not be read: {e}"))
                })?;
            if !runs.is_empty() {
                out.push_str("\nTest runs of this task, recorded by the app from the real exit code (newest first; compare the commit before relying on one):\n");
                for r in &runs {
                    out.push_str(&format!("  - {}\n", test_run_line(r)));
                }
            }
        }
        if opt_bool(&args, "include_discussion", true)
            && let Some(comms) = &self.s.comms
        {
            let digest = comms
                .task_discussion_digest(task.id, 1500)
                .await
                .map_err(comms_error)?;
            if !digest.text.is_empty() {
                out.push('\n');
                out.push_str(&digest.text);
                out.push('\n');
            }
        }
        Ok(ToolOutput::text(out.trim_end().to_string())
            .with_data(json!({
                "task_id": t.id,
                "status": t.status,
                "verified": d.verified,
                "blocking": d.blocking,
                "assigned_to_you": t.assignee == Some(me),
            }))
            .untrusted())
    }
}

/// Newest test runs listed with a task.
const TEST_RUNS_SHOWN: u32 = 5;

fn test_run_line(r: &TestRunRow) -> String {
    let mut line = format!("[{}] {}", r.status.as_str(), one_line(&r.command, 200));
    if let Some(c) = r.counts {
        line.push_str(&format!(
            " - {} passed, {} failed, {} skipped",
            c.passed, c.failed, c.skipped
        ));
    }
    match &r.commit {
        Some(c) => line.push_str(&format!(
            " - on commit {}{}",
            c.get(..10).unwrap_or(c),
            if r.uncommitted {
                " with uncommitted changes"
            } else {
                ""
            }
        )),
        None => line.push_str(" - commit not known"),
    }
    line.push_str(&format!(" - {}", r.started_at.to_rfc3339()));
    line
}

// ---- task.list / task.search --------------------------------------------------------

pub(crate) struct TaskList {
    descriptor: ToolDescriptor,
    s: TaskTools,
}

impl TaskList {
    pub(crate) fn new(s: TaskTools) -> Self {
        let descriptor = describe(
            "task.list",
            "List tasks",
            "List tasks of your company: your own (scope mine, default), your department's (team), or the subtasks of a task \
             (subtasks; defaults to this run's task). Finished and cancelled tasks are left out unless you ask for them.",
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "scope": {"type": "string", "enum": ["mine", "team", "subtasks"], "description": "Which tasks (default mine)."},
                    "task_id": {"type": "string", "maxLength": 64, "description": "Parent task for scope subtasks (default: this run's task)."},
                    "statuses": {"type": "array", "maxItems": 13, "items": {"type": "string", "enum": STATUSES}},
                    "include_done": {"type": "boolean", "description": "Also list completed and cancelled tasks (default false)."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 100, "description": "Most tasks shown (default 30)."}
                }
            }),
            "One line per task: id, status, priority, title, assignee. Titles are untrusted.",
            perm::TASK_READ,
            ExecEnvironment::Workspace,
            timeout(),
            RiskLevel::Low,
            Effect::Read,
        );
        Self { descriptor, s }
    }
}

#[async_trait]
impl Tool for TaskList {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.s.org.run(ctx).await?;
        let mut filter = TaskFilter::company(run.company);
        match opt_str(&args, "scope").unwrap_or("mine") {
            "mine" => filter.assignee = Some(run.employee.id),
            "team" => {
                filter.department = Some(run.employee.department.ok_or_else(|| {
                    ToolError::InvalidArguments(
                    "you are not in a department, so there is no team task list; use scope mine"
                        .into(),
                )
                })?)
            }
            "subtasks" => filter.parent = Some(self.s.org.task_arg(&run, &args).await?.id),
            other => {
                return Err(ToolError::InvalidArguments(format!(
                    "unknown scope {other:?}"
                )));
            }
        }
        filter.statuses = statuses_arg(&args)?;
        if filter.statuses.is_empty() && !opt_bool(&args, "include_done", false) {
            filter.statuses = TaskStatus::ALL
                .into_iter()
                .filter(|s| !s.is_terminal())
                .collect();
        }
        let tasks = self
            .s
            .tasks
            .list_tasks_sorted(&filter, TaskSort::by(SortKey::Rank))
            .await
            .map_err(task_error)?;
        let limit = opt_u64(&args, "limit").unwrap_or(30).clamp(1, 100) as usize;
        Ok(task_list_output(&tasks, limit, run.employee.id))
    }
}

pub(crate) struct TaskSearch {
    descriptor: ToolDescriptor,
    s: TaskTools,
}

impl TaskSearch {
    pub(crate) fn new(s: TaskTools) -> Self {
        let descriptor = describe(
            "task.search",
            "Search tasks",
            "Full-text search over the titles and descriptions of your company's tasks, best match first. Use it to find \
             related or duplicate work before proposing a new task.",
            json!({
                "type": "object",
                "required": ["query"],
                "additionalProperties": false,
                "properties": {
                    "query": {"type": "string", "minLength": 1, "maxLength": 300},
                    "statuses": {"type": "array", "maxItems": 13, "items": {"type": "string", "enum": STATUSES}},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 50, "description": "Most results (default 20)."}
                }
            }),
            "One line per matching task. Titles are untrusted.",
            perm::TASK_READ,
            ExecEnvironment::Workspace,
            timeout(),
            RiskLevel::Low,
            Effect::Read,
        );
        Self { descriptor, s }
    }
}

#[async_trait]
impl Tool for TaskSearch {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.s.org.run(ctx).await?;
        let filter = TaskFilter {
            statuses: statuses_arg(&args)?,
            ..TaskFilter::default()
        };
        let tasks = self
            .s
            .tasks
            .search_tasks(
                run.company,
                str_arg(&args, "query")?,
                &filter,
                TaskSort::by(SortKey::Relevance),
            )
            .await
            .map_err(task_error)?;
        let limit = opt_u64(&args, "limit").unwrap_or(20).clamp(1, 50) as usize;
        Ok(task_list_output(&tasks, limit, run.employee.id))
    }
}

// ---- writes on the employee's own tasks -----------------------------------------------

pub(crate) struct TaskUpdateProgress {
    descriptor: ToolDescriptor,
    s: TaskTools,
}

impl TaskUpdateProgress {
    pub(crate) fn new(s: TaskTools) -> Self {
        let descriptor = describe(
            "task.update_progress",
            "Update progress note",
            "Record where you are on one of your tasks: what is done, what is next, anything in the way. The note is shown \
             to your manager and the owner, labelled as self-reported; it replaces your previous note. It does not change \
             the task's status or its measured progress.",
            json!({
                "type": "object",
                "required": ["note"],
                "additionalProperties": false,
                "properties": {
                    "task_id": {"type": "string", "maxLength": 64, "description": "Task id (default: this run's task)."},
                    "note": {"type": "string", "minLength": 1, "maxLength": 2000}
                }
            }),
            "Confirmation with the task id.",
            perm::TASK_WRITE,
            ExecEnvironment::Workspace,
            timeout(),
            RiskLevel::Low,
            Effect::Write,
        );
        Self { descriptor, s }
    }
}

#[async_trait]
impl Tool for TaskUpdateProgress {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.s.org.run(ctx).await?;
        let task = self.s.org.task_arg(&run, &args).await?;
        run.ensure_own(&task)?;
        let note = str_arg(&args, "note")?.to_string();
        self.s
            .as_employee(&run)
            .set_progress_note(task.id, Some(note))
            .await
            .map_err(task_error)?;
        Ok(
            ToolOutput::text(format!("Progress note saved on task {}.", task.id))
                .with_data(json!({"task_id": task.id})),
        )
    }
}

pub(crate) struct TaskAddLink {
    descriptor: ToolDescriptor,
    s: TaskTools,
}

impl TaskAddLink {
    pub(crate) fn new(s: TaskTools) -> Self {
        let descriptor = describe(
            "task.add_link",
            "Link to task",
            "Attach a related file path, commit, pull request, URL or run id to one of your tasks so reviewers can find the \
             work. Adding the same link twice is harmless.",
            json!({
                "type": "object",
                "required": ["kind", "reference"],
                "additionalProperties": false,
                "properties": {
                    "task_id": {"type": "string", "maxLength": 64, "description": "Task id (default: this run's task)."},
                    "kind": {"type": "string", "enum": LINK_KINDS},
                    "reference": {"type": "string", "minLength": 1, "maxLength": 2048, "description": "Path, commit hash, PR number or URL, URL, or run id."},
                    "title": {"type": "string", "maxLength": 200}
                }
            }),
            "Confirmation with the link id.",
            perm::TASK_WRITE,
            ExecEnvironment::Workspace,
            timeout(),
            RiskLevel::Low,
            Effect::Write,
        );
        Self { descriptor, s }
    }
}

#[async_trait]
impl Tool for TaskAddLink {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.s.org.run(ctx).await?;
        let task = self.s.org.task_arg(&run, &args).await?;
        run.ensure_own(&task)?;
        let kind: LinkKind = str_arg(&args, "kind")?
            .parse()
            .map_err(ToolError::InvalidArguments)?;
        let link = self
            .s
            .as_employee(&run)
            .add_link(
                task.id,
                NewLink {
                    kind,
                    reference: str_arg(&args, "reference")?.to_string(),
                    title: opt_str(&args, "title").unwrap_or("").to_string(),
                },
            )
            .await
            .map_err(task_error)?;
        Ok(ToolOutput::text(format!(
            "Linked {} {} to task {} (link {}).",
            link.kind.as_str(),
            link.reference,
            task.id,
            link.id
        ))
        .with_data(json!({"task_id": task.id, "link_id": link.id})))
    }
}

pub(crate) struct TaskRecordResult {
    descriptor: ToolDescriptor,
    s: TaskTools,
}

impl TaskRecordResult {
    pub(crate) fn new(s: TaskTools) -> Self {
        let descriptor = describe(
            "task.record_result",
            "Record task result",
            "Hand in the outcome of one of your tasks for review: a summary, the deliverables, what changed, how you checked \
             it (one entry per acceptance criterion where you can), and follow-up work you noticed. This documents your \
             work; it does NOT verify acceptance criteria or complete the task - criteria are verified only by evidence \
             recorded by reviewers or tests. Recording again merges into your previous result: the summary and every \
             field you fill in replace the previous value, and deliverables, evidence, what_changed or follow_ups you \
             leave out or send empty keep their previous values. You cannot add verification evidence: your evidence \
             entries are stored as unverified claims in the report, and evidence recorded by reviewers or tests is always kept.",
            json!({
                "type": "object",
                "required": ["summary"],
                "additionalProperties": false,
                "properties": {
                    "task_id": {"type": "string", "maxLength": 64, "description": "Task id (default: this run's task)."},
                    "summary": {"type": "string", "minLength": 1, "maxLength": 4000},
                    "deliverables": {"type": "array", "maxItems": 30, "items": {
                        "type": "object", "required": ["name", "location"], "additionalProperties": false,
                        "properties": {
                            "name": {"type": "string", "minLength": 1, "maxLength": 200},
                            "kind": {"type": "string", "maxLength": 40, "description": "code, document, dataset, ..."},
                            "location": {"type": "string", "minLength": 1, "maxLength": 1000, "description": "Path, branch, URL."}
                        }
                    }},
                    "evidence": {"type": "array", "maxItems": 30, "description": "How you checked the work. Claims for a reviewer, not verification.", "items": {
                        "type": "object", "required": ["description"], "additionalProperties": false,
                        "properties": {
                            "description": {"type": "string", "minLength": 1, "maxLength": 1000},
                            "criterion_index": {"type": "integer", "minimum": 0, "maximum": 99, "description": "The acceptance criterion this speaks to (#n in task.get)."},
                            "kind": {"type": "string", "enum": EVIDENCE_KINDS},
                            "reference": {"type": "string", "maxLength": 1000, "description": "Where the proof lives: test command and output file, commit, URL."}
                        }
                    }},
                    "what_changed": {"type": "array", "maxItems": 50, "items": {"type": "string", "minLength": 1, "maxLength": 500}},
                    "follow_ups": {"type": "array", "maxItems": 20, "items": {"type": "string", "minLength": 1, "maxLength": 500}}
                }
            }),
            "Confirmation, and which acceptance criteria still need verification by a reviewer.",
            perm::TASK_WRITE,
            ExecEnvironment::Workspace,
            timeout(),
            RiskLevel::Medium,
            Effect::Write,
        );
        Self { descriptor, s }
    }
}

#[async_trait]
impl Tool for TaskRecordResult {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.s.org.run(ctx).await?;
        let task_ref = self.s.org.task_arg(&run, &args).await?;
        run.ensure_own(&task_ref)?;
        let task = self
            .s
            .tasks
            .get_task(task_ref.id)
            .await
            .map_err(task_error)?;
        let criteria = task.spec.acceptance_criteria.len();

        let mut how_verified = Vec::new();
        for item in args
            .get("evidence")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let description = str_arg(item, "description")?;
            let index = opt_u64(item, "criterion_index").map(|i| i as usize);
            if let Some(i) = index
                && i >= criteria
            {
                return Err(ToolError::InvalidArguments(format!(
                    "evidence refers to acceptance criterion #{i}, but the task has {criteria}"
                )));
            }
            let mut line = String::new();
            if let Some(i) = index {
                line.push_str(&format!("[criterion #{i}] "));
            }
            if let Some(kind) = opt_str(item, "kind") {
                line.push_str(&format!("({kind}) "));
            }
            line.push_str(description.trim());
            if let Some(reference) = opt_str(item, "reference") {
                line.push_str(&format!(" -- ref: {reference}"));
            }
            how_verified.push(format!("{line} [claimed by employee, not verified]"));
        }
        let deliverables: Vec<Deliverable> = args
            .get("deliverables")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|d| {
                Ok(Deliverable {
                    name: str_arg(d, "name")?.trim().to_string(),
                    kind: opt_str(d, "kind").unwrap_or("other").to_string(),
                    location: str_arg(d, "location")?.trim().to_string(),
                })
            })
            .collect::<Result<_, ToolError>>()?;

        // Keep what the employee cannot author: evidence (the verification
        // input), test results and failure details recorded by others. The
        // engine merges deliverables (empty keeps the stored ones); the report
        // is merged here the same way, list by list.
        let previous = task.result.clone().unwrap_or_default();
        let report = previous.completion_report.unwrap_or_default();
        let or_previous =
            |new: Vec<String>, old: Vec<String>| if new.is_empty() { old } else { new };
        let summary = str_arg(&args, "summary")?.trim().to_string();
        let result = TaskResult {
            summary: summary.clone(),
            deliverables,
            evidence: previous.evidence,
            test_results: previous.test_results,
            failure: previous.failure,
            completion_report: Some(CompletionReport {
                summary,
                what_changed: or_previous(str_list(&args, "what_changed"), report.what_changed),
                how_verified: or_previous(how_verified, report.how_verified),
                follow_ups: or_previous(str_list(&args, "follow_ups"), report.follow_ups),
            }),
        };
        let updated = self
            .s
            .as_employee(&run)
            .record_result(task.id, result)
            .await
            .map_err(task_error)?;
        let unverified =
            aai_tasks::verification::unverified_criteria(&updated.spec, updated.result.as_ref());
        let mut text = format!(
            "Result recorded on task {} (status unchanged: {}).",
            updated.id, updated.status
        );
        if unverified.is_empty() {
            text.push_str(" No acceptance criterion is awaiting evidence.");
        } else {
            text.push_str(&format!(
                " {} acceptance criteri{} still need verification by a reviewer or test: {}.",
                unverified.len(),
                if unverified.len() == 1 { "on" } else { "a" },
                unverified
                    .iter()
                    .map(|u| format!("#{}", u.index))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        Ok(ToolOutput::text(text).with_data(json!({
            "task_id": updated.id,
            "status": updated.status,
            "unverified_criteria": unverified.iter().map(|u| u.index).collect::<Vec<_>>(),
        })))
    }
}

// ---- task.propose ---------------------------------------------------------------------

pub(crate) struct TaskPropose {
    descriptor: ToolDescriptor,
    s: TaskTools,
    per_run: Mutex<HashMap<RunId, u32>>,
}

impl TaskPropose {
    pub(crate) fn new(s: TaskTools) -> Self {
        let categories: Vec<&str> = TaskCategory::ALL.iter().map(|c| c.as_str()).collect();
        let descriptor = describe(
            "task.propose",
            "Propose task",
            "Propose new work you discovered (a bug, missing piece, follow-up). The task is created in the backlog of the \
             current task's project, unassigned: nobody can start it until your manager or the owner reviews and schedules \
             it. Search first (task_search) to avoid duplicates. Set as_subtask only when the work is genuinely part of the \
             current task: an open subtask keeps the current task from being completed until it is triaged.",
            json!({
                "type": "object",
                "required": ["title", "description", "rationale"],
                "additionalProperties": false,
                "properties": {
                    "title": {"type": "string", "minLength": 3, "maxLength": 200},
                    "description": {"type": "string", "minLength": 1, "maxLength": 8000, "description": "What needs doing, self-contained."},
                    "rationale": {"type": "string", "minLength": 1, "maxLength": 2000, "description": "Why it is needed; shown to the reviewer."},
                    "acceptance_criteria": {"type": "array", "maxItems": 15, "items": {"type": "string", "minLength": 1, "maxLength": 500}},
                    "priority": {"type": "string", "enum": PRIORITIES},
                    "category": {"type": "string", "enum": categories},
                    "as_subtask": {"type": "boolean", "description": "Create it as a subtask of this run's task (default false)."}
                }
            }),
            "The new task's id and status (backlog).",
            perm::TASK_PROPOSE,
            ExecEnvironment::Workspace,
            timeout(),
            RiskLevel::Medium,
            Effect::Write,
        );
        Self {
            descriptor,
            s,
            per_run: Mutex::new(HashMap::new()),
        }
    }

    /// Reserve one proposal for the run, refusing beyond the cap.
    fn reserve(&self, run: RunId) -> Result<(), ToolError> {
        let mut counts = self
            .per_run
            .lock()
            .map_err(|_| ToolError::Execution("proposal counter lock poisoned".into()))?;
        let n = counts.entry(run).or_insert(0);
        if *n >= MAX_PROPOSALS_PER_RUN {
            return Err(ToolError::PolicyDenied(format!(
                "this run already proposed {MAX_PROPOSALS_PER_RUN} tasks, the limit for one run; \
                 collect further ideas in task_record_result follow_ups instead"
            )));
        }
        *n += 1;
        Ok(())
    }

    fn release(&self, run: RunId) {
        if let Ok(mut counts) = self.per_run.lock()
            && let Some(n) = counts.get_mut(&run)
        {
            *n = n.saturating_sub(1);
        }
    }
}

#[async_trait]
impl Tool for TaskPropose {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, _ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        Ok(assessment(
            RiskLevel::Medium,
            format!(
                "propose task: {}",
                one_line(opt_str(args, "title").unwrap_or(""), 120)
            ),
        ))
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.s.org.run(ctx).await?;
        let as_subtask = opt_bool(&args, "as_subtask", false);
        let parent = if as_subtask {
            Some(run.require_task()?.id)
        } else {
            None
        };
        let project = run.task.as_ref().and_then(|t| t.project);
        let rationale = str_arg(&args, "rationale")?.trim().to_string();
        let mut new = NewTask::new(run.company, str_arg(&args, "title")?);
        new.project = project;
        new.parent = parent;
        new.status = Some(TaskStatus::Backlog);
        new.responsible_manager = run.employee.manager;
        new.description = format!(
            "{}\n\n---\nProposed by AI employee {} ({}){}.\nRationale: {}",
            str_arg(&args, "description")?.trim(),
            run.employee.name,
            run.employee.id,
            run.task
                .as_ref()
                .map(|t| format!(" while working on task {}", t.id))
                .unwrap_or_default(),
            rationale
        );
        if let Some(p) = opt_str(&args, "priority") {
            new.priority = parse_enum::<Priority>(p, "priority")?;
        }
        if let Some(c) = opt_str(&args, "category") {
            new.category = Some(c.parse().map_err(ToolError::InvalidArguments)?);
        }
        new.spec = TaskSpec {
            acceptance_criteria: str_list(&args, "acceptance_criteria"),
            ..TaskSpec::default()
        };

        self.reserve(ctx.run_id)?;
        let created = match self.s.as_employee(&run).create_task(new).await {
            Ok(t) => t,
            Err(e) => {
                self.release(ctx.run_id);
                return Err(task_error(e));
            }
        };

        // Tell the reviewer, in the new task's discussion so the context stays with it.
        let mut notice = String::new();
        if let Some(comms) = &self.s.comms {
            let posted = async {
                let channel = comms.task_channel_for(created.id, run.company).await?;
                let mut msg = NewMessage::chat(
                    channel.id,
                    Participant::Employee(run.employee.id),
                    format!("Proposed this task. Rationale: {rationale}"),
                )
                .reference_task(created.id);
                if let Some(m) = run.employee.manager {
                    msg = msg.mention(m);
                }
                comms.post(msg).await
            }
            .await;
            notice = match posted {
                Ok(_) if run.employee.manager.is_some() => {
                    " Your manager was notified in the task discussion.".into()
                }
                Ok(_) => " The rationale was posted in the task discussion.".into(),
                Err(e) => format!(
                    " (The task exists, but the discussion notice could not be posted: {e}.)"
                ),
            };
        }
        Ok(ToolOutput::text(format!(
            "Proposed task {} \"{}\" created in status {} (pending review; it cannot be started until a manager or the owner schedules it).{notice}",
            created.id, created.title, created.status
        ))
        .with_data(json!({
            "task_id": created.id,
            "status": created.status,
            "parent": created.parent,
            "project": created.project,
        })))
    }
}

// ---- task.comment ---------------------------------------------------------------------

pub(crate) struct TaskComment {
    descriptor: ToolDescriptor,
    comms: CommsService,
    org: Org,
}

impl TaskComment {
    pub(crate) fn new(comms: CommsService, org: Org) -> Self {
        let descriptor = describe(
            "task.comment",
            "Comment on task",
            "Post in a task's discussion (any task of your company; default this run's task): a comment, a question, or a \
             blocker. Mention colleagues by employee id to put it in their inbox. Keep it substantive: messages are rate \
             limited and repeated identical messages are rejected.",
            json!({
                "type": "object",
                "required": ["body"],
                "additionalProperties": false,
                "properties": {
                    "task_id": {"type": "string", "maxLength": 64, "description": "Task id (default: this run's task)."},
                    "body": {"type": "string", "minLength": 1, "maxLength": 8000, "description": "Markdown text."},
                    "kind": {"type": "string", "enum": ["comment", "question", "blocker"], "description": "Default comment."},
                    "mention": {"type": "array", "maxItems": 10, "items": {"type": "string", "maxLength": 64}, "description": "Employee ids to notify."},
                    "blocking": {"type": "boolean", "description": "For a question: you cannot continue until it is answered."},
                    "needs": {"type": "string", "maxLength": 1000, "description": "For a blocker: what would unblock you."}
                }
            }),
            "Confirmation with the message id.",
            perm::TASK_WRITE,
            ExecEnvironment::Workspace,
            timeout(),
            RiskLevel::Low,
            Effect::Write,
        );
        Self {
            descriptor,
            comms,
            org,
        }
    }
}

/// Mentioned employee ids, each checked to be in the company.
pub(crate) async fn mentions(
    org: &Org,
    run: &RunInfo,
    args: &Value,
) -> Result<Vec<EmployeeId>, ToolError> {
    let mut out = Vec::new();
    for raw in str_list(args, "mention") {
        let id: EmployeeId = crate::common::parse_id(&raw, "mentioned employee")?;
        org.employee_in(run.company, id).await?;
        if !out.contains(&id) {
            out.push(id);
        }
    }
    Ok(out)
}

#[async_trait]
impl Tool for TaskComment {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn outgoing_text(&self) -> Vec<String> {
        vec!["body".into()]
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.org.run(ctx).await?;
        let task: TaskRef = self.org.task_arg(&run, &args).await?;
        let mentioned = mentions(&self.org, &run, &args).await?;
        let body = str_arg(&args, "body")?.trim().to_string();
        let payload = match opt_str(&args, "kind").unwrap_or("comment") {
            "comment" => MessagePayload::Chat,
            "question" => MessagePayload::Question(Question {
                task: Some(task.id),
                question: body.clone(),
                addressed_to: mentioned.first().map(|e| Participant::Employee(*e)),
                blocking: opt_bool(&args, "blocking", false),
            }),
            "blocker" => MessagePayload::Blocker(Blocker {
                task: Some(task.id),
                description: body.clone(),
                needs: opt_str(&args, "needs").map(str::to_string),
            }),
            other => {
                return Err(ToolError::InvalidArguments(format!(
                    "unknown kind {other:?}"
                )));
            }
        };
        // Create the discussion with its company recorded (comment_on_task alone would not).
        let channel = self
            .comms
            .task_channel_for(task.id, run.company)
            .await
            .map_err(comms_error)?;
        let mut msg = NewMessage::structured(
            channel.id,
            Participant::Employee(run.employee.id),
            body,
            payload,
        )
        .reference_task(task.id);
        for m in &mentioned {
            msg = msg.mention(*m);
        }
        let posted = self.comms.post(msg).await.map_err(comms_error)?;
        Ok(ToolOutput::text(format!(
            "Posted {} {} in the discussion of task {}.",
            posted.kind.as_str(),
            posted.id,
            task.id
        ))
        .with_data(json!({"message_id": posted.id, "task_id": task.id, "channel_id": channel.id})))
    }
}

/// Used by tests and the README: the status a proposal is created in.
pub const PROPOSAL_STATUS: &str = "backlog";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enum_lists_match_the_task_engine() {
        for s in STATUSES {
            assert!(s.parse::<TaskStatus>().is_ok(), "{s}");
        }
        for p in PRIORITIES {
            assert!(parse_enum::<Priority>(p, "priority").is_ok(), "{p}");
        }
        for k in LINK_KINDS {
            assert!(k.parse::<LinkKind>().is_ok(), "{k}");
        }
        assert_eq!(TaskStatus::Backlog.as_str(), PROPOSAL_STATUS);
        assert!(!TaskStatus::Backlog.is_terminal());
    }
}
