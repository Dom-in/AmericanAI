//! SQL for `skill_lifecycle` (migration `0036_skill_proposals.sql`).
//!
//! Every read-then-write runs inside one `BEGIN IMMEDIATE` transaction and
//! touches only that transaction's connection, so the single connection of
//! the in-memory test database is never needed twice at once.

use super::{
    CuratorChange, CuratorOutcome, HeldChange, LifecycleState, SkillLifecycle, SkillUpkeep,
};
use crate::model::SkillRef;
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection, SqlitePool};

type Result<T> = std::result::Result<T, StorageError>;

/// Skills of approved, active versions with their lifecycle and usage. Disabled packages are included.
const SQL_UPKEEP: &str = "SELECT s.package_id, s.name, v.approved_at,
        l.state, l.pinned, l.locked, l.state_changed_at, l.revived_at, l.reason, l.updated_by,
        (SELECT MAX(u.last_used_at) FROM skill_usage u WHERE u.package_id = s.package_id AND u.skill_name = s.name) AS last_used_at,
        (SELECT COALESCE(SUM(u.load_count), 0) FROM skill_usage u WHERE u.package_id = s.package_id AND u.skill_name = s.name) AS times_loaded
    FROM skills s
    JOIN skill_packages p ON p.id = s.package_id AND p.active_version = s.version
    JOIN skill_package_versions v ON v.package_id = s.package_id AND v.version = s.version AND v.state = 'approved'
    LEFT JOIN skill_lifecycle l ON l.package_id = s.package_id AND l.skill_name = s.name
    ORDER BY s.package_id, s.name";

const SQL_LIFECYCLE: &str =
    "SELECT state, pinned, locked, state_changed_at, revived_at, reason, updated_by
    FROM skill_lifecycle WHERE package_id = ? AND skill_name = ?";

const SQL_UPSERT: &str = "INSERT INTO skill_lifecycle
        (package_id, skill_name, state, pinned, locked, state_changed_at, revived_at, reason, updated_by)
    VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
    ON CONFLICT(package_id, skill_name) DO UPDATE SET
        state = excluded.state, pinned = excluded.pinned, locked = excluded.locked,
        state_changed_at = excluded.state_changed_at, revived_at = excluded.revived_at,
        reason = excluded.reason, updated_by = excluded.updated_by";

const SQL_LAST_USED: &str =
    "SELECT MAX(last_used_at) AS at FROM skill_usage WHERE package_id = ? AND skill_name = ?";

/// 1 when the skill belongs to the approved active version of its package.
const SQL_INSTALLED: &str = "SELECT COUNT(*) AS n FROM skills s
    JOIN skill_packages p ON p.id = s.package_id AND p.active_version = s.version
    JOIN skill_package_versions v ON v.package_id = s.package_id AND v.version = s.version AND v.state = 'approved'
    WHERE s.package_id = ? AND s.name = ?";

fn opt_ts(s: Option<String>) -> Result<Option<DateTime<Utc>>> {
    s.as_deref().map(parse_ts).transpose()
}

/// A lifecycle from columns that are all NULL when no row exists.
fn lifecycle_from(r: &SqliteRow) -> Result<SkillLifecycle> {
    let state: Option<String> = r.get("state");
    let Some(state) = state else {
        return Ok(SkillLifecycle::default());
    };
    Ok(SkillLifecycle {
        state: LifecycleState::parse(&state)
            .ok_or_else(|| StorageError::Corrupt(format!("lifecycle state {state:?}")))?,
        pinned: r.get("pinned"),
        locked: r.get("locked"),
        state_changed_at: opt_ts(r.get("state_changed_at"))?,
        revived_at: opt_ts(r.get("revived_at"))?,
        reason: r.get("reason"),
        updated_by: r.get("updated_by"),
    })
}

pub(crate) async fn upkeep_all(pool: &SqlitePool) -> Result<Vec<SkillUpkeep>> {
    let rows = sqlx::query(SQL_UPKEEP).fetch_all(pool).await?;
    rows.iter()
        .map(|r| {
            let loaded: i64 = r.get("times_loaded");
            Ok(SkillUpkeep {
                skill: SkillRef::new(r.get::<String, _>("package_id"), r.get::<String, _>("name")),
                lifecycle: lifecycle_from(r)?,
                times_loaded: loaded.max(0) as u64,
                last_used_at: opt_ts(r.get("last_used_at"))?,
                approved_at: opt_ts(r.get("approved_at"))?,
            })
        })
        .collect()
}

pub(crate) async fn lifecycle(pool: &SqlitePool, skill: &SkillRef) -> Result<SkillLifecycle> {
    let mut conn = pool.acquire().await?;
    read(&mut conn, skill).await
}

async fn read(conn: &mut SqliteConnection, skill: &SkillRef) -> Result<SkillLifecycle> {
    let row = sqlx::query(SQL_LIFECYCLE)
        .bind(&skill.package_id)
        .bind(&skill.name)
        .fetch_optional(&mut *conn)
        .await?;
    row.as_ref()
        .map(lifecycle_from)
        .transpose()
        .map(Option::unwrap_or_default)
}

async fn write(conn: &mut SqliteConnection, skill: &SkillRef, l: &SkillLifecycle) -> Result<()> {
    sqlx::query(SQL_UPSERT)
        .bind(&skill.package_id)
        .bind(&skill.name)
        .bind(l.state.as_str())
        .bind(l.pinned)
        .bind(l.locked)
        .bind(ts(l.state_changed_at.unwrap_or_else(aai_core::now)))
        .bind(l.revived_at.map(ts))
        .bind(&l.reason)
        .bind(&l.updated_by)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

async fn installed(conn: &mut SqliteConnection, skill: &SkillRef) -> Result<bool> {
    let n: i64 = sqlx::query(SQL_INSTALLED)
        .bind(&skill.package_id)
        .bind(&skill.name)
        .fetch_one(&mut *conn)
        .await?
        .get("n");
    Ok(n > 0)
}

/// Apply curator changes, each only if the skill is still installed, still
/// in the planned state, still not pinned or locked and not used since the plan.
pub(crate) async fn apply(
    pool: &SqlitePool,
    changes: &[CuratorChange],
    by: &str,
    now: DateTime<Utc>,
) -> Result<CuratorOutcome> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let mut out = CuratorOutcome::default();
    for change in changes {
        let skip = |why: String| HeldChange {
            change: change.clone(),
            held_because: why,
        };
        if !installed(&mut tx, &change.skill).await? {
            out.skipped
                .push(skip("the skill is no longer installed".into()));
            continue;
        }
        let mut current = read(&mut tx, &change.skill).await?;
        if current.state != change.from {
            out.skipped.push(skip(format!(
                "its state is now {}, not {}",
                current.state.as_str(),
                change.from.as_str()
            )));
            continue;
        }
        if current.locked || current.pinned {
            let why = if current.locked { "locked" } else { "pinned" };
            out.skipped
                .push(skip(format!("it was {why} after the plan was made")));
            continue;
        }
        let last: Option<String> = sqlx::query(SQL_LAST_USED)
            .bind(&change.skill.package_id)
            .bind(&change.skill.name)
            .fetch_one(&mut *tx)
            .await?
            .get("at");
        let last = opt_ts(last)?;
        if change.to != LifecycleState::Active && last > change.last_used_at {
            out.skipped
                .push(skip("it was used after the plan was made".into()));
            continue;
        }
        current.state = change.to;
        current.state_changed_at = Some(now);
        current.reason = Some(format!("curator: {}", change.reason));
        current.updated_by = Some(by.to_string());
        write(&mut tx, &change.skill, &current).await?;
        out.applied.push(change.clone());
    }
    tx.commit().await?;
    Ok(out)
}

/// A manual change to one skill's lifecycle, decided by `decide` from the
/// current row inside the write transaction. `decide` returns the new row,
/// or the reason the change is refused (nothing is written then).
pub(crate) async fn update<F>(
    pool: &SqlitePool,
    skill: &SkillRef,
    decide: F,
) -> Result<std::result::Result<SkillLifecycle, String>>
where
    F: FnOnce(SkillLifecycle) -> std::result::Result<SkillLifecycle, String>,
{
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    if !installed(&mut tx, skill).await? {
        tx.rollback().await?;
        return Ok(Err(format!(
            "{skill} is not part of an installed, approved package"
        )));
    }
    let current = read(&mut tx, skill).await?;
    match decide(current) {
        Ok(next) => {
            write(&mut tx, skill, &next).await?;
            tx.commit().await?;
            Ok(Ok(next))
        }
        Err(refusal) => {
            tx.rollback().await?;
            Ok(Err(refusal))
        }
    }
}
