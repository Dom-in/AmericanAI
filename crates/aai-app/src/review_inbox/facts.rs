//! Turning records into the inbox's facts: the file changes from undo
//! snapshots, the run report's checks and claims, the paths a held call
//! targets, and the fingerprint that tells whether an item changed.

use super::outside::Outside;
use super::{DiffFile, DiffSummary, ReportSummary};
use aai_core::id::RunId;
use aai_digest::review_risk::{TestEvidence, classify_path, unified_lines_changed};
use aai_runreport::{CheckKind, CheckVerdict, RunReport, Support};
use aai_undo::{ChangeKind, Diff, RunChanges};
use serde_json::{Value, json};

/// Argument names whose string values are paths the call targets.
const PATH_KEYS: &[&str] = &[
    "path",
    "paths",
    "file",
    "files",
    "from",
    "to",
    "source",
    "destination",
    "target",
    "dir",
    "directory",
];

/// Paths named in a held call's arguments (top level, strings or arrays of
/// strings). The call has not run, so this is what it would touch.
pub(super) fn argument_paths(arguments: &Value) -> Vec<String> {
    let Some(map) = arguments.as_object() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for key in PATH_KEYS {
        match map.get(*key) {
            Some(Value::String(s)) if !s.trim().is_empty() => out.push(s.clone()),
            Some(Value::Array(items)) => out.extend(
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string),
            ),
            _ => {}
        }
    }
    out
}

/// Every file the runs changed, in run order; a file changed by several
/// runs is listed once per run, so the line counts add up. Then what an
/// outside agent changed, each file once.
pub(super) fn diff_summary(changes: &[RunChanges], outside: &Outside) -> DiffSummary {
    let mut files = Vec::new();
    let mut measured = false;
    let mut lines = 0;
    let mut unmeasured = 0;
    for run in changes {
        for change in &run.files {
            if change.kind == ChangeKind::Unchanged {
                continue;
            }
            let lines_changed = match &change.diff {
                Diff::Text { unified } => Some(unified_lines_changed(unified)),
                Diff::Summary { .. } => None,
            };
            match lines_changed {
                Some(n) => {
                    measured = true;
                    lines += n;
                }
                None => unmeasured += 1,
            }
            files.push(DiffFile {
                run_id: run.run.run_id,
                path: change.file.rel_path.clone(),
                kind: change.kind,
                lines_changed,
                sensitive: classify_path(&change.file.rel_path),
                diff: None,
            });
        }
    }
    for f in &outside.files {
        match f.lines_changed {
            Some(n) => {
                measured = true;
                lines += n;
            }
            None => unmeasured += 1,
        }
        files.push(DiffFile {
            run_id: f.run_id,
            path: f.path.clone(),
            kind: f.kind,
            lines_changed: f.lines_changed,
            sensitive: classify_path(&f.path),
            diff: Some(f.diff.clone()),
        });
    }
    DiffSummary {
        files,
        lines_changed: measured.then_some(lines),
        unmeasured_files: unmeasured,
        files_unknown: outside.unknown,
        files_by_size: outside.by_size,
    }
}

pub(super) fn deleted_files(diff: &DiffSummary) -> usize {
    diff.files
        .iter()
        .filter(|f| f.kind == ChangeKind::Deleted)
        .count()
}

/// What the latest run's report says, reduced to what the rank and the
/// card need. Everything else stays on the run screen.
pub(super) fn report_summary(report: &RunReport) -> ReportSummary {
    let count = |v: CheckVerdict| report.checks.iter().filter(|c| c.verdict == v).count();
    ReportSummary {
        run_id: report.run_id,
        checks_passed: count(CheckVerdict::Passed),
        checks_failed: count(CheckVerdict::Failed),
        checks_unknown: count(CheckVerdict::Unknown),
        tests_recorded: report.checks.iter().any(|c| c.kind == CheckKind::Test),
        files_recorded: report.files.len(),
        contradicted_claims: report
            .claims_vs_evidence
            .iter()
            .filter(|c| c.support == Support::Contradicted)
            .map(|c| c.quote.clone())
            .collect(),
        unsupported_claims: report
            .claims_vs_evidence
            .iter()
            .filter(|c| c.support == Support::Unsupported)
            .count(),
        unconfirmed_calls: report.unconfirmed.len(),
    }
}

/// Tests for handed-in work: a failed check wins, then a passed test; with
/// files changed and no test recorded, the work is untested.
pub(super) fn test_evidence(report: Option<&ReportSummary>, diff: &DiffSummary) -> TestEvidence {
    let changed = !diff.files.is_empty() || report.is_some_and(|r| r.files_recorded > 0);
    match report {
        Some(r) if r.checks_failed > 0 => TestEvidence::Failed,
        Some(r) if r.tests_recorded && r.checks_passed > 0 => TestEvidence::Passed,
        _ if changed => TestEvidence::NotRun,
        _ => TestEvidence::NotApplicable,
    }
}

/// A stable hash of what the owner is asked to judge. Any change to the
/// held call, the runs, the hand-in or a file's diff gives a new value.
pub(super) fn fingerprint(
    subject: Value,
    runs: &[RunId],
    changes: &[RunChanges],
    outside: &Outside,
) -> String {
    let files: Vec<Value> = changes
        .iter()
        .flat_map(|run| {
            run.files.iter().map(move |f| {
                let diff = match &f.diff {
                    Diff::Text { unified } => {
                        json!({ "text": aai_undo::sha256_hex(unified.as_bytes()) })
                    }
                    Diff::Summary {
                        before_hash,
                        after_hash,
                        before_size,
                        after_size,
                        ..
                    } => json!({
                        "before": before_hash, "after": after_hash,
                        "before_size": before_size, "after_size": after_size,
                    }),
                };
                json!({
                    "run": run.run.run_id,
                    "path": f.file.rel_path,
                    "kind": f.kind,
                    "diff": diff,
                })
            })
        })
        .collect();
    let mut all = json!({
        "v": 1,
        "subject": subject,
        "runs": runs,
        "files": files,
    });
    // Only then, so that other items keep the value they were seen with.
    if outside.unknown || !outside.files.is_empty() {
        let files = outside
            .files
            .iter()
            .map(|f| json!({ "path": f.path, "from": f.old_path, "kind": f.kind, "mark": f.mark }));
        all["outside"] = json!({
            "unknown": outside.unknown,
            "files": files.collect::<Vec<_>>(),
        });
    }
    aai_tools::args_digest(&all)
}
