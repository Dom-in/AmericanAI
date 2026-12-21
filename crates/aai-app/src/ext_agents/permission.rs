//! Permission requests of Agent Client Protocol agents, in the app's one
//! approval system.
//!
//! A request becomes a held call of the tool [`TOOL_ID`], so it appears with
//! every other approval, is decided by the same people under the same rules,
//! and is audited the same way. The tool does one thing: it tells the waiting
//! agent "yes, once". It is critical risk and always asks, so no approval
//! policy and no standing or per-run grant can answer for a person, and the
//! owner's phone cannot either.
//!
//! The agent carries the action out itself. The answer is only as good as the
//! agent's respect for it; its changes are still reviewed afterwards.

use crate::AppCore;
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_core::{ApprovalPolicy, CoreResult, RiskLevel};
use aai_extagent::{PERM_EXTERNAL_AGENT, PermissionAnswer, PermissionAsk, PermissionBroker};
use aai_org::OrgService;
use aai_runtime::Run;
use aai_tools::{
    ApprovalId, ApprovalStatus, Attendance, CallAssessment, Effect, ExecEnvironment, GrantCheck,
    Outgoing, ResourceLimits, Tool, ToolContext, ToolDescriptor, ToolError, ToolOutput,
    ToolRegistry, ToolStatus, Workspace,
};
use aai_workforce::{RunContextSource, ToolOffer, permissions_for};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;

pub const TOOL_ID: &str = "external_agent.permission";

/// Recorded as who decided when nobody did: the question was withdrawn.
const WITHDRAWN_BY: &str = "system";

/// How often a waiting question looks whether it was rejected.
const POLL: Duration = Duration::from_millis(500);

/// The agents waiting for an answer right now, by question id. Nothing else
/// can be answered: after a restart or the end of a run the entry is gone.
#[derive(Clone, Default)]
pub(crate) struct Waiting(Arc<Mutex<HashMap<String, oneshot::Sender<()>>>>);

impl Waiting {
    fn with<T>(&self, f: impl FnOnce(&mut HashMap<String, oneshot::Sender<()>>) -> T) -> T {
        // Every change is a single insert or remove, so a poisoned map is still whole.
        f(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn open(&self) -> (Question, oneshot::Receiver<()>) {
        let id = uuid::Uuid::now_v7().to_string();
        let (tx, rx) = oneshot::channel();
        self.with(|m| m.insert(id.clone(), tx));
        (
            Question {
                id,
                waiting: self.clone(),
            },
            rx,
        )
    }

    fn is_open(&self, id: &str) -> bool {
        self.with(|m| m.get(id).is_some_and(|tx| !tx.is_closed()))
    }

    /// Tell the agent yes. False when it no longer waits.
    fn allow(&self, id: &str) -> bool {
        self.with(|m| m.remove(id))
            .is_some_and(|tx| tx.send(()).is_ok())
    }
}

/// An open question; closed when dropped.
struct Question {
    id: String,
    waiting: Waiting,
}

impl Drop for Question {
    fn drop(&mut self) {
        self.waiting.with(|m| m.remove(&self.id));
    }
}

/// The tool behind the approval. Only a held call for a question that is
/// still open can run; a model calling it itself is refused.
pub(crate) struct PermissionTool {
    descriptor: ToolDescriptor,
    waiting: Waiting,
}

impl PermissionTool {
    pub(crate) fn new(waiting: Waiting) -> Self {
        let text = json!({ "type": "string" });
        let maybe_text = json!({ "type": ["string", "null"] });
        Self {
            waiting,
            descriptor: ToolDescriptor {
                id: TOOL_ID.into(),
                name: "External agent asks for permission".into(),
                description: "Internal: passes a person's one-time permission to a waiting \
                              external agent. Employees cannot call it."
                    .into(),
                input_schema: json!({
                    "type": "object",
                    "required": ["request", "agent", "kind", "title"],
                    "additionalProperties": false,
                    "properties": {
                        "request": text,
                        "agent": text,
                        "kind": text,
                        "title": text,
                        "tool_name": maybe_text,
                        "command": maybe_text,
                        "paths": { "type": "array", "items": text },
                        "details": { "description": "What the agent reported about the action." },
                    },
                }),
                output_description: "Whether the agent was told.".into(),
                permission: PERM_EXTERNAL_AGENT.into(),
                environment: ExecEnvironment::Process,
                timeout: Duration::from_secs(10),
                limits: ResourceLimits::default(),
                // One-time only everywhere: no policy and no grant covers it.
                risk: RiskLevel::Critical,
                effect: Effect::External,
                version: "1".into(),
            },
        }
    }
}

fn field<'a>(args: &'a Value, name: &str) -> &'a str {
    args.get(name).and_then(Value::as_str).unwrap_or_default()
}

fn gone() -> ToolError {
    ToolError::ApprovalState(
        "the external agent no longer waits for this answer; nothing was allowed".into(),
    )
}

#[async_trait]
impl Tool for PermissionTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, _ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        if !self.waiting.is_open(field(args, "request")) {
            return Err(gone());
        }
        Ok(CallAssessment {
            risk: RiskLevel::Critical,
            extra_permissions: Vec::new(),
            summary: summary(args),
        })
    }

    fn requires_approval(&self, _ctx: &ToolContext, _args: &Value) -> bool {
        true
    }

    /// Work on files stays on this computer.
    fn sends_out(&self, args: &Value) -> bool {
        !matches!(
            field(args, "kind"),
            "read" | "edit" | "delete" | "move" | "search"
        )
    }

    /// The agent runs the action itself; where it leads is not known.
    async fn outgoing(&self, _: &ToolContext, _: &Value) -> Result<Outgoing, ToolError> {
        Ok(Outgoing::default())
    }

    async fn execute(&self, _ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        if !self.waiting.allow(field(&args, "request")) {
            return Err(gone());
        }
        Ok(ToolOutput::text(
            "The external agent was told it may do this once. It carries the action out itself.",
        ))
    }
}

/// One line for the approval card. What the agent wrote stands in quotes.
fn summary(args: &Value) -> String {
    let verb = match field(args, "kind") {
        "read" => "read",
        "edit" => "change files",
        "delete" => "delete",
        "move" => "move or rename files",
        "search" => "search",
        "execute" => "run a command",
        "fetch" => "fetch from the internet",
        "switch_mode" => "change how it works (it may ask less often afterwards)",
        _ => "do something",
    };
    let first_path = args
        .pointer("/paths/0")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let what = [field(args, "command"), first_path, field(args, "title")]
        .into_iter()
        .find(|s| !s.trim().is_empty())
        .unwrap_or("it gave no details");
    format!(
        "{} asks to {verb}: “{}”",
        field(args, "agent"),
        one_line(what, 200)
    )
}

fn one_line(s: &str, max: usize) -> String {
    let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let cut: String = flat.chars().take(max).collect();
    format!("{cut} … (shortened here, complete in the details)")
}

/// The tool is for the app itself; no model is offered it.
pub(crate) struct HidePermissionTool;

impl ToolOffer for HidePermissionTool {
    fn offered(&self, _run: &Run, tool: &ToolDescriptor) -> bool {
        tool.id != TOOL_ID
    }
}

/// Asks for one external run: who it is for, and its open approvals.
pub struct RunPermissions {
    tools: Arc<ToolRegistry>,
    org: OrgService,
    emergency_stop: Arc<AtomicBool>,
    grants: Arc<dyn GrantCheck>,
    waiting: Waiting,
    agent: String,
    run: RunId,
    task: Option<TaskId>,
    company: CompanyId,
    employee: EmployeeId,
    workspace: Workspace,
    attendance: Attendance,
    delegated_by: Vec<EmployeeId>,
    held: Mutex<Vec<ApprovalId>>,
}

impl RunPermissions {
    /// The rules as they are now, not as they were when the run started.
    async fn context(&self) -> CoreResult<ToolContext> {
        let permissions = permissions_for(&self.org.effective_tools(self.employee).await?);
        let policy: ApprovalPolicy = self.org.approval_policy_of(self.employee).await?;
        let mut ctx = ToolContext::new(self.run, self.employee, self.workspace.clone())
            .with_company(self.company)
            .with_permissions(permissions)
            .with_policy(policy)
            .with_emergency_stop(self.emergency_stop.clone())
            // Grants never cover this tool; the check is here for the
            // never-allowed list and for unattended work.
            .with_grants(self.grants.clone())
            .with_attendance(self.attendance)
            .with_delegated_by(self.delegated_by.clone());
        if let Some(t) = self.task {
            ctx = ctx.with_task(t);
        }
        Ok(ctx)
    }

    /// A person started this work or watches it; an automation did not.
    pub(super) fn attended(&self) -> bool {
        self.attendance == Attendance::Attended
    }

    /// For the app's own check commands after the run, under this employee's
    /// rules. Nothing waits for them: a command that needs a person is refused
    /// at once. The run's own attendance stays: work with nobody to ask gets
    /// no command without a permission, a person's own task does.
    pub(super) async fn for_checks(&self) -> CoreResult<ToolContext> {
        Ok(self.context().await?.refusing_instead_of_holding())
    }

    async fn put(&self, ask: PermissionAsk) -> CoreResult<PermissionAnswer> {
        let ctx = self.context().await?;
        let (question, mut allowed) = self.waiting.open();
        let args = json!({
            "request": question.id,
            "agent": self.agent,
            "kind": ask.kind,
            "title": ask.title,
            "tool_name": ask.tool_name,
            "command": ask.command,
            "paths": ask.paths,
            "details": ask.details,
        });
        let result = self.tools.invoke(&ctx, TOOL_ID, args).await;
        let (ToolStatus::ApprovalPending, Some(id)) = (result.status, result.approval_id) else {
            // Refused in code: the emergency stop, a missing permission, the
            // never-allowed list, or nobody who could answer. It is audited.
            tracing::info!(run = %self.run, status = ?result.status, error = ?result.error.as_ref().map(|e| &e.message), "an external agent's question was declined without asking");
            return Ok(PermissionAnswer::Decline);
        };
        self.held.lock().unwrap_or_else(|e| e.into_inner()).push(id);
        loop {
            tokio::select! {
                biased;
                yes = &mut allowed => {
                    return Ok(match yes {
                        Ok(()) => PermissionAnswer::AllowOnce,
                        Err(_) => PermissionAnswer::Decline,
                    });
                }
                () = tokio::time::sleep(POLL) => {}
            }
            match self.tools.approvals().get(id).await {
                Ok(Some(r)) if r.status == ApprovalStatus::Rejected => {
                    return Ok(PermissionAnswer::Decline);
                }
                Ok(Some(_)) => {}
                Ok(None) => return Ok(PermissionAnswer::Decline),
                Err(e) => {
                    tracing::warn!(approval = %id, error = %e, "could not read an approval; still waiting");
                }
            }
        }
    }

    /// The run ended: take its unanswered questions off the owner's list.
    pub(super) async fn close(&self) {
        let held = std::mem::take(&mut *self.held.lock().unwrap_or_else(|e| e.into_inner()));
        for id in held {
            match self.tools.approvals().get(id).await {
                Ok(Some(r)) if r.status == ApprovalStatus::Pending => {
                    withdraw(
                        &self.tools,
                        id,
                        "The agent stopped before this was answered.",
                    )
                    .await;
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(approval = %id, error = %e, "could not check a question of an ended run");
                }
            }
        }
    }
}

/// Close a question nobody answered, as "no".
async fn withdraw(tools: &ToolRegistry, id: ApprovalId, why: &str) {
    if let Err(e) = tools.approvals().reject(id, WITHDRAWN_BY, Some(why)).await {
        // Decided in the same moment, or the database is unavailable. The
        // agent is gone either way, so a late yes allows nothing.
        tracing::warn!(approval = %id, error = %e, "could not withdraw an external agent's question");
    }
}

#[async_trait]
impl PermissionBroker for RunPermissions {
    async fn ask(&self, ask: PermissionAsk) -> PermissionAnswer {
        self.put(ask).await.unwrap_or_else(|e| {
            tracing::error!(run = %self.run, error = %e, "an external agent's question could not be put to the owner; declined");
            PermissionAnswer::Decline
        })
    }
}

impl AppCore {
    /// The way for an external agent working on `run` to ask the owner.
    pub async fn ext_run_permissions(
        &self,
        run: &Run,
        company: CompanyId,
        agent: &str,
        worktree: &std::path::Path,
    ) -> CoreResult<Arc<RunPermissions>> {
        let origin = crate::grant_choices::TaskRunContext::new(self.tasks.clone())
            .context(run)
            .await
            .unwrap_or_else(|e| {
                // Unknown origin: treated as work nobody watches, so a
                // question is declined instead of waiting unseen.
                tracing::warn!(run = %run.id, error = %e, "could not tell who started an external run");
                aai_workforce::RunGrantContext {
                    attendance: Attendance::Unattended {
                        approver_reachable: false,
                    },
                    delegated_by: Vec::new(),
                    origin_known: false,
                }
            });
        let (spec, _, _) = self.ext_agent_spec(agent).await?;
        Ok(Arc::new(RunPermissions {
            tools: self.tools.clone(),
            org: self.org.clone(),
            emergency_stop: self.emergency_stop.clone(),
            grants: self.grant_check.clone(),
            waiting: self.ext_agents.waiting.clone(),
            agent: spec.app_name().to_string(),
            run: run.id,
            task: run.task_id,
            company,
            employee: run.employee_id,
            workspace: Workspace::new(worktree)?,
            attendance: origin.attendance,
            delegated_by: origin.delegated_by,
            held: Mutex::default(),
        }))
    }

    /// Once at startup: questions of agents that ended with the application
    /// can no longer be answered.
    pub(crate) async fn ext_withdraw_stale_questions(&self) -> CoreResult<()> {
        for r in self.tools.approvals().list_pending(None).await? {
            if r.tool == TOOL_ID
                && !self
                    .ext_agents
                    .waiting
                    .is_open(field(&r.arguments, "request"))
            {
                withdraw(
                    &self.tools,
                    r.id,
                    "AmericanAI was closed while the agent waited for this answer.",
                )
                .await;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_names_the_agent_and_the_action_on_one_line() {
        let s = summary(
            &json!({ "agent": "Fake", "kind": "execute", "title": "Tidy up",
                                  "command": "rm\n -rf x" }),
        );
        assert_eq!(s, "Fake asks to run a command: “rm -rf x”");
        let s = summary(&json!({ "agent": "Fake", "kind": "zzz", "title": "" }));
        assert_eq!(s, "Fake asks to do something: “it gave no details”");
        let s = summary(&json!({ "agent": "Fake", "kind": "edit", "paths": ["a".repeat(300)] }));
        assert!(s.contains("shortened here"), "{s}");
    }

    #[tokio::test]
    async fn only_an_open_question_can_be_answered_and_only_once() {
        let w = Waiting::default();
        let (q, rx) = w.open();
        assert!(w.is_open(&q.id));
        assert!(w.allow(&q.id));
        rx.await.unwrap();
        assert!(!w.allow(&q.id));

        let (q, _rx) = w.open();
        let id = q.id.clone();
        drop(q);
        assert!(!w.is_open(&id) && !w.allow(&id));

        let (q, rx) = w.open();
        drop(rx);
        assert!(!w.is_open(&q.id));
    }
}
