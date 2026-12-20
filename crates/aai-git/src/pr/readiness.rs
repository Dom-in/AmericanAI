//! Merge readiness: the single gate in front of every automatic merge.
//!
//! [`merge_readiness`] is a pure function of the facts gathered about a pull
//! request. It answers "may automation merge this right now?" and lists every
//! reason why not. The service never calls the provider's merge endpoint
//! unless `ready` is true. The rules only ever add requirements on top of the
//! provider's own protections - there is no input that makes it bypass one.

use super::PrMode;
use crate::policy::{PolicyReport, RepoPolicy};
use crate::provider::{
    BranchProtection, CheckState, ChecksSummary, MergeStrategy, PullRequest, PullState, Review,
    ReviewState, UnreadChecks,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Everything the decision depends on.
#[derive(Debug, Clone, Copy)]
pub struct MergeInputs<'a> {
    pub mode: PrMode,
    pub policy: &'a RepoPolicy,
    /// Policy evaluation of the PR's full diff.
    pub report: &'a PolicyReport,
    pub pr: &'a PullRequest,
    /// Statuses and check runs of the PR's head commit.
    pub checks: &'a ChecksSummary,
    pub reviews: &'a [Review],
    /// Protection of the PR's base branch.
    pub protection: &'a BranchProtection,
    pub strategy: MergeStrategy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeReadiness {
    pub ready: bool,
    /// Human-readable reasons the merge is not allowed (empty when ready).
    pub blockers: Vec<String>,
    /// Approvals that count (latest review per reviewer, on the current head).
    pub approvals: u32,
    pub approvals_needed: u32,
    /// What this decision could not see, for the person reading it.
    #[serde(default)]
    pub not_covered: Vec<String>,
}

/// Approving reviewers and reviewers requesting changes, from each reviewer's
/// latest decisive review. An approval only counts for the commit it was given
/// on: new commits after an approval are unreviewed work.
fn review_verdicts(pr: &PullRequest, reviews: &[Review]) -> (Vec<String>, Vec<String>) {
    let mut latest: BTreeMap<&str, &Review> = BTreeMap::new();
    for r in reviews {
        match r.state {
            ReviewState::Approved | ReviewState::ChangesRequested | ReviewState::Dismissed => {
                latest.insert(r.reviewer.as_str(), r);
            }
            ReviewState::Commented | ReviewState::Pending => {}
        }
    }
    let mut approved = Vec::new();
    let mut changes = Vec::new();
    for (who, r) in latest {
        match r.state {
            ReviewState::ChangesRequested => changes.push(who.to_string()),
            ReviewState::Approved => {
                let on_head = r.commit_id.as_deref().is_none_or(|c| c == pr.head_sha);
                // Authors cannot approve their own pull request.
                if on_head && !who.is_empty() && !who.eq_ignore_ascii_case(&pr.author) {
                    approved.push(who.to_string());
                }
            }
            _ => {}
        }
    }
    (approved, changes)
}

fn describe(state: Option<CheckState>) -> &'static str {
    match state {
        None => "has not been reported",
        Some(CheckState::Pending) => "is still running",
        Some(CheckState::Failure) => "failed",
        Some(CheckState::Neutral) => "finished without a passing result",
        Some(CheckState::Success) => "passed",
    }
}

/// Decide whether automation may merge the pull request now.
pub fn merge_readiness(i: &MergeInputs<'_>) -> MergeReadiness {
    let mut b: Vec<String> = Vec::new();
    let (pr, policy, protection) = (i.pr, i.policy, i.protection);

    // -- configuration ---------------------------------------------------------
    if i.mode != PrMode::AutoMerge {
        b.push(format!(
            "pull request mode is '{}'; automatic merge needs 'auto_merge'",
            i.mode.as_str()
        ));
    }
    if !policy.allow_automatic_merge {
        b.push("the repository policy does not allow automatic merges".into());
    }

    // -- pull request state ----------------------------------------------------
    match pr.state {
        PullState::Open => {}
        PullState::Merged => b.push("the pull request is already merged".into()),
        PullState::Closed => b.push("the pull request is closed".into()),
    }
    if pr.draft {
        b.push("the pull request is a draft".into());
    }
    match pr.mergeable {
        Some(true) => {}
        Some(false) => b.push("the pull request has merge conflicts with its base branch".into()),
        None => b.push(
            "the provider has not finished computing whether the pull request can be merged".into(),
        ),
    }
    // The provider's own verdict already accounts for its branch protection.
    if let Some(state) = pr.mergeable_state.as_deref()
        && !matches!(state, "clean" | "has_hooks")
    {
        b.push(format!("the provider reports merge state '{state}'"));
    }

    // -- policy ----------------------------------------------------------------
    for v in i.report.errors() {
        let place = v
            .path
            .as_deref()
            .map(|p| format!(" ({p})"))
            .unwrap_or_default();
        b.push(format!("policy violation: {}{place}", v.message));
    }

    // -- checks ----------------------------------------------------------------
    if i.checks.head_sha != pr.head_sha {
        b.push("checks were read for a different commit than the pull request head".into());
    }
    for c in i.checks.failing() {
        b.push(format!("check '{}' failed", c.name));
    }
    for c in i.checks.pending() {
        b.push(format!("check '{}' is still running", c.name));
    }
    // Results that could not be read are never taken for passed.
    let mut not_covered = Vec::new();
    for unread in &i.checks.unread {
        match unread {
            UnreadChecks::Statuses => b.push(
                "some checks could not be read: the GitHub token needs the right 'Commit statuses: read'".into(),
            ),
            UnreadChecks::CheckRuns => b.push(
                "some checks could not be read: the GitHub token needs the right 'Actions: read'".into(),
            ),
            // No fine-grained token can read these. GitHub counts them in its
            // own merge state ("clean": mergeable and passing commit status),
            // so that verdict is required, plus a passed result seen here.
            UnreadChecks::OtherApps => {
                if !matches!(pr.mergeable_state.as_deref(), Some("clean" | "has_hooks")) {
                    b.push("some checks could not be read, and GitHub does not report that all of them passed".into());
                }
                if !i.checks.checks.iter().any(|c| c.state == CheckState::Success) {
                    b.push("some checks could not be read, and none of the others passed".into());
                }
                not_covered.push(
                    "check runs of other services than GitHub Actions could not be read with this token; only GitHub's own merge state covers them".into(),
                );
            }
        }
    }
    let mut required: Vec<&str> = policy.required_checks.iter().map(String::as_str).collect();
    for c in &protection.required_checks {
        if !required.contains(&c.as_str()) {
            required.push(c);
        }
    }
    for name in required {
        let state = i.checks.state_of(name);
        // Failing/pending ones were already listed above.
        if !matches!(
            state,
            Some(CheckState::Success | CheckState::Failure | CheckState::Pending)
        ) {
            b.push(format!("required check '{name}' {}", describe(state)));
        }
    }
    if policy.require_tests
        && !i
            .checks
            .checks
            .iter()
            .any(|c| c.state == CheckState::Success)
    {
        b.push(
            "tests are required but no successful check was reported for the head commit".into(),
        );
    }

    // -- reviews ---------------------------------------------------------------
    let (approved, changes) = review_verdicts(pr, i.reviews);
    for who in &changes {
        b.push(format!("changes requested by {who}"));
    }
    let mut needed = policy
        .approvals_needed()
        .max(protection.required_approving_reviews);
    if i.report.requires_review || policy.is_protected(&pr.base_ref) || protection.protected {
        // Sensitive changes and merges into protected branches are never unreviewed.
        needed = needed.max(1);
    }
    let approvals = approved.len() as u32;
    if approvals < needed {
        b.push(format!(
            "{approvals} of {needed} required approving review(s) on the current head commit"
        ));
    }

    // -- branch protection -----------------------------------------------------
    if protection.protected && !protection.details_available {
        b.push(format!("branch '{}' is protected but its rules cannot be read with this token; a human must merge", pr.base_ref));
    }
    if protection.require_code_owner_reviews && pr.mergeable_state.is_none() {
        b.push("code-owner review is required and cannot be verified".into());
    }
    if protection.required_linear_history && i.strategy == MergeStrategy::Merge {
        b.push("the base branch requires linear history; a merge commit is not allowed".into());
    }

    MergeReadiness {
        ready: b.is_empty(),
        blockers: b,
        approvals,
        approvals_needed: needed,
        not_covered,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{Rule, Severity, Violation};
    use crate::provider::{Check, CheckSource};
    use crate::untrusted::Untrusted;
    use chrono::Utc;

    const HEAD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn pr() -> PullRequest {
        PullRequest {
            number: 7,
            title: Untrusted::new("t".into()),
            body: Untrusted::new(String::new()),
            state: PullState::Open,
            draft: false,
            head_ref: "aai/ada/x".into(),
            head_sha: HEAD.into(),
            base_ref: "main".into(),
            author: "aai-bot".into(),
            html_url: String::new(),
            labels: vec![],
            requested_reviewers: vec![],
            mergeable: Some(true),
            mergeable_state: Some("clean".into()),
            merge_commit_sha: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            merged_at: None,
        }
    }

    fn check(name: &str, state: CheckState) -> Check {
        Check {
            name: name.into(),
            state,
            source: CheckSource::CheckRun,
            url: None,
        }
    }

    fn review(who: &str, state: ReviewState, commit: &str) -> Review {
        Review {
            reviewer: who.into(),
            state,
            body: Untrusted::new(String::new()),
            commit_id: Some(commit.into()),
            submitted_at: None,
        }
    }

    struct Case {
        mode: PrMode,
        policy: RepoPolicy,
        report: PolicyReport,
        pr: PullRequest,
        checks: Vec<Check>,
        unread: Vec<UnreadChecks>,
        reviews: Vec<Review>,
        protection: BranchProtection,
        strategy: MergeStrategy,
    }

    impl Case {
        /// A pull request that satisfies every requirement.
        fn good() -> Self {
            Self {
                mode: PrMode::AutoMerge,
                policy: RepoPolicy {
                    allow_automatic_merge: true,
                    required_checks: vec!["ci/test".into()],
                    ..RepoPolicy::default()
                },
                report: PolicyReport::clean(),
                pr: pr(),
                checks: vec![
                    check("ci/test", CheckState::Success),
                    check("lint", CheckState::Success),
                ],
                unread: vec![],
                reviews: vec![review("grace", ReviewState::Approved, HEAD)],
                protection: BranchProtection {
                    protected: true,
                    details_available: true,
                    required_approving_reviews: 1,
                    ..Default::default()
                },
                strategy: MergeStrategy::Squash,
            }
        }

        fn eval(&self) -> MergeReadiness {
            let checks = ChecksSummary {
                head_sha: HEAD.into(),
                checks: self.checks.clone(),
                unread: self.unread.clone(),
            };
            merge_readiness(&MergeInputs {
                mode: self.mode,
                policy: &self.policy,
                report: &self.report,
                pr: &self.pr,
                checks: &checks,
                reviews: &self.reviews,
                protection: &self.protection,
                strategy: self.strategy,
            })
        }
    }

    fn blocked(case: &Case, needle: &str) {
        let r = case.eval();
        assert!(!r.ready, "expected a blocker containing {needle:?}");
        assert!(
            r.blockers.iter().any(|b| b.contains(needle)),
            "no blocker containing {needle:?} in {:?}",
            r.blockers
        );
    }

    #[test]
    fn everything_satisfied_is_ready() {
        let r = Case::good().eval();
        assert!(r.ready, "{:?}", r.blockers);
        assert_eq!((r.approvals, r.approvals_needed), (1, 1));
    }

    #[test]
    fn modes_other_than_auto_merge_never_merge() {
        for mode in [PrMode::Manual, PrMode::AutoPr] {
            blocked(
                &Case {
                    mode,
                    ..Case::good()
                },
                "automatic merge needs",
            );
        }
        let mut c = Case::good();
        c.policy.allow_automatic_merge = false;
        blocked(&c, "does not allow automatic merges");
    }

    #[test]
    fn failing_pending_or_missing_checks_block() {
        let mut c = Case::good();
        c.checks = vec![check("ci/test", CheckState::Failure)];
        blocked(&c, "check 'ci/test' failed");

        c.checks = vec![check("ci/test", CheckState::Pending)];
        blocked(&c, "still running");

        // A non-required check failing still blocks: failed work is never merged silently.
        c.checks = vec![
            check("ci/test", CheckState::Success),
            check("lint", CheckState::Failure),
        ];
        blocked(&c, "check 'lint' failed");

        // Required check absent.
        c.checks = vec![check("lint", CheckState::Success)];
        blocked(&c, "required check 'ci/test' has not been reported");

        // Required check skipped is not green.
        c.checks = vec![check("ci/test", CheckState::Neutral)];
        blocked(
            &c,
            "required check 'ci/test' finished without a passing result",
        );

        // Required by branch protection rather than by policy.
        let mut c = Case::good();
        c.protection.required_checks = vec!["security/scan".into()];
        blocked(&c, "required check 'security/scan'");

        // A re-run that failed after an earlier success under the same name.
        let mut c = Case::good();
        c.checks.push(check("ci/test", CheckState::Failure));
        blocked(&c, "check 'ci/test' failed");
    }

    #[test]
    fn require_tests_needs_a_successful_check() {
        let mut c = Case::good();
        c.policy.require_tests = true;
        c.policy.required_checks.clear();
        assert!(c.eval().ready);
        c.checks.clear();
        blocked(&c, "tests are required");
    }

    #[test]
    fn unread_checks_never_count_as_passed() {
        for unread in [UnreadChecks::Statuses, UnreadChecks::CheckRuns] {
            let mut c = Case::good();
            c.unread = vec![unread];
            blocked(&c, "some checks could not be read");
        }
        // Other services' check runs: only with GitHub's own verdict...
        let mut c = Case::good();
        c.unread = vec![UnreadChecks::OtherApps];
        let r = c.eval();
        assert!(r.ready && r.not_covered.len() == 1, "{r:?}");
        for state in [None, Some("unstable".to_string())] {
            c.pr.mergeable_state = state;
            blocked(&c, "GitHub does not report that all of them passed");
        }
        // ...and a passed result that was read.
        let mut c = Case::good();
        c.unread = vec![UnreadChecks::OtherApps];
        c.policy.required_checks.clear();
        c.checks = vec![check("docs", CheckState::Neutral)];
        blocked(&c, "none of the others passed");
        // A required check that is not among the read ones blocks as before.
        let mut c = Case::good();
        c.unread = vec![UnreadChecks::OtherApps];
        c.protection.required_checks = vec!["other/scan".into()];
        blocked(&c, "required check 'other/scan' has not been reported");
    }

    #[test]
    fn missing_stale_or_negative_reviews_block() {
        let mut c = Case::good();
        c.reviews.clear();
        blocked(&c, "0 of 1 required approving review");

        // Approval given on an older commit does not cover the new head.
        c.reviews = vec![review("grace", ReviewState::Approved, "bbbbbbbb")];
        blocked(&c, "0 of 1 required approving review");

        // The author approving their own PR does not count.
        c.reviews = vec![review("AAI-Bot", ReviewState::Approved, HEAD)];
        blocked(&c, "0 of 1 required approving review");

        // A later change request overrides the same reviewer's approval.
        c.reviews = vec![
            review("grace", ReviewState::Approved, HEAD),
            review("grace", ReviewState::ChangesRequested, HEAD),
        ];
        blocked(&c, "changes requested by grace");

        // Someone else's change request blocks despite an approval.
        c.reviews = vec![
            review("grace", ReviewState::Approved, HEAD),
            review("linus", ReviewState::ChangesRequested, HEAD),
        ];
        blocked(&c, "changes requested by linus");

        // A dismissed approval no longer counts; comments are not approvals.
        c.reviews = vec![
            review("grace", ReviewState::Approved, HEAD),
            review("grace", ReviewState::Dismissed, HEAD),
            review("linus", ReviewState::Commented, HEAD),
        ];
        blocked(&c, "0 of 1 required approving review");

        // A comment after an approval does not cancel it.
        c.reviews = vec![
            review("grace", ReviewState::Approved, HEAD),
            review("grace", ReviewState::Commented, HEAD),
        ];
        assert!(c.eval().ready);

        // Two required: policy or protection, whichever is higher.
        c.protection.required_approving_reviews = 2;
        blocked(&c, "1 of 2 required approving review");
        c.reviews.push(review("linus", ReviewState::Approved, HEAD));
        assert!(c.eval().ready);
    }

    #[test]
    fn protected_or_sensitive_merges_always_need_an_approval() {
        // Policy asks for no review at all, base branch is protected in policy.
        let mut c = Case::good();
        c.policy.require_code_review = false;
        c.policy.required_reviewers = 0;
        c.protection = BranchProtection {
            protected: false,
            details_available: true,
            ..Default::default()
        };
        c.reviews.clear();
        blocked(&c, "0 of 1 required approving review");

        // Unprotected base, no review required: ready without approvals...
        c.pr.base_ref = "develop".into();
        assert!(c.eval().ready, "{:?}", c.eval().blockers);
        // ...unless the change touches sensitive files.
        c.report.requires_review = true;
        blocked(&c, "0 of 1 required approving review");
    }

    #[test]
    fn policy_violations_block() {
        let mut c = Case::good();
        c.report = PolicyReport::from_violations(vec![Violation {
            rule: Rule::SecretDetected,
            severity: Severity::Error,
            path: Some("src/a.rs".into()),
            line: Some(3),
            message: "possible credential".into(),
        }]);
        blocked(&c, "policy violation: possible credential (src/a.rs)");
    }

    #[test]
    fn pull_request_state_blocks() {
        let mut c = Case::good();
        c.pr.draft = true;
        blocked(&c, "draft");
        let mut c = Case::good();
        c.pr.state = PullState::Closed;
        blocked(&c, "closed");
        let mut c = Case::good();
        c.pr.mergeable = Some(false);
        blocked(&c, "merge conflicts");
        let mut c = Case::good();
        c.pr.mergeable = None;
        blocked(&c, "not finished computing");
        for state in ["blocked", "behind", "dirty", "unstable", "unknown", "draft"] {
            let mut c = Case::good();
            c.pr.mergeable_state = Some(state.into());
            blocked(&c, &format!("merge state '{state}'"));
        }
    }

    #[test]
    fn branch_protection_is_respected_never_bypassed() {
        // Rules unreadable: refuse rather than assume.
        let mut c = Case::good();
        c.protection = BranchProtection {
            protected: true,
            details_available: false,
            ..Default::default()
        };
        blocked(&c, "rules cannot be read");

        let mut c = Case::good();
        c.protection.required_linear_history = true;
        c.strategy = MergeStrategy::Merge;
        blocked(&c, "linear history");
        c.strategy = MergeStrategy::Rebase;
        assert!(c.eval().ready);

        let mut c = Case::good();
        c.protection.require_code_owner_reviews = true;
        assert!(
            c.eval().ready,
            "provider verdict 'clean' covers code owners"
        );
        c.pr.mergeable_state = None;
        blocked(&c, "code-owner review");
    }

    #[test]
    fn checks_for_another_commit_do_not_count() {
        let c = Case::good();
        let checks = ChecksSummary {
            head_sha: "cccc".into(),
            checks: c.checks.clone(),
            unread: vec![],
        };
        let r = merge_readiness(&MergeInputs {
            mode: c.mode,
            policy: &c.policy,
            report: &c.report,
            pr: &c.pr,
            checks: &checks,
            reviews: &c.reviews,
            protection: &c.protection,
            strategy: c.strategy,
        });
        assert!(!r.ready && r.blockers[0].contains("different commit"));
    }

    #[test]
    fn every_blocker_is_reported_at_once() {
        let mut c = Case::good();
        c.mode = PrMode::AutoPr;
        c.checks = vec![check("ci/test", CheckState::Failure)];
        c.reviews.clear();
        c.pr.draft = true;
        assert!(c.eval().blockers.len() >= 4);
    }
}
