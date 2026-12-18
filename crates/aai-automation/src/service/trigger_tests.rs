use super::*;

#[test]
fn finds_uuids_anywhere_in_a_payload_but_stays_bounded() {
    let id = uuid::Uuid::now_v7().to_string();
    let payload = json!({"a": [{"deep": {"run": id.to_uppercase()}}], "b": "not-a-uuid", "c": 5});
    let mut out = Vec::new();
    uuid_strings(&payload, &mut out, 0);
    assert_eq!(out, vec![id.clone()]);

    let many = Value::Array((0..1000).map(|_| Value::String(id.clone())).collect());
    let mut out = Vec::new();
    uuid_strings(&many, &mut out, 0);
    assert_eq!(out.len(), MAX_PAYLOAD_IDS);
}

#[test]
fn signals_and_events_match_by_kind_or_topic() {
    let s = Incoming::from_signal(&Signal::new("build.failed", Value::Null));
    assert!(s.matches(&[], &["build.failed".to_string()]));
    assert!(!s.matches(&[EventKind::TaskCreated], &["build.passed".to_string()]));
    let e = Incoming::from_event(&Event::new(EventKind::TaskCreated, "t", Value::Null));
    assert!(e.matches(&[EventKind::TaskCreated], &[]));
    assert!(
        e.matches(&[], &["task_created".to_string()]),
        "bus events can also be matched by their snake_case name"
    );
    assert!(!e.matches(&[EventKind::TaskAssigned], &[]));
}
