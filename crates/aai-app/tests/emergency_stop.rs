//! The emergency stop against a database that cannot be written: locked by
//! another writer, or refusing every write (as with a full disk). From the
//! desk and from the phone, and what a restart finds.

use aai_app::AppCore;
use aai_app::phone_link::CoreStop;
use aai_gateway::MemorySecretStore;
use aai_ownerlink::{ChannelKind, EmergencyStop, StopRequest};
use aai_security::AuditQuery;
use aai_storage::Db;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

async fn start(dir: &Path) -> AppCore {
    let db = Db::open(&dir.join("americanai.db")).await.unwrap();
    let secrets = Arc::new(MemorySecretStore::default());
    AppCore::assemble(db, secrets, dir.join("work"))
        .await
        .unwrap()
}

async fn eventually(what: &str, mut holds: impl AsyncFnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(60);
    while Instant::now() < until {
        if holds().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("timed out waiting for: {what}");
}

#[derive(Clone, Copy, Debug)]
enum From {
    Desk,
    Phone,
}

/// Engage, and return whether the caller was told that it is saved.
async fn engage(core: AppCore, from: From) -> bool {
    match from {
        From::Desk => {
            let saved = core.engage_emergency_stop().await.saved;
            core.record_emergency_stop(None, "engaged from the test desk".into())
                .await;
            saved
        }
        From::Phone => {
            let request = StopRequest {
                channel: ChannelKind::Telegram,
                sender_hash: "ab".repeat(32),
                at: chrono::Utc::now(),
            };
            CoreStop::new(core).engage(&request).await.saved
        }
    }
}

async fn stops_on_record(core: &AppCore) -> usize {
    let query = AuditQuery {
        action: Some("emergency.stop".into()),
        ..Default::default()
    };
    let found = core.security.audit().query(&query).await.unwrap();
    found.entries.len()
}

/// Every write of the setting and of the audit trail fails.
async fn refuse_writes(core: &AppCore) {
    for table in ["settings", "security_audit"] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE TRIGGER refuse_{table} BEFORE INSERT ON {table}
             BEGIN SELECT RAISE(FAIL, 'database or disk is full'); END"
        )))
        .execute(core.db.pool())
        .await
        .unwrap();
    }
}

async fn allow_writes(core: &AppCore) {
    for table in ["settings", "security_audit"] {
        sqlx::query(sqlx::AssertSqlSafe(format!("DROP TRIGGER refuse_{table}")))
            .execute(core.db.pool())
            .await
            .unwrap();
    }
}

async fn locked(from: From) {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path()).await;
    let writer = aai_storage::begin_write(core.db.pool()).await.unwrap();

    let engaging = tokio::spawn(engage(core.clone(), from));
    let asked = Instant::now();
    while !core.is_stopped() {
        assert!(
            asked.elapsed() < Duration::from_secs(2),
            "{from:?}: the stop waited for the database"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(!engaging.await.unwrap(), "{from:?}: told it was saved");
    assert!(core.is_stopped() && !core.is_stop_saved());

    // The lock goes away: saved and put on record without the owner.
    writer.rollback().await.unwrap();
    eventually("the stop is saved", async || core.is_stop_saved()).await;
    eventually("the stop is on record", async || {
        stops_on_record(&core).await == 1
    })
    .await;
    assert!(core.is_stopped());
    assert!(start(dir.path()).await.is_stopped(), "survives a restart");
}

async fn refused(from: From) {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path()).await;
    refuse_writes(&core).await;

    assert!(
        !engage(core.clone(), from).await,
        "{from:?}: told it was saved"
    );
    assert!(core.is_stopped() && !core.is_stop_saved());
    // What the owner is warned of: a restart now would not know of the stop.
    assert!(!start(dir.path()).await.is_stopped());
    // Releasing needs the save, so everything stays stopped.
    assert!(core.release_emergency_stop().await.is_err());
    assert!(core.is_stopped());

    allow_writes(&core).await;
    eventually("the stop is saved", async || core.is_stop_saved()).await;
    eventually("the stop is on record", async || {
        stops_on_record(&core).await == 1
    })
    .await;
    assert!(start(dir.path()).await.is_stopped(), "survives a restart");

    core.release_emergency_stop().await.unwrap();
    assert!(!core.is_stopped() && core.is_stop_saved());
    assert!(!start(dir.path()).await.is_stopped());
}

#[tokio::test]
async fn the_desk_stops_everything_while_the_database_is_locked() {
    locked(From::Desk).await;
}

#[tokio::test]
async fn the_phone_stops_everything_while_the_database_is_locked() {
    locked(From::Phone).await;
}

#[tokio::test]
async fn the_desk_stops_everything_when_writing_fails() {
    refused(From::Desk).await;
}

#[tokio::test]
async fn the_phone_stops_everything_when_writing_fails() {
    refused(From::Phone).await;
}

#[tokio::test]
async fn a_stop_during_a_slow_release_wins() {
    let dir = tempfile::tempdir().unwrap();
    let core = start(dir.path()).await;
    assert!(core.engage_emergency_stop().await.saved);

    // The release waits for another writer; the owner stops again.
    let writer = aai_storage::begin_write(core.db.pool()).await.unwrap();
    let releasing = tokio::spawn({
        let core = core.clone();
        async move { core.release_emergency_stop().await }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    let engaging = tokio::spawn({
        let core = core.clone();
        async move { core.engage_emergency_stop().await }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    writer.rollback().await.unwrap();

    assert!(releasing.await.unwrap().is_err());
    assert!(engaging.await.unwrap().saved);
    assert!(core.is_stopped());
    assert!(start(dir.path()).await.is_stopped(), "survives a restart");
}
