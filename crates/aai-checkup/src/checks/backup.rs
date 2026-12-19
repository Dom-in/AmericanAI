//! Whether a recent backup exists and whether the latest attempt worked.
//!
//! Only `backup_history` is read: it is written by `aai-backup` after every
//! finished attempt (manual, safety and pre-migration copies alike). The
//! scheduled-backup setting is not checked: the application has no backup
//! scheduler yet, so the setting would describe nothing that runs.

use super::{Ctx, age};
use crate::error::{CheckResult, parse_time};
use crate::finding::{Finding, Fix, FixAction, Severity};
use crate::{ids, sql};
use aai_backup::BackupStatus;

pub(crate) async fn run(cx: &Ctx<'_>) -> CheckResult<Vec<Finding>> {
    let mut out = Vec::new();
    let back_up_now = || Fix::new("Back up now", FixAction::BackUpNow);

    let last_ok: Option<(String, String, String)> = sqlx::query_as(sql::LAST_COMPLETED_BACKUP)
        .bind(BackupStatus::Completed.as_str())
        .fetch_optional(cx.pool)
        .await?;
    match &last_ok {
        None => out.push(
            Finding::new(
                ids::NO_BACKUP,
                Severity::High,
                "There is no backup of your data",
            )
            .explain(
                "No backup has ever completed. If this computer's disk fails or the data \
                     folder is damaged, every company, task, transcript and setting is lost. \
                     Make a backup now and keep a copy on another drive.",
            )
            .fix(back_up_now()),
        ),
        Some((id, kind, finished)) => {
            let at = parse_time("backup", id, finished)?;
            let since = cx.now - at;
            let limit = chrono::Duration::days(i64::from(cx.config.backup_max_age_days));
            if since > limit {
                out.push(
                    Finding::new(
                        ids::BACKUP_OLD,
                        Severity::Warn,
                        "Your last backup is getting old",
                    )
                    .explain(format!(
                        "The newest backup finished {} ago. Anything done since then would be \
                             lost if the data folder were damaged. Back up at least every {} days.",
                        age(since),
                        cx.config.backup_max_age_days
                    ))
                    .detail(format!("last completed backup {id} ({kind}) at {finished}"))
                    .fix(back_up_now()),
                );
            }
        }
    }

    let last_try: Option<(String, String, String, String)> =
        sqlx::query_as(sql::LAST_BACKUP_ATTEMPT)
            .fetch_optional(cx.pool)
            .await?;
    if let Some((id, kind, status, finished)) = last_try
        && status == BackupStatus::Failed.as_str()
    {
        out.push(
            Finding::new(
                ids::BACKUP_LAST_FAILED,
                Severity::Warn,
                "The most recent backup failed",
            )
            .explain(
                "The latest backup attempt did not finish. The Backups screen shows the \
                     reason; fix it and try again so a recent copy exists.",
            )
            .detail(format!("backup {id} ({kind}) failed at {finished}"))
            .fix(Fix::open("Open backups", "/backups")),
        );
    }
    Ok(out)
}
