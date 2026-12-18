use crate::common::world;
use aai_core::id::{EmployeeId, RunId};
use aai_undo::{RestoreOptions, Retention, UndoError, sha256_hex};
use chrono::{Duration, Utc};

/// A run that modified one pre-existing file of `size` distinct bytes.
async fn run_with(w: &crate::common::World, rel: &str, fill: u8, size: usize) -> RunId {
    std::fs::write(w.path(rel), vec![fill; size]).unwrap();
    let run = RunId::new();
    w.tool_write(run, EmployeeId::new(), rel, b"").await;
    run
}

#[tokio::test]
async fn old_runs_are_pruned_but_kept_runs_stay() {
    let w = world().await;
    let a = run_with(&w, "a.bin", b'a', 100).await;
    let b = run_with(&w, "b.bin", b'b', 100).await;
    w.undo.set_kept(b, true).await.unwrap();
    // 3 blobs: two "before" contents and the shared empty "after".
    assert_eq!(w.blob_files(), 3);

    let policy = Retention {
        max_age_days: Some(7),
        max_total_bytes: None,
    };
    let none = w.undo.prune(policy, Utc::now()).await.unwrap();
    assert!(none.runs_removed.is_empty());
    assert_eq!(none.blobs_removed, 0);

    let report = w
        .undo
        .prune(policy, Utc::now() + Duration::days(8))
        .await
        .unwrap();
    assert_eq!(report.runs_removed, vec![a]);
    assert_eq!(report.blobs_removed, 1);
    assert_eq!(report.bytes_freed, 100);
    assert_eq!(report.bytes_remaining, 100);
    assert_eq!(w.blob_files(), 2);
    assert!(matches!(w.undo.run(a).await, Err(UndoError::NotFound(_))));
    // The kept run still restores.
    let recs = w
        .undo
        .restore_run(b, &w.owner, RestoreOptions::default())
        .await
        .unwrap();
    assert_eq!(w.read("b.bin").unwrap(), vec![b'b'; 100], "{recs:?}");
}

#[tokio::test]
async fn the_size_cap_drops_oldest_unkept_runs_first() {
    let w = world().await;
    let r1 = run_with(&w, "1.bin", b'1', 1000).await;
    let r2 = run_with(&w, "2.bin", b'2', 1000).await;
    let r3 = run_with(&w, "3.bin", b'3', 1000).await;
    let r4 = run_with(&w, "4.bin", b'4', 1000).await;
    w.undo.set_kept(r1, true).await.unwrap();

    let report = w
        .undo
        .prune(
            Retention {
                max_age_days: None,
                max_total_bytes: Some(2500),
            },
            Utc::now(),
        )
        .await
        .unwrap();
    // Oldest unkept are r2 then r3; r1 is kept, r4 fits.
    assert_eq!(report.runs_removed, vec![r2, r3]);
    assert_eq!(report.bytes_remaining, 2000);
    assert!(w.undo.run(r1).await.is_ok());
    assert!(w.undo.run(r4).await.is_ok());

    // A cap that only kept runs exceed leaves them alone.
    w.undo.set_kept(r4, true).await.unwrap();
    let report = w
        .undo
        .prune(
            Retention {
                max_age_days: None,
                max_total_bytes: Some(10),
            },
            Utc::now(),
        )
        .await
        .unwrap();
    assert!(report.runs_removed.is_empty());
    assert_eq!(report.bytes_remaining, 2000);
}

#[tokio::test]
async fn content_shared_with_a_remaining_run_is_not_deleted() {
    let w = world().await;
    std::fs::write(w.path("a.txt"), "shared\n").unwrap();
    std::fs::write(w.path("b.txt"), "shared\n").unwrap();
    let (old, new) = (RunId::new(), RunId::new());
    w.tool_write(old, EmployeeId::new(), "a.txt", b"x").await;
    w.undo.set_kept(old, false).await.unwrap();
    let report = w
        .undo
        .prune(
            Retention {
                max_age_days: Some(1),
                max_total_bytes: None,
            },
            Utc::now() + Duration::days(2),
        )
        .await
        .unwrap();
    assert_eq!(report.runs_removed, vec![old]);
    assert_eq!(w.blob_files(), 0);

    std::fs::write(w.path("a.txt"), "shared\n").unwrap();
    w.tool_write(old, EmployeeId::new(), "a.txt", b"y").await;
    w.tool_write(new, EmployeeId::new(), "b.txt", b"z").await;
    // Prune only the first run (as if it were older): the shared blob stays.
    aai_storage::sqlx::query(
        "UPDATE undo_runs SET created_at = '2000-01-01T00:00:00.000000Z' WHERE run_id = ?",
    )
    .bind(old.to_string())
    .execute(w.db.pool())
    .await
    .unwrap();
    let report = w
        .undo
        .prune(
            Retention {
                max_age_days: Some(1),
                max_total_bytes: None,
            },
            Utc::now(),
        )
        .await
        .unwrap();
    assert_eq!(report.runs_removed, vec![old]);
    assert_eq!(
        w.undo.blob_size(&sha256_hex(b"shared\n")).await.unwrap(),
        Some(7)
    );
    let recs = w
        .undo
        .restore_run(new, &w.owner, RestoreOptions::default())
        .await
        .unwrap();
    assert_eq!(w.read("b.txt").unwrap(), b"shared\n", "{recs:?}");
}

#[tokio::test]
async fn keeping_an_unknown_run_fails() {
    let w = world().await;
    let r = w.undo.set_kept(RunId::new(), true).await;
    assert!(matches!(r, Err(UndoError::NotFound(_))), "{r:?}");
}
