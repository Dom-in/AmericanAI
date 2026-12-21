//! What the chat shows beside the messages: what became of each message the
//! owner sent, how each reply stands or ended, and what a run did. All of it
//! is read from records; nothing is taken from what a model says about
//! itself, and no share of work done is computed.

use super::replies::state_of_run;
use super::store::{
    ChatNeed, Delivery, DeliveryRow, HoldCause, ReplyPath, ReplyRow, ReplyState, ReplyUsage,
};
use crate::AppCore;
use crate::run_wall::{WallCall, call_target};
use crate::views::RunSummary;
use aai_comms::Participant;
use aai_core::id::{CompanyId, EmployeeId, MessageId, RunId, TaskId};
use aai_core::{CoreResult, RiskLevel};
use aai_memory::knowledge::{Sources, Work};
use aai_runtime::{AgentStatus, ModelRef};
use aai_security::Actor;
use aai_tasks::{TaskFilter, TaskStatus};
use aai_tools::{ApprovalRequest, ApprovalStatus};
use chrono::{DateTime, Utc};
use serde::Serialize;

/// What became of a person's message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageDelivery {
    /// Goes out by itself; `reason` says what it waits for, if anything.
    Waiting,
    /// Goes out only when you press Send; `reason` says why it was held.
    Held,
    /// Handed over; read at the run's next step.
    NextStep,
    /// The employee has read it.
    Read,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeliveryView {
    pub message_id: MessageId,
    pub state: MessageDelivery,
    /// The app's own words, in English. Screens show [`Self::cause`] in the
    /// owner's language and this as detail; older messages have no cause.
    pub reason: Option<String>,
    /// Why it waits or is held, as a code.
    pub cause: Option<HoldCause>,
    /// What the owner has to do before it can be sent.
    pub needs: Option<ChatNeed>,
    /// The task whose run has or gets it, when it is not a reply.
    pub task_id: Option<TaskId>,
    pub run_id: Option<RunId>,
    pub reply_id: Option<String>,
}

/// Calls of one tool in a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolCount {
    pub tool: String,
    pub calls: u32,
    /// Failed, or ended without a known result.
    pub not_succeeded: u32,
}

/// One attempt to answer the owner.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReplyView {
    pub id: String,
    pub path: ReplyPath,
    /// From the state of the run, never from its words.
    pub state: ReplyState,
    /// What it waits for, or why it stopped.
    pub reason: Option<String>,
    /// While it waits: for what, as a code the screens put into words.
    pub waits_for: Option<HoldCause>,
    /// The text so far, while an agent program writes it; more follows as
    /// [`super::ChatDelta`].
    pub draft: Option<String>,
    /// The message with the answer.
    pub message_id: Option<MessageId>,
    pub task_id: Option<TaskId>,
    pub run_id: Option<RunId>,
    pub model: Option<ModelRef>,
    /// Model turns taken.
    pub steps: u32,
    pub tools: Vec<ToolCount>,
    /// For an agent program's answer, as it reported it. Engine runs have
    /// their own trace.
    pub usage: Option<ReplyUsage>,
    /// Knowledge Base documents the app gave the employee for this answer,
    /// as recorded. What the answer names as its source is only its words.
    pub sources: Sources,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
}

/// An action held for a person. Decided on its card, never by a message.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HeldAction {
    pub approval_id: String,
    pub tool: String,
    pub summary: String,
    pub risk: RiskLevel,
    pub since: DateTime<Utc>,
}

/// The plan handed in for approval (`plan.submit`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlanView {
    pub approval_id: String,
    pub approved: bool,
    pub summary: String,
    /// As written. Which steps are done is not recorded, so it is not shown.
    pub steps: Vec<String>,
}

/// Work the employee passed on from this task.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DelegatedView {
    pub task_id: TaskId,
    pub title: String,
    pub status: TaskStatus,
    pub assignee_id: Option<EmployeeId>,
    pub assignee_name: Option<String>,
    pub executing: bool,
}

/// What a run did, for the lines inside the chat.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChatRunView {
    pub run: RunSummary,
    pub state: ReplyState,
    pub reason: Option<String>,
    /// Tool calls, oldest first.
    pub calls: Vec<WallCall>,
    pub approvals: Vec<HeldAction>,
    pub plan: Option<PlanView>,
    /// The run's own notes of finished and remaining work.
    pub completed: Vec<String>,
    pub pending: Vec<String>,
    pub delegated: Vec<DelegatedView>,
}

fn delivery_view(d: DeliveryRow) -> DeliveryView {
    DeliveryView {
        message_id: d.message_id,
        state: match (d.state, d.read_by) {
            (Delivery::Waiting, _) => MessageDelivery::Waiting,
            (Delivery::Held, _) => MessageDelivery::Held,
            (Delivery::InRun, None) => MessageDelivery::NextStep,
            (Delivery::InRun, Some(_)) | (Delivery::Answering | Delivery::Delivered, _) => {
                MessageDelivery::Read
            }
        },
        reason: d.reason.filter(|_| d.read_by.is_none()),
        needs: d.cause.map_or(d.needs, HoldCause::needs),
        cause: d.cause.filter(|_| d.read_by.is_none()),
        task_id: d.task_id,
        run_id: d.read_by,
        reply_id: d.reply_id,
    }
}

fn strings(args: &serde_json::Value, key: &str) -> Vec<String> {
    let items = args.get(key).and_then(|v| v.as_array());
    items
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
        .map(str::to_string)
        .collect()
}

fn plan_of(requests: &[ApprovalRequest]) -> Option<PlanView> {
    let r = requests
        .iter()
        .rev()
        .find(|r| r.tool == aai_workforce::PLAN_SUBMIT)?;
    Some(PlanView {
        approval_id: r.id.to_string(),
        approved: matches!(
            r.status,
            ApprovalStatus::Approved | ApprovalStatus::Executed
        ),
        summary: r
            .arguments
            .get("summary")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        steps: strings(&r.arguments, "steps"),
    })
}

impl AppCore {
    /// Deliveries and replies for the messages of one page.
    pub(crate) async fn chat_outcomes(
        &self,
        employee: EmployeeId,
        me: Participant,
        messages: &[MessageId],
    ) -> CoreResult<(Vec<DeliveryView>, Vec<ReplyView>)> {
        let store = self.chat_store();
        let rows = store.replies(employee, me, messages).await?;
        let runs: Vec<RunId> = rows
            .iter()
            .filter_map(|r| r.run.as_ref().map(|r| r.id))
            .collect();
        let mut counts = store.tool_counts(&runs).await?;
        let replies = rows
            .into_iter()
            .map(|r| {
                let run = r.run.as_ref().map(|r| r.id);
                let (mine, rest) = std::mem::take(&mut counts)
                    .into_iter()
                    .partition(|c| Some(c.0) == run);
                counts = rest;
                self.reply_view(r, mine)
            })
            .collect();
        // Read last: a reply shown as ended has its messages settled.
        let deliveries = store.deliveries(messages).await?;
        Ok((deliveries.into_iter().map(delivery_view).collect(), replies))
    }

    /// Put the documents handed over for each reply on it, for `actor`.
    pub(crate) async fn chat_sources(
        &self,
        actor: &Actor,
        company: CompanyId,
        replies: &mut [ReplyView],
    ) -> CoreResult<()> {
        let work = |r: &ReplyView| match r.run_id {
            Some(run) => Work::Run(run),
            None => Work::Reply(r.id.clone()),
        };
        let works: Vec<Work> = replies.iter().map(work).collect();
        let mut found = self.knowledge_sources(actor, company, &works).await?;
        for r in replies {
            r.sources = found.remove(&work(r)).unwrap_or_default();
        }
        Ok(())
    }

    fn reply_view(&self, r: ReplyRow, tools: Vec<(RunId, String, u32, u32)>) -> ReplyView {
        let executing = r.task_id.is_some_and(|t| self.reply_moving(t));
        let (state, reason) = match &r.run {
            // An ended reply keeps what was recorded when it ended.
            _ if !r.state.is_open() => (r.state, r.reason),
            _ if r.task_cancelled => (ReplyState::Stopped, Some("its task was cancelled".into())),
            Some(run) => state_of_run(run, executing),
            None if executing => (ReplyState::Working, None),
            None => (r.state, r.reason),
        };
        let waits_for = match &r.run {
            Some(run) if state == ReplyState::Waiting => match run.status {
                AgentStatus::WaitingForApproval => Some(HoldCause::Approval),
                AgentStatus::WaitingForResources => Some(HoldCause::NoModel),
                _ => None,
            },
            _ => None,
        };
        ReplyView {
            waits_for,
            draft: self.chat.cli.draft(r.employee_id, &r.id),
            id: r.id,
            path: r.path,
            state,
            reason,
            message_id: r.message_id,
            task_id: r.task_id,
            run_id: r.run.as_ref().map(|r| r.id),
            model: r.run.as_ref().and_then(|r| r.model.clone()),
            steps: r.run.as_ref().map_or(0, |r| r.steps),
            tools: tools
                .into_iter()
                .map(|(_, tool, calls, not_succeeded)| ToolCount {
                    tool,
                    calls,
                    not_succeeded,
                })
                .collect(),
            usage: r.usage,
            sources: Sources::default(),
            started_at: r.started_at,
            ended_at: r.ended_at,
        }
    }

    /// What a run of an employee did. Checked like the conversation.
    pub async fn team_chat_run(&self, actor: &Actor, run: RunId) -> CoreResult<ChatRunView> {
        let store = self.engine.store();
        let record = store.get(run).await?;
        self.chat_employee(actor, record.employee_id).await?;
        let summary = self.run_detail(actor, run).await?.run;
        let calls = store
            .executions(run)
            .await?
            .iter()
            .map(|e| WallCall {
                tool: e.tool.clone(),
                target: call_target(&e.arguments),
                status: e.status,
                at: e.finished_at.unwrap_or(e.started_at),
            })
            .collect();
        let requests: Vec<ApprovalRequest> = match record.task_id {
            Some(task) => self.task_view(task).await?.approvals,
            None => Vec::new(),
        };
        let delegated = match (record.task_id, record.company_id) {
            (Some(task), Some(company)) => self.chat_delegated(task, company).await?,
            _ => Vec::new(),
        };
        let row = super::store::RunRow {
            id: run,
            status: record.status,
            reason: record.state.status_reason.clone(),
            model: None,
            steps: record.state.steps,
        };
        let (state, reason) = state_of_run(&row, summary.executing);
        Ok(ChatRunView {
            state,
            reason,
            calls,
            approvals: requests
                .iter()
                .filter(|r| r.run_id == run && r.status == ApprovalStatus::Pending)
                .map(|r| HeldAction {
                    approval_id: r.id.to_string(),
                    tool: r.tool.clone(),
                    summary: r.summary.clone(),
                    risk: r.risk,
                    since: r.created_at,
                })
                .collect(),
            plan: plan_of(&requests),
            completed: record.state.notes.completed.clone(),
            pending: record.state.notes.pending.clone(),
            delegated,
            run: summary,
        })
    }

    async fn chat_delegated(
        &self,
        task: TaskId,
        company: aai_core::id::CompanyId,
    ) -> CoreResult<Vec<DelegatedView>> {
        let mut filter = TaskFilter::company(company);
        filter.parent = Some(task);
        let children = self.tasks.list_tasks(&filter).await?;
        if children.is_empty() {
            return Ok(Vec::new());
        }
        let people = self.org.list_employees(company, true).await?;
        Ok(children
            .into_iter()
            .map(|t| DelegatedView {
                assignee_name: people
                    .iter()
                    .find(|e| Some(e.id) == t.assignee)
                    .map(|e| e.name.clone()),
                executing: self.is_task_running(t.id),
                task_id: t.id,
                title: t.title,
                status: t.status,
                assignee_id: t.assignee,
            })
            .collect())
    }
}
