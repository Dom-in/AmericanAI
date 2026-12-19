use crate::common::{World, world};
use aai_core::id::{EmployeeId, RunId};
use aai_security::Actor;
use aai_undo::{
    RestoreOptions, RestoreOutcome, RestoreRecord, Retention, RewindAction, StepState, UndoError,
};

const FORCE: RestoreOptions = RestoreOptions { force: true };

/// What a write tool does at a step: snapshot (noting the step), write, record.
async fn step_write(w: &World, run: RunId, emp: EmployeeId, step: u32, rel: &str, content: &[u8]) {
    let p = w.path(rel);
    w.undo
        .snapshot_before_step_write(run, emp, step, &p)
        .await
        .unwrap();
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, content).unwrap();
    w.undo.record_after_write(run, &p).await.unwrap();
}

async fn step_delete(w: &World, run: RunId, emp: EmployeeId, step: u32, rel: &str) {
    let p = w.path(rel);
    w.undo
        .snapshot_before_step_write(run, emp, step, &p)
        .await
        .unwrap();
    std::fs::remove_file(&p).unwrap();
    w.undo.record_after_write(run, &p).await.unwrap();
}

fn outcome(records: &[RestoreRecord], rel: &str) -> RestoreOutcome {
    records.iter().find(|r| r.rel_path == rel).unwrap().outcome
}

/// a.txt: v0 before; v1 at step 1; v2 at step 2 (b.txt created); deleted at step 3.
async fn three_steps() -> (World, RunId, EmployeeId) {
    let w = world().await;
    std::fs::write(w.path("a.txt"), "v0\n").unwrap();
    let (run, emp) = (RunId::new(), EmployeeId::new());
    step_write(&w, run, emp, 1, "a.txt", b"v1\n").await;
    step_write(&w, run, emp, 2, "a.txt", b"v2\n").await;
    step_write(&w, run, emp, 2, "b.txt", b"new\n").await;
    step_delete(&w, run, emp, 3, "a.txt").await;
    w.undo.finish_run(run).await.unwrap();
    (w, run, emp)
}

#[tokio::test]
async fn rewinding_puts_files_back_as_they_were_after_the_step() {
    let (w, run, _) = three_steps().await;

    let plan = w.undo.rewind_plan(run, 1).await.unwrap();
    let a = plan.iter().find(|f| f.file.rel_path == "a.txt").unwrap();
    assert_eq!(a.action, RewindAction::Restore);
    assert!(matches!(&a.target, StepState::Present { .. }));
    assert_eq!(a.conflict, None);
    let b = plan.iter().find(|f| f.file.rel_path == "b.txt").unwrap();
    assert_eq!(b.action, RewindAction::Remove);
    // A plan changes nothing.
    assert_eq!(w.read("a.txt"), None);

    let records = w
        .undo
        .rewind_files(run, 1, "rw1", &w.owner, RestoreOptions::default())
        .await
        .unwrap();
    assert_eq!(outcome(&records, "a.txt"), RestoreOutcome::Restored);
    assert_eq!(outcome(&records, "b.txt"), RestoreOutcome::Removed);
    assert_eq!(w.read("a.txt").unwrap(), b"v1\n");
    assert_eq!(w.read("b.txt"), None);
    for r in &records {
        assert!(
            r.detail.contains("after step 1"),
            "detail names the step: {}",
            r.detail
        );
    }
}

#[tokio::test]
async fn rewinding_to_step_zero_is_the_state_before_the_run() {
    let (w, run, _) = three_steps().await;
    w.undo
        .rewind_files(run, 0, "rw0", &w.owner, RestoreOptions::default())
        .await
        .unwrap();
    assert_eq!(w.read("a.txt").unwrap(), b"v0\n");
    assert_eq!(w.read("b.txt"), None);
}

#[tokio::test]
async fn a_full_undo_still_works_after_a_rewind() {
    let (w, run, _) = three_steps().await;
    w.undo
        .rewind_files(run, 2, "rw2", &w.owner, RestoreOptions::default())
        .await
        .unwrap();
    assert_eq!(w.read("a.txt").unwrap(), b"v2\n");
    // The run's recorded end is now the rewound state: no false conflicts.
    let records = w
        .undo
        .restore_run(run, &w.owner, RestoreOptions::default())
        .await
        .unwrap();
    assert!(
        records.iter().all(|r| matches!(
            r.outcome,
            RestoreOutcome::Restored | RestoreOutcome::Removed
        )),
        "{records:?}"
    );
    assert_eq!(w.read("a.txt").unwrap(), b"v0\n");
}

#[tokio::test]
async fn files_the_owner_changed_after_the_run_are_left_alone_unless_forced() {
    let (w, run, _) = three_steps().await;
    std::fs::write(w.path("b.txt"), "owner's edit\n").unwrap();

    let plan = w.undo.rewind_plan(run, 1).await.unwrap();
    let b = plan.iter().find(|f| f.file.rel_path == "b.txt").unwrap();
    assert!(b.conflict.is_some());

    let records = w
        .undo
        .rewind_files(run, 1, "rw1", &w.owner, RestoreOptions::default())
        .await
        .unwrap();
    assert_eq!(outcome(&records, "b.txt"), RestoreOutcome::Conflict);
    assert_eq!(w.read("b.txt").unwrap(), b"owner's edit\n");

    let records = w
        .undo
        .rewind_files(run, 1, "rw2", &w.owner, FORCE)
        .await
        .unwrap();
    let forced = records.iter().find(|r| r.rel_path == "b.txt").unwrap();
    assert_eq!(forced.outcome, RestoreOutcome::Removed);
    // What the rewind overwrote is kept.
    assert!(forced.replaced_hash.is_some());
    assert_eq!(w.read("b.txt"), None);
}

#[tokio::test]
async fn only_a_person_can_rewind() {
    let (w, run, emp) = three_steps().await;
    for actor in [Actor::Employee(emp), Actor::System] {
        let err = w
            .undo
            .rewind_files(run, 1, "rw", &actor, RestoreOptions::default())
            .await
            .unwrap_err();
        assert!(matches!(err, UndoError::NotHuman(_)), "{err}");
    }
    assert_eq!(w.read("a.txt"), None, "nothing changed");
}

#[tokio::test]
async fn later_steps_start_afresh_after_a_rewind() {
    let (w, run, emp) = three_steps().await;
    w.undo
        .rewind_files(run, 1, "rw1", &w.owner, RestoreOptions::default())
        .await
        .unwrap();
    // The continued run writes step 2 again; the cut-off step 2 is archived.
    step_write(&w, run, emp, 2, "a.txt", b"v2 again\n").await;
    let file = w
        .undo
        .files(run)
        .await
        .unwrap()
        .into_iter()
        .find(|f| f.rel_path == "a.txt")
        .unwrap();
    let after_two = w.undo.state_after_step(&file, 2).await.unwrap();
    assert_eq!(
        after_two,
        StepState::Present {
            hash: aai_undo::sha256_hex(b"v2 again\n")
        }
    );
    // b.txt was created only by the cut-off step 2: absent at every step now.
    let b = w
        .undo
        .files(run)
        .await
        .unwrap()
        .into_iter()
        .find(|f| f.rel_path == "b.txt")
        .unwrap();
    assert_eq!(
        w.undo.state_after_step(&b, 5).await.unwrap(),
        StepState::Absent
    );
}

#[tokio::test]
async fn a_file_written_without_a_step_is_left_alone() {
    let w = world().await;
    std::fs::write(w.path("old.txt"), "before\n").unwrap();
    let (run, emp) = (RunId::new(), EmployeeId::new());
    w.tool_write(run, emp, "old.txt", b"after\n").await;

    let plan = w.undo.rewind_plan(run, 0).await.unwrap();
    assert_eq!(plan[0].action, RewindAction::Unknown);
    let records = w
        .undo
        .rewind_files(run, 0, "rw", &w.owner, FORCE)
        .await
        .unwrap();
    assert_eq!(records[0].outcome, RestoreOutcome::Failed);
    assert_eq!(w.read("old.txt").unwrap(), b"after\n");
}

#[tokio::test]
async fn retention_keeps_the_content_of_every_step() {
    let (w, run, _) = three_steps().await;
    // v1 is referenced only by its step version (before = v0, end = absent).
    w.undo
        .prune(Retention::default(), chrono::Utc::now())
        .await
        .unwrap();
    w.undo
        .rewind_files(run, 1, "rw", &w.owner, RestoreOptions::default())
        .await
        .unwrap();
    assert_eq!(w.read("a.txt").unwrap(), b"v1\n");
}

#[tokio::test]
async fn a_run_without_snapshots_has_nothing_to_rewind() {
    let w = world().await;
    let run = RunId::new();
    assert!(w.undo.rewind_plan(run, 0).await.unwrap().is_empty());
    assert!(
        w.undo
            .rewind_files(run, 0, "rw", &w.owner, RestoreOptions::default())
            .await
            .unwrap()
            .is_empty()
    );
}
