//! Starter workflows, defined as data.
//!
//! Templates reference action kinds by name only. Whether those actions exist
//! is decided by the application's [`ActionCatalog`](crate::ActionCatalog):
//! `AutomationService::create_from_template` validates the template against
//! the live catalog, so a missing action is a clear validation error at
//! creation time, never a workflow that breaks when it first runs.
//!
//! [`suggested_actions`] lists the action kinds the templates use, with
//! parameter schemas, as the contract an application implements to support
//! all of them.
//!
//! GitHub, build and device happenings have no `EventKind`; the templates
//! listen for them as signal topics (`AutomationService::on_signal`):
//! `github.issue.opened`, `github.pull_request.opened`, `build.failed`,
//! `device.reconnected`. The expected payload fields are visible in each
//! template's parameters.

use crate::action::ActionSpec;
use crate::model::{
    ConcurrencyPolicy, RetryPolicy, Step, StepKind, StopOutcome, Trigger, WorkflowSpec,
};
use crate::schedule::{MissedRunPolicy, Schedule, ScheduleSpec};
use aai_core::{EventKind, RiskLevel};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowTemplate {
    /// Stable identifier, e.g. `morning-industry-research`.
    pub key: String,
    pub name: String,
    pub description: String,
    /// Grouping for a template gallery: `research`, `reporting`, `development`, `operations`.
    pub category: String,
    pub spec: WorkflowSpec,
}

impl WorkflowTemplate {
    /// Action kinds this template needs in the catalog.
    pub fn required_actions(&self) -> BTreeSet<String> {
        self.spec
            .steps
            .iter()
            .filter_map(|s| match &s.kind {
                StepKind::Action { action, .. } => Some(action.kind.clone()),
                _ => None,
            })
            .collect()
    }
}

fn template(key: &str, category: &str, description: &str, spec: WorkflowSpec) -> WorkflowTemplate {
    let mut spec = spec;
    spec.description = description.to_string();
    // A template is never live on arrival: whoever adds it switches it on
    // after looking at it.
    spec.enabled = false;
    WorkflowTemplate {
        key: key.to_string(),
        name: spec.name.clone(),
        description: description.to_string(),
        category: category.to_string(),
        spec,
    }
}

fn topic(name: &str, filter: &str) -> Trigger {
    Trigger::Event {
        kinds: vec![],
        topics: vec![name.to_string()],
        filter: filter.into(),
    }
}

/// All built-in templates.
pub fn all() -> Vec<WorkflowTemplate> {
    vec![
        template(
            "morning-industry-research",
            "research",
            "Every weekday morning an employee researches industry news. If nothing noteworthy turned up the run ends silently; otherwise the owner gets a summary.",
            WorkflowSpec::new(
                "Morning industry research",
                Trigger::Schedule {
                    schedule: Schedule::new(ScheduleSpec::Weekdays { time: "08:00".into() }).on_missed(MissedRunPolicy::RunOnce),
                },
                vec![
                    Step::action(
                        "research",
                        "agent.run",
                        json!({
                            "role": "researcher",
                            "instructions": "Research today's news relevant to our industry. Report only what is new and noteworthy; if there is nothing, say there is nothing to report.",
                            "allow_nothing_to_report": true
                        }),
                    )
                    .named("Research industry news")
                    .then("notify"),
                    Step::action("notify", "notify.owner", json!({"title": "Morning industry research", "body": "{{ steps.research.output.summary }}"})).named("Send the summary"),
                ],
            ),
        ),
        template(
            "evening-project-report",
            "reporting",
            "Every evening a status report across active projects is generated and sent to the owner.",
            WorkflowSpec::new(
                "Evening project report",
                Trigger::Schedule { schedule: Schedule::daily_at("18:00").on_missed(MissedRunPolicy::Skip) },
                vec![
                    Step::action("report", "report.generate", json!({"kind": "project_status", "period": "day"})).named("Generate the report").then("notify"),
                    Step::action("notify", "notify.owner", json!({"title": "Evening project report", "body": "{{ steps.report.output.summary }}", "report_id": "{{ steps.report.output.report_id? }}"}))
                        .named("Send the report"),
                ],
            ),
        ),
        template(
            "github-issue-to-task",
            "development",
            "When a GitHub issue is opened, create a task for it and assign an employee.",
            WorkflowSpec::new(
                "New GitHub issue: create task and assign",
                topic("github.issue.opened", ""),
                vec![
                    Step::action(
                        "create-task",
                        "task.create",
                        json!({
                            "title": "{{ payload.issue.title }}",
                            "description": "{{ payload.issue.body? }}",
                            "source_url": "{{ payload.issue.html_url? }}",
                            "labels": "{{ payload.issue.labels? }}"
                        }),
                    )
                    .named("Create a task")
                    .then("assign"),
                    Step::action("assign", "employee.assign", json!({"task_id": "{{ steps.create-task.output.task_id }}", "strategy": "best_fit"})).named("Assign an employee"),
                ],
            ),
        ),
        template(
            "pr-opened-request-review",
            "development",
            "When a pull request is opened (and is not a draft), request a code review from an employee.",
            WorkflowSpec::new(
                "Pull request opened: request code review",
                topic("github.pull_request.opened", "payload.pull_request.draft != true"),
                vec![
                    Step::action(
                        "request-review",
                        "review.request",
                        json!({
                            "repository": "{{ payload.repository.full_name }}",
                            "pull_request": "{{ payload.pull_request.number }}",
                            "title": "{{ payload.pull_request.title? }}",
                            "url": "{{ payload.pull_request.html_url? }}"
                        }),
                    )
                    .named("Request a code review"),
                ],
            ),
        ),
        template(
            "build-failed-notify-manager",
            "development",
            "When a build fails, tell the development manager, with the branch and a link to the log.",
            WorkflowSpec::new(
                "Build failed: notify development manager",
                topic("build.failed", ""),
                vec![
                    Step::action(
                        "notify",
                        "notify.role",
                        json!({
                            "role": "development_manager",
                            "title": "Build failed on {{ payload.branch? }}",
                            "body": "{{ payload.summary? }}",
                            "url": "{{ payload.url? }}"
                        }),
                    )
                    .named("Notify the development manager"),
                ],
            ),
        ),
        template(
            "computer-reconnected-resume-tasks",
            "operations",
            "When a paired computer reconnects, resume the tasks that were waiting for it. The owner hears about it only if something was resumed.",
            {
                let mut spec = WorkflowSpec::new(
                    "Computer reconnected: resume eligible tasks",
                    topic("device.reconnected", ""),
                    vec![
                        Step::action("resume", "tasks.resume_eligible", json!({"device_id": "{{ payload.device_id }}"})).named("Resume eligible tasks").then("anything-resumed"),
                        Step::new(
                            "anything-resumed",
                            StepKind::Branch { condition: "steps.resume.output.resumed > 0".into(), then: Some("notify".into()), otherwise: Some("quiet".into()) },
                        )
                        .named("Was anything resumed?"),
                        Step::action("notify", "notify.owner", json!({"title": "Tasks resumed", "body": "{{ steps.resume.output.resumed }} task(s) resumed after a computer reconnected."})),
                        Step::new("quiet", StepKind::Stop { outcome: StopOutcome::Silent, message: String::new() }).named("Nothing to report"),
                    ],
                );
                spec.concurrency = ConcurrencyPolicy::Queue;
                spec
            },
        ),
        template(
            "model-available-retry-queued",
            "operations",
            "When models are discovered or an account becomes healthy again, retry work that was queued for lack of a model.",
            {
                let mut spec = WorkflowSpec::new(
                    "Model became available: retry queued work",
                    Trigger::Event {
                        kinds: vec![EventKind::ModelsDiscovered, EventKind::AccountHealthChanged],
                        topics: vec![],
                        filter: r#"event.kind == "models_discovered" or payload.status == "healthy""#.into(),
                    },
                    vec![Step::action("retry", "tasks.retry_queued", json!({"account_id": "{{ payload.account_id? }}"})).named("Retry queued work")],
                );
                // Bursts of discovery events should not stack up retries.
                spec.concurrency = ConcurrencyPolicy::SkipIfRunning;
                spec.max_runs_per_hour = Some(12);
                spec
            },
        ),
        template(
            "project-completed-release-report",
            "reporting",
            "When a project is completed, prepare a release report and, after a person approves it, send it to the owner.",
            {
                let mut spec = WorkflowSpec::new(
                    "Project completed: prepare release report",
                    Trigger::Event { kinds: vec![EventKind::ProjectUpdated], topics: vec![], filter: r#"payload.status == "completed""#.into() },
                    vec![
                        Step::action("report", "report.generate", json!({"kind": "release", "project_id": "{{ payload.project_id }}"})).named("Prepare the release report").then("approve"),
                        Step::new(
                            "approve",
                            StepKind::Approval { prompt: "Send the release report for project {{ payload.project_id }}?".into(), timeout_secs: Some(7 * 86_400), on_reject: None },
                        )
                        .named("Approve the report")
                        .then("notify"),
                        Step::action("notify", "notify.owner", json!({"title": "Release report ready", "body": "{{ steps.report.output.summary }}", "report_id": "{{ steps.report.output.report_id? }}"})),
                    ],
                );
                spec.retry = RetryPolicy { max_attempts: 2, ..RetryPolicy::default() };
                spec
            },
        ),
    ]
}

pub fn get(key: &str) -> Option<WorkflowTemplate> {
    all().into_iter().find(|t| t.key == key)
}

/// The action kinds the built-in templates use, with parameter schemas.
/// An application that registers (and implements) these supports every
/// template. Risk levels and idempotency are suggestions the application
/// should review.
pub fn suggested_actions() -> Vec<ActionSpec> {
    let text = || json!({"type": "string"});
    vec![
        ActionSpec::new("agent.run", "Have an employee carry out instructions. Returns {summary}. May report that there is nothing to report.")
            .title("Run an agent")
            .schema(json!({
                "type": "object",
                "required": ["instructions"],
                "properties": {"role": text(), "employee_id": text(), "instructions": text(), "allow_nothing_to_report": {"type": "boolean"}}
            }))
            .risk(RiskLevel::Medium),
        ActionSpec::new("notify.owner", "Send a notification to the company owner.")
            .title("Notify the owner")
            .uses_model(false)
            .schema(json!({"type": "object", "required": ["title"], "properties": {"title": text(), "body": {"type": ["string", "null"]}, "report_id": {"type": ["string", "null"]}}})),
        ActionSpec::new("notify.role", "Send a notification to whoever holds a role (e.g. development_manager).")
            .title("Notify a role")
            .uses_model(false)
            .schema(json!({
                "type": "object",
                "required": ["role", "title"],
                "properties": {"role": text(), "title": text(), "body": {"type": ["string", "null"]}, "url": {"type": ["string", "null"]}}
            })),
        ActionSpec::new("report.generate", "Generate a report. Returns {report_id, summary}.")
            .title("Generate a report")
            .schema(json!({"type": "object", "required": ["kind"], "properties": {"kind": text(), "period": text(), "project_id": text()}}))
            .idempotent(true),
        ActionSpec::new("task.create", "Create a task. Returns {task_id}.")
            .title("Create a task")
            .uses_model(false)
            .schema(json!({
                "type": "object",
                "required": ["title"],
                "properties": {"title": text(), "description": {"type": ["string", "null"]}, "source_url": {"type": ["string", "null"]}, "labels": {"type": ["array", "null"]}}
            }))
            .risk(RiskLevel::Medium),
        ActionSpec::new("employee.assign", "Assign an employee to a task.")
            .title("Assign an employee")
            .uses_model(false)
            .schema(json!({"type": "object", "required": ["task_id"], "properties": {"task_id": text(), "employee_id": text(), "strategy": text()}}))
            .risk(RiskLevel::Medium)
            .idempotent(true),
        ActionSpec::new("review.request", "Ask an employee to review a pull request.")
            .title("Request a code review")
            .schema(json!({
                "type": "object",
                "required": ["repository", "pull_request"],
                "properties": {"repository": text(), "pull_request": {"type": ["integer", "string"]}, "title": {"type": ["string", "null"]}, "url": {"type": ["string", "null"]}}
            }))
            .risk(RiskLevel::Medium),
        ActionSpec::new("tasks.resume_eligible", "Resume tasks that were waiting for a device. Returns {resumed}.")
            .title("Resume eligible tasks")
            .uses_model(false)
            .schema(json!({"type": "object", "required": ["device_id"], "properties": {"device_id": text()}}))
            .risk(RiskLevel::Medium)
            .idempotent(true),
        ActionSpec::new("tasks.retry_queued", "Retry work queued for lack of an available model. Returns {retried}.")
            .title("Retry queued work")
            .uses_model(false)
            .schema(json!({"type": "object", "properties": {"account_id": {"type": ["string", "null"]}}}))
            .risk(RiskLevel::Medium)
            .idempotent(true),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::ActionCatalog;
    use crate::validate::{Severity, is_acceptable, validate};

    fn full_catalog() -> ActionCatalog {
        let c = ActionCatalog::new();
        for a in suggested_actions() {
            c.register(a);
        }
        c
    }

    #[test]
    fn the_brief_is_covered_and_keys_are_unique() {
        let keys: Vec<String> = all().into_iter().map(|t| t.key).collect();
        assert_eq!(
            keys,
            [
                "morning-industry-research",
                "evening-project-report",
                "github-issue-to-task",
                "pr-opened-request-review",
                "build-failed-notify-manager",
                "computer-reconnected-resume-tasks",
                "model-available-retry-queued",
                "project-completed-release-report",
            ]
        );
        assert!(get("github-issue-to-task").is_some());
        assert!(get("nope").is_none());
    }

    #[test]
    fn every_template_is_valid_against_the_suggested_actions() {
        let catalog = full_catalog();
        for t in all() {
            let problems = validate(&t.spec, &catalog);
            assert!(problems.is_empty(), "{}: {problems:#?}", t.key);
        }
    }

    #[test]
    fn a_missing_action_is_a_clear_validation_error() {
        let catalog = ActionCatalog::new();
        for a in suggested_actions()
            .into_iter()
            .filter(|a| a.kind != "employee.assign")
        {
            catalog.register(a);
        }
        let t = get("github-issue-to-task").unwrap();
        let problems = validate(&t.spec, &catalog);
        assert!(!is_acceptable(&problems));
        let errors: Vec<_> = problems
            .iter()
            .filter(|p| p.severity == Severity::Error)
            .collect();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].code, "unknown_action");
        assert_eq!(errors[0].path, "steps[assign].action.kind");
        assert!(errors[0].message.contains("employee.assign"));
    }

    #[test]
    fn required_actions_lists_what_a_template_needs() {
        let t = get("project-completed-release-report").unwrap();
        assert_eq!(
            t.required_actions().into_iter().collect::<Vec<_>>(),
            ["notify.owner", "report.generate"]
        );
        let used: BTreeSet<String> = all().iter().flat_map(|t| t.required_actions()).collect();
        let suggested: BTreeSet<String> = suggested_actions().into_iter().map(|a| a.kind).collect();
        assert_eq!(
            used, suggested,
            "suggested_actions() must match what the templates use"
        );
    }

    #[test]
    fn templates_survive_a_json_round_trip() {
        for t in all() {
            let json = serde_json::to_string(&t).unwrap();
            let back: WorkflowTemplate = serde_json::from_str(&json).unwrap();
            assert_eq!(back, t, "{}", t.key);
        }
    }
}
