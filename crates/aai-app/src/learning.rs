//! Learning from reviews: what an employee was told when its work was sent
//! back, accepted with verified criteria, or went wrong becomes a
//! lesson that later runs of the same employee are given.
//!
//! Recording happens as a side effect of the review decisions (see
//! `reviews` and `work`) and never changes their outcome: a lesson that
//! cannot be recorded is logged, the decision stands. Deleting a lesson and
//! switching learning off are owner decisions, authorised and audited like
//! reviews (`employee.update` on the employee).

use crate::AppCore;
use aai_core::id::{EmployeeId, RunId, TaskId};
use aai_core::{CoreError, CoreResult};
pub use aai_memory::{Lesson, MemoryId};
use aai_runtime::Run;
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Resource};
use aai_tasks::Task;
use aai_workforce::LearningResult;
pub use aai_workforce::{ReviewOutcome, ReviewStats, StatsPeriod};
use serde_json::json;

/// Recorded tool calls from which a run has a procedure worth a skill.
const MIN_SKILL_STEPS: usize = 3;

impl AppCore {
    /// Learn from a review decision that has just been applied. Best effort:
    /// failures are logged and the decision is not affected.
    pub(crate) async fn learn_from_review(
        &self,
        by: aai_tasks::Actor,
        task: TaskId,
        outcome: ReviewOutcome,
    ) {
        match self.learning.record_review(by, task, outcome).await {
            Ok(LearningResult::Recorded { employee, .. }) => {
                tracing::info!(task = %task, employee = %employee, "lesson recorded from review");
            }
            Ok(LearningResult::Skipped { reason, .. }) => {
                tracing::debug!(task = %task, ?reason, "nothing learned from review");
            }
            Err(e) => {
                tracing::warn!(task = %task, error = %e, "could not record a lesson from the review");
            }
        }
        self.remeasure_lessons(task).await;
    }

    /// Work on `task` can now show whether the lessons it was given helped.
    /// Best effort, like learning itself.
    pub(crate) async fn remeasure_lessons(&self, task: TaskId) {
        if let Err(e) = self.learning.remeasure(task).await {
            tracing::warn!(task = %task, error = %e, "could not measure the lessons this work was given");
        }
    }

    /// The employee's lessons, strongest first, with where each came from.
    pub async fn employee_lessons(&self, employee: EmployeeId) -> CoreResult<Vec<Lesson>> {
        self.org.get_employee(employee).await?;
        self.learning.lessons(employee).await
    }

    /// First-pass acceptance and send-backs, overall and per week, from the
    /// recorded task history. `first_pass_rate` is `None` until a review exists.
    pub async fn employee_review_stats(&self, employee: EmployeeId) -> CoreResult<ReviewStats> {
        self.org.get_employee(employee).await?;
        self.learning
            .review_stats(employee, StatsPeriod::Week)
            .await
    }

    /// Delete one of the employee's lessons. Human only, authorised and audited.
    pub async fn lesson_delete(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        lesson: MemoryId,
    ) -> CoreResult<()> {
        let resource = self.learning_employee_resource(employee).await?;
        self.security
            .require_and_record(
                actor,
                Action::EmployeeUpdate,
                &resource,
                json!({ "lesson": "delete", "lesson_id": lesson.to_string() }),
            )
            .await?;
        let outcome = match self
            .learning
            .delete_lesson(aai_tasks::Actor::Owner, employee, lesson)
            .await
        {
            Ok(true) => Ok(()),
            Ok(false) => Err(CoreError::NotFound {
                entity: "lesson",
                id: lesson.to_string(),
            }),
            Err(e) => Err(e),
        };
        self.audit_learning_failure(actor, &resource, "delete", &outcome)
            .await;
        outcome
    }

    /// Switch learning on or off for an employee. Off: nothing new is learned
    /// and no lessons are given to its runs; existing lessons are kept.
    /// Human only, authorised and audited.
    pub async fn learning_set_enabled(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        enabled: bool,
    ) -> CoreResult<()> {
        let resource = self.learning_employee_resource(employee).await?;
        self.security
            .require_and_record(
                actor,
                Action::EmployeeUpdate,
                &resource,
                json!({ "learning": if enabled { "on" } else { "off" } }),
            )
            .await?;
        let outcome = self
            .learning
            .set_learning_enabled(aai_tasks::Actor::Owner, employee, enabled)
            .await;
        self.audit_learning_failure(actor, &resource, "set_enabled", &outcome)
            .await;
        outcome
    }

    async fn learning_employee_resource(&self, employee: EmployeeId) -> CoreResult<Resource> {
        let e = self.org.get_employee(employee).await?;
        Ok(Resource::Employee {
            company: e.company_id,
            employee: Some(employee),
        })
    }

    /// An authorised change that did not go through is recorded as `failed`.
    async fn audit_learning_failure(
        &self,
        actor: &Actor,
        resource: &Resource,
        change: &str,
        outcome: &CoreResult<()>,
    ) {
        let Err(e) = outcome else { return };
        let entry = AuditEntry::new(
            actor,
            Action::EmployeeUpdate,
            resource,
            AuditOutcome::Failed,
        )
        .with_reason(e.to_string())
        .with_details(json!({ "learning": change }));
        if let Err(audit) = self.security.audit().record(entry).await {
            tracing::error!(error = %audit, change, "could not record that a learning change was not applied");
        }
    }

    /// "Save this run as a skill": draft a skill proposal from what the run
    /// recorded. Human only; the draft waits in the proposals inbox and
    /// installs nothing until the owner approves it.
    ///
    /// Everything comes from recorded data: the steps are the run's tool
    /// audit entries, the evidence is the task's passed evidence and test
    /// results, and the permission ceiling is the set of tools the registry
    /// actually let this run use (never what the model asked for).
    pub async fn skill_save_run(
        &self,
        actor: &Actor,
        run: RunId,
        suggested_name: &str,
    ) -> CoreResult<aai_skills::ProposeResult> {
        if !actor.is_human() {
            return Err(CoreError::PermissionDenied(
                "saving a run as a skill is done by a signed-in person".into(),
            ));
        }
        let record = self.engine.store().get(run).await?;
        if record.status != aai_runtime::AgentStatus::Completed {
            return Err(CoreError::Conflict(
                "only a run that finished successfully can be saved as a skill".into(),
            ));
        }
        let task_id = record.task_id.ok_or_else(|| {
            CoreError::Invalid(
                "this run did no task, so there is no reviewed work to learn from".into(),
            )
        })?;
        let task = self.tasks.get_task(task_id).await?;
        self.security
            .require_and_record(
                actor,
                Action::TaskUpdate,
                &Resource::Task {
                    company: task.company,
                    task: Some(task.id),
                },
                json!({ "skill": "save_run", "run_id": run.to_string() }),
            )
            .await?;
        let source = self
            .proposal_source(&task, &record, format!("run:{run}"), suggested_name)
            .await?;
        Ok(self.skills.save_run_as_skill(actor, source).await?)
    }

    /// Work on `task` is finished: if the company has now done the same work
    /// several times, draft a skill from this run. The draft waits in the
    /// proposals inbox and nobody can use it until the owner approves it.
    /// Best effort, like learning itself.
    pub(crate) async fn offer_repeated_work(&self, task: &Task, run: &Run) {
        if run.status != aai_runtime::AgentStatus::Completed {
            return;
        }
        if let Err(e) = self.draft_repeated_work(task, run).await {
            tracing::warn!(task = %task.id, error = %e, "could not draft a skill from repeated work");
        }
    }

    async fn draft_repeated_work(&self, task: &Task, run: &Run) -> CoreResult<()> {
        let source = self
            .proposal_source(task, run, "repeated_work".into(), "")
            .await?;
        // A run that did next to nothing with tools has no procedure to keep.
        if source.steps.len() < MIN_SKILL_STEPS {
            return Ok(());
        }
        let Some(repeat) = self.learning.notice_repeat(task).await? else {
            return Ok(());
        };
        let drafted = self
            .skills
            .propose_from_repeated_work(&Actor::System, source)
            .await;
        match drafted {
            Ok(p) => {
                self.learning
                    .repeat_drafted(&repeat, &p.proposal.id)
                    .await?;
                tracing::info!(task = %task.id, times = repeat.times, skill = %p.proposal.skill_name, "repeated work was drafted as a skill");
                Ok(())
            }
            Err(e) => {
                self.learning.drop_repeat(&repeat).await?;
                Err(e.into())
            }
        }
    }

    /// What a run recorded, as the source of a skill proposal.
    async fn proposal_source(
        &self,
        task: &Task,
        record: &Run,
        source_ref: String,
        suggested_name: &str,
    ) -> CoreResult<aai_skills::ProposalSource> {
        let calls = self.tools.audit().for_run(record.id).await?;
        let mut permissions = aai_skills::Permissions::none();
        let mut steps = Vec::with_capacity(calls.len());
        for c in &calls {
            let ran = matches!(
                c.decision,
                aai_tools::AuditDecision::Allowed | aai_tools::AuditDecision::Approved
            );
            if ran {
                permissions.tools.insert(c.tool.clone());
            }
            steps.push(aai_skills::ProposalStep {
                action: c.summary.clone(),
                tool: Some(c.tool.clone()),
                outcome: Some(c.outcome.as_str().to_string()),
            });
        }
        let result = task.result.clone().unwrap_or_default();
        let mut evidence: Vec<String> = result
            .evidence
            .iter()
            .filter(|e| e.passed)
            .map(|e| e.description.clone())
            .collect();
        if let Some(t) = &result.test_results {
            evidence.push(format!(
                "tests: {} passed, {} failed, {} skipped",
                t.passed, t.failed, t.skipped
            ));
        }
        let summary = if result.summary.trim().is_empty() {
            record.state.result.clone().unwrap_or_default()
        } else {
            result.summary.clone()
        };
        let name = suggested_name.trim();
        Ok(aai_skills::ProposalSource {
            company_id: task.company.to_string(),
            employee_id: record.employee_id.to_string(),
            task_id: task.id.to_string(),
            source_ref,
            task_title: task.title.clone(),
            summary,
            steps,
            evidence,
            permissions,
            requirements: aai_skills::Requirements::default(),
            suggested_name: (!name.is_empty()).then(|| name.to_string()),
        })
    }
}
