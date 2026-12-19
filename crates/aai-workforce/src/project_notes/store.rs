//! Which repository instruction files went into a run (migration
//! `0063_run_project_notes.sql`), for the run screen.

use aai_core::id::RunId;
use aai_core::{CoreError, CoreResult};
use aai_projectkit::{AgentFileUse, AgentNotes, RepoSkill};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

/// The project notes of one run, as last written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunProjectNotes {
    pub run_id: RunId,
    /// The checkout the files were read from.
    pub checkout: String,
    pub files: Vec<AgentFileUse>,
    pub skills: Vec<RepoSkill>,
    pub warnings: Vec<String>,
    pub truncated: bool,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct ProjectNotesStore {
    pool: SqlitePool,
}

fn internal(e: impl std::fmt::Display) -> CoreError {
    CoreError::Internal(format!("project notes store: {e}"))
}

impl ProjectNotesStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn save(&self, run: RunId, checkout: &str, notes: &AgentNotes) -> CoreResult<()> {
        sqlx::query(
            "INSERT INTO run_project_notes (run_id, checkout, files, skills, warnings, truncated, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(run_id) DO UPDATE SET checkout = excluded.checkout, files = excluded.files,
               skills = excluded.skills, warnings = excluded.warnings, truncated = excluded.truncated,
               updated_at = excluded.updated_at",
        )
        .bind(run.to_string())
        .bind(checkout)
        .bind(serde_json::to_string(&notes.files).map_err(internal)?)
        .bind(serde_json::to_string(&notes.skills).map_err(internal)?)
        .bind(serde_json::to_string(&notes.warnings).map_err(internal)?)
        .bind(notes.truncated)
        .bind(Utc::now().to_rfc3339())
        .execute(&self.pool)
        .await
        .map_err(internal)?;
        Ok(())
    }

    /// Forget the run's notes (the run no longer works in a checkout).
    pub async fn clear(&self, run: RunId) -> CoreResult<()> {
        sqlx::query("DELETE FROM run_project_notes WHERE run_id = ?")
            .bind(run.to_string())
            .execute(&self.pool)
            .await
            .map_err(internal)?;
        Ok(())
    }

    pub async fn get(&self, run: RunId) -> CoreResult<Option<RunProjectNotes>> {
        let Some(row) = sqlx::query(
            "SELECT checkout, files, skills, warnings, truncated, updated_at
             FROM run_project_notes WHERE run_id = ?",
        )
        .bind(run.to_string())
        .fetch_optional(&self.pool)
        .await
        .map_err(internal)?
        else {
            return Ok(None);
        };
        let json = |col: &str| -> CoreResult<String> { row.try_get(col).map_err(internal) };
        let updated: String = row.try_get("updated_at").map_err(internal)?;
        Ok(Some(RunProjectNotes {
            run_id: run,
            checkout: row.try_get("checkout").map_err(internal)?,
            files: serde_json::from_str(&json("files")?).map_err(internal)?,
            skills: serde_json::from_str(&json("skills")?).map_err(internal)?,
            warnings: serde_json::from_str(&json("warnings")?).map_err(internal)?,
            truncated: row.try_get("truncated").map_err(internal)?,
            updated_at: DateTime::parse_from_rfc3339(&updated)
                .map_err(internal)?
                .with_timezone(&Utc),
        }))
    }
}
