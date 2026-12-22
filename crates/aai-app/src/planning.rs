//! CEO planning: the owner states an objective for a company, the company's
//! CEO drafts a plan through the model router, the owner reviews it (asks for
//! changes, answers its questions) and approves or rejects it. Approving
//! creates the project, milestones and tasks; nothing exists before that.
//!
//! Every step the owner takes is a human decision: `actor` comes from the
//! signed-in session in the desktop command layer, the security service
//! authorises it (`task.create` in the company) and records it in the audit
//! trail. Drafting and redrafting call a model, so they are refused while the
//! emergency stop is engaged.

use crate::AppCore;
use crate::planner_adapters::CeoModel;
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult, Refusal, RefusalCode};
use aai_org::RoleKind;
use aai_planner::{
    Answer, ApplyReport, NewSession, OwnerApproval, PlanSessionId, PlannerActor, PlannerService,
    PlanningSession, RevisionInput, SessionStatus,
};
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Resource};
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::Arc;

/// What approving a plan did: the decided session and what was created.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlanApproval {
    pub session: PlanningSession,
    pub report: ApplyReport,
}

/// Work in a company, as the security service sees a plan.
/// Plans are drafted by the company's boss, and there is none.
pub(crate) fn no_boss(company: CompanyId) -> CoreError {
    Refusal::new(
        RefusalCode::NoBoss,
        "the company has no CEO to draft a plan; hire or reinstate one first",
    )
    .about("company", company)
    .into()
}

fn planning_resource(company: CompanyId) -> Resource {
    Resource::Task {
        company,
        task: None,
    }
}

impl AppCore {
    /// A company's planning sessions, newest first.
    pub async fn planning_sessions(&self, company: CompanyId) -> CoreResult<Vec<PlanningSession>> {
        self.org.get_company(company).await?;
        Ok(self.planner.sessions(company).await?)
    }

    pub async fn planning_session(&self, id: PlanSessionId) -> CoreResult<PlanningSession> {
        Ok(self.planner.session(id).await?)
    }

    /// Ask the company's CEO to draft a plan for `objective`. Returns once the
    /// first revision is drafted (or the session has failed, with its reason).
    pub async fn plan_start(
        &self,
        actor: &Actor,
        company: CompanyId,
        objective: &str,
    ) -> CoreResult<PlanningSession> {
        self.plan_start_with(actor, company, objective, Vec::new())
            .await
    }

    /// [`AppCore::plan_start`] with extra documents for the CEO. They are
    /// untrusted data in the prompt, like everything else the planner sees.
    pub(crate) async fn plan_start_with(
        &self,
        actor: &Actor,
        company: CompanyId,
        objective: &str,
        context: Vec<aai_planner::ContextDocument>,
    ) -> CoreResult<PlanningSession> {
        let objective = objective.trim();
        if objective.is_empty() {
            return Err(CoreError::Invalid(
                "say what the company should achieve".into(),
            ));
        }
        self.ensure_running()?;
        let planner = self.planner_with_ceo(company).await?;
        self.require_an_ai().await?;
        let by = self
            .authorise_planning(
                actor,
                company,
                json!({ "planning": "start", "objective": objective }),
            )
            .await?;
        let started = planner
            .start_session(NewSession {
                company,
                requested_by: by,
                objective: objective.to_string(),
                context,
            })
            .await;
        self.audit_planning_failure(actor, company, "start", started.as_ref().err())
            .await;
        Ok(started?)
    }

    /// Ask the CEO for a new revision: the owner's feedback and/or answers to
    /// the plan's open questions.
    pub async fn plan_revise(
        &self,
        actor: &Actor,
        id: PlanSessionId,
        feedback: Option<String>,
        answers: Vec<Answer>,
    ) -> CoreResult<PlanningSession> {
        let feedback = feedback
            .map(|f| f.trim().to_string())
            .filter(|f| !f.is_empty());
        if feedback.is_none() && answers.is_empty() {
            return Err(CoreError::Invalid(
                "say what should change, or answer a question".into(),
            ));
        }
        self.ensure_running()?;
        let session = self.planner.session(id).await?;
        let planner = self.planner_with_ceo(session.company).await?;
        self.require_an_ai().await?;
        let answered: Vec<&str> = answers.iter().map(|a| a.question.as_str()).collect();
        let by = self.authorise_planning(actor, session.company, json!({ "planning": "revise", "session": id, "feedback": feedback, "answered": answered })).await?;
        let revised = planner
            .revise(
                id,
                RevisionInput {
                    by,
                    feedback,
                    answers,
                    address_critique: false,
                },
            )
            .await;
        self.audit_planning_failure(actor, session.company, "revise", revised.as_ref().err())
            .await;
        Ok(revised?)
    }

    /// Draft again after a failed or interrupted attempt.
    pub async fn plan_retry(
        &self,
        actor: &Actor,
        id: PlanSessionId,
    ) -> CoreResult<PlanningSession> {
        self.ensure_running()?;
        let session = self.planner.session(id).await?;
        let planner = self.planner_with_ceo(session.company).await?;
        self.require_an_ai().await?;
        self.authorise_planning(
            actor,
            session.company,
            json!({ "planning": "retry", "session": id }),
        )
        .await?;
        let resumed = planner.resume(id).await;
        self.audit_planning_failure(actor, session.company, "retry", resumed.as_ref().err())
            .await;
        Ok(resumed?)
    }

    /// Approve the latest revision and create its project, milestones and
    /// tasks. Approval is the owner's alone. If creating stops part-way, a
    /// second call continues where it stopped without creating anything twice.
    /// Approve and apply a plan. Refused while the emergency stop is engaged,
    /// like every other approval: the plan stays waiting for the owner.
    pub async fn plan_approve(&self, actor: &Actor, id: PlanSessionId) -> CoreResult<PlanApproval> {
        self.ensure_running()?;
        let session = self.planner.session(id).await?;
        let revision = session.latest().map(|r| r.number);
        let by = self
            .authorise_planning(
                actor,
                session.company,
                json!({ "planning": "approve", "session": id, "revision": revision }),
            )
            .await?;
        let outcome = async {
            if session.status != SessionStatus::Approved {
                self.planner
                    .approve(id, by, OwnerApproval::Required)
                    .await?;
            }
            let report = self.planner.apply(id).await?;
            Ok::<_, aai_planner::PlannerError>(PlanApproval {
                session: self.planner.session(id).await?,
                report,
            })
        }
        .await;
        self.audit_planning_failure(actor, session.company, "approve", outcome.as_ref().err())
            .await;
        Ok(outcome?)
    }

    pub async fn plan_reject(
        &self,
        actor: &Actor,
        id: PlanSessionId,
        reason: &str,
    ) -> CoreResult<PlanningSession> {
        let reason = reason.trim();
        if reason.is_empty() {
            return Err(CoreError::Invalid("say why the plan is rejected".into()));
        }
        let session = self.planner.session(id).await?;
        let by = self
            .authorise_planning(
                actor,
                session.company,
                json!({ "planning": "reject", "session": id, "reason": reason }),
            )
            .await?;
        let rejected = self.planner.reject(id, by, reason).await;
        self.audit_planning_failure(actor, session.company, "reject", rejected.as_ref().err())
            .await;
        Ok(rejected?)
    }

    /// The planner with the company's CEO as its model.
    async fn planner_with_ceo(&self, company: CompanyId) -> CoreResult<PlannerService> {
        let staff = self.org.list_employees(company, false).await?;
        let ceo = staff
            .into_iter()
            .find(|e| {
                e.role_kind == RoleKind::Ceo && e.status != aai_org::EmploymentStatus::Suspended
            })
            .ok_or_else(|| no_boss(company))?;
        Ok(self
            .planner
            .clone()
            .with_model(Arc::new(CeoModel::new(self.router.clone(), &ceo))))
    }

    /// Authorise and record a planning step; returns the owner as the planner names them.
    async fn authorise_planning(
        &self,
        actor: &Actor,
        company: CompanyId,
        details: Value,
    ) -> CoreResult<PlannerActor> {
        self.security
            .require_and_record(
                actor,
                Action::TaskCreate,
                &planning_resource(company),
                details,
            )
            .await?;
        let human = actor.human().ok_or_else(|| {
            CoreError::PermissionDenied("planning decisions are made by a signed-in person".into())
        })?;
        Ok(PlannerActor::owner(human.user_id().to_string()))
    }

    /// An authorised planning step that did not complete is recorded as `failed`.
    async fn audit_planning_failure(
        &self,
        actor: &Actor,
        company: CompanyId,
        step: &str,
        error: Option<&aai_planner::PlannerError>,
    ) {
        let Some(e) = error else { return };
        let entry = AuditEntry::new(
            actor,
            Action::TaskCreate,
            &planning_resource(company),
            AuditOutcome::Failed,
        )
        .with_reason(e.to_string())
        .with_details(json!({ "planning": step }));
        if let Err(audit) = self.security.audit().record(entry).await {
            tracing::error!(error = %audit, step, "could not record that a planning step failed");
        }
    }
}
