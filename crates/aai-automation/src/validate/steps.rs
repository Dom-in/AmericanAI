//! Per-step checks: ids, exits, actions, conditions and templates.

use super::*;

pub(super) fn check_steps(r: &mut Report, spec: &WorkflowSpec, catalog: &ActionCatalog) {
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
                if_unanswered,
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
                if *if_unanswered == IfUnanswered::Remind
                    && timeout_secs.is_none_or(|s| s < MIN_REMIND_SECS)
                {
                    r.error(
                        format!("{at}.timeout_secs"),
                        "invalid_reminder",
                        format!(
                            "reminders need an interval of at least {} minutes",
                            MIN_REMIND_SECS / 60
                        ),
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
