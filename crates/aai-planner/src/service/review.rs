//! Review of a drafted plan: revisions from feedback and answers, the
//! difference between revisions, approval and rejection.

use super::PlannerService;
use crate::diff::{PlanDiff, diff_plans};
use crate::error::{PlannerError, PlannerResult};
use crate::ids::PlanSessionId;
use crate::session::{
    ApprovalRecord, Decision, OwnerApproval, PlannerActor, PlanningSession, RevisionInput,
    SessionStatus, requires_owner_approval,
};
use crate::validate::validate_plan;
use crate::view::OriginScope;

fn invalid_state(action: &'static str, session: &PlanningSession) -> PlannerError {
    PlannerError::InvalidState {
        action,
        subject: format!("planning session {}", session.id),
        status: session.status.to_string(),
    }
}

impl PlannerService {
    /// Produce a new revision from owner feedback, answers to open questions
    /// and/or the reviewer's findings. Allowed while the session is
    /// `NeedsAnswers` or `AwaitingApproval`.
    ///
    /// Answers are recorded on the session first, so they survive a failed
    /// redraft and are attached to their questions in every later revision.
    pub async fn revise(
        &self,
        id: PlanSessionId,
        input: RevisionInput,
    ) -> PlannerResult<PlanningSession> {
        self.model()?;
        self.view()?;
        let session = self.store().session(id).await?;
        if !matches!(
            session.status,
            SessionStatus::NeedsAnswers | SessionStatus::AwaitingApproval
        ) {
            return Err(invalid_state("revise the plan", &session));
        }
        let latest = session.latest().ok_or_else(|| {
            PlannerError::Invalid(format!("planning session {id} has no plan to revise"))
        })?;
        if let Some(problem) = input.by.problem() {
            return Err(PlannerError::Invalid(problem.into()));
        }

        let feedback = input
            .feedback
            .as_deref()
            .map(str::trim)
            .filter(|f| !f.is_empty());
        if feedback.is_none() && input.answers.is_empty() && !input.address_critique {
            return Err(PlannerError::Invalid(
                "a revision needs feedback, answers or address_critique".into(),
            ));
        }
        if input.address_critique && latest.critique.critique().is_none() {
            return Err(PlannerError::Invalid(format!(
                "revision {} has no critique to address",
                latest.number
            )));
        }

        let mut answers = session.answers.clone();
        for a in &input.answers {
            if !latest
                .plan
                .open_questions
                .iter()
                .any(|q| q.key == a.question)
            {
                return Err(PlannerError::Invalid(format!(
                    "'{}' is not an open question of revision {}",
                    a.question, latest.number
                )));
            }
            if a.answer.trim().is_empty() {
                return Err(PlannerError::Invalid(format!(
                    "the answer to question '{}' is empty",
                    a.question
                )));
            }
            answers.insert(a.question.clone(), a.answer.trim().to_string());
        }

        let input = RevisionInput {
            feedback: feedback.map(str::to_string),
            ..input
        };
        self.store()
            .begin_draft(id, Some(&input), &answers, self.now())
            .await?;
        self.run_draft(id).await
    }

    /// What changed between two revisions of a session.
    pub async fn diff(&self, id: PlanSessionId, from: u32, to: u32) -> PlannerResult<PlanDiff> {
        let session = self.store().session(id).await?;
        let get = |n: u32| {
            session.revision(n).ok_or_else(|| PlannerError::NotFound {
                entity: "plan revision",
                id: format!("{id}#{n}"),
            })
        };
        Ok(diff_plans(&get(from)?.plan, &get(to)?.plan))
    }

    /// Approve the latest revision of a session that is `AwaitingApproval`.
    ///
    /// `policy` says whether the owner's approval is required; a plan with a
    /// `needs_human_approval` task requires it regardless. When it is
    /// required, only a [`PlannerActor::Owner`] can approve. The plan is
    /// validated again against the company as it is now, so a plan that has
    /// gone stale (its owner retired, a tool withdrawn) is not approved.
    pub async fn approve(
        &self,
        id: PlanSessionId,
        approver: PlannerActor,
        policy: OwnerApproval,
    ) -> PlannerResult<PlanningSession> {
        let session = self.store().session(id).await?;
        if session.status != SessionStatus::AwaitingApproval {
            return Err(invalid_state("approve the plan", &session));
        }
        if let Some(problem) = approver.problem() {
            return Err(PlannerError::Invalid(problem.into()));
        }
        let latest = session.latest().ok_or_else(|| {
            PlannerError::Invalid(format!("planning session {id} has no plan to approve"))
        })?;

        let owner_required = requires_owner_approval(&latest.plan, policy);
        if owner_required && !approver.is_owner() {
            let why = if latest.plan.has_human_approval_tasks() {
                "the plan contains tasks that need human approval"
            } else {
                "the approval policy requires the owner"
            };
            return Err(PlannerError::ApprovalRequired(format!(
                "{why}; {approver} cannot approve planning session {id}"
            )));
        }

        let company = self.snapshot(session.company, &session.objective).await?;
        let report = validate_plan(&latest.plan, &company, &self.config().limits);
        if !report.is_valid() {
            return Err(PlannerError::Validation(report.errors));
        }

        let approval = ApprovalRecord {
            decision: Decision::Approved,
            by: approver,
            at: self.now(),
            revision: latest.number,
            owner_approval_required: owner_required,
            reason: None,
        };
        self.store()
            .decide_session(id, SessionStatus::Approved, &approval)
            .await?;
        tracing::info!(session = %id, revision = latest.number, by = %approval.by, "plan approved");
        self.store().session(id).await
    }

    /// Reject a session. Allowed until something has been applied.
    pub async fn reject(
        &self,
        id: PlanSessionId,
        by: PlannerActor,
        reason: impl Into<String>,
    ) -> PlannerResult<PlanningSession> {
        let session = self.store().session(id).await?;
        match session.status {
            SessionStatus::NeedsAnswers
            | SessionStatus::AwaitingApproval
            | SessionStatus::Failed => {}
            SessionStatus::Approved => {
                let applied = self.store().applied_items(OriginScope::Session(id)).await?;
                if !applied.is_empty() {
                    return Err(PlannerError::InvalidState {
                        action: "reject the plan (applying has already started)",
                        subject: format!("planning session {id}"),
                        status: session.status.to_string(),
                    });
                }
            }
            _ => return Err(invalid_state("reject the plan", &session)),
        }
        if let Some(problem) = by.problem() {
            return Err(PlannerError::Invalid(problem.into()));
        }
        let reason = reason.into();
        let approval = ApprovalRecord {
            decision: Decision::Rejected,
            by,
            at: self.now(),
            revision: session.latest().map_or(0, |r| r.number),
            owner_approval_required: false,
            reason: (!reason.trim().is_empty()).then_some(reason),
        };
        self.store()
            .decide_session(id, SessionStatus::Rejected, &approval)
            .await?;
        tracing::info!(session = %id, by = %approval.by, "plan rejected");
        self.store().session(id).await
    }
}
