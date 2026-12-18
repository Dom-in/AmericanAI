//! The planning desk: how the assistant starts planning sessions and reads
//! their state.
//!
//! A trait rather than [`PlannerService`] directly, because starting a plan
//! is an authorised owner action in the application (security check, audit,
//! the CEO's model wiring); the app implements [`PlanningDesk`] over its own
//! `plan_start`. [`PlannerDesk`] is the plain implementation over a
//! configured [`PlannerService`].

use aai_core::id::{CompanyId, ProjectId};
use aai_core::{CoreError, CoreResult};
use aai_planner::{
    NewSession, PlanSessionId, PlannerActor, PlannerError, PlannerService, PlanningSession,
    SessionStatus,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// What the assistant needs to know about a planning session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanBrief {
    pub id: PlanSessionId,
    pub company: CompanyId,
    pub objective: String,
    pub status: SessionStatus,
    /// Number of plan revisions so far.
    pub revisions: u32,
    /// Open questions of the latest revision.
    pub open_questions: usize,
    pub failure_reason: Option<String>,
    /// The project created when the plan was applied.
    pub project: Option<ProjectId>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl From<&PlanningSession> for PlanBrief {
    fn from(s: &PlanningSession) -> Self {
        Self {
            id: s.id,
            company: s.company,
            objective: s.objective.clone(),
            status: s.status,
            revisions: s.revisions.len() as u32,
            open_questions: s.latest().map_or(0, |r| r.plan.open_questions.len()),
            failure_reason: s.failure_reason.clone(),
            project: s.project,
            created_at: s.created_at,
            updated_at: s.updated_at,
        }
    }
}

#[async_trait]
pub trait PlanningDesk: Send + Sync {
    /// Start a planning session for `objective` in `company`, on the owner's
    /// behalf. May take as long as drafting the first plan does; the
    /// assistant calls it in the background.
    async fn start(&self, company: CompanyId, objective: &str) -> CoreResult<PlanSessionId>;

    /// A session, or `None` if it no longer exists.
    async fn session(&self, id: PlanSessionId) -> CoreResult<Option<PlanBrief>>;

    /// Every session of a company.
    async fn sessions(&self, company: CompanyId) -> CoreResult<Vec<PlanBrief>>;
}

/// [`PlanningDesk`] over a [`PlannerService`] that has its model and company
/// view configured. Sessions are requested by the owner `owner_id`.
pub struct PlannerDesk {
    planner: PlannerService,
    owner_id: String,
}

impl PlannerDesk {
    pub fn new(planner: PlannerService, owner_id: impl Into<String>) -> Self {
        Self {
            planner,
            owner_id: owner_id.into(),
        }
    }
}

#[async_trait]
impl PlanningDesk for PlannerDesk {
    async fn start(&self, company: CompanyId, objective: &str) -> CoreResult<PlanSessionId> {
        let session = self
            .planner
            .start_session(NewSession {
                company,
                requested_by: PlannerActor::owner(self.owner_id.clone()),
                objective: objective.to_string(),
                context: Vec::new(),
            })
            .await?;
        Ok(session.id)
    }

    async fn session(&self, id: PlanSessionId) -> CoreResult<Option<PlanBrief>> {
        match self.planner.session(id).await {
            Ok(s) => Ok(Some(PlanBrief::from(&s))),
            Err(PlannerError::NotFound { .. }) => Ok(None),
            Err(e) => Err(CoreError::from(e)),
        }
    }

    async fn sessions(&self, company: CompanyId) -> CoreResult<Vec<PlanBrief>> {
        Ok(self
            .planner
            .sessions(company)
            .await?
            .iter()
            .map(PlanBrief::from)
            .collect())
    }
}
