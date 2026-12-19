//! Hostile query text is plain text for both matchers.

use super::*;

const HOSTILE: &[&str] = &[
    "\"",
    "\"\"",
    "\"unterminated",
    "unterminated\"",
    "a \" b",
    "'",
    "'; DROP TABLE comms_messages; --",
    "*",
    "**",
    "a*",
    "*a",
    "^a",
    "a^",
    "(",
    ")",
    "()",
    "((a OR b)",
    "a AND",
    "AND",
    "OR",
    "NOT",
    "a NOT",
    "NOT a",
    "a OR OR b",
    "NEAR",
    "NEAR(",
    "NEAR(a b, 2)",
    "NEAR(a",
    "body:",
    "body:a",
    "nosuchcolumn:a",
    "{body nosuch}:a",
    "-a",
    "a -b",
    "- a",
    "+a",
    "a + b",
    "a + + b",
    ":",
    "::",
    ",",
    ".",
    "a.b",
    "\\",
    "a\\",
    "%",
    "_",
    "100%",
    "a_b",
    "\0",
    "a\0b",
    "\u{1F600}",
    "caf\u{e9}",
    "\u{202e}rtl",
    "\t\n\r",
    "<script>alert(1)</script>",
    "{",
    "}",
    "[",
    "]",
    "~",
    "`",
    "|",
    "a | b",
    "&",
    "#",
    "@",
    "=",
    "a = b",
    "rowid:1",
    "rank",
    "bm25(",
    "comms_messages_fts",
    "MATCH",
    "\"a\" \"b",
    "\"\"\"",
    "a\"b\"c\"",
    "\u{24B6}",
    "\u{2160} \u{0301}",
];

async fn hostile_queries_never_fail(h: &Harness) {
    let (a_id, a) = emp();
    let team = h.team("t", &[a_id]).await;
    let plain = h
        .comms
        .post(NewMessage::chat(
            team.id,
            a,
            "plain words about the release",
        ))
        .await
        .unwrap();
    let odd = h
        .comms
        .post(NewMessage::chat(
            team.id,
            a,
            "100% done with a_b and \"quoted\" (parens) AND NEAR OR NOT c++ caf\u{e9}",
        ))
        .await
        .unwrap();

    for query in HOSTILE {
        let result = h.comms.search(a, &SearchQuery::text(*query)).await;
        assert!(result.is_ok(), "query {query:?} failed: {:?}", result.err());
        // And combined with ordinary words and filters.
        let combined = h
            .comms
            .search(
                a,
                &SearchQuery {
                    channel: Some(team.id),
                    ..SearchQuery::text(format!("release {query} words"))
                },
            )
            .await;
        assert!(
            combined.is_ok(),
            "combined query {query:?} failed: {:?}",
            combined.err()
        );
    }
    let huge = "\"x\" OR ".repeat(5000);
    assert!(h.comms.search(a, &SearchQuery::text(huge)).await.is_ok());

    // Operators are searched as the words they are, not interpreted.
    assert_eq!(
        ids(h, a, SearchQuery::text("release NOT words")).await,
        Vec::<MessageId>::new(),
        "NOT is a literal term absent from the plain message"
    );
    assert_eq!(
        ids(h, a, SearchQuery::text("AND NEAR OR NOT")).await,
        vec![odd.id]
    );
    assert_eq!(
        ids(h, a, SearchQuery::text("\"quoted\"")).await,
        vec![odd.id]
    );
    assert_eq!(ids(h, a, SearchQuery::text("(parens)")).await, vec![odd.id]);
    assert_eq!(ids(h, a, SearchQuery::text("100%")).await, vec![odd.id]);
    assert_eq!(ids(h, a, SearchQuery::text("a_b")).await, vec![odd.id]);
    assert_eq!(
        ids(h, a, SearchQuery::text("release")).await,
        vec![plain.id]
    );

    // Nothing was damaged by the injection attempts.
    assert_eq!(
        h.comms
            .list_messages(team.id, a, Default::default())
            .await
            .unwrap()
            .messages
            .len(),
        2
    );
}

#[tokio::test]
async fn hostile_query_text_is_safe_with_fts5() {
    let h = Harness::new().await;
    hostile_queries_never_fail(&h).await;
    // FTS5 folds diacritics: "cafe" finds "café".
    let (_, any) = emp();
    let _ = any;
    assert_eq!(
        h.comms
            .search(Participant::Owner, &SearchQuery::text("cafe"))
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn hostile_query_text_is_safe_with_like() {
    let h = Harness::with_config(CommsConfig {
        guard: GuardConfig::DISABLED,
        force_like_search: true,
        ..Default::default()
    })
    .await;
    hostile_queries_never_fail(&h).await;
    // LIKE wildcards in user text are literal: "%" alone is not a usable term, "1_0" does not match "100".
    assert!(
        h.comms
            .search(Participant::Owner, &SearchQuery::text("1_0"))
            .await
            .unwrap()
            .is_empty()
    );
}
