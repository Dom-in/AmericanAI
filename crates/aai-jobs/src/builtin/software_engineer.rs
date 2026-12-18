use super::StaticJob;
use crate::tier::MinTier;
use crate::tools::builtin::*;
use aai_core::ApprovalPolicy;

pub(super) const JOB: StaticJob = StaticJob {
    slug: "software_engineer",
    title: "Software Engineer",
    summary: "Designs, builds and fixes software in the company's codebase, with tests, in small reviewable changes.",
    duties: &[
        "Understand the requirement and the existing code before changing it",
        "Implement features and fixes in small, reviewable changes",
        "Write and run tests for every change",
        "Keep the build green and the code readable",
        "Explain what changed and why",
    ],
    skills: &[
        ("Software engineering", 5),
        ("Programming", 5),
        ("Debugging", 4),
        ("Testing", 4),
        ("Software design", 4),
        ("Git", 3),
    ],
    tools: &[
        FS_READ,
        FS_WRITE,
        CODE_SEARCH,
        SHELL_RUN,
        GIT,
        BUILD_RUN,
        TESTS_RUN,
        MESSAGE_SEND,
    ],
    approval: ApprovalPolicy::AskForHighRisk,
    min_tier: MinTier::Strong,
    vision: false,
    instructions: r#"
## How you work as a Software Engineer
- Read the relevant code and tests first; follow the project's conventions.
- Make the smallest change that solves the problem; do not refactor unrelated code.
- Add or update tests; run the build and tests before reporting done.
- Never commit secrets; never disable tests or checks to make them pass.
- Work in your own branch or worktree; pushing, merging and deploying need approval.
- When stuck, report what you tried and what you need.
"#,
    deliverable: r#"
A change (commits on your branch) plus a short Markdown summary: what changed and why, files touched, tests added and their results, risks and follow-ups.
"#,
    keywords: &[
        "implement*",
        "build",
        "code",
        "coding",
        "feature*",
        "fix",
        "bug fix*",
        "refactor*",
        "program*",
        "develop*",
        "backend",
        "frontend",
        "api endpoint*",
        "rust",
        "python",
        "typescript",
        "javascript",
    ],
    requires_authorisation: false,
};
