//! Fetcher limits and SSRF protection against loopback servers.

mod common;

use aai_browser::{
    AuditOutcome, BlockReason, BrowserConfig, BrowserError, BrowserService, CacheStatus,
    FetchRequest, NetworkPolicy, RobotsMode, RobotsOutcome, RuleAction, RuleScope,
};
use aai_core::EventBus;
use aai_storage::Db;
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use common::{MapResolver, ctx, serve, service, test_config};
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

fn html(body: &'static str) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], body)
}

fn redirect(to: &str) -> Response {
    (StatusCode::FOUND, [(header::LOCATION, to.to_string())]).into_response()
}

fn blocked_reason(e: &BrowserError) -> BlockReason {
    match e {
        BrowserError::Blocked { reason, .. } => reason.clone(),
        other => panic!("expected Blocked, got {other:?}"),
    }
}

#[tokio::test]
async fn fetches_extracts_and_audits_a_page() {
    let page = "<html lang=en><title>Hi</title><body><h1>Hello</h1><p>World <a href='/x'>x</a></p></body></html>";
    let base = serve(Router::new().route("/page", get(move || async move { html(page) }))).await;
    let svc = service(test_config()).await;
    let url = format!("{base}/page#top");
    let doc = svc.fetch(&ctx(), &FetchRequest::new(&url)).await.unwrap();

    assert!(doc.untrusted());
    assert_eq!(doc.title.as_deref(), Some("Hi"));
    assert_eq!(doc.text, "Hello\n\nWorld x");
    assert_eq!(doc.links[0].url, format!("{base}/x"));
    let p = &doc.provenance;
    assert_eq!(p.requested_url, url);
    assert_eq!(p.final_url, format!("{base}/page"), "fragment is not sent");
    assert_eq!(p.status, 200);
    assert_eq!(p.content_type, "text/html");
    assert_eq!(p.charset.as_deref(), Some("utf-8"));
    assert_eq!(p.content_hash.len(), 64);
    assert_eq!(p.cache, CacheStatus::Miss);
    assert!(!p.cache_hit && !p.truncated);
    assert!(p.redirect_chain.is_empty());
    assert_eq!(p.robots, RobotsOutcome::Allowed);
    assert!((aai_core::now() - p.fetched_at).num_seconds() < 5);

    let audit = svc.audit_recent(10).await.unwrap();
    assert_eq!(audit.len(), 1);
    let a = &audit[0];
    assert_eq!(a.actor, "employee:e1");
    assert_eq!(a.scope.company_id.as_deref(), Some("c1"));
    assert_eq!(a.target, url);
    assert_eq!(a.final_url.as_deref(), Some(p.final_url.as_str()));
    assert_eq!(a.outcome, AuditOutcome::Ok);
    assert_eq!(a.status, Some(200));
    assert_eq!(a.bytes, p.bytes);
    assert!(a.error.is_none());
    let checks: Vec<(&str, &str)> = a
        .decisions
        .iter()
        .map(|d| (d.check.as_str(), d.outcome.as_str()))
        .collect();
    for want in [
        ("domain_rules", "allowed"),
        ("cache", "miss"),
        ("ssrf", "allowed"),
        ("robots", "allowed"),
        ("content_type", "allowed"),
    ] {
        assert!(checks.contains(&want), "{want:?} missing from {checks:?}");
    }
}

#[tokio::test]
async fn default_policy_refuses_loopback_and_never_connects() {
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    let base = serve(Router::new().fallback(move || {
        h.fetch_add(1, Ordering::SeqCst);
        async { "reached" }
    }))
    .await;
    // Default network policy, but allow the port so that only the address rule is under test.
    let cfg = BrowserConfig {
        network: NetworkPolicy {
            allow_any_port: true,
            ..NetworkPolicy::default()
        },
        ..BrowserConfig::default()
    };
    let svc = service(cfg).await;
    let err = svc
        .fetch(&ctx(), &FetchRequest::new(format!("{base}/")))
        .await
        .unwrap_err();
    assert_eq!(blocked_reason(&err), BlockReason::Loopback);
    let port = base.rsplit(':').next().unwrap();
    for (url, want) in [
        (format!("http://localhost:{port}/"), BlockReason::Loopback),
        (format!("http://[::1]:{port}/"), BlockReason::Loopback),
        (
            format!("http://[::ffff:127.0.0.1]:{port}/"),
            BlockReason::Ipv4Mapped,
        ),
        (format!("http://2130706433:{port}/"), BlockReason::Loopback),
        ("http://127.0.0.1:1/".to_string(), BlockReason::Loopback),
        (
            "ftp://example.com/".to_string(),
            BlockReason::Scheme("ftp".into()),
        ),
        (
            "http://user:pw@example.com/".to_string(),
            BlockReason::Credentials,
        ),
    ] {
        let err = svc
            .fetch(&ctx(), &FetchRequest::new(&url))
            .await
            .unwrap_err();
        assert_eq!(blocked_reason(&err), want, "{url}");
    }
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "no request may reach the server"
    );
    let audit = svc.audit_recent(20).await.unwrap();
    assert_eq!(audit.len(), 8);
    assert!(
        audit
            .iter()
            .all(|a| a.outcome == AuditOutcome::Blocked && a.bytes == 0 && a.error.is_some())
    );
    assert!(audit.iter().all(|a| {
        a.decisions
            .iter()
            .any(|d| d.check == "ssrf" && d.outcome == "blocked")
    }));

    // Default ports policy: a non-standard port is refused even for a public address.
    let strict = service(BrowserConfig::default()).await;
    let err = strict
        .fetch(&ctx(), &FetchRequest::new("http://93.184.216.34:8080/"))
        .await
        .unwrap_err();
    assert_eq!(blocked_reason(&err), BlockReason::Port(8080));
    assert!(matches!(
        strict.fetch(&ctx(), &FetchRequest::new("not a url")).await,
        Err(BrowserError::InvalidUrl { .. })
    ));
}

fn chunked(total_chunks: usize, chunk: usize) -> Response {
    let stream = futures::stream::iter(
        (0..total_chunks).map(move |_| Ok::<_, std::io::Error>(vec![b'a'; chunk])),
    );
    Response::builder()
        .header(header::CONTENT_TYPE, "text/plain")
        .body(Body::from_stream(stream))
        .unwrap()
}

#[tokio::test]
async fn oversize_bodies_are_rejected_while_streaming_or_truncated_by_policy() {
    let app = Router::new()
        .route(
            "/declared",
            get(|| async { ([(header::CONTENT_TYPE, "text/plain")], "x".repeat(50_000)) }),
        )
        .route("/streamed", get(|| async { chunked(100, 1000) }))
        .route(
            "/small",
            get(|| async { ([(header::CONTENT_TYPE, "text/plain")], "x".repeat(900)) }),
        );
    let base = serve(app).await;
    let mut cfg = test_config();
    cfg.limits.max_body_bytes = 10_000;
    let svc = service(cfg.clone()).await;

    for path in ["/declared", "/streamed"] {
        let err = svc
            .fetch(&ctx(), &FetchRequest::new(format!("{base}{path}")))
            .await
            .unwrap_err();
        assert!(
            matches!(err, BrowserError::BodyTooLarge { limit: 10_000 }),
            "{path}: {err:?}"
        );
    }
    assert_eq!(
        svc.fetch(&ctx(), &FetchRequest::new(format!("{base}/small")))
            .await
            .unwrap()
            .text
            .len(),
        900
    );
    // A request can lower the limit but not raise it.
    let mut lower = FetchRequest::new(format!("{base}/small"));
    lower.max_body_bytes = Some(100);
    lower.bypass_cache = true;
    assert!(matches!(
        svc.fetch(&ctx(), &lower).await,
        Err(BrowserError::BodyTooLarge { limit: 100 })
    ));
    let mut higher = FetchRequest::new(format!("{base}/streamed"));
    higher.max_body_bytes = Some(10_000_000);
    assert!(matches!(
        svc.fetch(&ctx(), &higher).await,
        Err(BrowserError::BodyTooLarge { limit: 10_000 })
    ));

    cfg.limits.truncate_oversize = true;
    let svc = service(cfg).await;
    for path in ["/declared", "/streamed"] {
        let doc = svc
            .fetch(&ctx(), &FetchRequest::new(format!("{base}{path}")))
            .await
            .unwrap();
        assert!(doc.provenance.truncated, "{path}");
        assert_eq!(doc.provenance.bytes, 10_000, "{path}");
        assert_eq!(doc.text.len(), 10_000, "{path}");
        assert!(
            doc.to_model_context(&Default::default())
                .text
                .contains("cut at the download size limit")
        );
    }
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

#[tokio::test]
async fn gzip_is_decoded_under_a_decompression_limit() {
    fn gz() -> [(header::HeaderName, &'static str); 2] {
        [
            (header::CONTENT_TYPE, "text/plain"),
            (header::CONTENT_ENCODING, "gzip"),
        ]
    }
    let app = Router::new()
        .route(
            "/ok",
            get(move |headers: HeaderMap| async move {
                assert_eq!(headers.get(header::ACCEPT_ENCODING).unwrap(), "gzip");
                (gz(), gzip(b"hello compressed world"))
            }),
        )
        .route(
            "/bomb",
            get(|| async { (gz(), gzip(&vec![0u8; 5_000_000])) }),
        )
        .route(
            "/brotli",
            get(|| async {
                (
                    [
                        (header::CONTENT_TYPE, "text/plain"),
                        (header::CONTENT_ENCODING, "br"),
                    ],
                    "zzz",
                )
            }),
        )
        .route("/corrupt", get(|| async { (gz(), "not gzip at all") }));
    let base = serve(app).await;
    let mut cfg = test_config();
    cfg.limits.max_body_bytes = 100_000;
    let svc = service(cfg.clone()).await;

    assert_eq!(
        svc.fetch(&ctx(), &FetchRequest::new(format!("{base}/ok")))
            .await
            .unwrap()
            .text,
        "hello compressed world"
    );
    // ~5 kB on the wire, 5 MB decoded: under the wire limit, over the decoded limit.
    let err = svc
        .fetch(&ctx(), &FetchRequest::new(format!("{base}/bomb")))
        .await
        .unwrap_err();
    assert!(
        matches!(err, BrowserError::DecompressionLimit { limit: 100_000 }),
        "{err:?}"
    );
    let err = svc
        .fetch(&ctx(), &FetchRequest::new(format!("{base}/brotli")))
        .await
        .unwrap_err();
    assert!(
        matches!(err, BrowserError::UnsupportedEncoding(ref e) if e == "br"),
        "{err:?}"
    );
    assert!(matches!(
        svc.fetch(&ctx(), &FetchRequest::new(format!("{base}/corrupt")))
            .await,
        Err(BrowserError::Network(_))
    ));

    cfg.limits.truncate_oversize = true;
    let svc = service(cfg).await;
    let doc = svc
        .fetch(&ctx(), &FetchRequest::new(format!("{base}/bomb")))
        .await
        .unwrap();
    assert!(doc.provenance.truncated);
    assert_eq!(doc.provenance.bytes, 100_000);
}

#[tokio::test]
async fn slow_servers_hit_the_total_timeout() {
    let app = Router::new()
        .route(
            "/slow-headers",
            get(|| async {
                tokio::time::sleep(Duration::from_secs(10)).await;
                html("late")
            }),
        )
        .route(
            "/slow-body",
            get(|| async {
                let stream = futures::stream::unfold(0u32, |n| async move {
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    Some((Ok::<_, std::io::Error>(vec![b'a'; 10]), n + 1))
                });
                Response::builder()
                    .header(header::CONTENT_TYPE, "text/plain")
                    .body(Body::from_stream(stream))
                    .unwrap()
            }),
        );
    let base = serve(app).await;
    let mut cfg = test_config();
    cfg.limits.total_timeout = Duration::from_millis(400);
    let svc = service(cfg).await;
    for path in ["/slow-headers", "/slow-body"] {
        let started = Instant::now();
        let err = svc
            .fetch(&ctx(), &FetchRequest::new(format!("{base}{path}")))
            .await
            .unwrap_err();
        assert!(
            matches!(err, BrowserError::Timeout { .. }),
            "{path}: {err:?}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{path} took {:?}",
            started.elapsed()
        );
    }
    let audit = svc.audit_recent(5).await.unwrap();
    assert_eq!(audit.len(), 2);
    assert!(
        audit
            .iter()
            .all(|a| a.outcome == AuditOutcome::Error && a.duration_ms >= 350),
        "{audit:?}"
    );
}

#[tokio::test]
async fn redirects_are_followed_hop_by_hop_with_limits() {
    let app = Router::new()
        .route("/a", get(|| async { redirect("/b") }))
        .route(
            "/b",
            get(|| async {
                (
                    StatusCode::MOVED_PERMANENTLY,
                    [(header::LOCATION, "c?x=1#frag")],
                )
            }),
        )
        .route("/c", get(|| async { html("<p>arrived</p>") }))
        .route("/loop1", get(|| async { redirect("/loop2") }))
        .route("/loop2", get(|| async { redirect("/loop1") }))
        .route("/self", get(|| async { redirect("/self") }))
        .route(
            "/chain/{n}",
            get(
                |axum::extract::Path(n): axum::extract::Path<u32>| async move {
                    redirect(&format!("/chain/{}", n + 1))
                },
            ),
        )
        .route("/nolocation", get(|| async { StatusCode::FOUND }));
    let base = serve(app).await;
    let svc = service(test_config()).await;

    let doc = svc
        .fetch(&ctx(), &FetchRequest::new(format!("{base}/a")))
        .await
        .unwrap();
    assert_eq!(doc.text, "arrived");
    assert_eq!(doc.provenance.final_url, format!("{base}/c?x=1"));
    let chain: Vec<(String, String, u16)> = doc
        .provenance
        .redirect_chain
        .iter()
        .map(|h| (h.from.clone(), h.to.clone(), h.status))
        .collect();
    assert_eq!(
        chain,
        vec![
            (format!("{base}/a"), format!("{base}/b"), 302),
            (format!("{base}/b"), format!("{base}/c?x=1"), 301)
        ]
    );

    for path in ["/loop1", "/self"] {
        let err = svc
            .fetch(&ctx(), &FetchRequest::new(format!("{base}{path}")))
            .await
            .unwrap_err();
        assert!(
            matches!(err, BrowserError::RedirectLoop { .. }),
            "{path}: {err:?}"
        );
    }
    let err = svc
        .fetch(&ctx(), &FetchRequest::new(format!("{base}/chain/0")))
        .await
        .unwrap_err();
    assert!(
        matches!(err, BrowserError::TooManyRedirects { max: 5 }),
        "{err:?}"
    );
    let err = svc
        .fetch(&ctx(), &FetchRequest::new(format!("{base}/nolocation")))
        .await
        .unwrap_err();
    assert!(
        matches!(err, BrowserError::HttpStatus { status: 302, .. }),
        "{err:?}"
    );
}

#[tokio::test]
async fn redirects_to_blocked_targets_are_refused_at_the_hop() {
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    let app = Router::new()
        .route(
            "/to-metadata",
            get(|| async { redirect("http://169.254.169.254/latest/meta-data/") }),
        )
        .route(
            "/to-private",
            get(|| async { redirect("http://10.0.0.1/admin") }),
        )
        .route(
            "/to-mapped",
            get(|| async { redirect("http://[::ffff:127.0.0.1]/") }),
        )
        .route("/to-file", get(|| async { redirect("file:///etc/passwd") }))
        .route(
            "/to-creds",
            get(|| async { redirect("http://admin:hunter2@example.com/") }),
        )
        .route(
            "/to-internal-name",
            get(|| async { redirect("http://metadata.google.internal/") }),
        )
        .route(
            "/to-rebind",
            get(|| async { redirect("http://rebind.test/secret") }),
        )
        .route(
            "/to-denied",
            get(|| async { redirect("http://denied.test/page") }),
        )
        .route(
            "/secret",
            get(move || {
                h.fetch_add(1, Ordering::SeqCst);
                async { html("secret") }
            }),
        );
    let base = serve(app).await;
    // rebind.test and denied.test are names; resolution is faked. Only loopback is permitted.
    let resolver =
        MapResolver::new(&[("rebind.test", "192.168.7.7"), ("denied.test", "127.0.0.1")]);
    let db = Db::open_in_memory().await.unwrap();
    let svc = BrowserService::builder(db, EventBus::new(16), test_config())
        .resolver(resolver.clone())
        .build()
        .unwrap();
    svc.add_domain_rule(
        RuleScope::Company("c1".into()),
        "denied.test",
        RuleAction::Deny,
        "user",
    )
    .await
    .unwrap();

    for (path, want) in [
        ("/to-metadata", BlockReason::CloudMetadata),
        ("/to-private", BlockReason::Private),
        ("/to-mapped", BlockReason::Ipv4Mapped),
        ("/to-file", BlockReason::Scheme("file".into())),
        ("/to-creds", BlockReason::Credentials),
        ("/to-internal-name", BlockReason::CloudMetadata),
        ("/to-rebind", BlockReason::Private),
    ] {
        let err = svc
            .fetch(&ctx(), &FetchRequest::new(format!("{base}{path}")))
            .await
            .unwrap_err();
        assert_eq!(blocked_reason(&err), want, "{path}");
    }
    assert_eq!(
        resolver.calls(),
        1,
        "only rebind.test needed resolving; it was refused after resolution"
    );
    let err = svc
        .fetch(&ctx(), &FetchRequest::new(format!("{base}/to-denied")))
        .await
        .unwrap_err();
    assert!(
        matches!(err, BrowserError::DomainDenied { ref host, .. } if host == "denied.test"),
        "{err:?}"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    let audit = svc.audit_recent(20).await.unwrap();
    assert_eq!(audit.len(), 8);
    assert!(audit.iter().all(|a| a.outcome == AuditOutcome::Blocked));
    assert!(audit.iter().all(|a| {
        a.decisions
            .iter()
            .any(|d| d.check == "redirect" && d.outcome == "followed")
    }));
}

#[tokio::test]
async fn resolved_addresses_are_checked_and_pinned() {
    let app = Router::new().route(
        "/host",
        get(|headers: HeaderMap| async move {
            (
                [(header::CONTENT_TYPE, "text/plain")],
                headers
                    .get(header::HOST)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_string(),
            )
        }),
    );
    let base = serve(app).await;
    let port = base.rsplit(':').next().unwrap().to_string();
    // `pinned.test` does not exist in real DNS. The request can only succeed
    // if the client connects to the address our resolver returned and checked.
    let resolver = MapResolver::new(&[
        ("pinned.test", "127.0.0.1"),
        ("private.test", "10.9.8.7"),
        ("meta.test", "169.254.169.254"),
        ("mixed.test", "127.0.0.1"),
        ("mixed.test", "172.16.0.1"),
    ]);
    let db = Db::open_in_memory().await.unwrap();
    let mut cfg = test_config();
    cfg.robots = RobotsMode::Ignore {
        authorized_by: "test".into(),
        reason: "count resolutions".into(),
    };
    let svc = BrowserService::builder(db, EventBus::new(16), cfg)
        .resolver(resolver.clone())
        .build()
        .unwrap();

    let doc = svc
        .fetch(
            &ctx(),
            &FetchRequest::new(format!("http://pinned.test:{port}/host")),
        )
        .await
        .unwrap();
    assert_eq!(
        doc.text,
        format!("pinned.test:{port}"),
        "Host header keeps the name; the socket used the pinned address"
    );
    assert_eq!(
        resolver.calls(),
        1,
        "resolved exactly once; the HTTP client did not resolve again"
    );
    let audit = svc.audit_recent(1).await.unwrap();
    let pinned = format!("pinned to 127.0.0.1:{port}");
    assert!(
        audit[0]
            .decisions
            .iter()
            .any(|d| d.check == "ssrf" && d.detail.contains(&pinned)),
        "{:?}",
        audit[0].decisions
    );

    for (host, want) in [
        ("private.test", BlockReason::Private),
        ("meta.test", BlockReason::CloudMetadata),
        ("mixed.test", BlockReason::Private),
    ] {
        let err = svc
            .fetch(
                &ctx(),
                &FetchRequest::new(format!("http://{host}:{port}/host")),
            )
            .await
            .unwrap_err();
        assert_eq!(blocked_reason(&err), want, "{host}");
    }
    let err = svc
        .fetch(
            &ctx(),
            &FetchRequest::new(format!("http://unknown.test:{port}/")),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, BrowserError::Dns { .. }), "{err:?}");
}

#[tokio::test]
async fn content_types_outside_the_allowlist_and_error_statuses_are_refused() {
    let app = Router::new()
        .route(
            "/png",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/png")],
                    vec![0x89u8, 0x50, 0x4e, 0x47],
                )
            }),
        )
        .route(
            "/exe",
            get(|| async { ([(header::CONTENT_TYPE, "application/octet-stream")], "MZ") }),
        )
        .route(
            "/none",
            get(|| async { Response::builder().body(Body::from("no type")).unwrap() }),
        )
        .route(
            "/ld",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/ld+json; charset=utf-8")],
                    r#"{"a":1}"#,
                )
            }),
        )
        .route("/gone", get(|| async { (StatusCode::GONE, html("gone")) }))
        .route(
            "/boom",
            get(|| async { (StatusCode::INTERNAL_SERVER_ERROR, html("boom")) }),
        );
    let base = serve(app).await;
    let svc = service(test_config()).await;
    for path in ["/png", "/exe", "/none"] {
        let err = svc
            .fetch(&ctx(), &FetchRequest::new(format!("{base}{path}")))
            .await
            .unwrap_err();
        assert!(
            matches!(err, BrowserError::ContentTypeNotAllowed { .. }),
            "{path}: {err:?}"
        );
    }
    assert_eq!(
        svc.fetch(&ctx(), &FetchRequest::new(format!("{base}/ld")))
            .await
            .unwrap()
            .kind,
        aai_browser::DocumentKind::Json
    );
    for (path, status) in [("/gone", 410), ("/boom", 500), ("/missing", 404)] {
        let err = svc
            .fetch(&ctx(), &FetchRequest::new(format!("{base}{path}")))
            .await
            .unwrap_err();
        assert!(
            matches!(err, BrowserError::HttpStatus { status: s, .. } if s == status),
            "{path}: {err:?}"
        );
    }
}

#[tokio::test]
async fn requests_identify_honestly_and_carry_no_cookies_or_credentials() {
    let app = Router::new().route(
        "/echo",
        get(|headers: HeaderMap| async move {
            let mut names: Vec<String> = headers.keys().map(|k| k.as_str().to_string()).collect();
            names.sort();
            (
                [
                    (header::CONTENT_TYPE, "text/plain"),
                    (header::SET_COOKIE, "session=abc; Path=/"),
                ],
                format!(
                    "{}\n{}",
                    headers.get(header::USER_AGENT).unwrap().to_str().unwrap(),
                    names.join(",")
                ),
            )
        }),
    );
    let base = serve(app).await;
    let mut cfg = test_config();
    cfg.cache.enabled = false;
    let svc = service(cfg).await;
    for _ in 0..2 {
        // Second round: the Set-Cookie from the first must not come back.
        let doc = svc
            .fetch(&ctx(), &FetchRequest::new(format!("{base}/echo")))
            .await
            .unwrap();
        let (ua, names) = doc.text.split_once('\n').unwrap();
        assert_eq!(ua, aai_browser::DEFAULT_USER_AGENT);
        assert!(ua.starts_with("AmericanAI-Research/") && ua.contains("automated"));
        assert_eq!(names, "accept,accept-encoding,host,user-agent");
    }

    let db = Db::open_in_memory().await.unwrap();
    for bad in [
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
        "curl-like Chrome/120",
        "ResearchBot (contact me@example.com)",
        "",
        "bot\r\nX-Injected: 1",
    ] {
        let cfg = BrowserConfig {
            user_agent: bad.to_string(),
            ..test_config()
        };
        assert!(
            matches!(
                BrowserService::new(db.clone(), EventBus::new(16), cfg),
                Err(BrowserError::Invalid(_))
            ),
            "{bad:?} must be rejected"
        );
    }
    let cfg = BrowserConfig {
        user_agent: "ExampleCo-ResearchAgent/2.0 (automated)".to_string(),
        ..test_config()
    };
    assert!(BrowserService::new(db, EventBus::new(16), cfg).is_ok());
}

#[test]
fn the_service_is_clone_send_and_sync() {
    fn check<T: Clone + Send + Sync + 'static>() {}
    check::<BrowserService>();
}
