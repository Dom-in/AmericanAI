use super::*;

#[test]
fn spec_tolerates_the_empty_default_column_value() {
    let spec: TaskSpec = serde_json::from_str("{}").unwrap();
    assert_eq!(spec, TaskSpec::default());
}

#[test]
fn result_json_uses_snake_case_enums() {
    let r = TaskResult {
        summary: "done".into(),
        evidence: vec![Evidence {
            criterion_index: Some(0),
            kind: EvidenceKind::Measurement,
            description: "p95 under 100ms".into(),
            passed: true,
            verified_by: None,
            reference: None,
        }],
        failure: Some(FailureInfo {
            category: FailureCategory::Environment,
            message: "disk full".into(),
        }),
        ..Default::default()
    };
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["evidence"][0]["kind"], "measurement");
    assert_eq!(v["failure"]["category"], "environment");
    assert_eq!(serde_json::from_value::<TaskResult>(v).unwrap(), r);
}
