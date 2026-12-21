//! Turning a held tool call into a grant from the Reviews card, and the run
//! context the grant check needs (see `crates/aai-security/src/grants/WIRING.md`).
//!
//! * [`TaskRunContext`]: each run's attendance and delegation chain, read
//!   from the task records when the run is prepared, never from model text.
//! * [`AppCore::grant_options`]: what the card may offer for a held call, with
//!   the gatekeeper's note on why no grant covered it.
//! * [`AppCore::grant_allow_for_run`] / [`AppCore::grant_allow_for_day`] /
//!   [`AppCore::grant_create_standing`]:
//!   approve and run the held call once, then create a grant scoped to exactly
//!   that call (tool, arguments, working folder, employee; a standing grant
//!   expires). The security crate refuses anyone but a verified person with
//!   enough authority, and audits every grant it makes.

use crate::AppCore;
use crate::work::ApprovalOutcome;
use aai_core::id::{EmployeeId, TaskId};
use aai_core::{CoreError, CoreResult, Event, EventKind, RiskLevel};
use aai_runtime::Run;
use aai_security::grants::{ActionKind, ArgScope, CallScope, Grant, GrantProposal};
use aai_security::{Actor, ApprovalDecision};
use aai_storage::sqlx::{self, Row};
use aai_tasks::TaskService;
use aai_tools::{ApprovalId, ApprovalRequest, Attendance, GrantAction};
use aai_workforce::{AutomationOrigin, RunContextSource, RunGrantContext};
use async_trait::async_trait;
use serde::Serialize;
use serde_json::json;
use std::collections::HashSet;

/// Work an automation started: nobody can approve (no remote approval channel
/// is connected in this version).
pub(crate) fn automation_work(delegated_by: Vec<EmployeeId>) -> RunGrantContext {
    RunGrantContext {
        attendance: Attendance::Unattended {
            approver_reachable: false,
        },
        delegated_by,
        origin_known: true,
    }
}

/// Attendance and delegation chain of runs, from the task records.
#[derive(Clone)]
pub struct TaskRunContext {
    tasks: TaskService,
}

impl TaskRunContext {
    pub fn new(tasks: TaskService) -> Self {
        Self { tasks }
    }

    /// Where `task` comes from: whether an automation created it or any task
    /// it is part of, and who delegated it (the assignees of those tasks,
    /// nearest first, without `me` and without repeats). An error when the
    /// way up could not be read to its end.
    async fn origin(
        &self,
        task: TaskId,
        me: EmployeeId,
    ) -> Result<(bool, Vec<EmployeeId>), String> {
        let mut automated = false;
        let mut chain = Vec::new();
        let mut seen = HashSet::new();
        let mut next = Some(task);
        while let Some(id) = next {
            if !seen.insert(id) {
                return Err(format!("task {id} is recorded as part of itself"));
            }
            let t = self.tasks.get_task(id).await.map_err(|e| e.to_string())?;
            automated |= !AutomationOrigin::find_all(&t.description).is_empty();
            if id != task
                && let Some(a) = t.assignee
                && a != me
                && !chain.contains(&a)
            {
                chain.push(a);
            }
            next = t.parent;
        }
        Ok((automated, chain))
    }
}

#[async_trait]
impl RunContextSource for TaskRunContext {
    /// Work on a task an automation created, or on a part of one, is
    /// unattended ([`automation_work`]): a call that needs a person is refused
    /// with a reason instead of waiting.
    /// Everything else is started or followed by the owner in the app, where
    /// held calls wait on the Reviews screen.
    async fn context(&self, run: &Run) -> Result<RunGrantContext, String> {
        let Some(task_id) = run.task_id else {
            return Ok(RunGrantContext::default());
        };
        let (automated, delegated_by) = self.origin(task_id, run.employee_id).await?;
        if automated {
            return Ok(automation_work(delegated_by));
        }
        Ok(RunGrantContext {
            attendance: Attendance::Attended,
            delegated_by,
            origin_known: true,
        })
    }
}

fn action_kind(a: GrantAction) -> ActionKind {
    match a {
        GrantAction::Read => ActionKind::Read,
        GrantAction::Write => ActionKind::Write,
        GrantAction::Delete => ActionKind::Delete,
        GrantAction::Execute => ActionKind::Execute,
        GrantAction::Network => ActionKind::Network,
        GrantAction::Install => ActionKind::Install,
        GrantAction::Publish => ActionKind::Publish,
    }
}

/// What the Reviews card may offer for one held call.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GrantOptions {
    /// Why no grant covered the call (from the gatekeeper), if recorded.
    pub grant_note: Option<String>,
    pub action: ActionKind,
    /// "Allow for this run" is possible.
    pub can_allow_for_run: bool,
    /// "Allow for 24 hours" is possible. It outlasts the run, so a company
    /// that forbids standing grants forbids it too.
    pub can_allow_for_day: bool,
    /// "Always allow" is possible.
    pub can_always_allow: bool,
    /// Why an option is not offered, for the card.
    pub not_offered: Option<String>,
    /// A suggested standing grant after repeated identical approvals.
    pub suggestion: Option<GrantProposal>,
}

/// The result of allowing a held call together with a grant.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GrantDecision {
    pub outcome: ApprovalOutcome,
    pub grant: Option<Grant>,
    /// Approved and run once, but the grant could not be created.
    pub grant_error: Option<String>,
}

impl AppCore {
    /// The grant question for a held call, built from the stored request.
    async fn held_call_scope(&self, id: ApprovalId) -> CoreResult<(ApprovalRequest, CallScope)> {
        let request = self
            .tools
            .approvals()
            .get(id)
            .await?
            .ok_or_else(|| CoreError::NotFound {
                entity: "approval request",
                id: id.to_string(),
            })?;
        let company = request.company_id.ok_or_else(|| {
            CoreError::Conflict(
                "this request was not made inside a company; grants do not apply".into(),
            )
        })?;
        let tool = self.tools.get(&request.tool).ok_or_else(|| {
            CoreError::Conflict(format!(
                "the tool `{}` is no longer available",
                request.tool
            ))
        })?;
        let scope = CallScope {
            company,
            employee: request.employee_id,
            tool: request.tool.clone(),
            action: action_kind(GrantAction::for_tool(tool.descriptor())),
            risk: request.risk,
            arguments: request.arguments.clone(),
            working_folder: request.workspace_root.clone(),
            summary: request.summary.clone(),
        };
        Ok((request, scope))
    }

    /// What the card for held call `id` may offer, and why not.
    pub async fn grant_options(&self, id: ApprovalId) -> CoreResult<GrantOptions> {
        let grant_note = self.grant_note(id).await?;
        let (_, scope) = self.held_call_scope(id).await?;
        let once_only = scope.action.one_time_only() || scope.risk == RiskLevel::Critical;
        let forbids = self.grants.forbids_standing(scope.company).await?;
        let not_offered = if once_only {
            Some(format!(
                "{} actions at {:?} risk need a person every time; no grant can cover them",
                scope.action.as_str(),
                scope.risk
            ))
        } else if forbids {
            Some("this company does not allow standing grants".into())
        } else {
            None
        };
        let suggestion = if once_only || forbids {
            None
        } else {
            self.grants.suggestion_for(&scope).await?
        };
        Ok(GrantOptions {
            grant_note,
            action: scope.action,
            can_allow_for_run: !once_only,
            can_allow_for_day: !once_only && !forbids,
            can_always_allow: !once_only && !forbids,
            not_offered,
            suggestion,
        })
    }

    /// The gatekeeper's note for held call `id`, from its `AgentBlocked` event.
    async fn grant_note(&self, id: ApprovalId) -> CoreResult<Option<String>> {
        let kind = serde_json::to_value(EventKind::AgentBlocked)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        let row = sqlx::query(
            "SELECT json_extract(payload, '$.grant_note') AS note FROM events
             WHERE kind = ? AND json_valid(payload) AND json_extract(payload, '$.approval_id') = ?
             ORDER BY at DESC LIMIT 1",
        )
        .bind(kind)
        .bind(id.to_string())
        .fetch_optional(self.db.pool())
        .await
        .map_err(|e| {
            CoreError::Internal(format!("could not read the approval's grant note: {e}"))
        })?;
        Ok(row.and_then(|r| r.try_get::<Option<String>, _>("note").ok().flatten()))
    }

    /// "Allow for this run": approve and run the held call once, then let the
    /// same run repeat exactly this call without asking until it ends.
    pub async fn grant_allow_for_run(
        &self,
        actor: &Actor,
        id: ApprovalId,
        note: Option<String>,
    ) -> CoreResult<GrantDecision> {
        let (request, scope) = self.held_call_scope(id).await?;
        let outcome = self.approve_tool_call(actor, id, note.clone()).await?;
        let reason = note.unwrap_or_else(|| "Allowed for this run from the Reviews card".into());
        let made = self
            .grants
            .allow_for_run(actor, &scope, request.run_id, ArgScope::Exact, &reason)
            .await;
        Ok(self.grant_decision(outcome, made))
    }

    /// "Allow for 24 hours": approve and run the held call once, then allow
    /// exactly this call again without asking until the grant's end time.
    pub async fn grant_allow_for_day(
        &self,
        actor: &Actor,
        id: ApprovalId,
        note: Option<String>,
    ) -> CoreResult<GrantDecision> {
        let (_, scope) = self.held_call_scope(id).await?;
        if self.grants.forbids_standing(scope.company).await? {
            return Err(CoreError::Conflict(
                "this company does not allow permissions that outlast the work".into(),
            ));
        }
        let outcome = self.approve_tool_call(actor, id, note.clone()).await?;
        let reason = note.unwrap_or_else(|| "Allowed for 24 hours from the Reviews card".into());
        let made = self
            .grants
            .allow_for_day(actor, &scope, ArgScope::Exact, &reason)
            .await;
        Ok(self.grant_decision(outcome, made))
    }

    /// "Always allow": approve and run the held call once, then create a
    /// standing grant for exactly this call (`days` defaults to 30, at most 90).
    pub async fn grant_create_standing(
        &self,
        actor: &Actor,
        id: ApprovalId,
        days: Option<u32>,
        note: Option<String>,
    ) -> CoreResult<GrantDecision> {
        let (_, scope) = self.held_call_scope(id).await?;
        if self.grants.forbids_standing(scope.company).await? {
            return Err(CoreError::Conflict(
                "this company does not allow standing grants".into(),
            ));
        }
        let outcome = self.approve_tool_call(actor, id, note.clone()).await?;
        let reason = note.unwrap_or_else(|| "Always allowed from the Reviews card".into());
        let made = self
            .grants
            .create_standing(actor, &scope, ArgScope::Exact, days, &reason)
            .await;
        Ok(self.grant_decision(outcome, made))
    }

    fn grant_decision(
        &self,
        outcome: ApprovalOutcome,
        made: aai_security::SecurityResult<Grant>,
    ) -> GrantDecision {
        match made {
            Ok(grant) => {
                self.bus.publish(Event::new(
                    EventKind::GrantCreated,
                    format!("An approval grant was created for `{}`", grant.tool),
                    json!({
                        "grant_id": grant.id.to_string(), "company_id": grant.company,
                        "employee_id": grant.employee, "run_id": grant.run, "kind": grant.kind,
                        "approval_id": outcome.request.id,
                    }),
                ));
                GrantDecision {
                    outcome,
                    grant: Some(grant),
                    grant_error: None,
                }
            }
            Err(e) => {
                tracing::warn!(approval = %outcome.request.id, error = %e, "approved, but the grant was not created");
                GrantDecision {
                    outcome,
                    grant: None,
                    grant_error: Some(e.to_string()),
                }
            }
        }
    }

    /// Count an "Allow once" towards a standing-grant suggestion. Best effort:
    /// the approval stands either way.
    pub(crate) async fn note_one_time_approval(&self, decision: &ApprovalDecision, id: ApprovalId) {
        let scope = match self.held_call_scope(id).await {
            Ok((_, s)) => s,
            Err(e) => {
                tracing::debug!(approval = %id, error = %e, "not counted towards a grant suggestion");
                return;
            }
        };
        if let Err(e) = self.grants.record_one_time_approval(decision, &scope).await {
            tracing::warn!(approval = %id, error = %e, "could not count an approval towards a grant suggestion");
        }
    }
}
