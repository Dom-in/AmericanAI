//! Value conversions, row decoding and the shared run/step writes.

use super::*;

pub(super) fn enum_str<T: Serialize>(v: &T) -> AutomationResult<String> {
    match serde_json::to_value(v)? {
        serde_json::Value::String(s) => Ok(s),
        other => Err(AutomationError::Corrupt(format!(
            "expected a string-valued enum, got {other}"
        ))),
    }
}

pub(super) fn enum_parse<T: DeserializeOwned>(s: String) -> AutomationResult<T> {
    Ok(serde_json::from_value(serde_json::Value::String(s))?)
}

pub(super) fn opt_ts(t: Option<DateTime<Utc>>) -> Option<String> {
    t.map(ts)
}

pub(super) fn parse_opt_ts(s: Option<String>) -> AutomationResult<Option<DateTime<Utc>>> {
    Ok(s.as_deref().map(parse_ts).transpose()?)
}

pub(super) fn opt_json<T: Serialize>(v: &Option<T>) -> AutomationResult<Option<String>> {
    Ok(v.as_ref().map(serde_json::to_string).transpose()?)
}

pub(super) fn parse_opt_json<T: DeserializeOwned>(
    s: Option<String>,
) -> AutomationResult<Option<T>> {
    Ok(s.as_deref().map(serde_json::from_str).transpose()?)
}

pub(super) fn count(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

pub(super) fn small(n: i64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

pub(super) fn workflow_from_row(r: &SqliteRow) -> AutomationResult<Workflow> {
    let mut wf: Workflow = serde_json::from_str(r.get("definition"))?;
    // The columns are authoritative for what changes without a new version.
    wf.spec.enabled = r.get("enabled");
    wf.updated_at = parse_ts(r.get("updated_at"))?;
    Ok(wf)
}

pub(super) fn run_from_row(r: &SqliteRow) -> AutomationResult<WorkflowRun> {
    let id: String = r.get("id");
    let workflow_id: String = r.get("workflow_id");
    let company: Option<String> = r.get("company_id");
    Ok(WorkflowRun {
        id: id
            .parse()
            .map_err(|_| AutomationError::Corrupt(format!("run id {id}")))?,
        workflow_id: workflow_id
            .parse()
            .map_err(|_| AutomationError::Corrupt(format!("workflow id {workflow_id}")))?,
        workflow_version: small(r.get("workflow_version")),
        company: company
            .map(|c| {
                c.parse::<CompanyId>()
                    .map_err(|_| AutomationError::Corrupt(format!("company id {c}")))
            })
            .transpose()?,
        trigger: serde_json::from_str(r.get("trigger"))?,
        status: enum_parse(r.get("status"))?,
        current_step: r.get("current_step"),
        wake_at: parse_opt_ts(r.get("wake_at"))?,
        error: r.get("error"),
        failed_step: r.get("failed_step"),
        steps_started: small(r.get("steps_started")),
        attempts: small(r.get("attempts")),
        created_at: parse_ts(r.get("created_at"))?,
        started_at: parse_opt_ts(r.get("started_at"))?,
        finished_at: parse_opt_ts(r.get("finished_at"))?,
    })
}

pub(super) fn step_from_row(r: &SqliteRow) -> AutomationResult<StepRun> {
    let run_id: String = r.get("run_id");
    Ok(StepRun {
        run_id: run_id
            .parse()
            .map_err(|_| AutomationError::Corrupt(format!("run id {run_id}")))?,
        step_id: r.get("step_id"),
        seq: small(r.get("seq")),
        status: enum_parse(r.get("status"))?,
        attempts: small(r.get("attempts")),
        interruptions: small(r.get("interruptions")),
        input: parse_opt_json(r.get("input"))?,
        output: parse_opt_json(r.get("output"))?,
        error: r.get("error"),
        approval: parse_opt_json(r.get("approval"))?,
        wake_at: parse_opt_ts(r.get("wake_at"))?,
        started_at: parse_ts(r.get("started_at"))?,
        finished_at: parse_opt_ts(r.get("finished_at"))?,
    })
}

pub(super) fn webhook_token(wf: &Workflow) -> Option<&str> {
    match &wf.spec.trigger {
        crate::model::Trigger::Webhook { token, .. } => Some(token.as_str()),
        _ => None,
    }
}

pub(super) async fn insert_version(
    conn: &mut SqliteConnection,
    wf: &Workflow,
    definition: &str,
) -> AutomationResult<()> {
    sqlx::query("INSERT INTO automation_workflow_versions (workflow_id, version, definition, created_at) VALUES (?,?,?,?)")
        .bind(wf.id.to_string())
        .bind(i64::from(wf.version))
        .bind(definition)
        .bind(ts(wf.updated_at))
        .execute(conn)
        .await?;
    Ok(())
}

pub(super) async fn update_run(
    conn: &mut SqliteConnection,
    run: &WorkflowRun,
) -> AutomationResult<bool> {
    let r = sqlx::query(AssertSqlSafe(format!(
        "UPDATE automation_runs SET status=?, current_step=?, wake_at=?, error=?, failed_step=?, steps_started=?, attempts=?, started_at=?, finished_at=?
         WHERE id=? AND status NOT IN {TERMINAL}"
    )))
    .bind(run.status.as_str())
    .bind(&run.current_step)
    .bind(opt_ts(run.wake_at))
    .bind(&run.error)
    .bind(&run.failed_step)
    .bind(i64::from(run.steps_started))
    .bind(i64::from(run.attempts))
    .bind(opt_ts(run.started_at))
    .bind(opt_ts(run.finished_at))
    .bind(run.id.to_string())
    .execute(conn)
    .await?;
    Ok(r.rows_affected() > 0)
}

pub(super) async fn upsert_step(
    conn: &mut SqliteConnection,
    step: &StepRun,
) -> AutomationResult<()> {
    sqlx::query(AssertSqlSafe(format!(
        "INSERT INTO automation_step_runs ({STEP_COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)
         ON CONFLICT(run_id, step_id) DO UPDATE SET status=excluded.status, attempts=excluded.attempts, interruptions=excluded.interruptions,
             input=excluded.input, output=excluded.output, error=excluded.error, approval=excluded.approval, wake_at=excluded.wake_at,
             started_at=excluded.started_at, finished_at=excluded.finished_at"
    )))
    .bind(step.run_id.to_string())
    .bind(&step.step_id)
    .bind(i64::from(step.seq))
    .bind(enum_str(&step.status)?)
    .bind(i64::from(step.attempts))
    .bind(i64::from(step.interruptions))
    .bind(opt_json(&step.input)?)
    .bind(opt_json(&step.output)?)
    .bind(&step.error)
    .bind(opt_json(&step.approval)?)
    .bind(opt_ts(step.wake_at))
    .bind(ts(step.started_at))
    .bind(opt_ts(step.finished_at))
    .execute(conn)
    .await?;
    Ok(())
}
