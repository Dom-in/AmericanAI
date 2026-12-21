//! The security audit trail as the owner sees it: pages of entries (read
//! through the security service, so reading is itself authorised) and the
//! result of verifying the chain, kept so the UI can warn when it failed.

use crate::AppCore;
use aai_core::CoreResult;
use aai_security::{Actor, AnchorStatus, AuditPage, AuditQuery, BreakKind, ChainReport};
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
}

impl AuditIntegrity {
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
        let mut integrity = match self.security.audit().verify_chain().await {
            Ok(report) => {
                let mut problems = integrity_problems(&report);
                if let Some(note) = self
                    .applied_restore()
                    .and_then(|a| restore_explanation(&report, a.backup_created_at))
                {
                    problems.push(note);
                }
                AuditIntegrity {
                    checked_at,
                    problems,
                    report: Some(report),
                    error: None,
                }
            }
            Err(e) => AuditIntegrity {
                checked_at,
                report: None,
                problems: vec![format!("The audit trail could not be verified: {e}")],
                error: Some(e.to_string()),
            },
        };
        explain_test_profile(&mut integrity.problems, cfg!(feature = "test-profile"));
        if integrity.needs_attention() {
            tracing::error!(problems = ?integrity.problems, "the security audit trail needs attention");
        }
        *self.integrity.lock().unwrap_or_else(|p| p.into_inner()) = Some(integrity.clone());
        integrity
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
