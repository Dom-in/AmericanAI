//! Backups end to end on a temporary data folder: create, list, export, the
//! three restore steps, and the startup order (a staged restore is applied
//! and a pre-migration copy is kept before the database is opened).

use aai_app::attachments::AddedAttachment;
use aai_app::backups::{self, startup::prepare_data_folder};
use aai_app::{AppCore, BackupFolder};
use aai_backup::BackupKind;
use aai_core::CoreError;
use aai_gateway::{MemorySecretStore, SecretStore};
use aai_security::Actor;
use aai_storage::sqlx;
use std::path::Path;
use std::sync::Arc;

const PROBE: &str = "backup_test_probe";

async fn open(dir: &Path, secrets: &Arc<MemorySecretStore>) -> AppCore {
    let secrets: Arc<dyn SecretStore> = secrets.clone();
    AppCore::open_with_secrets(dir, secrets).await.unwrap()
}

/// The owner's session, as the desktop opens it at startup.
async fn owner(core: &AppCore) -> Actor {
    let authority = core.security.take_session_authority().unwrap();
    if authority.needs_bootstrap().await.unwrap() {
        authority.bootstrap_owner("Owner", None).await.unwrap();
    }
    authority.start_unlocked_session().await.unwrap().0.actor()
}

async fn probe(core: &AppCore) -> Option<String> {
    core.db.settings().get::<String>(PROBE).await.unwrap()
}

/// What the process does when it exits: every connection to the database closes.
async fn close(core: AppCore) {
    core.db.close().await;
    drop(core);
}

fn workspace_file(dir: &Path, name: &str) -> std::path::PathBuf {
    dir.join("workspaces").join("company-1").join(name)
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[tokio::test]
async fn a_backup_restores_through_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecretStore::default());
    let core = open(dir.path(), &secrets).await;
    let actor = owner(&core).await;

    core.db.settings().set(PROBE, &"before").await.unwrap();
    write(&workspace_file(dir.path(), "notes.md"), "before");
    write(
        &workspace_file(dir.path(), "target/big.bin"),
        "build output",
    );

    let report = core.backup_create(&actor, None).await.unwrap();
    assert!(report.verified && !report.encrypted);
    assert_eq!(report.kind, BackupKind::Manual);
    assert!(report.path.starts_with(dir.path().join("backups")));
    let listed = core.backups_list().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].path, report.path);
    assert_eq!(listed[0].folder, BackupFolder::Backups);
    assert_eq!(listed[0].size_bytes, report.size_bytes);
    let history = core.backup_history(10).await.unwrap();
    assert_eq!(history.len(), 1);

    // Work continues after the backup.
    core.db.settings().set(PROBE, &"after").await.unwrap();
    write(&workspace_file(dir.path(), "notes.md"), "after");
    write(&workspace_file(dir.path(), "new.md"), "made later");

    // Step 1: the plan describes what would be replaced and changes nothing.
    let plan = core.restore_plan(&report.path, None).await.unwrap();
    assert!(plan.description.database.exists);
    let mut roots: Vec<&str> = plan
        .description
        .roots
        .iter()
        .map(|r| r.name.as_str())
        .collect();
    roots.sort_unstable();
    assert_eq!(roots, ["attachments", "workspaces"]);
    assert_eq!(plan.description.backup_id, report.backup_id);

    // Step 2 needs the plan's token, once.
    let refused = core
        .restore_stage(&actor, "not-the-token", None, false)
        .await;
    assert!(matches!(refused, Err(CoreError::Invalid(_))), "{refused:?}");
    let staged = core
        .restore_stage(&actor, &plan.confirmation_token, None, false)
        .await
        .unwrap();
    assert!(
        staged.safety_backup.is_some(),
        "the current state is protected first"
    );
    assert!(staged.will_replace.contains(&"database".to_string()));
    assert!(core.restore_pending().unwrap());
    let again = core
        .restore_stage(&actor, &plan.confirmation_token, None, false)
        .await;
    assert!(again.is_err(), "a token works once");

    // Nothing live is touched until the next start.
    assert_eq!(probe(&core).await.as_deref(), Some("after"));
    assert_eq!(
        std::fs::read_to_string(workspace_file(dir.path(), "notes.md")).unwrap(),
        "after"
    );
    let status = core.backup_status().unwrap();
    assert!(status.pending_restore.is_some());
    assert!(!status.startup.restore_applied);
    close(core).await;

    // Step 3: the next start applies the restore before it opens the database.
    let core = open(dir.path(), &secrets).await;
    assert_eq!(probe(&core).await.as_deref(), Some("before"));
    assert_eq!(
        std::fs::read_to_string(workspace_file(dir.path(), "notes.md")).unwrap(),
        "before"
    );
    assert!(!workspace_file(dir.path(), "new.md").exists());
    let status = core.backup_status().unwrap();
    assert!(status.startup.restore_applied);
    assert!(status.pending_restore.is_none());
    let applied = status
        .applied_restore
        .expect("the applied restore is reported");
    assert_eq!(applied.backup_id, report.backup_id);
    assert!(!applied.previous_state_dirs.is_empty());
    // The safety backup taken before staging is listed.
    let listed = core.backups_list().unwrap();
    assert!(
        listed
            .iter()
            .any(|b| b.folder == BackupFolder::Safety && b.kind == BackupKind::Safety)
    );

    // The restored trail ends where the backup did; the finding is explained, not hidden.
    let integrity = core.verify_audit_trail().await;
    assert!(
        integrity
            .problems
            .iter()
            .any(|p| p.contains("was restored at this start")),
        "{:?}",
        integrity.problems
    );
    // The same fact travels as data, so the UI can say it in the owner's language.
    assert_eq!(
        integrity.restored_backup_made_at,
        Some(applied.backup_created_at)
    );
    // The replaced data was kept until the owner discards it.
    let actor = owner(&core).await;
    for d in &applied.previous_state_dirs {
        assert!(d.exists(), "{}", d.display());
    }
    core.restore_discard_previous(&actor).await.unwrap();
    for d in &applied.previous_state_dirs {
        assert!(!d.exists(), "{}", d.display());
    }
    close(core).await;
}

#[tokio::test]
async fn files_the_replaced_data_needs_outlive_a_restore() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecretStore::default());
    let files = dir.path().join("attachments");
    let core = open(dir.path(), &secrets).await;
    let actor = owner(&core).await;
    // What a backup from before attachments existed looks like: no such folder.
    std::fs::remove_dir(&files).unwrap();
    let report = core.backup_create(&actor, None).await.unwrap();
    let AddedAttachment::Added { attachment } = core
        .attachment_add(&actor, "a.txt", "bWluZQ==")
        .await
        .unwrap()
    else {
        panic!("refused");
    };
    let file = files.join(attachment.id.to_string());
    let plan = core.restore_plan(&report.path, None).await.unwrap();
    assert_eq!(plan.description.roots_left_untouched, ["attachments"]);
    core.restore_stage(&actor, &plan.confirmation_token, None, false)
        .await
        .unwrap();
    close(core).await;

    // Kept at the start that restores, and at later ones while the replaced
    // database is still there.
    for restored in [true, false] {
        let core = open(dir.path(), &secrets).await;
        let status = core.backup_status().unwrap();
        assert_eq!(status.startup.restore_applied, restored);
        assert_eq!(core.attachments.usage().await.unwrap().0, 0, "no row");
        assert!(file.exists(), "restore applied at this start: {restored}");
        close(core).await;
    }

    // With the replaced data gone nothing needs the file any more.
    std::fs::remove_dir_all(dir.path().join(".aai-restore")).unwrap();
    let core = open(dir.path(), &secrets).await;
    assert!(!file.exists());
    close(core).await;
}

#[tokio::test]
async fn a_cancelled_restore_leaves_the_data_alone() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecretStore::default());
    let core = open(dir.path(), &secrets).await;
    let actor = owner(&core).await;
    core.db.settings().set(PROBE, &"before").await.unwrap();
    let report = core.backup_create(&actor, None).await.unwrap();
    core.db.settings().set(PROBE, &"after").await.unwrap();

    let plan = core.restore_plan(&report.path, None).await.unwrap();
    core.restore_stage(&actor, &plan.confirmation_token, None, false)
        .await
        .unwrap();
    core.restore_cancel_staged(&actor).await.unwrap();
    assert!(!core.restore_pending().unwrap());
    close(core).await;

    let core = open(dir.path(), &secrets).await;
    assert_eq!(probe(&core).await.as_deref(), Some("after"));
    assert!(!core.backup_status().unwrap().startup.restore_applied);
    close(core).await;
}

/// A marker edited after it was staged is not acted on: startup sets it
/// aside, leaves the data alone and says why.
#[tokio::test]
async fn a_tampered_restore_marker_is_refused_at_startup() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecretStore::default());
    let core = open(dir.path(), &secrets).await;
    let actor = owner(&core).await;
    core.db.settings().set(PROBE, &"before").await.unwrap();
    let report = core.backup_create(&actor, None).await.unwrap();
    core.db.settings().set(PROBE, &"after").await.unwrap();
    let plan = core.restore_plan(&report.path, None).await.unwrap();
    core.restore_stage(&actor, &plan.confirmation_token, None, false)
        .await
        .unwrap();
    close(core).await;

    // Change the signed payload by one character, keeping the old MAC.
    let marker = aai_backup::pending_marker_path(&dir.path().join(backups::DB_FILE_NAME));
    let mut signed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&marker).unwrap()).unwrap();
    let payload = signed["payload"].as_str().unwrap().replacen(':', ": ", 1);
    signed["payload"] = payload.into();
    std::fs::write(&marker, signed.to_string()).unwrap();

    let core = open(dir.path(), &secrets).await;
    assert_eq!(probe(&core).await.as_deref(), Some("after"));
    let status = core.backup_status().unwrap();
    assert!(!status.startup.restore_applied);
    assert!(status.pending_restore.is_none());
    assert!(!marker.exists(), "the marker is set aside");
    assert!(
        status
            .startup
            .notices
            .iter()
            .any(|n| n.contains("could not be trusted")),
        "{:?}",
        status.startup.notices
    );
    close(core).await;
}

#[tokio::test]
async fn restoring_needs_a_person() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecretStore::default());
    let core = open(dir.path(), &secrets).await;
    let actor = owner(&core).await;
    let report = core.backup_create(&actor, None).await.unwrap();
    let plan = core.restore_plan(&report.path, None).await.unwrap();
    let refused = core
        .restore_stage(&Actor::System, &plan.confirmation_token, None, false)
        .await;
    assert!(
        matches!(refused, Err(CoreError::PermissionDenied(_))),
        "{refused:?}"
    );
    assert!(!core.restore_pending().unwrap());
    close(core).await;
}

#[tokio::test]
async fn an_encrypted_backup_needs_its_passphrase_to_restore() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecretStore::default());
    let core = open(dir.path(), &secrets).await;
    let actor = owner(&core).await;

    let short = core.backup_create(&actor, Some("short".into())).await;
    assert!(matches!(short, Err(CoreError::Invalid(_))), "{short:?}");
    let report = core
        .backup_create(&actor, Some("correct horse battery".into()))
        .await
        .unwrap();
    assert!(report.encrypted);
    let missing = core.restore_plan(&report.path, None).await;
    assert!(
        matches!(&missing, Err(CoreError::Invalid(m)) if m.contains("passphrase")),
        "{missing:?}"
    );
    let plan = core
        .restore_plan(&report.path, Some("correct horse battery".into()))
        .await
        .unwrap();
    assert!(plan.description.encrypted);
    close(core).await;
}

#[tokio::test]
async fn a_backup_is_copied_out_of_the_data_folder() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecretStore::default());
    let core = open(dir.path(), &secrets).await;
    let actor = owner(&core).await;
    let report = core.backup_create(&actor, None).await.unwrap();

    // Exporting copies all the data: a person only, and on the record.
    let refused = core
        .backup_export(&Actor::System, &report.path, elsewhere.path())
        .await;
    assert!(
        matches!(refused, Err(CoreError::PermissionDenied(_))),
        "{refused:?}"
    );
    let exported = core
        .backup_export(&actor, &report.path, elsewhere.path())
        .await
        .unwrap();
    let recorded = core
        .security
        .audit()
        .query(&aai_security::AuditQuery {
            action: Some("backup.create".into()),
            ..Default::default()
        })
        .await
        .unwrap()
        .entries;
    assert!(
        recorded.iter().any(|r| r.details.get("export").is_some()),
        "{recorded:?}"
    );
    assert_eq!(exported.size_bytes, report.size_bytes);
    assert!(exported.path.starts_with(elsewhere.path()));
    assert!(exported.descriptor_path.exists());
    // Never overwritten.
    let twice = core
        .backup_export(&actor, &report.path, elsewhere.path())
        .await;
    assert!(matches!(twice, Err(CoreError::Conflict(_))), "{twice:?}");
    // Not into the data folder, and only listed backups.
    let inside = core.backup_export(&actor, &report.path, dir.path()).await;
    assert!(matches!(inside, Err(CoreError::Invalid(_))), "{inside:?}");
    let stranger = core
        .backup_export(&actor, &elsewhere.path().join("x.aaibak"), elsewhere.path())
        .await;
    assert!(
        matches!(stranger, Err(CoreError::NotFound { .. })),
        "{stranger:?}"
    );

    // The copy can be restored from where it was put.
    let plan = core.restore_plan(&exported.path, None).await.unwrap();
    assert_eq!(plan.description.backup_id, report.backup_id);
    close(core).await;
}

/// Remove the newest applied migration from a closed database, as if it had
/// been written by the previous version of the app.
async fn make_it_one_version_older(db_path: &Path) {
    let url = format!("sqlite://{}", db_path.display());
    let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
    sqlx::query(
        "DELETE FROM _sqlx_migrations WHERE version = (SELECT MAX(version) FROM _sqlx_migrations)",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;
}

#[tokio::test]
async fn a_copy_is_kept_before_the_database_is_migrated() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecretStore::default());
    close(open(dir.path(), &secrets).await).await;
    let db_path = dir.path().join(backups::DB_FILE_NAME);
    let backups_dir = dir.path().join(backups::BACKUPS_DIR_NAME);
    let key = backups::marker::marker_key(secrets.as_ref()).unwrap();

    // Up to date: nothing to keep.
    let report = prepare_data_folder(&db_path, &backups_dir, &key, None)
        .await
        .unwrap();
    assert!(report.pre_migration_backup.is_none());

    make_it_one_version_older(&db_path).await;
    let report = prepare_data_folder(&db_path, &backups_dir, &key, None)
        .await
        .unwrap();
    let kept = report
        .pre_migration_backup
        .expect("a copy before migrating");
    assert_eq!(kept.kind, BackupKind::PreMigration);
    assert!(kept.path.starts_with(&backups_dir) && kept.verified);
}

#[tokio::test]
async fn data_from_a_newer_version_is_not_opened() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecretStore::default());
    close(open(dir.path(), &secrets).await).await;
    let db_path = dir.path().join(backups::DB_FILE_NAME);
    let url = format!("sqlite://{}", db_path.display());
    let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
    sqlx::query("INSERT INTO _sqlx_migrations (version, description, installed_on, success, checksum, execution_time) VALUES (99999, 'future', CURRENT_TIMESTAMP, 1, x'00', 0)")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;

    let secrets: Arc<dyn SecretStore> = secrets;
    let refused = AppCore::open_with_secrets(dir.path(), secrets).await;
    assert!(
        matches!(&refused, Err(CoreError::Conflict(m)) if m.contains("newer version")),
        "{:?}",
        refused.err()
    );
}

/// Copy the restore marker and every staging folder of `from` into `to`.
fn copy_restore_files(from: &Path, to: &Path) {
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let (path, name) = (entry.path(), entry.file_name());
        let staging = name == ".aai-restore";
        if path.is_dir() {
            if staging {
                copy_all(&path, &to.join(&name));
            } else {
                copy_restore_files(&path, &to.join(&name));
            }
        } else if name == "restore-pending.json" {
            std::fs::create_dir_all(to).unwrap();
            std::fs::copy(&path, to.join(&name)).unwrap();
        }
    }
}

fn copy_all(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_all(&path, &target);
        } else {
            std::fs::copy(&path, &target).unwrap();
        }
    }
}

#[tokio::test]
async fn a_copy_of_an_old_restore_marker_rolls_nothing_back() {
    let dir = tempfile::tempdir().unwrap();
    let saved = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecretStore::default());
    let core = open(dir.path(), &secrets).await;
    let actor = owner(&core).await;
    core.db.settings().set(PROBE, &"old").await.unwrap();
    let report = core.backup_create(&actor, None).await.unwrap();
    core.db.settings().set(PROBE, &"staged").await.unwrap();
    let plan = core.restore_plan(&report.path, None).await.unwrap();
    core.restore_stage(&actor, &plan.confirmation_token, None, false)
        .await
        .unwrap();
    close(core).await;
    // Somebody keeps the signed marker and the staged data.
    copy_restore_files(dir.path(), saved.path());
    assert!(saved.path().join("restore-pending.json").exists());

    let core = open(dir.path(), &secrets).await;
    assert_eq!(probe(&core).await.as_deref(), Some("old"));
    let integrity = core.verify_audit_trail_after_restore().await;
    assert!(
        integrity
            .problems
            .iter()
            .any(|p| p.contains("restored at this start"))
    );
    let actor = owner(&core).await;
    core.restore_discard_previous(&actor).await.unwrap();
    core.db.settings().set(PROBE, &"new").await.unwrap();
    close(core).await;
    assert!(
        secrets
            .get(backups::marker::EXPECTED_RESTORE_NAME)
            .unwrap()
            .is_none(),
        "the applied restore cannot be applied again"
    );

    // ... and puts them back.
    copy_restore_files(saved.path(), dir.path());
    let core = open(dir.path(), &secrets).await;
    assert_eq!(
        probe(&core).await.as_deref(),
        Some("new"),
        "nothing rolled back"
    );
    let status = core.backup_status().unwrap();
    assert!(!status.startup.restore_applied && status.applied_restore.is_none());
    assert!(
        status
            .startup
            .notices
            .iter()
            .any(|n| n.contains("not the restore staged last")),
        "{:?}",
        status.startup.notices
    );
    assert!(status.pending_restore.is_none());
    assert!(
        !dir.path().join(".aai-restore").exists(),
        "the copy of the old data that came with it is deleted"
    );
    let integrity = core.verify_audit_trail_after_restore().await;
    assert!(
        integrity.problems.is_empty(),
        "nothing hidden or found: {integrity:?}"
    );
    close(core).await;
}

#[tokio::test]
async fn a_cancelled_restore_cannot_be_applied_later() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecretStore::default());
    let core = open(dir.path(), &secrets).await;
    let actor = owner(&core).await;
    let report = core.backup_create(&actor, None).await.unwrap();
    let plan = core.restore_plan(&report.path, None).await.unwrap();
    let staged = core
        .restore_stage(&actor, &plan.confirmation_token, None, false)
        .await
        .unwrap();
    assert_eq!(
        secrets
            .get(backups::marker::EXPECTED_RESTORE_NAME)
            .unwrap()
            .as_deref(),
        Some(staged.restore_id.as_str())
    );
    core.restore_cancel_staged(&actor).await.unwrap();
    assert!(
        secrets
            .get(backups::marker::EXPECTED_RESTORE_NAME)
            .unwrap()
            .is_none()
    );
    close(core).await;
}

#[tokio::test]
async fn a_planted_restore_result_neither_explains_nor_excuses_a_cut() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecretStore::default());
    let core = open(dir.path(), &secrets).await;
    let actor = owner(&core).await;
    let report = core.backup_create(&actor, None).await.unwrap();
    let plan = core.restore_plan(&report.path, None).await.unwrap();
    core.restore_stage(&actor, &plan.confirmation_token, None, false)
        .await
        .unwrap();
    close(core).await;
    let core = open(dir.path(), &secrets).await;
    let applied = core
        .restore_applied_at_this_start()
        .expect("a real restore");
    core.verify_audit_trail_after_restore().await;
    owner(&core).await;
    // Somebody cuts the newest entries and writes a result file for a
    // restore that never happened.
    for sql in [
        "DROP TRIGGER security_audit_no_delete",
        "DELETE FROM security_audit WHERE seq > (SELECT MAX(seq) - 2 FROM security_audit)",
    ] {
        sqlx::query(sql).execute(core.db.pool()).await.unwrap();
    }
    close(core).await;
    let db_path = dir.path().join(backups::DB_FILE_NAME);
    std::fs::write(
        aai_backup::result_file_path(&db_path),
        serde_json::to_vec(&applied).unwrap(),
    )
    .unwrap();

    let core = open(dir.path(), &secrets).await;
    assert!(core.applied_restore().is_some(), "the file was read");
    assert!(core.restore_applied_at_this_start().is_none());
    let integrity = core.verify_audit_trail_after_restore().await;
    assert!(
        !integrity
            .problems
            .iter()
            .any(|p| p.contains("restored at this start")),
        "{integrity:?}"
    );
    owner(&core).await;
    let later = core.verify_audit_trail().await;
    assert_eq!(
        later.report.unwrap().tamper_alerts,
        1,
        "the cut is recorded"
    );
    close(core).await;
}
