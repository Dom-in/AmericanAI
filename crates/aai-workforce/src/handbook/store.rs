//! The versions of each company's handbook (migration
//! `0078_company_handbook.sql`). Append-only: a save adds a version, nothing
//! is updated in place.

use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

/// The longest handbook, in characters. The whole handbook goes into every
/// run, so it is kept to a size that leaves room for the work (about 3,000
/// tokens).
pub const HANDBOOK_MAX_CHARS: usize = 12_000;

/// The longest change note, in characters.
pub const HANDBOOK_NOTE_MAX_CHARS: usize = 200;

/// One saved version of a company's handbook.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandbookVersion {
    pub company_id: CompanyId,
    /// 1 for the first save, then one more per save.
    pub version: u32,
    /// Empty when this save cleared the handbook.
    pub body: String,
    pub note: Option<String>,
    /// Who saved it, for the history.
    pub author: String,
    pub created_at: DateTime<Utc>,
}

/// A new version to save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandbookEdit {
    pub body: String,
    pub note: Option<String>,
    pub author: String,
    /// The version the edit was made from (`None`: there was none yet). The
    /// save is refused when another version has been saved since, so two
    /// edits never silently overwrite each other.
    pub base_version: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct HandbookStore {
    pool: SqlitePool,
}

fn internal(e: impl std::fmt::Display) -> CoreError {
    CoreError::Internal(format!("handbook store: {e}"))
}

/// The body as stored: Unix line endings, no trailing whitespace.
pub fn normalise_body(body: &str) -> String {
    body.replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim_end()
        .to_string()
}

fn from_row(row: &SqliteRow) -> CoreResult<HandbookVersion> {
    let company: String = row.try_get("company_id").map_err(internal)?;
    let version: i64 = row.try_get("version").map_err(internal)?;
    let created: String = row.try_get("created_at").map_err(internal)?;
    Ok(HandbookVersion {
        company_id: company.parse().map_err(internal)?,
        version: u32::try_from(version).map_err(internal)?,
        body: row.try_get("body").map_err(internal)?,
        note: row.try_get("note").map_err(internal)?,
        author: row.try_get("author").map_err(internal)?,
        created_at: DateTime::parse_from_rfc3339(&created)
            .map_err(internal)?
            .with_timezone(&Utc),
    })
}

impl HandbookStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// The latest version, if the handbook was ever saved.
    pub async fn current(&self, company: CompanyId) -> CoreResult<Option<HandbookVersion>> {
        sqlx::query(
            "SELECT company_id, version, body, note, author, created_at FROM company_handbook_versions
             WHERE company_id = ? ORDER BY version DESC LIMIT 1",
        )
        .bind(company.to_string())
        .fetch_optional(&self.pool)
        .await
        .map_err(internal)?
        .map(|r| from_row(&r))
        .transpose()
    }

    /// Every version, newest first.
    pub async fn history(&self, company: CompanyId) -> CoreResult<Vec<HandbookVersion>> {
        sqlx::query(
            "SELECT company_id, version, body, note, author, created_at FROM company_handbook_versions
             WHERE company_id = ? ORDER BY version DESC",
        )
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(internal)?
        .iter()
        .map(from_row)
        .collect()
    }

    /// Check an edit without saving it: size limits and the base version.
    /// Returns the normalised body and note.
    pub async fn check(
        &self,
        company: CompanyId,
        edit: &HandbookEdit,
    ) -> CoreResult<(String, Option<String>)> {
        let body = normalise_body(&edit.body);
        let chars = body.chars().count();
        if chars > HANDBOOK_MAX_CHARS {
            return Err(CoreError::Invalid(format!(
                "the handbook is {chars} characters long; the limit is {HANDBOOK_MAX_CHARS}"
            )));
        }
        let note = edit
            .note
            .as_deref()
            .map(|n| n.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|n| !n.is_empty());
        if note
            .as_ref()
            .is_some_and(|n| n.chars().count() > HANDBOOK_NOTE_MAX_CHARS)
        {
            return Err(CoreError::Invalid(format!(
                "the change note is longer than {HANDBOOK_NOTE_MAX_CHARS} characters"
            )));
        }
        let latest = self.current(company).await?;
        let latest_version = latest.as_ref().map(|v| v.version);
        if latest_version != edit.base_version {
            return Err(CoreError::Conflict(match latest_version {
                Some(v) => format!(
                    "the handbook was changed since you opened it (it is now version {v}); reload it and edit again"
                ),
                None => "the handbook you edited no longer exists; reload it and edit again".into(),
            }));
        }
        if latest.is_some_and(|l| l.body == body) {
            return Err(CoreError::Invalid(
                "nothing changed: the handbook already says exactly this".into(),
            ));
        }
        Ok((body, note))
    }

    /// Save `edit` as the next version. See [`Self::check`] for what is refused.
    pub async fn save(
        &self,
        company: CompanyId,
        edit: HandbookEdit,
    ) -> CoreResult<HandbookVersion> {
        let (body, note) = self.check(company, &edit).await?;
        let version = edit.base_version.unwrap_or(0) + 1;
        let saved = HandbookVersion {
            company_id: company,
            version,
            body,
            note,
            author: edit.author,
            created_at: Utc::now(),
        };
        // `UNIQUE (company_id, version)` refuses a concurrent save of the same
        // base version, so only one of two racing edits gets in.
        let inserted = sqlx::query(
            "INSERT INTO company_handbook_versions (id, company_id, version, body, note, author, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(company.to_string())
        .bind(i64::from(version))
        .bind(&saved.body)
        .bind(&saved.note)
        .bind(&saved.author)
        .bind(saved.created_at.to_rfc3339())
        .execute(&self.pool)
        .await;
        match inserted {
            Ok(_) => Ok(saved),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Err(CoreError::Conflict(
                "someone else saved the handbook at the same moment; reload it and edit again"
                    .into(),
            )),
            Err(e) => Err(internal(e)),
        }
    }
}
