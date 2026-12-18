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
