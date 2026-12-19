//! Full-text search with FTS5 and the LIKE fallback.

use super::*;

#[tokio::test]
async fn fts5_is_available_in_the_bundled_sqlite() {
    let h = Harness::new().await;
    assert_eq!(h.comms.search_backend().await.unwrap(), SearchBackend::Fts5);
    // The index is a real FTS5 table kept in step by triggers.
    let (sql,): (String,) =
        sqlx::query_as("SELECT sql FROM sqlite_master WHERE name = 'comms_messages_fts'")
            .fetch_one(h.db.pool())
            .await
            .unwrap();
    assert!(sql.to_lowercase().contains("fts5"));
    let (opt,): (i64,) = sqlx::query_as("SELECT sqlite_compileoption_used('ENABLE_FTS5')")
        .fetch_one(h.db.pool())
        .await
        .unwrap();
    assert_eq!(opt, 1);
}
/// The same behavioural expectations hold for both text matchers.
async fn full_text_scenarios(h: &Harness) {
    let (a_id, a) = emp();
    let (b_id, b) = emp();
    let team = h.team("backend", &[a_id, b_id]).await;
    let other = h.team("frontend", &[a_id]).await;

    let m1 = h
        .comms
        .post(NewMessage::chat(
            team.id,
            a,
            "The deployment pipeline failed on staging",
        ))
        .await
        .unwrap();
    h.clock.advance_secs(3600);
    let cutoff = h.clock.now();
    let m2 = h
        .comms
        .post(NewMessage::chat(
            team.id,
            b,
            "Deployment fixed, pipeline is green",
        ))
        .await
        .unwrap();
    let blocker = MessagePayload::Blocker(Blocker {
        task: None,
        description: "pipeline credentials expired".into(),
        needs: None,
    });
    let m3 = h
        .comms
        .post(NewMessage::structured(
            team.id,
            a,
            "Blocked: pipeline credentials expired",
            blocker,
        ))
        .await
        .unwrap();
    let m4 = h
        .comms
        .post(NewMessage::chat(
            other.id,
            a,
            "Button colours for the deployment page",
        ))
        .await
        .unwrap();

    // All words must match; results are newest first.
    assert_eq!(
        ids(h, a, SearchQuery::text("deployment pipeline")).await,
        vec![m2.id, m1.id]
    );
    assert_eq!(
        ids(h, a, SearchQuery::text("DEPLOYMENT")).await,
        vec![m4.id, m2.id, m1.id],
        "case-insensitive"
    );
    assert_eq!(
        ids(h, a, SearchQuery::text("deploy")).await,
        vec![m4.id, m2.id, m1.id],
        "word prefixes match"
    );
    assert!(ids(h, a, SearchQuery::text("kubernetes")).await.is_empty());

    // Filters.
    assert_eq!(
        ids(
            h,
            a,
            SearchQuery {
                channel: Some(other.id),
                ..SearchQuery::text("deployment")
            }
        )
        .await,
        vec![m4.id]
    );
    assert_eq!(
        ids(
            h,
            a,
            SearchQuery {
                author: Some(b),
                ..SearchQuery::text("pipeline")
            }
        )
        .await,
        vec![m2.id]
    );
    assert_eq!(
        ids(
            h,
            a,
            SearchQuery {
                kinds: vec![MessageKind::Blocker],
                ..SearchQuery::text("pipeline")
            }
        )
        .await,
        vec![m3.id]
    );
    assert_eq!(
        ids(
            h,
            a,
            SearchQuery {
                kinds: vec![MessageKind::Blocker, MessageKind::Chat],
                ..SearchQuery::text("pipeline")
            }
        )
        .await
        .len(),
        3
    );
    assert_eq!(
        ids(
            h,
            a,
            SearchQuery {
                to: Some(cutoff),
                ..SearchQuery::text("pipeline")
            }
        )
        .await,
        vec![m1.id]
    );
    assert_eq!(
        ids(
            h,
            a,
            SearchQuery {
                from: Some(cutoff),
                ..SearchQuery::text("pipeline")
            }
        )
        .await,
        vec![m3.id, m2.id]
    );
    assert_eq!(
        ids(
            h,
            a,
            SearchQuery {
                limit: 1,
                ..SearchQuery::text("pipeline")
            }
        )
        .await,
        vec![m3.id]
    );
    // Filters alone list without text; no text and no filter lists nothing.
    assert_eq!(
        ids(
            h,
            a,
            SearchQuery {
                kinds: vec![MessageKind::Blocker],
                ..Default::default()
            }
        )
        .await,
        vec![m3.id]
    );
    assert!(ids(h, a, SearchQuery::default()).await.is_empty());
    assert!(ids(h, a, SearchQuery::text("   ")).await.is_empty());

    // Access: b is not in the frontend channel; the owner sees everything.
    assert_eq!(
        ids(h, b, SearchQuery::text("deployment")).await,
        vec![m2.id, m1.id]
    );
    assert_eq!(
        ids(h, Participant::Owner, SearchQuery::text("deployment"))
            .await
            .len(),
        3
    );
    let (_, stranger) = emp();
    assert!(
        ids(h, stranger, SearchQuery::text("deployment"))
            .await
            .is_empty()
    );
    // Task discussions are open, so they are searchable by anyone.
    let comment = h
        .comms
        .comment_on_task(
            TaskId::new(),
            a,
            "deployment checklist attached",
            MessagePayload::Chat,
        )
        .await
        .unwrap();
    assert_eq!(
        ids(h, stranger, SearchQuery::text("deployment")).await,
        vec![comment.id]
    );

    // The index follows edits and deletions.
    h.comms
        .edit_message(m1.id, a, "The rollout failed on staging")
        .await
        .unwrap();
    assert_eq!(
        ids(
            h,
            a,
            SearchQuery {
                channel: Some(team.id),
                ..SearchQuery::text("deployment")
            }
        )
        .await,
        vec![m2.id]
    );
    assert_eq!(ids(h, a, SearchQuery::text("rollout")).await, vec![m1.id]);
    h.comms.delete_message(m2.id, b).await.unwrap();
    assert!(
        ids(
            h,
            a,
            SearchQuery {
                channel: Some(team.id),
                ..SearchQuery::text("deployment")
            }
        )
        .await
        .is_empty()
    );
    assert!(
        ids(
            h,
            a,
            SearchQuery {
                author: Some(b),
                ..Default::default()
            }
        )
        .await
        .is_empty(),
        "deleted messages are not listed by filters either"
    );
}

#[tokio::test]
async fn full_text_search_with_fts5() {
    let h = Harness::new().await;
    assert_eq!(h.comms.search_backend().await.unwrap(), SearchBackend::Fts5);
    full_text_scenarios(&h).await;
}

#[tokio::test]
async fn full_text_search_with_the_like_fallback() {
    let h = Harness::with_config(CommsConfig {
        guard: GuardConfig::DISABLED,
        force_like_search: true,
        ..Default::default()
    })
    .await;
    assert_eq!(h.comms.search_backend().await.unwrap(), SearchBackend::Like);
    full_text_scenarios(&h).await;
}

#[tokio::test]
async fn fallback_engages_when_the_index_is_missing() {
    let h = Harness::new().await;
    let (a_id, a) = emp();
    let team = h.team("t", &[a_id]).await;
    // Simulate an SQLite build without FTS5: no index table, no triggers.
    for stmt in [
        "DROP TRIGGER comms_messages_fts_ai",
        "DROP TRIGGER comms_messages_fts_ad",
        "DROP TRIGGER comms_messages_fts_au",
        "DROP TABLE comms_messages_fts",
    ] {
        sqlx::query(stmt).execute(h.db.pool()).await.unwrap();
    }
    let m = h
        .comms
        .post(NewMessage::chat(
            team.id,
            a,
            "still findable without the index",
        ))
        .await
        .unwrap();
    assert_eq!(h.comms.search_backend().await.unwrap(), SearchBackend::Like);
    assert_eq!(ids(&h, a, SearchQuery::text("findable")).await, vec![m.id]);
}
