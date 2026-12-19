//! `FetchRequest::confine_to`: a per-request host allowlist checked on every hop.

use super::*;

fn confined(url: String, hosts: &[&str]) -> FetchRequest {
    let mut r = FetchRequest::new(url);
    r.confine_to = Some(hosts.iter().map(|h| h.to_string()).collect());
    r
}

#[tokio::test]
async fn confinement_is_checked_on_the_first_hop_and_on_every_redirect() {
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    let app = Router::new()
        .route("/ok", get(|| async { html("<p>fine</p>") }))
        .route("/hop", get(|| async { redirect("/ok") }))
        .route(
            "/away",
            get(|| async { redirect("http://other.test/secret") }),
        )
        .route(
            "/userinfo",
            get(|| async { redirect("http://127.0.0.1@other.test/secret") }),
        )
        .route(
            "/secret",
            get(move || {
                h.fetch_add(1, Ordering::SeqCst);
                async { html("secret") }
            }),
        );
    let base = serve(app).await;
    let resolver = MapResolver::new(&[("other.test", "127.0.0.1")]);
    let db = Db::open_in_memory().await.unwrap();
    let svc = BrowserService::builder(db, EventBus::new(16), test_config())
        .resolver(resolver.clone())
        .build()
        .unwrap();

    // Declared host, including a same-host redirect: fetched.
    let doc = svc
        .fetch(&ctx(), &confined(format!("{base}/hop"), &["127.0.0.1"]))
        .await
        .unwrap();
    assert!(doc.text.contains("fine"), "{}", doc.text);

    // A redirect to an undeclared host is refused at that hop, before any lookup.
    let err = svc
        .fetch(&ctx(), &confined(format!("{base}/away"), &["127.0.0.1"]))
        .await
        .unwrap_err();
    assert!(
        matches!(err, BrowserError::DomainDenied { ref host, .. } if host == "other.test"),
        "{err:?}"
    );
    // Userinfo naming the allowed host does not help.
    assert!(
        svc.fetch(
            &ctx(),
            &confined(format!("{base}/userinfo"), &["127.0.0.1"])
        )
        .await
        .is_err()
    );
    assert_eq!(resolver.calls(), 0, "refused hosts are never resolved");
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    // An empty allowlist allows nothing, not even the first hop.
    let err = svc
        .fetch(&ctx(), &confined(format!("{base}/ok"), &[]))
        .await
        .unwrap_err();
    assert!(matches!(err, BrowserError::DomainDenied { .. }), "{err:?}");
    // A wildcard never covers an IP literal.
    assert!(
        svc.fetch(&ctx(), &confined(format!("{base}/ok"), &["*"]))
            .await
            .is_err()
    );
    // Without a confinement the request is as before.
    assert!(
        svc.fetch(&ctx(), &FetchRequest::new(format!("{base}/ok")))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn a_cached_redirect_chain_is_rechecked_against_the_confinement() {
    let base_cell: Arc<std::sync::OnceLock<String>> = Arc::new(std::sync::OnceLock::new());
    let starts = Arc::new(AtomicUsize::new(0));
    let (cell, s) = (base_cell.clone(), starts.clone());
    let app = Router::new()
        .route(
            "/start",
            get(move || {
                s.fetch_add(1, Ordering::SeqCst);
                let to = format!("{}/end", cell.get().unwrap());
                async move { redirect(&to) }
            }),
        )
        .route(
            "/end",
            get(|| async {
                (
                    [
                        (header::CONTENT_TYPE, "text/html"),
                        (header::CACHE_CONTROL, "max-age=600"),
                    ],
                    "<p>cached</p>",
                )
            }),
        );
    let base = serve(app).await;
    base_cell.set(base.clone()).unwrap();
    let port = base.rsplit(':').next().unwrap().to_string();
    let resolver = MapResolver::new(&[("first.test", "127.0.0.1")]);
    let db = Db::open_in_memory().await.unwrap();
    let svc = BrowserService::builder(db, EventBus::new(16), test_config())
        .resolver(resolver)
        .build()
        .unwrap();
    let start = format!("http://first.test:{port}/start");
    // Unconfined: first.test redirects to 127.0.0.1, and the page is cached.
    let doc = svc.fetch(&ctx(), &FetchRequest::new(&start)).await.unwrap();
    assert_eq!(doc.provenance.redirect_chain.len(), 1);
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    // Confined to first.test only: the cached chain's hop to 127.0.0.1 fails
    // the recheck, and nothing is fetched again.
    let err = svc
        .fetch(&ctx(), &confined(start.clone(), &["first.test"]))
        .await
        .unwrap_err();
    assert!(
        matches!(err, BrowserError::DomainDenied { ref host, .. } if host == "127.0.0.1"),
        "{err:?}"
    );
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    // With both hosts declared the cached copy is served.
    let ok = svc
        .fetch(&ctx(), &confined(start, &["first.test", "127.0.0.1"]))
        .await
        .unwrap();
    assert!(ok.text.contains("cached"));
}
