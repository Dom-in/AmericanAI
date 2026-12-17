//! Bug reports generated from failed runs, and their re-test history.

use crate::error::{Result, WinTestError};
use crate::evidence::{RunStatus, StepOutcome, TestKind, TestRun};
use crate::scenario::{BugId, EvidenceId, TestRunId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BugSeverity {
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BugStatus {
    Open,
    /// A later real-execution run of the scenario passed.
    Verified,
    /// A later real-execution run failed again.
    Reopened,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BugReport {
    pub id: BugId,
    /// The run that found the bug.
    pub run_id: TestRunId,
    /// How that run was obtained - a bug found by code analysis is a
    /// hypothesis until a real execution reproduces it.
    pub found_by: TestKind,
    pub title: String,
    pub severity: BugSeverity,
    /// The steps that were actually executed, up to and including the failure.
    pub steps_to_reproduce: Vec<String>,
    pub expected: String,
    pub actual: String,
    /// Evidence files of the run that support the report (ids into the run).
    pub evidence: Vec<EvidenceId>,
    pub status: BugStatus,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl BugReport {
    /// Build a report from a run that failed. Passed and aborted runs have no
    /// bug to report and are rejected.
    pub fn from_run(run: &TestRun) -> Result<Self> {
        match run.status {
            RunStatus::Failed | RunStatus::Error => {}
            other => {
                return Err(WinTestError::Invalid(format!(
                    "run {} is {other:?}; only failed runs produce bug reports",
                    run.id
                )));
            }
        }
        let crashed = run.exit.as_ref().is_some_and(|e| e.crashed());
        let failure = run.first_failure();

        let mut steps: Vec<String> = Vec::new();
        for step in run
            .steps
            .iter()
            .filter(|s| s.outcome != StepOutcome::Skipped)
        {
            steps.push(format!(
                "{}. {} ({})",
                steps.len() + 1,
                step.action.describe(),
                step.name
            ));
            if failure.is_some_and(|f| f.index == step.index) {
                break;
            }
        }

        let (title, expected, actual) = match failure {
            Some(f) => (
                format!(
                    "{}: {} - {}",
                    run.scenario_name,
                    f.name,
                    first_line(f.error.as_deref().unwrap_or(&f.actual))
                ),
                f.expected.clone(),
                match &f.error {
                    Some(e) if !f.actual.is_empty() && *e != f.actual => {
                        format!("{} ({e})", f.actual)
                    }
                    Some(e) => e.clone(),
                    None => f.actual.clone(),
                },
            ),
            None => (
                format!("{}: {}", run.scenario_name, first_line(&run.summary)),
                "the scenario completes and the application keeps running until it is closed"
                    .to_string(),
                run.summary.clone(),
            ),
        };

        let severity = if crashed {
            BugSeverity::Critical
        } else if run.status == RunStatus::Error {
            BugSeverity::High
        } else {
            BugSeverity::Medium
        };

        // Evidence of the failing step first, then everything not tied to a
        // step (final logs, output), then the rest.
        let failing_index = failure.map(|f| f.index);
        let mut evidence: Vec<EvidenceId> = Vec::new();
        for pass in 0..3 {
            for e in &run.evidence {
                let wanted = match pass {
                    0 => e.step_index.is_some() && e.step_index == failing_index,
                    1 => e.step_index.is_none(),
                    _ => true,
                };
                if wanted && !evidence.contains(&e.id) {
                    evidence.push(e.id);
                }
            }
        }

        let now = aai_core::now();
        Ok(Self {
            id: BugId::new(),
            run_id: run.id,
            found_by: run.kind(),
            title: clip(&title, 160),
            severity,
            steps_to_reproduce: steps,
            expected,
            actual,
            evidence,
            status: BugStatus::Open,
            created_at: now,
            updated_at: now,
        })
    }
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or("")
}

fn clip(s: &str, max_chars: usize) -> String {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => format!("{}…", &s[..idx]),
        None => s.to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetestOutcome {
    /// The re-test passed: the bug is verified fixed.
    Verified,
    /// The re-test failed: the bug is reopened.
    Reopened,
}

/// Links a bug to a later run that re-tested it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retest {
    pub bug_id: BugId,
    pub run_id: TestRunId,
    pub outcome: RetestOutcome,
    pub at: DateTime<Utc>,
}

/// What a re-test run means for a bug. Only a real execution can verify or
/// reopen; an inconclusive run (harness error, aborted) changes nothing.
pub(crate) fn retest_outcome(run: &TestRun) -> Result<RetestOutcome> {
    if !run.is_real_execution() {
        return Err(WinTestError::Invalid(format!(
            "run {} is a {} result; only a real execution can re-test a bug",
            run.id,
            run.kind().as_str()
        )));
    }
    match run.status {
        RunStatus::Passed => Ok(RetestOutcome::Verified),
        RunStatus::Failed => Ok(RetestOutcome::Reopened),
        other => Err(WinTestError::Invalid(format!(
            "run {} ended as {other:?}, which neither verifies nor reopens a bug",
            run.id
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evidence::test_support::{data, step};
    use crate::evidence::{DeclaredKind, EvidenceFile, EvidenceKind};
    use crate::process::ExitInfo;
    use crate::scenario::StepAction;
    use crate::selector::Selector;

    fn evidence(step_index: Option<usize>) -> EvidenceFile {
        EvidenceFile {
            id: EvidenceId::new(),
            kind: EvidenceKind::Screenshot,
            label: "shot".into(),
            path: "x.png".into(),
            sha256: "00".into(),
            size_bytes: 1,
            step_index,
            created_at: aai_core::now(),
        }
    }

    fn failed_run() -> TestRun {
        let mut d = data(RunStatus::Failed);
        let mut failing = step(1, StepOutcome::Failed);
        failing.name = "label shows the text".into();
        failing.action = StepAction::AssertTextEquals {
            selector: Selector::parse("#104").unwrap(),
            text: "hello".into(),
        };
        failing.expected = "element #104 shows the text \"hello\"".into();
        failing.actual = "\"(nothing copied yet)\"".into();
        failing.error = Some("expected \"hello\", but found \"(nothing copied yet)\"".into());
        d.steps = vec![
            step(0, StepOutcome::Passed),
            failing,
            step(2, StepOutcome::Skipped),
        ];
        d.evidence = vec![evidence(Some(0)), evidence(None), evidence(Some(1))];
        TestRun::real_execution(d)
    }

    #[test]
    fn a_failed_run_becomes_a_bug_with_reproduction_steps_and_evidence() {
        let run = failed_run();
        let bug = BugReport::from_run(&run).unwrap();
        assert_eq!(bug.run_id, run.id);
        assert_eq!(bug.found_by, TestKind::RealExecution);
        assert_eq!(bug.status, BugStatus::Open);
        assert_eq!(bug.severity, BugSeverity::Medium);
        assert_eq!(
            bug.steps_to_reproduce.len(),
            2,
            "skipped steps were never executed: {:?}",
            bug.steps_to_reproduce
        );
        assert!(
            bug.steps_to_reproduce[1].starts_with("2. Check that element #104 shows \"hello\"")
        );
        assert!(bug.title.contains("label shows the text"));
        assert_eq!(bug.expected, "element #104 shows the text \"hello\"");
        assert!(bug.actual.contains("(nothing copied yet)"));
        // Failing step's screenshot first, then run-level, then the rest.
        assert_eq!(
            bug.evidence,
            vec![run.evidence[2].id, run.evidence[1].id, run.evidence[0].id]
        );
    }

    #[test]
    fn a_crash_is_critical_and_passed_runs_have_no_bug() {
        let mut d = data(RunStatus::Failed);
        d.exit = Some(ExitInfo::classify(0xC000_0005, false));
        d.summary = "the application crashed (exit code 0xc0000005)".into();
        let bug = BugReport::from_run(&TestRun::real_execution(d)).unwrap();
        assert_eq!(bug.severity, BugSeverity::Critical);
        assert!(bug.actual.contains("crashed"));

        assert!(BugReport::from_run(&TestRun::real_execution(data(RunStatus::Passed))).is_err());
        assert!(BugReport::from_run(&TestRun::real_execution(data(RunStatus::Aborted))).is_err());
        let harness =
            BugReport::from_run(&TestRun::real_execution(data(RunStatus::Error))).unwrap();
        assert_eq!(harness.severity, BugSeverity::High);
    }

    #[test]
    fn only_a_conclusive_real_execution_can_retest() {
        assert_eq!(
            retest_outcome(&TestRun::real_execution(data(RunStatus::Passed))).unwrap(),
            RetestOutcome::Verified
        );
        assert_eq!(
            retest_outcome(&TestRun::real_execution(data(RunStatus::Failed))).unwrap(),
            RetestOutcome::Reopened
        );
        assert!(retest_outcome(&TestRun::real_execution(data(RunStatus::Error))).is_err());
        assert!(retest_outcome(&TestRun::real_execution(data(RunStatus::Aborted))).is_err());
        let review = TestRun::non_execution(DeclaredKind::CodeAnalysis, data(RunStatus::Passed));
        assert!(
            retest_outcome(&review).is_err(),
            "a code review must not be able to mark a bug as fixed"
        );
    }

    #[test]
    fn a_bug_found_by_analysis_is_labelled_as_such() {
        let review = TestRun::non_execution(DeclaredKind::CodeAnalysis, data(RunStatus::Failed));
        assert_eq!(
            BugReport::from_run(&review).unwrap().found_by,
            TestKind::CodeAnalysis
        );
    }
}
