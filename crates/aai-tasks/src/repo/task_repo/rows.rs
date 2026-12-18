//! Row mapping and the shared update statement.

use super::*;

pub(super) async fn update_on(conn: &mut SqliteConnection, t: &Task) -> Result<bool, StorageError> {
    let r = sqlx::query(
        "UPDATE tasks SET project_id=?, department_id=?, assignee_id=?, title=?, description=?, priority=?, status=?,
         status_reason=?, spec=?, result=?, deadline=?, updated_at=?, completed_at=?,
         milestone_id=?, category=?, phase=?, custom_status_id=?, responsible_manager_id=?, progress_note=?,
         started_at=?, status_changed_at=?, active_micros=?, rank=?, pause=? WHERE id=?",
    )
    .bind(t.project.map(|x| x.to_string()))
    .bind(t.department.map(|x| x.to_string()))
    .bind(t.assignee.map(|x| x.to_string()))
    .bind(&t.title)
    .bind(&t.description)
    .bind(t.priority.as_str())
    .bind(t.status.as_str())
    .bind(json_opt(t.status_reason.as_ref())?)
    .bind(serde_json::to_string(&t.spec)?)
    .bind(json_opt(t.result.as_ref())?)
    .bind(t.deadline.map(ts))
    .bind(ts(t.updated_at))
    .bind(t.completed_at.map(ts))
    .bind(t.milestone.map(|x| x.to_string()))
    .bind(t.category.as_str())
    .bind(&t.phase)
    .bind(t.custom_status.map(|x| x.to_string()))
    .bind(t.responsible_manager.map(|x| x.to_string()))
    .bind(json_opt(t.progress_note.as_ref())?)
    .bind(t.started_at.map(ts))
    .bind(t.status_changed_at.map(ts))
    .bind(t.active_micros)
    .bind(t.rank)
    .bind(json_opt(t.pause.as_ref())?)
    .bind(t.id.to_string())
    .execute(&mut *conn)
    .await?;
    Ok(r.rows_affected() > 0)
}

pub(super) fn opt_ts(
    r: &sqlx::sqlite::SqliteRow,
    col: &str,
) -> Result<Option<DateTime<Utc>>, StorageError> {
    r.get::<Option<String>, _>(col)
        .map(|s| parse_ts(&s))
        .transpose()
}

pub(super) fn opt_json<T: serde::de::DeserializeOwned>(
    r: &sqlx::sqlite::SqliteRow,
    col: &str,
) -> Result<Option<T>, StorageError> {
    Ok(r.get::<Option<String>, _>(col)
        .map(|s| serde_json::from_str(&s))
        .transpose()?)
}

pub(super) fn from_row(r: &sqlx::sqlite::SqliteRow) -> Result<Task, StorageError> {
    Ok(Task {
        id: parse_id(r.get("id"), "task")?,
        company: parse_id(r.get("company_id"), "company")?,
        project: parse_opt_id(r.get("project_id"), "project")?,
        parent: parse_opt_id(r.get("parent_id"), "task")?,
        department: parse_opt_id(r.get("department_id"), "department")?,
        assignee: parse_opt_id(r.get("assignee_id"), "employee")?,
        title: r.get("title"),
        description: r.get("description"),
        priority: parse_enum(r.get("priority"))?,
        status: parse_enum(r.get("status"))?,
        status_reason: opt_json(r, "status_reason")?,
        spec: serde_json::from_str(r.get("spec"))?,
        result: opt_json(r, "result")?,
        deadline: opt_ts(r, "deadline")?,
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
        completed_at: opt_ts(r, "completed_at")?,
        milestone: parse_opt_id(r.get("milestone_id"), "milestone")?,
        category: parse_enum(r.get("category"))?,
        phase: r.get("phase"),
        custom_status: parse_opt_id(r.get("custom_status_id"), "custom status")?,
        responsible_manager: parse_opt_id(r.get("responsible_manager_id"), "employee")?,
        progress_note: opt_json(r, "progress_note")?,
        started_at: opt_ts(r, "started_at")?,
        status_changed_at: opt_ts(r, "status_changed_at")?,
        active_micros: r.get("active_micros"),
        rank: r.get("rank"),
        pause: opt_json(r, "pause")?,
    })
}
