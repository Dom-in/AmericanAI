//! No-route explanations.

use super::*;

#[test]
fn no_route_explains_which_filters_removed_everything() {
    let a = account(ProviderKind::Custom, "A");
    let mut cooling = account(ProviderKind::Custom, "Cooling");
    let until = chrono::DateTime::parse_from_rfc3339("2030-01-01T14:32:10Z")
        .unwrap()
        .with_timezone(&Utc);
    cooling.health = AccountHealth {
        status: HealthStatus::Unavailable,
        unavailable_until: Some(until),
        ..Default::default()
    };
    let blind = |id: &str| with_vision(model(&a, id), Support::No);
    let seeing = |id: &str| with_vision(model(&cooling, id), Support::Yes);
    let mut snap = snapshot(
        vec![a.clone(), cooling.clone()],
        vec![
            blind("b1"),
            seeing("c1"),
            blind("b2"),
            seeing("c2"),
            blind("b3"),
        ],
    );
    snap.now = until - Duration::minutes(5);

    let err = select(&vision_request(), &snap)
        .into_candidates()
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "no model can serve this request: 3 models excluded: no vision support; 2 excluded: account in cooldown until 14:32 UTC"
    );
    assert_eq!(
        err.reason_counts(),
        vec![
            ("no vision support".to_string(), 3),
            ("account in cooldown until 14:32 UTC".to_string(), 2)
        ]
    );
    assert_eq!(err.exclusions.len(), 5);
    assert_eq!(err.exclusions[1].account_name, "Cooling");
}

#[test]
fn no_route_with_an_empty_registry_says_so() {
    let err = select(&text_request(), &snapshot(vec![], vec![]))
        .into_candidates()
        .unwrap_err();
    assert!(
        err.to_string().contains("no models are registered"),
        "{err}"
    );
    let one = NoRoute {
        exclusions: vec![Exclusion {
            account_id: AccountId::new(),
            model_id: "m".into(),
            account_name: "A".into(),
            reason: ExclusionReason::ModelDisabled,
        }],
    };
    assert_eq!(
        one.to_string(),
        "no model can serve this request: 1 model excluded: model disabled by user"
    );
}

#[test]
fn permanent_reasons_are_reported_before_temporary_ones() {
    let mut cooling = account(ProviderKind::Custom, "Cooling");
    cooling.health.unavailable_until = Some(aai_core::now() + Duration::hours(1));
    let snap = snapshot(
        vec![cooling.clone()],
        vec![with_vision(model(&cooling, "blind"), Support::No)],
    );
    let sel = select(&vision_request(), &snap);
    assert_eq!(
        reason_of(&sel, "blind"),
        &ExclusionReason::MissingCapability {
            capability: Capability::Vision
        },
        "waiting for the cooldown would not help"
    );
}
