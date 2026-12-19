use crate::common::{dir_link, world};
use aai_core::id::{EmployeeId, RunId};
use aai_security::{Actor, ActorKind};
use aai_storage::sqlx;
use aai_undo::{RestoreOptions, RestoreOutcome, RestoreRecord, UndoError, sha256_hex};

const FORCE: RestoreOptions = RestoreOptions { force: true };

fn outcome_of<'a>(records: &'a [RestoreRecord], rel: &str) -> &'a RestoreRecord {
    records.iter().find(|r| r.rel_path == rel).unwrap()
}

#[tokio::test]
async fn restoring_a_run_puts_back_modified_created_and_deleted_files() {
    let w = world().await;
    std::fs::write(w.path("keep.txt"), "before\n").unwrap();
    std::fs::write(w.path("gone.txt"), "was here\n").unwrap();
    let (run, emp) = (RunId::new(), EmployeeId::new());
    w.tool_write(run, emp, "keep.txt", b"after\n").await;
    w.tool_write(run, emp, "made/new.txt", b"new\n").await;
    w.tool_delete(run, emp, "gone.txt").await;

    let records = w
        .undo
        .restore_run(run, &w.owner, RestoreOptions::default())
        .await
        .unwrap();
    assert_eq!(records.len(), 3);
    assert_eq!(
        outcome_of(&records, "keep.txt").outcome,
        RestoreOutcome::Restored
    );
    assert_eq!(
        outcome_of(&records, "made/new.txt").outcome,
        RestoreOutcome::Removed
    );
    assert_eq!(
        outcome_of(&records, "gone.txt").outcome,
        RestoreOutcome::Restored
    );
    assert_eq!(w.read("keep.txt").unwrap(), b"before\n");
    assert_eq!(w.read("gone.txt").unwrap(), b"was here\n");
    assert_eq!(w.read("made/new.txt"), None);
    for r in &records {
        assert_eq!(r.actor.kind(), ActorKind::Human);
        assert_eq!(r.employee_id, emp);
        assert!(!r.forced);
    }
    // What the restore overwrote is kept.
    let keep = outcome_of(&records, "keep.txt");
    assert_eq!(
        keep.replaced_hash.as_deref(),
        Some(sha256_hex(b"after\n").as_str())
    );
    assert!(
        w.undo
            .files(run)
            .await
            .unwrap()
            .iter()
            .all(|f| f.restored_at.is_some())
    );

    // Again: nothing left to do.
    let again = w
        .undo
        .restore_run(run, &w.owner, RestoreOptions::default())
        .await
        .unwrap();
    assert!(
        again
            .iter()
            .all(|r| r.outcome == RestoreOutcome::AlreadyRestored)
    );

    let stored: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM undo_restores WHERE run_id = ?")
        .bind(run.to_string())
        .fetch_one(w.db.pool())
        .await
        .unwrap();
    assert_eq!(stored, 6);
}

#[tokio::test]
async fn an_owner_edit_after_the_run_is_a_conflict_unless_forced() {
    let w = world().await;
    std::fs::write(w.path("doc.md"), "v1\n").unwrap();
    let (run, emp) = (RunId::new(), EmployeeId::new());
    w.tool_write(run, emp, "doc.md", b"v2 by employee\n").await;
    std::fs::write(w.path("doc.md"), "v3 by owner\n").unwrap();

    let r = w
        .undo
        .restore_file(run, &w.path("doc.md"), &w.owner, RestoreOptions::default())
        .await
        .unwrap();
    assert_eq!(r.outcome, RestoreOutcome::Conflict);
    assert!(r.detail.contains("changed after the run"), "{}", r.detail);
    assert_eq!(w.read("doc.md").unwrap(), b"v3 by owner\n");

    let r = w
        .undo
        .restore_file(run, &w.path("doc.md"), &w.owner, FORCE)
        .await
        .unwrap();
    assert_eq!(r.outcome, RestoreOutcome::Restored);
    assert!(r.forced);
    assert_eq!(w.read("doc.md").unwrap(), b"v1\n");
    // The owner's edit is recoverable from the store.
    let h = sha256_hex(b"v3 by owner\n");
    assert_eq!(r.replaced_hash.as_deref(), Some(h.as_str()));
    assert_eq!(w.undo.blob_size(&h).await.unwrap(), Some(12));
}

#[tokio::test]
async fn an_owner_recreating_a_file_the_run_deleted_is_a_conflict() {
    let w = world().await;
    std::fs::write(w.path("a.txt"), "orig\n").unwrap();
    let (run, emp) = (RunId::new(), EmployeeId::new());
    w.tool_delete(run, emp, "a.txt").await;
    std::fs::write(w.path("a.txt"), "owner's\n").unwrap();
    let recs = w
        .undo
        .restore_run(run, &w.owner, RestoreOptions::default())
        .await
        .unwrap();
    assert_eq!(recs[0].outcome, RestoreOutcome::Conflict);
    assert_eq!(w.read("a.txt").unwrap(), b"owner's\n");
}

#[tokio::test]
async fn an_unrecorded_result_is_treated_as_a_possible_edit() {
    let w = world().await;
    let (run, emp) = (RunId::new(), EmployeeId::new());
    w.undo
        .snapshot_before_write(run, emp, &w.path("n.txt"))
        .await
        .unwrap();
    std::fs::write(w.path("n.txt"), "x").unwrap();
    let recs = w
        .undo
        .restore_run(run, &w.owner, RestoreOptions::default())
        .await
        .unwrap();
    assert_eq!(recs[0].outcome, RestoreOutcome::Conflict);
    assert!(recs[0].detail.contains("never recorded"));
    let recs = w.undo.restore_run(run, &w.owner, FORCE).await.unwrap();
    assert_eq!(recs[0].outcome, RestoreOutcome::Removed);
    assert_eq!(w.read("n.txt"), None);
}

#[tokio::test]
async fn only_a_person_may_restore() {
    let w = world().await;
    std::fs::write(w.path("a.txt"), "orig").unwrap();
    let (run, emp) = (RunId::new(), EmployeeId::new());
    w.tool_write(run, emp, "a.txt", b"changed").await;
    for actor in [Actor::Employee(emp), Actor::System] {
        let r = w.undo.restore_run(run, &actor, FORCE).await;
        assert!(matches!(r, Err(UndoError::NotHuman(_))), "{r:?}");
        let r = w
            .undo
            .restore_file(run, &w.path("a.txt"), &actor, FORCE)
            .await;
        assert!(matches!(r, Err(UndoError::NotHuman(_))), "{r:?}");
    }
    assert_eq!(w.read("a.txt").unwrap(), b"changed");
}

#[tokio::test]
async fn restoring_one_file_leaves_the_others() {
    let w = world().await;
    let (run, emp) = (RunId::new(), EmployeeId::new());
    w.tool_write(run, emp, "a.txt", b"a").await;
    w.tool_write(run, emp, "b.txt", b"b").await;
    let r = w
        .undo
        .restore_file(run, &w.path("a.txt"), &w.owner, RestoreOptions::default())
        .await
        .unwrap();
    assert_eq!(r.outcome, RestoreOutcome::Removed);
    assert_eq!(w.read("a.txt"), None);
    assert_eq!(w.read("b.txt").unwrap(), b"b");
    let r = w
        .undo
        .restore_file(run, &w.path("c.txt"), &w.owner, RestoreOptions::default())
        .await;
    assert!(matches!(r, Err(UndoError::NotFound(_))), "{r:?}");
}

#[tokio::test]
async fn a_folder_swapped_for_a_link_after_the_run_fails_that_file_only() {
    let w = world().await;
    let (run, emp) = (RunId::new(), EmployeeId::new());
    w.tool_write(run, emp, "sub/x.txt", b"x").await;
    w.tool_write(run, emp, "y.txt", b"y").await;
    std::fs::remove_dir_all(w.path("sub")).unwrap();
    std::fs::write(w.outside.path().join("x.txt"), "x").unwrap();
    dir_link(&w.path("sub"), w.outside.path());

    let recs = w.undo.restore_run(run, &w.owner, FORCE).await.unwrap();
    let x = outcome_of(&recs, "sub/x.txt");
    assert_eq!(x.outcome, RestoreOutcome::Failed);
    assert!(x.detail.contains("outside"), "{}", x.detail);
    assert!(
        w.outside.path().join("x.txt").exists(),
        "outside file untouched"
    );
    assert_eq!(outcome_of(&recs, "y.txt").outcome, RestoreOutcome::Removed);
}
