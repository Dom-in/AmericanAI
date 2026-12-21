//! "What still holds this task": asked by the task page before anybody
//! presses Start, and again when the owner comes back from the place where
//! they removed the last obstacle.
//!
//! It only reads. [`AppCore::start_task_work`] decides when work is started;
//! the checks are the same functions, so the two cannot disagree about why.

use crate::AppCore;
use crate::review_throttle::review_queue_full;
use crate::run_status::{RunPhase, RunReason, RunStatusLine};
use crate::safety::pauses::pause_refusal;
use aai_core::id::TaskId;
use aai_core::{CoreError, CoreResult, Refusal, RefusalCode};
use aai_gateway::{HealthStatus, ProviderAccount, ProviderKind};
use aai_security::Actor;
use aai_tasks::{TaskError, TaskStatus};
use aai_workforce::check_pause;

impl AppCore {
    /// The first thing that keeps `id` from being worked on now; `None` when
    /// it can start, is being worked on, is over, or nobody has it yet (the
    /// page asks for an employee then). Needs `task.view` in its company.
    pub async fn task_hold(&self, actor: &Actor, id: TaskId) -> CoreResult<Option<Refusal>> {
        self.reading(actor, crate::Readable::Task(id)).await?;
        match self.check_start(id).await {
            Ok(()) => Ok(None),
            Err(CoreError::Refused(why)) => Ok(Some(*why)),
            Err(e) => Err(e),
        }
    }

    async fn check_start(&self, id: TaskId) -> CoreResult<()> {
        let detail = self.tasks.task_detail(id).await?;
        let task = &detail.task;
        let Some(assignee) = task.assignee else {
            return Ok(());
        };
        let handed_in = matches!(task.status, TaskStatus::Reviewing | TaskStatus::Testing);
        if task.status.is_terminal() || handed_in || self.is_task_running(id) {
            return Ok(());
        }
        self.ensure_running()?;
        self.ensure_company_running(task.company).await?;
        if let Some(hold) = check_pause(&self.org, &self.pauses, assignee).await {
            return Err(pause_refusal(&hold, task));
        }
        if !detail.blocking.is_empty() {
            return Err(TaskError::DependenciesIncomplete {
                task: id,
                to: TaskStatus::InProgress,
                blocking: detail.blocking.clone(),
            }
            .into());
        }
        self.admit_outcome(task, assignee).await?;
        if let Some((limit, waiting)) = self.review_backlog(task).await? {
            return Err(review_queue_full(task, limit, waiting).into());
        }
        // Why the last attempt stopped, while that is still so.
        if let Some(run) = self.dispatcher.open_run(id).await?
            && let Some(why) = held_by(&self.run_status_line(&run).await?)
        {
            let ai = matches!(
                why.code,
                RefusalCode::AiKeyRefused | RefusalCode::AiLimit | RefusalCode::AiUnavailable
            );
            if !ai || !self.an_ai_answers().await? {
                return Err(why.into());
            }
        }
        if self.budget_spent(task.company, assignee).await? {
            return Err(Refusal::new(
                RefusalCode::SpendingLimit,
                "the spending limit is reached; raise it first",
            )
            .about("employee", assignee)
            .into());
        }
        self.check_room(task, assignee).await
    }

    /// Whether some connected AI can be asked now: what an earlier attempt was
    /// told is then over. Practice mode counts only where no real AI is
    /// connected, as it does not stand in for one.
    async fn an_ai_answers(&self) -> CoreResult<bool> {
        let now = chrono::Utc::now();
        let accounts = self.gateway.accounts().await?;
        let practice = |a: &ProviderAccount| a.provider == ProviderKind::Mock;
        let real = accounts.iter().any(|a| a.enabled && !practice(a));
        Ok(accounts.iter().any(|a| {
            !(real && practice(a))
                && a.is_usable_at(now)
                && a.health.status != HealthStatus::Unavailable
        }))
    }

    /// Refused when no AI is connected at all: asked before a plan is drafted, so the
    /// owner is sent to connect one instead of finding a failed draft.
    pub(crate) async fn require_an_ai(&self) -> CoreResult<()> {
        if self.gateway.models(None).await?.is_empty() {
            return Err(Refusal::new(
                RefusalCode::NoAi,
                "no models are registered (connect an account and discover its models)",
            )
            .into());
        }
        Ok(())
    }
}

/// What the owner has to do about a run that waits or stopped, if that is
/// more than pressing Start again.
fn held_by(line: &RunStatusLine) -> Option<Refusal> {
    if matches!(line.phase, RunPhase::Working | RunPhase::Done) {
        return None;
    }
    let question = line
        .approval_id
        .as_deref()
        .is_some_and(|a| a.starts_with(aai_workforce::QUESTION_PREFIX));
    let code = match line.reason {
        RunReason::Approval if question => RefusalCode::QuestionWaits,
        RunReason::Approval => RefusalCode::ApprovalWaits,
        RunReason::ModelSignIn => RefusalCode::AiKeyRefused,
        RunReason::ModelLimit => RefusalCode::AiLimit,
        RunReason::NoModel => RefusalCode::AiUnavailable,
        _ => return None,
    };
    let message = line
        .detail
        .clone()
        .unwrap_or_else(|| "the last attempt is still held".into());
    Some(
        Refusal::new(code, message)
            .fact("employee", line.employee_name.clone())
            .about("employee", line.employee_id)
            .about("run", line.run_id),
    )
}
