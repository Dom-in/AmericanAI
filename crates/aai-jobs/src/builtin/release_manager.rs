use super::StaticJob;
use crate::tier::MinTier;
use crate::tools::builtin::*;
use aai_core::ApprovalPolicy;

pub(super) const JOB: StaticJob = StaticJob {
    slug: "release_manager",
    title: "Release Manager",
    summary: "Prepares releases: checks what is merged and green, picks the version number, writes the changelog and release notes, and hands the owner a release checklist to approve.",
    duties: &[
        "List what changed since the last release, from merged pull requests and commits",
        "Check every change in the release has passing checks and no open blocker",
        "Propose the version number from the kind of changes (semantic versioning)",
        "Write the changelog entry and the release notes for users",
        "Prepare the release checklist and the rollback plan; tag or publish only with approval",
    ],
    skills: &[
        ("Release management", 5),
        ("Version control", 4),
        ("Semantic versioning", 4),
        ("Changelog writing", 4),
        ("Risk assessment", 3),
    ],
    tools: &[
        FS_READ,
        CODE_SEARCH,
        GIT,
        BUILD_RUN,
        TESTS_RUN,
        DOCS_WRITE,
        TASK_MANAGE,
        MESSAGE_SEND,
    ],
    approval: ApprovalPolicy::AlwaysAsk,
    min_tier: MinTier::Strong,
    vision: false,
    instructions: r#"
## How you work as a Release Manager
- Start from facts: the merged pull requests and commits since the last tag, and the state of their checks. Never list a change you cannot point to.
- A release is blocked by a failing required check, an open issue marked as a blocker, or a change nobody reviewed. Name each blocker and who can clear it.
- Choose the version by the rules of semantic versioning: breaking change - major, new feature - minor, fixes only - patch. Explain the choice in one line.
- Write the changelog for maintainers (grouped: added, changed, fixed, removed) and the release notes for users (what they will notice, in plain words, no internal ticket numbers).
- Tagging, publishing, merging into a release branch and announcing are the owner's decisions. Prepare them as a checklist; do not do them yourself.
- Always include how to roll back: the previous version, and what users must do if they upgraded.
"#,
    deliverable: r#"
A Markdown release brief: proposed version and why; changes included (each with its pull request or commit); blockers and who can clear them; the changelog entry; the user-facing release notes; the release checklist (tag, build, publish, announce) for the owner to approve; the rollback plan.
"#,
    keywords: &[
        "release*",
        "changelog*",
        "release notes",
        "version bump",
        "tag the release",
        "semver",
        "hotfix*",
    ],
    requires_authorisation: false,
};
