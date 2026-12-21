//! The workforce's [`ExternalWork`] over the app: the tasks of an employee
//! staffed on an external agent CLI run through that CLI in a worktree of
//! the task's repository, behind the runner's launch gate.
//!
//! Bound to the [`AppCore`] once it is built (the dispatcher is created
//! before it). What the CLI says is untrusted: only its fenced summary
//! reaches the task, and its changes stay uncommitted for review.

use super::ExtRunInput;
use super::staffing::staffed_on;
use super::usage::{observed, reported_reset, waiting_for_reset};
use crate::AppCore;
use aai_core::id::EmployeeId;
use aai_core::{CoreError, CoreResult};
use aai_extagent::{ApprovalState, ExternalRunReport, RunOutcome, Worktree};
use aai_git::ManagedWorktree;
use aai_git::pr::TemplateVars;
use aai_git::worktree::{NewWorktree, WorktreeStatus};
use aai_memory::knowledge::Work;
use aai_runtime::Run;
use aai_tasks::Task;
use aai_workforce::{CompanyGit, ExternalOutcome, ExternalWork};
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

/// The task's own worktree, or a new one from the repository's default branch.
async fn worktree_for(
    company_git: &CompanyGit,
    task: &Task,
    run: &Run,
    repo: &aai_git::ConnectedRepo,
    root: &std::path::Path,
) -> CoreResult<ManagedWorktree> {
    let manager = company_git.worktrees(task.company)?;
    if let Some(w) = manager
        .list(root)
        .await?
        .into_iter()
        .find(|w| w.task_id == Some(task.id) && w.status == WorktreeStatus::Active)
    {
        return Ok(w);
    }
    Ok(manager
        .create(NewWorktree {
            repo_root: root.to_path_buf(),
            repository_id: Some(repo.id),
            base_ref: repo.default_branch.clone(),
            vars: TemplateVars {
                task_id: Some(task.id),
                title: task.title.clone(),
                employee: run.state.identity.name.clone(),
                employee_id: Some(run.employee_id),
                issue_number: None,
                summary: String::new(),
            },
            branch: None,
        })
        .await?)
}

fn finished(report: &ExternalRunReport, wt: &ManagedWorktree) -> ExternalOutcome {
    if let Some(h) = &report.handover {
        return ExternalOutcome::Later {
            reason: h.message.clone(),
            retry_at: h.notice.resets_at.as_deref().and_then(reported_reset),
        };
    }
    let success = report.succeeded();
    let mut summary = report.fenced_summary.clone();
    summary.push_str(&format!(
        "\n\nWorktree {} (branch {}): {} changed file(s), uncommitted.",
        wt.path.display(),
        wt.branch,
        report.change_set.files.len()
    ));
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
    ExternalOutcome::Finished { summary, success }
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
        // The CLI said its limit is used up until a reset: wait for it, on
        // the same agent. Never another login of the same vendor.
        if let Some(seen) = observed(&core.db, agent).await?
            && let Some((w, at)) = waiting_for_reset(&seen, Utc::now())
        {
            return Ok(ExternalOutcome::Later {
                reason: format!(
                    "{agent} reported its {} limit reached; waiting for the reset at {}",
                    w.window,
                    at.to_rfc3339()
                ),
                retry_at: Some(at),
            });
        }
        let repo = match core.task_repo(task).await? {
            Ok(r) => r,
            Err(outcome) => return Ok(outcome),
        };
        let Some(root) = repo.local_path.clone() else {
            return Ok(ExternalOutcome::Denied {
                reason: "the repository has no local clone".into(),
            });
        };
        let company_git = CompanyGit::new(
            core.db.clone(),
            core.git.clone(),
            core.git.cli().clone(),
            core.workspaces_dir(),
        );
        let wt = worktree_for(&company_git, task, run, &repo, &root).await?;
        let worktree = Worktree::open(&wt.path, &company_git.worktree_root(task.company)?)?;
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
            .ext_run_permissions(run, task.company, agent, &wt.path)
            .await?;
        let outcome = core
            .ext_agents
            .run(
                ExtRunInput {
                    company: task.company,
                    employee: run.employee_id,
                    launch_ref: task.id.to_string(),
                    repository: repo.id.to_string(),
                    spec_id: agent.to_string(),
                    worktree,
                    prompt: [run.objective.as_str(), &goal, &known, &lessons.block]
                        .into_iter()
                        .map(str::trim_end)
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n\n"),
                    // The commit the branch started from: what the CLI's
                    // repository-config check compares against.
                    base_ref: Some(wt.base_commit.clone()),
                    permissions: Some(permissions),
                },
                core.is_stopped(),
            )
            .await?;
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
                finished(&report, &wt)
            }
            RunOutcome::NeedsApproval { request } => ExternalOutcome::NeedsApproval {
                reason: format!(
                    "Waiting for a person to approve running {agent}: {}",
                    request.reason
                ),
            },
            RunOutcome::Denied { reason } => ExternalOutcome::Denied { reason },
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

    async fn approval_decided(&self, task: &Task) -> CoreResult<bool> {
        let latest = self
            .core()?
            .ext_agents
            .store
            .latest_for_launch(&task.id.to_string())
            .await?;
        Ok(latest.is_none_or(|a| a.state != ApprovalState::Pending))
    }
}
