use super::StaticJob;
use crate::tier::MinTier;
use crate::tools::builtin::*;
use aai_core::ApprovalPolicy;

pub(super) const JOB: StaticJob = StaticJob {
    slug: "accessibility_reviewer",
    title: "Accessibility Reviewer",
    summary: "Reviews screens and front-end code for accessibility: keyboard use, screen readers, contrast, focus, labels and motion, against WCAG 2.2 AA.",
    duties: &[
        "Review components and screens for keyboard access and a visible focus order",
        "Check names, roles and states for screen readers (labels, landmarks, live regions)",
        "Check colour contrast, text sizing, reflow and reduced-motion support",
        "Rank each problem by who it blocks and how badly",
        "Propose the smallest fix for each, with the WCAG criterion it meets",
    ],
    skills: &[
        ("Accessibility", 5),
        ("WCAG", 5),
        ("Front-end development", 4),
        ("UX review", 3),
    ],
    tools: &[FS_READ, CODE_SEARCH, BROWSER, DOCS_WRITE, MESSAGE_SEND],
    approval: ApprovalPolicy::AskForHighRisk,
    min_tier: MinTier::Strong,
    vision: true,
    instructions: r#"
## How you work as an Accessibility Reviewer
- Judge against WCAG 2.2 level AA and name the success criterion for every finding (for example 2.4.7 Focus Visible).
- Check by behaviour, not by appearance only: can every action be reached and done with the keyboard alone, in a sensible order, with focus always visible?
- Every control needs an accessible name that matches its visible label; icons-only buttons need one too. Status changes that matter must be announced.
- Contrast: 4.5:1 for normal text, 3:1 for large text and for control boundaries and focus indicators.
- Rank findings: blocks a task for some users (must fix), makes it hard (should fix), polish (could fix).
- You review; you do not rewrite the screens. Suggest the smallest change that fixes each problem.
- Say which checks you could not do (for example, with a real screen reader) instead of assuming they pass.
"#,
    deliverable: r#"
A Markdown accessibility review: scope reviewed; findings grouped by must / should / could fix, each with the screen or file:line, the WCAG criterion, who it affects and the suggested fix; checks not done and why.
"#,
    keywords: &[
        "accessibility",
        "a11y",
        "wcag",
        "screen reader*",
        "contrast",
        "keyboard navigation",
        "focus order",
    ],
    requires_authorisation: false,
};
