//! Test runs of employees: which commands are tests ([`detect`]), how many
//! tests a tool says it ran ([`read_counts`]), and what is stored about each
//! run ([`TestRunStore`], migration `0121_testing.sql`).
//!
//! A result comes from the exit code of a process the app started itself.
//! Nothing here is reachable from a tool or a screen that takes a result.

mod counts;
mod detect;
mod store;

pub use counts::{TestCounts, read_counts};
pub use detect::{TestCommand, detect};
pub use store::{
    NewTestRun, ResultFilter, TestRunEnd, TestRunFilter, TestRunRow, TestRunSource, TestRunStore,
};

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TestStatus {
    Running,
    /// Exit code 0 of the test tool itself.
    Passed,
    /// Any other exit code.
    Failed,
    /// Exit code 0, and the tool says it ran no test.
    NoTests,
    /// The exit code does not speak for the tests: they were part of a longer
    /// script, or the tool ended well while reporting failures.
    Unclear,
    TimedOut,
    /// By a person, the end of the run or the emergency stop.
    Stopped,
    NotStarted,
    /// The app closed while it ran.
    Interrupted,
}

impl TestStatus {
    const ALL: [Self; 9] = [
        Self::Running,
        Self::Passed,
        Self::Failed,
        Self::NoTests,
        Self::Unclear,
        Self::TimedOut,
        Self::Stopped,
        Self::NotStarted,
        Self::Interrupted,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::NoTests => "no_tests",
            Self::Unclear => "unclear",
            Self::TimedOut => "timed_out",
            Self::Stopped => "stopped",
            Self::NotStarted => "not_started",
            Self::Interrupted => "interrupted",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// The status of a process that ended by itself.
    pub fn of_exit(exit_code: Option<i32>, reliable: bool, counts: Option<TestCounts>) -> Self {
        match (exit_code, reliable, counts) {
            (_, false, _) | (None, _, _) => Self::Unclear,
            (Some(0), _, Some(c)) if c.failed > 0 => Self::Unclear,
            (Some(0), _, Some(c)) if c.passed == 0 => Self::NoTests,
            (Some(0), _, _) => Self::Passed,
            _ => Self::Failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_tests_own_exit_code_0_passes() {
        let c = |passed, failed| {
            Some(TestCounts {
                passed,
                failed,
                skipped: 0,
            })
        };
        for (code, reliable, counts, want) in [
            (Some(0), true, None, TestStatus::Passed),
            (Some(0), true, c(3, 0), TestStatus::Passed),
            (Some(0), true, c(0, 0), TestStatus::NoTests),
            (Some(0), true, c(3, 1), TestStatus::Unclear),
            (Some(0), false, c(3, 0), TestStatus::Unclear),
            (Some(1), true, c(3, 0), TestStatus::Failed),
            (Some(1), false, None, TestStatus::Unclear),
            (None, true, None, TestStatus::Unclear),
        ] {
            assert_eq!(TestStatus::of_exit(code, reliable, counts), want);
        }
    }
}
