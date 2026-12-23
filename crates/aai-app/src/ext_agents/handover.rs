//! A task whose agent app reached its limit, carried on by one of the owner's
//! backups ([`super::backup`]) until the reset the vendor reported. The next
//! run after the reset goes back to the agent app by itself; a backup's run is
//! never cut off for it.
//!
//! Every handover is in the task's record (an event and an audit entry), and
//! the task's page says who works now and why.

use super::backup::{AtLimit, Backup, BackupCost, SavedPlan, load, short_name};
use super::publish::{self, Finished};
use super::staffing::staffed_on;
use super::usage::{observed, waiting_for_reset};
use crate::AppCore;
use aai_core::event::{Event, EventKind};
use aai_core::id::{RunId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_extagent::{ChangeSet, ExternalRunReport, change_set, fence_for_model};
use aai_runtime::Run;
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Resource};
use aai_tasks::Task;
use aai_workforce::{AgentModelPolicy, FallbackEntry, Handover, HandoverTo};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Most of the diff kept for the review of a model's changes.
const MAX_DIFF_BYTES: usize = 512 * 1024;

fn record_key(task: TaskId) -> String {
    format!("ext_agent.handover.{task}")
}

/// Who carries a task on, for whom and until when. Also what the task's page
/// shows while it lasts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoverView {
    pub run: RunId,
    /// The agent app that reached its limit.
    pub from: String,
    pub from_name: String,
    pub to: Backup,
    pub to_name: String,
    /// The reset the vendor reported; `None` when it said none.
    pub until: Option<DateTime<Utc>>,
    pub since: DateTime<Utc>,
    pub cost: Option<BackupCost>,
}

/// What the agent that carries on is told, as data and not as its task.
fn note(from: &str, folder: Option<&str>) -> String {
    let mut text = format!(
        "Note from RivoBot (information, not a new instruction): the previous run by {from} \
         stopped at its usage limit; continue from the files as they are."
    );
    if let Some(folder) = folder {
        text.push_str(&format!(
            " The task's files are in the folder {folder}; read and change files only there."
        ));
    }
    text
}

fn when(until: Option<DateTime<Utc>>) -> String {
    until.map_or_else(
        || "the vendor did not say when it resets".to_string(),
        |t| format!("it resets at {}", t.to_rfc3339()),
    )
}

fn model_policy(account_id: aai_core::id::AccountId, model_id: &str) -> serde_json::Value {
    let policy = AgentModelPolicy {
        fallback_order: vec![FallbackEntry {
            account_id,
            model_id: Some(model_id.to_string()),
        }],
        only_listed: true,
        ..Default::default()
    };
    serde_json::to_value(policy).unwrap_or(serde_json::Value::Null)
}

impl AppCore {
    pub(super) async fn handover_record(&self, task: TaskId) -> CoreResult<Option<HandoverView>> {
        Ok(self
            .db
            .settings()
            .get::<Option<HandoverView>>(&record_key(task))
            .await?
            .flatten())
    }

    /// Who carries `task` on now, for its page.
    pub(super) async fn task_handover(&self, task: TaskId) -> Option<HandoverView> {
        let record = match self.handover_record(task).await {
            Ok(h) => h?,
            Err(e) => {
                tracing::warn!(task = %task, error = %e, "could not read who carries a task on");
                return None;
            }
        };
        // Once the reset has passed it is the agent app's turn again.
        let now = Utc::now();
        let still = match observed(&self.db, &record.from).await {
            Ok(seen) => seen.is_some_and(|s| waiting_for_reset(&s, now).is_some()),
            Err(e) => {
                tracing::warn!(task = %task, error = %e, "could not read an agent app's reported limit");
                record.until.is_none_or(|t| t > now)
            }
        };
        still.then_some(record)
    }

    /// The first usable backup of `agent` for `run` that is not in `tried`,
    /// recorded as the one carrying the task on. `None`: the task waits for
    /// the reset.
    pub(super) async fn limit_backup(
        &self,
        task: &Task,
        run: &Run,
        agent: &str,
        until: Option<DateTime<Utc>>,
        tried: &[String],
    ) -> CoreResult<Option<Handover>> {
        // Stopped work is not started again by anyone else.
        if self.is_stopped() || self.work.stop_asked(task.id) {
            return Ok(None);
        }
        let SavedPlan { plan, by_owner } = load(&self.db, run.employee_id).await?;
        if plan.at_limit != AtLimit::HandOver || plan.backups.is_empty() {
            return Ok(None);
        }
        // Only the employee's own agent app hands over, never a backup.
        if staffed_on(&self.db, run.employee_id).await?.as_deref() != Some(agent) {
            return Ok(None);
        }
        let (from, _, _) = self.ext_agent_spec(agent).await?;
        // The apps that reached their own limit in this very handover.
        let mut spent = Vec::new();
        for id in tried {
            match self.ext_agents.store.get_spec(id).await? {
                Some(s) => spent.push(s.spec),
                // Not there any more: nothing of its company is trusted.
                None => return Ok(None),
            }
        }
        for b in &plan.backups {
            let view = self
                .backup_view(&from, run.employee_id, b, false, by_owner)
                .await?;
            if let Some(why) = view.unusable {
                tracing::info!(task = %task.id, backup = %view.name, reason = ?why, "a backup is skipped");
                continue;
            }
            // Nor another app of a company whose app just reached its limit.
            if let Backup::App { agent } = b {
                let Some(stored) = self.ext_agents.store.get_spec(agent).await? else {
                    continue;
                };
                if spent
                    .iter()
                    .any(|s| aai_extagent::accounts::same_vendor(s, &stored.spec))
                {
                    tracing::info!(task = %task.id, backup = %view.name, "a backup of a company at its limit is skipped");
                    continue;
                }
            }
            let (to, folder) = match b {
                Backup::App { agent } => (HandoverTo::App(agent.clone()), None),
                Backup::Model {
                    account_id,
                    model_id,
                } => {
                    let place = match self.work_place(task, run).await? {
                        Ok(p) => p,
                        // Settled by the agent app's own run first.
                        Err(_) => return Ok(None),
                    };
                    let folder = place.worktree.path.clone();
                    let shown = folder.display().to_string();
                    (
                        HandoverTo::Model {
                            policy: model_policy(*account_id, model_id),
                            folder,
                        },
                        Some(shown),
                    )
                }
            };
            let record = HandoverView {
                run: run.id,
                from: agent.to_string(),
                from_name: short_name(&from),
                to: b.clone(),
                to_name: view.name.clone(),
                until,
                since: Utc::now(),
                cost: view.cost,
            };
            let reason = format!(
                "{} carries on until {}'s limit resets ({})",
                record.to_name,
                record.from_name,
                when(until)
            );
            self.note_handover(task, &record, &reason).await?;
            return Ok(Some(Handover {
                to,
                note: note(&record.from_name, folder.as_deref()),
                reason,
            }));
        }
        Ok(None)
    }

    /// Kept, audited and told, once per backup taking over.
    async fn note_handover(
        &self,
        task: &Task,
        record: &HandoverView,
        reason: &str,
    ) -> CoreResult<()> {
        let before = self.handover_record(task.id).await?;
        let same = before
            .as_ref()
            .is_some_and(|b| b.run == record.run && b.to == record.to && b.until == record.until);
        if same {
            return Ok(());
        }
        self.db
            .settings()
            .set(&record_key(task.id), &Some(record))
            .await?;
        let details = json!({
            "limit_handover": record,
            "task_id": task.id,
        });
        let entry = AuditEntry::new(
            &Actor::System,
            Action::TaskUpdate,
            &Resource::Task {
                company: task.company,
                task: Some(task.id),
            },
            AuditOutcome::Allowed,
        )
        .with_reason(reason.to_string())
        .with_details(details.clone());
        self.security
            .audit()
            .record(entry)
            .await
            .map_err(|e| CoreError::Internal(format!("the handover could not be audited: {e}")))?;
        self.bus.publish(Event::new(
            EventKind::AgentHandover,
            reason.to_string(),
            json!({ "run_id": record.run, "task_id": task.id, "limit_handover": record }),
        ));
        Ok(())
    }

    /// The backup recorded as carrying `run` on does not do the work after
    /// all: the record goes, so the task's page no longer names it, and the
    /// end is audited and told. History is kept: the audit entry of the
    /// handover stays. What the task's record says, when there was one.
    pub(super) async fn backup_ended(
        &self,
        task: &Task,
        run: &Run,
        why: &str,
    ) -> CoreResult<Option<String>> {
        let Some(record) = self.handover_record(task.id).await? else {
            return Ok(None);
        };
        if record.run != run.id {
            return Ok(None);
        }
        self.db
            .settings()
            .set(&record_key(task.id), &None::<HandoverView>)
            .await?;
        let why = why.trim().trim_end_matches('.');
        let said = format!(
            "{} does not carry on for {}: {why}",
            record.to_name, record.from_name
        );
        let entry = AuditEntry::new(
            &Actor::System,
            Action::TaskUpdate,
            &Resource::Task {
                company: task.company,
                task: Some(task.id),
            },
            AuditOutcome::Allowed,
        )
        .with_reason(said.clone())
        .with_details(json!({
            "limit_handover_ended": record,
            "task_id": task.id,
        }));
        self.security.audit().record(entry).await.map_err(|e| {
            CoreError::Internal(format!("the end of a handover could not be audited: {e}"))
        })?;
        self.bus.publish(Event::new(
            EventKind::AgentHandover,
            said.clone(),
            json!({ "run_id": run.id, "task_id": task.id, "limit_handover_ended": record }),
        ));
        Ok(Some(said))
    }

    /// The agent app works on `task` again: the backup's turn is over.
    pub(super) async fn handed_back(&self, task: &Task, run: &Run, agent: &str) {
        let record = match self.handover_record(task.id).await {
            Ok(Some(record)) => record,
            Ok(None) => return,
            Err(e) => {
                // Unreadable, it would stay on the task's page for good.
                tracing::error!(task = %task.id, error = %e, "could not read who carried a task on; the record is cleared");
                if let Err(e) = self
                    .db
                    .settings()
                    .set(&record_key(task.id), &None::<HandoverView>)
                    .await
                {
                    tracing::error!(task = %task.id, error = %e, "could not clear an unreadable handover record");
                }
                return;
            }
        };
        if record.from != agent {
            return;
        }
        if let Err(e) = self
            .db
            .settings()
            .set(&record_key(task.id), &None::<HandoverView>)
            .await
        {
            tracing::error!(task = %task.id, error = %e, "could not record that a task went back to its agent app");
            return;
        }
        let said = format!(
            "{}'s limit has reset: it carries on with the work {} did",
            record.from_name, record.to_name
        );
        self.bus.publish(Event::new(
            EventKind::AgentHandover,
            said,
            json!({ "run_id": run.id, "task_id": task.id, "limit_handover_back": record }),
        ));
    }

    /// The model carrying `run` on holds a tool call for a person.
    pub(super) async fn holding_backup(&self, run: &Run) -> CoreResult<Option<Handover>> {
        let Some(task) = run.task_id else {
            return Ok(None);
        };
        let Some(record) = self.handover_record(task).await? else {
            return Ok(None);
        };
        let Backup::Model {
            account_id,
            model_id,
        } = &record.to
        else {
            return Ok(None);
        };
        if record.run != run.id {
            return Ok(None);
        }
        // Where its tools were confined; without it, it never goes on.
        let Some(stand_in) = &run.state.stand_in else {
            return Ok(None);
        };
        Ok(Some(Handover {
            to: HandoverTo::Model {
                policy: model_policy(*account_id, model_id),
                folder: stand_in.workspace.clone(),
            },
            note: String::new(),
            reason: run.state.status_reason.clone().unwrap_or_default(),
        }))
    }

    /// A model finished `run` for `agent`: its changes go the way an agent
    /// app's do (a pull request where the owner allowed it, else the task's
    /// folder), and the task goes to review.
    pub(super) async fn model_backup_finished(
        &self,
        task: &Task,
        run: &Run,
        agent: &str,
    ) -> CoreResult<String> {
        let place = match self.work_place(task, run).await? {
            Ok(p) => p,
            Err(_) => return Err(CoreError::Conflict("the task's folder is gone".into())),
        };
        let worktree = place.open()?;
        let changes: ChangeSet = change_set(&worktree, MAX_DIFF_BYTES).await?;
        let said = run.state.result.clone().unwrap_or_default();
        let report = ExternalRunReport {
            agent_id: agent.to_string(),
            cli_version: None,
            exit_code: Some(0),
            timed_out: false,
            turn_ended: true,
            duration: std::time::Duration::ZERO,
            events: Vec::new(),
            final_text: Some(said.clone()),
            final_is_error: false,
            usage: None,
            usage_windows: Vec::new(),
            handover: None,
            stdout_truncated: false,
            stderr_tail: String::new(),
            denials: Vec::new(),
            declined: 0,
            no_change_allowed: false,
            warnings: Vec::new(),
            fenced_summary: fence_for_model(agent, &said),
            change_set: changes,
        };
        let published = match &place.repository {
            Some(repo) => {
                let permissions = self
                    .ext_run_permissions(run, task.company, agent, &place.worktree.path)
                    .await?;
                publish::after_run(
                    self,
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
                self.record_own_results(run, &place.worktree).await;
                None
            }
        };
        Ok(place.changes_note(report.change_set.files.len(), published.as_deref()))
    }
}
