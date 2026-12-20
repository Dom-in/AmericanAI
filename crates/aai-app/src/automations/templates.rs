//! Starter automations and what this version can actually run of them.
//!
//! The gallery is the engine's built-in templates plus a few of the
//! application's own that use only actions with a real service behind them.
//! Each one is checked against [`WorkforceActions`]: a step this version
//! cannot perform is named, with the reason, and the template cannot be
//! created; a trigger nothing in this version sends is called out too.

use super::github::GitHubEvent;
use aai_automation::hooks::OwnerEvent;
use aai_automation::{
    Schedule, ScheduleSpec, Step, StepKind, Trigger, Weekday, WorkflowSpec, WorkflowTemplate,
};
use aai_workforce::WorkforceActions;
use serde::Serialize;
use serde_json::{Value, json};

/// Prefix of the application's own template keys.
pub const APP_TEMPLATE_PREFIX: &str = "app-";

/// What the screen calls a step this version cannot perform.
pub const NOT_AVAILABLE: &str = "Not available in this version";

/// A step that cannot run in this version.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UnavailableStep {
    pub step: String,
    pub action: String,
    /// Starts with [`NOT_AVAILABLE`].
    pub reason: String,
}

/// What of a workflow this version can run.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Availability {
    /// Empty when every step can run.
    pub unavailable: Vec<UnavailableStep>,
    /// Set when nothing in this version fires the trigger: the workflow then
    /// runs only by hand.
    pub trigger_note: Option<String>,
    /// Some step creates tasks or messages in a company, so the automation
    /// must belong to one.
    pub needs_company: bool,
}

impl Availability {
    pub fn runnable(&self) -> bool {
        self.unavailable.is_empty()
    }
}

/// Check every step and the trigger of `spec` against this version.
pub fn availability(spec: &WorkflowSpec) -> Availability {
    let supported = WorkforceActions::supported_kinds();
    let catalog = WorkforceActions::catalog();
    let mut unavailable = Vec::new();
    let mut needs_company = false;
    for step in &spec.steps {
        let StepKind::Action { action, .. } = &step.kind else {
            continue;
        };
        let kind = action.kind.as_str();
        if matches!(kind, "task.create" | "notify.role" | "channel.post") {
            needs_company = true;
        }
        let hook_action = matches!(
            kind,
            aai_automation::hooks::START_AUTOMATION | aai_automation::hooks::POST_WEBHOOK
        );
        let reason = if !hook_action && !supported.iter().any(|k| k == kind) {
            let detail = catalog.get(kind).map(|s| s.description).and_then(|d| {
                d.strip_prefix(&format!("{NOT_AVAILABLE}: "))
                    .and_then(|rest| rest.split(". ").next())
                    .map(str::to_string)
            });
            Some(match detail {
                Some(d) => format!("{NOT_AVAILABLE}: {d}."),
                None => format!("{NOT_AVAILABLE}."),
            })
        } else if kind == "employee.assign" {
            match action.params.get("strategy").and_then(Value::as_str) {
                Some(s) if s != "explicit" => Some(format!(
                    "{NOT_AVAILABLE}: automatic assignment (\"{s}\"); an automation can only assign a named employee."
                )),
                _ => None,
            }
        } else {
            None
        };
        if let Some(reason) = reason {
            unavailable.push(UnavailableStep {
                step: if step.name.is_empty() {
                    step.id.clone()
                } else {
                    step.name.clone()
                },
                action: kind.to_string(),
                reason,
            });
        }
    }
    Availability {
        unavailable,
        trigger_note: trigger_note(&spec.trigger),
        needs_company,
    }
}

fn trigger_note(trigger: &Trigger) -> Option<String> {
    match trigger {
        // Sent by the repository tick and the git service.
        t if GitHubEvent::of(t).is_some() || OwnerEvent::of(t).is_some() => None,
        Trigger::Event { kinds, topics, .. } if kinds.is_empty() && !topics.is_empty() => {
            Some(format!(
                "Nothing in this version sends \"{}\", so this runs only when you choose Run now.",
                topics.join("\", \"")
            ))
        }
        Trigger::Webhook { .. } => Some(
            "This version does not receive webhooks, so this runs only when you choose Run now."
                .into(),
        ),
        _ => None,
    }
}

/// A plain description of when a workflow runs.
pub fn trigger_summary(trigger: &Trigger) -> String {
    match trigger {
        Trigger::Schedule { schedule } => schedule_summary(schedule),
        t if let Some(event) = GitHubEvent::of(t) => event.summary().into(),
        t if let Some(event) = OwnerEvent::of(t) => format!("When {}", event.label()),
        Trigger::Event { kinds, topics, .. } => {
            let mut names: Vec<String> = kinds
                .iter()
                .map(|k| {
                    serde_json::to_value(k)
                        .ok()
                        .and_then(|v| v.as_str().map(|s| s.replace('_', " ")))
                        .unwrap_or_default()
                })
                .collect();
            names.extend(topics.iter().cloned());
            format!("When {} happens", names.join(" or "))
        }
        Trigger::Webhook { .. } => "When a webhook is received".into(),
        Trigger::Manual => "Only when you choose Run now".into(),
    }
}

fn schedule_summary(s: &Schedule) -> String {
    let zone = if s.timezone == "UTC" {
        " UTC".to_string()
    } else {
        format!(" ({})", s.timezone)
    };
    match &s.spec {
        ScheduleSpec::Cron { expression } => format!("On the schedule \"{expression}\"{zone}"),
        ScheduleSpec::EveryMinutes { minutes } => format!("Every {minutes} minutes"),
        ScheduleSpec::EveryHours { hours } => format!("Every {hours} hours"),
        ScheduleSpec::DailyAt { time } => format!("Every day at {time}{zone}"),
        ScheduleSpec::Weekdays { time } => format!("Monday to Friday at {time}{zone}"),
        ScheduleSpec::Weekly { days, time } => {
            let days: Vec<String> = days
                .iter()
                .map(|d| {
                    serde_json::to_value(d)
                        .ok()
                        .and_then(|v| v.as_str().map(day_name))
                        .unwrap_or_default()
                })
                .collect();
            format!("Every {} at {time}{zone}", days.join(", "))
        }
    }
}

fn day_name(short: &str) -> String {
    match short {
        "mon" => "Monday",
        "tue" => "Tuesday",
        "wed" => "Wednesday",
        "thu" => "Thursday",
        "fri" => "Friday",
        "sat" => "Saturday",
        "sun" => "Sunday",
        other => other,
    }
    .to_string()
}

/// The application's own starters: only actions with a real service behind them.
pub fn app_templates() -> Vec<WorkflowTemplate> {
    vec![
        app_template(
            "weekly-status-task",
            "reporting",
            "Every Monday morning a task to summarise last week's work is added to the company's board, and you are told.",
            WorkflowSpec::new(
                "Weekly status task",
                Trigger::Schedule {
                    schedule: Schedule::new(ScheduleSpec::Weekly {
                        days: vec![Weekday::Mon],
                        time: "09:00".into(),
                    }),
                },
                vec![
                    Step::action(
                        "create",
                        "task.create",
                        json!({
                            "title": "Weekly status summary",
                            "description": "Summarise what the company finished last week, what is in progress and what is blocked.",
                            "status": "ready"
                        }),
                    )
                    .named("Add the task")
                    .then("notify"),
                    Step::action(
                        "notify",
                        "notify.owner",
                        json!({
                            "title": "Weekly status task added",
                            "body": "A task to summarise last week's work is on the board, ready to be assigned.",
                            "task_id": "{{ steps.create.output.task_id }}"
                        }),
                    )
                    .named("Tell the owner"),
                ],
            ),
        ),
        app_template(
            "weekday-review-reminder",
            "operations",
            "Every weekday morning you get a reminder to look at work waiting for your review.",
            WorkflowSpec::new(
                "Morning review reminder",
                Trigger::Schedule {
                    schedule: Schedule::new(ScheduleSpec::Weekdays {
                        time: "09:00".into(),
                    }),
                },
                vec![
                    Step::action(
                        "notify",
                        "notify.owner",
                        json!({
                            "title": "Work may be waiting for your review",
                            "body": "Open Reviews to check finished work and decide on held actions."
                        }),
                    )
                    .named("Remind the owner"),
                ],
            ),
        ),
    ]
}

fn app_template(
    key: &str,
    category: &str,
    description: &str,
    spec: WorkflowSpec,
) -> WorkflowTemplate {
    let mut spec = spec;
    spec.description = description.to_string();
    WorkflowTemplate {
        key: format!("{APP_TEMPLATE_PREFIX}{key}"),
        name: spec.name.clone(),
        description: description.to_string(),
        category: category.to_string(),
        spec,
    }
}

/// Every template of the gallery: the application's own first.
pub fn all_templates() -> Vec<WorkflowTemplate> {
    let mut all = app_templates();
    all.extend(aai_automation::templates::all());
    all
}

pub fn template(key: &str) -> Option<WorkflowTemplate> {
    all_templates().into_iter().find(|t| t.key == key)
}

/// `spec`'s schedule in the owner's time zone. Templates are written in UTC;
/// "09:00" should mean nine in the morning where the owner is.
pub fn localise(spec: &mut WorkflowSpec, timezone: Option<&str>) -> Result<(), String> {
    let Some(tz) = timezone.map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(());
    };
    if let Trigger::Schedule { schedule } = &mut spec.trigger {
        let mut local = schedule.clone();
        local.timezone = tz.to_string();
        local
            .compile()
            .map_err(|e| format!("the time zone \"{tz}\" is not usable: {e}"))?;
        *schedule = local;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_application_templates_can_run_everything_they_contain() {
        for t in app_templates() {
            let a = availability(&t.spec);
            assert!(a.runnable(), "{}: {:?}", t.key, a.unavailable);
            assert!(a.trigger_note.is_none(), "{}", t.key);
        }
    }

    #[test]
    fn steps_without_a_service_are_named_and_never_runnable() {
        let research = template("morning-industry-research").unwrap();
        let a = availability(&research.spec);
        assert!(!a.runnable());
        assert_eq!(a.unavailable[0].action, "agent.run");
        assert!(a.unavailable[0].reason.starts_with(NOT_AVAILABLE));

        // Supported actions, but automatic assignment and a signal nothing sends.
        let issue = template("github-issue-to-task").unwrap();
        let a = availability(&issue.spec);
        assert_eq!(a.unavailable.len(), 1, "{:?}", a.unavailable);
        assert_eq!(a.unavailable[0].action, "employee.assign");
        assert!(a.trigger_note.unwrap().contains("github.issue.opened"));
        assert!(a.needs_company);
    }

    #[test]
    fn the_opened_pull_request_hook_has_a_sender() {
        assert_eq!(trigger_note(&OwnerEvent::PrOpened.trigger()), None);
    }

    #[test]
    fn every_template_key_is_unique_and_resolvable() {
        let all = all_templates();
        for t in &all {
            assert_eq!(
                all.iter().filter(|o| o.key == t.key).count(),
                1,
                "{}",
                t.key
            );
            assert!(template(&t.key).is_some());
        }
    }

    #[test]
    fn schedules_move_to_the_owners_time_zone_and_bad_zones_are_refused() {
        let mut spec = template("app-weekday-review-reminder").unwrap().spec;
        localise(&mut spec, Some("Europe/Warsaw")).unwrap();
        assert_eq!(
            trigger_summary(&spec.trigger),
            "Monday to Friday at 09:00 (Europe/Warsaw)"
        );
        assert!(localise(&mut spec, Some("Mars/Olympus")).is_err());
        let weekly = template("app-weekly-status-task").unwrap().spec;
        assert_eq!(
            trigger_summary(&weekly.trigger),
            "Every Monday at 09:00 UTC"
        );
    }
}
