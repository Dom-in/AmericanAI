//! Full-text search.

use super::*;

#[tokio::test]
async fn search_uses_fts5_and_survives_hostile_input() {
    let fx = Fx::new().await;
    let mk = |title: &str, description: &str| NewTask {
        description: description.into(),
        ..fx.new_task(title)
    };
    let docs = fx
        .svc
        .create_task(mk("Write onboarding docs", "explain the login flow"))
        .await
        .unwrap();
    let login = fx
        .svc
        .create_task(NewTask {
            priority: Priority::High,
            ..mk(
                "Fix login redirect loop",
                "users bounce between pages after signing in",
            )
        })
        .await
        .unwrap();
    fx.svc
        .create_task(mk("Database migration", "move to the new schema"))
        .await
        .unwrap();
    let other = fx.add_company("Other").await;
    fx.svc
        .create_task(NewTask::new(other, "login for another company"))
        .await
        .unwrap();
    let all = TaskFilter::default();
    let relevance = TaskSort::by(SortKey::Relevance);

    // The bundled SQLite has FTS5; the index is built over existing tasks.
    assert_eq!(fx.svc.search_backend().await.unwrap(), SearchBackend::Fts5);
    let hits = fx
        .svc
        .search_tasks(fx.company, "login", &all, relevance)
        .await
        .unwrap();
    assert_eq!(
        titles(&hits),
        ["Fix login redirect loop", "Write onboarding docs"],
        "title matches rank above description matches; other companies never appear"
    );
    // Prefixes match, words are ANDed, case is ignored.
    let hits = fx
        .svc
        .search_tasks(fx.company, "ONBOARD", &all, relevance)
        .await
        .unwrap();
    assert_eq!(titles(&hits), ["Write onboarding docs"]);
    let hits = fx
        .svc
        .search_tasks(fx.company, "login docs", &all, relevance)
        .await
        .unwrap();
    assert_eq!(titles(&hits), ["Write onboarding docs"]);
    assert!(
        fx.svc
            .search_tasks(fx.company, "kubernetes", &all, relevance)
            .await
            .unwrap()
            .is_empty()
    );
    // Filters narrow a search; another sort key reorders the matches.
    let high = TaskFilter::default().with_priority(Priority::High);
    let hits = fx
        .svc
        .search_tasks(fx.company, "login", &high, relevance)
        .await
        .unwrap();
    assert_eq!(titles(&hits), ["Fix login redirect loop"]);
    let hits = fx
        .svc
        .search_tasks(fx.company, "login", &all, TaskSort::by(SortKey::Created))
        .await
        .unwrap();
    assert_eq!(
        titles(&hits),
        ["Write onboarding docs", "Fix login redirect loop"]
    );
    // A blank query is just the filter.
    assert_eq!(
        fx.svc
            .search_tasks(fx.company, "   ", &all, relevance)
            .await
            .unwrap()
            .len(),
        3
    );

    // The index follows edits and new tasks.
    fx.svc
        .update_task(
            login.id,
            TaskPatch {
                title: Some("Fix signin redirect loop".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let hits = fx
        .svc
        .search_tasks(fx.company, "login", &all, relevance)
        .await
        .unwrap();
    assert_eq!(hits.iter().map(|t| t.id).collect::<Vec<_>>(), vec![docs.id]);
    let fresh = fx
        .svc
        .create_task(mk("Rotate API keys", "quarterly"))
        .await
        .unwrap();
    let hits = fx
        .svc
        .search_tasks(fx.company, "rotate", &all, relevance)
        .await
        .unwrap();
    assert_eq!(
        hits.iter().map(|t| t.id).collect::<Vec<_>>(),
        vec![fresh.id]
    );

    // Punctuation-only queries cannot be FTS queries; they match literally.
    let urgent = fx
        .svc
        .create_task(mk("Urgent !!!", "c++ & c# build"))
        .await
        .unwrap();
    let hits = fx
        .svc
        .search_tasks(fx.company, "!!!", &all, relevance)
        .await
        .unwrap();
    assert_eq!(
        hits.iter().map(|t| t.id).collect::<Vec<_>>(),
        vec![urgent.id]
    );

    // Nothing a user can type is an error, and nothing is executed.
    let long = "x ".repeat(5000);
    let hostile = [
        "\"",
        "\"unterminated",
        "'; DROP TABLE tasks; --",
        "NEAR(",
        "login AND",
        "OR",
        "NOT",
        "*",
        "login*",
        "^login",
        "-login",
        "title:login",
        "{title description}: login",
        "(((",
        ")))",
        "a\"b\"c",
        "\\",
        "%_%",
        "\u{0}\u{1}\u{7f}",
        "\u{202e}login",
        "ünïcödé 日本語 🚀",
        "' OR '1'='1",
        "login + docs",
        "\"login\" NEAR/2 \"docs\"",
        long.as_str(),
    ];
    for query in hostile {
        let result = fx
            .svc
            .search_tasks(fx.company, query, &all, relevance)
            .await;
        assert!(result.is_ok(), "query {query:?} failed: {:?}", result.err());
        // The same text as a plain list filter is equally harmless.
        let listed = fx
            .svc
            .list_tasks(&TaskFilter::company(fx.company).with_text(query))
            .await;
        assert!(
            listed.is_ok(),
            "filter {query:?} failed: {:?}",
            listed.err()
        );
    }
    assert_eq!(
        fx.svc
            .list_tasks(&TaskFilter::company(fx.company))
            .await
            .unwrap()
            .len(),
        5,
        "the tasks table is intact"
    );
    // Operators typed by a user are searched as words, not obeyed.
    let hits = fx
        .svc
        .search_tasks(fx.company, "login OR migration", &all, relevance)
        .await
        .unwrap();
    assert!(hits.is_empty(), "OR is just another word that must match");
}
