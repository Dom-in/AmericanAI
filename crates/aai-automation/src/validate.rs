//! Save-time validation of workflow definitions.
//!
//! [`validate`] never stops at the first problem: an editor wants to underline
//! everything that is wrong at once. Problems carry a location (`path`), a
//! stable machine-readable `code` and a human message. Only problems of
//! [`Severity::Error`] prevent saving; warnings are advice.

use crate::action::ActionCatalog;
use crate::condition::Condition;
use crate::model::{SCHEMA_VERSION, StepKind, Trigger, WorkflowSpec};
use crate::path::Path;
use crate::template;
use crate::webhook::token_is_well_formed;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Most steps a single workflow may have.
pub const MAX_STEPS: usize = 200;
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

fn check_steps(r: &mut Report, spec: &WorkflowSpec, catalog: &ActionCatalog) {
    if spec.steps.is_empty() {
        r.error("steps", "no_steps", "the workflow has no steps");
        return;
    }
    if spec.steps.len() > MAX_STEPS {
        r.error(
            "steps",
            "too_many_steps",
            format!("a workflow may have at most {MAX_STEPS} steps"),
        );
    }

    let mut ids = BTreeSet::new();
    for step in &spec.steps {
        if !id_is_well_formed(&step.id) {
            r.error(
                format!("steps[{}].id", step.id),
                "invalid_step_id",
                "step ids are 1-64 letters, digits, '_' or '-'",
            );
        }
        if !ids.insert(step.id.as_str()) {
            r.error(
                format!("steps[{}].id", step.id),
                "duplicate_step_id",
                format!("more than one step has the id '{}'", step.id),
            );
        }
    }
    if !ids.contains(spec.entry.as_str()) {
        r.error(
            "entry",
            "unknown_entry",
            format!("the entry step '{}' does not exist", spec.entry),
        );
    }

    for step in &spec.steps {
        let at = format!("steps[{}]", step.id);
        for (label, target) in step.exits() {
            if let Some(t) = target
                && !ids.contains(t)
            {
                let field = serde_json::to_value(label)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default();
                r.error(
                    format!("{at}.{field}"),
                    "unknown_step",
                    format!("refers to a step '{t}' that does not exist"),
                );
            }
        }
        if matches!(step.kind, StepKind::Branch { .. } | StepKind::Stop { .. })
            && step.next.is_some()
        {
            r.error(
                format!("{at}.next"),
                "unused_next",
                format!("a {} step does not use `next`", step.kind.name()),
            );
        }

        match &step.kind {
            StepKind::Action {
                action,
                retry,
                timeout_secs,
            } => {
                if let Some(retry) = retry {
                    check_retry(r, &format!("{at}.retry"), retry);
                }
                if *timeout_secs == Some(0) {
                    r.error(
                        format!("{at}.timeout_secs"),
                        "invalid_timeout",
                        "the timeout must be at least one second",
                    );
                }
                match catalog.get(&action.kind) {
                    None => r.error(
                        format!("{at}.action.kind"),
                        "unknown_action",
                        format!("there is no action called '{}'", action.kind),
                    ),
                    Some(spec) => {
                        for (loc, message) in
                            ActionCatalog::check_params(&spec.params_schema, &action.params)
                        {
                            r.error(
                                format!("{at}.action.params{}", loc.trim_start_matches('$')),
                                "invalid_params",
                                message,
                            );
                        }
                    }
                }
                check_templates(r, &format!("{at}.action.params"), &action.params, &ids);
            }
            StepKind::Branch { condition, .. } => {
                if condition.is_always() {
                    r.warning(
                        format!("{at}.condition"),
                        "empty_condition",
                        "an empty condition is always true",
                    );
                }
                check_condition(r, &format!("{at}.condition"), condition, Scope::Run, &ids);
            }
            StepKind::Delay { seconds } => {
                if *seconds > 366 * 86_400 {
                    r.error(
                        format!("{at}.seconds"),
                        "invalid_delay",
                        "a delay may not exceed one year",
                    );
                }
            }
            StepKind::WaitUntil { at: when } => {
                if template::is_templated(when) {
                    check_templates(
                        r,
                        &format!("{at}.at"),
                        &serde_json::Value::String(when.clone()),
                        &ids,
                    );
                } else if chrono::DateTime::parse_from_rfc3339(when.trim()).is_err() {
                    r.error(format!("{at}.at"), "invalid_timestamp", "must be an RFC 3339 timestamp (2026-12-31T09:00:00Z) or a {{ placeholder }}");
                }
            }
            StepKind::WaitForEvent {
                kinds,
                topics,
                filter,
                timeout_secs,
                ..
            } => {
                if kinds.is_empty() && topics.is_empty() {
                    r.error(
                        at.clone(),
                        "no_event_selected",
                        "choose at least one event kind or topic to wait for",
                    );
                }
                check_topics(r, &format!("{at}.topics"), topics);
                if *timeout_secs == 0 {
                    r.error(
                        format!("{at}.timeout_secs"),
                        "invalid_timeout",
                        "waiting for an event needs a timeout of at least one second",
                    );
                }
                check_condition(
                    r,
                    &format!("{at}.filter"),
                    filter,
                    Scope::RunWithEvent,
                    &ids,
                );
            }
            StepKind::Approval {
                prompt,
                timeout_secs,
                ..
            } => {
                if prompt.trim().is_empty() {
                    r.error(
                        format!("{at}.prompt"),
                        "empty_prompt",
                        "say what is being approved",
                    );
                }
                if *timeout_secs == Some(0) {
                    r.error(
                        format!("{at}.timeout_secs"),
                        "invalid_timeout",
                        "the timeout must be at least one second",
                    );
                }
                check_templates(
                    r,
                    &format!("{at}.prompt"),
                    &serde_json::Value::String(prompt.clone()),
                    &ids,
                );
            }
            StepKind::Stop { .. } => {}
        }
    }

    check_graph(r, spec);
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

/// Cycles and unreachable steps.
fn check_graph(r: &mut Report, spec: &WorkflowSpec) {
    let graph: BTreeMap<&str, Vec<&str>> = spec
        .steps
        .iter()
        .map(|s| {
            (
                s.id.as_str(),
                s.exits().into_iter().filter_map(|(_, t)| t).collect(),
            )
        })
        .collect();

    // Iterative three-colour depth-first search from every node, so cycles in
    // unreachable parts are found too.
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        InProgress,
        Done,
    }
    let mut marks: BTreeMap<&str, Mark> = BTreeMap::new();
    let mut cyclic: BTreeSet<&str> = BTreeSet::new();
    for start in graph.keys().copied() {
        if marks.contains_key(start) {
            continue;
        }
        let mut stack: Vec<(&str, usize)> = vec![(start, 0)];
        marks.insert(start, Mark::InProgress);
        while let Some((node, next_child)) = stack.last().copied() {
            let children = graph.get(node).map(Vec::as_slice).unwrap_or_default();
            match children.get(next_child) {
                Some(child) => {
                    if let Some(top) = stack.last_mut() {
                        top.1 += 1;
                    }
                    match marks.get(child) {
                        Some(Mark::InProgress) => {
                            cyclic.insert(child);
                        }
                        Some(Mark::Done) => {}
                        None if graph.contains_key(child) => {
                            marks.insert(child, Mark::InProgress);
                            stack.push((child, 0));
                        }
                        None => {}
                    }
                }
                None => {
                    marks.insert(node, Mark::Done);
                    stack.pop();
                }
            }
        }
    }
    for id in &cyclic {
        r.error(
            format!("steps[{id}]"),
            "cycle",
            format!("step '{id}' can be reached from itself; loops inside a run are not supported"),
        );
    }

    let mut reachable: BTreeSet<&str> = BTreeSet::new();
    let mut todo = vec![spec.entry.as_str()];
    while let Some(id) = todo.pop() {
        if graph.contains_key(id) && reachable.insert(id) {
            todo.extend(graph.get(id).into_iter().flatten().copied());
        }
    }
    if graph.contains_key(spec.entry.as_str()) {
        for id in graph.keys().filter(|id| !reachable.contains(**id)) {
            r.warning(
                format!("steps[{id}]"),
                "unreachable",
                format!("step '{id}' is never reached from the entry step"),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::ActionSpec;
    use crate::model::{RetryPolicy, Step, StopOutcome};
    use crate::schedule::Schedule;
    use serde_json::json;

    fn catalog() -> ActionCatalog {
        let c = ActionCatalog::new();
        c.register(ActionSpec::new("task.create", "Create a task").schema(json!({
            "type": "object", "required": ["title"], "properties": {"title": {"type": "string"}, "priority": {"type": "integer"}}
        })));
        c.register(ActionSpec::new("notify.owner", "Notify"));
        c
    }

    fn codes(problems: &[ValidationProblem]) -> Vec<(&str, &str)> {
        problems
            .iter()
            .map(|p| (p.code.as_str(), p.path.as_str()))
            .collect()
    }

    fn good() -> WorkflowSpec {
        WorkflowSpec::new(
            "Issue triage",
            Trigger::Event {
                kinds: vec![],
                topics: vec!["github.issue.opened".into()],
                filter: r#"payload.action == "opened""#.into(),
            },
            vec![
                Step::new(
                    "is-bug",
                    StepKind::Branch {
                        condition: r#"payload.labels contains "bug""#.into(),
                        then: Some("create".into()),
                        otherwise: None,
                    },
                ),
                Step::action(
                    "create",
                    "task.create",
                    json!({"title": "{{ payload.title }}", "priority": 2}),
                )
                .then("notify"),
                Step::action(
                    "notify",
                    "notify.owner",
                    json!({"task": "{{ steps.create.output.id }}"}),
                ),
            ],
        )
    }

    #[test]
    fn a_sound_definition_has_no_problems() {
        assert_eq!(validate(&good(), &catalog()), vec![]);
    }

    #[test]
    fn all_problems_are_returned_at_once() {
        let mut spec = good();
        spec.name = "  ".into();
        spec.entry = "nowhere".into();
        spec.max_runs_per_hour = Some(0);
        spec.retry = RetryPolicy {
            max_attempts: 0,
            multiplier: 0.5,
            jitter: 2.0,
            initial_delay_secs: 10,
            max_delay_secs: 1,
        };
        spec.trigger = Trigger::Schedule {
            schedule: Schedule::cron("61 * * * *"),
        };
        spec.steps = vec![
            Step::action("create", "task.create", json!({"priority": "high", "note": "{{ steps.ghost.output }} {{ secrets.key }}", "bad": "{{ broken"}))
                .then("missing"),
            Step::action("create", "does.not.exist", json!({})),
            Step::new("bad id!", StepKind::Branch { condition: "payload.x ==".into(), then: None, otherwise: None }).then("create"),
            Step::new("wait", StepKind::WaitForEvent { kinds: vec![], topics: vec![], filter: "nope.x == 1".into(), timeout_secs: 0, on_timeout: None }),
            Step::new("when", StepKind::WaitUntil { at: "tomorrow".into() }),
            Step::new("ok", StepKind::Approval { prompt: "".into(), timeout_secs: Some(0), on_reject: None }),
        ];
        let problems = validate(&spec, &catalog());
        let got: BTreeSet<&str> = problems.iter().map(|p| p.code.as_str()).collect();
        for code in [
            "empty_name",
            "unknown_entry",
            "invalid_limit",
            "invalid_retry",
            "invalid_schedule",
            "duplicate_step_id",
            "invalid_step_id",
            "unknown_step",
            "unknown_action",
            "invalid_params",
            "invalid_template",
            "unknown_root",
            "invalid_condition",
            "unused_next",
            "no_event_selected",
            "invalid_timeout",
            "invalid_timestamp",
            "empty_prompt",
        ] {
            assert!(
                got.contains(code),
                "expected a `{code}` problem in {problems:#?}"
            );
        }
        assert!(!is_acceptable(&problems));
        // Locations are specific enough to point at a field.
        let c = codes(&problems);
        assert!(c.contains(&("invalid_params", "steps[create].action.params.title")));
        assert!(c.contains(&("invalid_params", "steps[create].action.params.priority")));
        assert!(c.contains(&("unknown_step", "steps[create].next")));
        assert!(c.contains(&("unknown_step", "steps[create].action.params.note")));
        assert!(c.contains(&("unknown_root", "steps[create].action.params.note")));
        assert_eq!(
            c.iter()
                .filter(|(code, _)| *code == "invalid_retry")
                .count(),
            4
        );
    }

    #[test]
    fn cycles_are_errors_and_unreachable_steps_are_warnings() {
        let mut spec = good();
        spec.steps = vec![
            Step::action("a", "notify.owner", json!({})).then("b"),
            Step::action("b", "notify.owner", json!({})).then("c"),
            Step::action("c", "notify.owner", json!({})).then("a"),
            Step::action("island", "notify.owner", json!({})),
        ];
        spec.entry = "a".into();
        let problems = validate(&spec, &catalog());
        assert!(
            problems
                .iter()
                .any(|p| p.code == "cycle" && p.severity == Severity::Error)
        );
        let unreachable: Vec<_> = problems
            .iter()
            .filter(|p| p.code == "unreachable")
            .collect();
        assert_eq!(unreachable.len(), 1);
        assert_eq!(unreachable[0].path, "steps[island]");
        assert_eq!(unreachable[0].severity, Severity::Warning);

        // A step pointing at itself is the smallest cycle.
        spec.steps = vec![Step::action("a", "notify.owner", json!({})).then("a")];
        assert!(
            validate(&spec, &catalog())
                .iter()
                .any(|p| p.code == "cycle")
        );

        // A diamond is not a cycle.
        spec.steps = vec![
            Step::new(
                "a",
                StepKind::Branch {
                    condition: "payload.x == 1".into(),
                    then: Some("b".into()),
                    otherwise: Some("c".into()),
                },
            ),
            Step::action("b", "notify.owner", json!({})).then("d"),
            Step::action("c", "notify.owner", json!({})).then("d"),
            Step::new(
                "d",
                StepKind::Stop {
                    outcome: StopOutcome::Silent,
                    message: String::new(),
                },
            ),
        ];
        assert_eq!(validate(&spec, &catalog()), vec![]);
    }

    #[test]
    fn warnings_alone_do_not_block_saving() {
        let mut spec = good();
        spec.trigger = Trigger::Webhook {
            token: "a".repeat(40),
            secret_ref: None,
        };
        let problems = validate(&spec, &catalog());
        assert_eq!(
            codes(&problems),
            [("unsigned_webhook", "trigger.secret_ref")]
        );
        assert!(is_acceptable(&problems));

        spec.trigger = Trigger::Webhook {
            token: "short".into(),
            secret_ref: Some(" ".into()),
        };
        let problems = validate(&spec, &catalog());
        assert_eq!(
            codes(&problems),
            [
                ("invalid_webhook_token", "trigger.token"),
                ("invalid_secret_ref", "trigger.secret_ref")
            ]
        );
    }

    #[test]
    fn event_filters_may_only_read_the_event() {
        let mut spec = good();
        spec.trigger = Trigger::Event {
            kinds: vec![aai_core::EventKind::TaskCreated],
            topics: vec![],
            filter: "steps.create.output.id == 1".into(),
        };
        assert_eq!(
            codes(&validate(&spec, &catalog())),
            [("unknown_root", "trigger.filter")]
        );
        spec.trigger = Trigger::Event {
            kinds: vec![],
            topics: vec![],
            filter: Condition::always(),
        };
        assert_eq!(
            codes(&validate(&spec, &catalog())),
            [("no_event_selected", "trigger")]
        );
    }

    #[test]
    fn statically_pointless_conditions_are_flagged() {
        let mut spec = good();
        spec.steps[0] = Step::new(
            "is-bug",
            StepKind::Branch {
                condition: r#"payload.n > "x" and 5"#.into(),
                then: Some("create".into()),
                otherwise: None,
            },
        );
        let problems = validate(&spec, &catalog());
        assert!(problems.iter().all(|p| p.code == "condition_type"));
        assert_eq!(problems.len(), 1, "{problems:?}");
    }
}
