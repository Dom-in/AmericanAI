//! Reading a project's tasks, milestones, dependencies and history.

use super::*;

pub(super) struct TaskRow {
    pub(super) progress: ProgressTask,
    pub(super) title: String,
    pub(super) assigned: bool,
    pub(super) priority: String,
    pub(super) created_at: DateTime<Utc>,
    pub(super) completed_at: Option<DateTime<Utc>>,
    pub(super) status_changed_at: Option<DateTime<Utc>>,
    pub(super) status_reason: Option<String>,
    pub(super) budget_usd: Option<f64>,
    pub(super) milestone_id: Option<String>,
}

pub(super) struct ProjectRow {
    pub(super) id: String,
    pub(super) company_id: String,
    pub(super) name: String,
    pub(super) status: String,
    pub(super) created_at: DateTime<Utc>,
}

pub(super) async fn load_project(
    pool: &SqlitePool,
    project: ProjectId,
) -> AnalyticsResult<ProjectRow> {
    let mut sql =
        Sql::new("SELECT id, company_id, name, status, created_at FROM projects WHERE id = ?");
    sql.bind(project.to_string());
    let rows = sql.fetch_all(pool).await?;
    let r = rows.first().ok_or_else(|| AnalyticsError::NotFound {
        entity: "project",
        id: project.to_string(),
    })?;
    Ok(ProjectRow {
        id: get_string(r, "id")?,
        company_id: get_string(r, "company_id")?,
        name: get_string(r, "name")?,
        status: get_string(r, "status")?,
        created_at: get_ts(r, "created_at", "projects")?,
    })
}

pub(super) async fn load_tasks(
    pool: &SqlitePool,
    project_id: &str,
) -> AnalyticsResult<Vec<TaskRow>> {
    let mut sql = Sql::new(
        "SELECT t.id, t.parent_id, t.status, t.title, t.assignee_id, t.priority, t.deadline,
                t.created_at, t.completed_at, t.status_changed_at, t.milestone_id,
                CAST(CASE WHEN json_valid(t.spec) THEN json_extract(t.spec, '$.estimated_effort') END AS REAL) AS effort,
                CAST(CASE WHEN json_valid(t.spec) THEN json_extract(t.spec, '$.budget_usd') END AS REAL) AS budget,
                CASE WHEN json_valid(t.status_reason) THEN json_extract(t.status_reason, '$.message') END AS reason
         FROM tasks t WHERE t.project_id = ?",
    );
    sql.bind(project_id);
    let rows = sql.fetch_all(pool).await?;
    rows.iter()
        .map(|r| {
            Ok(TaskRow {
                progress: ProgressTask {
                    id: get_string(r, "id")?,
                    parent: get_opt_string(r, "parent_id")?,
                    status: get_string(r, "status")?,
                    effort: get_opt_f64(r, "effort")?,
                    deadline: get_opt_ts(r, "deadline", "tasks")?,
                },
                title: get_string(r, "title")?,
                assigned: get_opt_string(r, "assignee_id")?.is_some(),
                priority: get_string(r, "priority")?,
                created_at: get_ts(r, "created_at", "tasks")?,
                completed_at: get_opt_ts(r, "completed_at", "tasks")?,
                status_changed_at: get_opt_ts(r, "status_changed_at", "tasks")?,
                status_reason: get_opt_string(r, "reason")?,
                budget_usd: get_opt_f64(r, "budget")?,
                milestone_id: get_opt_string(r, "milestone_id")?,
            })
        })
        .collect()
}

/// Known model cost per task of the project (tasks with at least one costed request).
pub(super) async fn task_costs(
    pool: &SqlitePool,
    project_id: &str,
) -> AnalyticsResult<HashMap<String, Option<f64>>> {
    let mut sql = Sql::new(
        "SELECT u.task_id, TOTAL(u.cost_usd) AS cost, SUM(u.cost_usd IS NOT NULL) AS known
         FROM model_usage u JOIN tasks t ON t.id = u.task_id
         WHERE t.project_id = ? GROUP BY u.task_id",
    );
    sql.bind(project_id);
    let rows = sql.fetch_all(pool).await?;
    rows.iter()
        .map(|r| {
            let known = get_u64(r, "known")?;
            let cost = get_opt_f64(r, "cost")?.filter(|_| known > 0);
            Ok((get_string(r, "task_id")?, cost))
        })
        .collect()
}

pub(super) async fn load_dependencies(
    pool: &SqlitePool,
    project_id: &str,
) -> AnalyticsResult<Vec<RiskDependency>> {
    let mut sql = Sql::new(
        "SELECT d.task_id, d.depends_on_id, dep.title AS dep_title, dep.status AS dep_status
         FROM task_dependencies d
         JOIN tasks t ON t.id = d.task_id
         JOIN tasks dep ON dep.id = d.depends_on_id
         LEFT JOIN task_dependency_overrides o
                ON o.task_id = d.task_id AND o.depends_on_id = d.depends_on_id
         WHERE t.project_id = ? AND o.task_id IS NULL",
    );
    sql.bind(project_id);
    let rows = sql.fetch_all(pool).await?;
    rows.iter()
        .map(|r| {
            Ok(RiskDependency {
                task_id: get_string(r, "task_id")?,
                depends_on_id: get_string(r, "depends_on_id")?,
                depends_on_title: get_string(r, "dep_title")?,
                depends_on_status: get_string(r, "dep_status")?,
            })
        })
        .collect()
}

pub(super) struct MilestoneRow {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) phase: Option<String>,
    pub(super) due_date: Option<DateTime<Utc>>,
    pub(super) reached_at: Option<DateTime<Utc>>,
    pub(super) first_reached_at: Option<DateTime<Utc>>,
}

pub(super) async fn load_milestones(
    pool: &SqlitePool,
    project_id: &str,
) -> AnalyticsResult<Vec<MilestoneRow>> {
    let mut sql = Sql::new(
        "SELECT id, name, phase, due_date, reached_at, first_reached_at
         FROM task_milestones WHERE project_id = ? ORDER BY sort_order, created_at, id",
    );
    sql.bind(project_id);
    let rows = sql.fetch_all(pool).await?;
    rows.iter()
        .map(|r| {
            Ok(MilestoneRow {
                id: get_string(r, "id")?,
                name: get_string(r, "name")?,
                phase: get_opt_string(r, "phase")?,
                due_date: get_opt_ts(r, "due_date", "task_milestones")?,
                reached_at: get_opt_ts(r, "reached_at", "task_milestones")?,
                first_reached_at: get_opt_ts(r, "first_reached_at", "task_milestones")?,
            })
        })
        .collect()
}

/// Latest recorded status change of any task of the project, and the time
/// each cancelled task was cancelled.
pub(super) async fn history_facts(
    pool: &SqlitePool,
    project_id: &str,
) -> AnalyticsResult<(Option<DateTime<Utc>>, HashMap<String, DateTime<Utc>>)> {
    let mut sql = Sql::new(
        "SELECT h.task_id, h.to_status, h.at FROM task_status_history h
         JOIN tasks t ON t.id = h.task_id WHERE t.project_id = ? ORDER BY h.seq",
    );
    sql.bind(project_id);
    let rows = sql.fetch_all(pool).await?;
    let mut last: Option<DateTime<Utc>> = None;
    let mut cancelled: HashMap<String, DateTime<Utc>> = HashMap::new();
    for r in &rows {
        let at = get_ts(r, "at", "task_status_history")?;
        last = Some(last.map_or(at, |l| l.max(at)));
        if get_string(r, "to_status")? == "cancelled" {
            cancelled.insert(get_string(r, "task_id")?, at);
        }
    }
    Ok((last, cancelled))
}
