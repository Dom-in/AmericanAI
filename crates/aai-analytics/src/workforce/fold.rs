//! Folding tasks, runs, tools, handovers and events into per-group accumulators.

use super::*;

/// Tasks and their status history. Returns the tasks completed in the range
/// with the group each belongs to.
pub(super) async fn fold_tasks(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    now: DateTime<Utc>,
    grouper: &Grouper<'_>,
    acc: &mut AccMap,
) -> AnalyticsResult<HashMap<String, Option<String>>> {
    let tasks = load_tasks(pool, filter, range.end).await?;
    let completed_in_range: Vec<&str> = tasks
        .iter()
        .filter(|t| t.completed_at.is_some_and(|d| range.contains(d)))
        .map(|t| t.id.as_str())
        .collect();
    let history = load_history(pool, filter, range, &completed_in_range).await?;
    let mut completed_ids: HashMap<String, Option<String>> = HashMap::new();
    for t in &tasks {
        let key = grouper.for_task(t);
        let a = acc.entry(key.clone()).or_default();
        a.tasks_seen += 1;
        add_workload(&mut a.workload, t, now);
        match t.status.as_str() {
            "reviewing" | "testing" => a.in_review_now += 1,
            "failed" => a.failed_now += 1,
            _ => {}
        }
        let rows = history.get(&t.id).map_or(&[][..], Vec::as_slice);
        let facts: TaskHistoryFacts = fold_history(rows, range, now);
        a.history_rows += t.history_rows;
        a.failures += facts.failures_in_range;
        a.reworks += facts.reworks_in_range;
        a.blocks += facts.blocks_in_range;
        a.blocked_seconds += facts.blocked_seconds;
        if let Some(done) = t.completed_at.filter(|d| range.contains(*d)) {
            a.completed += 1;
            a.lead.push(seconds_between(t.created_at, done).max(0.0));
            if let Some(started) = t.started_at {
                a.cycle.push(seconds_between(started, done).max(0.0));
            }
            if !facts.complete {
                a.completed_incomplete_history += 1;
            }
            if let Some(first_time) = facts.accepted_first_time() {
                a.reviewed += 1;
                a.first_time += u64::from(first_time);
            }
            completed_ids.insert(t.id.clone(), key);
        }
    }
    Ok(completed_ids)
}

/// Model cost of the tasks completed in the range.
pub(super) async fn fold_task_costs(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    completed: &HashMap<String, Option<String>>,
    acc: &mut AccMap,
) -> AnalyticsResult<()> {
    let mut sql = Sql::new(
        "SELECT u.task_id, TOTAL(u.cost_usd) AS cost, SUM(u.cost_usd IS NOT NULL) AS known,
                SUM(u.success = 1 AND u.cost_usd IS NULL) AS missing
         FROM model_usage u JOIN tasks t ON t.id = u.task_id",
    );
    sql.push_bind("WHERE t.completed_at >= ?", range.start_text());
    sql.push_bind("AND t.completed_at < ?", range.end_text());
    if let Some(c) = filter.company {
        sql.push_bind("AND t.company_id = ?", c.to_string());
    }
    sql.push("GROUP BY u.task_id");
    for r in &sql.fetch_all(pool).await? {
        let task = get_string(r, "task_id")?;
        let Some(key) = completed.get(&task) else {
            continue;
        };
        let a = acc.entry(key.clone()).or_default();
        let known = get_u64(r, "known")?;
        let missing = get_u64(r, "missing")?;
        a.cost_tasks_with_usage += 1;
        a.cost_known_requests += known;
        a.cost_sum += get_opt_f64(r, "cost")?.unwrap_or(0.0);
        if missing > 0 {
            a.cost_any_missing = true;
        } else if known > 0 {
            a.cost_tasks_full += 1;
        }
    }
    Ok(())
}

/// Agent runs overlapping the range and the time they spent in each status.
pub(super) async fn fold_runs(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    now: DateTime<Utc>,
    grouper: &Grouper<'_>,
    acc: &mut AccMap,
) -> AnalyticsResult<()> {
    let mut sql = Sql::new(
        "SELECT r.id, r.employee_id, r.status, r.created_at, r.finished_at,
                CASE WHEN json_valid(r.state) THEN json_extract(r.state, '$.steps') END AS steps,
                CASE WHEN json_valid(r.state) THEN json_extract(r.state, '$.model_switches') END AS switches
         FROM agent_runs r",
    );
    sql.push_bind("WHERE r.created_at < ?", range.end_text());
    sql.push_bind(
        "AND (r.finished_at IS NULL OR r.finished_at >= ?)",
        range.start_text(),
    );
    if let Some(c) = filter.company {
        sql.push_bind("AND r.company_id = ?", c.to_string());
    }
    if let Some(e) = filter.employee {
        sql.push_bind("AND r.employee_id = ?", e.to_string());
    }
    let mut run_ends: HashMap<String, RunEnd> = HashMap::new();
    let mut earliest_run: Option<DateTime<Utc>> = None;
    for r in &sql.fetch_all(pool).await? {
        let employee = get_string(r, "employee_id")?;
        let created = get_ts(r, "created_at", "agent_runs")?;
        let finished = get_opt_ts(r, "finished_at", "agent_runs")?;
        let Some(key) = grouper.for_employee(Some(&employee)) else {
            continue;
        };
        run_ends.insert(
            get_string(r, "id")?,
            RunEnd {
                finished_at: finished,
            },
        );
        earliest_run = Some(earliest_run.map_or(created, |e| e.min(created)));
        let a = acc.entry(key).or_default();
        a.agent_records += 1;
        if range.contains(created) {
            a.agent.runs_started += 1;
            a.agent.steps += get_u64(r, "steps")?;
            a.agent.model_switches += get_u64(r, "switches")?;
        }
        if finished.is_some_and(|f| range.contains(f)) {
            match get_string(r, "status")?.as_str() {
                "completed" => a.agent.runs_completed += 1,
                "failed" => a.agent.runs_failed += 1,
                _ => {}
            }
        }
    }
    let Some(from) = earliest_run else {
        return Ok(());
    };
    let evs = events::fetch(
        pool,
        &["agent_status_changed"],
        Window::Between(from, range.end),
    )
    .await?;
    let status_events: Vec<StatusEvent> = evs
        .iter()
        .filter_map(|e| {
            let run = e.text("/run_id")?;
            run_ends.contains_key(run).then(|| StatusEvent {
                run_id: run.to_string(),
                employee_id: e.text("/employee_id").unwrap_or_default().to_string(),
                at: e.at,
                status: e.text("/status").unwrap_or("unknown").to_string(),
            })
        })
        .collect();
    for e in &status_events {
        if let Some(key) = grouper.for_employee(Some(&e.employee_id)) {
            acc.entry(key).or_default().status_events += 1;
        }
    }
    for (employee, by_status) in agent::status_seconds(&status_events, &run_ends, range, now) {
        if let Some(key) = grouper.for_employee(Some(&employee)) {
            let a = acc.entry(key).or_default();
            for (status, secs) in by_status {
                *a.status_seconds.entry(status).or_default() += secs;
            }
        }
    }
    Ok(())
}

/// Tool invocations (`tool_audit`) and runtime execution records (`tool_executions`).
pub(super) async fn fold_tools(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    grouper: &Grouper<'_>,
    acc: &mut AccMap,
) -> AnalyticsResult<()> {
    let mut sql = Sql::new(
        "SELECT a.employee_id, a.outcome, COUNT(*) AS n, TOTAL(a.duration_ms) AS ms FROM tool_audit a",
    );
    sql.push_bind("WHERE a.at >= ?", range.start_text());
    sql.push_bind("AND a.at < ?", range.end_text());
    if let Some(e) = filter.employee {
        sql.push_bind("AND a.employee_id = ?", e.to_string());
    }
    sql.push("GROUP BY a.employee_id, a.outcome");
    for r in &sql.fetch_all(pool).await? {
        let employee = get_string(r, "employee_id")?;
        if let Some(key) = grouper.for_employee(Some(&employee)) {
            let a = acc.entry(key).or_default();
            let n = get_u64(r, "n")?;
            a.agent_records += n;
            *a.agent
                .tool_calls_by_outcome
                .entry(get_string(r, "outcome")?)
                .or_default() += n;
            a.agent.tool_duration_ms += get_opt_f64(r, "ms")?.unwrap_or(0.0).max(0.0) as u64;
        }
    }
    let mut sql = Sql::new(
        "SELECT r.employee_id, x.status, COUNT(*) AS n
         FROM tool_executions x JOIN agent_runs r ON r.id = x.run_id",
    );
    sql.push_bind("WHERE x.started_at >= ?", range.start_text());
    sql.push_bind("AND x.started_at < ?", range.end_text());
    if let Some(e) = filter.employee {
        sql.push_bind("AND r.employee_id = ?", e.to_string());
    }
    sql.push("GROUP BY r.employee_id, x.status");
    for r in &sql.fetch_all(pool).await? {
        let employee = get_string(r, "employee_id")?;
        if let Some(key) = grouper.for_employee(Some(&employee)) {
            let a = acc.entry(key).or_default();
            let n = get_u64(r, "n")?;
            a.agent_records += n;
            *a.agent
                .tool_executions_by_status
                .entry(get_string(r, "status")?)
                .or_default() += n;
        }
    }
    Ok(())
}

pub(super) async fn fold_handovers(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    grouper: &Grouper<'_>,
    acc: &mut AccMap,
) -> AnalyticsResult<()> {
    let mut sql = Sql::new(
        "SELECT h.employee_id,
                CASE WHEN json_valid(h.report) THEN json_extract(h.report, '$.reason.type') END AS reason,
                COUNT(*) AS n
         FROM handovers h",
    );
    sql.push_bind("WHERE h.at >= ?", range.start_text());
    sql.push_bind("AND h.at < ?", range.end_text());
    if let Some(e) = filter.employee {
        sql.push_bind("AND h.employee_id = ?", e.to_string());
    }
    sql.push("GROUP BY h.employee_id, reason");
    for r in &sql.fetch_all(pool).await? {
        let employee = get_string(r, "employee_id")?;
        if let Some(key) = grouper.for_employee(Some(&employee)) {
            let a = acc.entry(key).or_default();
            let n = get_u64(r, "n")?;
            a.agent_records += n;
            let reason = get_opt_string(r, "reason")?.unwrap_or_else(|| "unrecorded".to_string());
            *a.agent.handovers_written.entry(reason).or_default() += n;
        }
    }
    Ok(())
}

/// Blockers raised and task reassignments, from the event log.
pub(super) async fn fold_events(
    pool: &SqlitePool,
    range: &TimeRange,
    grouper: &Grouper<'_>,
    acc: &mut AccMap,
) -> AnalyticsResult<()> {
    let evs = events::fetch(
        pool,
        &["agent_blocked", "task_assigned"],
        Window::In(*range),
    )
    .await?;
    for e in &evs {
        if e.kind == "agent_blocked" {
            if let Some(key) = grouper.for_employee(e.text("/employee_id")) {
                acc.entry(key).or_default().blockers_raised += 1;
            }
            continue;
        }
        let Some(previous) = e.text("/previous_assignee_id") else {
            continue;
        };
        let to = e.text("/assignee_id");
        if to == Some(previous) {
            continue;
        }
        if let Some(key) = grouper.for_employee(Some(previous)) {
            let a = acc.entry(key).or_default();
            a.agent.tasks_reassigned_out += 1;
            a.agent_records += 1;
        }
        if let Some(to) = to
            && let Some(key) = grouper.for_employee(Some(to))
        {
            let a = acc.entry(key).or_default();
            a.agent.tasks_reassigned_in += 1;
            a.agent_records += 1;
        }
    }
    Ok(())
}
