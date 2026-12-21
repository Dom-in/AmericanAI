//! A company's hiring options (table `company_hiring_options`, migration
//! 0074): the agent profiles the owner added to it from the Marketplace.
//! Storage only; who may change them is checked by the caller (aai-app
//! `jobs::market`: a signed-in owner or admin, audited).

use crate::error::{JobsError, JobsResult};
use crate::market::WithheldTool;
use aai_core::id::{CompanyId, EmployeeId};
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

/// The exact approved package file a library profile was made from. It is kept
/// in the profile's `cloned_from` as `package:<id>@<version>#<hash>:<path>`
/// (copies of the profile keep it too, see `JobLibrary::clone_profile`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageSource {
    pub package_id: String,
    pub version: String,
    /// The package's approved content hash when the profile was made.
    pub content_hash: String,
    pub path: String,
}

/// Recorded instead of a package id when an import did not say whether the
/// employee came from a package. No package can have this id, so nothing is
/// ever granted to it and the employee's runs get no website. The backup
/// crate's company import writes the same value.
pub const UNKNOWN_PACKAGE: &str = "unknown:import";

/// How a `cloned_from` that names a package starts.
pub const PACKAGE_SOURCE_PREFIX: &str = "package:";

impl PackageSource {
    pub fn parse(cloned_from: &str) -> Option<Self> {
        let rest = cloned_from.strip_prefix(PACKAGE_SOURCE_PREFIX)?;
        let (package_id, rest) = rest.split_once('@')?;
        let (version, rest) = rest.split_once('#')?;
        let (content_hash, path) = rest.split_once(':')?;
        Some(Self {
            package_id: package_id.to_string(),
            version: version.to_string(),
            content_hash: content_hash.to_string(),
            path: path.to_string(),
        })
    }
}

impl std::fmt::Display for PackageSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{PACKAGE_SOURCE_PREFIX}{}@{}#{}:{}",
            self.package_id, self.version, self.content_hash, self.path
        )
    }
}

/// One stored row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiringOptionRow {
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

/// `SELECT` of every [`Raw`] column, with a fixed tail (static SQL only).
macro_rules! select {
    ($tail:literal) => {
        concat!(
            "SELECT company_id, profile_id, origin, package_id, package_version, content_path, \
             content_hash, recommended_skills, tools_withheld, added_at \
             FROM company_hiring_options ",
            $tail
        )
    };
}

const INSERT: &str = "INSERT INTO company_hiring_options \
     (company_id, profile_id, origin, package_id, package_version, content_path, \
      content_hash, recommended_skills, tools_withheld, added_at, added_by, added_session) \
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
     ON CONFLICT (company_id, profile_id) DO NOTHING";

/// Other versions of the same package file in the same company.
const DROP_OTHER_VERSIONS: &str = "DELETE FROM company_hiring_options \
     WHERE company_id = ? AND package_id = ? AND content_path = ? AND profile_id <> ?";

fn corrupt(what: &str, e: impl std::fmt::Display) -> JobsError {
    JobsError::Corrupt(format!("hiring option {what}: {e}"))
}

fn decode(r: Raw) -> JobsResult<HiringOptionRow> {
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
    Ok(HiringOptionRow {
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

/// The `company_hiring_options` table.
#[derive(Clone)]
pub struct HiringOptions {
    pool: sqlx::SqlitePool,
}

impl HiringOptions {
    pub fn new(db: &Db) -> Self {
        Self {
            pool: db.pool().clone(),
        }
    }

    pub async fn all(&self) -> JobsResult<Vec<HiringOptionRow>> {
        let rows: Vec<Raw> = sqlx::query_as(select!("ORDER BY added_at, profile_id"))
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter().map(decode).collect()
    }

    pub async fn for_company(&self, company: CompanyId) -> JobsResult<Vec<HiringOptionRow>> {
        let rows: Vec<Raw> = sqlx::query_as(select!(
            "WHERE company_id = ? ORDER BY added_at, profile_id"
        ))
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(decode).collect()
    }

    pub async fn get(
        &self,
        company: CompanyId,
        profile_id: &str,
    ) -> JobsResult<Option<HiringOptionRow>> {
        let row: Option<Raw> = sqlx::query_as(select!("WHERE company_id = ? AND profile_id = ?"))
            .bind(company.to_string())
            .bind(profile_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(decode).transpose()
    }

    /// Insert unless the company already has this profile. A company has one
    /// option per package file: adding another version replaces the earlier
    /// one. Returns whether a row was written.
    pub async fn insert(
        &self,
        row: &HiringOptionRow,
        added_by: &str,
        added_session: &str,
    ) -> JobsResult<bool> {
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
            .map_err(|e| JobsError::Invalid(e.to_string()))?;
        let withheld = serde_json::to_string(&row.tools_withheld)
            .map_err(|e| JobsError::Invalid(e.to_string()))?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let (Some(pkg), Some(path)) = (pkg, path) {
            sqlx::query(DROP_OTHER_VERSIONS)
                .bind(row.company_id.to_string())
                .bind(pkg)
                .bind(path)
                .bind(&row.profile_id)
                .execute(&mut *tx)
                .await?;
        }
        let done = sqlx::query(INSERT)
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
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(done.rows_affected() == 1)
    }

    /// Record that `employee` was hired from a package's agent.
    pub async fn record_employee_source(
        &self,
        employee: EmployeeId,
        source: &PackageSource,
    ) -> JobsResult<()> {
        sqlx::query(
            "INSERT INTO employee_package_origins \
             (employee_id, package_id, package_version, content_path, content_hash, hired_at) \
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(employee.to_string())
        .bind(&source.package_id)
        .bind(&source.version)
        .bind(&source.path)
        .bind(&source.content_hash)
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Record that nobody knows whether `employee` came from a package: their
    /// runs then get no website (see [`UNKNOWN_PACKAGE`]).
    pub async fn record_unknown_source(&self, employee: EmployeeId) -> JobsResult<()> {
        self.record_employee_source(
            employee,
            &PackageSource {
                package_id: UNKNOWN_PACKAGE.into(),
                version: String::new(),
                path: String::new(),
                content_hash: String::new(),
            },
        )
        .await
    }

    /// Everything recorded about the package an employee was hired from.
    pub async fn employee_source(&self, employee: EmployeeId) -> JobsResult<Option<PackageSource>> {
        let row: Option<(String, String, String, String)> = sqlx::query_as(
            "SELECT package_id, package_version, content_path, content_hash \
             FROM employee_package_origins WHERE employee_id = ?",
        )
        .bind(employee.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(
            row.map(|(package_id, version, path, content_hash)| PackageSource {
                package_id,
                version,
                path,
                content_hash,
            }),
        )
    }

    /// The package an employee was hired from, if any.
    pub async fn employee_package(&self, employee: EmployeeId) -> JobsResult<Option<String>> {
        Ok(sqlx::query_scalar(
            "SELECT package_id FROM employee_package_origins WHERE employee_id = ?",
        )
        .bind(employee.to_string())
        .fetch_optional(&self.pool)
        .await?)
    }

    pub async fn delete(&self, company: CompanyId, profile_id: &str) -> JobsResult<bool> {
        let done = sqlx::query(
            "DELETE FROM company_hiring_options WHERE company_id = ? AND profile_id = ?",
        )
        .bind(company.to_string())
        .bind(profile_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_source_round_trips() {
        let s = PackageSource {
            package_id: "acme.agents".into(),
            version: "1.0.0+build.2".into(),
            content_hash: "ab12".into(),
            path: "agents/reviewer.json".into(),
        };
        assert_eq!(PackageSource::parse(&s.to_string()), Some(s));
        for other in [
            "builtin:qa_tester",
            "custom:1",
            "package:acme.agents@1.0.0:x",
        ] {
            assert_eq!(PackageSource::parse(other), None, "{other}");
        }
    }
}
