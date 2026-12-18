use super::*;

#[test]
fn failure_classes_mirror_the_gateway() {
    assert_eq!(
        FailureClass::of(Some("rate_limited")),
        FailureClass::Transient
    );
    assert_eq!(
        FailureClass::of(Some("quota_exhausted")),
        FailureClass::AccountUnavailable
    );
    assert_eq!(
        FailureClass::of(Some("context_too_long")),
        FailureClass::ModelIncompatible
    );
    assert_eq!(FailureClass::of(Some("decode")), FailureClass::Fatal);
    assert_eq!(
        FailureClass::of(Some("something_new")),
        FailureClass::Unclassified
    );
    assert_eq!(FailureClass::of(None), FailureClass::Unclassified);
}

#[test]
fn empty_aggregate_has_no_derived_figures() {
    let f = Agg::default().figures();
    assert_eq!(f.requests.value, Some(0));
    assert_eq!(f.cost_usd.value, None);
    assert_eq!(f.input_tokens.value, None);
    assert_eq!(f.error_rate.value, None);
}

#[test]
fn all_failed_requests_leave_cost_unknown_with_a_true_reason() {
    let a = Agg {
        requests: 3,
        ..Agg::default()
    };
    let f = a.figures();
    assert_eq!(f.cost_usd.value, None);
    assert!(
        f.cost_usd
            .unknown_reason()
            .is_some_and(|r| r.contains("all 3 request(s)"))
    );
    assert_eq!(f.error_rate.value, Some(1.0));
}

#[test]
fn scope_only_joins_what_the_filter_needs() {
    let r = TimeRange::new(
        DateTime::<Utc>::UNIX_EPOCH,
        DateTime::<Utc>::UNIX_EPOCH + chrono::Duration::days(1),
        crate::range::UtcOffset::UTC,
    )
    .unwrap();
    let plain = usage_scope(&Filter::default(), &r, Joins::default());
    assert!(!plain.text().contains("JOIN"));
    let f = Filter {
        provider: Some("anthropic".into()),
        ..Filter::default()
    };
    let s = usage_scope(&f, &r, Joins::default());
    assert!(s.text().contains("JOIN provider_accounts") && !s.text().contains("JOIN tasks"));
}
