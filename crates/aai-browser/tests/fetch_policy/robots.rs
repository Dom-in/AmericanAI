//! robots.txt handling and per-host rate limiting.

use super::*;

#[derive(Clone)]
struct RobotsState {
    status: StatusCode,
    body: &'static str,
    robots_hits: Arc<AtomicUsize>,
    page_hits: Arc<AtomicUsize>,
}

async fn robots_server(status: StatusCode, body: &'static str) -> (String, RobotsState) {
    let state = RobotsState {
        status,
        body,
        robots_hits: Arc::new(AtomicUsize::new(0)),
        page_hits: Arc::new(AtomicUsize::new(0)),
    };
    let app = Router::new()
        .route(
            "/robots.txt",
            get(|State(s): State<RobotsState>| async move {
                s.robots_hits.fetch_add(1, Ordering::SeqCst);
                (s.status, [(header::CONTENT_TYPE, "text/plain")], s.body)
            }),
        )
        .fallback(|State(s): State<RobotsState>| async move {
            s.page_hits.fetch_add(1, Ordering::SeqCst);
            html("<p>page</p>")
        })
        .with_state(state.clone());
    (serve(app).await, state)
}

const ROBOTS: &str = "User-agent: *\nDisallow: /private/\n\nUser-agent: RivoBot-Research\nDisallow: /no-research/\nAllow: /\n";

/// A site that still names the token from before the rename to RivoBot.
const ROBOTS_OLD_NAME: &str = "User-agent: *\nDisallow: /private/\n\nUser-agent: AmericanAI-Research\nDisallow: /old-name/\nAllow: /\n"; // rebrand:keep: the old token

#[tokio::test]
async fn rules_for_the_token_before_the_rename_still_apply() {
    let (base, _) = robots_server(StatusCode::OK, ROBOTS_OLD_NAME).await;
    let mut cfg = test_config();
    cfg.cache.enabled = false;
    let svc = service(cfg).await;
    let ctx = ctx();
    let url = |path: &str| FetchRequest::new(format!("{base}{path}"));
    assert!(svc.fetch(&ctx, &url("/public/a")).await.is_ok());
    // The * group applies to the current token, so /private/ is closed to it.
    assert!(svc.fetch(&ctx, &url("/private/a")).await.is_err());
    let err = svc.fetch(&ctx, &url("/old-name/a")).await.unwrap_err();
    assert!(
        matches!(&err, BrowserError::RobotsDisallowed { detail, .. } if detail.contains(LEGACY_ROBOTS_TOKEN)),
        "{err:?}"
    );
}

#[tokio::test]
async fn robots_txt_is_respected_cached_and_overridable_with_a_record() {
    let (base, state) = robots_server(StatusCode::OK, ROBOTS).await;
    let mut cfg = test_config();
    cfg.cache.enabled = false;
    let svc = service(cfg).await;

    assert!(
        svc.fetch(&ctx(), &FetchRequest::new(format!("{base}/public/a")))
            .await
            .is_ok()
    );
    // Our own group applies, so the * group's /private/ rule does not.
    assert!(
        svc.fetch(&ctx(), &FetchRequest::new(format!("{base}/private/a")))
            .await
            .is_ok()
    );
    let err = svc
        .fetch(&ctx(), &FetchRequest::new(format!("{base}/no-research/a")))
        .await
        .unwrap_err();
    assert!(
        matches!(err, BrowserError::RobotsDisallowed { .. }),
        "{err:?}"
    );
    assert!(err.is_policy_block());
    assert_eq!(
        state.page_hits.load(Ordering::SeqCst),
        2,
        "the disallowed page was never requested"
    );
    assert_eq!(
        state.robots_hits.load(Ordering::SeqCst),
        1,
        "robots.txt is fetched once per host and cached"
    );
    let audit = svc.audit_recent(1).await.unwrap();
    assert_eq!(audit[0].outcome, AuditOutcome::Blocked);
    assert!(audit[0].decisions.iter().any(|d| d.check == "robots"
        && d.outcome == "blocked"
        && d.detail.contains("cached robots.txt")));

    // Per-request override: allowed, and recorded in provenance and audit.
    let mut req = FetchRequest::new(format!("{base}/no-research/a"));
    req.robots_override = Some(RobotsOverride {
        authorized_by: "user:dana".into(),
        reason: "site owner gave written permission".into(),
    });
    let doc = svc.fetch(&ctx(), &req).await.unwrap();
    assert_eq!(
        doc.provenance.robots,
        RobotsOutcome::Overridden {
            authorized_by: "user:dana".into(),
            reason: "site owner gave written permission".into()
        }
    );
    let audit = svc.audit_recent(1).await.unwrap();
    assert_eq!(audit[0].outcome, AuditOutcome::Ok);
    let d = audit[0]
        .decisions
        .iter()
        .find(|d| d.check == "robots")
        .unwrap();
    assert_eq!(d.outcome, "overridden");
    assert!(
        d.detail.contains("user:dana") && d.detail.contains("written permission"),
        "{d:?}"
    );
    assert_eq!(state.robots_hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn robots_cache_expires_and_policy_level_override_skips_robots_entirely() {
    let (base, state) = robots_server(StatusCode::OK, ROBOTS).await;
    let mut cfg = test_config();
    cfg.cache.enabled = false;
    cfg.robots_cache_ttl = Duration::from_millis(100);
    let svc = service(cfg.clone()).await;
    svc.fetch(&ctx(), &FetchRequest::new(format!("{base}/a")))
        .await
        .unwrap();
    svc.fetch(&ctx(), &FetchRequest::new(format!("{base}/b")))
        .await
        .unwrap();
    assert_eq!(state.robots_hits.load(Ordering::SeqCst), 1);
    tokio::time::sleep(Duration::from_millis(150)).await;
    svc.fetch(&ctx(), &FetchRequest::new(format!("{base}/c")))
        .await
        .unwrap();
    assert_eq!(
        state.robots_hits.load(Ordering::SeqCst),
        2,
        "refetched after the TTL"
    );

    cfg.robots = RobotsMode::Ignore {
        authorized_by: "user:owner".into(),
        reason: "internal mirror".into(),
    };
    let svc = service(cfg).await;
    let doc = svc
        .fetch(&ctx(), &FetchRequest::new(format!("{base}/no-research/x")))
        .await
        .unwrap();
    assert!(
        matches!(doc.provenance.robots, RobotsOutcome::Overridden { ref authorized_by, .. } if authorized_by == "user:owner")
    );
    assert_eq!(
        state.robots_hits.load(Ordering::SeqCst),
        2,
        "robots.txt is not requested when overridden by policy"
    );
}

#[tokio::test]
async fn missing_robots_allows_and_unavailable_robots_disallows() {
    let (base, state) = robots_server(StatusCode::NOT_FOUND, "nope").await;
    let svc = service(test_config()).await;
    assert!(
        svc.fetch(&ctx(), &FetchRequest::new(format!("{base}/a")))
            .await
            .is_ok(),
        "4xx robots.txt means no restrictions"
    );
    assert_eq!(state.robots_hits.load(Ordering::SeqCst), 1);

    let (base, state) = robots_server(StatusCode::SERVICE_UNAVAILABLE, "down").await;
    let err = svc
        .fetch(&ctx(), &FetchRequest::new(format!("{base}/a")))
        .await
        .unwrap_err();
    match err {
        BrowserError::RobotsDisallowed { detail, .. } => assert!(
            detail.contains("unavailable") && detail.contains("503"),
            "{detail}"
        ),
        other => panic!("expected RobotsDisallowed, got {other:?}"),
    }
    assert_eq!(
        state.page_hits.load(Ordering::SeqCst),
        0,
        "5xx robots.txt means assume disallow"
    );

    let (base, state) = robots_server(StatusCode::OK, "User-agent: *\nDisallow: /\n").await;
    assert!(matches!(
        svc.fetch(&ctx(), &FetchRequest::new(format!("{base}/")))
            .await,
        Err(BrowserError::RobotsDisallowed { .. })
    ));
    assert_eq!(state.page_hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn requests_to_one_host_are_rate_limited() {
    let base = serve(Router::new().fallback(|| async { html("ok") })).await;
    let mut cfg = test_config();
    cfg.cache.enabled = false;
    cfg.rate.min_interval_per_host = Duration::from_millis(200);
    cfg.robots = RobotsMode::Ignore {
        authorized_by: "test".into(),
        reason: "measure page spacing only".into(),
    };
    let svc = service(cfg).await;
    let started = Instant::now();
    for i in 0..3 {
        svc.fetch(&ctx(), &FetchRequest::new(format!("{base}/p{i}")))
            .await
            .unwrap();
    }
    assert!(
        started.elapsed() >= Duration::from_millis(400),
        "three requests need two intervals, took {:?}",
        started.elapsed()
    );
    let audit = svc.audit_recent(1).await.unwrap();
    assert!(
        audit[0]
            .decisions
            .iter()
            .any(|d| d.check == "rate_limit" && d.outcome == "waited"),
        "{:?}",
        audit[0].decisions
    );
}
