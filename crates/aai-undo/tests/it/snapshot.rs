use crate::common::{world, world_with};
use aai_core::id::{EmployeeId, RunId};
use aai_undo::{AfterSource, AfterState, ChangeKind, Diff, UndoError, sha256_hex};

fn text(d: &Diff) -> &str {
    match d {
        Diff::Text { unified } => unified,
        other => panic!("expected a text diff, got {other:?}"),
    }
}

#[tokio::test]
async fn first_snapshot_per_run_wins_and_the_diff_spans_the_whole_run() {
    let w = world().await;
    std::fs::write(w.path("notes.txt"), "one\ntwo\nthree\n").unwrap();
    let (run, emp) = (RunId::new(), EmployeeId::new());

    let s = w
        .undo
        .snapshot_before_write(run, emp, &w.path("notes.txt"))
        .await
        .unwrap();
    assert!(s.first && s.existed_before);
    assert_eq!(s.rel_path, "notes.txt");
    std::fs::write(w.path("notes.txt"), "one\n2\nthree\n").unwrap();
    // A second write in the same run does not replace the snapshot.
    let again = w
        .undo
        .snapshot_before_write(run, emp, &w.path("notes.txt"))
        .await
        .unwrap();
    assert!(!again.first && again.existed_before);
    std::fs::write(w.path("notes.txt"), "one\n2\nthree\nfour\n").unwrap();
    w.undo
        .record_after_write(run, &w.path("notes.txt"))
        .await
        .unwrap();

    let changes = w.undo.changes(run).await.unwrap();
    assert_eq!(changes.run.employee_id, emp);
    assert_eq!(changes.run.files, 1);
    let c = &changes.files[0];
    assert_eq!(c.kind, ChangeKind::Modified);
    assert_eq!(c.after_source, AfterSource::Recorded);
    assert_eq!(
        c.file.before_hash.as_deref(),
        Some(sha256_hex(b"one\ntwo\nthree\n").as_str())
    );
    assert_eq!(
        text(&c.diff),
        "--- a/notes.txt\n+++ b/notes.txt\n@@ -1,3 +1,4 @@\n one\n-two\n+2\n three\n+four\n"
    );
}

#[tokio::test]
async fn created_and_deleted_files_are_listed_with_their_kind() {
    let w = world().await;
    std::fs::write(w.path("old.txt"), "bye\n").unwrap();
    let (run, emp) = (RunId::new(), EmployeeId::new());
    w.tool_write(run, emp, "src/new.rs", b"fn main() {}\n")
        .await;
    w.tool_delete(run, emp, "old.txt").await;

    let files = w.undo.changes(run).await.unwrap().files;
    assert_eq!(files.len(), 2);
    let old = files.iter().find(|f| f.file.rel_path == "old.txt").unwrap();
    assert_eq!(old.kind, ChangeKind::Deleted);
    assert_eq!(old.file.after, AfterState::Absent);
    assert!(text(&old.diff).starts_with("--- a/old.txt\n+++ /dev/null\n"));
    let new = files
        .iter()
        .find(|f| f.file.rel_path == "src/new.rs")
        .unwrap();
    assert_eq!(new.kind, ChangeKind::Created);
    assert_eq!(new.file.before_hash, None);
    assert!(text(&new.diff).contains("+++ b/src/new.rs\n@@ -0,0 +1,1 @@\n+fn main() {}\n"));
}

#[tokio::test]
async fn without_a_recorded_result_the_diff_uses_the_disk_and_finish_run_records_it() {
    let w = world().await;
    let (run, emp) = (RunId::new(), EmployeeId::new());
    let p = w.path("a.txt");
    w.undo.snapshot_before_write(run, emp, &p).await.unwrap();
    std::fs::write(&p, "x\n").unwrap();
    let c = &w.undo.changes(run).await.unwrap().files[0];
    assert_eq!(c.after_source, AfterSource::Disk);
    assert_eq!(c.file.after, AfterState::Unrecorded);
    assert_eq!(c.kind, ChangeKind::Created);

    w.undo.finish_run(run).await.unwrap();
    let c = &w.undo.changes(run).await.unwrap().files[0];
    assert_eq!(c.after_source, AfterSource::Recorded);
    assert_eq!(
        c.file.after,
        AfterState::Present {
            hash: sha256_hex(b"x\n")
        }
    );
}

#[tokio::test]
async fn binary_files_are_summarised_by_size_and_hash() {
    let w = world().await;
    std::fs::write(w.path("img.bin"), [0u8, 1, 2, 3]).unwrap();
    let (run, emp) = (RunId::new(), EmployeeId::new());
    w.tool_write(run, emp, "img.bin", &[0u8, 9, 9]).await;
    let c = &w.undo.changes(run).await.unwrap().files[0];
    match &c.diff {
        Diff::Summary {
            reason,
            before_size,
            after_size,
            after_hash,
            ..
        } => {
            assert_eq!(reason, "binary file");
            assert_eq!((*before_size, *after_size), (Some(4), Some(3)));
            assert_eq!(
                after_hash.as_deref(),
                Some(sha256_hex(&[0u8, 9, 9]).as_str())
            );
        }
        other => panic!("expected a summary, got {other:?}"),
    }
}

#[tokio::test]
async fn a_run_belongs_to_one_employee() {
    let w = world().await;
    let run = RunId::new();
    w.tool_write(run, EmployeeId::new(), "a.txt", b"1").await;
    for rel in ["a.txt", "b.txt"] {
        let r = w
            .undo
            .snapshot_before_write(run, EmployeeId::new(), &w.path(rel))
            .await;
        assert!(
            matches!(r, Err(UndoError::EmployeeMismatch { .. })),
            "{rel}: {r:?}"
        );
    }
}

#[tokio::test]
async fn recording_a_path_that_was_never_snapshotted_fails() {
    let w = world().await;
    let r = w
        .undo
        .record_after_write(RunId::new(), &w.path("a.txt"))
        .await;
    assert!(matches!(r, Err(UndoError::NotFound(_))), "{r:?}");
    let r = w.undo.changes(RunId::new()).await;
    assert!(matches!(r, Err(UndoError::NotFound(_))), "{r:?}");
}

#[tokio::test]
async fn files_over_the_limit_are_refused_not_skipped() {
    let w = world_with(8).await;
    std::fs::write(w.path("big.txt"), "123456789").unwrap();
    let r = w
        .undo
        .snapshot_before_write(RunId::new(), EmployeeId::new(), &w.path("big.txt"))
        .await;
    assert!(
        matches!(
            r,
            Err(UndoError::TooLarge {
                size: 9,
                limit: 8,
                ..
            })
        ),
        "{r:?}"
    );
}

#[tokio::test]
async fn identical_content_is_stored_once() {
    let w = world().await;
    std::fs::write(w.path("a.txt"), "same\n").unwrap();
    std::fs::write(w.path("b.txt"), "same\n").unwrap();
    let emp = EmployeeId::new();
    let (r1, r2) = (RunId::new(), RunId::new());
    w.undo
        .snapshot_before_write(r1, emp, &w.path("a.txt"))
        .await
        .unwrap();
    w.undo
        .snapshot_before_write(r2, emp, &w.path("b.txt"))
        .await
        .unwrap();
    assert_eq!(w.blob_files(), 1);
    assert_eq!(
        w.undo.blob_size(&sha256_hex(b"same\n")).await.unwrap(),
        Some(5)
    );
    let runs = w.undo.recent_runs(10).await.unwrap();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].run_id, r2, "newest first");
}

#[tokio::test]
async fn a_tampered_snapshot_is_reported_as_corrupt() {
    let w = world().await;
    std::fs::write(w.path("a.txt"), "orig\n").unwrap();
    let run = RunId::new();
    w.tool_write(run, EmployeeId::new(), "a.txt", b"new\n")
        .await;
    let h = sha256_hex(b"orig\n");
    std::fs::write(w.store_dir().join(&h[..2]).join(&h), "evil\n").unwrap();
    let r = w.undo.changes(run).await;
    assert!(matches!(r, Err(UndoError::Corrupt(_))), "{r:?}");
}

/// An agent app wrote already: what was there before comes from the caller.
#[tokio::test]
async fn files_written_outside_the_tools_are_recorded_with_what_was_there_before() {
    let w = world().await;
    let (run, emp) = (RunId::new(), EmployeeId::new());
    std::fs::write(w.path("menu.txt"), "soup\ncake\n").unwrap();
    std::fs::write(w.path("new.txt"), "hi\n").unwrap();
    let record = async |name: &str, before: Option<&[u8]>| {
        w.undo
            .record_outside_write(run, emp, &w.path(name), before.map(<[u8]>::to_vec))
            .await
    };
    record("menu.txt", Some(b"soup\n")).await.unwrap();
    record("new.txt", None).await.unwrap();
    assert!(record("../elsewhere.txt", None).await.is_err());

    let files = w.undo.changes(run).await.unwrap().files;
    let of = |name: &str| files.iter().find(|f| f.file.rel_path == name).unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(of("menu.txt").kind, ChangeKind::Modified);
    assert!(text(&of("menu.txt").diff).ends_with("+cake\n"));
    assert_eq!(of("new.txt").kind, ChangeKind::Created);
}
