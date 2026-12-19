use super::*;
use serde_json::json;

fn doc() -> Value {
    json!({
        "trigger": {"kind": "event"},
        "payload": {
            "action": "opened",
            "number": 42,
            "ratio": 0.5,
            "draft": false,
            "urgent": true,
            "title": "Crash on startup",
            "labels": ["bug", "p1"],
            "nums": [1, 2.0, 3],
            "user": {"login": "octo", "site_admin": null},
            "empty": "",
            "when": "2026-12-17T09:00:00Z"
        },
        "steps": {"build-it": {"output": {"exit_code": 1, "log": "error: linker failed"}}}
    })
}

fn t(src: &str) -> bool {
    Expr::parse(src)
        .unwrap_or_else(|e| panic!("{src}: {e}"))
        .eval(&doc())
}

#[test]
fn equality_and_inequality() {
    assert!(t(r#"payload.action == "opened""#));
    assert!(t("payload.action == 'opened'"));
    assert!(!t(r#"payload.action == "closed""#));
    assert!(t(r#"payload.action != "closed""#));
    assert!(t("payload.number == 42"));
    assert!(t("payload.number == 42.0"));
    assert!(t("payload.draft == false"));
    assert!(t("payload.user.site_admin == null"));
    assert!(t(r#"payload.labels == ["bug", "p1"]"#));
    assert!(t("payload.nums == [1, 2, 3]"));
    assert!(t(r#""a" == "a""#));
}

#[test]
fn ordering() {
    assert!(t("payload.number > 41"));
    assert!(t("payload.number >= 42"));
    assert!(t("payload.number < 42.5"));
    assert!(t("payload.number <= 42"));
    assert!(!t("payload.number < 42"));
    assert!(t("payload.ratio < 1"));
    assert!(t("-1 < payload.ratio"));
    assert!(t(r#"payload.when > "2026-01-01T00:00:00Z""#));
    assert!(t("1e3 > payload.number"));
}

#[test]
fn string_and_collection_operators() {
    assert!(t(r#"payload.title contains "Crash""#));
    assert!(!t(r#"payload.title contains "crash""#));
    assert!(t(r#"payload.title starts_with "Crash""#));
    assert!(t(r#"payload.title ends_with "startup""#));
    assert!(t(r#"payload.labels contains "bug""#));
    assert!(!t(r#"payload.labels contains "feature""#));
    assert!(t("payload.nums contains 2"));
    assert!(t(r#"payload.user contains "login""#));
    assert!(t(r#"payload.action in ["opened", "reopened"]"#));
    assert!(!t(r#"payload.action in ["closed"]"#));
    assert!(t(r#""bug" in payload.labels"#));
    assert!(t(r#""ash" in payload.title"#));
    assert!(!t("payload.action in []"));
    assert!(t(r#"steps.build-it.output.log contains "linker""#));
}

#[test]
fn exists_and_boolean_logic() {
    assert!(t("exists(payload.user.login)"));
    assert!(
        t("exists(payload.user.site_admin)"),
        "present-but-null exists"
    );
    assert!(!t("exists(payload.user.email)"));
    assert!(t("not exists(payload.user.email)"));
    assert!(t("payload.urgent"));
    assert!(!t("payload.draft"));
    assert!(t("!payload.draft && payload.urgent"));
    assert!(t(
        r#"payload.action == "opened" and (payload.labels contains "bug" or payload.labels contains "security")"#
    ));
    assert!(t(
        r#"payload.action == "closed" or payload.number > 40 and payload.urgent"#
    ));
    assert!(!t(
        r#"(payload.action == "closed" or payload.number > 40) and payload.draft"#
    ));
    assert!(t("not not payload.urgent"));
    assert!(t("true or false"));
    assert!(t("(payload.number > 1) == true"));
}

#[test]
fn missing_fields_never_panic_and_are_false_or_null() {
    assert!(!t("payload.nope > 1"));
    assert!(!t("payload.nope < 1"));
    assert!(!t(r#"payload.nope contains "x""#));
    assert!(!t(r#"payload.nope starts_with "x""#));
    assert!(!t(r#""x" in payload.nope"#));
    assert!(!t("payload.nope"));
    assert!(t("not payload.nope"));
    assert!(t("payload.nope == null"));
    assert!(!t("payload.nope != null"));
    assert!(t(r#"payload.nope != "x""#));
    assert!(!t("payload.a.b.c.d[3].e == 1"));
    assert!(!t("payload.labels[10] == \"bug\""));
}

#[test]
fn type_mismatches_are_false_not_errors() {
    assert!(!t(r#"payload.number == "42""#), "no string/number coercion");
    assert!(t(r#"payload.number != "42""#));
    assert!(!t(r#"payload.number > "41""#));
    assert!(!t(r#"payload.title > 3"#));
    assert!(!t("payload.labels > 1"));
    assert!(!t("payload.user < payload.user"));
    assert!(!t("payload.number contains 4"));
    assert!(!t(r#"payload.number starts_with "4""#));
    assert!(!t(r#"payload.draft in "false""#));
    assert!(!t("payload.title"), "a non-boolean is not truthy");
    assert!(!t("payload.number and payload.urgent"));
    assert!(!t("null > null"));
    assert!(!t("true > false"));
}

#[test]
fn evaluation_against_non_object_documents_is_safe() {
    for d in [Value::Null, json!(5), json!("s"), json!([1, 2])] {
        assert!(!Expr::parse("payload.x == 1").unwrap().eval(&d));
        assert!(Expr::parse("payload.x == null").unwrap().eval(&d));
    }
}

#[test]
fn syntax_errors_are_reported_with_a_position() {
    let cases = [
        "",
        "payload.a ==",
        "== 1",
        "payload.a = 1",
        "payload.a == 1 == 2",
        "(payload.a == 1",
        "payload.a == 1)",
        "payload.a and",
        "payload.a == [payload.b]",
        "payload.a == [1,",
        "exists(1)",
        "exists payload.a",
        "payload.a == \"unterminated",
        "payload.a == 12abc",
        "payload.a @ 3",
        "payload.a + 1 == 2",
        "system(\"rm -rf /\")",
        "payload.a; drop",
        "payload..a == 1",
        "len(payload.a) > 1",
        "payload.a == - ",
    ];
    for src in cases {
        assert!(Expr::parse(src).is_err(), "{src:?} should not parse");
    }
    let e = Expr::parse("payload.a == 1 )").unwrap_err();
    assert_eq!(e.position, 15);
}

#[test]
fn hostile_input_is_bounded() {
    let deep = format!("{}true{}", "(".repeat(1500), ")".repeat(1500));
    assert!(Expr::parse(&deep).is_err());
    let nots = format!("{} true", "not ".repeat(200));
    assert!(Expr::parse(&nots).is_err());
    let long = format!("payload.a == \"{}\"", "x".repeat(MAX_SOURCE_LEN));
    assert!(Expr::parse(&long).is_err());
    // Just inside the limits still works.
    let ok = format!("{}true{}", "(".repeat(20), ")".repeat(20));
    assert!(Expr::parse(&ok).unwrap().eval(&Value::Null));
}

#[test]
fn empty_condition_is_always_true_but_garbage_is_an_error() {
    assert!(Condition::always().eval(&Value::Null).unwrap());
    assert!(Condition::new("   ").eval(&Value::Null).unwrap());
    assert!(Condition::new("payload ==").eval(&Value::Null).is_err());
}

#[test]
fn paths_and_static_type_problems() {
    let e =
        Expr::parse(r#"payload.a == 1 and (exists(steps.x.output) or trigger.kind in ["event"])"#)
            .unwrap();
    assert_eq!(
        e.paths().iter().map(|p| p.to_string()).collect::<Vec<_>>(),
        ["payload.a", "steps.x.output", "trigger.kind"]
    );
    assert!(e.type_problems().is_empty());

    for bad in [
        "5",
        r#""yes""#,
        "payload.a > true",
        r#"1 < "2""#,
        "payload.a starts_with 3",
        "5 contains 1",
        "payload.a in 7",
        "payload.a == 1 and null",
    ] {
        assert!(
            !Expr::parse(bad).unwrap().type_problems().is_empty(),
            "{bad:?} should be flagged"
        );
    }
}

#[test]
fn ast_serialises_for_editors() {
    let e = Expr::parse("payload.n > 1").unwrap();
    let j = serde_json::to_value(&e).unwrap();
    assert_eq!(
        j,
        json!({"node": "compare", "op": "gt", "left": {"node": "field", "path": "payload.n"}, "right": {"node": "literal", "value": 1}})
    );
    assert_eq!(serde_json::from_value::<Expr>(j).unwrap(), e);
}
