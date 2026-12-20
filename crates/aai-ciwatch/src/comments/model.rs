//! Settings, the list of trusted logins, and what the UI reads.

use crate::error::{CiError, CiResult, truncate};
use aai_core::id::{EmployeeId, TaskId};
use aai_git::RepositoryId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Most logins one repository can list.
pub const MAX_REVIEWERS: usize = 50;

/// What the owner sets per repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentSettings {
    pub enabled: bool,
    pub max_fix_tasks: u32,
    /// GitHub logins whose review comments become tasks.
    pub reviewers: Vec<String>,
}

impl Default for CommentSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            max_fix_tasks: 3,
            reviewers: Vec::new(),
        }
    }
}

/// `octocat`, `name_company` (managed users) or `dependabot[bot]`.
fn is_login(s: &str) -> bool {
    let name = s.strip_suffix("[bot]").unwrap_or(s);
    (1..=100).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

impl CommentSettings {
    /// Trimmed, without a leading `@` and without repeats; an error when a
    /// login or the cap is not valid, or when it is on with nobody listed.
    pub fn checked(mut self) -> CiResult<Self> {
        if !(1..=10).contains(&self.max_fix_tasks) {
            return Err(CiError::invalid("the task cap must be between 1 and 10"));
        }
        let mut reviewers: Vec<String> = Vec::new();
        for raw in &self.reviewers {
            let login = raw.trim();
            let login = login.strip_prefix('@').unwrap_or(login);
            if !is_login(login) {
                return Err(CiError::invalid(format!(
                    "'{}' is not a GitHub login",
                    truncate(login, 60)
                )));
            }
            if !reviewers.iter().any(|r| r.eq_ignore_ascii_case(login)) {
                reviewers.push(login.to_string());
            }
        }
        if reviewers.len() > MAX_REVIEWERS {
            return Err(CiError::invalid(format!(
                "at most {MAX_REVIEWERS} GitHub logins can be listed"
            )));
        }
        if self.enabled && reviewers.is_empty() {
            return Err(CiError::invalid(
                "list at least one GitHub login whose comments should become tasks",
            ));
        }
        self.reviewers = reviewers;
        Ok(self)
    }
}

/// A trusted login and from when its comments count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reviewer {
    pub login: String,
    pub since: DateTime<Utc>,
}

/// The allow-list. Logins are compared without case, like GitHub does.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Reviewers(pub Vec<Reviewer>);

impl Reviewers {
    /// Whether something `login` wrote at `at` counts.
    pub fn allows(&self, login: &str, at: DateTime<Utc>) -> bool {
        self.0
            .iter()
            .any(|r| r.login.eq_ignore_ascii_case(login) && at >= r.since)
    }

    /// The list after a settings change: a login that was already listed and
    /// active keeps its start time, every other one starts `now`.
    pub(crate) fn updated(&self, was_enabled: bool, logins: &[String], now: DateTime<Utc>) -> Self {
        let since = |login: &str| {
            self.0
                .iter()
                .find(|r| was_enabled && r.login.eq_ignore_ascii_case(login))
                .map_or(now, |r| r.since)
        };
        Self(
            logins
                .iter()
                .map(|l| Reviewer {
                    login: l.clone(),
                    since: since(l),
                })
                .collect(),
        )
    }
}

/// What checking one PR's comments led to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommentOutcome {
    /// The PR was merged or closed.
    Closed,
    /// No new comment by a listed reviewer.
    Nothing,
    /// New comments are there, but not filed yet (reason).
    Waiting(String),
    TaskCreated {
        task: TaskId,
        attempt: u32,
        comments: usize,
    },
    OwnerNotified,
    /// Cap reached and the owner was already told.
    Suppressed,
}

/// Per-PR state for the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrCommentStatus {
    pub repository_id: RepositoryId,
    pub pr_number: u64,
    pub employee_id: EmployeeId,
    /// The newest fix task made from comments on this PR.
    pub last_task: Option<TaskId>,
    /// Tasks since a listed reviewer last approved.
    pub fix_tasks: u32,
    /// Comments no task was made for because the cap was reached.
    pub left_to_owner: u32,
    pub owner_notified_at: Option<DateTime<Utc>>,
    pub last_checked_at: Option<DateTime<Utc>>,
    pub next_check_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(logins: &[&str]) -> CommentSettings {
        CommentSettings {
            enabled: true,
            max_fix_tasks: 3,
            reviewers: logins.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn logins_are_cleaned_and_checked() {
        let s = settings(&[" @Octocat", "octocat", "dependabot[bot]", "ann_acme"])
            .checked()
            .unwrap();
        assert_eq!(s.reviewers, ["Octocat", "dependabot[bot]", "ann_acme"]);
        for bad in ["", "a b", "a/b", "*", "[bot]", "żaba"] {
            assert!(settings(&[bad]).checked().is_err(), "{bad:?}");
        }
        assert!(settings(&[]).checked().is_err(), "on with nobody listed");
        assert!(CommentSettings::default().checked().is_ok());
        let mut s = settings(&["a"]);
        s.max_fix_tasks = 11;
        assert!(s.checked().is_err());
    }

    #[test]
    fn a_login_counts_from_when_it_was_listed() {
        let t0 = Utc::now();
        let t1 = t0 + chrono::Duration::hours(1);
        let ann = ["ann".to_string()];
        let both = ["Ann".to_string(), "bob".to_string()];
        let first = Reviewers::default().updated(false, &ann, t0);
        let second = first.updated(true, &both, t1);
        assert!(second.allows("ANN", t0) && second.allows("bob", t1));
        assert!(!second.allows("bob", t0), "bob's old comments do not count");
        assert!(!second.allows("eve", t1) && !second.allows("", t1));
        // Off and on again: nothing written in between is filed.
        assert!(!second.updated(false, &both, t1).allows("ann", t0));
    }
}
