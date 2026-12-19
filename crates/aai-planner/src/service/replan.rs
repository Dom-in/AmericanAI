//! Re-planning a blocked or failed task: propose, approve, apply as a delta.

use super::PlannerService;
use super::apply::{Applier, task_draft};
use super::draft::{Contract, LoopOutcome, Prompt, event_payload, system_prompt};
use crate::context::replan_context;
use crate::error::{PlannerError, PlannerResult};
use crate::graph::Graph;
use crate::ids::ReplanId;
use crate::prompts::REPLAN_SYSTEM;
use crate::replan::{
    Replan, ReplanApplyReport, ReplanChange, ReplanRecord, ReplanRequest, ReplanStatus,
    resolve_replan, validate_replan,
};
use crate::schema::{REPLAN_TOOL, replan_schema};
use crate::session::{ApprovalRecord, Decision, OwnerApproval, PlannerActor};
use crate::view::{ItemKind, OriginScope, PlanSink};
use aai_core::EventKind;
use aai_core::id::TaskId;
use serde_json::json;
use std::collections::{BTreeMap, HashMap};

fn invalid_state(action: &'static str, record: &ReplanRecord) -> PlannerError {
    PlannerError::InvalidState {
        action,
        subject: format!("replan {}", record.id),
        status: record.status.to_string(),
    }
}

impl PlannerService {
    pub async fn replan(&self, id: ReplanId) -> PlannerResult<ReplanRecord> {
        self.store().replan(id).await
    }

    /// Every re-planning attempt for a task, oldest first.
    pub async fn replans_for(&self, task: TaskId) -> PlannerResult<Vec<ReplanRecord>> {
        self.store().replans_for(task).await
    }

    /// Ask the model for one change that gets a blocked or failed task moving.
    ///
    /// Bounded in two ways so re-planning cannot loop: at most
    /// `max_replans_per_task` proposals are ever made for one task
    /// ([`PlannerError::ReplanLimit`] after that), and a proposal identical to
    /// an earlier one for the task is rejected like any other invalid output.
    ///
    /// Returns the record as `Proposed`, or as `Failed` when the model
    /// produced no valid proposal within the configured attempts.
    pub async fn propose_replan(&self, request: ReplanRequest) -> PlannerResult<ReplanRecord> {
        let model = self.model()?.clone();
        self.view()?;
        if let Some(problem) = request.requested_by.problem() {
            return Err(PlannerError::Invalid(problem.into()));
        }
        if request.failure.message.trim().is_empty() {
            return Err(PlannerError::Invalid(
                "the failure message is empty; say why the task is blocked or failed".into(),
            ));
        }

        let cfg = self.config();
        let earlier: Vec<ReplanRecord> = self
            .store()
            .replans_for(request.task.id)
            .await?
            .into_iter()
            .filter(|r| r.proposal.is_some())
            .collect();
        let count = u32::try_from(earlier.len()).unwrap_or(u32::MAX);
        if count >= cfg.max_replans_per_task {
            return Err(PlannerError::ReplanLimit {
                task: request.task.id.to_string(),
                count,
                limit: cfg.max_replans_per_task,
            });
        }
        let previous: Vec<Replan> = earlier.into_iter().filter_map(|r| r.proposal).collect();
        let fingerprints: Vec<String> = previous.iter().map(Replan::fingerprint).collect();

        let company = self.snapshot(request.company, &request.task.title).await?;
        let built = replan_context(&request, &company, &previous, cfg.context_budget_tokens);

        let outcome = self
            .structured_loop(
                model.as_ref(),
                Prompt {
                    system: system_prompt(REPLAN_SYSTEM),
                    user: built.text,
                    // The replan context is all pinned (task, failure, history).
                    repair_user: None,
                },
                Contract {
                    tool: REPLAN_TOOL,
                    description: "Submit the one proposed change.",
                    schema: replan_schema(),
                    max_tokens: cfg.max_tokens(cfg.output_caps.replan),
                },
                |value| {
                    let mut replan: Replan = serde_json::from_value(value)
                        .map_err(|e| vec![format!("the output does not match the schema: {e}")])?;
                    resolve_replan(&mut replan, &request, &company);
                    let report =
                        validate_replan(&replan, &request, &company, &cfg.limits, &fingerprints);
                    if report.is_valid() {
                        Ok((replan, report.warnings))
                    } else {
                        Err(report.render_errors())
                    }
                },
            )
            .await?;

        let id = ReplanId::new();
        let now = self.now();
        match outcome {
            LoopOutcome::Accepted(a) => {
                self.store()
                    .insert_replan(
                        id,
                        &request,
                        ReplanStatus::Proposed,
                        Some(&a.value),
                        &a.warnings,
                        a.model.as_deref(),
                        a.attempts,
                        None,
                        now,
                    )
                    .await?;
                tracing::info!(replan = %id, task = %request.task.id, action = a.value.change.action(), "replan proposed");
            }
            LoopOutcome::GaveUp {
                reason,
                attempts,
                model,
            } => {
                self.store()
                    .insert_replan(
                        id,
                        &request,
                        ReplanStatus::Failed,
                        None,
                        &[],
                        model.as_deref(),
                        attempts,
                        Some(&reason),
                        now,
                    )
                    .await?;
                tracing::warn!(replan = %id, task = %request.task.id, "re-planning failed: no valid proposal");
            }
        }
        self.store().replan(id).await
    }

    /// Approve a `Proposed` replan. Same rule as for plans: when the policy
    /// requires the owner, or a new task needs human approval, only the
    /// owner can approve.
    pub async fn approve_replan(
        &self,
        id: ReplanId,
        approver: PlannerActor,
        policy: OwnerApproval,
    ) -> PlannerResult<ReplanRecord> {
        let record = self.store().replan(id).await?;
        if record.status != ReplanStatus::Proposed {
            return Err(invalid_state("approve the replan", &record));
        }
        if let Some(problem) = approver.problem() {
            return Err(PlannerError::Invalid(problem.into()));
        }
        let proposal = record.proposal.as_ref().ok_or_else(|| {
            PlannerError::ApplyInconsistent(format!("replan {id} is proposed but has no proposal"))
        })?;
        let owner_required = proposal.requires_owner_approval(policy);
        if owner_required && !approver.is_owner() {
            return Err(PlannerError::ApprovalRequired(format!(
                "the owner must approve replan {id}; {approver} cannot"
            )));
        }
        let approval = ApprovalRecord {
            decision: Decision::Approved,
            by: approver,
            at: self.now(),
            revision: 0,
            owner_approval_required: owner_required,
            reason: None,
        };
        self.store()
            .set_replan_status(id, ReplanStatus::Approved, Some(&approval), approval.at)
            .await?;
        self.store().replan(id).await
    }

    /// Reject a replan that has not been applied.
    pub async fn reject_replan(
        &self,
        id: ReplanId,
        by: PlannerActor,
        reason: impl Into<String>,
    ) -> PlannerResult<ReplanRecord> {
        let record = self.store().replan(id).await?;
        match record.status {
            ReplanStatus::Proposed => {}
            ReplanStatus::Approved => {
                if !self
                    .store()
                    .applied_items(OriginScope::Replan(id))
                    .await?
                    .is_empty()
                {
                    return Err(invalid_state(
                        "reject the replan (applying has already started)",
                        &record,
                    ));
                }
            }
            _ => return Err(invalid_state("reject the replan", &record)),
        }
        if let Some(problem) = by.problem() {
            return Err(PlannerError::Invalid(problem.into()));
        }
        let reason = reason.into();
        let approval = ApprovalRecord {
            decision: Decision::Rejected,
            by,
            at: self.now(),
            revision: 0,
            owner_approval_required: false,
            reason: (!reason.trim().is_empty()).then_some(reason),
        };
        self.store()
            .set_replan_status(id, ReplanStatus::Rejected, Some(&approval), approval.at)
            .await?;
        self.store().replan(id).await
    }

    /// Apply an `Approved` replan through the sink as a delta to the existing
    /// work. Resumable like [`PlannerService::apply`]: created tasks are
    /// recorded as they are made and finished steps are not repeated.
    pub async fn apply_replan(&self, id: ReplanId) -> PlannerResult<ReplanApplyReport> {
        let _guard = self.apply_guard().await;
        let record = self.store().replan(id).await?;
        let scope = OriginScope::Replan(id);
        let proposal = record.proposal.as_ref();
        let action = proposal.map_or("", |p| p.change.action()).to_string();
        match record.status {
            ReplanStatus::Applied => {
                let applier = Applier::load(self, scope).await?;
                return Ok(ReplanApplyReport {
                    replan: id,
                    task: record.task,
                    action,
                    created: created_tasks(&applier)?,
                    already_applied: true,
                });
            }
            ReplanStatus::Approved => {}
            ReplanStatus::Proposed => {
                return Err(PlannerError::ApprovalRequired(format!(
                    "replan {id} is proposed; nothing is applied before it is approved"
                )));
            }
            ReplanStatus::Rejected | ReplanStatus::Failed => {
                return Err(invalid_state("apply the replan", &record));
            }
        }
        let proposal = proposal.ok_or_else(|| {
            PlannerError::ApplyInconsistent(format!("replan {id} is approved but has no proposal"))
        })?;
        let sink = self.sink()?.clone();
        let sink: &dyn PlanSink = sink.as_ref();
        let task = &record.request.task;
        let mut applier = Applier::load(self, scope).await?;

        match &proposal.change {
            ReplanChange::Split { subtasks } => {
                // Subtasks without a sibling prerequisite inherit what the original waited for.
                let ids = self
                    .create_new_tasks(&mut applier, sink, &record, subtasks, true)
                    .await?;
                let replacements: Vec<TaskId> = subtasks
                    .iter()
                    .filter_map(|t| ids.get(t.key.as_str()).copied())
                    .collect();
                applier
                    .step("supersede", || async {
                        sink.supersede_task(task.id, &replacements).await
                    })
                    .await?;
            }
            ReplanChange::AddPrerequisite { prerequisites } => {
                let ids = self
                    .create_new_tasks(&mut applier, sink, &record, prerequisites, false)
                    .await?;
                for t in prerequisites {
                    if let Some(new_id) = ids.get(t.key.as_str()).copied() {
                        applier
                            .step(&format!("depend:{}", t.key), || async {
                                sink.add_dependency(task.id, new_id).await
                            })
                            .await?;
                    }
                }
                applier
                    .step("requeue", || async {
                        sink.requeue_task(task.id, &proposal.rationale).await
                    })
                    .await?;
            }
            ReplanChange::Reorder {
                add_dependencies,
                remove_dependencies,
            } => {
                for dep in add_dependencies {
                    applier
                        .step(&format!("depend:{dep}"), || async {
                            sink.add_dependency(task.id, *dep).await
                        })
                        .await?;
                }
                for dep in remove_dependencies {
                    applier
                        .step(&format!("undepend:{dep}"), || async {
                            sink.remove_dependency(task.id, *dep).await
                        })
                        .await?;
                }
                applier
                    .step("requeue", || async {
                        sink.requeue_task(task.id, &proposal.rationale).await
                    })
                    .await?;
            }
            ReplanChange::Reassign { owner } => {
                let employee = owner.employee_id.ok_or_else(|| {
                    PlannerError::ApplyInconsistent(format!(
                        "replan {id} reassigns the task but names nobody"
                    ))
                })?;
                applier
                    .step("assign", || async {
                        sink.assign_task(task.id, employee).await
                    })
                    .await?;
                applier
                    .step("requeue", || async {
                        sink.requeue_task(task.id, &proposal.rationale).await
                    })
                    .await?;
            }
            ReplanChange::Escalate { question, options } => {
                applier
                    .step("escalate", || async {
                        sink.escalate_to_owner(task.id, question, options).await
                    })
                    .await?;
            }
        }

        self.store()
            .set_replan_status(id, ReplanStatus::Applied, None, self.now())
            .await?;
        tracing::info!(replan = %id, task = %task.id, action = %action, "replan applied");
        let created = created_tasks(&applier)?;
        self.publish(
            EventKind::TaskUpdated,
            format!("Task \"{}\" re-planned: {action}", task.title.trim()),
            event_payload(
                "replan_applied",
                json!({
                    "replan_id": id,
                    "company_id": record.company,
                    "task_id": task.id,
                    "project_id": task.project,
                    "change": action,
                    "created_task_ids": created.values().collect::<Vec<_>>(),
                }),
            ),
        );
        Ok(ReplanApplyReport {
            replan: id,
            task: task.id,
            action,
            created,
            already_applied: false,
        })
    }

    /// Create a replan's new tasks, prerequisites first. Dependencies name
    /// either another new task (by key) or an existing task (by id).
    async fn create_new_tasks<'p>(
        &self,
        applier: &mut Applier<'_>,
        sink: &dyn PlanSink,
        record: &ReplanRecord,
        tasks: &'p [crate::plan::PlanTask],
        inherit_dependencies: bool,
    ) -> PlannerResult<HashMap<&'p str, TaskId>> {
        let original = &record.request.task;
        let mut graph = Graph::new();
        for t in tasks {
            graph.add(t.key.as_str(), t.depends_on.iter().map(String::as_str));
        }
        let order = graph.topological().ok_or_else(|| {
            PlannerError::ApplyInconsistent(format!(
                "the new tasks of replan {} have a dependency cycle",
                record.id
            ))
        })?;
        let mut ids: HashMap<&'p str, TaskId> = HashMap::new();
        for key in order {
            let Some(t) = tasks.iter().find(|t| t.key == key) else {
                continue;
            };
            let mut dependencies: Vec<TaskId> = Vec::new();
            for d in &t.depends_on {
                let dep = match ids.get(d.as_str()) {
                    Some(id) => *id,
                    None => d.parse::<TaskId>().map_err(|_| {
                        PlannerError::ApplyInconsistent(format!(
                            "new task '{key}' depends on '{d}', which is neither a new task nor an existing task id"
                        ))
                    })?,
                };
                if !dependencies.contains(&dep) {
                    dependencies.push(dep);
                }
            }
            if inherit_dependencies {
                for dep in &original.depends_on {
                    if !dependencies.contains(dep) {
                        dependencies.push(*dep);
                    }
                }
            }
            let draft = task_draft(
                applier.origin(ItemKind::Task, key),
                record.company,
                original.project,
                original.milestone.clone(),
                t,
                dependencies,
            );
            let created = applier.ensure_task(sink, &draft).await?;
            ids.insert(t.key.as_str(), created);
        }
        Ok(ids)
    }
}

fn created_tasks(applier: &Applier<'_>) -> PlannerResult<BTreeMap<String, TaskId>> {
    let mut out = BTreeMap::new();
    for (key, id) in applier.items(ItemKind::Task) {
        let parsed = id.parse::<TaskId>().map_err(|e| {
            PlannerError::ApplyInconsistent(format!("recorded task id {id:?} is not valid: {e}"))
        })?;
        out.insert(key, parsed);
    }
    Ok(out)
}
