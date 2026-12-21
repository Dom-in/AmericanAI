//! The security audit trail as the owner sees it: pages of entries (read
//! through the security service, so reading is itself authorised) and the
//! result of verifying the chain, kept so the UI can warn when it failed.

use crate::AppCore;
use aai_core::CoreResult;
use aai_security::{
    Action, Actor, AnchorStatus, AuditEntry, AuditOutcome, AuditPage, AuditQuery, BreakKind,
    ChainReport, Resource,
};
use chrono::{DateTime, Utc};
use serde::Serialize;

/// The outcome of the last verification of the audit trail.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AuditIntegrity {
    pub checked_at: DateTime<Utc>,
    /// `None` when verification itself could not run (see `error`).
    pub report: Option<ChainReport>,
    pub error: Option<String>,
    /// Plain statements of everything that needs the owner's attention, most
    /// serious first. Empty when the trail is intact and complete.
    pub problems: Vec<String>,
    /// When the finding is explained by a restore at this start: when the
    /// restored backup was made (the last of `problems` says so in English).
    /// Lets the UI say it in the owner's language.
    pub restored_backup_made_at: Option<DateTime<Utc>>,
}

impl AuditIntegrity {
    fn not_verified(checked_at: DateTime<Utc>, why: &str) -> Self {
        Self {
            checked_at,
            report: None,
            error: Some(why.to_string()),
            problems: vec![format!("The audit trail could not be verified: {why}")],
            restored_backup_made_at: None,
        }
    }

    pub fn needs_attention(&self) -> bool {
        !self.problems.is_empty()
    }
}

/// What a verification report means for the owner.
pub fn integrity_problems(report: &ChainReport) -> Vec<String> {
    let mut problems = Vec::new();
    if let Some(b) = &report.first_break {
        problems.push(format!(
            "The audit trail is damaged at entry {}: {}",
            b.seq, b.detail
        ));
    } else if !report.ok {
        problems.push("The audit trail failed verification.".to_string());
    }
    if report.anchor == AnchorStatus::Missing {
        problems.push("The audit trail's anchor is missing from the credential store, so removal of the newest entries cannot be ruled out.".to_string());
    }
    if report.tamper_alerts > 0 {
        problems.push(format!(
            "The trail records {} earlier tampering alert(s).",
            report.tamper_alerts
        ));
    }
    if report.recording_gaps > 0 || report.lost_entries > 0 {
        problems.push(format!(
            "{} entr{} could not be written to the trail ({} recorded gap{}); it is incomplete there.",
            report.lost_entries,
            if report.lost_entries == 1 { "y" } else { "ies" },
            report.recording_gaps,
            if report.recording_gaps == 1 { "" } else { "s" },
        ));
    }
    problems
}

/// After a restore, the audit trail is the one in the backup, while the
/// anchor kept outside the database still points at the newer entries that
/// the restore removed. Say so beside the finding instead of leaving it to
/// read as tampering.
pub fn restore_explanation(
    report: &ChainReport,
    restored_backup_made_at: DateTime<Utc>,
) -> Option<String> {
    let kind = report.first_break.as_ref()?.kind;
    matches!(kind, BreakKind::Truncated | BreakKind::AnchorMismatch).then(|| {
        format!(
            "A backup made {} was restored at this start. Audit entries recorded after that backup are not in the restored data, which is what this finding reports.",
            restored_backup_made_at.format("%Y-%m-%d %H:%M UTC")
        )
    })
}

/// Run a verification so that its failure, also a panic, is a reason to show.
async fn outcome<E: std::fmt::Display + Send + 'static>(
    check: impl Future<Output = Result<ChainReport, E>> + Send + 'static,
) -> Result<ChainReport, String> {
    match tokio::spawn(check).await {
        Ok(result) => result.map_err(|e| e.to_string()),
        Err(e) => {
            tracing::error!(error = %e, "the audit trail check died");
            Err("the check stopped unexpectedly".to_string())
        }
    }
}

/// Said first in a test-profile build, so the banner shows it.
pub const TEST_PROFILE_EXPLANATION: &str = "This is expected in the test build: it keeps no keys between starts, so after a restart the audit trail from earlier starts cannot be checked and reads as damaged. It does not mean tampering.";

/// A test-profile build keeps secrets in memory only (see
/// [`crate::credential_store`]): every start makes a new audit key and anchor,
/// so a trail written by an earlier start cannot be authenticated. Keys are
/// never written to disk to avoid this; the finding is explained instead.
fn explain_test_profile(problems: &mut Vec<String>, test_profile: bool) {
    if test_profile && !problems.is_empty() {
        problems.insert(0, TEST_PROFILE_EXPLANATION.to_string());
    }
}

impl AppCore {
    /// Verify the whole chain now and keep the result for [`AppCore::audit_integrity`].
    /// Never fails: a verification that cannot run is itself reported as a problem.
    pub async fn verify_audit_trail(&self) -> AuditIntegrity {
        let checked_at = aai_core::now();
        let audit = self.security.audit().clone();
        let mut integrity = match outcome(async move { audit.verify_chain().await }).await {
            Ok(report) => {
                let mut problems = integrity_problems(&report);
                let mut restored_backup_made_at = None;
                if let Some((note, made_at)) = self.restore_applied_at_this_start().and_then(|a| {
                    restore_explanation(&report, a.backup_created_at)
                        .map(|note| (note, a.backup_created_at))
                }) {
                    problems.push(note);
                    restored_backup_made_at = Some(made_at);
                }
                AuditIntegrity {
                    checked_at,
                    problems,
                    report: Some(report),
                    error: None,
                    restored_backup_made_at,
                }
            }
            Err(why) => AuditIntegrity::not_verified(checked_at, &why),
        };
        explain_test_profile(&mut integrity.problems, cfg!(feature = "test-profile"));
        self.keep_integrity(integrity.clone());
        integrity
    }

    /// The check begun at the start ended without a result: say so, unless
    /// there is one by now.
    pub fn audit_check_died(&self) {
        if self.audit_integrity().is_none() {
            self.keep_integrity(AuditIntegrity::not_verified(
                aai_core::now(),
                "the check at startup stopped unexpectedly",
            ));
        }
    }

    /// The check at a start that applied a restore. Call it before anything
    /// can write to the trail: the first entry would find the newer entries
    /// gone and record tampering.
    ///
    /// The result explains the shorter trail. If the restore is all there is
    /// to find, an entry about it continues the trail; with any other damage,
    /// or without a restore applied at this start, nothing is written and the
    /// next entry raises the alert as always.
    pub async fn verify_audit_trail_after_restore(&self) -> AuditIntegrity {
        let mut integrity = self.verify_audit_trail().await;
        let Some(applied) = self.restore_applied_at_this_start() else {
            return integrity;
        };
        let entry = AuditEntry::new(
            &Actor::System,
            Action::BackupRestore,
            &Resource::App,
            AuditOutcome::Allowed,
        )
        .with_reason(
            "A restored backup was put in place at this start. Entries recorded after that backup are not in this trail.",
        )
        .with_details(serde_json::json!({
            "applied_at_start": true,
            "restore_id": applied.restore_id,
            "applied_at": applied.applied_at,
            "backup_id": applied.backup_id,
            "backup_created_at": applied.backup_created_at,
            "archive_sha256": applied.archive_sha256,
        }));
        match self.security.audit().record_after_restore(entry).await {
            Ok(Some(_)) => {}
            Ok(None) => {
                tracing::warn!(
                    "the audit trail was not continued after the restore: there was nothing to explain, or more than the restore to find"
                );
            }
            Err(e) => {
                tracing::error!(error = %e, "the restore could not be recorded in the audit trail");
                integrity.problems.push(format!(
                    "The restore could not be recorded in the audit trail: {e}"
                ));
                self.keep_integrity(integrity.clone());
            }
        }
        integrity
    }

    fn keep_integrity(&self, integrity: AuditIntegrity) {
        if integrity.needs_attention() {
            tracing::error!(problems = ?integrity.problems, "the security audit trail needs attention");
        }
        *self.integrity.lock().unwrap_or_else(|p| p.into_inner()) = Some(integrity);
    }

    /// The last verification result, if the trail has been verified in this process.
    pub fn audit_integrity(&self) -> Option<AuditIntegrity> {
        self.integrity
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// A page of the audit trail, newest first. Reading needs `audit.view`.
    pub async fn audit_page(&self, actor: &Actor, query: &AuditQuery) -> CoreResult<AuditPage> {
        Ok(self.security.query_audit(actor, query).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_security::ChainBreak;

    fn clean() -> ChainReport {
        ChainReport {
            ok: true,
            entries_checked: 3,
            segments_checked: 0,
            head_seq: Some(3),
            first_break: None,
            anchor: AnchorStatus::Current,
            tamper_alerts: 0,
            recording_gaps: 0,
            lost_entries: 0,
        }
    }

    #[test]
    fn an_intact_complete_trail_needs_nothing() {
        assert!(integrity_problems(&clean()).is_empty());
        assert!(
            integrity_problems(&ChainReport {
                anchor: AnchorStatus::Behind(1),
                ..clean()
            })
            .is_empty(),
            "a lagging anchor is covered by the MAC"
        );
    }

    #[test]
    fn breaks_missing_anchors_alerts_and_lost_entries_are_each_reported() {
        let broken = ChainReport {
            ok: false,
            first_break: Some(ChainBreak {
                seq: 7,
                kind: BreakKind::HashMismatch,
                detail: "row edited".into(),
            }),
            ..clean()
        };
        assert!(integrity_problems(&broken)[0].contains("entry 7: row edited"));
        assert_eq!(
            integrity_problems(&ChainReport {
                anchor: AnchorStatus::Missing,
                ..clean()
            })
            .len(),
            1
        );
        assert_eq!(
            integrity_problems(&ChainReport {
                tamper_alerts: 2,
                ..clean()
            })
            .len(),
            1
        );
        let gaps = integrity_problems(&ChainReport {
            recording_gaps: 1,
            lost_entries: 3,
            ..clean()
        });
        assert_eq!(gaps, vec!["3 entries could not be written to the trail (1 recorded gap); it is incomplete there.".to_string()]);
    }

    #[test]
    fn a_shortened_trail_after_a_restore_is_explained() {
        let at = "2026-12-01T10:00:00Z".parse().unwrap();
        let broken = |kind| ChainReport {
            ok: false,
            first_break: Some(ChainBreak {
                seq: 4,
                kind,
                detail: "x".into(),
            }),
            ..clean()
        };
        assert!(
            restore_explanation(&broken(BreakKind::Truncated), at)
                .unwrap()
                .contains("2026-12-01 10:00")
        );
        assert!(restore_explanation(&broken(BreakKind::AnchorMismatch), at).is_some());
        assert!(
            restore_explanation(&broken(BreakKind::HashMismatch), at).is_none(),
            "edits are never explained away"
        );
        assert!(restore_explanation(&clean(), at).is_none());
    }

    #[test]
    fn a_test_profile_says_first_that_a_damaged_trail_is_expected() {
        let mut problems = vec!["The audit trail is damaged at entry 1: x".to_string()];
        explain_test_profile(&mut problems, false);
        assert_eq!(problems.len(), 1, "the installed app explains nothing away");
        explain_test_profile(&mut problems, true);
        assert_eq!(problems[0], TEST_PROFILE_EXPLANATION);
        assert_eq!(problems.len(), 2, "the finding itself is still shown");

        let mut none = Vec::new();
        explain_test_profile(&mut none, true);
        assert!(none.is_empty(), "an intact trail shows no banner");
    }

    #[tokio::test]
    async fn a_check_that_panics_is_a_reason_not_a_crash() {
        async fn dies() -> Result<ChainReport, String> {
            panic!("a row that cannot be read")
        }
        assert!(outcome(dies()).await.unwrap_err().contains("unexpectedly"));
        assert!(outcome(async { Ok::<_, String>(clean()) }).await.is_ok());
    }

    #[tokio::test]
    async fn a_startup_check_without_a_result_is_a_problem() {
        let core = AppCore::open_in_memory().await.unwrap();
        core.audit_check_died();
        let shown = core.audit_integrity().unwrap();
        assert!(shown.problems[0].contains("could not be verified"));
        let checked = core.verify_audit_trail().await;
        core.audit_check_died();
        assert_eq!(core.audit_integrity(), Some(checked), "a result stays");
    }

    #[tokio::test]
    async fn a_row_of_the_wrong_type_is_a_problem() {
        let core = AppCore::open_in_memory().await.unwrap();
        let authority = core.security.take_session_authority().unwrap();
        authority.bootstrap_owner("Owner", None).await.unwrap();
        for sql in [
            "DROP TRIGGER security_audit_no_update",
            "UPDATE security_audit SET reason = X'00FF' WHERE seq = 1",
        ] {
            aai_storage::sqlx::query(sql)
                .execute(core.db.pool())
                .await
                .unwrap();
        }
        let shown = core.verify_audit_trail().await;
        assert!(
            shown.problems[0].contains("damaged at entry 1: the row could not be read"),
            "{shown:?}"
        );
        assert_eq!(core.audit_integrity(), Some(shown));
    }

    #[tokio::test]
    async fn verification_is_kept_and_reading_needs_a_person() {
        let core = AppCore::open_in_memory().await.unwrap();
        assert!(core.audit_integrity().is_none());
        let first = core.verify_audit_trail().await;
        assert!(first.report.as_ref().is_some_and(|r| r.ok), "{first:?}");
        assert_eq!(core.audit_integrity(), Some(first));
        let refused = core
            .audit_page(&Actor::System, &AuditQuery::default())
            .await;
        assert!(
            matches!(refused, Err(aai_core::CoreError::PermissionDenied(_))),
            "{refused:?}"
        );
    }
}
