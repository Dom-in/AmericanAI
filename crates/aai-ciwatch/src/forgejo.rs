//! What Forgejo answers, read into the same shapes as GitHub's, and what its
//! test results mean.
//!
//! Only routes in the swagger file a Forgejo server publishes
//! (`/swagger.v1.json`), the same ones `aai_git`'s Forgejo provider uses:
//!
//! - `GET /repos/{owner}/{repo}/pulls/{index}` (`repoGetPullRequest`): open
//!   or not, and the head commit. Same shape as GitHub's.
//! - `GET /repos/{owner}/{repo}/commits/{ref}/status`
//!   (`repoGetCombinedStatusByRef`, `page`/`limit`): the newest
//!   `CommitStatus` of every context. Forgejo Actions writes one per job.
//! - `GET /repos/{owner}/{repo}/actions/runs` (`ListActionRuns`, filtered by
//!   `head_sha`): whether a run is still going, waits for approval, or was
//!   cancelled.
//!
//! Forgejo's API has no route for job logs, so a fix task for Forgejo names
//! the failed checks and their descriptions, without log lines. Everything
//! read here is untrusted: names and descriptions come from the workflow
//! files of the pull request.

use crate::api::{Fetched, GitHubApi};
use crate::classify::Verdict;
use crate::error::{CiError, CiResult};
use crate::model::{CheckInfo, RunInfo};
use serde_json::Value;

/// Forgejo's default `[api] MAX_RESPONSE_ITEMS` (API usage, "Pagination").
pub(crate) const LIMIT: usize = 50;
/// Pages of commit statuses read for one commit (250 contexts).
const MAX_STATUS_PAGES: usize = 5;

/// The `app` of a commit status that links to a Forgejo Actions run.
pub(crate) const ACTIONS_APP: &str = "forgejo-actions";
/// The `app` of any other commit status.
const STATUS_APP: &str = "commit status";

fn get_fresh(fetched: Fetched) -> CiResult<Value> {
    match fetched {
        Fetched::Fresh { json, .. } => Ok(json),
        Fetched::NotModified => Err(CiError::Decode("unexpected 304".into())),
    }
}

fn opt(v: &Value, k: &str) -> Option<String> {
    v[k].as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
}

/// `ActionRun.status`: unknown, waiting, running, success, failure,
/// cancelled, skipped, blocked. Read into GitHub's status and conclusion
/// words, which [`evaluate`] then reads.
fn run_state(status: &str, need_approval: bool) -> (&'static str, Option<&'static str>) {
    match status {
        "success" => ("completed", Some("success")),
        "failure" => ("completed", Some("failure")),
        "cancelled" => ("completed", Some("cancelled")),
        "skipped" => ("completed", Some("skipped")),
        // Waits for a maintainer to approve it (a pull request from a fork).
        "blocked" => ("waiting", None),
        _ if need_approval => ("waiting", None),
        // waiting (for a runner), running, unknown and anything newer.
        _ => ("in_progress", None),
    }
}

/// `ListActionRunResponse.workflow_runs`.
pub(crate) fn parse_runs(json: &Value) -> CiResult<Vec<RunInfo>> {
    let list = json["workflow_runs"]
        .as_array()
        .ok_or_else(|| CiError::Decode("missing array `workflow_runs`".into()))?;
    list.iter()
        .map(|r| {
            let (status, conclusion) = run_state(
                r["status"].as_str().unwrap_or_default(),
                r["need_approval"].as_bool().unwrap_or(false),
            );
            Ok(RunInfo {
                id: r["id"]
                    .as_u64()
                    .ok_or_else(|| CiError::Decode("a run without an id".into()))?,
                name: opt(r, "workflow_id")
                    .or_else(|| opt(r, "title"))
                    .unwrap_or_else(|| "workflow".into()),
                head_sha: opt(r, "commit_sha")
                    .ok_or_else(|| CiError::Decode("a run without `commit_sha`".into()))?,
                event: opt(r, "event").unwrap_or_default(),
                status: status.into(),
                conclusion: conclusion.map(str::to_string),
                attempt: 1,
            })
        })
        .collect()
}

/// Whether a status links to a Forgejo Actions run of this repository
/// (`…/{owner}/{repo}/actions/runs/{n}…`), which is how Forgejo Actions
/// writes its `target_url`.
fn from_actions(target_url: Option<&str>) -> bool {
    target_url.is_some_and(|u| {
        let path = u.split(['?', '#']).next().unwrap_or("");
        path.contains("/actions/runs/")
    })
}

/// `CombinedStatus.statuses`. `CommitStatusState`: pending, success, error,
/// failure, warning, skipped.
pub(crate) fn parse_statuses(json: &Value) -> CiResult<Vec<CheckInfo>> {
    let list = json["statuses"]
        .as_array()
        .ok_or_else(|| CiError::Decode("missing array `statuses`".into()))?;
    list.iter()
        .map(|s| {
            let (status, conclusion) = match s["status"].as_str().unwrap_or_default() {
                "pending" => ("pending", None),
                "success" => ("completed", Some("success")),
                // Finished without a verdict: does not block, is not a failure.
                "warning" | "skipped" => ("completed", Some("neutral")),
                // error, failure, and anything this build does not know.
                _ => ("completed", Some("failure")),
            };
            let app = if from_actions(s["target_url"].as_str()) {
                ACTIONS_APP
            } else {
                STATUS_APP
            };
            Ok(CheckInfo {
                name: opt(s, "context")
                    .ok_or_else(|| CiError::Decode("a status without `context`".into()))?,
                app: app.into(),
                status: status.into(),
                conclusion: conclusion.map(str::to_string),
                title: opt(s, "description"),
            })
        })
        .collect()
}

/// Every commit status of `sha`, page by page.
pub(crate) async fn read_statuses(
    api: &dyn GitHubApi,
    base: &str,
    sha: &str,
) -> CiResult<Vec<CheckInfo>> {
    let mut all = Vec::new();
    for page in 1..=MAX_STATUS_PAGES {
        let path = format!(
            "{base}/commits/{}/status?limit={LIMIT}&page={page}",
            crate::api::enc(sha)
        );
        let json = get_fresh(api.get_json(&path, None).await?)?;
        let items = parse_statuses(&json)?;
        let full = items.len() >= LIMIT;
        all.extend(items);
        if !full {
            return Ok(all);
        }
    }
    // Reading only part could take a failing commit for a passing one.
    Err(CiError::Decode(format!(
        "the commit has {} or more statuses; they are not read",
        LIMIT * MAX_STATUS_PAGES
    )))
}

/// The Actions runs of `sha`. The server filters by `head_sha`; runs of any
/// other commit are dropped here as well.
pub(crate) async fn read_runs(
    api: &dyn GitHubApi,
    base: &str,
    sha: &str,
) -> CiResult<Vec<RunInfo>> {
    let path = format!(
        "{base}/actions/runs?head_sha={}&limit={LIMIT}",
        crate::api::enc(sha)
    );
    let json = get_fresh(api.get_json(&path, None).await?)?;
    let mut runs = parse_runs(&json)?;
    runs.retain(|r| r.head_sha == sha);
    Ok(runs)
}

/// What the Actions runs and commit statuses of `head_sha` mean.
///
/// Forgejo Actions reports each job as a commit status, and a cancelled job
/// as `failure`. So:
/// - While a run of this commit is still going, nothing is decided: the
///   statuses of its jobs are not final.
/// - A failing status from Forgejo Actions counts when a run of this commit
///   failed, or when no run could be read. When the runs were only
///   cancelled, it is not the agent's fault.
/// - A failing status from anything else counts as it is.
pub(crate) fn evaluate(head_sha: &str, runs: &[RunInfo], statuses: &[CheckInfo]) -> Verdict {
    let runs: Vec<&RunInfo> = runs.iter().filter(|r| r.head_sha == head_sha).collect();
    if runs.is_empty() && statuses.is_empty() {
        return Verdict::NoCi;
    }
    if runs.iter().any(|r| r.status == "waiting") {
        return Verdict::ActionRequired;
    }
    if runs.iter().any(|r| r.status != "completed") {
        return Verdict::Pending;
    }
    let run_failed = runs
        .iter()
        .any(|r| r.conclusion.as_deref() == Some("failure"));
    let run_cancelled = runs
        .iter()
        .any(|r| r.conclusion.as_deref() == Some("cancelled"));
    let actions_count = run_failed || runs.is_empty();
    let failed: Vec<CheckInfo> = statuses
        .iter()
        .filter(|c| c.conclusion.as_deref() == Some("failure"))
        .filter(|c| c.app != ACTIONS_APP || actions_count)
        .cloned()
        .collect();
    if !failed.is_empty() {
        return Verdict::Failed {
            runs: Vec::new(),
            checks: failed,
        };
    }
    if statuses.iter().any(|c| c.status != "completed") {
        return Verdict::Pending;
    }
    if run_cancelled
        || statuses
            .iter()
            .any(|c| c.conclusion.as_deref() == Some("failure"))
    {
        return Verdict::Cancelled;
    }
    Verdict::Passed
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(id: u64, status: &str) -> Value {
        json!({"id": id, "commit_sha": "a", "status": status, "workflow_id": "ci.yml", "event": "pull_request"})
    }

    fn status(context: &str, state: &str, actions: bool) -> Value {
        let url = if actions {
            "https://forge.test/acme/widgets/actions/runs/7/jobs/0"
        } else {
            "https://ci.example/build/1"
        };
        json!({"context": context, "status": state, "target_url": url, "description": "d"})
    }

    fn verdict(runs: &[Value], statuses: &[Value]) -> Verdict {
        let runs = parse_runs(&json!({ "workflow_runs": runs })).unwrap();
        let statuses = parse_statuses(&json!({ "statuses": statuses })).unwrap();
        evaluate("a", &runs, &statuses)
    }

    #[test]
    fn runs_and_statuses_decide_like_github() {
        assert_eq!(verdict(&[], &[]), Verdict::NoCi);
        assert_eq!(
            verdict(
                &[run(1, "success")],
                &[status("ci / test", "success", true)]
            ),
            Verdict::Passed
        );
        // A job failed but the run is still going: not final yet.
        assert_eq!(
            verdict(
                &[run(1, "running")],
                &[status("ci / test", "failure", true)]
            ),
            Verdict::Pending
        );
        assert_eq!(verdict(&[run(1, "blocked")], &[]), Verdict::ActionRequired);
        let failed = verdict(
            &[run(1, "failure")],
            &[
                status("ci / test", "failure", true),
                status("ci / lint", "success", true),
            ],
        );
        assert!(
            matches!(&failed, Verdict::Failed { runs, checks } if runs.is_empty() && checks.len() == 1 && checks[0].name == "ci / test"),
            "{failed:?}"
        );
        // A cancelled run reports its jobs as failures: not the agent's.
        assert_eq!(
            verdict(
                &[run(1, "cancelled")],
                &[status("ci / test", "failure", true)]
            ),
            Verdict::Cancelled
        );
        // Another CI's failure counts whatever the runs did.
        assert!(matches!(
            verdict(
                &[run(1, "cancelled")],
                &[status("woodpecker", "error", false)]
            ),
            Verdict::Failed { .. }
        ));
        // No runs readable: an Actions status is taken as it is.
        assert!(matches!(
            verdict(&[], &[status("ci / test", "failure", true)]),
            Verdict::Failed { .. }
        ));
        assert_eq!(
            verdict(&[], &[status("ci / test", "pending", true)]),
            Verdict::Pending
        );
        assert_eq!(
            verdict(&[], &[status("docs", "warning", false)]),
            Verdict::Passed
        );
    }

    #[test]
    fn runs_of_other_commits_are_ignored() {
        let runs = parse_runs(&json!({"workflow_runs": [
            {"id": 1, "commit_sha": "old", "status": "running"}
        ]}))
        .unwrap();
        assert_eq!(evaluate("a", &runs, &[]), Verdict::NoCi);
        assert!(parse_runs(&json!({"workflow_runs": [{"id": 1, "status": "running"}]})).is_err());
        assert!(parse_runs(&json!({})).is_err());
    }
}
