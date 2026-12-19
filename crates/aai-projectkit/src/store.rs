//! Per-repository persistence: profile, check plan (detected and owner
//! edited), build settings and recorded checks. SQL is constant text;
//! read-then-write steps run in `BEGIN IMMEDIATE` transactions.

use crate::buildres::BuildSettings;
use crate::error::{KitResult, ProjectKitError};
use crate::plan::CheckPlan;
use crate::prbody::{CheckStatus, RecordedCheck};
use crate::profile::ProjectProfile;
use aai_core::id::RunId;
use aai_git::RepositoryId;
use aai_storage::{Db, StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::path::PathBuf;

/// The stored plan of a repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanRecord {
    /// The plan in force: the owner's edit if there is one, else the detected plan.
    pub effective: CheckPlan,
    pub detected: CheckPlan,
    pub owner_edited: bool,
    /// Detection changed since the owner's edit; the owner may want to look.
    pub detected_differs: bool,
    pub revision: i64,
    pub updated_by: String,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileRecord {
    pub profile: ProjectProfile,
    pub head_commit: Option<String>,
    pub detected_at: DateTime<Utc>,
}

#[derive(Clone)]
pub struct ProjectStore {
    pool: SqlitePool,
}

fn json<T: Serialize>(v: &T) -> KitResult<String> {
    Ok(serde_json::to_string(v)?)
}

fn parse<T: serde::de::DeserializeOwned>(what: &str, s: &str) -> KitResult<T> {
    serde_json::from_str(s).map_err(|e| StorageError::Corrupt(format!("{what}: {e}")).into())
}

impl ProjectStore {
    pub fn new(db: &Db) -> Self {
        Self {
            pool: db.pool().clone(),
        }
    }

    pub async fn save_profile(
        &self,
        repo: RepositoryId,
        profile: &ProjectProfile,
        head: Option<&str>,
        now: DateTime<Utc>,
    ) -> KitResult<()> {
        sqlx::query(
            "INSERT INTO project_profiles (repository_id, profile, head_commit, detected_at) VALUES (?,?,?,?) \
             ON CONFLICT(repository_id) DO UPDATE SET profile=excluded.profile, head_commit=excluded.head_commit, detected_at=excluded.detected_at",
        )
        .bind(repo.to_string())
        .bind(json(profile)?)
        .bind(head)
        .bind(ts(now))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn profile(&self, repo: RepositoryId) -> KitResult<Option<ProfileRecord>> {
        let row = sqlx::query(
            "SELECT profile, head_commit, detected_at FROM project_profiles WHERE repository_id=?",
        )
        .bind(repo.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| {
            Ok(ProfileRecord {
                profile: parse("project profile", &r.try_get::<String, _>("profile")?)?,
                head_commit: r.try_get("head_commit")?,
                detected_at: parse_ts(&r.try_get::<String, _>("detected_at")?)?,
            })
        })
        .transpose()
    }

    /// Store a freshly detected plan. Without an owner edit it takes effect;
    /// with one, the owner's plan stays in force and is flagged when detection differs.
    pub async fn save_detected_plan(
        &self,
        repo: RepositoryId,
        plan: &CheckPlan,
        now: DateTime<Utc>,
    ) -> KitResult<PlanRecord> {
        let new = json(plan)?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT detected_plan, owner_plan, detected_differs FROM project_check_plans WHERE repository_id=?")
            .bind(repo.to_string())
            .fetch_optional(&mut *tx)
            .await?;
        match row {
            None => {
                sqlx::query("INSERT INTO project_check_plans (repository_id, detected_plan, updated_by, updated_at) VALUES (?,?,'detection',?)")
                    .bind(repo.to_string())
                    .bind(&new)
                    .bind(ts(now))
                    .execute(&mut *tx)
                    .await?;
            }
            Some(r) => {
                let old: CheckPlan =
                    parse("detected plan", &r.try_get::<String, _>("detected_plan")?)?;
                let owner: Option<String> = r.try_get("owner_plan")?;
                let was_differing = r.try_get::<i64, _>("detected_differs")? == 1;
                let differs = owner.is_some() && (was_differing || old != *plan);
                sqlx::query("UPDATE project_check_plans SET detected_plan=?, detected_differs=?, revision=revision+1, updated_by='detection', updated_at=? WHERE repository_id=?")
                    .bind(&new)
                    .bind(i64::from(differs))
                    .bind(ts(now))
                    .bind(repo.to_string())
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tx.commit().await?;
        self.plan(repo)
            .await?
            .ok_or_else(|| ProjectKitError::NotFound(format!("check plan of {repo}")))
    }

    /// Store the owner's edited plan. `expected_revision` must be the revision
    /// the edit started from, so a concurrent change is not overwritten.
    pub async fn save_owner_plan(
        &self,
        repo: RepositoryId,
        plan: &CheckPlan,
        expected_revision: i64,
        by: &str,
        now: DateTime<Utc>,
    ) -> KitResult<PlanRecord> {
        plan.validate()?;
        if by.trim().is_empty() {
            return Err(ProjectKitError::Invalid(
                "who edited the plan is required".into(),
            ));
        }
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let rev: Option<i64> =
            sqlx::query_scalar("SELECT revision FROM project_check_plans WHERE repository_id=?")
                .bind(repo.to_string())
                .fetch_optional(&mut *tx)
                .await?;
        match rev {
            None => {
                return Err(ProjectKitError::NotFound(format!(
                    "check plan of {repo}; detect the project first"
                )));
            }
            Some(r) if r != expected_revision => {
                return Err(ProjectKitError::Conflict(format!(
                    "the plan changed since it was opened (revision {r}, edit started from {expected_revision}); reload it"
                )));
            }
            Some(_) => {}
        }
        sqlx::query("UPDATE project_check_plans SET owner_plan=?, detected_differs=0, revision=revision+1, updated_by=?, updated_at=? WHERE repository_id=?")
            .bind(json(plan)?)
            .bind(by)
            .bind(ts(now))
            .bind(repo.to_string())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.plan(repo)
            .await?
            .ok_or_else(|| ProjectKitError::NotFound(format!("check plan of {repo}")))
    }

    /// Drop the owner's edit; the detected plan takes effect again.
    pub async fn reset_plan(
        &self,
        repo: RepositoryId,
        by: &str,
        now: DateTime<Utc>,
    ) -> KitResult<PlanRecord> {
        let done = sqlx::query("UPDATE project_check_plans SET owner_plan=NULL, detected_differs=0, revision=revision+1, updated_by=?, updated_at=? WHERE repository_id=?")
            .bind(by)
            .bind(ts(now))
            .bind(repo.to_string())
            .execute(&self.pool)
            .await?;
        if done.rows_affected() == 0 {
            return Err(ProjectKitError::NotFound(format!("check plan of {repo}")));
        }
        self.plan(repo)
            .await?
            .ok_or_else(|| ProjectKitError::NotFound(format!("check plan of {repo}")))
    }

    pub async fn plan(&self, repo: RepositoryId) -> KitResult<Option<PlanRecord>> {
        let row = sqlx::query("SELECT detected_plan, owner_plan, detected_differs, revision, updated_by, updated_at FROM project_check_plans WHERE repository_id=?")
            .bind(repo.to_string())
            .fetch_optional(&self.pool)
            .await?;
        let Some(r) = row else { return Ok(None) };
        let detected: CheckPlan =
            parse("detected plan", &r.try_get::<String, _>("detected_plan")?)?;
        let owner: Option<CheckPlan> = r
            .try_get::<Option<String>, _>("owner_plan")?
            .map(|s| parse("owner plan", &s))
            .transpose()?;
        Ok(Some(PlanRecord {
            owner_edited: owner.is_some(),
            effective: owner.unwrap_or_else(|| detected.clone()),
            detected,
            detected_differs: r.try_get::<i64, _>("detected_differs")? == 1,
            revision: r.try_get("revision")?,
            updated_by: r.try_get("updated_by")?,
            updated_at: parse_ts(&r.try_get::<String, _>("updated_at")?)?,
        }))
    }

    pub async fn build_settings(&self, repo: RepositoryId) -> KitResult<BuildSettings> {
        let row = sqlx::query("SELECT target_dir, max_parallel_builds, min_free_disk_gb FROM project_build_settings WHERE repository_id=?")
            .bind(repo.to_string())
            .fetch_optional(&self.pool)
            .await?;
        let Some(r) = row else {
            return Ok(BuildSettings::default());
        };
        let count = |v: i64, what: &str| {
            u32::try_from(v)
                .map_err(|_| ProjectKitError::from(StorageError::Corrupt(format!("{what} {v}"))))
        };
        Ok(BuildSettings {
            target_dir: r
                .try_get::<Option<String>, _>("target_dir")?
                .map(PathBuf::from),
            max_parallel_builds: count(r.try_get("max_parallel_builds")?, "max_parallel_builds")?,
            min_free_disk_gb: count(r.try_get("min_free_disk_gb")?, "min_free_disk_gb")?,
        })
    }

    pub async fn set_build_settings(
        &self,
        repo: RepositoryId,
        s: &BuildSettings,
        by: &str,
        now: DateTime<Utc>,
    ) -> KitResult<()> {
        s.validate()?;
        sqlx::query(
            "INSERT INTO project_build_settings (repository_id, target_dir, max_parallel_builds, min_free_disk_gb, updated_by, updated_at) VALUES (?,?,?,?,?,?) \
             ON CONFLICT(repository_id) DO UPDATE SET target_dir=excluded.target_dir, max_parallel_builds=excluded.max_parallel_builds, \
             min_free_disk_gb=excluded.min_free_disk_gb, updated_by=excluded.updated_by, updated_at=excluded.updated_at",
        )
        .bind(repo.to_string())
        .bind(s.target_dir.as_ref().map(|p| p.display().to_string()))
        .bind(i64::from(s.max_parallel_builds))
        .bind(i64::from(s.min_free_disk_gb))
        .bind(by)
        .bind(ts(now))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Append a check a run executed. Returns its sequence number in the run.
    pub async fn record_check(
        &self,
        run: RunId,
        repo: RepositoryId,
        c: &RecordedCheck,
        now: DateTime<Utc>,
    ) -> KitResult<i64> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let seq: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM project_check_results WHERE run_id=?",
        )
        .bind(run.to_string())
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query("INSERT INTO project_check_results (run_id, seq, repository_id, step_id, command, status, exit_code, duration_ms, detail, recorded_at) VALUES (?,?,?,?,?,?,?,?,?,?)")
            .bind(run.to_string())
            .bind(seq)
            .bind(repo.to_string())
            .bind(&c.step_id)
            .bind(&c.command)
            .bind(c.status.as_str())
            .bind(c.exit_code.map(i64::from))
            .bind(c.duration_ms.map(|d| i64::try_from(d).unwrap_or(i64::MAX)))
            .bind(&c.detail)
            .bind(ts(now))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(seq)
    }

    /// The checks a run recorded, in order. For a step run several times,
    /// only its latest result is kept.
    pub async fn checks_for_run(&self, run: RunId) -> KitResult<Vec<RecordedCheck>> {
        let rows = sqlx::query("SELECT step_id, command, status, exit_code, duration_ms, detail FROM project_check_results WHERE run_id=? ORDER BY seq")
            .bind(run.to_string())
            .fetch_all(&self.pool)
            .await?;
        let mut out: Vec<RecordedCheck> = Vec::new();
        for r in rows {
            let status: String = r.try_get("status")?;
            let c = RecordedCheck {
                step_id: r.try_get("step_id")?,
                command: r.try_get("command")?,
                status: CheckStatus::parse(&status)
                    .ok_or_else(|| StorageError::Corrupt(format!("check status {status:?}")))?,
                exit_code: r
                    .try_get::<Option<i64>, _>("exit_code")?
                    .map(|c| i32::try_from(c).unwrap_or(i32::MIN)),
                duration_ms: r
                    .try_get::<Option<i64>, _>("duration_ms")?
                    .map(|d| u64::try_from(d).unwrap_or(0)),
                detail: r.try_get("detail")?,
            };
            out.retain(|x| x.step_id != c.step_id);
            out.push(c);
        }
        Ok(out)
    }
}
