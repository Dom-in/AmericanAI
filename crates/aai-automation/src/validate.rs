//! Save-time validation of workflow definitions.
//!
//! [`validate`] never stops at the first problem: an editor wants to underline
//! everything that is wrong at once. Problems carry a location (`path`), a
//! stable machine-readable `code` and a human message. Only problems of
//! [`Severity::Error`] prevent saving; warnings are advice.

use crate::action::ActionCatalog;
use crate::condition::Condition;
use crate::model::{IfUnanswered, SCHEMA_VERSION, StepKind, Trigger, WorkflowSpec};
use crate::path::Path;
use crate::template;
use crate::webhook::token_is_well_formed;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod graph;
mod steps;
use graph::*;
use steps::*;

/// Most steps a single workflow may have.
pub const MAX_STEPS: usize = 200;
/// Shortest interval between reminders of one unanswered approval.
pub const MIN_REMIND_SECS: u64 = 15 * 60;
const MAX_NAME_LEN: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationProblem {
    pub severity: Severity,
    /// Where: `name`, `trigger.schedule`, `steps[notify].action.params.title`, ...
    pub path: String,
    /// Stable identifier of the kind of problem, e.g. `unknown_action`.
    pub code: String,
    pub message: String,
}

/// True when nothing in `problems` prevents saving.
pub fn is_acceptable(problems: &[ValidationProblem]) -> bool {
    problems.iter().all(|p| p.severity != Severity::Error)
}

struct Report(Vec<ValidationProblem>);

impl Report {
    fn error(&mut self, path: impl Into<String>, code: &str, message: impl Into<String>) {
        self.0.push(ValidationProblem {
            severity: Severity::Error,
            path: path.into(),
            code: code.into(),
            message: message.into(),
        });
    }

    fn warning(&mut self, path: impl Into<String>, code: &str, message: impl Into<String>) {
        self.0.push(ValidationProblem {
            severity: Severity::Warning,
            path: path.into(),
            code: code.into(),
            message: message.into(),
        });
    }
}

/// Which documents a condition or template can read, and so which path roots are legal.
#[derive(Clone, Copy)]
enum Scope {
    /// Event-trigger filter: evaluated before any run exists.
    EventFilter,
    /// Inside a run.
    Run,
    /// Inside a run, with the candidate event of a wait-for-event step.
    RunWithEvent,
}

impl Scope {
    fn roots(self) -> &'static [&'static str] {
        match self {
            Scope::EventFilter => &["event", "payload"],
            Scope::Run => &["trigger", "payload", "steps", "run", "workflow", "check"],
            Scope::RunWithEvent => &[
                "trigger", "payload", "steps", "run", "workflow", "check", "event",
            ],
        }
    }
}

/// Check a definition against the action catalog. Returns every problem found.
pub fn validate(spec: &WorkflowSpec, catalog: &ActionCatalog) -> Vec<ValidationProblem> {
    let mut r = Report(Vec::new());

    if spec.schema_version != SCHEMA_VERSION {
        r.error(
            "schema_version",
            "unsupported_schema",
            format!(
                "schema version {} is not supported (expected {SCHEMA_VERSION})",
                spec.schema_version
            ),
        );
    }
    if spec.name.trim().is_empty() {
        r.error("name", "empty_name", "the workflow needs a name");
    } else if spec.name.chars().count() > MAX_NAME_LEN {
        r.error(
            "name",
            "name_too_long",
            format!("the name is longer than {MAX_NAME_LEN} characters"),
        );
    }
    if spec.max_runs_per_hour == Some(0) {
        r.error(
            "max_runs_per_hour",
            "invalid_limit",
            "a limit of 0 runs per hour would never run; disable the workflow instead",
        );
    }
    if spec.max_runs_per_day == Some(0) {
        r.error(
            "max_runs_per_day",
            "invalid_limit",
            "a limit of 0 runs per day would never run; disable the workflow instead",
        );
    }
    if spec.run_timeout_secs == Some(0) {
        r.error(
            "run_timeout_secs",
            "invalid_timeout",
            "the run timeout must be at least one second",
        );
    }
    check_retry(&mut r, "retry", &spec.retry);
    if spec.max_model_runs_per_day == Some(0) {
        r.error(
            "max_model_runs_per_day",
            "invalid_limit",
            "a limit of 0 model runs per day would never run; disable the workflow instead",
        );
    }
    if let Some(model) = &spec.preferred_model
        && (model.trim().is_empty() || model.chars().count() > 200)
    {
        r.error(
            "preferred_model",
            "invalid_model",
            "the preferred model must be a model id of at most 200 characters",
        );
    }
    if let Some(check) = &spec.pre_check {
        r.0.extend(crate::precheck::validate(check, &spec.trigger));
    }

    check_trigger(&mut r, &spec.trigger);
    check_steps(&mut r, spec, catalog);
    r.0
}

fn check_retry(r: &mut Report, path: &str, retry: &crate::model::RetryPolicy) {
    if retry.max_attempts == 0 {
        r.error(
            format!("{path}.max_attempts"),
            "invalid_retry",
            "max_attempts must be at least 1",
        );
    } else if retry.max_attempts > 50 {
        r.error(
            format!("{path}.max_attempts"),
            "invalid_retry",
            "max_attempts must not exceed 50",
        );
    }
    if !retry.multiplier.is_finite() || retry.multiplier < 1.0 {
        r.error(
            format!("{path}.multiplier"),
            "invalid_retry",
            "multiplier must be a number of at least 1",
        );
    }
    if !retry.jitter.is_finite() || !(0.0..=1.0).contains(&retry.jitter) {
        r.error(
            format!("{path}.jitter"),
            "invalid_retry",
            "jitter must be between 0 and 1",
        );
    }
    if retry.max_delay_secs < retry.initial_delay_secs {
        r.error(
            format!("{path}.max_delay_secs"),
            "invalid_retry",
            "max_delay_secs must not be smaller than initial_delay_secs",
        );
    }
}

fn check_trigger(r: &mut Report, trigger: &Trigger) {
    match trigger {
        Trigger::Schedule { schedule } => {
            if let Err(e) = schedule.compile() {
                r.error("trigger.schedule", "invalid_schedule", e.to_string());
            }
        }
        Trigger::Event {
            kinds,
            topics,
            filter,
        } => {
            if kinds.is_empty() && topics.is_empty() {
                r.error(
                    "trigger",
                    "no_event_selected",
                    "choose at least one event kind or topic",
                );
            }
            check_topics(r, "trigger.topics", topics);
            check_condition(
                r,
                "trigger.filter",
                filter,
                Scope::EventFilter,
                &BTreeSet::new(),
            );
        }
        Trigger::Webhook { token, secret_ref } => {
            if !token_is_well_formed(token) {
                r.error("trigger.token", "invalid_webhook_token", "the webhook token must be at least 32 characters of letters, digits, '-' or '_'");
            }
            match secret_ref {
                Some(s) if s.trim().is_empty() => r.error(
                    "trigger.secret_ref",
                    "invalid_secret_ref",
                    "the secret reference is empty",
                ),
                Some(_) => {}
                None => r.warning(
                    "trigger.secret_ref",
                    "unsigned_webhook",
                    "without a signing secret anyone who learns the URL can start this workflow",
                ),
            }
        }
        Trigger::Manual => {}
    }
}

fn check_topics(r: &mut Report, path: &str, topics: &[String]) {
    for (i, t) in topics.iter().enumerate() {
        if t.trim().is_empty() || t.len() > 100 || t.chars().any(char::is_whitespace) {
            r.error(
                format!("{path}[{i}]"),
                "invalid_topic",
                "a topic is 1-100 characters without whitespace",
            );
        }
    }
}

fn id_is_well_formed(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn check_path(r: &mut Report, at: &str, path: &Path, scope: Scope, ids: &BTreeSet<&str>) {
    let root = path.root();
    if !scope.roots().contains(&root) {
        r.error(
            at,
            "unknown_root",
            format!(
                "`{path}` cannot be resolved: paths start with one of {}",
                scope.roots().join(", ")
            ),
        );
        return;
    }
    if root == "steps" {
        match path.key_at(1) {
            Some(id) if ids.contains(id) => {}
            Some(id) => r.error(
                at,
                "unknown_step",
                format!("`{path}` refers to a step '{id}' that does not exist"),
            ),
            None => r.error(
                at,
                "unknown_step",
                format!("`{path}` must name a step: steps.<id>.output"),
            ),
        }
    }
}

fn check_condition(
    r: &mut Report,
    at: &str,
    condition: &Condition,
    scope: Scope,
    ids: &BTreeSet<&str>,
) {
    match condition.parse() {
        Err(e) => r.error(at, "invalid_condition", e.to_string()),
        Ok(expr) => {
            for problem in expr.type_problems() {
                r.error(at, "condition_type", problem);
            }
            for path in expr.paths() {
                check_path(r, at, path, scope, ids);
            }
        }
    }
}

fn check_templates(r: &mut Report, at: &str, value: &serde_json::Value, ids: &BTreeSet<&str>) {
    let (found, errors) = template::scan(value);
    for e in errors {
        r.error(at, "invalid_template", e.to_string());
    }
    for f in found {
        check_path(
            r,
            &format!("{at}{}", f.at.trim_start_matches('$')),
            &f.path,
            Scope::Run,
            ids,
        );
    }
}

#[cfg(test)]
#[path = "validate_tests.rs"]
mod tests;
