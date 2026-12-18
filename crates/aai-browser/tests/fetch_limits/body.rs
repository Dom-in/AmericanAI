//! Extraction, body size, gzip, timeout and content-type limits.

use super::*;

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
