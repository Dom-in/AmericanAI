//! Persistence of saved report definitions, immutable report snapshots and
//! report schedules (tables of migration `0019_analytics.sql`).

use super::{Cadence, Report, ReportDefinition};
use crate::error::{AnalyticsError, AnalyticsResult};
use crate::filter::{Page, Paged};
use crate::sql::{Sql, get_opt_string, get_opt_ts, get_string, get_ts, get_u64};
use aai_core::id::CompanyId;
use aai_storage::ts;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

fn new_id() -> String {
    Uuid::now_v7().to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedDefinition {
    pub id: String,
    pub company_id: Option<String>,
    pub definition: ReportDefinition,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A stored report without its data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotInfo {
    pub id: String,
    pub definition_id: Option<String>,
    pub company_id: Option<String>,
    pub title: String,
    pub range_start: DateTime<Utc>,
    pub range_end: DateTime<Utc>,
    pub generated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredSnapshot {
    pub info: SnapshotInfo,
    /// The report exactly as it was generated.
    pub report: Report,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportSchedule {
    pub id: String,
    pub definition_id: String,
    pub cadence: Cadence,
    pub enabled: bool,
    pub next_run_at: DateTime<Utc>,
    pub last_run_at: Option<DateTime<Utc>>,
    pub last_snapshot_id: Option<String>,
}

fn not_found(entity: &'static str, id: &str) -> AnalyticsError {
    AnalyticsError::NotFound {
        entity,
        id: id.to_string(),
    }
}

fn definition_from(r: &SqliteRow) -> AnalyticsResult<SavedDefinition> {
    Ok(SavedDefinition {
        id: get_string(r, "id")?,
        company_id: get_opt_string(r, "company_id")?,
        definition: serde_json::from_str(&get_string(r, "definition")?)?,
        created_at: get_ts(r, "created_at", "analytics_report_definitions")?,
        updated_at: get_ts(r, "updated_at", "analytics_report_definitions")?,
    })
}

pub(crate) async fn save_definition(
    pool: &SqlitePool,
    definition: &ReportDefinition,
    now: DateTime<Utc>,
) -> AnalyticsResult<SavedDefinition> {
    definition.validate()?;
    let id = new_id();
    sqlx::query(
        "INSERT INTO analytics_report_definitions (id, company_id, name, definition, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(definition.filter.company.map(|c| c.to_string()))
    .bind(&definition.name)
    .bind(serde_json::to_string(definition)?)
    .bind(ts(now))
    .bind(ts(now))
    .execute(pool)
    .await?;
    get_definition(pool, &id).await
}

pub(crate) async fn update_definition(
    pool: &SqlitePool,
    id: &str,
    definition: &ReportDefinition,
    now: DateTime<Utc>,
) -> AnalyticsResult<SavedDefinition> {
    definition.validate()?;
    let done = sqlx::query(
        "UPDATE analytics_report_definitions SET company_id = ?, name = ?, definition = ?, updated_at = ?
         WHERE id = ?",
    )
    .bind(definition.filter.company.map(|c| c.to_string()))
    .bind(&definition.name)
    .bind(serde_json::to_string(definition)?)
    .bind(ts(now))
    .bind(id)
    .execute(pool)
    .await?;
    if done.rows_affected() == 0 {
        return Err(not_found("report definition", id));
    }
    get_definition(pool, id).await
}

pub(crate) async fn get_definition(
    pool: &SqlitePool,
    id: &str,
) -> AnalyticsResult<SavedDefinition> {
    let row = sqlx::query(
        "SELECT id, company_id, definition, created_at, updated_at
         FROM analytics_report_definitions WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| not_found("report definition", id))?;
    definition_from(&row)
}

pub(crate) async fn list_definitions(
    pool: &SqlitePool,
    company: Option<CompanyId>,
) -> AnalyticsResult<Vec<SavedDefinition>> {
    let mut sql = Sql::new(
        "SELECT id, company_id, definition, created_at, updated_at FROM analytics_report_definitions",
    );
    match company {
        Some(c) => sql.push_bind("WHERE company_id = ?", c.to_string()),
        None => sql.push("WHERE company_id IS NULL"),
    };
    sql.push("ORDER BY name, created_at, id");
    sql.fetch_all(pool)
        .await?
        .iter()
        .map(definition_from)
        .collect()
}

pub(crate) async fn delete_definition(pool: &SqlitePool, id: &str) -> AnalyticsResult<bool> {
    let done = sqlx::query("DELETE FROM analytics_report_definitions WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(done.rows_affected() > 0)
}

fn snapshot_info_from(r: &SqliteRow) -> AnalyticsResult<SnapshotInfo> {
    const T: &str = "analytics_report_snapshots";
    Ok(SnapshotInfo {
        id: get_string(r, "id")?,
        definition_id: get_opt_string(r, "definition_id")?,
        company_id: get_opt_string(r, "company_id")?,
        title: get_string(r, "title")?,
        range_start: get_ts(r, "range_start", T)?,
        range_end: get_ts(r, "range_end", T)?,
        generated_at: get_ts(r, "generated_at", T)?,
    })
}

const SNAPSHOT_INFO_COLS: &str =
    "SELECT id, definition_id, company_id, title, range_start, range_end, generated_at";

pub(crate) async fn save_snapshot(
    pool: &SqlitePool,
    report: &Report,
    definition_id: Option<&str>,
    now: DateTime<Utc>,
) -> AnalyticsResult<SnapshotInfo> {
    let id = new_id();
    sqlx::query(
        "INSERT INTO analytics_report_snapshots
           (id, definition_id, company_id, title, range_start, range_end, generated_at, report, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(definition_id)
    .bind(report.definition.filter.company.map(|c| c.to_string()))
    .bind(&report.title)
    .bind(ts(report.range.start))
    .bind(ts(report.range.end))
    .bind(ts(report.generated_at))
    .bind(serde_json::to_string(report)?)
    .bind(ts(now))
    .execute(pool)
    .await?;
    Ok(get_snapshot(pool, &id).await?.info)
}

pub(crate) async fn get_snapshot(pool: &SqlitePool, id: &str) -> AnalyticsResult<StoredSnapshot> {
    let mut sql = Sql::new(SNAPSHOT_INFO_COLS);
    sql.push_bind(", report FROM analytics_report_snapshots WHERE id = ?", id);
    let rows = sql.fetch_all(pool).await?;
    let row = rows
        .first()
        .ok_or_else(|| not_found("report snapshot", id))?;
    Ok(StoredSnapshot {
        info: snapshot_info_from(row)?,
        report: serde_json::from_str(&get_string(row, "report")?)?,
    })
}

pub(crate) async fn list_snapshots(
    pool: &SqlitePool,
    company: Option<CompanyId>,
    page: Page,
) -> AnalyticsResult<Paged<SnapshotInfo>> {
    let company = company.map(|c| c.to_string());
    let scope = |sql: &mut Sql| {
        match &company {
            Some(c) => sql.push_bind("WHERE company_id = ?", c.clone()),
            None => sql.push("WHERE company_id IS NULL"),
        };
    };
    let mut count = Sql::new("SELECT COUNT(*) AS n FROM analytics_report_snapshots");
    scope(&mut count);
    let total = get_u64(&count.fetch_one(pool).await?, "n")?;
    let mut sql = Sql::new(SNAPSHOT_INFO_COLS);
    sql.push("FROM analytics_report_snapshots");
    scope(&mut sql);
    sql.push("ORDER BY generated_at DESC, id DESC LIMIT ? OFFSET ?");
    sql.bind_int(page.limit_i64()).bind_int(page.offset_i64());
    let items = sql
        .fetch_all(pool)
        .await?
        .iter()
        .map(snapshot_info_from)
        .collect::<AnalyticsResult<_>>()?;
    Ok(Paged { items, total, page })
}

pub(crate) async fn delete_snapshot(pool: &SqlitePool, id: &str) -> AnalyticsResult<bool> {
    let done = sqlx::query("DELETE FROM analytics_report_snapshots WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(done.rows_affected() > 0)
}

fn schedule_from(r: &SqliteRow) -> AnalyticsResult<ReportSchedule> {
    const T: &str = "analytics_report_schedules";
    Ok(ReportSchedule {
        id: get_string(r, "id")?,
        definition_id: get_string(r, "definition_id")?,
        cadence: serde_json::from_str(&get_string(r, "cadence")?)?,
        enabled: r.try_get("enabled")?,
        next_run_at: get_ts(r, "next_run_at", T)?,
        last_run_at: get_opt_ts(r, "last_run_at", T)?,
        last_snapshot_id: get_opt_string(r, "last_snapshot_id")?,
    })
}

const SCHEDULE_COLS: &str = "SELECT id, definition_id, cadence, enabled, next_run_at, last_run_at, \
     last_snapshot_id FROM analytics_report_schedules";

pub(crate) async fn create_schedule(
    pool: &SqlitePool,
    definition_id: &str,
    cadence: Cadence,
    now: DateTime<Utc>,
) -> AnalyticsResult<ReportSchedule> {
    cadence.validate()?;
    // Fails with NotFound rather than a foreign-key error for an unknown definition.
    get_definition(pool, definition_id).await?;
    let id = new_id();
    sqlx::query(
        "INSERT INTO analytics_report_schedules
           (id, definition_id, cadence, enabled, next_run_at, created_at, updated_at)
         VALUES (?, ?, ?, 1, ?, ?, ?)",
    )
    .bind(&id)
    .bind(definition_id)
    .bind(serde_json::to_string(&cadence)?)
    .bind(ts(cadence.next_after(now)))
    .bind(ts(now))
    .bind(ts(now))
    .execute(pool)
    .await?;
    get_schedule(pool, &id).await
}

pub(crate) async fn get_schedule(pool: &SqlitePool, id: &str) -> AnalyticsResult<ReportSchedule> {
    let mut sql = Sql::new(SCHEDULE_COLS);
    sql.push_bind("WHERE id = ?", id);
    let rows = sql.fetch_all(pool).await?;
    schedule_from(
        rows.first()
            .ok_or_else(|| not_found("report schedule", id))?,
    )
}

pub(crate) async fn list_schedules(
    pool: &SqlitePool,
    definition_id: Option<&str>,
) -> AnalyticsResult<Vec<ReportSchedule>> {
    let mut sql = Sql::new(SCHEDULE_COLS);
    if let Some(d) = definition_id {
        sql.push_bind("WHERE definition_id = ?", d);
    }
    sql.push("ORDER BY next_run_at, id");
    sql.fetch_all(pool)
        .await?
        .iter()
        .map(schedule_from)
        .collect()
}

pub(crate) async fn due_schedules(
    pool: &SqlitePool,
    now: DateTime<Utc>,
) -> AnalyticsResult<Vec<ReportSchedule>> {
    let mut sql = Sql::new(SCHEDULE_COLS);
    sql.push_bind("WHERE enabled = 1 AND next_run_at <= ?", ts(now));
    sql.push("ORDER BY next_run_at, id");
    sql.fetch_all(pool)
        .await?
        .iter()
        .map(schedule_from)
        .collect()
}

pub(crate) async fn set_schedule_enabled(
    pool: &SqlitePool,
    id: &str,
    enabled: bool,
    now: DateTime<Utc>,
) -> AnalyticsResult<bool> {
    let schedule = match get_schedule(pool, id).await {
        Ok(s) => s,
        Err(AnalyticsError::NotFound { .. }) => return Ok(false),
        Err(e) => return Err(e),
    };
    // Re-enabling starts from now: runs missed while disabled are not replayed.
    let next = if enabled {
        schedule.cadence.next_after(now)
    } else {
        schedule.next_run_at
    };
    let done = sqlx::query(
        "UPDATE analytics_report_schedules SET enabled = ?, next_run_at = ?, updated_at = ? WHERE id = ?",
    )
    .bind(enabled)
    .bind(ts(next))
    .bind(ts(now))
    .bind(id)
    .execute(pool)
    .await?;
    Ok(done.rows_affected() > 0)
}

pub(crate) async fn delete_schedule(pool: &SqlitePool, id: &str) -> AnalyticsResult<bool> {
    let done = sqlx::query("DELETE FROM analytics_report_schedules WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(done.rows_affected() > 0)
}

pub(crate) async fn mark_schedule_ran(
    pool: &SqlitePool,
    schedule: &ReportSchedule,
    snapshot_id: &str,
    now: DateTime<Utc>,
) -> AnalyticsResult<()> {
    sqlx::query(
        "UPDATE analytics_report_schedules
         SET last_run_at = ?, last_snapshot_id = ?, next_run_at = ?, updated_at = ? WHERE id = ?",
    )
    .bind(ts(now))
    .bind(snapshot_id)
    .bind(ts(schedule.cadence.next_after(now)))
    .bind(ts(now))
    .bind(&schedule.id)
    .execute(pool)
    .await?;
    Ok(())
}
