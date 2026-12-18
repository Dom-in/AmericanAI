//! Handing a report to the task engine.
//!
//! Only recorded checks with a known result become [`Evidence`]; the
//! employee's claim never does. The [`CompletionReport`] documents the run
//! for a reviewer and, as the task engine says, verifies nothing by itself.

use crate::model::{CheckKind, CheckVerdict, RunReport, Support};
use aai_tasks::{CompletionReport, Evidence, EvidenceKind};

impl RunReport {
    /// One piece of general evidence per recorded check whose result is
    /// known, referencing the run and call it came from. Checks with an
    /// unknown result are left out: they prove nothing either way.
    pub fn check_evidence(&self) -> Vec<Evidence> {
        self.checks
            .iter()
            .filter(|c| c.verdict != CheckVerdict::Unknown)
            .map(|c| Evidence {
                criterion_index: None,
                kind: match c.kind {
                    CheckKind::Test => EvidenceKind::Test,
                    CheckKind::Lint | CheckKind::Build | CheckKind::FormatCheck => {
                        EvidenceKind::Measurement
                    }
                },
                description: format!("{}: {}", c.command, c.basis),
                passed: c.verdict == CheckVerdict::Passed,
                verified_by: None,
                reference: Some(format!("run:{}/call:{}", self.run_id, c.call_id)),
            })
            .collect()
    }

    /// A fact-based completion report: what changed and how it was checked,
    /// taken from the record, with open questions as follow-ups.
    pub fn completion_report(&self) -> CompletionReport {
        let status = serde_json::to_value(self.outcome.status)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "unknown".into());
        let summary = format!(
            "Run {} ended as {status}: {} tool call(s), {} file(s) changed, {} check(s) recorded.",
            self.run_id,
            self.tool_calls.total,
            self.files.len(),
            self.checks.len()
        );
        let what_changed = self
            .files
            .iter()
            .map(|f| {
                let kinds: Vec<String> = f
                    .changes
                    .iter()
                    .filter_map(|k| serde_json::to_value(k).ok())
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect();
                format!("{} ({})", f.path, kinds.join(", "))
            })
            .collect();
        let how_verified = self
            .checks
            .iter()
            .map(|c| {
                let verdict = match c.verdict {
                    CheckVerdict::Passed => "passed",
                    CheckVerdict::Failed => "failed",
                    CheckVerdict::Unknown => "result unknown",
                };
                format!("{}: {verdict} ({})", c.command, c.basis)
            })
            .collect();
        let mut follow_ups: Vec<String> = self
            .unconfirmed
            .iter()
            .map(|u| format!("verify the outcome of {} [{}]", u.tool, u.call_id))
            .collect();
        follow_ups.extend(
            self.claims_vs_evidence
                .iter()
                .filter(|c| c.support != Support::Supported)
                .map(|c| {
                    format!(
                        "claim not backed by the record: \"{}\" ({})",
                        c.quote, c.explanation
                    )
                }),
        );
        CompletionReport {
            summary,
            what_changed,
            how_verified,
            follow_ups,
        }
    }
}
