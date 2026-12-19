//! Loading task facts and status history from storage.

use super::*;

pub(super) struct TaskFact {
    pub(super) id: String,
    pub(super) assignee: Option<String>,
    pub(super) department: Option<String>,
    pub(super) status: String,
    pub(super) created_at: DateTime<Utc>,
    pub(super) started_at: Option<DateTime<Utc>>,
    pub(super) completed_at: Option<DateTime<Utc>>,
    pub(super) deadline: Option<DateTime<Utc>>,
    /// Estimated effort; only read for unfinished tasks (the only ones whose
    /// effort counts), so finished tasks skip the JSON parse.
    pub(super) effort: Option<f64>,
    /// Status-history rows recorded for the task before the range end.
    pub(super) history_rows: u64,
}

pub(super) async fn load_tasks(
    pool: &SqlitePool,
    filter: &Filter,
    end: DateTime<Utc>,
) -> AnalyticsResult<Vec<TaskFact>> {
    let mut sql = Sql::new(
        "SELECT t.id, t.assignee_id, COALESCE(e.department_id, t.department_id) AS department_id,
                t.status, t.created_at, t.started_at, t.completed_at, t.deadline,
                CASE WHEN t.status NOT IN ('completed', 'cancelled') THEN
                    CAST(CASE WHEN json_valid(t.spec) THEN json_extract(t.spec, '$.estimated_effort') END AS REAL)
                END AS effort,
                (SELECT COUNT(*) FROM task_status_history h WHERE h.task_id = t.id AND h.at < ?) AS history_rows
         FROM tasks t LEFT JOIN employees e ON e.id = t.assignee_id WHERE 1 = 1",
    );
    sql.bind(aai_storage::ts(end));
    if let Some(c) = filter.company {
        sql.push_bind("AND t.company_id = ?", c.to_string());
    }
    if let Some(d) = filter.department {
        sql.push_bind(
            "AND COALESCE(e.department_id, t.department_id) = ?",
            d.to_string(),
        );
    }
    if let Some(p) = filter.project {
        sql.push_bind("AND t.project_id = ?", p.to_string());
    }
    if let Some(e) = filter.employee {
        sql.push_bind("AND t.assignee_id = ?", e.to_string());
    }
    if let Some(k) = &filter.task_kind {
        sql.push_bind(
            "AND CASE WHEN json_valid(t.spec) THEN json_extract(t.spec, '$.kind') END = ?",
            k.clone(),
        );
    }
    let rows = sql.fetch_all(pool).await?;
    rows.iter()
        .map(|r| {
            Ok(TaskFact {
                id: get_string(r, "id")?,
                assignee: get_opt_string(r, "assignee_id")?,
                department: get_opt_string(r, "department_id")?,
                status: get_string(r, "status")?,
                created_at: get_ts(r, "created_at", "tasks")?,
                started_at: get_opt_ts(r, "started_at", "tasks")?,
                completed_at: get_opt_ts(r, "completed_at", "tasks")?,
                deadline: get_opt_ts(r, "deadline", "tasks")?,
                effort: get_opt_f64(r, "effort")?,
                history_rows: get_u64(r, "history_rows")?,
            })
        })
        .collect()
}

/// Status history before the range end, per task, in `seq` order, for the
/// tasks whose facts depend on it (see [`fold_history`]): tasks completed in
/// the range (`completed`, for review and completeness), tasks with a status
/// change inside the range (failures, reworks, blocks), and tasks whose latest
/// change before the end is to `blocked` (blocked time running into the
/// range). For every other task the history contributes nothing but its row
/// count, which [`load_tasks`] counts in SQL, so its rows are not read.
pub(crate) async fn load_history(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    completed: &[&str],
) -> AnalyticsResult<HashMap<String, Vec<Transition>>> {
    let mut sql =
        Sql::new("SELECT h.task_id, h.from_status, h.to_status, h.at FROM task_status_history h");
    sql.push_bind("WHERE h.at < ?", range.end_text());
    sql.push_bind(
        "AND h.task_id IN (SELECT value FROM json_each(?)",
        serde_json::to_string(completed)?,
    );
    sql.push_bind(
        "UNION SELECT hr.task_id FROM task_status_history hr WHERE hr.at >= ?",
        range.start_text(),
    );
    sql.push_bind("AND hr.at < ?", range.end_text());
    if let Some(c) = filter.company {
        sql.push_bind("AND hr.company_id = ?", c.to_string());
    }
    sql.push_bind(
        "UNION SELECT hb.task_id FROM task_status_history hb WHERE hb.to_status = 'blocked' AND hb.at < ?",
        range.end_text(),
    );
    if let Some(c) = filter.company {
        sql.push_bind("AND hb.company_id = ?", c.to_string());
    }
    sql.push_bind(
        "AND NOT EXISTS (SELECT 1 FROM task_status_history hn
                         WHERE hn.task_id = hb.task_id AND hn.seq > hb.seq AND hn.at < ?))",
        range.end_text(),
    );
    sql.push("ORDER BY h.seq");
    let rows = sql.fetch_all(pool).await?;
    let mut out: HashMap<String, Vec<Transition>> = HashMap::new();
    for r in &rows {
        out.entry(get_string(r, "task_id")?)
            .or_default()
            .push(Transition {
                from: get_opt_string(r, "from_status")?,
                to: get_string(r, "to_status")?,
                at: get_ts(r, "at", "task_status_history")?,
            });
    }
    Ok(out)
}

pub(super) fn is_terminal(status: &str) -> bool {
    matches!(status, "completed" | "cancelled")
}

pub(super) fn add_workload(w: &mut Workload, t: &TaskFact, now: DateTime<Utc>) {
    match t.status.as_str() {
        "assigned" => w.assigned += 1,
        "in_progress" => w.in_progress += 1,
        "reviewing" => w.reviewing += 1,
        "testing" => w.testing += 1,
        "waiting" => w.waiting += 1,
        "blocked" => w.blocked += 1,
        "paused" => w.paused += 1,
        "completed" => w.completed += 1,
        "failed" => w.failed += 1,
        _ => {}
    }
    if matches!(
        t.status.as_str(),
        "assigned" | "in_progress" | "reviewing" | "testing"
    ) {
        w.active += 1;
    }
    if !is_terminal(&t.status) {
        if t.deadline.is_some_and(|d| d < now) {
            w.overdue += 1;
        }
        match t.effort {
            Some(e) => w.remaining_effort += e,
            None => w.unestimated_open += 1,
        }
    }
}
