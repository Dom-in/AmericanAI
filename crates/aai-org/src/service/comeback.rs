//! Bringing a retired employee back.
//!
//! Retiring keeps an employee's profile, wake rules and open work, and only
//! their status holds all of it back. So a return is its own operation, not a
//! status change:
//!
//! * the company's limits and hierarchy are checked again, as for a hire;
//! * their tools and decision authority come back only when the owner says so;
//! * their wake timer is switched off;
//! * they return *paused*, so no task, automation, message or timer starts
//!   anything until a person resumes them.
//!
//! What retiring changed for others (their reports, the departments they
//! headed) is not undone.

use super::run_settings::timer_off_in;
use super::{OrgService, load_context_of_employee};
use crate::error::{OrgError, OrgResult};
use crate::model::{Employee, EmployeeProfile, EmploymentStatus, RoleKind};
use crate::pause::{PauseScope, hold_in, pause_text, require_human};
use crate::repo::EmployeeRepo;
use crate::rules::CompanyContext;
use aai_core::EventKind;
use aai_core::id::{DepartmentId, EmployeeId};
use aai_security::Actor;
use serde::{Deserialize, Serialize};
use serde_json::json;

/// What the owner decided about a return.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comeback {
    pub manager_id: Option<EmployeeId>,
    pub department_id: Option<DepartmentId>,
    /// Give back the tools and the decision authority they had. `None`: not
    /// asked, which is refused when there is something to give back.
    pub restore_rights: Option<bool>,
    /// Shown while they are held, like the reason of any other pause.
    pub pause_reason: String,
}

/// Why nobody can come back to this company right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ComebackObstacle {
    CompanyFull { max: u32 },
    HasCeo { name: String },
}

/// What a return would find: where they can go, and what waits for them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComebackPreview {
    pub obstacle: Option<ComebackObstacle>,
    /// Their old manager, when still able to manage them.
    pub manager_id: Option<EmployeeId>,
    /// They had a manager who can no longer manage them.
    pub manager_gone: bool,
    /// Their old department, when it still has room.
    pub department_id: Option<DepartmentId>,
    /// Name of their old department when it is full.
    pub department_full: Option<String>,
    /// Tools they had that the company still allows.
    pub tools: Vec<String>,
    /// They could decide more on their own than a new employee can.
    pub extra_authority: bool,
    pub timer_on: bool,
}

/// Whether giving the rights back is a decision at all.
fn has_rights(tools: &[String], profile: &EmployeeProfile) -> bool {
    !tools.is_empty() || extra_authority(profile)
}

fn extra_authority(profile: &EmployeeProfile) -> bool {
    profile.decision_authority > EmployeeProfile::default().decision_authority
}

fn allowed_tools(ctx: &CompanyContext, e: &Employee) -> Vec<String> {
    e.profile
        .tool_permissions
        .iter()
        .filter(|t| ctx.company.policy.allows_tool(t))
        .cloned()
        .collect()
}

fn obstacle(ctx: &CompanyContext, e: &Employee) -> Option<ComebackObstacle> {
    if e.role_kind == RoleKind::Ceo
        && let Some(ceo) = ctx.roster.ceo()
    {
        return Some(ComebackObstacle::HasCeo {
            name: ceo.name.clone(),
        });
    }
    ctx.check_headcount()
        .is_err()
        .then_some(ComebackObstacle::CompanyFull {
            max: ctx.company.policy.max_employees,
        })
}

fn ensure_retired(e: &Employee) -> OrgResult<()> {
    if e.is_employed() {
        return Err(OrgError::InvalidTransition {
            from: e.status,
            to: EmploymentStatus::Available,
            reason: "only a retired employee can be brought back".into(),
        });
    }
    Ok(())
}

/// Every rule of a return, checked against one snapshot. Gives the employee
/// as they would come back; writes nothing.
fn plan(ctx: &CompanyContext, e: &Employee, how: &Comeback) -> OrgResult<Employee> {
    ensure_retired(e)?;
    if let Some(ComebackObstacle::HasCeo { name }) = obstacle(ctx, e) {
        return Err(OrgError::Conflict(format!(
            "\"{}\" already has a CEO ({name}); a company has at most one",
            ctx.company.name
        )));
    }
    ctx.check_headcount()?;
    ctx.check_manager(e.id, e.role_kind, how.manager_id)?;
    if let Some(department) = how.department_id {
        ctx.check_department_capacity(department)?;
    }
    let mut back = e.clone();
    let tools = allowed_tools(ctx, e);
    match how.restore_rights {
        // Only what the company allows today: a tool it withdrew meanwhile
        // must not wait in the profile for the day it is allowed again.
        Some(true) => back.profile.tool_permissions = tools,
        Some(false) => {
            back.profile.tool_permissions.clear();
            back.profile.decision_authority = back
                .profile
                .decision_authority
                .min(EmployeeProfile::default().decision_authority);
        }
        None if has_rights(&tools, &e.profile) => {
            return Err(OrgError::Invalid(format!(
                "say whether {} gets back the tools and authority they had",
                e.name
            )));
        }
        None => back.profile.tool_permissions.clear(),
    }
    back.profile
        .dotted_line_departments
        .retain(|d| ctx.departments.iter().any(|x| x.id == *d));
    back.manager_id = how.manager_id;
    back.department_id = how.department_id;
    back.status = EmploymentStatus::Available;
    back.updated_at = crate::now();
    Ok(back)
}

impl OrgService {
    /// What bringing `id` back would find. Changes nothing.
    pub async fn comeback_preview(&self, id: EmployeeId) -> OrgResult<ComebackPreview> {
        let timer_on = self.wake_rules(id).await?.timer_enabled;
        let mut conn = self.conn().await?;
        let (ctx, e) = load_context_of_employee(&mut conn, id).await?;
        ensure_retired(&e)?;
        let manager_id = e
            .manager_id
            .filter(|m| ctx.check_manager(e.id, e.role_kind, Some(*m)).is_ok());
        let full = e
            .department_id
            .filter(|d| ctx.check_department_capacity(*d).is_err());
        Ok(ComebackPreview {
            obstacle: obstacle(&ctx, &e),
            manager_gone: e.manager_id.is_some() && manager_id.is_none(),
            manager_id,
            department_id: e.department_id.filter(|_| full.is_none()),
            department_full: ctx.department_name(full),
            tools: allowed_tools(&ctx, &e),
            extra_authority: extra_authority(&e.profile),
            timer_on,
        })
    }

    /// Whether [`OrgService::bring_back_employee`] would be accepted now.
    pub async fn check_comeback(&self, id: EmployeeId, how: &Comeback) -> OrgResult<()> {
        pause_text("pause reason", &how.pause_reason, true)?;
        let mut conn = self.conn().await?;
        let (ctx, e) = load_context_of_employee(&mut conn, id).await?;
        plan(&ctx, &e, how).map(|_| ())
    }

    /// Bring a retired employee back: `available`, and held by a pause of
    /// their own until a person resumes them. The only way out of `retired`.
    /// Needs a person as `actor`; the command layer decides which one.
    pub async fn bring_back_employee(
        &self,
        id: EmployeeId,
        how: &Comeback,
        actor: &Actor,
    ) -> OrgResult<Employee> {
        let reason = pause_text("pause reason", &how.pause_reason, true)?;
        let mut tx = self.begin().await?;
        let (ctx, e) = load_context_of_employee(&mut tx, id).await?;
        let by = require_human(actor, e.company_id, "bring an employee back")?;
        let back = plan(&ctx, &e, how)?;
        EmployeeRepo::update(&mut tx, &back).await?;
        timer_off_in(&mut tx, id, &by, back.updated_at).await?;
        let held = hold_in(
            &mut tx,
            PauseScope::Employee(id),
            back.company_id,
            reason,
            by,
        )
        .await?;
        tx.commit().await?;
        self.emit(
            EventKind::EmployeeStatusChanged,
            format!("{} is back and paused until you resume them", back.name),
            json!({
                "company_id": back.company_id,
                "employee_id": id,
                "from": e.status,
                "to": back.status,
                "reinstated": true,
                "rights_restored": how.restore_rights == Some(true),
            }),
        );
        if let Some(record) = held {
            self.emit_pause_change(&record, &back.name, "paused");
        }
        Ok(back)
    }
}
