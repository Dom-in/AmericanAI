//! The job library: built-in profiles plus the owner's custom ones (table
//! `job_profiles`, migration 0043).
//!
//! Custom profiles are created, edited, cloned and deleted only by a person
//! signed in as owner or admin. Each change validates the profile; edits and
//! deletes name the version they were made against, so a stale screen cannot
//! overwrite a newer edit. Read-then-write steps run in one `BEGIN IMMEDIATE`
//! transaction.

use crate::builtin::{builtin_profile, builtin_profiles};
use crate::error::{JobsError, JobsResult};
use crate::matching::{ProfileMatch, matching_profiles_in};
use crate::profile::{JobProfile, JobSpec, ProfileOrigin, title_key, validate_spec};
use aai_security::{Actor, HumanActor, Role};
use aai_storage::{Db, ts};
use sqlx::SqlitePool;

pub const CUSTOM_PREFIX: &str = "custom:";

const SELECT_ALL: &str =
    "SELECT id, spec, cloned_from, version FROM job_profiles ORDER BY title_key, id";
const SELECT_ONE: &str = "SELECT id, spec, cloned_from, version FROM job_profiles WHERE id = ?";
const SELECT_VERSION: &str = "SELECT version FROM job_profiles WHERE id = ?";
const TITLE_TAKEN: &str = "SELECT id FROM job_profiles WHERE title_key = ? AND id <> ?";
const INSERT: &str = "INSERT INTO job_profiles \
    (id, title, title_key, spec, cloned_from, version, created_by, created_session, created_at, \
     updated_by, updated_session, updated_at) \
    VALUES (?, ?, ?, ?, ?, 1, ?, ?, ?, ?, ?, ?)";
const UPDATE: &str = "UPDATE job_profiles SET title = ?, title_key = ?, spec = ?, \
    version = version + 1, updated_by = ?, updated_session = ?, updated_at = ? WHERE id = ?";
const DELETE: &str = "DELETE FROM job_profiles WHERE id = ?";

/// Maximum attempts at a free "(copy N)" title when cloning without a title.
const COPY_TITLE_ATTEMPTS: u32 = 50;

type Row = (String, String, Option<String>, i64);

/// The person making a change, and the ids recorded for it.
fn editor(actor: &Actor) -> JobsResult<&HumanActor> {
    let Some(human) = actor.human() else {
        return Err(JobsError::PermissionDenied(
            "only a person signed in to the app can change job profiles".into(),
        ));
    };
    if !matches!(human.role(), Role::Owner | Role::Admin) {
        return Err(JobsError::PermissionDenied(format!(
            "a {} cannot change job profiles; ask the owner",
            human.role().as_str()
        )));
    }
    Ok(human)
}

fn decode(row: Row) -> JobsResult<JobProfile> {
    let (id, spec, cloned_from, version) = row;
    let spec: JobSpec = serde_json::from_str(&spec)
        .map_err(|e| JobsError::Corrupt(format!("job profile {id}: {e}")))?;
    Ok(JobProfile {
        id,
        origin: ProfileOrigin::Custom,
        cloned_from,
        version,
        spec,
    })
}

fn encode(spec: &JobSpec) -> JobsResult<String> {
    serde_json::to_string(spec)
        .map_err(|e| JobsError::Invalid(format!("cannot store profile: {e}")))
}

/// A built-in profile already uses this title.
fn builtin_title_clash(key: &str) -> Option<String> {
    builtin_profiles()
        .into_iter()
        .find(|p| title_key(p.title()) == key)
        .map(|p| p.spec.title)
}

#[derive(Clone)]
pub struct JobLibrary {
    pool: SqlitePool,
}

impl JobLibrary {
    pub fn new(db: &Db) -> Self {
        Self {
            pool: db.pool().clone(),
        }
    }

    /// Every profile: built-in first (in their fixed order), then custom by title.
    pub async fn list(&self) -> JobsResult<Vec<JobProfile>> {
        let mut all = builtin_profiles();
        all.extend(self.custom().await?);
        Ok(all)
    }

    /// The owner's custom profiles, by title.
    pub async fn custom(&self) -> JobsResult<Vec<JobProfile>> {
        let rows: Vec<Row> = sqlx::query_as(SELECT_ALL).fetch_all(&self.pool).await?;
        rows.into_iter().map(decode).collect()
    }

    pub async fn get(&self, id: &str) -> JobsResult<JobProfile> {
        if let Some(p) = builtin_profile(id) {
            return Ok(p);
        }
        let row: Option<Row> = sqlx::query_as(SELECT_ONE)
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        match row {
            Some(row) => decode(row),
            None => Err(JobsError::NotFound(format!(
                "no job profile with id \"{id}\""
            ))),
        }
    }

    /// Rank every profile, custom ones included, for a task (see [`crate::matching`]).
    pub async fn matching(
        &self,
        task: &str,
        required_skills: &[String],
    ) -> JobsResult<Vec<ProfileMatch>> {
        Ok(matching_profiles_in(
            &self.list().await?,
            task,
            required_skills,
        ))
    }

    /// Create a custom profile.
    pub async fn create(&self, actor: &Actor, spec: JobSpec) -> JobsResult<JobProfile> {
        self.insert(actor, spec, None).await
    }

    /// Create a custom profile that records where it came from in
    /// `cloned_from` (a [`crate::PackageSource`] for an agent added from a
    /// marketplace package).
    pub async fn create_with_origin(
        &self,
        actor: &Actor,
        spec: JobSpec,
        origin: &str,
    ) -> JobsResult<JobProfile> {
        self.insert(actor, spec, Some(origin.to_string())).await
    }

    /// Copy a built-in or custom profile into a new custom one. Without a
    /// title the copy is called "<title> (copy)", "<title> (copy 2)", ...
    /// A copy of a package agent's profile still carries the package's text,
    /// so it keeps the package as its origin.
    pub async fn clone_profile(
        &self,
        actor: &Actor,
        source_id: &str,
        title: Option<&str>,
    ) -> JobsResult<JobProfile> {
        editor(actor)?;
        let source = self.get(source_id).await?;
        let mut spec = source.spec.clone();
        spec.title = match title.map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) => t.to_string(),
            None => self.free_copy_title(&source.spec.title).await?,
        };
        let origin = source
            .cloned_from
            .filter(|o| o.starts_with(crate::hiring::PACKAGE_SOURCE_PREFIX))
            .unwrap_or(source.id);
        self.insert(actor, spec, Some(origin)).await
    }

    async fn free_copy_title(&self, base: &str) -> JobsResult<String> {
        for n in 1..=COPY_TITLE_ATTEMPTS {
            let candidate = if n == 1 {
                format!("{base} (copy)")
            } else {
                format!("{base} (copy {n})")
            };
            let key = title_key(&candidate);
            let taken: Option<String> = sqlx::query_scalar(TITLE_TAKEN)
                .bind(&key)
                .bind("")
                .fetch_optional(&self.pool)
                .await?;
            if taken.is_none() && builtin_title_clash(&key).is_none() {
                return Ok(candidate);
            }
        }
        Err(JobsError::Conflict(format!(
            "too many copies of \"{base}\"; give the copy a title"
        )))
    }

    async fn insert(
        &self,
        actor: &Actor,
        spec: JobSpec,
        cloned_from: Option<String>,
    ) -> JobsResult<JobProfile> {
        let human = editor(actor)?;
        let spec = validate_spec(spec)?;
        let key = title_key(&spec.title);
        if let Some(t) = builtin_title_clash(&key) {
            return Err(JobsError::Conflict(format!(
                "\"{t}\" is a built-in job; clone it or choose another title"
            )));
        }
        let id = format!("{CUSTOM_PREFIX}{}", uuid::Uuid::now_v7());
        let body = encode(&spec)?;
        let now = ts(aai_core::now());
        let (user, session) = (human.user_id().to_string(), human.session_id().to_string());

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let taken: Option<String> = sqlx::query_scalar(TITLE_TAKEN)
            .bind(&key)
            .bind(&id)
            .fetch_optional(&mut *tx)
            .await?;
        if taken.is_some() {
            return Err(JobsError::Conflict(format!(
                "a job profile called \"{}\" already exists",
                spec.title
            )));
        }
        sqlx::query(INSERT)
            .bind(&id)
            .bind(&spec.title)
            .bind(&key)
            .bind(&body)
            .bind(&cloned_from)
            .bind(&user)
            .bind(&session)
            .bind(&now)
            .bind(&user)
            .bind(&session)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(JobProfile {
            id,
            origin: ProfileOrigin::Custom,
            cloned_from,
            version: 1,
            spec,
        })
    }

    /// Replace a custom profile's content. `expected_version` is the version
    /// the editor showed; a newer one in the database is a conflict.
    pub async fn update(
        &self,
        actor: &Actor,
        id: &str,
        expected_version: i64,
        spec: JobSpec,
    ) -> JobsResult<JobProfile> {
        let human = editor(actor)?;
        refuse_builtin(id, "edited")?;
        let spec = validate_spec(spec)?;
        let key = title_key(&spec.title);
        if let Some(t) = builtin_title_clash(&key) {
            return Err(JobsError::Conflict(format!(
                "\"{t}\" is a built-in job; choose another title"
            )));
        }
        let body = encode(&spec)?;
        let now = ts(aai_core::now());

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        check_version(&mut tx, id, expected_version).await?;
        let taken: Option<String> = sqlx::query_scalar(TITLE_TAKEN)
            .bind(&key)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
        if taken.is_some() {
            return Err(JobsError::Conflict(format!(
                "a job profile called \"{}\" already exists",
                spec.title
            )));
        }
        sqlx::query(UPDATE)
            .bind(&spec.title)
            .bind(&key)
            .bind(&body)
            .bind(human.user_id().to_string())
            .bind(human.session_id().to_string())
            .bind(&now)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        let row: Row = sqlx::query_as(SELECT_ONE)
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        decode(row)
    }

    /// Delete a custom profile. Employees hired from it keep their profile:
    /// a hire copies the profile's content.
    pub async fn delete(&self, actor: &Actor, id: &str, expected_version: i64) -> JobsResult<()> {
        editor(actor)?;
        refuse_builtin(id, "deleted")?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        check_version(&mut tx, id, expected_version).await?;
        sqlx::query(DELETE).bind(id).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }
}

fn refuse_builtin(id: &str, verb: &str) -> JobsResult<()> {
    if let Some(p) = builtin_profile(id) {
        return Err(JobsError::ReadOnly(format!(
            "the built-in \"{}\" profile cannot be {verb}; clone it to make your own version",
            p.spec.title
        )));
    }
    Ok(())
}

async fn check_version(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    id: &str,
    expected: i64,
) -> JobsResult<()> {
    let current: Option<i64> = sqlx::query_scalar(SELECT_VERSION)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?;
    match current {
        None => Err(JobsError::NotFound(format!(
            "no job profile with id \"{id}\""
        ))),
        Some(v) if v != expected => Err(JobsError::Conflict(format!(
            "the profile was changed since you opened it (version {v}, you edited version {expected}); reload and try again"
        ))),
        Some(_) => Ok(()),
    }
}
