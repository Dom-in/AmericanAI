use crate::fixture::write_repo;
use aai_core::id::RunId;
use aai_git::RepositoryId;
use aai_projectkit::{
    BuildSettings, CheckStatus, GitFacts, HostOs, ProjectStore, RecordedCheck, detect_project,
};
use aai_storage::Db;
use std::path::PathBuf;

pub async fn db_with_repo() -> (Db, RepositoryId) {
    let db = Db::open_in_memory().await.unwrap();
    let repo = RepositoryId::new();
    sqlx::query(
        "INSERT INTO git_repositories (id, account_id, project_id, owner, name, default_branch, local_path, pr_mode, merge_strategy, policy, templates, created_at, updated_at) \
         VALUES (?, NULL, NULL, 'example', 'sample', 'main', NULL, 'manual', 'squash', '{}', '{}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    )
    .bind(repo.to_string())
    .execute(db.pool())
    .await
    .unwrap();
    (db, repo)
}

fn detection() -> aai_projectkit::Detection {
    let dir = tempfile::tempdir().unwrap();
    write_repo(dir.path());
    detect_project(dir.path(), &GitFacts::default(), HostOs::Windows).unwrap()
}

#[tokio::test]
async fn profile_round_trips() {
    let (db, repo) = db_with_repo().await;
    let store = ProjectStore::new(&db);
    assert!(store.profile(repo).await.unwrap().is_none());
    let d = detection();
    let now = aai_core::now();
    store
        .save_profile(repo, &d.profile, Some("abc"), now)
        .await
        .unwrap();
    store
        .save_profile(repo, &d.profile, Some("def"), now)
        .await
        .unwrap();
    let back = store.profile(repo).await.unwrap().unwrap();
    assert_eq!(back.profile, d.profile);
    assert_eq!(back.head_commit.as_deref(), Some("def"));
}

#[tokio::test]
async fn owner_edits_win_and_redetection_flags_differences() {
    let (db, repo) = db_with_repo().await;
    let store = ProjectStore::new(&db);
    let d = detection();
    let now = aai_core::now();
    let first = store.save_detected_plan(repo, &d.plan, now).await.unwrap();
    assert!(!first.owner_edited && !first.detected_differs);
    assert_eq!(first.effective, d.plan);
    assert_eq!(first.revision, 1);

    let mut edited = d.plan.clone();
    edited
        .steps
        .retain(|s| s.kind != aai_projectkit::StepKind::Build);
    let stale = store
        .save_owner_plan(repo, &edited, 0, "owner", now)
        .await
        .unwrap_err();
    assert!(stale.to_string().contains("reload"), "{stale}");
    let saved = store
        .save_owner_plan(repo, &edited, first.revision, "owner", now)
        .await
        .unwrap();
    assert!(saved.owner_edited);
    assert_eq!(saved.effective, edited);

    // Same detection again: nothing differs.
    let again = store.save_detected_plan(repo, &d.plan, now).await.unwrap();
    assert!(!again.detected_differs);
    assert_eq!(again.effective, edited);
    // Detection changes: the owner's plan stays, flagged.
    let mut changed = d.plan.clone();
    changed.steps.pop();
    let flagged = store.save_detected_plan(repo, &changed, now).await.unwrap();
    assert!(flagged.detected_differs);
    assert_eq!(flagged.effective, edited);
    assert_eq!(flagged.detected, changed);

    let reset = store.reset_plan(repo, "owner", now).await.unwrap();
    assert!(!reset.owner_edited && !reset.detected_differs);
    assert_eq!(reset.effective, changed);

    let mut invalid = d.plan.clone();
    invalid.steps[0].command = String::new();
    assert!(
        store
            .save_owner_plan(repo, &invalid, reset.revision, "owner", now)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn build_settings_default_validate_and_persist() {
    let (db, repo) = db_with_repo().await;
    let store = ProjectStore::new(&db);
    let s = store.build_settings(repo).await.unwrap();
    assert_eq!(s, BuildSettings::default());
    assert_eq!((s.max_parallel_builds, s.min_free_disk_gb), (1, 15));
    let dir = tempfile::tempdir().unwrap();
    let wanted = BuildSettings {
        target_dir: Some(dir.path().join("shared")),
        max_parallel_builds: 2,
        min_free_disk_gb: 40,
    };
    store
        .set_build_settings(repo, &wanted, "owner", aai_core::now())
        .await
        .unwrap();
    assert_eq!(store.build_settings(repo).await.unwrap(), wanted);
    let relative = BuildSettings {
        target_dir: Some(PathBuf::from("target")),
        ..BuildSettings::default()
    };
    assert!(
        store
            .set_build_settings(repo, &relative, "owner", aai_core::now())
            .await
            .is_err()
    );
    let zero = BuildSettings {
        max_parallel_builds: 0,
        ..BuildSettings::default()
    };
    assert!(
        store
            .set_build_settings(repo, &zero, "owner", aai_core::now())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn recorded_checks_keep_order_and_the_latest_result_per_step() {
    let (db, repo) = db_with_repo().await;
    let store = ProjectStore::new(&db);
    let run = RunId::new();
    let check = |id: &str, status| RecordedCheck {
        step_id: id.into(),
        command: format!("cmd {id}"),
        status,
        exit_code: Some(if status == CheckStatus::Passed { 0 } else { 1 }),
        duration_ms: Some(10),
        detail: None,
    };
    let now = aai_core::now();
    assert_eq!(
        store
            .record_check(run, repo, &check("check-1", CheckStatus::Passed), now)
            .await
            .unwrap(),
        1
    );
    store
        .record_check(run, repo, &check("check-2", CheckStatus::Failed), now)
        .await
        .unwrap();
    assert_eq!(
        store
            .record_check(run, repo, &check("check-2", CheckStatus::Passed), now)
            .await
            .unwrap(),
        3
    );
    store
        .record_check(
            RunId::new(),
            repo,
            &check("check-9", CheckStatus::Passed),
            now,
        )
        .await
        .unwrap();
    let got = store.checks_for_run(run).await.unwrap();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].step_id, "check-1");
    assert_eq!(got[1].status, CheckStatus::Passed);
}
