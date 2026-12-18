//! The security audit trail as the owner sees it: pages of entries (read
//! through the security service, so reading is itself authorised) and the
//! result of verifying the chain, kept so the UI can warn when it failed.

use crate::AppCore;
use aai_core::CoreResult;
use aai_security::{Actor, AnchorStatus, AuditPage, AuditQuery, ChainReport};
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

impl AppCore {
    /// Verify the whole chain now and keep the result for [`AppCore::audit_integrity`].
    /// Never fails: a verification that cannot run is itself reported as a problem.
    pub async fn verify_audit_trail(&self) -> AuditIntegrity {
        let checked_at = aai_core::now();
        let integrity = match self.security.audit().verify_chain().await {
            Ok(report) => AuditIntegrity {
                checked_at,
                problems: integrity_problems(&report),
                report: Some(report),
                error: None,
            },
            Err(e) => AuditIntegrity {
                checked_at,
                report: None,
                problems: vec![format!("The audit trail could not be verified: {e}")],
                error: Some(e.to_string()),
            },
        };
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
    use aai_security::{BreakKind, ChainBreak};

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
