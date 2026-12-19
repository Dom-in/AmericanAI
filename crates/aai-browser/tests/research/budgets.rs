//! Page, byte and time budgets of a research session.

use super::*;

#[tokio::test]
async fn the_page_budget_is_enforced_and_refusals_are_audited() {
    let base = site().await;
    let svc = service(test_config()).await;
    let s = svc
        .start_session(&ctx(), "q", budget(2, 1_000_000, 60))
        .await
        .unwrap();
    svc.session_fetch(s.id, &FetchRequest::new(format!("{base}/article")))
        .await
        .unwrap();
    // Failed attempts count too.
    assert!(
        svc.session_fetch(s.id, &FetchRequest::new(format!("{base}/missing")))
            .await
            .is_err()
    );
    let err = svc
        .session_fetch(s.id, &FetchRequest::new(format!("{base}/other")))
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            BrowserError::BudgetExceeded {
                kind: BudgetKind::Pages,
                limit: 2
            }
        ),
        "{err:?}"
    );
    assert!(matches!(
        CoreError::from(err),
        CoreError::PermissionDenied(_)
    ));
    assert_eq!(svc.session(s.id).await.unwrap().pages_used, 2);
    assert_eq!(
        svc.session_pages(s.id).await.unwrap().len(),
        2,
        "the refused fetch never happened"
    );
    let audit = svc.audit_for_session(s.id).await.unwrap();
    assert_eq!(audit.len(), 3);
    assert_eq!(audit[2].outcome, AuditOutcome::Blocked);
    assert!(
        audit[2]
            .decisions
            .iter()
            .any(|d| d.check == "budget" && d.outcome == "blocked")
    );

    // Concurrent fetches cannot overdraw the budget either.
    let s2 = svc
        .start_session(&ctx(), "q2", budget(3, 1_000_000, 60))
        .await
        .unwrap();
    let mut tasks = Vec::new();
    for i in 0..8 {
        let svc = svc.clone();
        let url = format!("{base}/other?n={i}");
        tasks.push(tokio::spawn(async move {
            svc.session_fetch(s2.id, &FetchRequest::new(url)).await
        }));
    }
    let mut ok = 0;
    let mut refused = 0;
    for t in tasks {
        match t.await.unwrap() {
            Ok(_) => ok += 1,
            Err(BrowserError::BudgetExceeded {
                kind: BudgetKind::Pages,
                ..
            }) => refused += 1,
            Err(other) => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!((ok, refused), (3, 5));
    assert_eq!(svc.session(s2.id).await.unwrap().pages_used, 3);
}

#[tokio::test]
async fn the_byte_budget_is_enforced() {
    let base = site().await;
    let svc = service(test_config()).await;
    let article_len = ARTICLE.len() as u64;
    let s = svc
        .start_session(&ctx(), "q", budget(10, article_len + 100, 60))
        .await
        .unwrap();
    svc.session_fetch(s.id, &FetchRequest::new(format!("{base}/article")))
        .await
        .unwrap();
    assert_eq!(svc.session(s.id).await.unwrap().bytes_remaining(), 100);
    // 5000 bytes do not fit in the 100 that remain: stopped while downloading.
    let err = svc
        .session_fetch(s.id, &FetchRequest::new(format!("{base}/big")))
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            BrowserError::BudgetExceeded {
                kind: BudgetKind::Bytes,
                ..
            }
        ),
        "{err:?}"
    );
    assert_eq!(
        svc.session(s.id).await.unwrap().bytes_used,
        article_len,
        "nothing was added for the refused body"
    );
    // A small page still fits.
    svc.session_fetch(s.id, &FetchRequest::new(format!("{base}/other")))
        .await
        .unwrap();
    let left = svc.session(s.id).await.unwrap().bytes_remaining();
    assert_eq!(left, 100 - "A second source.".len() as u64);

    // Exhaust it exactly, then everything is refused before any request.
    let exact = svc
        .start_session(&ctx(), "q", budget(10, 16, 60))
        .await
        .unwrap();
    let mut req = FetchRequest::new(format!("{base}/other"));
    req.bypass_cache = true;
    svc.session_fetch(exact.id, &req).await.unwrap();
    let err = svc.session_fetch(exact.id, &req).await.unwrap_err();
    assert!(
        matches!(
            err,
            BrowserError::BudgetExceeded {
                kind: BudgetKind::Bytes,
                limit: 16
            }
        ),
        "{err:?}"
    );
    assert_eq!(
        svc.session(exact.id).await.unwrap().pages_used,
        1,
        "no page was spent on the refusal"
    );
}

#[tokio::test]
async fn the_time_budget_is_enforced_and_closed_sessions_reject_work() {
    let base = site().await;
    let svc = service(test_config()).await;
    let s = svc
        .start_session(
            &ctx(),
            "q",
            SessionBudget {
                max_pages: 10,
                max_bytes: 1_000_000,
                max_duration: Duration::from_millis(300),
            },
        )
        .await
        .unwrap();
    let doc = svc
        .session_fetch(s.id, &FetchRequest::new(format!("{base}/article")))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(350)).await;
    let err = svc
        .session_fetch(s.id, &FetchRequest::new(format!("{base}/other")))
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            BrowserError::BudgetExceeded {
                kind: BudgetKind::Time,
                ..
            }
        ),
        "{err:?}"
    );
    let err = svc
        .session_search(s.id, &SearchQuery::new("tidal"))
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            BrowserError::BudgetExceeded {
                kind: BudgetKind::Time,
                ..
            }
        ),
        "{err:?}"
    );
    // Citing what was already read is still possible after time runs out.
    assert!(svc.quote(s.id, &doc, "512 MW").await.is_ok());

    let closed = svc.close_session(s.id).await.unwrap();
    assert!(closed.closed_at.is_some());
    assert_eq!(
        svc.close_session(s.id).await.unwrap().closed_at,
        closed.closed_at,
        "closing twice is a no-op"
    );
    assert!(matches!(
        svc.session_fetch(s.id, &FetchRequest::new(format!("{base}/other")))
            .await,
        Err(BrowserError::SessionClosed(_))
    ));
    assert!(matches!(
        svc.quote(s.id, &doc, "512 MW").await,
        Err(BrowserError::SessionClosed(_))
    ));
    assert_eq!(
        svc.citations(s.id).await.unwrap().len(),
        1,
        "a closed session can still be read"
    );

    let unknown = aai_browser::SessionId::new();
    let err = svc
        .session_fetch(unknown, &FetchRequest::new(format!("{base}/other")))
        .await
        .unwrap_err();
    assert!(matches!(err, BrowserError::SessionNotFound(_)));
    assert!(matches!(
        CoreError::from(err),
        CoreError::NotFound {
            entity: "research session",
            ..
        }
    ));
    assert!(matches!(
        svc.start_session(&ctx(), "   ", SessionBudget::default())
            .await,
        Err(BrowserError::Invalid(_))
    ));
    assert!(matches!(
        svc.start_session(&ctx(), "q", budget(0, 1, 1)).await,
        Err(BrowserError::Invalid(_))
    ));
    assert_eq!(svc.sessions_for_company("c1", 10).await.unwrap().len(), 1);
}
