//! Pure decisions: parse the API's JSON and decide what a set of runs means.

use crate::error::{CiError, CiResult};
use crate::model::{CheckInfo, JobInfo, RunInfo};
use serde_json::Value;

/// What the CI of one head commit amounts to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    NoCi,
    Pending,
    Passed,
    ActionRequired,
    /// Cancelled runs and nothing failed: not the agent's fault.
    Cancelled,
    /// The run as a whole could not do its job (timed out, startup failure).
    Infrastructure(String),
    Failed {
        runs: Vec<RunInfo>,
        checks: Vec<CheckInfo>,
    },
}

const FAILED: &[&str] = &["failure"];
const EXTERNAL_FAILED: &[&str] = &["failure", "timed_out"];
const GREEN: &[&str] = &["success", "neutral", "skipped"];

fn is(c: &Option<String>, set: &[&str]) -> bool {
    c.as_deref().is_some_and(|c| set.contains(&c))
}

/// Decide what the runs and checks for `head_sha` mean. Runs for another
/// commit were superseded by a newer push and are ignored.
pub fn evaluate(head_sha: &str, runs: &[RunInfo], checks: &[CheckInfo]) -> Verdict {
    let runs: Vec<&RunInfo> = runs.iter().filter(|r| r.head_sha == head_sha).collect();
    if runs.is_empty() && checks.is_empty() {
        return Verdict::NoCi;
    }
    let failed_runs: Vec<RunInfo> = runs
        .iter()
        .filter(|r| r.status == "completed" && is(&r.conclusion, FAILED))
        .map(|r| (*r).clone())
        .collect();
    let failed_checks: Vec<CheckInfo> = checks
        .iter()
        .filter(|c| c.status == "completed" && is(&c.conclusion, EXTERNAL_FAILED))
        .cloned()
        .collect();
    if !failed_runs.is_empty() || !failed_checks.is_empty() {
        return Verdict::Failed {
            runs: failed_runs,
            checks: failed_checks,
        };
    }
    let pending = runs.iter().any(|r| r.status != "completed")
        || checks.iter().any(|c| c.status != "completed");
    if pending {
        // `waiting`/`action_required` runs need a maintainer, not time.
        if runs
            .iter()
            .any(|r| r.status == "waiting" || is(&r.conclusion, &["action_required"]))
        {
            return Verdict::ActionRequired;
        }
        return Verdict::Pending;
    }
    if runs.iter().any(|r| is(&r.conclusion, &["action_required"])) {
        return Verdict::ActionRequired;
    }
    if let Some(r) = runs
        .iter()
        .find(|r| is(&r.conclusion, &["timed_out", "startup_failure", "stale"]))
    {
        return Verdict::Infrastructure(format!(
            "workflow run {} ended as {}",
            r.id,
            r.conclusion.as_deref().unwrap_or("?")
        ));
    }
    if runs.iter().any(|r| is(&r.conclusion, &["cancelled"]))
        || checks.iter().any(|c| is(&c.conclusion, &["cancelled"]))
    {
        return Verdict::Cancelled;
    }
    if runs.iter().all(|r| is(&r.conclusion, GREEN))
        && checks.iter().all(|c| is(&c.conclusion, GREEN))
    {
        return Verdict::Passed;
    }
    // Unknown conclusion: treat as still settling rather than blaming anyone.
    Verdict::Pending
}

fn str_field(v: &Value, k: &str) -> CiResult<String> {
    v[k].as_str()
        .map(str::to_string)
        .ok_or_else(|| CiError::Decode(format!("missing field `{k}`")))
}

fn u64_field(v: &Value, k: &str) -> CiResult<u64> {
    v[k].as_u64()
        .ok_or_else(|| CiError::Decode(format!("missing field `{k}`")))
}

fn array<'a>(v: &'a Value, k: &str) -> CiResult<&'a Vec<Value>> {
    v[k].as_array()
        .ok_or_else(|| CiError::Decode(format!("missing array `{k}`")))
}

pub fn parse_runs(json: &Value) -> CiResult<Vec<RunInfo>> {
    array(json, "workflow_runs")?
        .iter()
        .map(|r| {
            Ok(RunInfo {
                id: u64_field(r, "id")?,
                name: r["name"].as_str().unwrap_or("workflow").to_string(),
                head_sha: str_field(r, "head_sha")?,
                event: r["event"].as_str().unwrap_or_default().to_string(),
                status: str_field(r, "status")?,
                conclusion: r["conclusion"].as_str().map(str::to_string),
                attempt: r["run_attempt"].as_u64().unwrap_or(1) as u32,
            })
        })
        .collect()
}

/// Check runs from apps other than GitHub Actions.
pub fn parse_external_checks(json: &Value) -> CiResult<Vec<CheckInfo>> {
    let mut out = Vec::new();
    for c in array(json, "check_runs")? {
        let app = c["app"]["slug"].as_str().unwrap_or_default().to_string();
        if app == "github-actions" {
            continue;
        }
        out.push(CheckInfo {
            name: str_field(c, "name")?,
            app,
            status: str_field(c, "status")?,
            conclusion: c["conclusion"].as_str().map(str::to_string),
            title: c["output"]["title"].as_str().map(str::to_string),
        });
    }
    Ok(out)
}

/// The latest commit status of each context, from the combined status.
/// GitHub's `state` over all of them is not used: it is `pending` when there
/// are none.
pub fn parse_statuses(json: &Value) -> CiResult<Vec<CheckInfo>> {
    array(json, "statuses")?
        .iter()
        .map(|s| {
            let (status, conclusion) = match str_field(s, "state")?.as_str() {
                "pending" => ("pending", None),
                "success" => ("completed", Some("success")),
                // `failure` and `error`
                _ => ("completed", Some("failure")),
            };
            Ok(CheckInfo {
                name: str_field(s, "context")?,
                app: "commit status".into(),
                status: status.into(),
                conclusion: conclusion.map(str::to_string),
                title: s["description"].as_str().map(str::to_string),
            })
        })
        .collect()
}

pub fn parse_jobs(json: &Value) -> CiResult<Vec<JobInfo>> {
    array(json, "jobs")?
        .iter()
        .map(|j| {
            let steps = j["steps"].as_array().cloned().unwrap_or_default();
            let mut failed: Vec<(u64, String)> = steps
                .iter()
                .filter(|s| s["conclusion"].as_str() == Some("failure"))
                .map(|s| {
                    (
                        s["number"].as_u64().unwrap_or(0),
                        s["name"].as_str().unwrap_or("step").to_string(),
                    )
                })
                .collect();
            failed.sort_by_key(|(n, _)| *n);
            Ok(JobInfo {
                id: u64_field(j, "id")?,
                run_id: u64_field(j, "run_id")?,
                name: str_field(j, "name")?,
                conclusion: j["conclusion"].as_str().map(str::to_string),
                runner_name: j["runner_name"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                failed_steps: failed.into_iter().map(|(_, n)| n).collect(),
                has_steps: !steps.is_empty(),
            })
        })
        .collect()
}

/// Whether a PR head JSON is still open: (open, head sha).
pub fn parse_pull(json: &Value) -> CiResult<(bool, String)> {
    let open = json["state"].as_str() == Some("open") && !json["merged"].as_bool().unwrap_or(false);
    Ok((open, str_field(&json["head"], "sha")?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(id: u64, sha: &str, status: &str, conclusion: Option<&str>) -> RunInfo {
        RunInfo {
            id,
            name: "CI".into(),
            head_sha: sha.into(),
            event: "pull_request".into(),
            status: status.into(),
            conclusion: conclusion.map(str::to_string),
            attempt: 1,
        }
    }

    #[test]
    fn verdicts() {
        let ok = run(1, "a", "completed", Some("success"));
        let bad = run(2, "a", "completed", Some("failure"));
        let going = run(3, "a", "in_progress", None);
        let cancelled = run(4, "a", "completed", Some("cancelled"));
        let old_bad = run(5, "old", "completed", Some("failure"));
        assert_eq!(evaluate("a", &[], &[]), Verdict::NoCi);
        assert_eq!(
            evaluate("a", std::slice::from_ref(&ok), &[]),
            Verdict::Passed
        );
        assert!(
            matches!(evaluate("a", &[ok.clone(), bad.clone(), going.clone()], &[]), Verdict::Failed { runs, .. } if runs.len() == 1)
        );
        assert_eq!(evaluate("a", &[ok.clone(), going], &[]), Verdict::Pending);
        assert_eq!(
            evaluate("a", &[ok.clone(), cancelled], &[]),
            Verdict::Cancelled
        );
        // A failure on a superseded commit does not count.
        assert_eq!(evaluate("a", &[ok.clone(), old_bad], &[]), Verdict::Passed);
        assert!(matches!(
            evaluate("a", &[run(6, "a", "completed", Some("timed_out"))], &[]),
            Verdict::Infrastructure(_)
        ));
        assert_eq!(
            evaluate("a", &[run(7, "a", "waiting", None)], &[]),
            Verdict::ActionRequired
        );
    }
}
