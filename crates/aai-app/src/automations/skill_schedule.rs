//! "Run this skill on a schedule": the step after a finished run was saved as
//! a skill and the owner approved it.
//!
//! The result is an ordinary automation with two steps, add a task for one
//! employee and start it, so everything that already guards automations and
//! work holds unchanged: the emergency stop, pauses, the company's approval
//! policy, the daily model-run caps and the budget gate. It is created
//! switched off; nothing runs, and nothing can cost money, until the owner
//! switches it on.
//!
//! Scheduling gives nobody a permission. The employee must already be able to
//! use the skill, which is checked with the same code that puts skills into
//! a run ([`SkillPreparer::context_for`]), so a schedule cannot be made for a
//! skill the employee would silently work without.

use crate::AppCore;
use aai_automation::{Schedule, ScheduleSpec, Step, Trigger, Workflow, WorkflowSpec};
use aai_core::id::EmployeeId;
use aai_core::{CoreError, CoreResult};
use aai_security::Actor;
use aai_skills::{ProposalState, SkillRef};
use aai_workforce::SkillPreparer;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

const MAX_TITLE_CHARS: usize = 120;
/// How many coming fire times the owner is shown before switching it on.
const UPCOMING: usize = 3;

/// What the owner chose in "Run it on a schedule".
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SkillScheduleRequest {
    /// The approved proposal the skill was installed from.
    pub proposal_id: String,
    /// Who does the work each time.
    pub employee_id: EmployeeId,
    /// Title of the task that is added each time.
    pub title: String,
    /// Once a day at most: daily, Monday to Friday, or on chosen weekdays.
    pub schedule: Schedule,
}

/// The automation, switched off, and when it would run.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SkillSchedule {
    pub workflow: Workflow,
    /// The next fire times if it were switched on now.
    pub next_runs: Vec<DateTime<Utc>>,
}

impl AppCore {
    /// Create the automation that has `employee_id` follow an approved skill
    /// on a schedule. Authorised and audited like any new automation.
    pub async fn skill_schedule_create(
        &self,
        actor: &Actor,
        request: &SkillScheduleRequest,
    ) -> CoreResult<SkillSchedule> {
        let title = clean_title(&request.title)?;
        let next_runs = upcoming(&request.schedule, aai_core::now())?;
        let proposal = self.skills.skill_proposal(&request.proposal_id).await?;
        let package = match (&proposal.state, &proposal.package_id) {
            (ProposalState::Approved, Some(package)) => package.clone(),
            _ => {
                return Err(CoreError::Conflict(format!(
                    "the skill \"{}\" is not approved yet; approve it before scheduling it",
                    proposal.skill_name
                )));
            }
        };
        let employee = self.org.get_employee(request.employee_id).await?;
        let company = employee.company_id;
        if company.to_string() != proposal.company_id {
            return Err(CoreError::Invalid(
                "a skill learned in one company can only be scheduled for that company's employees"
                    .into(),
            ));
        }
        let skill = SkillRef::new(package, proposal.skill_name.clone());
        self.ensure_employee_can_use(employee.id, &employee.name, &skill)
            .await?;

        let resource = super::automation_resource(Some(company));
        self.security
            .require_and_record(
                actor,
                super::automation_action(Some(company)),
                &resource,
                json!({
                    "automation": "create_skill_schedule",
                    "proposal_id": proposal.id,
                    "skill": skill.qualified(),
                    "employee_id": employee.id.to_string(),
                }),
            )
            .await?;
        let mut spec = workflow_spec(&title, &skill.name, employee.id, request.schedule.clone());
        spec.company = Some(company);
        // `import` always saves switched off.
        let outcome = self.automation.import(spec).await.map_err(CoreError::from);
        self.audit_automation_failure(actor, Some(company), "create_skill_schedule", &outcome)
            .await;
        Ok(SkillSchedule {
            workflow: outcome?,
            next_runs,
        })
    }

    /// The skill would be in the employee's next run, judged by the code that
    /// puts it there.
    async fn ensure_employee_can_use(
        &self,
        employee: EmployeeId,
        name: &str,
        skill: &SkillRef,
    ) -> CoreResult<()> {
        let context = SkillPreparer::new(
            self.skills.clone(),
            self.org.clone(),
            self.engine.store().clone(),
        )
        .context_for(employee)
        .await?;
        if context.included.iter().any(|i| i.skill == *skill) {
            return Ok(());
        }
        let why = if context.omitted.contains(skill) {
            "its other skills already fill the space a run has for skills".to_string()
        } else {
            let grant = format!("skill.{}", skill.qualified());
            context
                .refused
                .iter()
                .find(|r| r.subject == grant || r.subject == skill.qualified())
                .map_or_else(
                    || "it has not been given this skill".to_string(),
                    |r| r.reason.clone(),
                )
        };
        Err(CoreError::Conflict(format!(
            "{name} cannot use the skill \"{}\" yet: {why}",
            skill.name
        )))
    }
}

fn workflow_spec(
    title: &str,
    skill: &str,
    employee: EmployeeId,
    schedule: Schedule,
) -> WorkflowSpec {
    let mut spec = WorkflowSpec::new(
        title,
        Trigger::Schedule { schedule },
        vec![
            Step::action(
                "create",
                "task.create",
                json!({
                    "title": title,
                    "description": format!(
                        "Do this by following your installed skill \"{skill}\". \
                         If that skill is not among your instructions, stop and say so instead of guessing the steps."
                    ),
                    "assignee_id": employee.to_string(),
                    "status": "ready",
                }),
            )
            .named("Add the task")
            .then("start"),
            Step::action(
                "start",
                "task.start",
                json!({ "task_id": "{{ steps.create.output.task_id }}" }),
            )
            .named("Start the work"),
        ],
    );
    spec.description = format!("Follows the skill \"{skill}\", saved from a finished run.");
    spec
}

/// One line the engine will not read as a placeholder.
fn clean_title(raw: &str) -> CoreResult<String> {
    let title = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
        return Err(CoreError::Invalid(format!(
            "the title must be 1 to {MAX_TITLE_CHARS} characters long"
        )));
    }
    if title.contains("{{") {
        return Err(CoreError::Invalid("the title cannot contain \"{{\"".into()));
    }
    Ok(title)
}

/// The coming fire times of a schedule that runs at most once a day.
fn upcoming(schedule: &Schedule, now: DateTime<Utc>) -> CoreResult<Vec<DateTime<Utc>>> {
    if !matches!(
        schedule.spec,
        ScheduleSpec::DailyAt { .. } | ScheduleSpec::Weekdays { .. } | ScheduleSpec::Weekly { .. }
    ) {
        return Err(CoreError::Invalid(
            "a skill can be scheduled daily, Monday to Friday, or on chosen weekdays".into(),
        ));
    }
    let compiled = schedule
        .compile()
        .map_err(|e| CoreError::Invalid(format!("this schedule is not usable: {e}")))?;
    let mut times = Vec::with_capacity(UPCOMING);
    let mut from = now;
    while times.len() < UPCOMING {
        let Some(next) = compiled.next_after(from) else {
            break;
        };
        times.push(next);
        from = next;
    }
    Ok(times)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn titles_are_one_line_and_never_placeholders() {
        assert_eq!(clean_title("  Release \n notes ").unwrap(), "Release notes");
        assert!(clean_title(" \n ").is_err());
        assert!(clean_title(&"x".repeat(MAX_TITLE_CHARS + 1)).is_err());
        assert!(clean_title("{{ trigger.payload }}").is_err());
    }

    #[test]
    fn the_next_three_runs_are_in_the_owners_time_zone() {
        // Sunday noon; Warsaw is UTC+1 in December.
        let now = Utc.with_ymd_and_hms(2026, 12, 20, 12, 0, 0).unwrap();
        let schedule = Schedule::daily_at("09:00").in_timezone("Europe/Warsaw");
        let times = upcoming(&schedule, now).unwrap();
        let expected: Vec<_> = (21..=23)
            .map(|d| Utc.with_ymd_and_hms(2026, 12, d, 8, 0, 0).unwrap())
            .collect();
        assert_eq!(times, expected);
    }

    #[test]
    fn schedules_more_often_than_daily_and_broken_ones_are_refused() {
        let now = aai_core::now();
        for schedule in [
            Schedule::cron("* * * * *"),
            Schedule::new(ScheduleSpec::EveryMinutes { minutes: 5 }),
            Schedule::daily_at("25:00"),
            Schedule::daily_at("09:00").in_timezone("Mars/Olympus"),
        ] {
            assert!(upcoming(&schedule, now).is_err(), "{schedule:?}");
        }
    }
}
