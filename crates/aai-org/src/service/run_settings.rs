//! Stored wake rules (per employee) and quiet-run thresholds (per company).
//!
//! A missing row means the defaults, so reading never fails for an existing
//! employee or company that nobody configured.

use super::OrgService;
use crate::error::{OrgError, OrgResult};
use crate::pause::{ActingHuman, require_human};
use crate::quiet::QuietThresholds;
use crate::repo::{CompanyRepo, EmployeeRepo};
use crate::wake::WakeRules;
use aai_core::EventKind;
use aai_core::id::{CompanyId, EmployeeId};
use aai_security::Actor;
use aai_storage::{StorageError, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{Row, SqliteConnection};

const SELECT_WAKE: &str =
    "SELECT timer_enabled, timer_interval_minutes, cooldown_seconds, max_concurrent_runs
     FROM employee_wake_rules WHERE employee_id = ?";

const UPSERT_WAKE: &str = "INSERT INTO employee_wake_rules (employee_id, timer_enabled, timer_interval_minutes, cooldown_seconds, max_concurrent_runs, updated_by_user, updated_at)
     VALUES (?,?,?,?,?,?,?)
     ON CONFLICT(employee_id) DO UPDATE SET
        timer_enabled = excluded.timer_enabled,
        timer_interval_minutes = excluded.timer_interval_minutes,
        cooldown_seconds = excluded.cooldown_seconds,
        max_concurrent_runs = excluded.max_concurrent_runs,
        updated_by_user = excluded.updated_by_user,
        updated_at = excluded.updated_at";

const TIMER_OFF: &str =
    "UPDATE employee_wake_rules SET timer_enabled = 0, updated_by_user = ?, updated_at = ?
     WHERE employee_id = ? AND timer_enabled <> 0";

const SELECT_QUIET: &str =
    "SELECT amber_minutes, red_minutes FROM company_quiet_thresholds WHERE company_id = ?";

const UPSERT_QUIET: &str = "INSERT INTO company_quiet_thresholds (company_id, amber_minutes, red_minutes, updated_by_user, updated_at)
     VALUES (?,?,?,?,?)
     ON CONFLICT(company_id) DO UPDATE SET
        amber_minutes = excluded.amber_minutes,
        red_minutes = excluded.red_minutes,
        updated_by_user = excluded.updated_by_user,
        updated_at = excluded.updated_at";

/// Audit-ready record of a settings change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsChange<T> {
    pub before: T,
    pub after: T,
    pub by: ActingHuman,
    pub at: DateTime<Utc>,
}

/// A stored count, rejected when negative or too large instead of wrapped.
fn stored_u32(field: &str, v: i64) -> Result<u32, StorageError> {
    u32::try_from(v).map_err(|_| StorageError::Corrupt(format!("{field} out of range: {v}")))
}

async fn read_wake(conn: &mut SqliteConnection, employee: EmployeeId) -> OrgResult<WakeRules> {
    let row = sqlx::query(SELECT_WAKE)
        .bind(employee.to_string())
        .fetch_optional(conn)
        .await?;
    let Some(r) = row else {
        return Ok(WakeRules::default());
    };
    let timer: i64 = r.try_get("timer_enabled")?;
    Ok(WakeRules {
        timer_enabled: timer != 0,
        timer_interval_minutes: stored_u32(
            "timer_interval_minutes",
            r.try_get("timer_interval_minutes")?,
        )?,
        cooldown_seconds: stored_u32("cooldown_seconds", r.try_get("cooldown_seconds")?)?,
        max_concurrent_runs: stored_u32("max_concurrent_runs", r.try_get("max_concurrent_runs")?)?,
    })
}

async fn read_quiet(conn: &mut SqliteConnection, company: CompanyId) -> OrgResult<QuietThresholds> {
    let row = sqlx::query(SELECT_QUIET)
        .bind(company.to_string())
        .fetch_optional(conn)
        .await?;
    let Some(r) = row else {
        return Ok(QuietThresholds::default());
    };
    Ok(QuietThresholds {
        amber_minutes: stored_u32("amber_minutes", r.try_get("amber_minutes")?)?,
        red_minutes: stored_u32("red_minutes", r.try_get("red_minutes")?)?,
    })
}

/// Switch the timer of `employee` off, keeping their other wake rules.
pub(super) async fn timer_off_in(
    conn: &mut SqliteConnection,
    employee: EmployeeId,
    by: &ActingHuman,
    at: DateTime<Utc>,
) -> OrgResult<()> {
    sqlx::query(TIMER_OFF)
        .bind(&by.user_id)
        .bind(ts(at))
        .bind(employee.to_string())
        .execute(conn)
        .await?;
    Ok(())
}

impl OrgService {
    /// The wake rules of an employee (defaults when never configured).
    pub async fn wake_rules(&self, employee: EmployeeId) -> OrgResult<WakeRules> {
        let mut conn = self.conn().await?;
        if EmployeeRepo::get(&mut conn, employee).await?.is_none() {
            return Err(OrgError::EmployeeNotFound(employee));
        }
        read_wake(&mut conn, employee).await
    }

    /// Replace an employee's wake rules. Requires a human `actor`: an AI
    /// employee must not loosen its own (or anyone's) wake rules.
    pub async fn set_wake_rules(
        &self,
        employee: EmployeeId,
        rules: WakeRules,
        actor: &Actor,
    ) -> OrgResult<SettingsChange<WakeRules>> {
        rules.validate()?;
        let mut tx = self.begin().await?;
        let e = EmployeeRepo::get(&mut tx, employee)
            .await?
            .ok_or(OrgError::EmployeeNotFound(employee))?;
        let by = require_human(actor, e.company_id, "change wake rules")?;
        let before = read_wake(&mut tx, employee).await?;
        let at = crate::now();
        sqlx::query(UPSERT_WAKE)
            .bind(employee.to_string())
            .bind(i64::from(rules.timer_enabled))
            .bind(i64::from(rules.timer_interval_minutes))
            .bind(i64::from(rules.cooldown_seconds))
            .bind(i64::from(rules.max_concurrent_runs))
            .bind(&by.user_id)
            .bind(ts(at))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        let change = SettingsChange {
            before,
            after: rules,
            by,
            at,
        };
        self.emit(
            EventKind::EmployeeUpdated,
            format!("Changed wake rules of {}", e.name),
            json!({
                "company_id": e.company_id,
                "employee_id": employee,
                "change": "wake_rules",
                "wake_rules": &change,
            }),
        );
        Ok(change)
    }

    /// The quiet-run thresholds of a company (defaults when never configured).
    pub async fn quiet_thresholds(&self, company: CompanyId) -> OrgResult<QuietThresholds> {
        let mut conn = self.conn().await?;
        if CompanyRepo::get(&mut conn, company).await?.is_none() {
            return Err(OrgError::CompanyNotFound(company));
        }
        read_quiet(&mut conn, company).await
    }

    /// Replace a company's quiet-run thresholds. Requires a human `actor`.
    pub async fn set_quiet_thresholds(
        &self,
        company: CompanyId,
        thresholds: QuietThresholds,
        actor: &Actor,
    ) -> OrgResult<SettingsChange<QuietThresholds>> {
        thresholds.validate()?;
        let mut tx = self.begin().await?;
        let c = CompanyRepo::get(&mut tx, company)
            .await?
            .ok_or(OrgError::CompanyNotFound(company))?;
        let by = require_human(actor, company, "change quiet-run thresholds")?;
        let before = read_quiet(&mut tx, company).await?;
        let at = crate::now();
        sqlx::query(UPSERT_QUIET)
            .bind(company.to_string())
            .bind(i64::from(thresholds.amber_minutes))
            .bind(i64::from(thresholds.red_minutes))
            .bind(&by.user_id)
            .bind(ts(at))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        let change = SettingsChange {
            before,
            after: thresholds,
            by,
            at,
        };
        self.emit(
            EventKind::CompanyUpdated,
            format!("Changed quiet-run thresholds of \"{}\"", c.name),
            json!({
                "company_id": company,
                "change": "quiet_thresholds",
                "quiet_thresholds": &change,
            }),
        );
        Ok(change)
    }
}
