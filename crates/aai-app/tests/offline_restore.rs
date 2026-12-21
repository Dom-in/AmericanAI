//! Restoring from the recovery window's side: the database is damaged, the
//! app cannot open, and a backup brings the data back at the next start.

use aai_app::AppCore;
use aai_app::backups::DB_FILE_NAME;
use aai_app::recovery::restore::OfflineRestore;
use aai_core::CoreError;
use aai_gateway::{MemorySecretStore, SecretStore};
use aai_security::AuditQuery;
use std::path::Path;
use std::sync::Arc;

const PROBE: &str = "offline_restore_probe";

async fn open(dir: &Path, secrets: &Arc<MemorySecretStore>) -> Result<AppCore, CoreError> {
    let secrets: Arc<dyn SecretStore> = secrets.clone();
    AppCore::open_with_secrets(dir, secrets).await
}

/// A data folder with one backup whose database was then overwritten with junk.
async fn damaged(dir: &Path, secrets: &Arc<MemorySecretStore>) -> std::path::PathBuf {
    let core = open(dir, secrets).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let actor = authority.start_unlocked_session().await.unwrap().0.actor();
    core.db.settings().set(PROBE, &"saved").await.unwrap();
    let backup = core.backup_create(&actor, None).await.unwrap().path;
    core.db.close().await;
    drop(core);
    for suffix in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(dir.join(format!("{DB_FILE_NAME}{suffix}")));
    }
    std::fs::write(dir.join(DB_FILE_NAME), vec![0x5a; 64 * 1024]).unwrap();
    backup
}

#[tokio::test]
async fn a_backup_replaces_a_database_that_cannot_be_opened() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecretStore::default());
    let backup = damaged(dir.path(), &secrets).await;
    assert!(open(dir.path(), &secrets).await.is_err());

    let restore = OfflineRestore::open(dir.path(), secrets.clone()).unwrap();
    // The damaged file cannot be copied, so the first attempt stops and changes nothing.
    let plan = restore.plan(&backup, None).await.unwrap();
    assert!(
        restore
            .stage(&plan.confirmation_token, None, false)
            .await
            .is_err()
    );
    assert!(open(dir.path(), &secrets).await.is_err());

    // Going on without a safety backup is a separate decision with a new plan.
    let plan = restore.plan(&backup, None).await.unwrap();
    let staged = restore
        .stage(&plan.confirmation_token, None, true)
        .await
        .unwrap();
    assert!(staged.safety_backup.is_none() && !staged.warnings.is_empty());

    let core = open(dir.path(), &secrets).await.unwrap();
    let value = core.db.settings().get::<String>(PROBE).await.unwrap();
    assert_eq!(value.as_deref(), Some("saved"));
    let applied = core.backup_status().unwrap().applied_restore.unwrap();
    assert!(
        applied.previous_state_dirs.iter().any(|d| d.exists()),
        "the damaged files are kept"
    );

    // The trail says where the restore came from, and only for one that happened.
    core.verify_audit_trail().await;
    assert!(!core.audit_offline_restore("another").await.unwrap());
    assert!(
        core.audit_offline_restore(&staged.restore_id)
            .await
            .unwrap()
    );
    let authority = core.security.take_session_authority().unwrap();
    let actor = authority.start_unlocked_session().await.unwrap().0.actor();
    let page = core
        .audit_page(
            &actor,
            &AuditQuery {
                action: Some("backup.restore".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(page.entries.len(), 1, "{:?}", page.entries);
    let details = &page.entries[0].details;
    assert_eq!(details["from_recovery_window"], true);
    assert_eq!(details["restore_id"], staged.restore_id.as_str());
    assert_eq!(details["safety_backup_made"], false);
    core.db.close().await;
}

#[tokio::test]
async fn only_listed_backups_are_read() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecretStore::default());
    let backup = damaged(dir.path(), &secrets).await;
    let elsewhere = tempfile::tempdir().unwrap();
    let copy = elsewhere.path().join(backup.file_name().unwrap());
    std::fs::copy(&backup, &copy).unwrap();
    let restore = OfflineRestore::open(dir.path(), secrets.clone()).unwrap();
    let refused = restore.plan(&copy, None).await;
    assert!(
        matches!(refused, Err(CoreError::NotFound { .. })),
        "{refused:?}"
    );
}

#[tokio::test]
async fn an_undone_restore_is_recorded_and_a_clean_folder_has_none() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecretStore::default());
    let core = open(dir.path(), &secrets).await.unwrap();
    let restore = OfflineRestore::open(dir.path(), secrets.clone()).unwrap();
    assert!(restore.unfinished_restore().unwrap().is_none());
    // A refused undo never notes anything for the audit trail.
    let noted = std::cell::Cell::new(false);
    for token in ["", "made-up"] {
        let refused = restore.undo_unfinished_restore(token, |_| {
            noted.set(true);
            Ok(())
        });
        assert!(refused.is_err(), "nothing was shown, nothing to undo");
    }
    assert!(!noted.get());

    // A note whose undo did not finish is not reported as an undo.

    core.audit_offline_undo("r9").await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let actor = authority.start_unlocked_session().await.unwrap().0.actor();
    let page = core
        .audit_page(
            &actor,
            &AuditQuery {
                action: Some("backup.restore".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(page.entries.len(), 1, "{:?}", page.entries);
    let entry = &page.entries[0];
    assert_eq!(entry.details["undo_of_unexpected_restore"], "r9");
    assert_eq!(entry.details["undo_finished"], false);
    assert_eq!(entry.outcome, aai_security::AuditOutcome::Failed);
    assert!(
        entry
            .reason
            .as_deref()
            .unwrap()
            .contains("no record that it finished")
    );
    assert!(core.verify_audit_trail().await.problems.is_empty());
    core.db.close().await;
}
