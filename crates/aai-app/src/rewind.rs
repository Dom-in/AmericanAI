//! Rewind a run to step N (FG-04): put the workspace files back as they were
//! after step N (aai-undo), cut the transcript at the same step and keep the
//! cut-off part as an archived branch (aai-runtime), then optionally let the
//! run continue, with a new instruction if the owner gives one.
//!
//! Rewinding is destructive, so it follows the restore rules: it is
//! authorised as `run.rewind` by the security service (role, company scope
//! against the run's company, session and policy; refusals are audited
//! there), aai-undo checks once more that a person asked, files changed after the run are left alone unless the
//! person confirms overwriting them, and everything is audited (`run.rewind`
//! plus one `files.restore` entry per file). Side effects outside the
//! workspace (commands, network calls, git pushes, messages) cannot be taken
//! back: they are listed as not undone, never as reverted.

use crate::AppCore;
use crate::change_audit::ChangeRecord;
use aai_core::id::RunId;
use aai_core::{CoreError, CoreResult, Event, EventKind};
use aai_runtime::{ArchivedMessage, ExecutionStatus, RewindTo, ToolEffect, ToolExecution};
use aai_security::{Action, Actor};
use aai_undo::{RestoreOptions, RestoreRecord, RewindAction, RewindFile, UndoError};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// What kind of outside effect a call had.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SideEffectKind {
    Command,
    Network,
    Git,
    Message,
    Other,
}

/// A call of the cut-off steps whose effect a rewind does not take back.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NotUndone {
    pub call_id: String,
    pub tool: String,
    pub kind: SideEffectKind,
    pub status: ExecutionStatus,
    pub started_at: DateTime<Utc>,
}

/// What a rewind would do. Nothing has changed yet.
#[derive(Debug, Clone, Serialize)]
pub struct RewindPreview {
    pub run_id: RunId,
    pub to_step: u32,
    pub from_step: u32,
    /// Transcript messages that would move to the archive.
    pub messages: usize,
    pub files: Vec<RewindFile>,
    /// Files changed after the run; left alone unless `force`.
    pub conflicts: usize,
    pub not_undone: Vec<NotUndone>,
    /// Why the run could not continue right after the rewind, if it could not.
    pub continue_blocker: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RewindRequest {
    pub run_id: RunId,
    pub to_step: u32,
    #[serde(default)]
    pub instruction: Option<String>,
    /// Overwrite files changed after the run.
    #[serde(default)]
    pub force: bool,
    /// Start the run again right after the rewind.
    #[serde(default)]
    pub resume: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RewindOutcome {
    pub rewind_id: String,
    pub run_id: RunId,
    pub to_step: u32,
    pub from_step: u32,
    pub files: Vec<RestoreRecord>,
    pub not_undone: Vec<NotUndone>,
    pub resumed: bool,
    pub resume_error: Option<String>,
}

/// An archived branch: what one rewind cut off.
#[derive(Debug, Clone, Serialize)]
pub struct RewindBranch {
    pub id: String,
    pub to_step: u32,
    pub from_step: u32,
    pub instruction: Option<String>,
    pub at: DateTime<Utc>,
    pub messages: Vec<ArchivedMessage>,
    pub not_undone: Vec<NotUndone>,
}

/// Rough kind of a tool's outside effect, from its name.
pub fn side_effect_kind(tool: &str) -> SideEffectKind {
    let t = tool.to_ascii_lowercase().replace('_', ".");
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    if has(&["git", "github", "pull.request", "pr."]) {
        SideEffectKind::Git
    } else if has(&[
        "shell", "cargo", "process", "exec", "command", "npm", "pnpm",
    ]) {
        SideEffectKind::Command
    } else if has(&["message", "send", "mail", "notify", "comms", "chat", "post"]) {
        SideEffectKind::Message
    } else if has(&["http", "web", "fetch", "browser", "net", "url", "api"]) {
        SideEffectKind::Network
    } else {
        SideEffectKind::Other
    }
}

pub(crate) fn undo_err(e: UndoError) -> CoreError {
    match e {
        UndoError::NotHuman(_) => CoreError::PermissionDenied(e.to_string()),
        UndoError::NotFound(m) => CoreError::not_found("snapshot", m),
        UndoError::FilesChanged => CoreError::Conflict(e.to_string()),
        UndoError::PathRefused { .. } | UndoError::TooLarge { .. } => {
            CoreError::Invalid(e.to_string())
        }
        other => CoreError::Internal(other.to_string()),
    }
}

impl AppCore {
    /// Calls of the cut-off steps that a rewind cannot take back: every call
    /// that may have acted, except file writes the undo snapshots cover.
    fn not_undone(&self, executions: &[ToolExecution]) -> Vec<NotUndone> {
        let guard = self.undo_guard();
        executions
            .iter()
            .filter(|e| e.effect != ToolEffect::Read)
            .filter(|e| e.status != ExecutionStatus::AwaitingApproval)
            .filter(|e| !guard.guards(&e.tool))
            .map(|e| NotUndone {
                call_id: e.call_id.clone(),
                tool: e.tool.clone(),
                kind: side_effect_kind(&e.tool),
                status: e.status,
                started_at: e.started_at,
            })
            .collect()
    }

    async fn continue_blocker(&self, run: &aai_runtime::Run) -> Option<String> {
        let Some(task) = run.task_id else {
            return Some("the run is not attached to a task".into());
        };
        match self.tasks.get_task(task).await {
            Ok(t) if t.status.is_terminal() => Some(format!(
                "its task is already {}; reopen the task to continue",
                t.status
            )),
            Ok(_) => None,
            Err(e) => Some(e.to_string()),
        }
    }

    /// What rewinding `run_id` to after step `to_step` would do. Reading it
    /// needs `run.view` in the run's company (`run_access`).
    pub async fn rewind_preview(
        &self,
        actor: &Actor,
        run_id: RunId,
        to_step: u32,
    ) -> CoreResult<RewindPreview> {
        let run = self.engine.store().get(run_id).await?;
        self.require_run(actor, Action::RunView, run.id, run.employee_id)
            .await?;
        let plan = self.engine.rewind_plan(run_id, to_step).await?;
        let files = self
            .undo
            .rewind_plan(run_id, to_step)
            .await
            .map_err(undo_err)?;
        Ok(RewindPreview {
            run_id,
            to_step,
            from_step: plan.from_step,
            messages: plan.messages,
            conflicts: files.iter().filter(|f| f.conflict.is_some()).count(),
            files,
            not_undone: self.not_undone(&plan.executions),
            continue_blocker: self.continue_blocker(&run).await,
        })
    }

    /// Rewind a run as `actor`, a person allowed `run.rewind` in the run's
    /// company. Refused (nothing changes) while the run works or holds a call
    /// for a decision, and while files changed after the run would be
    /// overwritten without `force`.
    pub async fn rewind_run(&self, actor: &Actor, req: RewindRequest) -> CoreResult<RewindOutcome> {
        let run = self.engine.store().get(req.run_id).await?;
        self.require_run(actor, Action::RunRewind, run.id, run.employee_id)
            .await?;
        let Some(person) = actor.human() else {
            return Err(CoreError::PermissionDenied(
                "only a signed-in person can rewind a run".into(),
            ));
        };
        if let Some(task) = run.task_id
            && self.is_task_running(task)
        {
            return Err(CoreError::Conflict(
                "the run is working right now; stop it first".into(),
            ));
        }
        let files = self
            .undo
            .rewind_plan(req.run_id, req.to_step)
            .await
            .map_err(undo_err)?;
        let conflicts: Vec<&str> = files
            .iter()
            .filter(|f| f.conflict.is_some() && f.action != RewindAction::Keep)
            .map(|f| f.file.rel_path.as_str())
            .collect();
        if !conflicts.is_empty() && !req.force {
            return Err(CoreError::Conflict(format!(
                "{} file(s) changed after the run ({}); nothing was rewound. Confirm overwriting them to go ahead",
                conflicts.len(),
                conflicts.join(", ")
            )));
        }

        let rewind = self
            .engine
            .rewind(
                req.run_id,
                RewindTo {
                    to_step: req.to_step,
                    instruction: req.instruction.clone(),
                    requested_by: format!("user {}", person.user_id()),
                },
            )
            .await?;
        let not_undone = self.not_undone(&rewind.archived.executions);
        let restored = self
            .undo
            .rewind_files(
                req.run_id,
                req.to_step,
                &rewind.id,
                actor,
                RestoreOptions { force: req.force },
            )
            .await;
        let records = match restored {
            Ok(r) => r,
            Err(e) => {
                self.audit_rewind(actor, &run, &rewind, &[], &not_undone, Some(&e.to_string()))
                    .await;
                return Err(CoreError::Internal(format!(
                    "the conversation was rewound to step {}, but the files could not be: {e}",
                    req.to_step
                )));
            }
        };
        self.audit_rewind(actor, &run, &rewind, &records, &not_undone, None)
            .await;

        let (resumed, resume_error) = if req.resume {
            match self.continue_blocker(&run).await {
                Some(why) => (false, Some(why)),
                None => match run.task_id {
                    Some(task) => match self.start_task_work(task).await {
                        Ok(_) => (true, None),
                        Err(e) => (false, Some(e.to_string())),
                    },
                    None => (false, Some("the run is not attached to a task".into())),
                },
            }
        } else {
            (false, None)
        };
        Ok(RewindOutcome {
            rewind_id: rewind.id,
            run_id: req.run_id,
            to_step: req.to_step,
            from_step: rewind.from_step,
            files: records,
            not_undone,
            resumed,
            resume_error,
        })
    }

    /// The archived branches of a run, oldest first.
    pub async fn run_rewinds(&self, actor: &Actor, run_id: RunId) -> CoreResult<Vec<RewindBranch>> {
        let run = self.engine.store().get(run_id).await?;
        let company = self
            .require_run(actor, Action::RunView, run.id, run.employee_id)
            .await?;
        let mut rewinds = self.engine.store().rewinds(run_id).await?;
        if let Some(concealed) = self.concealed_for(actor, run_id, company).await? {
            for r in &mut rewinds {
                concealed.conceal(r.archived.messages.iter_mut().map(|m| &mut m.message));
            }
        }
        Ok(rewinds
            .into_iter()
            .map(|r| RewindBranch {
                not_undone: self.not_undone(&r.archived.executions),
                id: r.id,
                to_step: r.to_step,
                from_step: r.from_step,
                instruction: r.instruction,
                at: r.at,
                messages: r.archived.messages,
            })
            .collect())
    }

    async fn audit_rewind(
        &self,
        actor: &Actor,
        run: &aai_runtime::Run,
        rewind: &aai_runtime::Rewind,
        records: &[RestoreRecord],
        not_undone: &[NotUndone],
        files_error: Option<&str>,
    ) {
        let mut change = ChangeRecord::new("run.rewind", "run")
            .id(run.id)
            .details(json!({
                "rewind_id": rewind.id,
                "to_step": rewind.to_step,
                "from_step": rewind.from_step,
                "messages_archived": rewind.archived.messages.len(),
                "instruction": rewind.instruction,
                "files": records.len(),
                "files_error": files_error,
                "not_undone": not_undone,
            }));
        if let Some(company) = run.company_id {
            change = change.company(company);
        }
        self.record_change(actor, change).await;
        for r in records {
            self.record_change(
                actor,
                ChangeRecord::new("files.restore", "file")
                    .id(r.path.display())
                    .details(json!({
                        "run_id": r.run_id,
                        "employee_id": r.employee_id,
                        "rewind_id": rewind.id,
                        "to_step": rewind.to_step,
                        "outcome": r.outcome,
                        "detail": r.detail,
                        "forced": r.forced,
                        "replaced_hash": r.replaced_hash,
                    })),
            )
            .await;
        }
        if !records.is_empty() {
            self.bus.publish(Event::new(
                EventKind::FilesRestored,
                format!(
                    "{} file(s) were rewound to step {} of a run",
                    records.len(),
                    rewind.to_step
                ),
                json!({ "run_id": run.id, "employee_id": run.employee_id, "files": records.len(), "rewind_id": rewind.id }),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_are_sorted_into_outside_effects() {
        assert_eq!(side_effect_kind("shell.run"), SideEffectKind::Command);
        assert_eq!(side_effect_kind("cargo_test"), SideEffectKind::Command);
        assert_eq!(side_effect_kind("git.push"), SideEffectKind::Git);
        assert_eq!(side_effect_kind("web.fetch"), SideEffectKind::Network);
        assert_eq!(
            side_effect_kind("comms.send_message"),
            SideEffectKind::Message
        );
        assert_eq!(side_effect_kind("memory.store"), SideEffectKind::Other);
    }
}
