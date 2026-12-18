//! Health of the workforce from recorded activity: the same failure
//! happening again and again, runs that stopped making progress, and
//! approvals nobody decided. Only ids and normalised signatures are shown;
//! no transcript or tool output is read.

use super::{Ctx, age, short};
use crate::error::{CheckError, CheckResult, parse_time};
use crate::finding::{Finding, Fix, Severity, Subject};
use crate::signature::failure_signature;
use crate::{ids, sql};
use aai_runtime::AgentStatus;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) async fn run(cx: &Ctx<'_>) -> CheckResult<Vec<Finding>> {
    let mut out = Vec::new();
    failed_runs(cx, &mut out).await?;
    model_failures(cx, &mut out).await?;
    tool_failures(cx, &mut out).await?;
    stalled_runs(cx, &mut out).await?;
    waiting_approvals(cx, &mut out).await?;
    Ok(out)
}

fn status_text(s: AgentStatus) -> CheckResult<String> {
    match serde_json::to_value(s) {
        Ok(serde_json::Value::String(v)) => Ok(v),
        _ => Err(CheckError::Corrupt(format!(
            "run status {s:?} has no text form"
        ))),
    }
}

fn window_text(hours: u32) -> String {
    age(chrono::Duration::hours(i64::from(hours)))
}

async fn failed_runs(cx: &Ctx<'_>, out: &mut Vec<Finding>) -> CheckResult<()> {
    let hours = cx.config.failure_window_hours;
    let rows: Vec<(String, String, String)> = sqlx::query_as(sql::FAILED_RUNS)
        .bind(status_text(AgentStatus::Failed)?)
        .bind(cx.since(chrono::Duration::hours(i64::from(hours))))
        .fetch_all(cx.pool)
        .await?;
    // signature -> (run ids, employees)
    let mut groups: BTreeMap<String, (Vec<String>, BTreeSet<String>)> = BTreeMap::new();
    for (run, employee, reason) in rows {
        let sig = failure_signature(&reason);
        let sig = if sig.is_empty() {
            "no reason recorded".to_string()
        } else {
            sig
        };
        let g = groups.entry(sig).or_default();
        g.0.push(run);
        g.1.insert(employee);
    }
    for (sig, (runs, employees)) in groups {
        if runs.len() < cx.config.repeat_threshold as usize {
            continue;
        }
        let mut f = Finding::new(
            ids::RUNS_FAILING_ALIKE,
            Severity::Warn,
            format!("{} runs failed the same way", runs.len()),
        )
        .explain(format!(
            "In the last {}, several runs ended with the same failure. That usually points to \
             one cause (an account, a tool, a setting) rather than bad luck. Open one of them to \
             see what went wrong.",
            window_text(hours)
        ))
        .about(Subject::new("failure", sig.clone(), Some(sig)))
        .detail(format!("{} employee(s) affected", employees.len()))
        .detail(format!(
            "runs: {}",
            runs.iter().take(5).cloned().collect::<Vec<_>>().join(", ")
        ));
        if let Some(first) = runs.first() {
            f = f.fix(Fix::open("Open the latest run", format!("/agents/{first}")));
        }
        out.push(f);
    }
    Ok(())
}

async fn model_failures(cx: &Ctx<'_>, out: &mut Vec<Finding>) -> CheckResult<()> {
    let hours = cx.config.failure_window_hours;
    type Row = (String, String, String, String, i64, String);
    let rows: Vec<Row> = sqlx::query_as(sql::MODEL_FAILURE_GROUPS)
        .bind(cx.since(chrono::Duration::hours(i64::from(hours))))
        .bind(i64::from(cx.config.repeat_threshold))
        .fetch_all(cx.pool)
        .await?;
    for (account_id, account, model, kind, count, last) in rows {
        out.push(
            Finding::new(
                ids::MODEL_CALLS_FAILING,
                Severity::Warn,
                format!("{model} on {account} failed {count} times"),
            )
            .explain(format!(
                "Calls to this model through this account kept failing in the last {} with the \
                 same kind of error ({kind}). Check the account's key, balance or limits.",
                window_text(hours)
            ))
            .about(Subject::new("account", account_id, Some(account)))
            .detail(format!("latest at {last}"))
            .fix(Fix::open("Open accounts", "/accounts")),
        );
    }
    Ok(())
}

async fn tool_failures(cx: &Ctx<'_>, out: &mut Vec<Finding>) -> CheckResult<()> {
    let hours = cx.config.failure_window_hours;
    type Row = (String, String, String, i64, i64, String);
    let rows: Vec<Row> = sqlx::query_as(sql::TOOL_FAILURE_GROUPS)
        .bind(cx.since(chrono::Duration::hours(i64::from(hours))))
        .bind(i64::from(cx.config.repeat_threshold))
        .fetch_all(cx.pool)
        .await?;
    for (tool, outcome, code, count, runs, last) in rows {
        let how = if outcome == "timeout" {
            "timed out".to_string()
        } else if code.is_empty() {
            "failed".to_string()
        } else {
            format!("failed with {code}")
        };
        out.push(
            Finding::new(
                ids::TOOL_CALLS_FAILING,
                Severity::Warn,
                format!("The tool {tool} {how} {count} times"),
            )
            .explain(format!(
                "In the last {}, this tool kept failing the same way across {runs} run(s). \
                 Employees waste time and money retrying it. The Activity screen shows the calls.",
                window_text(hours)
            ))
            .about(Subject::new("tool", tool.clone(), Some(tool)))
            .detail(format!("latest at {last}"))
            .fix(Fix::open("Open activity", "/activity")),
        );
    }
    Ok(())
}

async fn stalled_runs(cx: &Ctx<'_>, out: &mut Vec<Finding>) -> CheckResult<()> {
    let limit = chrono::Duration::minutes(i64::from(cx.config.stall_after_minutes));
    let rows: Vec<(String, String, String, String, String)> = sqlx::query_as(sql::UNFINISHED_RUNS)
        .fetch_all(cx.pool)
        .await?;
    for (id, employee, status, objective, updated) in rows {
        let parsed: AgentStatus = serde_json::from_value(serde_json::Value::String(status.clone()))
            .map_err(|_| CheckError::Corrupt(format!("run {id}: unknown status {status:?}")))?;
        // Waiting statuses are not stalls: they wait for a person or a model.
        if !parsed.is_active() {
            continue;
        }
        let idle = cx.now - parse_time("run", &id, &updated)?;
        if idle <= limit {
            continue;
        }
        out.push(
            Finding::new(
                ids::RUN_STALLED,
                Severity::Warn,
                format!("A run has made no progress for {}", age(idle)),
            )
            .explain(
                "This run says it is working, but nothing has been recorded for a long time. The \
                 app may have been closed mid-step or a tool may be hanging. Open the run to \
                 resume or stop it.",
            )
            .about(Subject::new("run", id.clone(), Some(short(&objective, 80))))
            .detail(format!(
                "status {status}; employee {employee}; last update {updated}"
            ))
            .fix(Fix::open("Open the run", format!("/agents/{id}"))),
        );
    }
    Ok(())
}

async fn waiting_approvals(cx: &Ctx<'_>, out: &mut Vec<Finding>) -> CheckResult<()> {
    let hours = cx.config.approval_wait_hours;
    let (count, oldest): (i64, Option<String>) = sqlx::query_as(sql::OLD_PENDING_APPROVALS)
        .bind(cx.since(chrono::Duration::hours(i64::from(hours))))
        .fetch_one(cx.pool)
        .await?;
    if count == 0 {
        return Ok(());
    }
    let mut f = Finding::new(
        ids::APPROVALS_WAITING,
        Severity::Info,
        format!(
            "{count} action(s) have waited over {} for your decision",
            window_text(hours)
        ),
    )
    .explain("The employees that asked are stopped until you allow or deny these actions.")
    .fix(Fix::open("Open reviews", "/reviews"));
    if let Some(at) = oldest {
        f = f.detail(format!("oldest requested at {at}"));
    }
    out.push(f);
    Ok(())
}
