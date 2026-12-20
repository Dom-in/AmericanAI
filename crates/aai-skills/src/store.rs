//! SQL for the skills tables (migration `0017_skills.sql`).
//!
//! Kept free of policy: the service decides what a state change means, this
//! module reads and writes rows. Every statement is a literal string. No
//! method here opens a transaction that outlives the call, so the single
//! connection of the in-memory test database is never held across another
//! pool query.

use crate::fetch::{AvailablePackage, Source, SourceKind};
use crate::manifest::Permissions;
use crate::model::{
    Assignment, AuditEntry, CallerUsage, PackageDiff, PackageVersion, Scope, SkillInfo, SkillRef,
    SkillUsage, SourceId, VersionState,
};
use crate::scan::ScanReport;
use crate::signature::TrustedPublisher;
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

mod rows;
mod skills;
mod sources;
mod trials;
use rows::*;

type Result<T> = std::result::Result<T, StorageError>;

/// A `skill_packages` row, before the status is derived.
#[derive(Debug, Clone)]
pub(crate) struct PackageRow {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub active_version: Option<String>,
    pub previous_version: Option<String>,
    pub enabled: bool,
    pub first_party: bool,
    pub source_id: Option<SourceId>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A version row plus the directory its files live in.
#[derive(Debug, Clone)]
pub(crate) struct VersionRow {
    pub version: PackageVersion,
    /// Relative to the skills data directory.
    pub install_dir: String,
}

#[derive(Clone)]
pub(crate) struct Store {
    pool: SqlitePool,
}

impl Store {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    // ---- packages -------------------------------------------------------

    pub async fn package(&self, id: &str) -> Result<Option<PackageRow>> {
        let row = sqlx::query("SELECT * FROM skill_packages WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(package_from_row).transpose()
    }

    pub async fn packages(&self) -> Result<Vec<PackageRow>> {
        let rows = sqlx::query("SELECT * FROM skill_packages ORDER BY id")
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(package_from_row).collect()
    }

    /// Insert the package row if it does not exist yet. Returns whether it was created.
    pub async fn ensure_package(
        &self,
        id: &str,
        name: &str,
        publisher: &str,
        first_party: bool,
        source: Option<SourceId>,
    ) -> Result<bool> {
        let now = ts(aai_core::now());
        let r = sqlx::query(
            "INSERT INTO skill_packages (id, name, publisher, enabled, first_party, source_id, created_at, updated_at)
             VALUES (?, ?, ?, 1, ?, ?, ?, ?) ON CONFLICT(id) DO NOTHING",
        )
        .bind(id)
        .bind(name)
        .bind(publisher)
        .bind(first_party)
        .bind(source.map(|s| s.to_string()))
        .bind(&now)
        .bind(&now)
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn set_package_source(&self, id: &str, source: SourceId) -> Result<()> {
        sqlx::query("UPDATE skill_packages SET source_id = ?, updated_at = ? WHERE id = ?")
            .bind(source.to_string())
            .bind(ts(aai_core::now()))
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_package_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        sqlx::query("UPDATE skill_packages SET enabled = ?, updated_at = ? WHERE id = ?")
            .bind(enabled)
            .bind(ts(aai_core::now()))
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Point the package at its served and rollback versions.
    pub async fn set_package_versions(
        &self,
        id: &str,
        active: Option<&str>,
        previous: Option<&str>,
    ) -> Result<()> {
        sqlx::query("UPDATE skill_packages SET active_version = ?, previous_version = ?, updated_at = ? WHERE id = ?")
            .bind(active)
            .bind(previous)
            .bind(ts(aai_core::now()))
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Delete a package and, by cascade, its versions, skills, assignments and usage.
    pub async fn delete_package(&self, id: &str) -> Result<bool> {
        let r = sqlx::query("DELETE FROM skill_packages WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    // ---- versions -------------------------------------------------------

    pub async fn version(&self, package_id: &str, version: &str) -> Result<Option<VersionRow>> {
        let row = sqlx::query(
            "SELECT * FROM skill_package_versions WHERE package_id = ? AND version = ?",
        )
        .bind(package_id)
        .bind(version)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(version_from_row).transpose()
    }

    /// All versions of a package, newest fetched first.
    pub async fn versions(&self, package_id: &str) -> Result<Vec<VersionRow>> {
        let rows = sqlx::query("SELECT * FROM skill_package_versions WHERE package_id = ? ORDER BY created_at DESC, version DESC")
            .bind(package_id)
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(version_from_row).collect()
    }

    /// `(version, state)` of every version of a package.
    pub async fn version_states(&self, package_id: &str) -> Result<Vec<(String, VersionState)>> {
        let rows = sqlx::query("SELECT version, state FROM skill_package_versions WHERE package_id = ? ORDER BY created_at DESC")
            .bind(package_id)
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|r| {
                let state: String = r.get("state");
                Ok((
                    r.get("version"),
                    VersionState::parse(&state).ok_or_else(|| corrupt("version state", &state))?,
                ))
            })
            .collect()
    }

    pub async fn insert_version(&self, v: &PackageVersion, install_dir: &str) -> Result<()> {
        sqlx::query(
            "INSERT INTO skill_package_versions
             (package_id, version, state, manifest, inferred, origin, install_dir, content_hash, files, requested, scan, signature, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&v.package_id)
        .bind(&v.version)
        .bind(v.state.as_str())
        .bind(serde_json::to_string(&v.manifest)?)
        .bind(v.inferred)
        .bind(&v.origin)
        .bind(install_dir)
        .bind(&v.content_hash)
        .bind(serde_json::to_string(&v.files)?)
        .bind(serde_json::to_string(&v.requested)?)
        .bind(serde_json::to_string(&v.scan)?)
        .bind(serde_json::to_string(&v.signature)?)
        .bind(ts(v.created_at))
        .bind(ts(v.updated_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn delete_version(&self, package_id: &str, version: &str) -> Result<()> {
        sqlx::query("DELETE FROM skill_package_versions WHERE package_id = ? AND version = ?")
            .bind(package_id)
            .bind(version)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_state(
        &self,
        package_id: &str,
        version: &str,
        state: VersionState,
        reason: Option<&str>,
    ) -> Result<()> {
        sqlx::query("UPDATE skill_package_versions SET state = ?, state_reason = ?, updated_at = ? WHERE package_id = ? AND version = ?")
            .bind(state.as_str())
            .bind(reason)
            .bind(ts(aai_core::now()))
            .bind(package_id)
            .bind(version)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_scan(&self, package_id: &str, version: &str, scan: &ScanReport) -> Result<()> {
        sqlx::query("UPDATE skill_package_versions SET scan = ?, state = 'scanned', updated_at = ? WHERE package_id = ? AND version = ?")
            .bind(serde_json::to_string(scan)?)
            .bind(ts(aai_core::now()))
            .bind(package_id)
            .bind(version)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_pending(
        &self,
        package_id: &str,
        version: &str,
        diff: Option<&PackageDiff>,
    ) -> Result<()> {
        sqlx::query("UPDATE skill_package_versions SET diff = ?, state = 'pending_review', updated_at = ? WHERE package_id = ? AND version = ?")
            .bind(diff.map(serde_json::to_string).transpose()?)
            .bind(ts(aai_core::now()))
            .bind(package_id)
            .bind(version)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Record the user's approval on a pending version and make it the served
    /// version, atomically. `demote` is the previously active version, which
    /// becomes `superseded` if it is still `approved`. Returns false (and
    /// changes nothing) when the row is no longer `pending_review` with the
    /// expected content hash.
    #[allow(clippy::too_many_arguments)]
    pub async fn approve_and_activate(
        &self,
        package_id: &str,
        version: &str,
        content_hash: &str,
        granted: &Permissions,
        approved_by: &str,
        at: DateTime<Utc>,
        demote: Option<&str>,
        previous: Option<&str>,
        display: (&str, &str),
    ) -> Result<bool> {
        let mut tx = aai_storage::begin_write(&self.pool).await?;
        let r = sqlx::query(
            "UPDATE skill_package_versions
             SET state = 'approved', granted = ?, approved_hash = ?, approved_by = ?, approved_at = ?, state_reason = NULL, updated_at = ?
             WHERE package_id = ? AND version = ? AND state = 'pending_review' AND content_hash = ?",
        )
        .bind(serde_json::to_string(granted)?)
        .bind(content_hash)
        .bind(approved_by)
        .bind(ts(at))
        .bind(ts(at))
        .bind(package_id)
        .bind(version)
        .bind(content_hash)
        .execute(&mut *tx)
        .await?;
        if r.rows_affected() == 0 {
            tx.rollback().await?;
            return Ok(false);
        }
        if let Some(old) = demote {
            sqlx::query(
                "UPDATE skill_package_versions SET state = 'superseded', updated_at = ? WHERE package_id = ? AND version = ? AND state = 'approved'",
            )
            .bind(ts(at))
            .bind(package_id)
            .bind(old)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query("UPDATE skill_packages SET active_version = ?, previous_version = ?, name = ?, publisher = ?, updated_at = ? WHERE id = ?")
            .bind(version)
            .bind(previous)
            .bind(display.0)
            .bind(display.1)
            .bind(ts(at))
            .bind(package_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Make a superseded version the served one again, atomically. The
    /// currently active version becomes `superseded` if it is `approved`
    /// (a quarantined one stays quarantined). Returns false when `target` is
    /// not `superseded` any more.
    pub async fn restore_version(
        &self,
        package_id: &str,
        target: &str,
        current: Option<&str>,
        previous: Option<&str>,
        display: (&str, &str),
    ) -> Result<bool> {
        let now = ts(aai_core::now());
        let mut tx = aai_storage::begin_write(&self.pool).await?;
        let r = sqlx::query(
            "UPDATE skill_package_versions SET state = 'approved', state_reason = NULL, updated_at = ? WHERE package_id = ? AND version = ? AND state = 'superseded'",
        )
        .bind(&now)
        .bind(package_id)
        .bind(target)
        .execute(&mut *tx)
        .await?;
        if r.rows_affected() == 0 {
            tx.rollback().await?;
            return Ok(false);
        }
        if let Some(cur) = current {
            sqlx::query(
                "UPDATE skill_package_versions SET state = 'superseded', updated_at = ? WHERE package_id = ? AND version = ? AND state = 'approved'",
            )
            .bind(&now)
            .bind(package_id)
            .bind(cur)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query("UPDATE skill_packages SET active_version = ?, previous_version = ?, name = ?, publisher = ?, updated_at = ? WHERE id = ?")
            .bind(target)
            .bind(previous)
            .bind(display.0)
            .bind(display.1)
            .bind(&now)
            .bind(package_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(true)
    }
}
