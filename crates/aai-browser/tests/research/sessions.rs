//! Pages, sources and citations recorded by a research session.

use super::*;

#[tokio::test]
async fn sessions_record_pages_dedupe_sources_and_export_citations_with_offsets() {
    let base = site().await;
    let svc = service(test_config()).await;
    let s = svc
        .start_session(
            &ctx(),
            "  How much tidal capacity exists?  ",
            SessionBudget::default(),
        )
        .await
        .unwrap();
    assert_eq!(s.question, "How much tidal capacity exists?");
    assert_eq!(s.created_by, "employee:e1");
    assert_eq!(s.scope.employee_id.as_deref(), Some("e1"));

    let doc = svc
        .session_fetch(s.id, &FetchRequest::new(format!("{base}/article")))
        .await
        .unwrap();
    // The same page again under different spellings: one source.
    svc.session_fetch(s.id, &FetchRequest::new(format!("{base}/article#costs")))
        .await
        .unwrap();
    svc.session_fetch(
        s.id,
        &FetchRequest::new(format!("{base}/article?utm_campaign=x")),
    )
    .await
    .unwrap();
    svc.session_fetch(s.id, &FetchRequest::new(format!("{base}/other")))
        .await
        .unwrap();
    let missing = svc
        .session_fetch(s.id, &FetchRequest::new(format!("{base}/missing")))
        .await
        .unwrap_err();
    assert!(matches!(
        missing,
        BrowserError::HttpStatus { status: 404, .. }
    ));

    let sources = svc.sources(s.id).await.unwrap();
    assert_eq!(
        sources.len(),
        2,
        "deduplicated by canonical URL: {sources:?}"
    );
    assert_eq!(sources[0].canonical_url, format!("{base}/article"));
    assert_eq!(
        sources[0].title.as_deref(),
        Some("Tidal Energy — 2026 Review")
    );
    assert_eq!(sources[0].content_hash, doc.provenance.content_hash);
    assert_eq!(sources[1].url, format!("{base}/other"));

    let pages = svc.session_pages(s.id).await.unwrap();
    assert_eq!(pages.len(), 5);
    assert_eq!(
        pages.iter().map(|p| p.outcome).collect::<Vec<_>>(),
        vec![
            AuditOutcome::Ok,
            AuditOutcome::CacheHit,
            AuditOutcome::CacheHit,
            AuditOutcome::Ok,
            AuditOutcome::Error
        ]
    );
    assert_eq!(pages[4].status, Some(404));
    let after = svc.session(s.id).await.unwrap();
    assert_eq!(after.pages_used, 5);
    assert_eq!(
        after.bytes_used,
        3 * doc.provenance.bytes + "A second source.".len() as u64
    );

    // Excerpts: offsets are character offsets into doc.text, and the text
    // before the quote contains multi-byte characters.
    let quote = "Global tidal capacity reached 512 MW in 2026.";
    let e1 = svc.quote(s.id, &doc, quote).await.unwrap();
    let chars: Vec<char> = doc.text.chars().collect();
    assert_eq!(
        chars[e1.start_char..e1.end_char].iter().collect::<String>(),
        quote
    );
    assert_ne!(
        doc.text.find(quote).unwrap(),
        e1.start_char,
        "byte and character offsets differ here, so the test is meaningful"
    );
    assert_eq!(e1.end_char - e1.start_char, quote.chars().count());
    assert!(e1.verify(&doc));
    assert_eq!(e1.content_hash, doc.provenance.content_hash);

    let e2 = svc.add_excerpt(s.id, &doc, 0, 12).await.unwrap();
    assert_eq!(e2.text, "Tidal Energy");
    let french = svc.quote(s.id, &doc, "à la fin de l’année").await.unwrap();
    assert!(french.verify(&doc));
    assert!(
        matches!(
            svc.quote(s.id, &doc, "capacity reached 900 MW").await,
            Err(BrowserError::Invalid(_))
        ),
        "a quote must appear verbatim"
    );
    assert!(matches!(
        svc.add_excerpt(s.id, &doc, 10, 1_000_000).await,
        Err(BrowserError::Invalid(_))
    ));
    assert!(matches!(
        svc.add_excerpt(s.id, &doc, 5, 5).await,
        Err(BrowserError::Invalid(_))
    ));
    // An excerpt does not verify against a different document version.
    let mut altered = doc.clone();
    altered.provenance.content_hash = "0".repeat(64);
    assert!(!e1.verify(&altered));

    let citations = svc.citations(s.id).await.unwrap();
    assert_eq!(citations.len(), 2);
    assert_eq!(citations[0].number, 1);
    assert_eq!(citations[0].excerpts.len(), 3);
    assert_eq!(citations[0].excerpts[0], e1);
    assert_eq!(citations[1].number, 2);
    assert!(citations[1].excerpts.is_empty());
    let md = svc.citations_markdown(s.id).await.unwrap();
    let first = md.lines().next().unwrap();
    assert!(
        first.starts_with(&format!(
            "[1] Tidal Energy — 2026 Review <{base}/article> (accessed 20"
        )),
        "{first}"
    );
    assert!(
        first.ends_with(&format!("sha256:{})", &doc.provenance.content_hash[..12])),
        "{first}"
    );
    assert!(
        md.contains(&format!(
            "    > \"{quote}\" (chars {}-{})",
            e1.start_char, e1.end_char
        )),
        "{md}"
    );
    assert!(
        md.contains(&format!("\n[2] Untitled <{base}/other>")),
        "{md}"
    );

    // Every fetch of the session is in the audit trail, attributed to its creator.
    let audit = svc.audit_for_session(s.id).await.unwrap();
    assert_eq!(audit.len(), 5);
    assert!(audit.iter().all(|a| a.actor == "employee:e1"
        && a.kind == AuditKind::Fetch
        && a.session_id == Some(s.id)));
}

#[tokio::test]
async fn a_document_fetched_outside_the_session_can_still_be_cited_once() {
    let base = site().await;
    let svc = service(test_config()).await;
    let s = svc
        .start_session(&ctx(), "q", SessionBudget::default())
        .await
        .unwrap();
    let doc = svc
        .fetch(&ctx(), &FetchRequest::new(format!("{base}/moved")))
        .await
        .unwrap();
    svc.quote(s.id, &doc, "Costs fell by 18%").await.unwrap();
    svc.quote(s.id, &doc, "512 MW").await.unwrap();
    let citations = svc.citations(s.id).await.unwrap();
    assert_eq!(citations.len(), 1);
    assert_eq!(
        citations[0].source.canonical_url,
        format!("{base}/moved"),
        "keyed by the requested URL"
    );
    assert_eq!(
        citations[0].source.url,
        format!("{base}/article"),
        "citing the final URL after redirects"
    );
    assert_eq!(citations[0].excerpts.len(), 2);
    assert_eq!(svc.session(s.id).await.unwrap().pages_used, 0);
}
