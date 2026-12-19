use super::*;
use serde_json::json;

fn schema() -> Value {
    json!({
        "type": "object",
        "required": ["title", "priority"],
        "additionalProperties": false,
        "properties": {
            "title": {"type": "string"},
            "priority": {"type": "string", "enum": ["low", "high"]},
            "estimate": {"type": "number"},
            "count": {"type": "integer"},
            "labels": {"type": "array", "items": {"type": "string"}},
            "assignee": {"type": ["string", "null"]},
            "meta": {"type": "object", "required": ["source"], "properties": {"source": {"type": "string"}}}
        }
    })
}

#[test]
fn valid_params_pass() {
    let p = json!({"title": "t", "priority": "high", "estimate": 3, "count": 2, "labels": ["a"], "assignee": null, "meta": {"source": "x"}});
    assert!(ActionCatalog::check_params(&schema(), &p).is_empty());
}

#[test]
fn every_problem_is_reported_with_its_location() {
    let p = json!({"priority": "urgent", "estimate": "big", "count": 1.5, "labels": ["a", 2], "meta": {}, "extra": 1});
    let got = ActionCatalog::check_params(&schema(), &p);
    let mut at: Vec<&str> = got.iter().map(|(a, _)| a.as_str()).collect();
    at.sort_unstable();
    assert_eq!(
        at,
        [
            "$.count",
            "$.estimate",
            "$.extra",
            "$.labels[1]",
            "$.meta.source",
            "$.priority",
            "$.title"
        ]
    );
}

#[test]
fn missing_params_object_still_enforces_required() {
    let got = ActionCatalog::check_params(&schema(), &Value::Null);
    assert_eq!(got.len(), 2);
    let got = ActionCatalog::check_params(&schema(), &json!("not an object"));
    assert_eq!(
        got,
        vec![("$".to_string(), "expected object, found string".to_string())]
    );
}

#[test]
fn templated_strings_satisfy_any_type() {
    let p = json!({"title": "{{ payload.title }}", "priority": "{{ payload.p }}", "estimate": "{{ payload.n }}", "labels": "{{ payload.labels }}"});
    assert!(ActionCatalog::check_params(&schema(), &p).is_empty());
}

#[test]
fn catalog_registers_lists_and_defaults_to_non_idempotent() {
    let c = ActionCatalog::new();
    c.register(ActionSpec::new("task.create", "Create a task").idempotent(true))
        .register(ActionSpec::new("email.send", "Send mail").risk(RiskLevel::High));
    assert_eq!(
        c.list().iter().map(|s| s.kind.as_str()).collect::<Vec<_>>(),
        ["email.send", "task.create"]
    );
    assert!(c.is_idempotent("task.create"));
    assert!(!c.is_idempotent("email.send"));
    assert!(!c.is_idempotent("never.registered"));
    assert!(
        c.clone().get("email.send").is_some(),
        "clones share the registry"
    );
}
