//! Bundle text is untrusted: everything malformed, oversized or of an
//! unknown version is rejected before anything looks at its content.

mod common;

use aai_bundle::model::{
    AutomationDef, CompanyDef, DepartmentDef, EmployeeDef, McpServerDef, McpTransportDef,
    ModelHintsDef, OriginDef, PolicyDef, ValueDef,
};
use aai_bundle::{
    BUNDLE_FORMAT, BUNDLE_SCHEMA_VERSION, Bundle, BundleError, Limits, Payload, parse_bundle,
    to_json,
};
use aai_core::{ApprovalPolicy, RiskLevel};
use aai_org::RoleKind;
use serde_json::{Value, json};

fn employee(key: &str, manager: Option<&str>) -> EmployeeDef {
    EmployeeDef {
        key: key.into(),
        department: None,
        manager: manager.map(Into::into),
        name: format!("Person {key}"),
        title: "Worker".into(),
        role_kind: RoleKind::Manager,
        description: String::new(),
        communication_style: String::new(),
        traits: vec![],
        proficiencies: vec![],
        responsibilities: vec![],
        tool_permissions: vec![],
        decision_authority: RiskLevel::Low,
        approval_policy: None,
        dotted_line_departments: vec![],
        model_hints: ModelHintsDef {
            preferred_tier: 3,
            requires_tools: true,
            requires_vision: false,
            requires_long_context: false,
            preferred_models: vec![],
            max_cost_per_task_usd: None,
            allow_local_only: false,
        },
        origin: Some(OriginDef::NoPackage),
    }
}

fn valid() -> Bundle {
    let payload = Payload {
        company: CompanyDef {
            name: "Small Co".into(),
            description: String::new(),
            mission: String::new(),
            monthly_budget_usd: None,
            policy: PolicyDef {
                max_employees: 10,
                max_employees_per_department: 5,
                recruitment_requires_approval: true,
                max_concurrent_working: 2,
                allowed_tools: vec![],
                approval_policy: ApprovalPolicy::AskForHighRisk,
            },
        },
        departments: vec![DepartmentDef {
            key: "d1".into(),
            parent: None,
            name: "Ops".into(),
            description: String::new(),
            head: Some("e1".into()),
        }],
        employees: vec![employee("e1", None), employee("e2", Some("e1"))],
        skills: vec![],
        automations: vec![],
        mcp_servers: vec![],
        documents: vec![],
        placeholders: vec![],
    };
    Bundle {
        format: BUNDLE_FORMAT.into(),
        schema_version: BUNDLE_SCHEMA_VERSION,
        exported_at: aai_core::now(),
        generator: "test".into(),
        integrity: Some(aai_bundle::integrity::integrity_for(&payload).unwrap()),
        payload,
    }
}

fn text_of(b: &Bundle) -> String {
    to_json(b).unwrap()
}

fn rejects(text: &str, needle: &str) {
    match parse_bundle(text, &Limits::default()) {
        Err(BundleError::Rejected(msg)) => {
            assert!(msg.contains(needle), "{msg:?} lacks {needle:?}")
        }
        other => panic!("expected rejection containing {needle:?}, got {other:?}"),
    }
}

/// Edit the JSON, dropping the digest so the edit itself is what is judged.
fn edited(f: impl FnOnce(&mut Value)) -> String {
    let mut v: Value = serde_json::to_value(valid()).unwrap();
    v["integrity"] = Value::Null;
    f(&mut v);
    v.to_string()
}

/// Edit the payload in code, with a fresh digest.
fn rebuilt(f: impl FnOnce(&mut Payload)) -> String {
    let mut b = valid();
    f(&mut b.payload);
    b.integrity = Some(aai_bundle::integrity::integrity_for(&b.payload).unwrap());
    text_of(&b)
}

#[test]
fn the_valid_fixture_parses() {
    let b = parse_bundle(&text_of(&valid()), &Limits::default()).expect("valid");
    assert_eq!(b.payload.employees.len(), 2);
}

#[test]
fn not_json_or_not_a_bundle() {
    rejects("{ this is not json", "not valid JSON");
    rejects("[1, 2, 3]", "JSON object");
    rejects(
        &edited(|v| v["format"] = json!("someone.else")),
        "not an AmericanAI company bundle",
    );
    rejects(
        &edited(|v| drop(v.as_object_mut().unwrap().remove("format"))),
        "not an AmericanAI",
    );
}

#[test]
fn unknown_schema_versions_are_rejected() {
    rejects(
        &edited(|v| v["schema_version"] = json!(2)),
        "schema version 2 is not supported",
    );
    rejects(
        &edited(|v| v["schema_version"] = json!(0)),
        "schema version 0",
    );
    rejects(
        &edited(|v| v["schema_version"] = json!("1")),
        "schema_version is missing",
    );
    rejects(
        &edited(|v| drop(v.as_object_mut().unwrap().remove("schema_version"))),
        "missing",
    );
}

#[test]
fn unknown_fields_are_rejected() {
    rejects(&edited(|v| v["extra"] = json!(true)), "unknown field");
    rejects(
        &edited(|v| v["payload"]["employees"][0]["account_id"] = json!("x")),
        "unknown field",
    );
    rejects(
        &edited(|v| v["payload"]["memory"] = json!([])),
        "unknown field",
    );
}

#[test]
fn size_count_and_length_limits() {
    let text = text_of(&valid());
    let tiny = Limits {
        max_bundle_bytes: 100,
        ..Limits::default()
    };
    assert!(
        matches!(parse_bundle(&text, &tiny), Err(BundleError::Rejected(m)) if m.contains("bytes"))
    );
    let few = Limits {
        max_employees: 1,
        ..Limits::default()
    };
    assert!(
        matches!(parse_bundle(&text, &few), Err(BundleError::Rejected(m)) if m.contains("2 employees"))
    );
    rejects(
        &rebuilt(|p| p.company.name = "x".repeat(201)),
        "longer than 200",
    );
    rejects(
        &rebuilt(|p| p.employees[0].description = "y".repeat(20_001)),
        "longer than 20000",
    );
    rejects(
        &rebuilt(|p| p.employees[0].name = "bad\u{0007}name".into()),
        "control characters",
    );
    rejects(
        &rebuilt(|p| p.employees[0].traits = vec!["t".into(); 300]),
        "300 entries",
    );
    rejects(
        &rebuilt(|p| p.company.monthly_budget_usd = Some(-5.0)),
        "non-negative",
    );
    rejects(
        &rebuilt(|p| p.company.name = "  ".into()),
        "company name is empty",
    );
}

#[test]
fn broken_references_and_cycles() {
    rejects(
        &rebuilt(|p| p.employees[1].manager = Some("e9".into())),
        "unknown \"e9\"",
    );
    rejects(
        &rebuilt(|p| p.departments[0].head = Some("nobody".into())),
        "unknown",
    );
    rejects(
        &rebuilt(|p| p.employees[1].key = "e1".into()),
        "used more than once",
    );
    rejects(
        &rebuilt(|p| p.employees[0].key = "bad key!".into()),
        "invalid key",
    );
    rejects(
        &rebuilt(|p| p.employees[0].manager = Some("e2".into())),
        "cycle",
    );
    rejects(
        &rebuilt(|p| {
            p.departments.push(DepartmentDef {
                key: "d2".into(),
                parent: Some("d1".into()),
                name: "Sub".into(),
                description: String::new(),
                head: None,
            });
            p.departments[0].parent = Some("d2".into());
        }),
        "cycle",
    );
}

#[test]
fn automation_and_mcp_placeholders_must_resolve() {
    let automation = |spec: Value| AutomationDef {
        key: "a1".into(),
        name: "Auto".into(),
        spec,
    };
    rejects(
        &rebuilt(|p| {
            p.automations
                .push(automation(json!({"x": "<<aai-fill:a1.p1>>"})))
        }),
        "unknown \"a1.p1\"",
    );
    rejects(
        &rebuilt(|p| {
            p.automations
                .push(automation(json!({"x": "<<aai-ref:e7>>"})))
        }),
        "unknown \"e7\"",
    );
    rejects(
        &rebuilt(|p| {
            p.automations
                .push(automation(json!({"x": "see <<aai-fill:z>> here"})))
        }),
        "malformed placeholder",
    );
    rejects(
        &rebuilt(|p| p.automations.push(automation(json!([1, 2])))),
        "JSON object",
    );
    let mut deep = json!("leaf");
    for _ in 0..40 {
        deep = json!({ "n": deep });
    }
    rejects(
        &rebuilt(|p| p.automations.push(automation(deep))),
        "nested more than",
    );
    rejects(
        &rebuilt(|p| {
            p.mcp_servers.push(McpServerDef {
                key: "m1".into(),
                name: "S".into(),
                transport: McpTransportDef::Http {
                    url: ValueDef::Fill("m1.p1".into()),
                    headers: vec![],
                    bearer_token: None,
                },
                employees: vec![],
            })
        }),
        "unknown \"m1.p1\"",
    );
}

#[tokio::test]
async fn preview_revalidates_bundles_built_in_code() {
    let dst = common::Install::new().await;
    let mut wrong_version = valid();
    wrong_version.schema_version = 99;
    let err = dst.bundle.preview(wrong_version).await.unwrap_err();
    assert!(matches!(err, BundleError::Rejected(_)), "{err}");

    let mut cyclic = valid();
    cyclic.payload.employees[0].manager = Some("e2".into());
    cyclic.integrity = None;
    let err = dst.bundle.preview(cyclic).await.unwrap_err();
    assert!(err.to_string().contains("cycle"), "{err}");
    assert!(dst.org.list_companies().await.unwrap().is_empty());
}
