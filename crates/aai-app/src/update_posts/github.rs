//! What is read from GitHub, and which updates it holds. Pure: no requests,
//! no storage.

use super::UpdateEvent;
use super::text;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Results of checks kept per repository, newest runs first.
const MAX_CHECKS: usize = 400;

/// One of GitHub's lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum List {
    Pulls,
    Runs,
    Releases,
    Issues,
}

impl List {
    pub(super) const ALL: [Self; 4] = [Self::Pulls, Self::Runs, Self::Releases, Self::Issues];

    pub(super) fn events(self) -> &'static [UpdateEvent] {
        use UpdateEvent::*;
        match self {
            Self::Pulls => &[PrOpened, PrMerged],
            Self::Runs => &[ChecksFailed, ChecksFixed],
            Self::Releases => &[Release],
            Self::Issues => &[IssueOpened],
        }
    }

    pub(super) fn per_page(self) -> usize {
        match self {
            Self::Releases => 20,
            _ => 50,
        }
    }

    /// `base` is `/repos/{owner}/{name}`.
    pub(super) fn path(self, base: &str, page: usize) -> String {
        let list = match self {
            Self::Pulls => "pulls?state=all&sort=updated&direction=desc&",
            Self::Runs => "actions/runs?exclude_pull_requests=true&",
            Self::Releases => "releases?",
            Self::Issues => "issues?state=all&sort=created&direction=desc&",
        };
        format!("{base}/{list}per_page={}&page={page}", self.per_page())
    }

    /// The field the list is sorted by, newest first.
    fn sorted_by(self) -> &'static str {
        match self {
            Self::Pulls => "updated_at",
            _ => "created_at",
        }
    }

    /// A long check run finishes far down the list.
    pub(super) fn look_behind(self) -> Duration {
        match self {
            Self::Runs => Duration::hours(3),
            _ => Duration::minutes(10),
        }
    }
}

/// How far a list was read.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Cursor {
    #[serde(default)]
    pub etag: Option<String>,
    /// The newest event that already existed at the first check, by GitHub's
    /// clock. Nothing up to here is ever posted.
    #[serde(default)]
    pub start_after: Option<DateTime<Utc>>,
    /// The newest entry of the last check.
    #[serde(default)]
    pub newest: Option<DateTime<Utc>>,
}

/// The last finished run of one workflow on one branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct CheckState {
    pub run: i64,
    pub attempt: i64,
    pub failing: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Position {
    /// A list that is missing here has not been read yet.
    #[serde(default)]
    pub lists: BTreeMap<List, Cursor>,
    /// By `workflow id/branch`.
    #[serde(default)]
    pub checks: BTreeMap<String, CheckState>,
}

/// One thing that happened, ready to post.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Update {
    pub key: String,
    pub event: UpdateEvent,
    pub at: DateTime<Utc>,
    pub label: String,
    pub body: String,
}

#[derive(Debug, Default)]
pub(super) struct Page {
    pub entries: Vec<Value>,
    pub newest: Option<DateTime<Utc>>,
    pub oldest: Option<DateTime<Utc>>,
}

fn time(v: &Value, key: &str) -> Option<DateTime<Utc>> {
    let t = DateTime::parse_from_rfc3339(v[key].as_str()?).ok()?;
    Some(t.with_timezone(&Utc))
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

pub(super) fn parse_page(list: List, json: Value) -> Result<Page, String> {
    let json = match (list, json) {
        (List::Runs, Value::Object(mut o)) => o.remove("workflow_runs").unwrap_or(Value::Null),
        (_, v) => v,
    };
    let Value::Array(entries) = json else {
        return Err("GitHub did not return a list".into());
    };
    let times = entries.iter().filter_map(|e| time(e, list.sorted_by()));
    let (newest, oldest) = times.fold((None, None), |(hi, lo): (Option<_>, Option<_>), t| {
        (
            hi.max(Some(t)),
            Some(lo.map_or(t, |l: DateTime<Utc>| l.min(t))),
        )
    });
    Ok(Page {
        entries,
        newest,
        oldest,
    })
}

fn by(v: &Value) -> String {
    match v["user"]["login"].as_str() {
        Some(login) => format!(" by {}", text::name(login)),
        None => String::new(),
    }
}

/// The updates in entries of a list other than [`List::Runs`]. `repo` is
/// `owner/name`.
pub(super) fn updates(list: List, repo: &str, entries: &[Value]) -> Vec<Update> {
    let mut out = Vec::new();
    let mut push = |event: UpdateEvent, id: String, at, label, what: String, v: &Value| {
        out.push(Update {
            key: format!("{}:{id}", event.as_str()),
            event,
            at,
            label,
            body: text::line(repo, &what, v["html_url"].as_str()),
        });
    };
    for v in entries {
        let number = v["number"].as_i64();
        let title = text::title(str_of(v, "title"));
        match list {
            List::Pulls => {
                let Some(n) = number else { continue };
                let label = format!("{repo} #{n}");
                if let Some(at) = time(v, "created_at") {
                    let what = format!("pull request \\#{n} opened{}: {title}", by(v));
                    push(
                        UpdateEvent::PrOpened,
                        n.to_string(),
                        at,
                        label.clone(),
                        what,
                        v,
                    );
                }
                if let Some(at) = time(v, "merged_at") {
                    let what = format!("pull request \\#{n} merged: {title}");
                    push(UpdateEvent::PrMerged, n.to_string(), at, label, what, v);
                }
            }
            List::Issues => {
                // GitHub lists pull requests as issues too.
                if v.get("pull_request").is_some_and(|p| !p.is_null()) {
                    continue;
                }
                if let (Some(n), Some(at)) = (number, time(v, "created_at")) {
                    let what = format!("new issue \\#{n}{}: {title}", by(v));
                    push(
                        UpdateEvent::IssueOpened,
                        n.to_string(),
                        at,
                        format!("{repo} #{n}"),
                        what,
                        v,
                    );
                }
            }
            List::Releases => {
                if v["draft"].as_bool() != Some(false) {
                    continue;
                }
                if let (Some(id), Some(at)) = (v["id"].as_i64(), time(v, "published_at")) {
                    let tag = text::name(str_of(v, "tag_name"));
                    let kind = match v["prerelease"].as_bool() {
                        Some(true) => "test release",
                        _ => "release",
                    };
                    let named = text::title(str_of(v, "name"));
                    let what = if str_of(v, "name").trim().is_empty() || named == tag {
                        format!("{kind} {tag} is out")
                    } else {
                        format!("{kind} {tag} is out: {named}")
                    };
                    push(
                        UpdateEvent::Release,
                        id.to_string(),
                        at,
                        repo.to_string(),
                        what,
                        v,
                    );
                }
            }
            List::Runs => {}
        }
    }
    out
}

/// Changes from passing to failing and back, per workflow and branch, and
/// the new state. Runs from forks are left out: anybody can start those, with
/// a branch name of their choice. A cancelled or skipped run changes nothing.
pub(super) fn check_updates(
    repo: &str,
    entries: &[Value],
    checks: &mut BTreeMap<String, CheckState>,
) -> Vec<Update> {
    // Newest finished run per key.
    let mut latest: BTreeMap<String, (CheckState, &Value)> = BTreeMap::new();
    for v in entries {
        let same_repo = v["repository"]["id"].as_i64();
        if same_repo.is_none() || same_repo != v["head_repository"]["id"].as_i64() {
            continue;
        }
        let failing = match (str_of(v, "status"), str_of(v, "conclusion")) {
            ("completed", "success") => false,
            ("completed", "failure" | "timed_out" | "startup_failure") => true,
            _ => continue,
        };
        let (Some(run), Some(workflow)) = (v["id"].as_i64(), v["workflow_id"].as_i64()) else {
            continue;
        };
        let state = CheckState {
            run,
            attempt: v["run_attempt"].as_i64().unwrap_or(1),
            failing,
        };
        let key = format!("{workflow}/{}", str_of(v, "head_branch"));
        match latest.get(&key) {
            Some((s, _)) if (s.run, s.attempt) >= (state.run, state.attempt) => {}
            _ => {
                latest.insert(key, (state, v));
            }
        }
    }
    let mut out = Vec::new();
    for (key, (state, v)) in latest {
        let before = checks.get(&key);
        if before.is_some_and(|b| (b.run, b.attempt) >= (state.run, state.attempt)) {
            continue;
        }
        let was_failing = before.is_some_and(|b| b.failing);
        if was_failing != state.failing {
            let (event, verb) = if state.failing {
                (UpdateEvent::ChecksFailed, "failed")
            } else {
                (UpdateEvent::ChecksFixed, "work again")
            };
            let what = format!(
                "checks {verb} on branch {}: {}",
                text::name(str_of(v, "head_branch")),
                text::name(str_of(v, "name"))
            );
            if let Some(at) = time(v, "updated_at") {
                out.push(Update {
                    key: format!("{}:{}:{}", event.as_str(), state.run, state.attempt),
                    event,
                    at,
                    label: repo.to_string(),
                    body: text::line(repo, &what, v["html_url"].as_str()),
                });
            }
        }
        checks.insert(key, state);
    }
    if checks.len() > MAX_CHECKS {
        let mut runs: Vec<i64> = checks.values().map(|c| c.run).collect();
        runs.sort_unstable_by(|a, b| b.cmp(a));
        let oldest = runs[MAX_CHECKS - 1];
        checks.retain(|_, c| c.run >= oldest);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(id: i64, attempt: i64, branch: &str, conclusion: &str) -> Value {
        json!({"id": id, "run_attempt": attempt, "workflow_id": 7, "name": "CI", "head_branch": branch,
            "status": if conclusion.is_empty() { "in_progress" } else { "completed" }, "conclusion": conclusion,
            "repository": {"id": 1}, "head_repository": {"id": 1},
            "updated_at": "2026-12-20T10:00:00Z", "html_url": format!("https://github.com/a/b/actions/runs/{id}")})
    }

    fn events(
        entries: &[Value],
        checks: &mut BTreeMap<String, CheckState>,
    ) -> Vec<(UpdateEvent, String)> {
        check_updates("a/b", entries, checks)
            .into_iter()
            .map(|u| (u.event, u.key))
            .collect()
    }

    #[test]
    fn only_changes_between_failing_and_passing_count() {
        use UpdateEvent::{ChecksFailed, ChecksFixed};
        let mut c = BTreeMap::new();
        assert_eq!(events(&[run(1, 1, "dev", "success")], &mut c), vec![]);
        assert_eq!(
            events(
                &[run(2, 1, "dev", "failure"), run(1, 1, "dev", "success")],
                &mut c
            ),
            vec![(ChecksFailed, "checks_failed:2:1".into())]
        );
        // Still failing, cancelled, running, and the older run again: nothing new.
        assert_eq!(events(&[run(3, 1, "dev", "timed_out")], &mut c), vec![]);
        assert_eq!(events(&[run(4, 1, "dev", "cancelled")], &mut c), vec![]);
        assert_eq!(
            events(&[run(5, 1, "dev", ""), run(1, 1, "dev", "success")], &mut c),
            vec![]
        );
        // The same run passes when it is started again.
        assert_eq!(
            events(&[run(3, 2, "dev", "success")], &mut c),
            vec![(ChecksFixed, "checks_fixed:3:2".into())]
        );
        // While it runs once more, an older failure does not come back.
        assert_eq!(
            events(&[run(3, 3, "dev", ""), run(2, 1, "dev", "failure")], &mut c),
            vec![]
        );
    }

    #[test]
    fn branches_are_apart_and_forks_are_left_out() {
        let mut c = BTreeMap::new();
        let mut fork = run(9, 1, "main", "failure");
        fork["head_repository"]["id"] = json!(2);
        let mut gone = run(10, 1, "main", "failure");
        gone["head_repository"] = Value::Null;
        assert_eq!(events(&[gone, fork], &mut c), vec![]);
        assert_eq!(
            events(
                &[run(2, 1, "x", "failure"), run(1, 1, "main", "success")],
                &mut c
            )
            .len(),
            1
        );
        assert_eq!(c.len(), 2);
    }

    #[test]
    fn the_kept_results_are_bounded_to_the_newest() {
        let mut c = BTreeMap::new();
        for i in 0..(MAX_CHECKS as i64 + 50) {
            events(&[run(i, 1, &format!("b{i}"), "success")], &mut c);
        }
        assert_eq!(c.len(), MAX_CHECKS);
        assert!(c.values().all(|s| s.run >= 50));
    }

    #[test]
    fn entries_become_lines() {
        let pr = json!({"number": 12, "title": "Fix *all*", "user": {"login": "alice"}, "html_url": "https://github.com/a/b/pull/12",
            "created_at": "2026-12-20T10:00:00Z", "merged_at": "2026-12-20T11:00:00Z", "updated_at": "2026-12-20T11:00:00Z"});
        let got = updates(List::Pulls, "a/b", &[pr]);
        assert_eq!(
            got.iter().map(|u| u.body.as_str()).collect::<Vec<_>>(),
            vec![
                r"**a/b**: pull request \#12 opened by alice: Fix \*all\* <https://github.com/a/b/pull/12>",
                r"**a/b**: pull request \#12 merged: Fix \*all\* <https://github.com/a/b/pull/12>",
            ]
        );
        assert_eq!(
            (got[0].key.as_str(), got[1].key.as_str()),
            ("pr_opened:12", "pr_merged:12")
        );
        assert_eq!(got[0].label, "a/b #12");

        let pr_as_issue = json!({"number": 1, "title": "t", "created_at": "2026-12-20T10:00:00Z", "pull_request": {}});
        assert!(updates(List::Issues, "a/b", &[pr_as_issue]).is_empty());

        let release = |draft: bool, name: &str| {
            json!({"id": 5, "tag_name": "v1", "name": name, "draft": draft, "prerelease": false,
                "published_at": if draft { Value::Null } else { json!("2026-12-20T10:00:00Z") }})
        };
        assert!(updates(List::Releases, "a/b", &[release(true, "x")]).is_empty());
        assert_eq!(
            updates(List::Releases, "a/b", &[release(false, "")])[0].body,
            "**a/b**: release v1 is out"
        );
        assert_eq!(
            updates(List::Releases, "a/b", &[release(false, "Big")])[0].body,
            "**a/b**: release v1 is out: Big"
        );
    }

    #[test]
    fn a_page_knows_its_span() {
        let p = parse_page(
            List::Runs,
            json!({"workflow_runs": [{"created_at": "2026-12-20T10:00:00Z"}, {"created_at": "2026-12-20T08:00:00Z"}]}),
        )
        .unwrap();
        assert!(p.newest > p.oldest);
        assert!(parse_page(List::Pulls, json!({"message": "x"})).is_err());
    }
}
