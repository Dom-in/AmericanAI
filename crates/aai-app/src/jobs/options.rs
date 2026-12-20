//! A company's hiring options (table `company_hiring_options`, migration
//! 0074): the agent profiles the owner added to it from the Marketplace.

use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};
use aai_jobs::WithheldTool;
use aai_storage::{Db, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Where a hiring option's profile came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HiringOrigin {
    BuiltIn,
    Package {
        package_id: String,
        version: String,
        path: String,
    },
}

/// One stored row.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OptionRow {
    pub company_id: CompanyId,
    pub profile_id: String,
    pub origin: HiringOrigin,
    pub content_hash: Option<String>,
    pub recommended_skills: Vec<String>,
    pub tools_withheld: Vec<WithheldTool>,
    pub added_at: DateTime<Utc>,
}

type Raw = (
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
    String,
    String,
);

const COLUMNS: &str = "company_id, profile_id, origin, package_id, package_version, content_path, \
     content_hash, recommended_skills, tools_withheld, added_at";

fn corrupt(what: &str, e: impl std::fmt::Display) -> CoreError {
    CoreError::Storage(format!("hiring option {what}: {e}"))
}

fn decode(r: Raw) -> CoreResult<OptionRow> {
    let (company, profile_id, origin, pkg, ver, path, hash, skills, withheld, at) = r;
    let company_id = company
        .parse::<CompanyId>()
        .map_err(|e| corrupt("company", e))?;
    let origin = match (origin.as_str(), pkg, ver, path) {
        ("builtin", _, _, _) => HiringOrigin::BuiltIn,
        ("package", Some(package_id), Some(version), Some(path)) => HiringOrigin::Package {
            package_id,
            version,
            path,
        },
        (o, ..) => return Err(corrupt("origin", o)),
    };
    Ok(OptionRow {
        company_id,
        profile_id,
        origin,
        content_hash: hash,
        recommended_skills: serde_json::from_str(&skills).map_err(|e| corrupt("skills", e))?,
        tools_withheld: serde_json::from_str(&withheld).map_err(|e| corrupt("tools", e))?,
        added_at: DateTime::parse_from_rfc3339(&at)
            .map_err(|e| corrupt("time", e))?
            .with_timezone(&Utc),
    })
}

pub(crate) async fn all(db: &Db) -> CoreResult<Vec<OptionRow>> {
    let rows: Vec<Raw> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM company_hiring_options ORDER BY added_at, profile_id"
    ))
    .fetch_all(db.pool())
    .await
    .map_err(|e| CoreError::Storage(e.to_string()))?;
    rows.into_iter().map(decode).collect()
}

pub(crate) async fn for_company(db: &Db, company: CompanyId) -> CoreResult<Vec<OptionRow>> {
    let rows: Vec<Raw> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM company_hiring_options WHERE company_id = ? ORDER BY added_at, profile_id"
    ))
    .bind(company.to_string())
    .fetch_all(db.pool())
    .await
    .map_err(|e| CoreError::Storage(e.to_string()))?;
    rows.into_iter().map(decode).collect()
}

pub(crate) async fn get(
    db: &Db,
    company: CompanyId,
    profile_id: &str,
) -> CoreResult<Option<OptionRow>> {
    let row: Option<Raw> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM company_hiring_options WHERE company_id = ? AND profile_id = ?"
    ))
    .bind(company.to_string())
    .bind(profile_id)
    .fetch_optional(db.pool())
    .await
    .map_err(|e| CoreError::Storage(e.to_string()))?;
    row.map(decode).transpose()
}

/// Insert unless the company already has this profile. Returns whether a
/// row was written.
pub(crate) async fn insert(
    db: &Db,
    row: &OptionRow,
    added_by: &str,
    added_session: &str,
) -> CoreResult<bool> {
    let (origin, pkg, ver, path) = match &row.origin {
        HiringOrigin::BuiltIn => ("builtin", None, None, None),
        HiringOrigin::Package {
            package_id,
            version,
            path,
        } => (
            "package",
            Some(package_id.as_str()),
            Some(version.as_str()),
            Some(path.as_str()),
        ),
    };
    let skills = serde_json::to_string(&row.recommended_skills)
        .map_err(|e| CoreError::Internal(e.to_string()))?;
    let withheld = serde_json::to_string(&row.tools_withheld)
        .map_err(|e| CoreError::Internal(e.to_string()))?;
    let done = sqlx::query(&format!(
        "INSERT INTO company_hiring_options ({COLUMNS}, added_by, added_session) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT (company_id, profile_id) DO NOTHING"
    ))
    .bind(row.company_id.to_string())
    .bind(&row.profile_id)
    .bind(origin)
    .bind(pkg)
    .bind(ver)
    .bind(path)
    .bind(&row.content_hash)
    .bind(skills)
    .bind(withheld)
    .bind(ts(row.added_at))
    .bind(added_by)
    .bind(added_session)
    .execute(db.pool())
    .await
    .map_err(|e| CoreError::Storage(e.to_string()))?;
    Ok(done.rows_affected() == 1)
}

pub(crate) async fn delete(db: &Db, company: CompanyId, profile_id: &str) -> CoreResult<bool> {
    let done =
        sqlx::query("DELETE FROM company_hiring_options WHERE company_id = ? AND profile_id = ?")
            .bind(company.to_string())
            .bind(profile_id)
            .execute(db.pool())
            .await
            .map_err(|e| CoreError::Storage(e.to_string()))?;
    Ok(done.rows_affected() > 0)
}
