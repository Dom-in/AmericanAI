//! Carrying out a chief-of-staff proposal the owner accepted.
//!
//! The assistant only drafts: accepting is a human decision (the assistant
//! crate checks the decider), and each action then runs through the same
//! authorised, audited call the owner's own screen would use, as the
//! accepting person. What happened is recorded on the proposal with
//! `record_staff_outcome`, failures included: there is no silent success.

use crate::AppCore;
use aai_assistant::{StaffAction, StaffProposal, StaffProposalId};
use aai_automation::{Schedule, ScheduleSpec, Step, Trigger, Weekday, WorkflowSpec};
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};
use aai_org::{Approver, CompanyPatch, EmployeePatch, RecruitmentDecision, RecruitmentRequest};
use aai_security::{Action, Actor, Resource};
use aai_tasks::{NewTask, ProjectStatus, TaskStatus};
use serde_json::json;

/// What the owner chose in the accept dialog.
#[derive(Debug, Clone, Default)]
pub struct AcceptChoices {
    pub note: Option<String>,
    /// For an automation: switch it on at once (otherwise it is created off).
    pub enable_automation: bool,
    /// The owner's IANA time zone, so "9:00" means nine where they are.
    pub timezone: Option<String>,
}

impl AppCore {
    /// Accept a staff proposal and carry it out. Returns the proposal with
    /// its recorded outcome (`apply_result` / `apply_note`). A refused or
    /// stale draft is an error and stays pending; a failure while applying
    /// is recorded on the proposal and returned with it.
    pub async fn assistant_accept_staff_proposal(
        &self,
        actor: &Actor,
        id: StaffProposalId,
        choices: AcceptChoices,
    ) -> CoreResult<StaffProposal> {
        if !actor.is_human() {
            return Err(CoreError::PermissionDenied(
                "only a signed-in person can accept a staff proposal".into(),
            ));
        }
        let accepted = self
            .assistant
            .accept_staff_proposal(id, actor, choices.note.as_deref())
            .await?;
        let outcome = self
            .apply_staff_action(actor, &accepted.action, &choices)
            .await
            .map_err(|e| e.to_string());
        if let Err(why) = &outcome {
            tracing::warn!(proposal = %id, error = %why, "an accepted staff proposal could not be applied");
        }
        self.assistant.record_staff_outcome(id, outcome).await
    }

    async fn apply_staff_action(
        &self,
        actor: &Actor,
        action: &StaffAction,
        choices: &AcceptChoices,
    ) -> CoreResult<String> {
        match action {
            StaffAction::HireEmployee {
                company_id,
                name,
                title,
                role_kind,
                description,
                manager_id: _,
            } => {
                self.security
                    .require_and_record(
                        actor,
                        Action::EmployeeHire,
                        &Resource::Employee {
                            company: *company_id,
                            employee: None,
                        },
                        json!({ "name": name, "title": title, "via": "staff_proposal" }),
                    )
                    .await?;
                let mut request = RecruitmentRequest::new(*company_id, None, title.clone());
                request.name = Some(name.clone()).filter(|n| !n.trim().is_empty());
                request.role_kind = *role_kind;
                request.description = description.clone();
                let recruiter = self.org.recruiter();
                let proposal = match recruiter.evaluate(request).await? {
                    RecruitmentDecision::Approved { proposal }
                    | RecruitmentDecision::NeedsApproval { proposal } => proposal,
                    RecruitmentDecision::UseExisting { employee, .. } => {
                        return Err(CoreError::Conflict(format!(
                            "{} already covers this role; assign the work to them instead",
                            employee.name
                        )));
                    }
                    RecruitmentDecision::Denied { reason, .. } => {
                        return Err(CoreError::PermissionDenied(reason));
                    }
                };
                // The owner's click on Accept is the approval.
                let hired = recruiter.execute(&proposal, Some(Approver::Owner)).await?;
                Ok(format!("{} was hired as {}", hired.name, hired.title))
            }
            StaffAction::ChangeInstructions {
                employee_id,
                employee_name,
                current_description,
                new_description,
                ..
            } => {
                let now = self.org.get_employee(*employee_id).await?;
                if now.description != *current_description {
                    return Err(CoreError::Conflict(format!(
                        "{employee_name}'s instructions changed since this was proposed"
                    )));
                }
                let patch = EmployeePatch {
                    description: Some(new_description.clone()),
                    ..Default::default()
                };
                self.admin_update_employee(actor, *employee_id, patch)
                    .await?;
                Ok(format!("{employee_name}'s instructions were updated"))
            }
            StaffAction::RaiseBudget {
                company_id,
                current_monthly_usd,
                new_monthly_usd,
            } => {
                let company = self.org.get_company(*company_id).await?;
                if company.monthly_budget_usd != *current_monthly_usd {
                    return Err(CoreError::Conflict(
                        "the monthly budget changed since this was proposed".into(),
                    ));
                }
                let patch = CompanyPatch {
                    monthly_budget_usd: Some(Some(*new_monthly_usd)),
                    ..Default::default()
                };
                self.admin_update_company(actor, *company_id, patch).await?;
                Ok(format!(
                    "The monthly budget of {} is now ${new_monthly_usd:.2}",
                    company.name
                ))
            }
            StaffAction::AddAutomation {
                company_id,
                employee_id,
                name,
                schedule,
                task_title,
                task_description,
            } => {
                self.add_proposed_automation(
                    actor,
                    *company_id,
                    ProposedAutomation {
                        assignee: employee_id.map(|e| e.to_string()),
                        name,
                        schedule,
                        task_title,
                        task_description,
                    },
                    choices,
                )
                .await
            }
            StaffAction::AddTask {
                company_id,
                employee_id,
                employee_name,
                after_task_id,
                after_task_title,
                title,
                description,
            } => {
                self.security
                    .require_and_record(
                        actor,
                        Action::TaskCreate,
                        &Resource::Task {
                            company: *company_id,
                            task: None,
                        },
                        json!({ "title": title, "suggested_by": employee_id, "via": "staff_proposal" }),
                    )
                    .await?;
                let mut new = NewTask::new(*company_id, title.clone());
                // Backlog: no scheduler or timer picks it up; the owner starts it.
                new.status = Some(TaskStatus::Backlog);
                new.assignee = Some(*employee_id);
                new.description = format!(
                    "{description}\n\n---\nSuggested by {employee_name} after finishing \"{after_task_title}\"."
                );
                // In the finished task's project, unless that project ended.
                if let Some(id) = self.tasks.get_task(*after_task_id).await?.project {
                    let project = self.tasks.get_project(id).await?;
                    if !matches!(
                        project.status,
                        ProjectStatus::Completed | ProjectStatus::Cancelled
                    ) {
                        new.project = Some(id);
                    }
                }
                let task = self.owner_tasks().create_task(new).await?;
                Ok(format!(
                    "The task \"{}\" was added to the backlog, not started",
                    task.title
                ))
            }
        }
    }

    async fn add_proposed_automation(
        &self,
        actor: &Actor,
        company: CompanyId,
        a: ProposedAutomation<'_>,
        choices: &AcceptChoices,
    ) -> CoreResult<String> {
        self.org.get_company(company).await?;
        let spec = parse_schedule(a.schedule).map_err(|why| {
            CoreError::Invalid(format!(
                "the schedule \"{}\" was not understood ({why}); add the automation by hand",
                a.schedule
            ))
        })?;
        let mut schedule = Schedule::new(spec);
        if let Some(tz) = choices.timezone.as_deref().map(str::trim)
            && !tz.is_empty()
        {
            schedule = schedule.in_timezone(tz);
        }
        schedule
            .compile()
            .map_err(|e| CoreError::Invalid(format!("the schedule is not valid: {}", e.0)))?;
        let mut params = json!({
            "title": a.task_title,
            "description": a.task_description,
            "status": "ready",
        });
        if let Some(assignee) = &a.assignee {
            params["assignee_id"] = json!(assignee);
        }
        let mut spec = WorkflowSpec::new(
            a.name,
            Trigger::Schedule { schedule },
            vec![Step::action("create", "task.create", params).named("Add the task")],
        );
        spec.company = Some(company);
        spec.description = "Proposed by the assistant and accepted by you.".into();
        spec.enabled = choices.enable_automation;
        self.security
            .require_and_record(
                actor,
                Action::CompanyUpdate,
                &Resource::Company(company),
                json!({ "automation": "create", "via": "staff_proposal", "name": a.name, "enabled": spec.enabled }),
            )
            .await?;
        let wf = self
            .automation
            .create(spec)
            .await
            .map_err(CoreError::from)?;
        Ok(format!(
            "The automation \"{}\" was added ({})",
            wf.spec.name,
            if wf.spec.enabled {
                "switched on"
            } else {
                "switched off until you turn it on"
            }
        ))
    }
}

struct ProposedAutomation<'a> {
    assignee: Option<String>,
    name: &'a str,
    schedule: &'a str,
    task_title: &'a str,
    task_description: &'a str,
}

/// Understand the few schedule phrasings a draft may use, or a five-field
/// cron expression. Anything else is refused rather than guessed.
pub fn parse_schedule(text: &str) -> Result<ScheduleSpec, String> {
    let t = text.trim().to_ascii_lowercase();
    if t.split_whitespace().count() == 5 && t.chars().all(|c| !c.is_ascii_alphabetic()) {
        return Ok(ScheduleSpec::Cron {
            expression: t.split_whitespace().collect::<Vec<_>>().join(" "),
        });
    }
    let words: Vec<&str> = t
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty() && *w != "and")
        .collect();
    if words.first() != Some(&"every") {
        return Err("expected \"every ...\" or a cron expression".into());
    }
    let rest = &words[1..];
    if let [n, unit] = rest {
        let n: u32 = n.parse().map_err(|_| "expected a number".to_string())?;
        return match unit.trim_end_matches('s') {
            "minute" => Ok(ScheduleSpec::EveryMinutes { minutes: n }),
            "hour" => Ok(ScheduleSpec::EveryHours { hours: n }),
            _ => Err(format!("unknown unit \"{unit}\"")),
        };
    }
    let at = rest
        .iter()
        .position(|w| *w == "at")
        .ok_or("expected a time (\"at HH:MM\")")?;
    let [time] = &rest[at + 1..] else {
        return Err("expected one time after \"at\"".into());
    };
    let time = clock_time(time)?;
    let days = &rest[..at];
    match days {
        ["day"] => Ok(ScheduleSpec::DailyAt { time }),
        ["weekday"] => Ok(ScheduleSpec::Weekdays { time }),
        _ if !days.is_empty() => Ok(ScheduleSpec::Weekly {
            days: days
                .iter()
                .map(|d| weekday(d).ok_or_else(|| format!("unknown day \"{d}\"")))
                .collect::<Result<_, _>>()?,
            time,
        }),
        _ => Err("expected a day before \"at\"".into()),
    }
}

fn clock_time(raw: &str) -> Result<String, String> {
    let (h, m) = raw.split_once(':').unwrap_or((raw, "00"));
    match (h.parse::<u32>(), m.parse::<u32>()) {
        (Ok(h), Ok(m)) if h < 24 && m < 60 => Ok(format!("{h:02}:{m:02}")),
        _ => Err(format!("\"{raw}\" is not a time of day (HH:MM, 24-hour)")),
    }
}

fn weekday(raw: &str) -> Option<Weekday> {
    let d = raw.trim_end_matches('s');
    Some(match d {
        "monday" | "mon" => Weekday::Mon,
        "tuesday" | "tue" => Weekday::Tue,
        "wednesday" | "wed" => Weekday::Wed,
        "thursday" | "thu" => Weekday::Thu,
        "friday" | "fri" => Weekday::Fri,
        "saturday" | "sat" => Weekday::Sat,
        "sunday" | "sun" => Weekday::Sun,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedules_are_understood_or_refused() {
        assert_eq!(
            parse_schedule("every weekday at 9:00").unwrap(),
            ScheduleSpec::Weekdays {
                time: "09:00".into()
            }
        );
        assert_eq!(
            parse_schedule("Every day at 17:30").unwrap(),
            ScheduleSpec::DailyAt {
                time: "17:30".into()
            }
        );
        assert_eq!(
            parse_schedule("every monday and thursday at 8").unwrap(),
            ScheduleSpec::Weekly {
                days: vec![Weekday::Mon, Weekday::Thu],
                time: "08:00".into()
            }
        );
        assert_eq!(
            parse_schedule("every 2 hours").unwrap(),
            ScheduleSpec::EveryHours { hours: 2 }
        );
        assert_eq!(
            parse_schedule("0 9 * * 1-5").unwrap(),
            ScheduleSpec::Cron {
                expression: "0 9 * * 1-5".into()
            }
        );
        for bad in [
            "whenever it feels right",
            "every day",
            "every funday at 9",
            "every day at 25:00",
        ] {
            assert!(parse_schedule(bad).is_err(), "{bad}");
        }
    }
}
