//! Automations that do real work.
//!
//! `aai-automation` sequences, schedules, retries and records workflow steps
//! but knows nothing about tasks or people. [`WorkforceActions`] is its
//! [`ActionExecutor`] over the real services: it creates and assigns tasks,
//! starts work, raises owner notifications and posts messages. The
//! application builds one, hands it to [`automation_service`] and starts the
//! engine with [`start_automation`].
//!
//! ## What an automation may do
//!
//! Only the action kinds in [`WorkforceActions::catalog`]. Kinds that exist in
//! the editor's vocabulary but have no backing service yet (`agent.run`,
//! `report.generate`, ...) are listed so templates still load, and fail with
//! "not available in this version" when a run reaches them: they never report
//! a success that did not happen. No action can grant permissions, approve
//! held actions or delete data: those kinds do not exist here, and anything
//! named like one is refused outright.
//!
//! ## Safety
//!
//! * Automations act as [`Actor::System`] with the [`Origin`]
//!   `automation:<workflow id>` of the automation whose run it is: every
//!   status-history entry and every task event payload (`"origin"`) they
//!   cause names that automation, so the timeline shows which automation did
//!   what and nobody mistakes it for the owner's request. A task they create
//!   also carries a link `automation:<workflow id>?run=..&depth=..` (the
//!   chain depth lives only there) and a sentence in its description for
//!   the people and employees reading it.
//! * The emergency stop is checked before every action (the engine also checks
//!   it before every step and on every scheduler pass).
//! * Every action has a risk level. The engine holds actions its approval
//!   policy does not allow; the executor additionally applies the policy of
//!   the company the action touches and returns `NeedsApproval` until a
//!   person approves. An automation can never approve anything itself.
//! * Loop guard: a run started by an event that this same automation caused
//!   (the event's `"origin"`), or by an event about a task this automation
//!   created (the origin of the task's first status-history entry), is
//!   refused, as is a chain of automation-created tasks deeper than
//!   [`AutomationLimits::max_chain_depth`]. Origins are written by the task
//!   service itself; text a person or a model can edit (the description) is
//!   not consulted. On top of the engine's
//!   per-workflow run caps, each automation may perform at most
//!   [`AutomationLimits::max_actions_per_minute`] actions.

use crate::dispatch::Dispatcher;
use aai_automation::{
    ActionCall, ActionCatalog, ActionExecutor, ActionOutcome, ActionSpec, AutomationResult,
    AutomationService, AutomationServiceBuilder, CheckOutput, EngineConfig, RecoveryReport,
    RunContext, TriggerKind, WorkflowId,
};
use aai_comms::{
    ChannelKind, CommsError, CommsService, EntityRefs, MessagePayload, NewMessage, NewNotification,
    NotificationKind, NotificationService, NotifyOutcome, Participant, Severity, SuppressReason,
    SystemNotice,
};
use aai_core::id::{ChannelId, CompanyId, EmployeeId, ProjectId, TaskId};
use aai_core::{ApprovalDecision, EventBus, RiskLevel};
use aai_org::OrgService;
use aai_storage::Db;
use aai_tasks::{
    Actor, LinkKind, NewLink, NewTask, Origin, Priority, Task, TaskError, TaskService, TaskStatus,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// Prefix of the origin recorded on everything an automation creates.
pub const AUTOMATION_ORIGIN_PREFIX: &str = "automation:";

/// Words that mark an action an automation must never perform, whoever
/// registered it: permission changes, approvals, deletion, the emergency stop
/// and secrets.
const FORBIDDEN_WORDS: [&str; 12] = [
    "delete",
    "remove",
    "purge",
    "destroy",
    "permission",
    "grant",
    "approve",
    "approval",
    "security",
    "emergency",
    "secret",
    "credential",
];

/// Action kinds the editor knows that no service backs yet, with what to use instead.
const UNAVAILABLE: [(&str, &str); 5] = [
    (
        "agent.run",
        "use task.create with an assignee (and task.start) and wait for the task_status_changed event",
    ),
    (
        "report.generate",
        "reports are generated from the Reports screen",
    ),
    (
        "review.request",
        "use task.create with the reviewer as assignee",
    ),
    (
        "tasks.resume_eligible",
        "device-bound work is resumed by the work screen",
    ),
    (
        "tasks.retry_queued",
        "work waiting for a model is retried automatically by the worker",
    ),
];

/// Per-automation limits applied by the executor, on top of the engine's run caps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutomationLimits {
    /// Actions one automation may perform per rolling minute.
    pub max_actions_per_minute: u32,
    /// How many automation-created tasks may follow from one another through
    /// event triggers before the chain is stopped. A task made by a
    /// schedule, webhook or by hand is depth 1.
    pub max_chain_depth: u32,
}

impl Default for AutomationLimits {
    fn default() -> Self {
        Self {
            max_actions_per_minute: 30,
            max_chain_depth: 3,
        }
    }
}

/// Starts work on an assigned task in the background. The application's
/// implementation is usually its own "start work" command (which applies the
/// company's concurrency limits); [`Dispatcher`] implements it directly.
#[async_trait]
pub trait WorkStarter: Send + Sync {
    /// Begin (or continue) work. Returns once work is under way, not when it ends.
    async fn start_work(&self, task: TaskId) -> Result<(), String>;
}

#[async_trait]
impl WorkStarter for Dispatcher {
    async fn start_work(&self, task: TaskId) -> Result<(), String> {
        let dispatcher = self.clone();
        tokio::spawn(async move {
            if let Err(e) = dispatcher.work_on(task).await {
                tracing::warn!(%task, error = %e, "automation: work on the task did not complete");
            }
        });
        Ok(())
    }
}

/// The origin an automation leaves on a task: which automation, which run,
/// and how deep in an automation chain the task is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutomationOrigin {
    pub workflow: WorkflowId,
    pub depth: u32,
}

impl AutomationOrigin {
    fn reference(&self, run: impl std::fmt::Display) -> String {
        format!(
            "{AUTOMATION_ORIGIN_PREFIX}{}?run={run}&depth={}",
            self.workflow, self.depth
        )
    }

    /// Every origin marker in a text (a link reference or a description).
    pub fn find_all(text: &str) -> Vec<AutomationOrigin> {
        let mut out = Vec::new();
        let mut rest = text;
        while let Some(at) = rest.find(AUTOMATION_ORIGIN_PREFIX) {
            rest = &rest[at + AUTOMATION_ORIGIN_PREFIX.len()..];
            let token: &str = rest
                .split(|c: char| c.is_whitespace() || c == ')')
                .next()
                .unwrap_or_default();
            let (id, query) = token.split_once('?').unwrap_or((token, ""));
            // Exactly a hyphenated UUID, so trailing punctuation does not matter.
            let Some(workflow) = id.get(..36).and_then(|id| WorkflowId::from_str(id).ok()) else {
                continue;
            };
            let depth = query
                .split('&')
                .find_map(|kv| kv.strip_prefix("depth="))
                .and_then(|d| d.parse().ok())
                .unwrap_or(1);
            out.push(AutomationOrigin { workflow, depth });
        }
        out
    }
}

/// The application's [`ActionExecutor`] for automations: real tasks, real
/// assignments, real notifications and messages. Cheap to clone.
#[derive(Clone)]
pub struct WorkforceActions {
    tasks: TaskService,
    org: OrgService,
    notifications: NotificationService,
    comms: Option<CommsService>,
    starter: Option<Arc<dyn WorkStarter>>,
    emergency_stop: Arc<AtomicBool>,
    limits: AutomationLimits,
    recent: Arc<Mutex<HashMap<WorkflowId, VecDeque<Instant>>>>,
}

/// An action's failure, and whether trying again could help.
struct Refusal {
    message: String,
    retryable: bool,
}

impl Refusal {
    fn permanent(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: false,
        }
    }
}

impl From<TaskError> for Refusal {
    fn from(e: TaskError) -> Self {
        Self {
            retryable: matches!(e, TaskError::Storage(_)),
            message: e.to_string(),
        }
    }
}

impl From<CommsError> for Refusal {
    fn from(e: CommsError) -> Self {
        Self {
            retryable: matches!(e, CommsError::Storage(_) | CommsError::RateLimited { .. }),
            message: e.to_string(),
        }
    }
}

impl From<aai_org::OrgError> for Refusal {
    fn from(e: aai_org::OrgError) -> Self {
        Self {
            retryable: matches!(e, aai_org::OrgError::Storage(_)),
            message: e.to_string(),
        }
    }
}

type Step = Result<Value, Refusal>;

impl WorkforceActions {
    /// `tasks` may be any handle: the executor always acts as [`Actor::System`],
    /// with the running automation as the [`Origin`].
    /// `emergency_stop` must be the application's one stop flag.
    pub fn new(
        tasks: TaskService,
        org: OrgService,
        notifications: NotificationService,
        emergency_stop: Arc<AtomicBool>,
    ) -> Self {
        Self {
            tasks: tasks.acting_as(Actor::System),
            org,
            notifications,
            comms: None,
            starter: None,
            emergency_stop,
            limits: AutomationLimits::default(),
            recent: Arc::default(),
        }
    }

    /// Enables `notify.role` and `channel.post`.
    pub fn with_comms(mut self, comms: CommsService) -> Self {
        self.comms = Some(comms);
        self
    }

    /// Enables `task.start`. Without a starter, assigned tasks wait for the
    /// background worker (or a person) to start them.
    pub fn with_work_starter(mut self, starter: Arc<dyn WorkStarter>) -> Self {
        self.starter = Some(starter);
        self
    }

    pub fn with_limits(mut self, limits: AutomationLimits) -> Self {
        self.limits = limits;
        self
    }

    /// The emergency-stop flag this executor checks.
    pub fn emergency_stop(&self) -> Arc<AtomicBool> {
        self.emergency_stop.clone()
    }

    /// Every action kind automations may use, for the engine and the editor.
    /// Kinds without a backing service are included, marked "not available in
    /// this version", so starter templates load; they fail when run.
    pub fn catalog() -> ActionCatalog {
        let catalog = ActionCatalog::new();
        for spec in Self::specs() {
            catalog.register(spec);
        }
        catalog
    }

    /// The kinds this version can actually perform.
    pub fn supported_kinds() -> Vec<String> {
        Self::specs()
            .into_iter()
            .map(|s| s.kind)
            .filter(|k| !UNAVAILABLE.iter().any(|(u, _)| u == k))
            .collect()
    }

    fn specs() -> Vec<ActionSpec> {
        let text = || json!({"type": "string"});
        let opt_text = || json!({"type": ["string", "null"]});
        let mut specs = vec![
            ActionSpec::new(
                "task.create",
                "Create a task in a company (optionally in a project and assigned to an employee). Returns {task_id, status}.",
            )
            .title("Create a task")
            // Model-free actions do not count against the daily model-run caps.
            .uses_model(false)
            .schema(json!({
                "type": "object",
                "required": ["title"],
                "properties": {
                    "title": text(),
                    "description": opt_text(),
                    "company_id": opt_text(),
                    "project_id": opt_text(),
                    "parent_id": opt_text(),
                    "assignee_id": opt_text(),
                    "employee_id": opt_text(),
                    "priority": {"type": ["string", "null"], "enum": ["low", "normal", "high", "critical", null]},
                    "status": {"type": ["string", "null"], "enum": ["backlog", "planned", "ready", null]},
                    "source_url": opt_text(),
                    "labels": {"type": ["array", "null"]}
                }
            }))
            .risk(RiskLevel::Medium),
            ActionSpec::new("employee.assign", "Assign an employee to a task. Returns {task_id, employee_id, status}.")
                .title("Assign an employee")
                .uses_model(false)
                .schema(json!({
                    "type": "object",
                    "required": ["task_id"],
                    "properties": {"task_id": text(), "employee_id": text(), "strategy": text()}
                }))
                .risk(RiskLevel::Medium)
                .idempotent(true),
            ActionSpec::new(
                "task.start",
                "Start work on an assigned task now instead of waiting for the background worker. Returns {task_id, started}.",
            )
            .title("Start work on a task")
            .schema(json!({"type": "object", "required": ["task_id"], "properties": {"task_id": text()}}))
            .risk(RiskLevel::Medium)
            .idempotent(true),
            ActionSpec::new("notify.owner", "Send a notification to the owner. Returns {notification_id, delivered}.")
                .title("Notify the owner")
                .uses_model(false)
                .schema(json!({
                    "type": "object",
                    "required": ["title"],
                    "properties": {
                        "title": text(),
                        "body": opt_text(),
                        "report_id": opt_text(),
                        "task_id": opt_text(),
                        "severity": {"type": ["string", "null"], "enum": ["info", "success", "warning", null]}
                    }
                }))
                .idempotent(true),
            ActionSpec::new(
                "notify.role",
                "Message whoever holds a role (e.g. manager, or a title such as development_manager) in the company announcements. Returns {notified, message_id}.",
            )
            .title("Notify a role")
            .uses_model(false)
            .schema(json!({
                "type": "object",
                "required": ["role", "title"],
                "properties": {"role": text(), "title": text(), "body": opt_text(), "url": opt_text()}
            })),
            ActionSpec::new(
                "channel.post",
                "Post a message in a company channel or a task discussion. Give channel_id, task_id, or channel: \"announcements\". Returns {message_id, channel_id}.",
            )
            .title("Post a message")
            .uses_model(false)
            .schema(json!({
                "type": "object",
                "required": ["body"],
                "properties": {"body": text(), "channel_id": opt_text(), "task_id": opt_text(), "channel": opt_text()}
            })),
        ];
        // The vocabulary of the starter templates that nothing backs yet.
        for template_action in aai_automation::templates::suggested_actions() {
            if let Some((_, instead)) = UNAVAILABLE
                .iter()
                .find(|(kind, _)| *kind == template_action.kind)
            {
                let title = format!("{} (not available in this version)", template_action.title);
                let description = format!(
                    "Not available in this version: {instead}. {}",
                    template_action.description
                );
                let mut spec = template_action.title(title);
                spec.description = description;
                specs.push(spec);
            }
        }
        specs
    }

    fn spec_of(kind: &str) -> Option<ActionSpec> {
        Self::specs().into_iter().find(|s| s.kind == kind)
    }

    fn stopped(&self) -> bool {
        self.emergency_stop.load(Ordering::SeqCst)
    }

    /// The task service as this run's automation: the system, for automation X.
    fn tasks_for(&self, ctx: &RunContext) -> TaskService {
        self.tasks
            .acting_with_origin(Actor::System, Origin::automation(ctx.workflow_id))
    }

    /// Count this action against its automation's per-minute budget.
    fn within_rate(&self, workflow: WorkflowId) -> bool {
        let mut recent = self.recent.lock().unwrap_or_else(PoisonError::into_inner);
        let window = recent.entry(workflow).or_default();
        let now = Instant::now();
        while window
            .front()
            .is_some_and(|t| now.duration_since(*t) > Duration::from_secs(60))
        {
            window.pop_front();
        }
        if window.len() >= self.limits.max_actions_per_minute as usize {
            return false;
        }
        window.push_back(now);
        true
    }

    /// The automation that created `task`, from the origin the task service
    /// recorded on its first status-history entry (`None` for tasks made by
    /// anything else, or before origins were recorded).
    async fn creator_of(&self, task: &Task) -> Result<Option<WorkflowId>, Refusal> {
        let history = self.tasks.status_history_with_origin(task.id).await?;
        Ok(history
            .iter()
            .find(|e| e.entry.from.is_none())
            .and_then(|e| e.origin.as_ref())
            .filter(|o| o.kind() == "automation")
            .and_then(|o| o.id())
            .and_then(|id| WorkflowId::from_str(id).ok()))
    }

    /// How deep in an automation chain `task` is: the depth on its origin
    /// links, 1 for a task an automation created without one, 0 otherwise.
    /// A forged link can only make the chain look deeper (stricter).
    async fn depth_of(&self, task: &Task, created_by_automation: bool) -> Result<u32, Refusal> {
        let mut depth = u32::from(created_by_automation);
        for link in self.tasks.list_links(task.id).await? {
            for origin in AutomationOrigin::find_all(&link.reference) {
                depth = depth.max(origin.depth);
            }
        }
        Ok(depth)
    }

    /// For a run started by an event: refuse when this automation caused the
    /// event, or when the event is about a task this automation created, and
    /// return the depth of the automation chain the task belongs to (0 when
    /// no automation made it).
    async fn loop_guard(&self, ctx: &RunContext) -> Result<u32, Refusal> {
        if ctx.trigger.kind != TriggerKind::Event {
            return Ok(0);
        }
        let own = Origin::automation(ctx.workflow_id);
        if ctx.trigger.payload.get("origin").and_then(Value::as_str) == Some(own.as_str()) {
            return Err(Refusal::permanent(
                "loop guard: this run was started by an event this automation caused itself; stopped so the automation cannot trigger itself endlessly",
            ));
        }
        let Some(task) = ctx
            .trigger
            .payload
            .get("task_id")
            .and_then(Value::as_str)
            .and_then(|s| s.parse::<TaskId>().ok())
        else {
            return Ok(0);
        };
        let task = match self.tasks.get_task(task).await {
            Ok(t) => t,
            // A deleted task cannot feed a loop.
            Err(TaskError::NotFound { .. }) => return Ok(0),
            Err(e) => return Err(e.into()),
        };
        let creator = self.creator_of(&task).await?;
        if creator == Some(ctx.workflow_id) {
            return Err(Refusal::permanent(format!(
                "loop guard: this run was started by an event about task \"{}\", which this automation created itself; stopped so the automation cannot trigger itself endlessly",
                task.title
            )));
        }
        self.depth_of(&task, creator.is_some()).await
    }

    /// The company an action works in: the automation's own, or (for an
    /// installation-wide automation) the one named in the parameters.
    fn company(&self, ctx: &RunContext, params: &Value) -> Result<Option<CompanyId>, Refusal> {
        let named = opt_id::<CompanyId>(params, "company_id")?;
        match (ctx.company, named) {
            (Some(own), Some(named)) if own != named => Err(Refusal::permanent(format!(
                "this automation belongs to company {own} and cannot act in company {named}"
            ))),
            (Some(own), _) => Ok(Some(own)),
            (None, named) => Ok(named),
        }
    }

    /// The company's approval policy for this action. `Ok(None)` when it may run.
    async fn company_gate(
        &self,
        company: Option<CompanyId>,
        spec: &ActionSpec,
        ctx: &RunContext,
    ) -> Result<Option<ActionOutcome>, Refusal> {
        let Some(company) = company else {
            return Ok(None);
        };
        if ctx.approval.as_ref().is_some_and(|a| a.decision.approved) {
            return Ok(None);
        }
        let policy = self.org.get_company(company).await?.policy.approval_policy;
        match policy.decide(spec.risk, self.stopped()) {
            ApprovalDecision::Allow => Ok(None),
            ApprovalDecision::RequireApproval => Ok(Some(ActionOutcome::NeedsApproval {
                approval_ref: format!(
                    "{AUTOMATION_ORIGIN_PREFIX}{}:{}:{}",
                    ctx.workflow_id, ctx.run_id, ctx.step_id
                ),
            })),
            ApprovalDecision::Deny => Err(Refusal::permanent(format!(
                "the company's approval policy does not allow {} automatically",
                spec.kind
            ))),
        }
    }

    async fn run(&self, action: &ActionCall, ctx: &RunContext) -> ActionOutcome {
        // 1. Emergency stop: nothing happens, and the step may be retried later.
        if self.stopped() {
            return ActionOutcome::failed("emergency stop is engaged; nothing was done", true);
        }
        // 2. Never: permission changes, approvals, deletion, secrets.
        let lowered = action.kind.to_ascii_lowercase();
        if let Some(word) = FORBIDDEN_WORDS.iter().find(|w| lowered.contains(*w)) {
            return ActionOutcome::failed(
                format!(
                    "action '{}' is refused: automations may not {word} anything (no permission changes, approvals or deletions)",
                    action.kind
                ),
                false,
            );
        }
        // 3. Only what this version can really do.
        if let Some((_, instead)) = UNAVAILABLE.iter().find(|(k, _)| *k == action.kind) {
            return ActionOutcome::failed(
                format!(
                    "action '{}' is not available in this version; {instead}",
                    action.kind
                ),
                false,
            );
        }
        let Some(spec) = Self::spec_of(&action.kind) else {
            return ActionOutcome::failed(
                format!("action '{}' is not available in this version", action.kind),
                false,
            );
        };
        // 4. Loop guard and rate limit.
        let chain_depth = match self.loop_guard(ctx).await {
            Ok(d) => d,
            Err(r) => return ActionOutcome::failed(r.message, r.retryable),
        };
        if !self.within_rate(ctx.workflow_id) {
            return ActionOutcome::failed(
                format!(
                    "rate limit: automation \"{}\" already performed {} actions in the last minute; stopped to prevent a runaway loop",
                    ctx.workflow_name, self.limits.max_actions_per_minute
                ),
                false,
            );
        }
        // 5. The company's approval policy.
        let params = &action.params;
        let company = match self.company(ctx, params) {
            Ok(c) => c,
            Err(r) => return ActionOutcome::failed(r.message, r.retryable),
        };
        match self.company_gate(company, &spec, ctx).await {
            Ok(None) => {}
            Ok(Some(hold)) => return hold,
            Err(r) => return ActionOutcome::failed(r.message, r.retryable),
        }
        // Checked again right before acting: approval lookups take time.
        if self.stopped() {
            return ActionOutcome::failed("emergency stop is engaged; nothing was done", true);
        }

        let result = match action.kind.as_str() {
            "task.create" => self.create_task(ctx, params, company, chain_depth).await,
            "employee.assign" => self.assign(ctx, params).await,
            "task.start" => self.start(ctx, params).await,
            "notify.owner" => self.notify_owner(ctx, params, company).await,
            "notify.role" => self.notify_role(ctx, params, company).await,
            "channel.post" => self.post(ctx, params, company).await,
            other => Err(Refusal::permanent(format!(
                "action '{other}' is not available in this version"
            ))),
        };
        match result {
            Ok(output) => ActionOutcome::success(output),
            Err(r) => ActionOutcome::failed(r.message, r.retryable),
        }
    }

    // -- actions ---------------------------------------------------------------

    async fn create_task(
        &self,
        ctx: &RunContext,
        params: &Value,
        company: Option<CompanyId>,
        chain_depth: u32,
    ) -> Step {
        let company = company.ok_or_else(|| {
            Refusal::permanent(
                "task.create needs a company: the automation belongs to none and no company_id was given",
            )
        })?;
        let depth = chain_depth + 1;
        if depth > self.limits.max_chain_depth {
            return Err(Refusal::permanent(format!(
                "loop guard: this would be the {depth}th task in a chain of automation-created tasks (limit {}); stopped so automations cannot keep triggering each other",
                self.limits.max_chain_depth
            )));
        }
        let title = required_str(params, "title")?;
        let origin = AutomationOrigin {
            workflow: ctx.workflow_id,
            depth,
        };
        let reference = origin.reference(ctx.run_id);

        let mut description = opt_str(params, "description").unwrap_or_default();
        if let Some(labels) = params.get("labels").and_then(Value::as_array) {
            let labels: Vec<String> = labels
                .iter()
                .map(|l| l.as_str().map_or_else(|| l.to_string(), str::to_string))
                .collect();
            if !labels.is_empty() {
                description.push_str(&format!("\n\nLabels: {}", labels.join(", ")));
            }
        }
        if let Some(text) = ctx.check.as_ref().and_then(what_changed) {
            description.push_str(&format!("\n\nWhat changed since the last check:\n{text}"));
        }
        description.push_str(&format!(
            "\n\nCreated by automation \"{}\" ({reference}).",
            ctx.workflow_name
        ));

        let mut new = NewTask::new(company, title);
        new.description = description.trim().to_string();
        new.project = opt_id::<ProjectId>(params, "project_id")?;
        new.parent = opt_id::<TaskId>(params, "parent_id")?;
        new.assignee = match opt_id::<EmployeeId>(params, "assignee_id")? {
            Some(e) => Some(e),
            None => opt_id::<EmployeeId>(params, "employee_id")?,
        };
        if let Some(p) = opt_str(params, "priority") {
            new.priority = serde_json::from_value::<Priority>(json!(p))
                .map_err(|_| Refusal::permanent(format!("unknown priority '{p}'")))?;
        }
        new.status = Some(match opt_str(params, "status").as_deref() {
            None | Some("ready") => TaskStatus::Ready,
            Some("planned") => TaskStatus::Planned,
            Some("backlog") => TaskStatus::Backlog,
            Some(other) => {
                return Err(Refusal::permanent(format!(
                    "a task created by an automation starts as backlog, planned or ready, not '{other}'"
                )));
            }
        });

        let tasks = self.tasks_for(ctx);
        let task = tasks.create_task(new).await?;
        // The chain depth as a link: it shows on the task and is part of its event trail.
        let mut warnings = Vec::new();
        let link = NewLink::new(LinkKind::Url, reference.clone())
            .titled(format!("Created by automation \"{}\"", ctx.workflow_name));
        if let Err(e) = tasks.add_link(task.id, link).await {
            tracing::warn!(task = %task.id, error = %e, "automation: could not link the task to its automation");
            warnings.push(format!("origin link not recorded: {e}"));
        }
        if let Some(url) = opt_str(params, "source_url")
            && let Err(e) = tasks
                .add_link(task.id, NewLink::new(LinkKind::Url, url).titled("Source"))
                .await
        {
            warnings.push(format!("source link not recorded: {e}"));
        }
        Ok(json!({
            "task_id": task.id,
            "company_id": task.company,
            "project_id": task.project,
            "assignee_id": task.assignee,
            "status": task.status,
            "origin": reference,
            "warnings": warnings,
        }))
    }

    async fn task_in_scope(&self, ctx: &RunContext, params: &Value) -> Result<Task, Refusal> {
        let id = required_id::<TaskId>(params, "task_id")?;
        let task = self.tasks.get_task(id).await?;
        if let Some(own) = ctx.company
            && task.company != own
        {
            return Err(Refusal::permanent(format!(
                "task \"{}\" belongs to another company than this automation",
                task.title
            )));
        }
        Ok(task)
    }

    async fn assign(&self, ctx: &RunContext, params: &Value) -> Step {
        let task = self.task_in_scope(ctx, params).await?;
        if let Some(strategy) = opt_str(params, "strategy")
            && strategy != "explicit"
        {
            return Err(Refusal::permanent(format!(
                "assignment strategy '{strategy}' is not available in this version; name the employee with employee_id"
            )));
        }
        let employee = required_id::<EmployeeId>(params, "employee_id")?;
        // Work is not handed to someone an owner pause holds: the automation
        // is told why, so it (or its author) can pick someone else.
        if let Some(why) = self.org.is_paused(employee).await? {
            return Err(Refusal::permanent(format!(
                "not assigned: the employee is held ({}); choose someone else or resume them first",
                crate::pause::describe(&why)
            )));
        }
        let task = self.tasks_for(ctx).assign(task.id, employee).await?;
        Ok(json!({"task_id": task.id, "employee_id": employee, "status": task.status}))
    }

    async fn start(&self, ctx: &RunContext, params: &Value) -> Step {
        let task = self.task_in_scope(ctx, params).await?;
        let Some(starter) = &self.starter else {
            return Err(Refusal::permanent(
                "starting work directly is not connected in this installation; an assigned task is picked up by the background worker",
            ));
        };
        if task.assignee.is_none() {
            return Err(Refusal::permanent(format!(
                "task \"{}\" has no assignee; assign it first",
                task.title
            )));
        }
        starter
            .start_work(task.id)
            .await
            .map_err(Refusal::permanent)?;
        Ok(json!({"task_id": task.id, "started": true}))
    }

    async fn notify_owner(
        &self,
        ctx: &RunContext,
        params: &Value,
        company: Option<CompanyId>,
    ) -> Step {
        let title = required_str(params, "title")?;
        let severity = match opt_str(params, "severity").as_deref() {
            None | Some("info") => Severity::Info,
            Some("success") => Severity::Success,
            Some("warning") => Severity::Warning,
            Some(other) => {
                return Err(Refusal::permanent(format!(
                    "severity '{other}' is not one an automation may use (info, success, warning)"
                )));
            }
        };
        let mut body = opt_str(params, "body").unwrap_or_default();
        if let Some(report) = opt_str(params, "report_id") {
            body.push_str(&format!("\n\nReport: {report}"));
        }
        body.push_str(&format!(
            "\n\nSent by automation \"{}\" ({AUTOMATION_ORIGIN_PREFIX}{}){}.",
            ctx.workflow_name,
            ctx.workflow_id,
            if ctx.unprompted {
                ", not in reply to anything you asked"
            } else {
                ""
            }
        ));
        let entities = EntityRefs {
            company,
            task: opt_id::<TaskId>(params, "task_id")?,
            ..EntityRefs::default()
        };
        // Keyed by the attempt, so repeating the same attempt cannot notify twice.
        let new = NewNotification::new(NotificationKind::SystemNotice, severity, title)
            .body(body.trim().to_string())
            .entities(entities)
            .dedupe_key(format!("automation:{}", ctx.idempotency_key));
        match self.notifications.notify(new).await? {
            NotifyOutcome::Delivered(d) => Ok(json!({
                "notification_id": d.notification.id,
                "delivered": true,
            })),
            NotifyOutcome::Suppressed(SuppressReason::Duplicate { existing }) => Ok(json!({
                "notification_id": existing,
                "delivered": true,
                "repeated": true,
            })),
            NotifyOutcome::Suppressed(reason) => Ok(json!({
                "notification_id": null,
                "delivered": false,
                "suppressed": format!("{reason:?}"),
            })),
        }
    }

    fn comms(&self, kind: &str) -> Result<&CommsService, Refusal> {
        self.comms.as_ref().ok_or_else(|| {
            Refusal::permanent(format!(
                "{kind} is not available: messaging is not connected to automations in this installation"
            ))
        })
    }

    async fn notify_role(
        &self,
        ctx: &RunContext,
        params: &Value,
        company: Option<CompanyId>,
    ) -> Step {
        let comms = self.comms("notify.role")?;
        let company = company.ok_or_else(|| {
            Refusal::permanent("notify.role needs a company: the automation belongs to none and no company_id was given")
        })?;
        let role = slug(&required_str(params, "role")?);
        let title = required_str(params, "title")?;
        let holders: Vec<_> = self
            .org
            .list_employees(company, false)
            .await?
            .into_iter()
            .filter(|e| e.role_kind.as_str() == role || slug(&e.title) == role)
            .collect();
        if holders.is_empty() {
            return Err(Refusal::permanent(format!(
                "nobody in the company holds the role '{role}'"
            )));
        }
        let mut text = title.clone();
        if let Some(body) = opt_str(params, "body") {
            text.push_str(&format!("\n\n{body}"));
        }
        if let Some(url) = opt_str(params, "url") {
            text.push_str(&format!("\n\n{url}"));
        }
        text.push_str(&format!(
            "\n\n(Sent by automation \"{}\".)",
            ctx.workflow_name
        ));
        let channel = comms.announcements_channel(company).await?;
        // A mention reaches an inbox only for members. Every employee of the
        // company may read its announcements, so this grants nothing new.
        for e in &holders {
            comms
                .add_member(channel.id, Participant::Employee(e.id))
                .await?;
        }
        let mut message = NewMessage::structured(
            channel.id,
            Participant::System,
            text,
            notice(ctx, "notify_role"),
        );
        for e in &holders {
            message = message.mention(e.id);
        }
        let posted = comms.post(message).await?;
        Ok(json!({
            "notified": holders.iter().map(|e| e.id).collect::<Vec<_>>(),
            "message_id": posted.id,
            "channel_id": channel.id,
        }))
    }

    async fn post(&self, ctx: &RunContext, params: &Value, company: Option<CompanyId>) -> Step {
        let comms = self.comms("channel.post")?;
        let body = required_str(params, "body")?;
        let channel = if let Some(id) = opt_id::<ChannelId>(params, "channel_id")? {
            comms.channel(id).await?
        } else if params.get("task_id").is_some_and(|v| !v.is_null()) {
            let task = self.task_in_scope(ctx, params).await?;
            comms.task_channel_for(task.id, task.company).await?
        } else if opt_str(params, "channel").as_deref() == Some("announcements") {
            let company = company
                .ok_or_else(|| Refusal::permanent("posting to announcements needs a company"))?;
            comms.announcements_channel(company).await?
        } else {
            return Err(Refusal::permanent(
                "channel.post needs channel_id, task_id or channel: \"announcements\"",
            ));
        };
        if channel.kind == ChannelKind::Direct {
            return Err(Refusal::permanent(
                "automations do not post into private conversations",
            ));
        }
        if let (Some(own), Some(theirs)) = (ctx.company, channel.company_id)
            && own != theirs
        {
            return Err(Refusal::permanent(
                "the channel belongs to another company than this automation",
            ));
        }
        let text = format!(
            "{body}\n\n(Posted by automation \"{}\".)",
            ctx.workflow_name
        );
        let posted = comms
            .post(NewMessage::structured(
                channel.id,
                Participant::System,
                text,
                notice(ctx, "channel_post"),
            ))
            .await?;
        Ok(json!({"message_id": posted.id, "channel_id": channel.id}))
    }
}

#[async_trait]
impl ActionExecutor for WorkforceActions {
    async fn execute(&self, action: &ActionCall, ctx: &RunContext) -> ActionOutcome {
        let outcome = self.run(action, ctx).await;
        if let ActionOutcome::Failed { message, .. } = &outcome {
            tracing::info!(workflow = %ctx.workflow_id, run = %ctx.run_id, kind = %action.kind, %message, "automation action failed");
        }
        outcome
    }
}

/// The structured part of a message an automation posts: who sent it.
fn notice(ctx: &RunContext, code: &str) -> MessagePayload {
    MessagePayload::SystemNotice(SystemNotice {
        code: Some(format!("automation.{code}")),
        details: json!({
            "origin": format!("{AUTOMATION_ORIGIN_PREFIX}{}", ctx.workflow_id),
            "workflow_id": ctx.workflow_id,
            "workflow_run_id": ctx.run_id,
            "unprompted": ctx.unprompted,
        }),
    })
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.trim().chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

/// Most text about a change put into one task, in characters.
const MAX_CHANGE_CHARS: usize = 12_000;

/// What the look before the work found, for the task's description. The text
/// quotes a page, a file or a repository, so it is fenced as untrusted.
/// `None` when the run had no such look or it named no change.
fn what_changed(check: &CheckOutput) -> Option<String> {
    let parts: Vec<String> = check
        .items
        .iter()
        .filter_map(|i| {
            let changed = i.get("changed")?.as_str()?;
            Some(match i.get("what").and_then(Value::as_str) {
                Some(what) => format!("{what}\n{changed}"),
                None => changed.to_string(),
            })
        })
        .collect();
    if parts.is_empty() {
        return None;
    }
    let text: String = parts.join("\n\n").chars().take(MAX_CHANGE_CHARS).collect();
    Some(aai_tools::fence_untrusted("automation.check", &text))
}

fn opt_str(params: &Value, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn required_str(params: &Value, key: &str) -> Result<String, Refusal> {
    opt_str(params, key).ok_or_else(|| Refusal::permanent(format!("parameter `{key}` is required")))
}

fn opt_id<T: FromStr>(params: &Value, key: &str) -> Result<Option<T>, Refusal> {
    match opt_str(params, key) {
        None => Ok(None),
        Some(s) => s
            .parse()
            .map(Some)
            .map_err(|_| Refusal::permanent(format!("parameter `{key}` is not a valid id: '{s}'"))),
    }
}

fn required_id<T: FromStr>(params: &Value, key: &str) -> Result<T, Refusal> {
    opt_id(params, key)?.ok_or_else(|| Refusal::permanent(format!("parameter `{key}` is required")))
}

// ---------------------------------------------------------------------------
// Wiring
// ---------------------------------------------------------------------------

/// A builder for the automation engine with this executor, its catalog and
/// the same emergency stop already set. Set a secret store for signed
/// webhooks (and a clock in tests) before `build()`.
pub fn automation_service(
    db: Db,
    bus: EventBus,
    actions: WorkforceActions,
    config: EngineConfig,
) -> AutomationServiceBuilder {
    let estop = actions.emergency_stop();
    AutomationService::builder(db, bus, Arc::new(actions))
        .catalog(WorkforceActions::catalog())
        .emergency_stop(estop)
        .config(config)
}

/// The running automation engine. Dropping the handle does not stop it; call
/// [`AutomationHandle::shutdown`].
pub struct AutomationHandle {
    service: AutomationService,
    recovery: RecoveryReport,
    shutdown: watch::Sender<bool>,
    join: JoinHandle<AutomationResult<()>>,
}

impl AutomationHandle {
    /// The engine: workflow CRUD, manual runs, approvals, run history, webhooks.
    pub fn service(&self) -> &AutomationService {
        &self.service
    }

    /// What startup recovery found (interrupted runs, runs needing a person).
    pub fn recovery(&self) -> &RecoveryReport {
        &self.recovery
    }

    /// Stop the loop and wait for it. Runs in flight are persisted step by step
    /// and settled by recovery at the next start.
    pub async fn shutdown(self) -> AutomationResult<()> {
        // Fails only when the loop has already exited; the join below reports
        // how it ended either way.
        let _ = self.shutdown.send(true);
        match self.join.await {
            Ok(result) => result,
            Err(e) => Err(aai_automation::AutomationError::Corrupt(format!(
                "automation loop ended abnormally: {e}"
            ))),
        }
    }
}

/// Start the automation engine: recover runs interrupted by the last shutdown,
/// then run the scheduler loop, which also listens to the event bus (event
/// triggers, `wait_for_event` steps). Call once at application start.
pub async fn start_automation(service: AutomationService) -> AutomationResult<AutomationHandle> {
    let recovery = service.recover().await?;
    if !recovery.needs_verification.is_empty() || !recovery.failed.is_empty() {
        tracing::warn!(
            needs_verification = recovery.needs_verification.len(),
            failed = recovery.failed.len(),
            "automation: interrupted runs need attention"
        );
    }
    let (shutdown, rx) = watch::channel(false);
    let looped = service.clone();
    let join = tokio::spawn(async move { looped.run_loop(rx).await });
    Ok(AutomationHandle {
        service,
        recovery,
        shutdown,
        join,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_are_found_in_links_and_descriptions() {
        let wf = WorkflowId::new();
        let o = AutomationOrigin {
            workflow: wf,
            depth: 2,
        };
        let reference = o.reference("run-1");
        assert_eq!(AutomationOrigin::find_all(&reference), vec![o]);
        let text = format!("Do the thing.\n\nCreated by automation \"x\" ({reference}).");
        assert_eq!(AutomationOrigin::find_all(&text), vec![o]);
        assert!(AutomationOrigin::find_all("automation: nothing here").is_empty());
        assert_eq!(
            AutomationOrigin::find_all(&format!("automation:{wf}")),
            vec![AutomationOrigin {
                workflow: wf,
                depth: 1
            }]
        );
    }

    #[test]
    fn catalog_has_no_dangerous_kinds_and_marks_unavailable_ones() {
        let catalog = WorkforceActions::catalog();
        for spec in catalog.list() {
            assert!(
                !FORBIDDEN_WORDS.iter().any(|w| spec.kind.contains(w)),
                "{}",
                spec.kind
            );
        }
        for (kind, _) in UNAVAILABLE {
            let spec = catalog.get(kind).expect(kind);
            assert!(
                spec.description
                    .starts_with("Not available in this version")
            );
        }
        let supported = WorkforceActions::supported_kinds();
        assert!(supported.contains(&"task.create".to_string()));
        assert!(!supported.contains(&"agent.run".to_string()));
    }

    #[test]
    fn only_model_free_actions_are_marked_model_free() {
        let catalog = WorkforceActions::catalog();
        for kind in [
            "task.create",
            "employee.assign",
            "notify.owner",
            "notify.role",
            "channel.post",
        ] {
            assert!(!catalog.get(kind).expect(kind).uses_model, "{kind}");
        }
        // Starting work wakes an employee's model; so do the template-only kinds.
        for kind in ["task.start", "agent.run", "report.generate"] {
            assert!(catalog.get(kind).expect(kind).uses_model, "{kind}");
        }
    }

    #[test]
    fn every_starter_template_validates_against_the_catalog() {
        let catalog = WorkforceActions::catalog();
        for t in aai_automation::templates::all() {
            let problems = aai_automation::validate::validate(&t.spec, &catalog);
            assert!(
                aai_automation::validate::is_acceptable(&problems),
                "{}: {problems:#?}",
                t.key
            );
        }
    }

    #[test]
    fn roles_match_by_kind_or_title() {
        assert_eq!(slug("Development Manager"), "development_manager");
        assert_eq!(slug(" CEO "), "ceo");
    }
}
