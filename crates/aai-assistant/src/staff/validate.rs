//! Validation of drafts against real data, outside any model.
//!
//! Text is trimmed and bounded, targets must exist in the company, the
//! snapshot fields (`current_description`, `current_monthly_usd`) are filled
//! from the records rather than trusted from the draft, and nothing that
//! touches an owner-only control is accepted.

use super::suggest::title_key;
use super::{StaffAction, StaffDraft};
use crate::action::{clip, owner_only};
use crate::service::Assistant;
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};
use aai_org::{Employee, RoleKind};

pub const MAX_NAME: usize = 80;
pub const MAX_TITLE: usize = 200;
pub const MAX_SCHEDULE: usize = 200;
pub const MAX_INSTRUCTIONS: usize = 4_000;
pub const MAX_STAFF_REASON: usize = 600;
/// The largest budget a proposal may suggest, in dollars a month.
pub const MAX_BUDGET_USD: f64 = 1_000_000.0;
/// A raise may at most multiply the current cap by this.
pub const MAX_RAISE_FACTOR: f64 = 5.0;

/// A draft that passed validation.
pub(crate) struct Valid {
    pub action: StaffAction,
    pub summary: String,
    pub dedupe_key: String,
    pub reason: String,
}

fn text(field: &str, value: &str, max: usize, required: bool) -> CoreResult<String> {
    let v = value.trim();
    if required && v.is_empty() {
        return Err(CoreError::Invalid(format!("`{field}` must not be empty")));
    }
    if v.chars().count() > max {
        return Err(CoreError::Invalid(format!(
            "`{field}` is longer than {max} characters"
        )));
    }
    Ok(v.to_string())
}

fn not_owner_only(parts: &[&str]) -> CoreResult<()> {
    if owner_only(&parts.join("\n")) {
        return Err(CoreError::Invalid(
            "a proposal cannot touch approvals, permissions, deletions or the emergency stop"
                .into(),
        ));
    }
    Ok(())
}

async fn employee_in(
    a: &Assistant,
    company: CompanyId,
    id: aai_core::id::EmployeeId,
) -> CoreResult<Employee> {
    let e = a.inner.org.get_employee(id).await?;
    if e.company_id != company || !e.is_employed() {
        return Err(CoreError::Invalid(format!(
            "{} is not employed by this company",
            e.name
        )));
    }
    Ok(e)
}

pub(crate) async fn validate(a: &Assistant, draft: &StaffDraft) -> CoreResult<Valid> {
    let reason = text("reason", &draft.reason, MAX_STAFF_REASON * 4, true)?;
    let reason = clip(&reason, MAX_STAFF_REASON);
    let company = a.inner.org.get_company(draft.action.company_id()).await?;
    let (action, summary, dedupe_key) = match &draft.action {
        StaffAction::HireEmployee {
            company_id,
            name,
            title,
            role_kind,
            description,
            manager_id,
        } => {
            let name = text("name", name, MAX_NAME, true)?;
            let title = text("title", title, MAX_TITLE, true)?;
            let description = text("description", description, MAX_INSTRUCTIONS, false)?;
            not_owner_only(&[&name, &title, &description])?;
            let staff: Vec<Employee> = a
                .inner
                .org
                .list_employees(*company_id, false)
                .await?
                .into_iter()
                .filter(Employee::is_employed)
                .collect();
            if staff.len() >= company.policy.max_employees as usize {
                return Err(CoreError::Invalid(format!(
                    "{} already has its maximum of {} employees",
                    company.name, company.policy.max_employees
                )));
            }
            if *role_kind == RoleKind::Ceo && staff.iter().any(|e| e.role_kind == RoleKind::Ceo) {
                return Err(CoreError::Invalid(format!(
                    "{} already has a CEO",
                    company.name
                )));
            }
            if let Some(m) = manager_id {
                let m = employee_in(a, *company_id, *m).await?;
                if !m.role_kind.can_manage() {
                    return Err(CoreError::Invalid(format!(
                        "{} cannot manage people",
                        m.name
                    )));
                }
            }
            let summary = format!("Hire {name} as {title} ({role_kind})");
            let key = format!("hire:{}", title.to_lowercase());
            (
                StaffAction::HireEmployee {
                    company_id: *company_id,
                    name,
                    title,
                    role_kind: *role_kind,
                    description,
                    manager_id: *manager_id,
                },
                summary,
                key,
            )
        }
        StaffAction::ChangeInstructions {
            company_id,
            employee_id,
            new_description,
            ..
        } => {
            let e = employee_in(a, *company_id, *employee_id).await?;
            let new_description = text("new_description", new_description, MAX_INSTRUCTIONS, true)?;
            not_owner_only(&[&new_description])?;
            if new_description == e.description.trim() {
                return Err(CoreError::Invalid(format!(
                    "those are already {}'s instructions",
                    e.name
                )));
            }
            (
                StaffAction::ChangeInstructions {
                    company_id: *company_id,
                    employee_id: e.id,
                    employee_name: e.name.clone(),
                    current_description: e.description.clone(),
                    new_description,
                },
                format!("Change {}'s instructions", e.name),
                format!("instructions:{}", e.id),
            )
        }
        StaffAction::AddAutomation {
            company_id,
            employee_id,
            name,
            schedule,
            task_title,
            task_description,
        } => {
            let name = text("name", name, MAX_TITLE, true)?;
            let schedule = text("schedule", schedule, MAX_SCHEDULE, true)?;
            let task_title = text("task_title", task_title, MAX_TITLE, true)?;
            let task_description = text(
                "task_description",
                task_description,
                MAX_INSTRUCTIONS,
                false,
            )?;
            not_owner_only(&[&name, &schedule, &task_title, &task_description])?;
            if let Some(e) = employee_id {
                employee_in(a, *company_id, *e).await?;
            }
            let summary = format!("Add the automation \u{201c}{name}\u{201d} ({schedule})");
            let key = format!("automation:{}", name.to_lowercase());
            (
                StaffAction::AddAutomation {
                    company_id: *company_id,
                    employee_id: *employee_id,
                    name,
                    schedule,
                    task_title,
                    task_description,
                },
                summary,
                key,
            )
        }
        StaffAction::RaiseBudget {
            company_id,
            new_monthly_usd,
            ..
        } => {
            let new = *new_monthly_usd;
            if !new.is_finite() || new <= 0.0 || new > MAX_BUDGET_USD {
                return Err(CoreError::Invalid(format!(
                    "a budget must be between $0 and ${MAX_BUDGET_USD:.0} a month"
                )));
            }
            let Some(current) = company.monthly_budget_usd else {
                return Err(CoreError::Invalid(format!(
                    "{} has no budget cap to raise",
                    company.name
                )));
            };
            if new <= current {
                return Err(CoreError::Invalid(format!(
                    "${new:.2} is not a raise over the current ${current:.2}"
                )));
            }
            if current > 0.0 && new > current * MAX_RAISE_FACTOR {
                return Err(CoreError::Invalid(format!(
                    "a raise may at most multiply the budget by {MAX_RAISE_FACTOR}"
                )));
            }
            (
                StaffAction::RaiseBudget {
                    company_id: *company_id,
                    current_monthly_usd: Some(current),
                    new_monthly_usd: new,
                },
                format!("Raise the monthly budget from ${current:.2} to ${new:.2}"),
                "budget".to_string(),
            )
        }
        StaffAction::AddTask {
            company_id,
            employee_id,
            after_task_id,
            title,
            description,
            ..
        } => {
            let title = text("title", title, MAX_TITLE, true)?;
            let description = text("description", description, MAX_INSTRUCTIONS, false)?;
            not_owner_only(&[&title, &description])?;
            let e = employee_in(a, *company_id, *employee_id).await?;
            let after = a.inner.tasks.get_task(*after_task_id).await?;
            if after.company != *company_id {
                return Err(CoreError::Invalid(
                    "the finished task belongs to another company".into(),
                ));
            }
            let key = title_key(&title);
            if a.open_tasks(*company_id)
                .await?
                .iter()
                .any(|t| title_key(&t.title) == key)
            {
                return Err(CoreError::Invalid(format!(
                    "there is already an open task called \u{201c}{}\u{201d}",
                    clip(&title, 80)
                )));
            }
            let summary = format!("Add the task \u{201c}{title}\u{201d}");
            (
                StaffAction::AddTask {
                    company_id: *company_id,
                    employee_id: e.id,
                    employee_name: e.name,
                    after_task_id: after.id,
                    after_task_title: after.title,
                    title,
                    description,
                },
                summary,
                format!("task:{key}"),
            )
        }
    };
    Ok(Valid {
        action,
        summary,
        dedupe_key,
        reason,
    })
}
