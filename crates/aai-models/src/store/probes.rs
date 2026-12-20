//! Stored probe results (`model_probes`, migration 0065), per account and
//! exact model id. Older runs of the same model are kept up to
//! [`KEEP_PER_MODEL`] so the owner can compare after a re-quantisation.

use super::CatalogStore;
use crate::codec::{enum_str, model_id as clean_model_id, parse_enum};
use crate::error::Result;
use crate::probe::{ProbeChecks, Verdict};
use aai_core::id::AccountId;
use aai_gateway::ProviderKind;
use aai_storage::{StorageError, ts};
use serde::{Deserialize, Serialize};
use sqlx::Row;

pub const KEEP_PER_MODEL: i64 = 10;

/// One stored probe run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProbeReport {
    pub id: i64,
    pub account_id: AccountId,
    pub provider: ProviderKind,
    pub model_id: String,
    #[serde(flatten)]
    pub checks: ProbeChecks,
}

impl ProbeReport {
    /// The model answered the tool round trip wrongly. An `Error` (no usable
    /// answer) is not a failure of the model.
    pub fn failed_tools(&self) -> bool {
        self.checks.tools.verdict == Verdict::Failed
    }
}

impl CatalogStore {
    /// Store one run and prune older runs of the same model.
    pub async fn record_probe(
        &self,
        account_id: AccountId,
        provider: ProviderKind,
        model_id: &str,
        checks: &ProbeChecks,
    ) -> Result<ProbeReport> {
        let model_id = clean_model_id(model_id)?;
        let report = serde_json::to_string(checks)?;
        let mut tx = self.begin_immediate().await?;
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO model_probes (account_id, provider, model_id, started_at, finished_at, tools,
                structured_output, context_bound, context_passed, context_failed_at, tokens_per_sec, report)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(account_id.to_string())
        .bind(enum_str(&provider)?)
        .bind(&model_id)
        .bind(ts(checks.started_at))
        .bind(ts(checks.finished_at))
        .bind(enum_str(&checks.tools.verdict)?)
        .bind(enum_str(&checks.structured_output.verdict)?)
        .bind(i64::from(checks.context.bound))
        .bind(checks.context.passed_tokens.map(i64::from))
        .bind(checks.context.failed_at.map(i64::from))
        .bind(checks.speed.tokens_per_sec)
        .bind(&report)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM model_probes WHERE account_id = ? AND model_id = ? AND id NOT IN (
                SELECT id FROM model_probes WHERE account_id = ? AND model_id = ? ORDER BY id DESC LIMIT ?)",
        )
        .bind(account_id.to_string())
        .bind(&model_id)
        .bind(account_id.to_string())
        .bind(&model_id)
        .bind(KEEP_PER_MODEL)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(ProbeReport {
            id,
            account_id,
            provider,
            model_id,
            checks: checks.clone(),
        })
    }

    /// The latest run of every probed model, newest first.
    pub async fn latest_probes(&self) -> Result<Vec<ProbeReport>> {
        let rows = sqlx::query(
            "SELECT p.id, p.account_id, p.provider, p.model_id, p.tools, p.structured_output, p.report
             FROM model_probes p
             WHERE p.id = (SELECT MAX(q.id) FROM model_probes q
                           WHERE q.account_id = p.account_id AND q.model_id = p.model_id)
             ORDER BY p.id DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(report_from_row).collect()
    }

    /// The latest run for one model, if it was ever probed.
    pub async fn latest_probe(
        &self,
        account_id: AccountId,
        model_id: &str,
    ) -> Result<Option<ProbeReport>> {
        let row = sqlx::query(
            "SELECT id, account_id, provider, model_id, tools, structured_output, report
             FROM model_probes WHERE account_id = ? AND model_id = ? ORDER BY id DESC LIMIT 1",
        )
        .bind(account_id.to_string())
        .bind(model_id.trim())
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(report_from_row).transpose()
    }
}

fn report_from_row(r: &sqlx::sqlite::SqliteRow) -> Result<ProbeReport> {
    let account: String = r.try_get("account_id")?;
    let checks: ProbeChecks = serde_json::from_str(r.try_get("report")?)?;
    // The summary columns are written from the report; a mismatch is corruption.
    let tools: Verdict = parse_enum("tools", r.try_get("tools")?)?;
    let structured: Verdict = parse_enum("structured_output", r.try_get("structured_output")?)?;
    if tools != checks.tools.verdict || structured != checks.structured_output.verdict {
        return Err(StorageError::Corrupt("probe summary does not match its report".into()).into());
    }
    Ok(ProbeReport {
        id: r.try_get("id")?,
        account_id: account
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("account id {account:?}")))?,
        provider: parse_enum("provider", r.try_get("provider")?)?,
        model_id: r.try_get("model_id")?,
        checks,
    })
}
