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

fn corrupt(what: &str, value: &str) -> StorageError {
    StorageError::Corrupt(format!("{what} {value:?}"))
}

fn opt_ts(s: Option<String>) -> Result<Option<DateTime<Utc>>> {
    s.as_deref().map(parse_ts).transpose()
}

fn package_from_row(r: &SqliteRow) -> Result<PackageRow> {
    let source: Option<String> = r.get("source_id");
    Ok(PackageRow {
        id: r.get("id"),
        name: r.get("name"),
        publisher: r.get("publisher"),
        active_version: r.get("active_version"),
        previous_version: r.get("previous_version"),
        enabled: r.get("enabled"),
        first_party: r.get("first_party"),
        source_id: source
            .map(|s| s.parse().map_err(|_| corrupt("source id", &s)))
            .transpose()?,
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}

fn version_from_row(r: &SqliteRow) -> Result<VersionRow> {
    let state: String = r.get("state");
    let granted: Option<String> = r.get("granted");
    let diff: Option<String> = r.get("diff");
    Ok(VersionRow {
        install_dir: r.get("install_dir"),
        version: PackageVersion {
            package_id: r.get("package_id"),
            version: r.get("version"),
            state: VersionState::parse(&state).ok_or_else(|| corrupt("version state", &state))?,
            manifest: serde_json::from_str(r.get("manifest"))?,
            inferred: r.get("inferred"),
            origin: r.get("origin"),
            content_hash: r.get("content_hash"),
            files: serde_json::from_str(r.get("files"))?,
            requested: serde_json::from_str(r.get("requested"))?,
            granted: granted
                .as_deref()
                .map(serde_json::from_str::<Permissions>)
                .transpose()?,
            approved_hash: r.get("approved_hash"),
            approved_by: r.get("approved_by"),
            approved_at: opt_ts(r.get("approved_at"))?,
            scan: serde_json::from_str::<ScanReport>(r.get("scan"))?,
            diff: diff
                .as_deref()
                .map(serde_json::from_str::<PackageDiff>)
                .transpose()?,
            signature: serde_json::from_str(r.get("signature"))?,
            state_reason: r.get("state_reason"),
            created_at: parse_ts(r.get("created_at"))?,
            updated_at: parse_ts(r.get("updated_at"))?,
        },
    })
}

fn skill_from_row(r: &SqliteRow) -> Result<SkillInfo> {
    let body_tokens: i64 = r.get("body_tokens");
    Ok(SkillInfo {
        skill: SkillRef {
            package_id: r.get("package_id"),
            name: r.get("name"),
        },
        version: r.get("version"),
        description: r.get("description"),
        rel_dir: r.get("rel_dir"),
        license: r.get("license"),
        compatibility: r.get("compatibility"),
        metadata: serde_json::from_str(r.get("metadata"))?,
        allowed_tools: serde_json::from_str(r.get("allowed_tools"))?,
        body_tokens: body_tokens.max(0) as u64,
    })
}

fn source_from_row(r: &SqliteRow) -> Result<Source> {
    let id: String = r.get("id");
    let kind: String = r.get("kind");
    Ok(Source {
        id: id.parse().map_err(|_| corrupt("source id", &id))?,
        name: r.get("name"),
        kind: SourceKind::parse(&kind).ok_or_else(|| corrupt("source kind", &kind))?,
        location: r.get("location"),
        enabled: r.get("enabled"),
        last_refreshed_at: opt_ts(r.get("last_refreshed_at"))?,
        last_error: r.get("last_error"),
        created_at: parse_ts(r.get("created_at"))?,
    })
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
        let mut tx = self.pool.begin().await?;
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
        let mut tx = self.pool.begin().await?;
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

    // ---- skills ---------------------------------------------------------

    pub async fn insert_skill(&self, s: &SkillInfo) -> Result<()> {
        sqlx::query(
            "INSERT INTO skills (package_id, version, name, description, rel_dir, license, compatibility, metadata, allowed_tools, body_tokens)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&s.skill.package_id)
        .bind(&s.version)
        .bind(&s.skill.name)
        .bind(&s.description)
        .bind(&s.rel_dir)
        .bind(&s.license)
        .bind(&s.compatibility)
        .bind(serde_json::to_string(&s.metadata)?)
        .bind(serde_json::to_string(&s.allowed_tools)?)
        .bind(i64::try_from(s.body_tokens).unwrap_or(i64::MAX))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn skills_of_version(
        &self,
        package_id: &str,
        version: &str,
    ) -> Result<Vec<SkillInfo>> {
        let rows =
            sqlx::query("SELECT * FROM skills WHERE package_id = ? AND version = ? ORDER BY name")
                .bind(package_id)
                .bind(version)
                .fetch_all(&self.pool)
                .await?;
        rows.iter().map(skill_from_row).collect()
    }

    /// Skills of approved, active versions of enabled packages that the
    /// curator has not archived: the only skills an agent can ever see.
    pub async fn visible_skills(&self) -> Result<Vec<SkillInfo>> {
        let rows = sqlx::query(
            "SELECT s.* FROM skills s
             JOIN skill_packages p ON p.id = s.package_id AND p.active_version = s.version AND p.enabled = 1
             JOIN skill_package_versions v ON v.package_id = s.package_id AND v.version = s.version AND v.state = 'approved'
             LEFT JOIN skill_lifecycle l ON l.package_id = s.package_id AND l.skill_name = s.name
             WHERE l.state IS NULL OR l.state <> 'archived'
             ORDER BY s.name, s.package_id",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(skill_from_row).collect()
    }

    // ---- assignments ----------------------------------------------------

    pub async fn upsert_assignment(
        &self,
        skill: &SkillRef,
        scope: &Scope,
        enabled: bool,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO skill_assignments (package_id, skill_name, scope_kind, scope_id, enabled, updated_at) VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(package_id, skill_name, scope_kind, scope_id) DO UPDATE SET enabled = excluded.enabled, updated_at = excluded.updated_at",
        )
        .bind(&skill.package_id)
        .bind(&skill.name)
        .bind(scope.kind())
        .bind(scope.id())
        .bind(enabled)
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Insert an assignment only when none exists for that skill and scope. Returns whether it was inserted.
    pub async fn insert_assignment_if_absent(
        &self,
        skill: &SkillRef,
        scope: &Scope,
        enabled: bool,
    ) -> Result<bool> {
        let r = sqlx::query(
            "INSERT INTO skill_assignments (package_id, skill_name, scope_kind, scope_id, enabled, updated_at) VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(package_id, skill_name, scope_kind, scope_id) DO NOTHING",
        )
        .bind(&skill.package_id)
        .bind(&skill.name)
        .bind(scope.kind())
        .bind(scope.id())
        .bind(enabled)
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn delete_assignment(&self, skill: &SkillRef, scope: &Scope) -> Result<bool> {
        let r = sqlx::query("DELETE FROM skill_assignments WHERE package_id = ? AND skill_name = ? AND scope_kind = ? AND scope_id = ?")
            .bind(&skill.package_id)
            .bind(&skill.name)
            .bind(scope.kind())
            .bind(scope.id())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Every assignment, optionally restricted to one package.
    pub async fn assignments(&self, package_id: Option<&str>) -> Result<Vec<Assignment>> {
        let rows = match package_id {
            Some(id) => {
                sqlx::query("SELECT * FROM skill_assignments WHERE package_id = ? ORDER BY skill_name, scope_kind, scope_id")
                    .bind(id)
                    .fetch_all(&self.pool)
                    .await?
            }
            None => {
                sqlx::query("SELECT * FROM skill_assignments ORDER BY package_id, skill_name, scope_kind, scope_id")
                    .fetch_all(&self.pool)
                    .await?
            }
        };
        rows.iter()
            .map(|r| {
                let kind: String = r.get("scope_kind");
                Ok(Assignment {
                    skill: SkillRef {
                        package_id: r.get("package_id"),
                        name: r.get("skill_name"),
                    },
                    scope: Scope::from_parts(&kind, r.get("scope_id"))
                        .ok_or_else(|| corrupt("scope kind", &kind))?,
                    enabled: r.get("enabled"),
                    updated_at: parse_ts(r.get("updated_at"))?,
                })
            })
            .collect()
    }

    // ---- usage ----------------------------------------------------------

    pub async fn record_usage(&self, skill: &SkillRef, caller: &str) -> Result<()> {
        sqlx::query(
            "INSERT INTO skill_usage (package_id, skill_name, caller_id, load_count, last_used_at) VALUES (?, ?, ?, 1, ?)
             ON CONFLICT(package_id, skill_name, caller_id) DO UPDATE SET load_count = load_count + 1, last_used_at = excluded.last_used_at",
        )
        .bind(&skill.package_id)
        .bind(&skill.name)
        .bind(caller)
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn usage(&self, skill: &SkillRef) -> Result<SkillUsage> {
        let rows = sqlx::query(
            "SELECT caller_id, load_count, last_used_at FROM skill_usage WHERE package_id = ? AND skill_name = ? ORDER BY last_used_at DESC, caller_id",
        )
        .bind(&skill.package_id)
        .bind(&skill.name)
        .fetch_all(&self.pool)
        .await?;
        let mut usage = SkillUsage::default();
        for r in &rows {
            let count: i64 = r.get("load_count");
            let at = parse_ts(r.get("last_used_at"))?;
            usage.times_loaded += count.max(0) as u64;
            usage.last_used_at = Some(usage.last_used_at.map_or(at, |cur| cur.max(at)));
            usage.by_caller.push(CallerUsage {
                caller_id: r.get("caller_id"),
                times_loaded: count.max(0) as u64,
                last_used_at: at,
            });
        }
        Ok(usage)
    }

    // ---- sources --------------------------------------------------------

    pub async fn insert_source(&self, s: &Source) -> Result<()> {
        sqlx::query("INSERT INTO skill_sources (id, name, kind, location, enabled, created_at) VALUES (?, ?, ?, ?, ?, ?)")
            .bind(s.id.to_string())
            .bind(&s.name)
            .bind(s.kind.as_str())
            .bind(&s.location)
            .bind(s.enabled)
            .bind(ts(s.created_at))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn source(&self, id: SourceId) -> Result<Option<Source>> {
        let row = sqlx::query("SELECT * FROM skill_sources WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(source_from_row).transpose()
    }

    pub async fn sources(&self) -> Result<Vec<Source>> {
        let rows = sqlx::query("SELECT * FROM skill_sources ORDER BY created_at, id")
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(source_from_row).collect()
    }

    pub async fn set_source_enabled(&self, id: SourceId, enabled: bool) -> Result<bool> {
        let r = sqlx::query("UPDATE skill_sources SET enabled = ? WHERE id = ?")
            .bind(enabled)
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn delete_source(&self, id: SourceId) -> Result<bool> {
        let r = sqlx::query("DELETE FROM skill_sources WHERE id = ?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn set_source_result(&self, id: SourceId, error: Option<&str>) -> Result<()> {
        sqlx::query("UPDATE skill_sources SET last_refreshed_at = ?, last_error = ? WHERE id = ?")
            .bind(ts(aai_core::now()))
            .bind(error)
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Replace what a source is known to offer.
    pub async fn replace_listings(
        &self,
        id: SourceId,
        listings: &[AvailablePackage],
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM skill_source_packages WHERE source_id = ?")
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        let now = ts(aai_core::now());
        for l in listings {
            sqlx::query(
                "INSERT INTO skill_source_packages (source_id, package_id, version, listing, seen_at) VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT(source_id, package_id, version) DO UPDATE SET listing = excluded.listing, seen_at = excluded.seen_at",
            )
            .bind(id.to_string())
            .bind(&l.package_id)
            .bind(&l.version)
            .bind(serde_json::to_string(l)?)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Listings of one source, or of every source.
    pub async fn listings(&self, source: Option<SourceId>) -> Result<Vec<AvailablePackage>> {
        let rows = match source {
            Some(id) => {
                sqlx::query("SELECT listing FROM skill_source_packages WHERE source_id = ? ORDER BY package_id, version")
                    .bind(id.to_string())
                    .fetch_all(&self.pool)
                    .await?
            }
            None => sqlx::query("SELECT listing FROM skill_source_packages ORDER BY package_id, version").fetch_all(&self.pool).await?,
        };
        rows.iter()
            .map(|r| Ok(serde_json::from_str(r.get("listing"))?))
            .collect()
    }

    /// Versions of one package that any source currently lists.
    pub async fn listed_versions(&self, package_id: &str) -> Result<Vec<String>> {
        let rows = sqlx::query(
            "SELECT l.version FROM skill_source_packages l JOIN skill_sources s ON s.id = l.source_id AND s.enabled = 1 WHERE l.package_id = ?",
        )
        .bind(package_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(|r| r.get("version")).collect())
    }

    // ---- trusted publishers --------------------------------------------

    pub async fn upsert_publisher(&self, public_key: &str, name: &str) -> Result<()> {
        sqlx::query(
            "INSERT INTO skill_trusted_publishers (public_key, name, added_at) VALUES (?, ?, ?)
             ON CONFLICT(public_key) DO UPDATE SET name = excluded.name",
        )
        .bind(public_key)
        .bind(name)
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn delete_publisher(&self, public_key: &str) -> Result<bool> {
        let r = sqlx::query("DELETE FROM skill_trusted_publishers WHERE public_key = ?")
            .bind(public_key)
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn publishers(&self) -> Result<Vec<TrustedPublisher>> {
        let rows = sqlx::query("SELECT public_key, name, added_at FROM skill_trusted_publishers ORDER BY name, public_key")
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|r| {
                Ok(TrustedPublisher {
                    public_key: r.get("public_key"),
                    name: r.get("name"),
                    added_at: parse_ts(r.get("added_at"))?,
                })
            })
            .collect()
    }

    // ---- audit ----------------------------------------------------------

    pub async fn insert_audit(&self, e: &AuditEntry) -> Result<()> {
        sqlx::query("INSERT INTO skill_audit (id, at, action, package_id, version, detail) VALUES (?, ?, ?, ?, ?, ?)")
            .bind(&e.id)
            .bind(ts(e.at))
            .bind(&e.action)
            .bind(&e.package_id)
            .bind(&e.version)
            .bind(serde_json::to_string(&e.detail)?)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Most recent audit entries first, optionally for one package.
    pub async fn audit(&self, package_id: Option<&str>, limit: i64) -> Result<Vec<AuditEntry>> {
        let limit = limit.clamp(1, 1000);
        let rows = match package_id {
            Some(id) => sqlx::query(
                "SELECT * FROM skill_audit WHERE package_id = ? ORDER BY at DESC, id DESC LIMIT ?",
            )
            .bind(id)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?,
            None => {
                sqlx::query("SELECT * FROM skill_audit ORDER BY at DESC, id DESC LIMIT ?")
                    .bind(limit)
                    .fetch_all(&self.pool)
                    .await?
            }
        };
        rows.iter()
            .map(|r| {
                Ok(AuditEntry {
                    id: r.get("id"),
                    at: parse_ts(r.get("at"))?,
                    action: r.get("action"),
                    package_id: r.get("package_id"),
                    version: r.get("version"),
                    detail: serde_json::from_str(r.get("detail"))?,
                })
            })
            .collect()
    }
}
