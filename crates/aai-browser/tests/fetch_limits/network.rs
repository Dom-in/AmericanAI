//! Address policy, redirects, pinning and what requests carry.

use super::*;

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
