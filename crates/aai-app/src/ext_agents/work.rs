//! The workforce's [`ExternalWork`] over the app: the tasks of an employee
//! staffed on an external agent CLI run through that CLI in a work folder of
//! the task (`place`), behind the runner's launch gate.
//!
//! Bound to the [`AppCore`] once it is built (the dispatcher is created
//! before it). What the CLI says is untrusted: only its fenced summary
//! reaches the task. What becomes of its changes is [`publish`]'s.

use super::ExtRunInput;
use super::launch;
use super::place::WorkPlace;
use super::publish::{self, Finished};
use super::staffing::staffed_on;
use super::usage::{observed, reported_reset, waiting_for_reset};
use crate::AppCore;
use crate::work::STOPPED_BY_OWNER;
use aai_core::id::EmployeeId;
use aai_core::{CoreError, CoreResult};
use aai_extagent::{CancellationToken, ExtAgentError, ExternalRunReport, RunOutcome};
use aai_memory::knowledge::Work;
use aai_runtime::{Run, StopCause};
use aai_tasks::Task;
use aai_workforce::{
    EmployeeDirectory, ExternalNotice, ExternalOutcome, ExternalWork, Handover, LaunchWait,
    OrgStaff, role_block,
};
use async_trait::async_trait;
use chrono::Utc;
use std::sync::{Arc, OnceLock};

#[derive(Default)]
pub(crate) struct ExtWork {
    core: Arc<OnceLock<AppCore>>,
}

impl ExtWork {
    pub(crate) fn bind(&self, core: AppCore) {
        if self.core.set(core).is_err() {
            tracing::warn!("external work bound twice; the first binding is kept");
        }
    }

    fn core(&self) -> CoreResult<&AppCore> {
        self.core.get().ok_or_else(|| {
            CoreError::Internal("the application is still starting; external work waits".into())
        })
    }
}

/// At most this many files are named to the owner.
const NAMED_FILES: usize = 5;

/// The files the agent was not allowed to change.
fn not_allowed(report: &ExternalRunReport) -> String {
    let named: Vec<&str> = report
        .denials
        .iter()
        .filter(|d| d.writes)
        .filter_map(|d| d.target.as_deref())
        .collect();
    let mut text = named[..named.len().min(NAMED_FILES)].join(", ");
    if named.len() > NAMED_FILES {
        text.push_str(", …");
    }
    text
}

fn finished(
    report: &ExternalRunReport,
    place: &WorkPlace,
    published: Option<String>,
) -> ExternalOutcome {
    if let Some(h) = &report.handover {
        return ExternalOutcome::AtLimit {
            reason: h.message.clone(),
            retry_at: h.notice.resets_at.as_deref().and_then(reported_reset),
        };
    }
    let success = report.succeeded();
    if success && report.no_change_allowed {
        return ExternalOutcome::Held {
            reason: not_allowed(report),
            cause: StopCause::ChangesDenied,
        };
    }
    let mut summary = report.fenced_summary.clone();
    summary.push_str("\n\n");
    summary.push_str(&place.changes_note(report.change_set.files.len(), published.as_deref()));
    if !success {
        summary.push_str(&match (report.timed_out, report.exit_code) {
            (true, _) => " The run timed out.".to_string(),
            (false, Some(code)) => format!(" The agent exited with code {code}."),
            (false, None) => " The agent was stopped.".to_string(),
        });
    }
    for w in &report.warnings {
        summary.push_str(&format!("\nWarning: {w}"));
    }
    let notice = if report.denials.iter().any(|d| d.writes) {
        Some(ExternalNotice {
            cause: StopCause::ChangesDenied,
            detail: not_allowed(report),
        })
    } else if report.change_set.files.is_empty() {
        Some(ExternalNotice {
            cause: StopCause::NothingChanged,
            detail: String::new(),
        })
    } else {
        None
    };
    ExternalOutcome::Finished {
        summary,
        success,
        notice,
    }
}

fn stopped_by_owner() -> ExternalOutcome {
    ExternalOutcome::Stopped {
        reason: STOPPED_BY_OWNER.into(),
    }
}

/// Keep what the CLI reported for the run's trace. A failure to keep it is
/// logged and does not change how the run ended.
async fn record_trace(core: &AppCore, run: &Run, agent: &str, report: &ExternalRunReport) {
    let provider = match core.ext_agents.store.get_spec(agent).await {
        Ok(spec) => spec.and_then(|s| crate::run_trace::price_provider(s.spec.output_format)),
        Err(e) => {
            tracing::warn!(error = %e, agent, "could not read the agent spec; no list-price estimate");
            None
        }
    };
    if let Err(e) = crate::run_trace::RunTraceStore::new(core.db.clone())
        .record_cli(run.id, report, provider)
        .await
    {
        tracing::error!(error = %e, run = %run.id, "could not record the external run's usage");
    }
}

#[async_trait]
impl ExternalWork for ExtWork {
    async fn staffed_on(&self, employee: EmployeeId) -> CoreResult<Option<String>> {
        staffed_on(&self.core()?.db, employee).await
    }

    async fn work(&self, task: &Task, run: &Run, agent: &str) -> CoreResult<ExternalOutcome> {
        let core = self.core()?;
        // The CLI said its limit is used up until a reset: wait for it, or
        // the owner's backup carries on (`backup`). Never another login of
        // the same vendor.
        if let Some(seen) = observed(&core.db, agent).await?
            && let Some((w, at)) = waiting_for_reset(&seen, Utc::now())
        {
            return Ok(ExternalOutcome::AtLimit {
                reason: format!(
                    "{agent} reported its {} limit reached; waiting for the reset at {}",
                    w.window,
                    at.to_rfc3339()
                ),
                retry_at: Some(at),
            });
        }
        // Back from a backup: the agent app goes on from its files.
        core.handed_back(task, run, agent).await;
        let place = match core.work_place(task, run).await? {
            Ok(p) => p,
            Err(outcome) => return Ok(outcome),
        };
        // What the task is for, as the engine's employees are told (`GoalPreparer`).
        let goal = match core
            .goal_store()
            .block_for_task(task.company, task.id)
            .await
        {
            Ok(block) => block,
            Err(e) => {
                tracing::warn!(task = %task.id, error = %e, "could not read the task's company goal; continuing without it");
                String::new()
            }
        };
        // Its program has none of our tools, so what the Knowledge Base says
        // about the task goes along.
        let about = format!("{} {}", task.title, task.description);
        let known = core
            .knowledge_for_cli(
                task.company,
                run.employee_id,
                Some(&Work::Run(run.id)),
                &about,
            )
            .await;
        // Who the employee is and how they work: the engine's employees have
        // it as their role instructions. Read now, so a change made while the
        // task waited counts.
        let role = match OrgStaff::new(core.org.clone())
            .profile(run.employee_id)
            .await?
        {
            Some(profile) => {
                let company = core.org.get_company(task.company).await?;
                role_block(&profile, &company.name)
            }
            None => return Err(CoreError::not_found("employee", run.employee_id)),
        };
        // What the employee learned from earlier work, as the engine's
        // employees are given it (`LearningPreparer`).
        let lessons = match core
            .learning
            .lesson_context(run.employee_id, &run.objective)
            .await
        {
            Ok(lessons) => lessons,
            Err(e) => {
                tracing::warn!(task = %task.id, error = %e, "could not read the employee's lessons; continuing without them");
                Default::default()
            }
        };
        let permissions = core
            .ext_run_permissions(run, task.company, agent, &place.worktree.path)
            .await?;
        // The app runs only from here on: a Stop that came before is seen now,
        // one that comes later ends the app.
        let stop = CancellationToken::new();
        core.work.track_request(task.id, stop.clone());
        if core.work.stop_asked(task.id) {
            return Ok(stopped_by_owner());
        }
        let ran = core
            .ext_agents
            .run(
                ExtRunInput {
                    company: task.company,
                    employee: run.employee_id,
                    launch_ref: task.id.to_string(),
                    repository: place.repository_ref(),
                    own_folder: place.own.clone(),
                    spec_id: agent.to_string(),
                    worktree: place.open()?,
                    prompt: [
                        run.objective.as_str(),
                        place.briefing(),
                        &role,
                        &goal,
                        &known,
                        &lessons.block,
                    ]
                    .into_iter()
                    .map(str::trim_end)
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n"),
                    // The commit the branch started from: what the CLI's
                    // repository-config check compares against.
                    base_ref: Some(place.worktree.base_commit.clone()),
                    permissions: Some(permissions.clone()),
                },
                core.is_stopped(),
                &stop,
            )
            .await;
        // The owner's Stop, not a failure: the work can be started again.
        let ended = match &ran {
            Err(CoreError::Internal(m)) => *m == ExtAgentError::Cancelled.to_string(),
            Ok(RunOutcome::Finished(report)) => !report.succeeded(),
            _ => false,
        };
        if ended && stop.is_cancelled() {
            if let Ok(RunOutcome::Finished(report)) = &ran {
                record_trace(core, run, agent, report).await;
            }
            return Ok(stopped_by_owner());
        }
        let outcome = ran?;
        Ok(match outcome {
            RunOutcome::Finished(report) => {
                record_trace(core, run, agent, &report).await;
                // Given only once the app really ran.
                if let Err(e) = core
                    .learning
                    .note_given(run.id, task.id, &lessons.lessons)
                    .await
                {
                    tracing::warn!(run = %run.id, error = %e, "could not record which lessons the run was given");
                }
                let published = match &place.repository {
                    Some(repo) => {
                        publish::after_run(
                            core,
                            Finished {
                                task,
                                run,
                                repo,
                                worktree: &place.worktree,
                                report: &report,
                                permissions,
                            },
                        )
                        .await
                    }
                    None => {
                        core.record_own_results(run, &place.worktree).await;
                        None
                    }
                };
                finished(&report, &place, published)
            }
            RunOutcome::NeedsApproval { request } => ExternalOutcome::NeedsApproval {
                reason: format!(
                    "Waiting for a person to approve running {agent}: {}",
                    request.reason
                ),
            },
            // The owner's mark, given on the task's page: held, not refused.
            RunOutcome::Denied { reason } if reason.ends_with(aai_extagent::NOT_TRUSTED) => {
                ExternalOutcome::Held {
                    reason,
                    cause: StopCause::RepositoryNotTrusted,
                }
            }
            RunOutcome::Denied { reason } => ExternalOutcome::Denied { reason },
            RunOutcome::FilesNotAllowed => ExternalOutcome::Held {
                reason: "the owner has not allowed this employee to change files".into(),
                cause: StopCause::FilesNotAllowed,
            },
            RunOutcome::TooOld { found } => ExternalOutcome::Held {
                reason: format!(
                    "{agent} on this computer is too old to keep its changes inside the work \
                     folder (version: {found})"
                ),
                cause: StopCause::AgentTooOld,
            },
            RunOutcome::AgentFiles { files } => ExternalOutcome::NoWorkPlace {
                reason: format!("an earlier run left agent settings: {}", files.join(", ")),
                cause: StopCause::AgentFiles,
            },
            RunOutcome::OverBudget {
                reason,
                resumes_at,
                unchecked,
            } => ExternalOutcome::OverBudget {
                reason,
                retry_at: if unchecked {
                    chrono::Duration::from_std(aai_workforce::CHECK_RETRY)
                        .ok()
                        .map(|d| aai_core::now() + d)
                } else {
                    resumes_at
                },
                unchecked,
            },
            RunOutcome::NoRunLimit { reason } => ExternalOutcome::NoRunLimit { reason },
            RunOutcome::Busy { reason } => ExternalOutcome::Later {
                reason,
                retry_at: None,
            },
        })
    }

    async fn launch_wait(&self, task: &Task) -> CoreResult<LaunchWait> {
        launch::wait_of(self.core()?, task).await
    }

    async fn backup(
        &self,
        task: &Task,
        run: &Run,
        agent: &str,
        until: Option<chrono::DateTime<Utc>>,
        tried: &[String],
    ) -> CoreResult<Option<Handover>> {
        self.core()?
            .limit_backup(task, run, agent, until, tried)
            .await
    }

    async fn holding_backup(&self, run: &Run) -> CoreResult<Option<Handover>> {
        self.core()?.holding_backup(run).await
    }

    async fn backup_ended(&self, task: &Task, run: &Run, why: &str) -> Option<String> {
        let core = self.core().ok()?;
        match core.backup_ended(task, run, why).await {
            Ok(said) => said,
            Err(e) => {
                tracing::error!(task = %task.id, error = %e, "could not record that a backup stopped carrying a task on");
                None
            }
        }
    }

    async fn backup_finished(&self, task: &Task, run: &Run, agent: &str) -> Option<String> {
        let core = self.core().ok()?;
        match core.model_backup_finished(task, run, agent).await {
            Ok(said) => Some(said),
            Err(e) => {
                tracing::error!(task = %task.id, error = %e, "the changes a backup model made could not be collected");
                Some(format!(
                    "The changes could not be collected for review: {e}."
                ))
            }
        }
    }
}
