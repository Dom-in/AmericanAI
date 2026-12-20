//! Company goals: lasting goals with projects and tasks linked to them (see
//! `aai_workforce::GoalPreparer`, which tells employees what their task is
//! for).
//!
//! Changing a goal or a link is part of running the company
//! (`company.update`, like its mission), made by a signed-in person and put
//! on the audit trail before it is applied. A goal grants nothing and starts
//! nothing; it is a reason shown to people and employees.

use crate::AppCore;
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};
use aai_security::{Action, Actor, Resource};
use aai_workforce::GoalStore;
pub use aai_workforce::{
    GOAL_TITLE_MAX_CHARS, GOAL_WHY_MAX_CHARS, Goal, GoalEdit, GoalId, GoalStatus, GoalTarget,
    GoalVia, ProjectGoal, TaskGoal,
};
use serde::Serialize;
use serde_json::json;

/// A company's goals and everything that works towards them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CompanyGoals {
    pub company_id: CompanyId,
    /// Oldest first.
    pub goals: Vec<Goal>,
    pub projects: Vec<ProjectGoal>,
    /// Every task that works towards a goal, through its own link, a parent
    /// task or its project.
    pub tasks: Vec<TaskGoal>,
    pub title_max_chars: usize,
    pub why_max_chars: usize,
}

fn signed_in(actor: &Actor) -> CoreResult<()> {
    if actor.human().is_none() {
        return Err(CoreError::PermissionDenied(
            "only a signed-in person can change a company's goals".into(),
        ));
    }
    Ok(())
}

impl AppCore {
    pub(crate) fn goal_store(&self) -> GoalStore {
        GoalStore::new(self.db.pool().clone())
    }

    /// The company's goals and linked work, for a person who may view the company.
    pub async fn company_goals(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<CompanyGoals> {
        self.security
            .require(actor, Action::CompanyView, &Resource::Company(company))
            .await?;
        self.org.get_company(company).await?;
        let store = self.goal_store();
        Ok(CompanyGoals {
            company_id: company,
            goals: store.list(company).await?,
            projects: store.project_goals(company).await?,
            tasks: store.task_goals(company).await?,
            title_max_chars: GOAL_TITLE_MAX_CHARS,
            why_max_chars: GOAL_WHY_MAX_CHARS,
        })
    }

    /// Create a goal (`id` is `None`) or change one of the company's goals.
    pub async fn company_goal_save(
        &self,
        actor: &Actor,
        company: CompanyId,
        id: Option<GoalId>,
        edit: GoalEdit,
    ) -> CoreResult<Goal> {
        signed_in(actor)?;
        self.org.get_company(company).await?;
        let checks = [(
            Action::CompanyUpdate,
            Resource::Company(company),
            json!({
                "goal": if id.is_some() { "update" } else { "create" },
                "goal_id": id,
                "title": edit.title,
                "status": edit.status,
            }),
        )];
        let store = self.goal_store();
        self.audited(actor, &checks, async {
            match id {
                Some(id) => store.update(company, id, &edit).await,
                None => store.create(company, &edit).await,
            }
        })
        .await
    }

    /// Link a project or task to one of the company's goals, or with no goal
    /// take its link away.
    pub async fn company_goal_link(
        &self,
        actor: &Actor,
        company: CompanyId,
        target: GoalTarget,
        goal: Option<GoalId>,
    ) -> CoreResult<()> {
        signed_in(actor)?;
        self.org.get_company(company).await?;
        let checks = [(
            Action::CompanyUpdate,
            Resource::Company(company),
            json!({
                "goal": if goal.is_some() { "link" } else { "unlink" },
                "goal_id": goal,
                "target": target,
            }),
        )];
        let store = self.goal_store();
        self.audited(actor, &checks, store.link(company, target, goal))
            .await
    }
}
