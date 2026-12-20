//! An in-memory database must keep its schema and data for as long as the
//! `Db` lives, even when a database call is cancelled half-way.

use aai_storage::Db;
use std::time::Duration;

/// A caller that gives up on a query (a `select!`, a timeout, an aborted
/// task) can drop the pool's acquire while it is checking the idle
/// connection. sqlx then closes that connection; with it went the whole
/// in-memory database, and the next query opened a fresh, empty one
/// ("no such table").
#[tokio::test]
async fn a_cancelled_acquire_does_not_lose_the_in_memory_database() {
    let db = Db::open_in_memory().await.unwrap();
    db.settings().set("kept", &"yes").await.unwrap();
    for _ in 0..200 {
        // Polls the acquire once, then drops it: the cancellation under test.
        let _ = tokio::time::timeout(Duration::ZERO, db.pool().acquire()).await;
        let kept: Option<String> = db.settings().get("kept").await.unwrap();
        assert_eq!(kept.as_deref(), Some("yes"));
    }
}
