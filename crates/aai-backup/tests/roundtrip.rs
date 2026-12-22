//! Backup -> verify -> restore, end to end, against real files.

mod common;

use aai_backup::{
    ApplyOutcome, BackupError, BackupEventKind, BackupKind, BackupOptions, BackupStatus, Control,
    Phase, SchemaCompatibility, StageOptions, pending_marker_path, remove_previous_state,
};
use common::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[tokio::test]
async fn backup_verify_restore_roundtrip_restores_database_and_files_exactly() {
    let env = Env::new();
    env.write_files();
    let db = env.open_db().await;
    let acme = seed_company(db.pool(), "Acme").await;
    seed_company(db.pool(), "Globex").await;
    let service = env.service(&db);
    let mut events = service.subscribe();

    // ---- Backup ----
    let state_at_backup = dump(db.pool(), BACKUP_TABLES).await;
    let files_at_backup = (read_tree(&env.workspaces()), read_tree(&env.skills()));
    let report = service
        .create_backup(
            BackupOptions::new(BackupKind::Manual, &env.backups),
            &Control::new(),
        )
        .await
        .unwrap();
    assert!(report.verified);
    assert!(!report.encrypted);
    assert!(report.path.is_file() && report.descriptor_path.is_file());
    assert_eq!(
        report.file_count, 5,
        "main.rs, README.md, unicode file, large.bin, SKILL.md"
    );
    assert_eq!(report.excluded_count, 2, "target/ and scratch.tmp");
    assert!(report.skipped.is_empty());
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(
        std::fs::read_dir(&env.backups).unwrap().count(),
        2,
        "archive + descriptor, nothing else"
    );
    assert_eq!(
        events.recv().await.unwrap().kind,
        BackupEventKind::BackupStarted
    );
    assert_eq!(
        events.recv().await.unwrap().kind,
        BackupEventKind::BackupCompleted
    );
    let history = service.history(10).await.unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(
        (history[0].status, history[0].id.as_str()),
        (BackupStatus::Completed, report.backup_id.as_str())
    );
    assert!(history[0].verified_at.is_some());

    // ---- Verify ----
    let verified = service
        .verify(&report.path, None, &Control::new())
        .await
        .unwrap();
    assert_eq!(verified.archive_sha256, report.archive_sha256);
    assert_eq!(verified.files_verified, 6, "database + 5 files");
    assert_eq!(verified.compatibility, SchemaCompatibility::Same);
    assert!(verified.database.is_ok());
    let manifest = &verified.manifest;
    assert_eq!(manifest.row_counts["companies"], 2);
    assert_eq!(manifest.empty_dirs, vec!["roots/workspaces/acme/empty-dir"]);
    assert!(
        manifest
            .files
            .iter()
            .all(|f| !f.path.contains('\\') && !f.path.contains(':')),
        "paths are machine independent"
    );
    assert!(
        manifest
            .excluded
            .iter()
            .any(|e| e.path == "roots/workspaces/acme/target")
    );
    assert_eq!(
        manifest.total_bytes,
        manifest.database.size + manifest.files.iter().map(|f| f.size).sum::<u64>()
    );

    // ---- Diverge from the backed-up state ----
    sqlx::query("DELETE FROM companies WHERE id = ?")
        .bind(&acme.id)
        .execute(db.pool())
        .await
        .unwrap();
    seed_company(db.pool(), "Created after the backup").await;
    std::fs::write(env.workspaces().join("acme/src/main.rs"), b"// overwritten").unwrap();
    std::fs::remove_file(env.workspaces().join("acme/README.md")).unwrap();
    std::fs::write(env.workspaces().join("acme/new-file.txt"), b"added later").unwrap();
    std::fs::remove_dir_all(env.skills()).unwrap();
    let state_before_restore = dump(db.pool(), BACKUP_TABLES).await;
    assert_ne!(state_before_restore, state_at_backup);

    // ---- Restore: plan, stage, (restart), apply ----
    let plan = service
        .plan_restore(&report.path, None, &Control::new())
        .await
        .unwrap();
    assert_eq!(plan.description.backup_id, report.backup_id);
    assert_eq!(plan.description.compatibility, SchemaCompatibility::Same);
    assert!(plan.description.database.exists);
    assert_eq!(plan.description.roots.len(), 2);
    let ws_plan = plan
        .description
        .roots
        .iter()
        .find(|r| r.name == "workspaces")
        .unwrap();
    assert!(ws_plan.exists && ws_plan.incoming_files == 4);
    assert_eq!(ws_plan.excluded_patterns, vec!["target", "*.tmp"]);
    let skills_plan = plan
        .description
        .roots
        .iter()
        .find(|r| r.name == "skills")
        .unwrap();
    assert!(
        !skills_plan.exists,
        "the skills folder was deleted and will be recreated"
    );
    assert_eq!(plan.description.incoming_row_counts["companies"], 2);

    let staged = service
        .stage_restore(
            &plan.confirmation_token,
            None,
            StageOptions::default(),
            &Control::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        staged.will_replace,
        vec!["database", "root:workspaces", "root:skills"]
    );
    assert!(staged.migrated.is_empty());
    let safety = staged
        .safety_backup
        .clone()
        .expect("a safety backup is always taken first");
    assert!(safety.is_file());
    // Staging must not have touched anything live.
    assert_eq!(dump(db.pool(), BACKUP_TABLES).await, state_before_restore);
    assert_eq!(
        std::fs::read(env.workspaces().join("acme/src/main.rs")).unwrap(),
        b"// overwritten"
    );
    assert!(pending_marker_path(env.db_path()).is_file());
    assert!(service.pending_restore().unwrap().is_some());

    // The application shuts down ("closes the live database") and starts again.
    drop(events);
    drop(service);
    db.close().await;
    let ApplyOutcome::Applied(applied) = common::apply_pending(env.db_path()).await.unwrap() else {
        panic!("restore was pending")
    };
    assert_eq!(applied.backup_id, report.backup_id);
    assert_eq!(applied.safety_backup.as_deref(), Some(safety.as_path()));

    // ---- The restored state equals the state at backup time ----
    let db = env.open_db().await;
    assert_eq!(
        dump(db.pool(), BACKUP_TABLES).await,
        state_at_backup,
        "every row of every table is back"
    );
    let mut expected_ws = files_at_backup.0.clone();
    expected_ws.retain(|path, _| !path.contains("target/") && !path.ends_with(".tmp"));
    assert_eq!(
        read_tree(&env.workspaces()),
        expected_ws,
        "workspace files restored byte for byte (minus excluded content)"
    );
    assert_eq!(read_tree(&env.skills()), files_at_backup.1);
    assert!(
        env.workspaces().join("acme/empty-dir").is_dir(),
        "empty directories are recreated"
    );
    assert!(!env.workspaces().join("acme/new-file.txt").exists());
    let restored_mtime = std::fs::metadata(env.workspaces().join("acme/src/main.rs"))
        .unwrap()
        .modified()
        .unwrap();
    let recorded = manifest
        .files
        .iter()
        .find(|f| f.path.ends_with("src/main.rs"))
        .unwrap()
        .modified
        .unwrap();
    assert_eq!(
        chrono::DateTime::<chrono::Utc>::from(restored_mtime).timestamp(),
        recorded.timestamp(),
        "modification times are restored"
    );
    // Full-text search works on the restored database.
    assert_eq!(
        count(
            db.pool(),
            "SELECT COUNT(*) FROM memories_fts WHERE memories_fts MATCH 'remembered'"
        )
        .await,
        8
    );

    // ---- Afterwards ----
    let service = env.service(&db);
    let acknowledged = service
        .acknowledge_restore_result()
        .await
        .unwrap()
        .expect("the restore is reported once");
    assert_eq!(acknowledged, applied);
    assert_eq!(service.acknowledge_restore_result().await.unwrap(), None);
    assert_eq!(service.log(5).await.unwrap()[0].kind, "restore_applied");

    // The safety backup really contains the pre-restore state.
    let safety_report = service
        .verify(&safety, None, &Control::new())
        .await
        .unwrap();
    assert_eq!(safety_report.manifest.kind, BackupKind::Safety);
    assert_eq!(safety_report.manifest.row_counts["companies"], 2);
    assert!(
        safety_report
            .manifest
            .files
            .iter()
            .any(|f| f.path == "roots/workspaces/acme/new-file.txt")
    );

    // The replaced data stays on disk until the application removes it.
    let previous_db = applied.previous_state_dirs[0].join("db/previous/americanai.db");
    assert!(previous_db.is_file());
    assert!(
        applied.previous_state_dirs[0]
            .join("root-workspaces/previous/acme/target/debug/acme.exe")
            .is_file(),
        "excluded content survives there"
    );
    remove_previous_state(&applied).unwrap();
    assert!(!env.data_dir().join(".aai-restore").exists());
    db.close().await;
}

/// SQLITE_BUSY, plain or extended (e.g. `SQLITE_BUSY_SNAPSHOT`).
fn is_busy(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::Database(db)
        if db.code().and_then(|c| c.parse::<i32>().ok()).is_some_and(|c| c & 0xff == 5))
}

#[tokio::test]
async fn backup_taken_during_concurrent_writes_is_transactionally_consistent() {
    let env = Env::new();
    let db = env.open_db().await;
    db.settings().set("ledger.a", &1000i64).await.unwrap();
    db.settings().set("ledger.b", &0i64).await.unwrap();
    let service = env.service(&db);

    // Writers: each transaction inserts one company with exactly three
    // departments and moves one unit from ledger.a to ledger.b. Any snapshot
    // that is not transactionally consistent breaks one of these invariants.
    let stop = Arc::new(AtomicBool::new(false));
    let committed = Arc::new(AtomicU64::new(0));
    let mut writers = Vec::new();
    for w in 0..4 {
        let (pool, stop, committed) = (db.pool().clone(), stop.clone(), committed.clone());
        writers.push(tokio::spawn(async move {
            let mut n = 0u64;
            while !stop.load(Ordering::SeqCst) {
                let attempt = async {
                    let mut tx = pool.begin().await?;
                    let company = new_id();
                    sqlx::query("INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, ?, ?, ?)")
                        .bind(&company).bind(format!("w{w}-{n}")).bind(T).bind(T).execute(&mut *tx).await?;
                    sqlx::query("UPDATE settings SET value = CAST(CAST(value AS INTEGER) - 1 AS TEXT) WHERE key = 'ledger.a'").execute(&mut *tx).await?;
                    for d in 0..3 {
                        sqlx::query("INSERT INTO departments (id, company_id, name, created_at) VALUES (?, ?, ?, ?)")
                            .bind(new_id()).bind(&company).bind(format!("d{d}")).bind(T).execute(&mut *tx).await?;
                        tokio::task::yield_now().await;
                    }
                    sqlx::query("UPDATE settings SET value = CAST(CAST(value AS INTEGER) + 1 AS TEXT) WHERE key = 'ledger.b'").execute(&mut *tx).await?;
                    tx.commit().await
                };
                match attempt.await {
                    Ok(()) => {
                        committed.fetch_add(1, Ordering::SeqCst);
                        n += 1;
                    }
                    // Four writers in tight loops can keep one waiting for the
                    // write lock past its busy timeout: SQLite's locks are not
                    // fair. The backup only reads (`VACUUM INTO`), so this is
                    // the writers' own contention; the transaction rolled back
                    // and is simply tried again.
                    Err(e) if is_busy(&e) => {}
                    Err(e) => panic!("writer {w}: {e}"),
                }
            }
        }));
    }

    let mut archives = Vec::new();
    for round in 0..4u64 {
        // Make sure writes really happen between and during backups.
        let before = committed.load(Ordering::SeqCst);
        while committed.load(Ordering::SeqCst) < before + 20 {
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
        let report = service
            .create_backup(
                BackupOptions::new(BackupKind::Manual, &env.backups),
                &Control::new(),
            )
            .await
            .unwrap();
        assert!(report.verified, "round {round}");
        archives.push(report.path);
    }
    stop.store(true, Ordering::SeqCst);
    for w in writers {
        w.await.unwrap();
    }
    assert!(committed.load(Ordering::SeqCst) >= 80);

    let mut company_counts = Vec::new();
    for archive in &archives {
        // verify() runs integrity_check + foreign_key_check and compares row counts with the manifest.
        let report = service
            .verify(archive, None, &Control::new())
            .await
            .unwrap();
        assert!(report.database.is_ok());

        // Then open the contained database independently and check the invariants.
        let entries = unpack(archive);
        let copy = env
            .dir
            .path()
            .join(format!("extracted-{}.db", company_counts.len()));
        std::fs::write(
            &copy,
            &entries
                .iter()
                .find(|e| e.name == b"db/americanai.db")
                .unwrap()
                .data,
        )
        .unwrap();
        let pool = sqlx::SqlitePool::connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&copy)
                .read_only(true)
                .immutable(true),
        )
        .await
        .unwrap();
        let integrity: (String,) = sqlx::query_as("PRAGMA integrity_check")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(integrity.0, "ok");
        assert_eq!(
            sqlx::query("PRAGMA foreign_key_check")
                .fetch_all(&pool)
                .await
                .unwrap()
                .len(),
            0
        );
        let companies = count(&pool, "SELECT COUNT(*) FROM companies").await;
        assert_eq!(
            count(&pool, "SELECT COUNT(*) FROM departments").await,
            companies * 3,
            "no company without its three departments"
        );
        assert_eq!(
            count(&pool, "SELECT COUNT(*) FROM companies c WHERE (SELECT COUNT(*) FROM departments d WHERE d.company_id = c.id) <> 3").await,
            0
        );
        let a = count(
            &pool,
            "SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'ledger.a'",
        )
        .await;
        let b = count(
            &pool,
            "SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'ledger.b'",
        )
        .await;
        assert_eq!(a + b, 1000, "the ledger is balanced");
        assert_eq!(
            b, companies,
            "one ledger move per company, all in the same snapshot"
        );
        assert_eq!(report.manifest.row_counts["companies"], companies);
        pool.close().await;
        company_counts.push(companies);
    }
    assert!(
        company_counts.windows(2).all(|w| w[0] < w[1]),
        "each backup saw later writes: {company_counts:?}"
    );
    assert!(company_counts[0] > 0);
    db.close().await;
}

#[tokio::test]
async fn a_cancelled_or_failed_backup_leaves_no_file_behind() {
    let env = Env::new();
    env.write_files();
    let db = env.open_db().await;
    seed_company(db.pool(), "Acme").await;
    let service = env.service(&db);
    let listing = |dir: &std::path::Path| -> Vec<String> {
        std::fs::read_dir(dir)
            .map(|l| {
                l.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    };

    // Cancelled before it starts.
    let control = Control::new();
    control.cancel.cancel();
    assert!(matches!(
        service
            .create_backup(
                BackupOptions::new(BackupKind::Manual, &env.backups),
                &control
            )
            .await,
        Err(BackupError::Cancelled)
    ));
    assert!(listing(&env.backups).is_empty());

    // Cancelled in the middle of writing the archive (the partial file exists at that moment).
    let cancel = aai_backup::CancelFlag::new();
    let saw_partial = Arc::new(AtomicBool::new(false));
    let control = {
        let (cancel, saw_partial, backups) =
            (cancel.clone(), saw_partial.clone(), env.backups.clone());
        Control::new()
            .with_cancel(cancel.clone())
            .with_progress(move |p| {
                if p.phase == Phase::WriteArchive && p.files_done >= 1 {
                    let partial_exists = std::fs::read_dir(&backups).unwrap().any(|e| {
                        e.unwrap()
                            .file_name()
                            .to_string_lossy()
                            .ends_with(".partial")
                    });
                    saw_partial.fetch_or(partial_exists, Ordering::SeqCst);
                    cancel.cancel();
                }
            })
    };
    assert!(matches!(
        service
            .create_backup(
                BackupOptions::new(BackupKind::Manual, &env.backups),
                &control
            )
            .await,
        Err(BackupError::Cancelled)
    ));
    assert!(
        saw_partial.load(Ordering::SeqCst),
        "the test must have cancelled while a partial file existed"
    );
    assert!(
        listing(&env.backups).is_empty(),
        "no partial and no archive: {:?}",
        listing(&env.backups)
    );

    // A failure while writing (a data root that is a file, not a directory).
    std::fs::remove_dir_all(env.skills()).unwrap();
    std::fs::write(env.skills(), b"not a directory").unwrap();
    let failed = service
        .create_backup(
            BackupOptions::new(BackupKind::Manual, &env.backups),
            &Control::new(),
        )
        .await;
    assert!(matches!(failed, Err(BackupError::Invalid(_))), "{failed:?}");
    assert!(listing(&env.backups).is_empty());
    assert!(
        listing(&env.data_dir().join(".aai-backup-work")).is_empty(),
        "no database snapshot is left in the scratch folder"
    );

    let history = service.history(10).await.unwrap();
    let statuses: Vec<BackupStatus> = history.iter().map(|h| h.status).collect();
    assert_eq!(
        statuses,
        vec![
            BackupStatus::Failed,
            BackupStatus::Cancelled,
            BackupStatus::Cancelled
        ]
    );
    assert!(history.iter().all(|h| h.path.is_none()));
    let kinds: Vec<String> = service
        .log(10)
        .await
        .unwrap()
        .into_iter()
        .map(|l| l.kind)
        .collect();
    assert_eq!(kinds.iter().filter(|k| *k == "backup_cancelled").count(), 2);
    assert_eq!(kinds.iter().filter(|k| *k == "backup_failed").count(), 1);
    db.close().await;
}

#[tokio::test]
async fn unreadable_and_linked_files_are_skipped_and_reported_not_silently_dropped() {
    let env = Env::new();
    env.write_files();
    let outside = env.dir.path().join("outside-secret.txt");
    std::fs::write(
        &outside,
        b"must never be pulled into a backup through a link",
    )
    .unwrap();
    let link = env.workspaces().join("acme/link-to-outside.txt");
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_file(&outside, &link).is_ok();
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(&outside, &link).is_ok();

    let db = env.open_db().await;
    let service = env.service(&db);
    let report = service
        .create_backup(
            BackupOptions::new(BackupKind::Manual, &env.backups),
            &Control::new(),
        )
        .await
        .unwrap();
    let tar_bytes = gunzip(&report.path);
    assert!(
        !tar_bytes
            .windows(20)
            .any(|w| w == &b"must never be pulled"[..]),
        "content behind a link is never archived"
    );
    if linked {
        assert!(
            report
                .skipped
                .iter()
                .any(|s| s.path.ends_with("link-to-outside.txt") && s.reason.contains("link")),
            "{:?}",
            report.skipped
        );
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("could not be included"))
        );
    }
    db.close().await;
}
