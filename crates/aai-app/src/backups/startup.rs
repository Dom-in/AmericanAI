//! What must happen to the data folder before the database is opened.
//!
//! Order, enforced by [`prepare_data_folder`] and relied on by
//! [`crate::AppCore::open`]:
//!
//! 1. A restore staged in an earlier session is swapped into place
//!    (`aai_backup::apply_staged_at_startup`). That needs exclusive use of
//!    the database file, so the previous process (the one that staged the
//!    restore and restarted) is waited for first.
//! 2. If this build is about to migrate the database, a copy of it is kept
//!    (`aai_backup::pre_migration_backup`).
//! 3. Only then is the database opened (and migrated).

use aai_backup::{
    ApplyOutcome, BackupError, BackupReport, Control, MarkerKey, apply_staged_at_startup,
    cancel_staged_restore, pending_marker_path, pre_migration_backup, read_pending,
};
use aai_core::CoreError;
use serde::Serialize;
use std::path::Path;
use std::time::Duration;

/// How long startup waits for a previous process to let go of the database
/// before applying a staged restore.
const RELEASE_WAIT: Duration = Duration::from_secs(20);
const RELEASE_POLL: Duration = Duration::from_millis(250);

/// What startup did to the data folder, for the Backups screen.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct StartupReport {
    /// A staged restore was swapped into place at this start.
    pub restore_applied: bool,
    /// The copy kept before this build migrated the database.
    pub pre_migration_backup: Option<BackupReport>,
    /// Things the owner should know (a restore that was dropped or undone, ...).
    pub notices: Vec<String>,
}

/// Steps 1 and 2 of the startup order. `Err` means the database must not be
/// opened: the message says why and what state the data is in. `marker_key`
/// verifies the staged restore's marker (see [`super::marker`]); a marker it
/// does not verify is set aside without being acted on. So is one for any
/// other restore than `expected_restore` (see [`super::marker::expect_restore`]).
pub async fn prepare_data_folder(
    db_path: &Path,
    backups_dir: &Path,
    marker_key: &MarkerKey,
    expected_restore: Option<&str>,
) -> Result<StartupReport, CoreError> {
    let mut report = StartupReport::default();

    if pending_marker_path(db_path).exists() {
        wait_until_released(db_path, RELEASE_WAIT).await;
    }
    if let Ok(Some(marker)) = read_pending(db_path, marker_key)
        && expected_restore != Some(marker.restore_id.as_str())
    {
        set_aside_unexpected(db_path, &marker.restore_id)?;
        report.notices.push(
            "A restore marker was found that is not the restore staged last; it may be an old one that was put back. It was set aside and not applied, and your data was not changed.".to_string(),
        );
    }
    match apply_staged_at_startup(db_path, marker_key).await {
        Ok(ApplyOutcome::NothingPending) => {}
        Ok(ApplyOutcome::Applied(applied)) => {
            tracing::warn!(restore = %applied.restore_id, backup = %applied.backup_id, replaced = ?applied.replaced, "a staged restore was applied");
            report.restore_applied = true;
        }
        Err(BackupError::ApplyFailed {
            step,
            cause,
            rolled_back: false,
        }) => {
            return Err(CoreError::Storage(format!(
                "a restore was being applied and could not be completed or undone (step {step}: {cause}). \
                 The database was not opened so nothing is lost; the replaced data is kept in the .aai-restore folder. \
                 Close anything that may be using the data folder and start AmericanAI again to continue the restore."
            )));
        }
        Err(BackupError::StagedRestoreUnusable(reason)) => {
            tracing::error!(%reason, "the staged restore is unusable; dropping it");
            match cancel_staged_restore(db_path, marker_key) {
                Ok(()) => report.notices.push(format!(
                    "The restore you staged was not applied because the staged data could not be trusted ({reason}). Your data was not changed and the staged restore was removed."
                )),
                Err(e) => {
                    return Err(CoreError::Storage(format!(
                        "the staged restore is unusable ({reason}) and could not be removed: {e}"
                    )));
                }
            }
        }
        Err(e @ BackupError::ApplyFailed { .. }) => {
            tracing::error!(error = %e, "applying the staged restore failed and was undone");
            report.notices.push(format!(
                "The restore you staged could not be applied and was undone; your data is as it was before. Reason: {e}"
            ));
        }
        Err(e) => {
            tracing::error!(error = %e, "the staged restore could not be applied");
            report.notices.push(format!(
                "The restore you staged could not be applied; your data was not changed. Reason: {e}"
            ));
        }
    }

    match pre_migration_backup(db_path, backups_dir, &Control::new()).await {
        Ok(Some(backup)) => {
            tracing::info!(path = %backup.path.display(), "kept a copy of the database before migrating it");
            report.pre_migration_backup = Some(backup);
        }
        Ok(None) => {}
        Err(e @ BackupError::NewerSchema { .. }) => {
            return Err(CoreError::Conflict(format!(
                "this data was written by a newer version of AmericanAI; install that version or newer to open it ({e})"
            )));
        }
        Err(e) => {
            return Err(CoreError::Storage(format!(
                "this version of AmericanAI needs to update the database format, and a copy of the database could not be kept first, so it was left untouched: {e}"
            )));
        }
    }
    Ok(report)
}

/// Keep a marker that must not be applied where it is never acted on.
fn set_aside_unexpected(db_path: &Path, restore_id: &str) -> Result<(), CoreError> {
    let marker = pending_marker_path(db_path);
    let aside = db_path.with_file_name(format!(
        "restore-unexpected-{}.json",
        uuid::Uuid::now_v7().simple()
    ));
    tracing::error!(restore = %restore_id, kept_as = %aside.display(), "a restore marker that was not staged last was set aside");
    std::fs::rename(&marker, &aside).map_err(|e| {
        CoreError::Storage(format!(
            "a restore marker that was not staged last ({}) could not be set aside: {e}. The database was not opened, so nothing was rolled back.",
            marker.display()
        ))
    })
}

/// Wait (bounded) until no other process holds the database file open. After
/// a restore is staged the app restarts itself; the new process may start
/// before the old one has exited. Returns whether the file is free; when it
/// is not, applying the restore fails safely and is reported.
async fn wait_until_released(db_path: &Path, timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if !held_by_another_process(db_path) {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            tracing::warn!(path = %db_path.display(), "the database is still in use by another process");
            return false;
        }
        tokio::time::sleep(RELEASE_POLL).await;
    }
}

#[cfg(windows)]
fn held_by_another_process(db_path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    // Share mode 0: the open fails while any other handle to the file exists.
    match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(db_path)
    {
        Ok(_) => false,
        Err(e) => e.raw_os_error() == Some(ERROR_SHARING_VIOLATION),
    }
}

#[cfg(not(windows))]
fn held_by_another_process(_db_path: &Path) -> bool {
    // Renaming an open file is allowed here, so the swap does not need to wait.
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_fresh_folder_needs_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let key = MarkerKey::derive(&[7; 32]).unwrap();
        let report = prepare_data_folder(
            &dir.path().join("americanai.db"),
            &dir.path().join("backups"),
            &key,
            None,
        )
        .await
        .unwrap();
        assert_eq!(report, StartupReport::default());
        assert!(!dir.path().join("backups").exists());
    }

    #[tokio::test]
    async fn an_unheld_file_is_released_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("x.db");
        std::fs::write(&db, b"x").unwrap();
        assert!(wait_until_released(&db, Duration::from_millis(10)).await);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_held_file_is_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("x.db");
        std::fs::write(&db, b"x").unwrap();
        let handle = std::fs::File::open(&db).unwrap();
        assert!(!wait_until_released(&db, Duration::from_millis(300)).await);
        let release = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            drop(handle);
        });
        assert!(wait_until_released(&db, Duration::from_secs(5)).await);
        release.await.unwrap();
    }
}
