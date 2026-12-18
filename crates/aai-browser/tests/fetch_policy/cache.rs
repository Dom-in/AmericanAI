//! The response cache and per-scope domain rules.

use super::*;

#[derive(Clone, Default)]
struct CacheState {
    hits: Arc<AtomicUsize>,
    conditional: Arc<AtomicUsize>,
}

async fn cache_server() -> (String, CacheState) {
    let state = CacheState::default();
    let app = Router::new()
        .route(
            "/etag",
            get(
                |State(s): State<CacheState>, headers: HeaderMap| async move {
                    s.hits.fetch_add(1, Ordering::SeqCst);
                    if headers
                        .get(header::IF_NONE_MATCH)
                        .is_some_and(|v| v == "\"v1\"")
                    {
                        s.conditional.fetch_add(1, Ordering::SeqCst);
                        return StatusCode::NOT_MODIFIED.into_response();
                    }
                    (
                        [
                            (header::CONTENT_TYPE, "text/html"),
                            (header::ETAG, "\"v1\""),
                        ],
                        "<p>versioned</p>",
                    )
                        .into_response()
                },
            ),
        )
        .route(
            "/changing",
            get(
                |State(s): State<CacheState>, headers: HeaderMap| async move {
                    let n = s.hits.fetch_add(1, Ordering::SeqCst);
                    if headers.get(header::IF_MODIFIED_SINCE).is_some() {
                        s.conditional.fetch_add(1, Ordering::SeqCst);
                    }
                    (
                        [
                            (header::CONTENT_TYPE, "text/plain"),
                            (header::LAST_MODIFIED, "Wed, 16 Dec 2026 10:00:00 GMT"),
                        ],
                        format!("version {n}"),
                    )
                },
            ),
        )
        .route(
            "/plain",
            get(|State(s): State<CacheState>| async move {
                let n = s.hits.fetch_add(1, Ordering::SeqCst);
                ([(header::CONTENT_TYPE, "text/plain")], format!("hit {n}"))
            }),
        )
        .route(
            "/no-store",
            get(|State(s): State<CacheState>| async move {
                let n = s.hits.fetch_add(1, Ordering::SeqCst);
                (
                    [
                        (header::CONTENT_TYPE, "text/plain"),
                        (header::CACHE_CONTROL, "no-store"),
                    ],
                    format!("hit {n}"),
                )
            }),
        )
        .with_state(state.clone());
    (serve(app).await, state)
}

#[tokio::test]
async fn fresh_cache_entries_are_served_without_a_request() {
    let (base, state) = cache_server().await;
    let svc = service(test_config()).await;
    let first = svc
        .fetch(&ctx(), &FetchRequest::new(format!("{base}/plain")))
        .await
        .unwrap();
    // Same canonical URL: fragment and tracking parameters do not matter.
    let second = svc
        .fetch(
            &ctx(),
            &FetchRequest::new(format!("{base}/plain?utm_source=news#frag")),
        )
        .await
        .unwrap();
    assert_eq!(state.hits.load(Ordering::SeqCst), 1);
    assert_eq!(first.provenance.cache, CacheStatus::Miss);
    assert_eq!(second.provenance.cache, CacheStatus::Hit);
    assert!(second.provenance.cache_hit);
    assert_eq!(second.text, "hit 0");
    assert_eq!(
        second.provenance.content_hash,
        first.provenance.content_hash
    );
    assert_eq!(
        second.provenance.fetched_at.timestamp_micros(),
        first.provenance.fetched_at.timestamp_micros(),
        "provenance keeps the original fetch time"
    );
    assert_eq!(second.provenance.robots, RobotsOutcome::NotConsulted);
    let audit = svc.audit_recent(1).await.unwrap();
    assert_eq!(audit[0].outcome, AuditOutcome::CacheHit);
    assert!(
        audit[0]
            .decisions
            .iter()
            .any(|d| d.check == "cache" && d.outcome == "hit")
    );

    // Bypass: a real request, and the stored copy is left alone.
    let mut bypass = FetchRequest::new(format!("{base}/plain"));
    bypass.bypass_cache = true;
    let third = svc.fetch(&ctx(), &bypass).await.unwrap();
    assert_eq!(third.text, "hit 1");
    assert_eq!(third.provenance.cache, CacheStatus::Bypassed);
    assert_eq!(
        svc.fetch(&ctx(), &FetchRequest::new(format!("{base}/plain")))
            .await
            .unwrap()
            .text,
        "hit 0"
    );

    // no-store responses are never stored.
    svc.fetch(&ctx(), &FetchRequest::new(format!("{base}/no-store")))
        .await
        .unwrap();
    let again = svc
        .fetch(&ctx(), &FetchRequest::new(format!("{base}/no-store")))
        .await
        .unwrap();
    assert_eq!(again.provenance.cache, CacheStatus::Miss);
    assert_eq!(again.text, "hit 3");

    assert_eq!(svc.clear_cache().await.unwrap(), 1);
    assert_eq!(
        svc.fetch(&ctx(), &FetchRequest::new(format!("{base}/plain")))
            .await
            .unwrap()
            .provenance
            .cache,
        CacheStatus::Miss
    );
}

#[tokio::test]
async fn a_cached_copy_does_not_bypass_a_domain_rule_added_later() {
    let (base, state) = cache_server().await;
    let svc = service(test_config()).await;
    svc.fetch(&ctx(), &FetchRequest::new(format!("{base}/plain")))
        .await
        .unwrap();
    svc.add_domain_rule(
        RuleScope::Global,
        "*.example.org",
        RuleAction::Allow,
        "user",
    )
    .await
    .unwrap();
    let err = svc
        .fetch(&ctx(), &FetchRequest::new(format!("{base}/plain")))
        .await
        .unwrap_err();
    assert!(matches!(err, BrowserError::DomainDenied { .. }), "{err:?}");
    assert_eq!(state.hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn expired_entries_are_revalidated_with_conditional_requests() {
    let (base, state) = cache_server().await;
    let mut cfg = test_config();
    cfg.cache.ttl = Duration::ZERO;
    let svc = service(cfg).await;

    let first = svc
        .fetch(&ctx(), &FetchRequest::new(format!("{base}/etag")))
        .await
        .unwrap();
    assert_eq!(first.provenance.cache, CacheStatus::Miss);
    assert_eq!(
        state.conditional.load(Ordering::SeqCst),
        0,
        "no validator on a first fetch"
    );
    let second = svc
        .fetch(&ctx(), &FetchRequest::new(format!("{base}/etag")))
        .await
        .unwrap();
    assert_eq!(state.hits.load(Ordering::SeqCst), 2, "the origin was asked");
    assert_eq!(
        state.conditional.load(Ordering::SeqCst),
        1,
        "with If-None-Match"
    );
    assert_eq!(second.provenance.cache, CacheStatus::Revalidated);
    assert!(second.provenance.cache_hit);
    assert_eq!(second.text, "versioned");
    assert_eq!(
        second.provenance.content_hash,
        first.provenance.content_hash
    );
    assert_eq!(
        second.provenance.robots,
        RobotsOutcome::Allowed,
        "a request was made, so robots.txt applied"
    );
    let audit = svc.audit_recent(1).await.unwrap();
    assert!(
        audit[0]
            .decisions
            .iter()
            .any(|d| d.check == "cache" && d.outcome == "revalidated")
    );

    // The origin ignores the validator and sends a new body: the new body wins.
    state.hits.store(0, Ordering::SeqCst);
    state.conditional.store(0, Ordering::SeqCst);
    assert_eq!(
        svc.fetch(&ctx(), &FetchRequest::new(format!("{base}/changing")))
            .await
            .unwrap()
            .text,
        "version 0"
    );
    assert_eq!(state.conditional.load(Ordering::SeqCst), 0);
    let changed = svc
        .fetch(&ctx(), &FetchRequest::new(format!("{base}/changing")))
        .await
        .unwrap();
    assert_eq!(
        state.conditional.load(Ordering::SeqCst),
        1,
        "If-Modified-Since was sent"
    );
    assert_eq!(changed.text, "version 1");
    assert_eq!(changed.provenance.cache, CacheStatus::Miss);
}

#[tokio::test]
async fn domain_rules_apply_per_scope() {
    let base = serve(Router::new().fallback(|| async { html("ok") })).await;
    let resolver = MapResolver::new(&[
        ("docs.test", "127.0.0.1"),
        ("news.test", "127.0.0.1"),
        ("sub.news.test", "127.0.0.1"),
    ]);
    let db = Db::open_in_memory().await.unwrap();
    let svc = BrowserService::builder(db, EventBus::new(16), test_config())
        .resolver(resolver)
        .build()
        .unwrap();
    let port = base.rsplit(':').next().unwrap().to_string();
    let url = |host: &str| FetchRequest::new(format!("http://{host}:{port}/"));

    svc.add_domain_rule(
        RuleScope::Employee("e1".into()),
        "*.news.test",
        RuleAction::Deny,
        "user",
    )
    .await
    .unwrap();
    assert!(svc.fetch(&ctx(), &url("news.test")).await.is_ok());
    assert!(matches!(
        svc.fetch(&ctx(), &url("sub.news.test")).await,
        Err(BrowserError::DomainDenied { .. })
    ));
    // A different employee of the same company is not affected.
    let other = RequestContext::new("employee:e2", Scope::employee("c1", "e2"));
    assert!(svc.fetch(&other, &url("sub.news.test")).await.is_ok());

    // A company allowlist confines everyone in the company.
    let rule = svc
        .add_domain_rule(
            RuleScope::Company("c1".into()),
            "docs.test",
            RuleAction::Allow,
            "user",
        )
        .await
        .unwrap();
    assert!(svc.fetch(&other, &url("docs.test")).await.is_ok());
    assert!(matches!(
        svc.fetch(&other, &url("news.test")).await,
        Err(BrowserError::DomainDenied { .. })
    ));
    assert_eq!(svc.list_domain_rules().await.unwrap().len(), 2);
    assert!(svc.remove_domain_rule(&rule.id).await.unwrap());
    assert!(svc.fetch(&other, &url("news.test")).await.is_ok());

    // No rule can open what the network policy closes.
    svc.add_domain_rule(
        RuleScope::Global,
        "metadata.google.internal",
        RuleAction::Allow,
        "user",
    )
    .await
    .unwrap();
    let err = svc
        .fetch(
            &other,
            &FetchRequest::new("http://metadata.google.internal/"),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            BrowserError::Blocked {
                reason: BlockReason::CloudMetadata,
                ..
            }
        ),
        "{err:?}"
    );
}
