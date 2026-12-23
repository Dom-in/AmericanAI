//! The restore contract: confirmation, schema rules, failure handling,
//! scheduling and retention against real files.

mod common;

use aai_backup::schedule::{RetentionPolicy, ScheduleSettings};
use aai_backup::{
    ApplyOutcome, BackupError, BackupKind, BackupOptions, Control, RestoreManager,
    SchemaCompatibility, StageOptions, build_migrations, pending_marker_path, pre_migration_backup,
};
use common::*;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use std::path::Path;

/// Create a database that has only the first `count` migrations applied, as
/// an older version of the application would have left it.
async fn create_old_database(path: &Path, scratch: &Path, count: usize) -> sqlx::SqlitePool {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../aai-storage/migrations");
    let mut files: Vec<_> = std::fs::read_dir(&source)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    std::fs::create_dir_all(scratch).unwrap();
    for file in files.iter().take(count) {
        std::fs::copy(file, scratch.join(file.file_name().unwrap())).unwrap();
    }
    let migrator = sqlx::migrate::Migrator::new(scratch).await.unwrap();
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    migrator.run(&pool).await.unwrap();
    pool
}

#[tokio::test]
async fn restore_requires_a_fresh_confirmation_token_from_a_plan() {
    let env = Env::new();
    env.write_files();
    let db = env.open_db().await;
    seed_company(db.pool(), "Acme").await;
    let clock = FakeClock::at("2026-06-01T10:00:00Z");
    let service = env.service(&db).with_clock(clock.clone());
    let report = service
        .create_backup(
            BackupOptions::new(BackupKind::Manual, &env.backups),
            &Control::new(),
        )
        .await
        .unwrap();
    // A second, different but equally valid archive, used further down.
    seed_company(db.pool(), "Later").await;
    let other = service
        .create_backup(
            BackupOptions::new(BackupKind::Manual, &env.backups),
            &Control::new(),
        )
        .await
        .unwrap();
    let before = dump(db.pool(), BACKUP_TABLES).await;
    let stage = |token: String| {
        let service = service.clone();
        async move {
            service
                .stage_restore(&token, None, StageOptions::default(), &Control::new())
                .await
        }
    };

    // No plan, no restore: there is no call that restores from a path alone.
    for bogus in [
        "",
        "restore-it-now",
        &report.archive_sha256,
        &report.backup_id,
    ] {
        assert!(
            matches!(
                stage(bogus.to_string()).await,
                Err(BackupError::ConfirmationRejected(_))
            ),
            "{bogus:?}"
        );
    }

    // An expired plan is refused.
    let plan = service
        .plan_restore(&report.path, None, &Control::new())
        .await
        .unwrap();
    assert_eq!(
        plan.expires_at,
        "2026-06-01T10:15:00Z"
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap()
    );
    clock.advance(chrono::Duration::minutes(16));
    assert!(
        matches!(stage(plan.confirmation_token.clone()).await, Err(BackupError::ConfirmationRejected(m)) if m.contains("expired"))
    );

    // The archive is swapped for a different (valid) one after the plan was shown: refused.
    let plan = service
        .plan_restore(&report.path, None, &Control::new())
        .await
        .unwrap();
    let original_bytes = std::fs::read(&report.path).unwrap();
    std::fs::copy(&other.path, &report.path).unwrap();
    let swapped = stage(plan.confirmation_token.clone()).await;
    assert!(
        matches!(
            swapped,
            Err(BackupError::ConfirmationRejected(_) | BackupError::HashMismatch { .. })
        ),
        "{swapped:?}"
    );
    std::fs::write(&report.path, &original_bytes).unwrap();
    // Each of the refusals above left nothing staged and nothing changed.
    assert!(!pending_marker_path(env.db_path()).exists());
    assert!(!env.data_dir().join(".aai-restore").exists());
    assert_eq!(dump(db.pool(), BACKUP_TABLES).await, before);

    // A token works exactly once.
    let plan = service
        .plan_restore(&report.path, None, &Control::new())
        .await
        .unwrap();
    let staged = stage(plan.confirmation_token.clone()).await.unwrap();
    assert!(matches!(
        stage(plan.confirmation_token.clone()).await,
        Err(BackupError::ConfirmationRejected(_))
    ));
    // While one restore is pending another cannot be staged...
    let second = service
        .plan_restore(&report.path, None, &Control::new())
        .await
        .unwrap();
    assert!(matches!(
        stage(second.confirmation_token).await,
        Err(BackupError::RestoreAlreadyPending { .. })
    ));
    // ...until it is cancelled, which removes the staged data and leaves live data alone.
    assert_eq!(
        service.pending_restore().unwrap().unwrap().restore_id,
        staged.restore_id
    );
    service.cancel_staged_restore().await.unwrap();
    assert!(!pending_marker_path(env.db_path()).exists());
    assert!(!env.data_dir().join(".aai-restore").exists());
    assert_eq!(dump(db.pool(), BACKUP_TABLES).await, before);
    db.close().await;
    assert_eq!(
        common::apply_pending(env.db_path()).await.unwrap(),
        ApplyOutcome::NothingPending
    );
}

#[tokio::test]
async fn an_archive_from_a_newer_schema_verifies_but_is_never_restored() {
    let env = Env::new();
    let db = env.open_db().await;
    seed_company(db.pool(), "From the future").await;
    // Make the database look like a newer application version wrote it.
    sqlx::query("INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) VALUES (99990101, 'from a newer build', 1, x'AB', 0)")
        .execute(db.pool()).await.unwrap();
    sqlx::query("CREATE TABLE future_feature (id TEXT PRIMARY KEY)")
        .execute(db.pool())
        .await
        .unwrap();
    let service = env.service(&db);
    let report = service
        .create_backup(
            BackupOptions::new(BackupKind::Manual, &env.backups),
            &Control::new(),
        )
        .await
        .unwrap();
    assert_eq!(report.schema_version, Some(99990101));

    // Verification succeeds and says what the problem is...
    let verified = service
        .verify(&report.path, None, &Control::new())
        .await
        .unwrap();
    assert_eq!(
        verified.compatibility,
        SchemaCompatibility::NewerThanApp {
            unknown: vec![99990101]
        }
    );
    // ...and a restore is refused before a plan (and so a token) can exist.
    let before = dump(db.pool(), BACKUP_TABLES).await;
    let plan = service
        .plan_restore(&report.path, None, &Control::new())
        .await;
    assert!(
        matches!(plan, Err(BackupError::NewerSchema { ref unknown }) if unknown == &vec![99990101]),
        "{plan:?}"
    );
    assert!(!pending_marker_path(env.db_path()).exists());
    assert!(!env.data_dir().join(".aai-restore").exists());
    assert_eq!(dump(db.pool(), BACKUP_TABLES).await, before);
    db.close().await;

    // The pre-migration step refuses such a database as well.
    let result = pre_migration_backup(env.db_path(), &env.backups, &Control::new()).await;
    assert!(
        matches!(result, Err(BackupError::NewerSchema { .. })),
        "{result:?}"
    );
}

#[tokio::test]
async fn pre_migration_backup_of_a_closed_old_database_restores_and_migrates_forward() {
    let env = Env::new();
    let build = build_migrations();
    let old_count = 5;
    assert!(build.len() > old_count);

    // Nothing to do when there is no database yet.
    assert!(
        pre_migration_backup(env.db_path(), &env.backups, &Control::new())
            .await
            .unwrap()
            .is_none()
    );

    // An older installation: five migrations, some data, closed uncleanly enough to leave a WAL file behind.
    let old = create_old_database(
        env.db_path(),
        &env.dir.path().join("old-migrations"),
        old_count,
    )
    .await;
    let original_company = new_id();
    sqlx::query("INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, 'Founded on the old version', ?, ?)")
        .bind(&original_company).bind(T).bind(T).execute(&old).await.unwrap();
    sqlx::query("INSERT INTO departments (id, company_id, name, created_at, updated_at) VALUES (?, ?, 'Research', ?, ?)")
        .bind(new_id()).bind(&original_company).bind(T).bind(T).execute(&old).await.unwrap();
    let old_state = dump(&old, &["_sqlx_migrations"]).await;
    old.close().await;

    // Startup of the new version: back up the closed file before migrating it.
    let report = pre_migration_backup(env.db_path(), &env.backups, &Control::new())
        .await
        .unwrap()
        .expect("migrations are pending");
    assert_eq!(report.kind, BackupKind::PreMigration);
    assert!(report.verified);
    assert_eq!(report.schema_version, Some(build[old_count - 1].version));
    assert_eq!(report.file_count, 0, "database only");
    assert!(
        report
            .path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("rivobot-pre-migration-")
    );
    assert!(
        !env.data_dir().join(".aai-backup-work").exists(),
        "the scratch folder is cleaned up"
    );
    // It did not migrate or otherwise alter the database.
    let untouched = SqlitePoolOptions::new()
        .connect_with(SqliteConnectOptions::new().filename(env.db_path()))
        .await
        .unwrap();
    assert_eq!(
        count(&untouched, "SELECT COUNT(*) FROM _sqlx_migrations").await,
        old_count as i64
    );
    assert_eq!(dump(&untouched, &["_sqlx_migrations"]).await, old_state);
    untouched.close().await;

    // The application now opens (and migrates) the database and keeps working.
    let db = env.open_db().await;
    assert!(
        pre_migration_backup(env.db_path(), &env.backups, &Control::new())
            .await
            .is_ok()
    );
    seed_company(db.pool(), "Created on the new version").await;
    let service = env.service(&db);

    // Restoring the old backup: migratable, and migrated while still staged.
    let plan = service
        .plan_restore(&report.path, None, &Control::new())
        .await
        .unwrap();
    let expected_pending: Vec<i64> = build[old_count..].iter().map(|m| m.version).collect();
    assert_eq!(
        plan.description.compatibility,
        SchemaCompatibility::OlderMigratable {
            pending: expected_pending.clone()
        }
    );
    assert!(
        plan.description
            .warnings
            .iter()
            .any(|w| w.contains("older version"))
    );
    let staged = service
        .stage_restore(
            &plan.confirmation_token,
            None,
            StageOptions::default(),
            &Control::new(),
        )
        .await
        .unwrap();
    assert_eq!(staged.migrated, expected_pending);
    drop(service);
    db.close().await;
    assert!(matches!(
        common::apply_pending(env.db_path()).await.unwrap(),
        ApplyOutcome::Applied(_)
    ));

    // An up-to-date database needs no pre-migration backup, and opening it applies nothing further.
    assert!(
        pre_migration_backup(env.db_path(), &env.backups, &Control::new())
            .await
            .unwrap()
            .is_none()
    );
    let db = env.open_db().await;
    assert_eq!(
        count(
            db.pool(),
            "SELECT COUNT(*) FROM _sqlx_migrations WHERE success = 1"
        )
        .await,
        build.len() as i64
    );
    let names: Vec<(String,)> = sqlx::query_as("SELECT name FROM companies")
        .fetch_all(db.pool())
        .await
        .unwrap();
    assert_eq!(
        names,
        vec![("Founded on the old version".to_string(),)],
        "exactly the old data, nothing from after the backup"
    );
    assert_eq!(
        count(
            db.pool(),
            "SELECT COUNT(*) FROM departments WHERE name = 'Research'"
        )
        .await,
        1
    );
    // Columns and tables added by later migrations exist and work on the restored data.
    assert_eq!(
        count(
            db.pool(),
            "SELECT COUNT(*) FROM tasks WHERE category = 'other'"
        )
        .await,
        0
    );
    let service = env.service(&db);
    assert!(
        service
            .acknowledge_restore_result()
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(service.log(1).await.unwrap()[0].kind, "restore_applied");
    db.close().await;
}

#[tokio::test]
async fn a_restore_that_fails_while_staging_leaves_the_original_intact() {
    let env = Env::new();
    env.write_files();

    // An "old" database that cannot be migrated: a later migration's table already exists.
    let broken_path = env.dir.path().join("broken").join("americanai.db");
    std::fs::create_dir_all(broken_path.parent().unwrap()).unwrap();
    let broken = create_old_database(&broken_path, &env.dir.path().join("old-migrations"), 5).await;
    sqlx::query("CREATE TABLE agent_runs (unexpected TEXT)")
        .execute(&broken)
        .await
        .unwrap();
    broken.close().await;
    let unmigratable = pre_migration_backup(&broken_path, &env.backups, &Control::new())
        .await
        .unwrap()
        .unwrap();

    let db = env.open_db().await;
    seed_company(db.pool(), "Acme").await;
    let service = env.service(&db);
    let live_db = dump(db.pool(), BACKUP_TABLES).await;
    let live_files = read_tree(&env.workspaces());

    let plan = service
        .plan_restore(&unmigratable.path, None, &Control::new())
        .await
        .unwrap();
    let result = service
        .stage_restore(
            &plan.confirmation_token,
            None,
            StageOptions::default(),
            &Control::new(),
        )
        .await;
    assert!(
        matches!(result, Err(BackupError::MigrationFailed(_))),
        "{result:?}"
    );

    assert!(
        !pending_marker_path(env.db_path()).exists(),
        "nothing is pending"
    );
    assert!(
        !env.data_dir().join(".aai-restore").exists(),
        "staged data was removed"
    );
    assert_eq!(dump(db.pool(), BACKUP_TABLES).await, live_db);
    assert_eq!(read_tree(&env.workspaces()), live_files);
    assert_eq!(
        service.log(1).await.unwrap()[0].kind,
        "restore_staging_failed"
    );
    // The safety backup taken before staging exists regardless.
    assert_eq!(
        service
            .list_backups(&env.config().safety_dir)
            .unwrap()
            .len(),
        1
    );
    db.close().await;
    assert_eq!(
        common::apply_pending(env.db_path()).await.unwrap(),
        ApplyOutcome::NothingPending
    );
    let db = env.open_db().await;
    assert_eq!(dump(db.pool(), BACKUP_TABLES).await, live_db);
    db.close().await;
}

/// The contract says the database must be closed before the swap. If it is
/// not, Windows refuses to move the open file: the swap fails, is undone, and
/// the running application keeps its data.
#[cfg(windows)]
#[tokio::test]
async fn applying_while_the_database_is_still_open_fails_and_rolls_back() {
    let env = Env::new();
    env.write_files();
    let db = env.open_db().await;
    seed_company(db.pool(), "Acme").await;
    let service = env.service(&db);
    let report = service
        .create_backup(
            BackupOptions::new(BackupKind::Manual, &env.backups),
            &Control::new(),
        )
        .await
        .unwrap();
    seed_company(db.pool(), "After the backup").await;
    let live_db = dump(db.pool(), BACKUP_TABLES).await;
    let live_files = read_tree(&env.workspaces());

    let plan = service
        .plan_restore(&report.path, None, &Control::new())
        .await
        .unwrap();
    service
        .stage_restore(
            &plan.confirmation_token,
            None,
            StageOptions::default(),
            &Control::new(),
        )
        .await
        .unwrap();
    let live_after_staging = dump(db.pool(), BACKUP_TABLES).await;

    // Contract violation: the pool is still open.
    let result = common::apply_pending(env.db_path()).await;
    match result {
        Err(BackupError::ApplyFailed {
            rolled_back: true, ..
        }) => {}
        other => panic!("expected a rolled-back failure, got {other:?}"),
    }
    assert_eq!(
        dump(db.pool(), BACKUP_TABLES).await,
        live_after_staging,
        "the open database still has its data"
    );
    assert_eq!(live_after_staging["companies"], live_db["companies"]);
    assert_eq!(read_tree(&env.workspaces()), live_files);
    assert!(!pending_marker_path(env.db_path()).exists());
    assert!(
        env.data_dir()
            .join(format!(
                "restore-failed-{}.json",
                service
                    .log(50)
                    .await
                    .unwrap()
                    .iter()
                    .find(|l| l.kind == "restore_staged")
                    .unwrap()
                    .payload["restore_id"]
                    .as_str()
                    .unwrap()
            ))
            .is_file()
    );
    // The application can keep writing and reopen normally.
    seed_company(db.pool(), "Still working").await;
    db.close().await;
    assert_eq!(
        common::apply_pending(env.db_path()).await.unwrap(),
        ApplyOutcome::NothingPending
    );
    let db = env.open_db().await;
    assert_eq!(count(db.pool(), "SELECT COUNT(*) FROM companies").await, 3);
    db.close().await;
}

/// Disaster recovery: the application cannot (or does not) open its database
/// at all. The restore manager works from the files alone, and a process
/// that dies between staging and the swap loses nothing.
#[tokio::test]
async fn restore_without_an_open_database_survives_a_crash_between_stage_and_swap() {
    let env = Env::new();
    env.write_files();
    let db = env.open_db().await;
    seed_company(db.pool(), "Acme").await;
    let service = env.service(&db);
    let report = service
        .create_backup(
            BackupOptions::new(BackupKind::Manual, &env.backups),
            &Control::new(),
        )
        .await
        .unwrap();
    let state_at_backup = dump(db.pool(), BACKUP_TABLES).await;
    seed_company(db.pool(), "After the backup").await;
    let state_before_restore = dump(db.pool(), BACKUP_TABLES).await;
    drop(service);
    db.close().await;

    // "Process 1": plan and stage with no database open, then die.
    {
        let manager = RestoreManager::new(env.config()).unwrap();
        let plan = manager
            .plan_restore(&report.path, None, &Control::new())
            .await
            .unwrap();
        let staged = manager
            .stage_restore(
                &plan.confirmation_token,
                None,
                None,
                StageOptions::default(),
                &Control::new(),
            )
            .await
            .unwrap();
        assert!(
            staged.safety_backup.as_ref().is_some_and(|p| p.is_file()),
            "the safety backup was made from the closed file"
        );
        assert!(staged.warnings.is_empty());
        // The process is killed here: nothing else runs, in-memory state is gone.
    }
    // Between stage and swap the live data is exactly as it was.
    let db = env.open_db().await;
    assert_eq!(dump(db.pool(), BACKUP_TABLES).await, state_before_restore);
    db.close().await;

    // "Process 2": the next start applies the staged restore before opening the database.
    assert!(pending_marker_path(env.db_path()).is_file());
    let ApplyOutcome::Applied(applied) = common::apply_pending(env.db_path()).await.unwrap() else {
        panic!("a restore was pending")
    };
    assert_eq!(
        common::apply_pending(env.db_path()).await.unwrap(),
        ApplyOutcome::NothingPending,
        "applied exactly once"
    );
    let db = env.open_db().await;
    assert_eq!(dump(db.pool(), BACKUP_TABLES).await, state_at_backup);

    // The safety backup restores the pre-restore state in turn ("undo").
    let service = env.service(&db);
    let undo = service
        .plan_restore(
            applied.safety_backup.as_ref().unwrap(),
            None,
            &Control::new(),
        )
        .await
        .unwrap();
    service
        .stage_restore(
            &undo.confirmation_token,
            None,
            StageOptions::default(),
            &Control::new(),
        )
        .await
        .unwrap();
    drop(service);
    db.close().await;
    assert!(matches!(
        common::apply_pending(env.db_path()).await.unwrap(),
        ApplyOutcome::Applied(_)
    ));
    let db = env.open_db().await;
    assert_eq!(dump(db.pool(), BACKUP_TABLES).await, state_before_restore);
    db.close().await;
}

/// `archive` as a version from before the rename to RivoBot named it:
/// `americanai-…` instead of `rivobot-…`, its descriptor moved with it.
fn renamed_to_the_old_prefix(archive: &Path) -> std::path::PathBuf {
    let name = archive.file_name().unwrap().to_str().unwrap();
    let old_name = format!("americanai-{}", name.strip_prefix("rivobot-").unwrap());
    let old = archive.with_file_name(&old_name);
    let descriptor = aai_backup::catalog::descriptor_path(archive);
    let mut json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&descriptor).unwrap()).unwrap();
    json["file_name"] = old_name.clone().into();
    std::fs::rename(archive, &old).unwrap();
    std::fs::write(
        aai_backup::catalog::descriptor_path(&old),
        serde_json::to_vec_pretty(&json).unwrap(),
    )
    .unwrap();
    std::fs::remove_file(descriptor).unwrap();
    old
}

#[tokio::test]
async fn archives_named_before_the_rename_are_listed_and_restored_like_new_ones() {
    let source = Env::new();
    source.write_files();
    let db = source.open_db().await;
    seed_company(db.pool(), "Acme").await;
    let service = source.service(&db);
    let old = service
        .create_backup(
            BackupOptions::new(BackupKind::Manual, &source.backups),
            &Control::new(),
        )
        .await
        .unwrap();
    let state = dump(db.pool(), BACKUP_TABLES).await;
    let new = service
        .create_backup(
            BackupOptions::new(BackupKind::Manual, &source.backups),
            &Control::new(),
        )
        .await
        .unwrap();
    let file = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        file(&new.path).starts_with("rivobot-manual-"),
        "{}",
        file(&new.path)
    );
    let old_path = renamed_to_the_old_prefix(&old.path);

    let listed = service.list_backups(&source.backups).unwrap();
    let mut names: Vec<String> = listed.iter().map(|e| file(&e.path)).collect();
    names.sort();
    assert_eq!(names, vec![file(&old_path), file(&new.path)]);
    assert!(names[0].starts_with("americanai-manual-"));
    drop(service);
    db.close().await;

    let target = Env::new();
    let layout = aai_backup::DataLayout::new(target.db_path())
        .with_root(aai_backup::DataRoot::new("skills", target.skills()));
    let manager =
        RestoreManager::new(aai_backup::BackupConfig::new(layout, common::marker_key()).unwrap())
            .unwrap();
    let plan = manager
        .plan_restore(&old_path, None, &Control::new())
        .await
        .unwrap();
    manager
        .stage_restore(
            &plan.confirmation_token,
            None,
            None,
            StageOptions::default(),
            &Control::new(),
        )
        .await
        .unwrap();
    assert!(matches!(
        common::apply_pending(target.db_path()).await.unwrap(),
        ApplyOutcome::Applied(_)
    ));
    let db = target.open_db().await;
    assert_eq!(dump(db.pool(), BACKUP_TABLES).await, state);
    db.close().await;
}

#[tokio::test]
async fn restoring_onto_a_machine_with_no_data_needs_no_safety_backup() {
    let source = Env::new();
    source.write_files();
    let db = source.open_db().await;
    seed_company(db.pool(), "Acme").await;
    let service = source.service(&db);
    let report = service
        .create_backup(
            BackupOptions::new(BackupKind::Manual, &source.backups),
            &Control::new(),
        )
        .await
        .unwrap();
    let state = dump(db.pool(), BACKUP_TABLES).await;
    let files = read_tree(&source.skills());
    db.close().await;

    // "Another machine": different paths, nothing there yet, and a layout without a workspaces root.
    let target = Env::new();
    let layout = aai_backup::DataLayout::new(target.db_path())
        .with_root(aai_backup::DataRoot::new("skills", target.skills()));
    let manager =
        RestoreManager::new(aai_backup::BackupConfig::new(layout, common::marker_key()).unwrap())
            .unwrap();
    let plan = manager
        .plan_restore(&report.path, None, &Control::new())
        .await
        .unwrap();
    assert!(!plan.description.database.exists);
    assert_eq!(
        plan.description.archive_roots_not_restored,
        vec!["workspaces"]
    );
    assert!(plan.description.roots.iter().all(|r| !r.exists));
    let staged = manager
        .stage_restore(
            &plan.confirmation_token,
            None,
            None,
            StageOptions::default(),
            &Control::new(),
        )
        .await
        .unwrap();
    assert!(staged.safety_backup.is_none());
    assert!(
        staged
            .warnings
            .iter()
            .any(|w| w.contains("no current database"))
    );
    assert!(matches!(
        common::apply_pending(target.db_path()).await.unwrap(),
        ApplyOutcome::Applied(_)
    ));

    let db = target.open_db().await;
    assert_eq!(dump(db.pool(), BACKUP_TABLES).await, state);
    assert_eq!(read_tree(&target.skills()), files);
    assert!(
        !target.workspaces().exists(),
        "a root with no place in this layout is not restored"
    );
    db.close().await;
}

#[tokio::test]
async fn scheduled_backups_and_retention_only_touch_this_crates_own_files() {
    let env = Env::new();
    let db = env.open_db().await;
    seed_company(db.pool(), "Acme").await;
    let clock = FakeClock::at("2026-03-01T08:00:00Z");
    let service = env.service(&db).with_clock(clock.clone());
    let dest = env.backups.clone();

    // Unconfigured: never due.
    assert!(!service.scheduled_backup_due().await.unwrap());
    assert!(
        service
            .run_scheduled_if_due(None, &Control::new())
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(service.next_scheduled_backup().await.unwrap(), None);
    // Invalid settings are refused.
    let enabled_without_destination = ScheduleSettings {
        enabled: true,
        ..Default::default()
    };
    assert!(matches!(
        service.set_schedule(&enabled_without_destination).await,
        Err(BackupError::Invalid(_))
    ));

    let retention = RetentionPolicy {
        keep_last: 2,
        keep_daily: 0,
        keep_weekly: 0,
        keep_safety_last: 1,
        max_total_bytes: None,
    };
    let settings = ScheduleSettings {
        enabled: true,
        interval_hours: 24,
        destination_dir: Some(dest.clone()),
        include_roots: None,
        retention: retention.clone(),
    };
    service.set_schedule(&settings).await.unwrap();
    assert_eq!(
        service.schedule().await.unwrap(),
        settings,
        "settings persist"
    );

    // Files in the destination that are not ours.
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::write(dest.join("holiday-photos.zip"), b"not a backup").unwrap();
    std::fs::write(
        dest.join("americanai-scheduled-20200101T000000Z-deadbeef.aaibak"),
        b"same naming scheme, but no descriptor",
    )
    .unwrap();
    std::fs::write(dest.join("notes.aaibak.json"), b"{}").unwrap();
    std::fs::write(
        dest.join("americanai-scheduled-20260101T000000Z-0badf00d.aaibak.partial"),
        b"left by a killed backup",
    )
    .unwrap();
    std::fs::write(
        dest.join("rivobot-scheduled-20260102T000000Z-0badf00e.aaibak.partial"),
        b"left by a killed backup",
    )
    .unwrap();

    // Day 1..5: one scheduled backup a day; ticks in between do nothing.
    let mut made = Vec::new();
    for day in 1..=5 {
        clock.set(&format!("2026-03-0{day}T08:00:00Z"));
        assert!(service.scheduled_backup_due().await.unwrap(), "day {day}");
        let (report, pruned) = service
            .run_scheduled_if_due(None, &Control::new())
            .await
            .unwrap()
            .expect("due");
        assert_eq!(report.kind, BackupKind::Scheduled);
        assert!(pruned.deleted.len() <= 1);
        // The first one as a version from before the rename named it: pruned
        // all the same.
        made.push(if day == 1 {
            renamed_to_the_old_prefix(&report.path)
        } else {
            report.path
        });
        clock.advance(chrono::Duration::hours(23));
        assert!(!service.scheduled_backup_due().await.unwrap());
        assert!(
            service
                .run_scheduled_if_due(None, &Control::new())
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(
            service.next_scheduled_backup().await.unwrap(),
            Some(format!("2026-03-0{}T08:00:00Z", day + 1).parse().unwrap())
        );
    }
    // keep_last = 2: the three oldest are gone (archive and descriptor), the two newest remain.
    for old in &made[..3] {
        assert!(
            !old.exists() && !aai_backup::catalog::descriptor_path(old).exists(),
            "{}",
            old.display()
        );
    }
    for kept in &made[3..] {
        assert!(kept.is_file() && aai_backup::catalog::descriptor_path(kept).is_file());
    }
    let listed = service.list_backups(&dest).unwrap();
    assert_eq!(
        listed.iter().map(|e| e.path.clone()).collect::<Vec<_>>(),
        vec![made[4].clone(), made[3].clone()]
    );
    // Foreign files were never touched; the stale partial of a killed backup was cleaned up.
    assert_eq!(
        std::fs::read(dest.join("holiday-photos.zip")).unwrap(),
        b"not a backup"
    );
    assert!(
        dest.join("americanai-scheduled-20200101T000000Z-deadbeef.aaibak")
            .is_file()
    );
    assert!(dest.join("notes.aaibak.json").is_file());
    assert!(
        !dest
            .join("americanai-scheduled-20260101T000000Z-0badf00d.aaibak.partial")
            .exists()
    );
    assert!(
        !dest
            .join("rivobot-scheduled-20260102T000000Z-0badf00e.aaibak.partial")
            .exists()
    );
    // The history records what was pruned.
    let history = service.history(20).await.unwrap();
    assert_eq!(history.iter().filter(|h| h.pruned_at.is_some()).count(), 3);
    assert!(
        service
            .log(50)
            .await
            .unwrap()
            .iter()
            .any(|l| l.kind == "prune_completed")
    );

    // Manual backups in the same folder are never pruned.
    // (Dated before the newest scheduled one, so that it is not itself "the newest verified backup".)
    clock.set("2026-03-04T12:00:00Z");
    let manual = service
        .create_backup(
            BackupOptions::new(BackupKind::Manual, &dest),
            &Control::new(),
        )
        .await
        .unwrap();
    // Two newer scheduled backups that were NOT verified...
    for day in 7..=8 {
        clock.set(&format!("2026-03-0{day}T08:00:00Z"));
        let mut options = BackupOptions::new(BackupKind::Scheduled, &dest);
        options.verify_after = false;
        let unverified = service
            .create_backup(options, &Control::new())
            .await
            .unwrap();
        assert!(!unverified.verified);
        made.push(unverified.path);
    }
    // ...and a rule that would keep only the newest one.
    let strict = RetentionPolicy {
        keep_last: 1,
        ..retention
    };
    let pruned = service.prune(&dest, &strict).await.unwrap();
    let remaining: Vec<_> = service
        .list_backups(&dest)
        .unwrap()
        .into_iter()
        .map(|e| e.path)
        .collect();
    assert!(remaining.contains(&made[6]), "the newest backup stays");
    assert!(remaining.contains(&manual.path), "manual backups stay");
    assert!(
        remaining.contains(&made[4]),
        "the newest VERIFIED scheduled backup stays although keep_last = 1"
    );
    assert!(!remaining.contains(&made[5]) && !remaining.contains(&made[3]));
    assert_eq!(pruned.deleted.len(), 2);
    assert!(
        pruned
            .kept
            .iter()
            .any(|k| k.reasons.iter().any(|r| r.contains("verified")))
    );
    assert!(pruned.freed_bytes > 0);

    // Verifying an archive afterwards is recorded in its descriptor.
    service
        .verify(&made[6], None, &Control::new())
        .await
        .unwrap();
    assert!(
        service
            .list_backups(&dest)
            .unwrap()
            .iter()
            .find(|e| e.path == made[6])
            .unwrap()
            .is_verified()
    );
    db.close().await;
}
