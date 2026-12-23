//! Settings, the list of trusted logins, and what the UI reads.

use crate::error::{CiError, CiResult, truncate};
use crate::users::GitHubUser;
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
    /// Logins (GitHub or Forgejo) whose review comments become tasks.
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

/// `octocat`, `name_company` (managed users), `dependabot[bot]`, or a
/// Forgejo user name, which may also contain dots (`ann.lee`).
fn is_login(s: &str) -> bool {
    let name = s.strip_suffix("[bot]").unwrap_or(s);
    (1..=100).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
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
                    "'{}' is not a user name",
                    truncate(login, 60)
                )));
            }
            if !reviewers.iter().any(|r| r.eq_ignore_ascii_case(login)) {
                reviewers.push(login.to_string());
            }
        }
        if reviewers.len() > MAX_REVIEWERS {
            return Err(CiError::invalid(format!(
                "at most {MAX_REVIEWERS} user names can be listed"
            )));
        }
        if self.enabled && reviewers.is_empty() {
            return Err(CiError::invalid(
                "list at least one user name whose comments should become tasks",
            ));
        }
        self.reviewers = reviewers;
        Ok(self)
    }
}

/// A trusted GitHub account and from when its comments count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reviewer {
    /// The name when it was listed; for display only.
    pub login: String,
    /// GitHub's numeric user id: what authors are matched by. A login can be
    /// given up and taken by someone else, an id cannot. `None`: saved before
    /// ids were stored; matches nobody and has to be listed again.
    #[serde(default)]
    pub id: Option<i64>,
    pub since: DateTime<Utc>,
}

/// The allow-list. Authors are matched by id only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Reviewers(pub Vec<Reviewer>);

impl Reviewers {
    /// Whether something the account `author` wrote at `at` counts.
    pub fn allows(&self, author: i64, at: DateTime<Utc>) -> bool {
        self.0.iter().any(|r| r.id == Some(author) && at >= r.since)
    }

    /// The entry of a login that was looked up before.
    pub(crate) fn known(&self, login: &str) -> Option<&Reviewer> {
        self.0
            .iter()
            .find(|r| r.id.is_some() && r.login.eq_ignore_ascii_case(login))
    }

    /// The list after a settings change: an account that was already listed
    /// and active keeps its start time, every other one starts `now`.
    pub(crate) fn updated(
        &self,
        was_enabled: bool,
        users: Vec<GitHubUser>,
        now: DateTime<Utc>,
    ) -> Self {
        let since = |id: i64| {
            self.0
                .iter()
                .find(|r| was_enabled && r.id == Some(id))
                .map_or(now, |r| r.since)
        };
        let mut out: Vec<Reviewer> = Vec::new();
        for u in users {
            if !out.iter().any(|r| r.id == Some(u.id)) {
                out.push(Reviewer {
                    since: since(u.id),
                    login: u.login,
                    id: Some(u.id),
                });
            }
        }
        Self(out)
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
    fn an_account_counts_by_id_from_when_it_was_listed() {
        let t0 = Utc::now();
        let t1 = t0 + chrono::Duration::hours(1);
        let user = |login: &str, id| GitHubUser {
            login: login.into(),
            id,
        };
        let both = || vec![user("Ann", 1), user("bob", 2), user("ann-again", 1)];
        let first = Reviewers::default().updated(false, vec![user("ann", 1)], t0);
        let second = first.updated(true, both(), t1);
        assert_eq!(second.0.len(), 2, "one entry per account");
        assert!(second.allows(1, t0) && second.allows(2, t1));
        assert!(!second.allows(2, t0), "bob's old comments do not count");
        assert!(!second.allows(3, t1));
        // Off and on again: nothing written in between is filed.
        assert!(!second.updated(false, both(), t1).allows(1, t0));
    }

    #[test]
    fn an_entry_without_an_id_matches_nobody() {
        let old: Reviewers =
            serde_json::from_str(r#"[{"login":"ann","since":"2026-12-01T00:00:00Z"}]"#).unwrap();
        assert_eq!(old.0[0].id, None);
        assert!(!old.allows(0, Utc::now()) && !old.allows(1, Utc::now()));
        assert!(old.known("ann").is_none(), "it is looked up again");
    }
}
