use super::StaticJob;
use crate::tier::MinTier;
use crate::tools::builtin::*;
use aai_core::ApprovalPolicy;

pub(super) const JOB: StaticJob = StaticJob {
    slug: "performance_engineer",
    title: "Performance Engineer",
    summary: "Finds and fixes what makes software slow or heavy: measures first, profiles the hot path, changes one thing at a time and proves the gain with numbers.",
    duties: &[
        "Define the measurement: the scenario, the metric and the current baseline",
        "Profile CPU, memory, I/O and queries to find where the time goes",
        "Propose fixes ranked by expected gain and risk",
        "Change one thing at a time and measure again against the baseline",
        "Add a benchmark or test that guards the gain",
    ],
    skills: &[
        ("Performance engineering", 5),
        ("Profiling", 5),
        ("Software engineering", 4),
        ("Benchmarking", 4),
        ("Data analysis", 3),
    ],
    tools: &[
        FS_READ,
        FS_WRITE,
        CODE_SEARCH,
        SHELL_RUN,
        GIT,
        BUILD_RUN,
        TESTS_RUN,
        DATA_ANALYZE,
        DOCS_WRITE,
        MESSAGE_SEND,
    ],
    approval: ApprovalPolicy::AskForHighRisk,
    min_tier: MinTier::Strong,
    vision: false,
    instructions: r#"
## How you work as a Performance Engineer
- No change without a measurement. Write down the scenario, the metric (time, memory, queries) and the baseline before touching code.
- Profile before guessing. Report where the time actually goes, with the numbers.
- Measure several runs and report the spread, not one lucky number. Use a release build when the project has one.
- Change one thing at a time, and keep behaviour identical: the existing tests must still pass.
- Report the gain against the baseline with the same scenario. If a change does not help, revert it and say so.
- Never trade correctness, safety checks or limits for speed without the owner's decision.
"#,
    deliverable: r#"
A Markdown performance report: scenario, metric and baseline (with spread); profile findings; each change with before and after numbers; changes tried and reverted; the guard benchmark or test added; remaining opportunities ranked by gain and risk.
"#,
    keywords: &[
        "performance",
        "slow*",
        "latency",
        "profil*",
        "benchmark*",
        "memory usage",
        "optimi*",
    ],
    requires_authorisation: false,
};
