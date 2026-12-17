//! Pure matching of an issue against a watch's filters.

use super::{AssigneeFilter, IssueFilters};
use crate::provider::{Issue, IssueState};
use chrono::{DateTime, Utc};

fn has_label(issue: &Issue, label: &str) -> bool {
    issue.labels.iter().any(|l| l.eq_ignore_ascii_case(label))
}

fn contains_any(haystack: &str, needles: &[String]) -> bool {
    let lower = haystack.to_lowercase();
    needles
        .iter()
        .filter(|n| !n.trim().is_empty())
        .any(|n| lower.contains(&n.to_lowercase()))
}

impl IssueFilters {
    /// Why the issue is not eligible, or `None` when it matches.
    ///
    /// Title and body are only searched for the configured keywords here; they
    /// are never interpreted.
    pub fn rejection(
        &self,
        issue: &Issue,
        watch_started_at: DateTime<Utc>,
    ) -> Option<&'static str> {
        if issue.is_pull_request {
            return Some("is a pull request");
        }
        if issue.state != IssueState::Open {
            return Some("is not open");
        }
        if !self.include_existing && issue.updated_at < watch_started_at {
            return Some("was not updated since the watch started");
        }
        if !self.labels_any.is_empty() && !self.labels_any.iter().any(|l| has_label(issue, l)) {
            return Some("has none of the required labels");
        }
        if !self.labels_all.iter().all(|l| has_label(issue, l)) {
            return Some("is missing a required label");
        }
        if self.exclude_labels.iter().any(|l| has_label(issue, l)) {
            return Some("has an excluded label");
        }
        match self.assignee {
            AssigneeFilter::Any => {}
            AssigneeFilter::Unassigned if !issue.assignees.is_empty() => {
                return Some("is already assigned");
            }
            AssigneeFilter::Assigned if issue.assignees.is_empty() => {
                return Some("has no assignee");
            }
            _ => {}
        }
        if !self.author_allowlist.is_empty()
            && !self
                .author_allowlist
                .iter()
                .any(|a| a.eq_ignore_ascii_case(&issue.author))
        {
            return Some("author is not on the allowlist");
        }
        let (title, body) = (issue.title.as_untrusted(), issue.body.as_untrusted());
        if !self.title_keywords.is_empty() && !contains_any(title, &self.title_keywords) {
            return Some("title has none of the required keywords");
        }
        if !self.body_keywords.is_empty() && !contains_any(body, &self.body_keywords) {
            return Some("body has none of the required keywords");
        }
        if contains_any(title, &self.exclude_keywords) || contains_any(body, &self.exclude_keywords)
        {
            return Some("contains an excluded keyword");
        }
        None
    }

    pub fn matches(&self, issue: &Issue, watch_started_at: DateTime<Utc>) -> bool {
        self.rejection(issue, watch_started_at).is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::untrusted::Untrusted;
    use chrono::Duration;

    fn issue(labels: &[&str]) -> Issue {
        let now = Utc::now();
        Issue {
            number: 1,
            title: Untrusted::new("Crash when saving".into()),
            body: Untrusted::new("Steps to reproduce: click Save.".into()),
            state: IssueState::Open,
            labels: labels.iter().map(|s| s.to_string()).collect(),
            assignees: vec![],
            author: "alice".into(),
            html_url: String::new(),
            comments: 0,
            created_at: now,
            updated_at: now,
            closed_at: None,
            is_pull_request: false,
        }
    }

    fn open_filters() -> IssueFilters {
        IssueFilters {
            labels_any: vec![],
            exclude_labels: vec![],
            ..IssueFilters::default()
        }
    }

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn default_requires_the_aai_label() {
        let started = Utc::now() - Duration::hours(1);
        let f = IssueFilters::default();
        assert_eq!(
            f.rejection(&issue(&["bug"]), started),
            Some("has none of the required labels")
        );
        assert!(
            f.matches(&issue(&["bug", "AAI"]), started),
            "labels compare case-insensitively"
        );
        assert_eq!(
            f.rejection(&issue(&["aai", "wontfix"]), started),
            Some("has an excluded label")
        );
    }

    #[test]
    fn label_any_all_exclude() {
        let started = Utc::now() - Duration::hours(1);
        let f = IssueFilters {
            labels_any: strings(&["bug", "regression"]),
            labels_all: strings(&["ready", "backend"]),
            exclude_labels: strings(&["blocked"]),
            ..open_filters()
        };
        assert!(f.matches(&issue(&["regression", "ready", "backend"]), started));
        assert!(!f.matches(&issue(&["ready", "backend"]), started));
        assert!(!f.matches(&issue(&["bug", "ready"]), started));
        assert!(!f.matches(&issue(&["bug", "ready", "backend", "blocked"]), started));
    }

    #[test]
    fn pull_requests_and_closed_issues_never_match() {
        let started = Utc::now() - Duration::hours(1);
        let mut pr = issue(&[]);
        pr.is_pull_request = true;
        assert_eq!(
            open_filters().rejection(&pr, started),
            Some("is a pull request")
        );
        let mut closed = issue(&[]);
        closed.state = IssueState::Closed;
        assert_eq!(
            open_filters().rejection(&closed, started),
            Some("is not open")
        );
    }

    #[test]
    fn assignee_author_and_keywords() {
        let started = Utc::now() - Duration::hours(1);
        let mut assigned = issue(&[]);
        assigned.assignees = vec!["bob".into()];
        let unassigned_only = IssueFilters {
            assignee: AssigneeFilter::Unassigned,
            ..open_filters()
        };
        assert!(unassigned_only.matches(&issue(&[]), started));
        assert!(!unassigned_only.matches(&assigned, started));
        let assigned_only = IssueFilters {
            assignee: AssigneeFilter::Assigned,
            ..open_filters()
        };
        assert!(
            assigned_only.matches(&assigned, started)
                && !assigned_only.matches(&issue(&[]), started)
        );

        let authors = IssueFilters {
            author_allowlist: strings(&["Alice", "carol"]),
            ..open_filters()
        };
        assert!(authors.matches(&issue(&[]), started));
        let mut stranger = issue(&[]);
        stranger.author = "mallory".into();
        assert_eq!(
            authors.rejection(&stranger, started),
            Some("author is not on the allowlist")
        );

        let kw = IssueFilters {
            title_keywords: strings(&["crash", "panic"]),
            body_keywords: strings(&["reproduce"]),
            exclude_keywords: strings(&["windows xp"]),
            ..open_filters()
        };
        assert!(kw.matches(&issue(&[]), started));
        let mut other = issue(&[]);
        other.title = Untrusted::new("Feature request".into());
        assert!(!kw.matches(&other, started));
        let mut excluded = issue(&[]);
        excluded.body = Untrusted::new("How to reproduce on Windows XP".into());
        assert_eq!(
            kw.rejection(&excluded, started),
            Some("contains an excluded keyword")
        );
    }

    #[test]
    fn issues_older_than_the_watch_need_include_existing() {
        let started = Utc::now();
        let mut old = issue(&[]);
        old.updated_at = started - Duration::days(30);
        assert_eq!(
            open_filters().rejection(&old, started),
            Some("was not updated since the watch started")
        );
        assert!(
            IssueFilters {
                include_existing: true,
                ..open_filters()
            }
            .matches(&old, started)
        );
    }
}
