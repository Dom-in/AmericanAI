//! The per-step trace of a run: tokens, time and cost for each step, only
//! as they were recorded.
//!
//! * Model steps come from the gateway's own `model_usage` rows (tagged with
//!   the run and step since migration 0080). Nothing is copied or guessed:
//!   a value the provider did not report stays `None`.
//! * External CLI launches come from what the CLI itself reported
//!   (`ext_run_usage`). Their dollar figure is only ever an estimate at the
//!   vendor's API list price from the model catalogue, never what the owner
//!   was billed, and it is left out when no price is recorded.

use aai_core::CoreResult;
use aai_core::id::RunId;
use aai_extagent::{ExternalRunReport, OutputFormat};
use aai_gateway::{ProviderKind, RunStepUsage};
use aai_models::{CatalogStore, PriceInfo};
use aai_runtime::Rewind;
use aai_storage::sqlx::{self, Row};
use aai_storage::{Db, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::Serialize;

/// One launch of an external CLI agent for a run, as the CLI reported it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CliLaunchUsage {
    pub at: DateTime<Utc>,
    pub agent_id: String,
    pub model_id: Option<String>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub duration_ms: u64,
    /// About this much at the vendor's API list price. Not what the owner
    /// was billed. `None` when the model, a needed token count or a needed
    /// price is not known.
    pub api_list_price_usd: Option<f64>,
}

/// Everything recorded about a run's steps.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RunTrace {
    /// Model requests, by step then time. A step can have several (a failed
    /// request, then the same step on another model).
    pub model_requests: Vec<RunStepUsage>,
    /// External CLI launches, oldest first.
    pub cli_launches: Vec<CliLaunchUsage>,
}

/// The vendor whose API price applies to a CLI's model, from the output
/// format the CLI speaks. Other formats name no vendor.
pub fn price_provider(format: OutputFormat) -> Option<ProviderKind> {
    match format {
        OutputFormat::ClaudeStreamJson => Some(ProviderKind::Anthropic),
        OutputFormat::GeminiStreamJson => Some(ProviderKind::Gemini),
        OutputFormat::PlainText | OutputFormat::JsonLines | OutputFormat::AgentClientProtocol => {
            None
        }
    }
}

/// The API list-price estimate for reported tokens. Every reported token
/// kind must have a price: an estimate that leaves some out would read low.
/// Cache writes have no price column, so a launch that reported any has no
/// estimate.
pub fn list_price_estimate(
    price: &PriceInfo,
    input: Option<u64>,
    output: Option<u64>,
    cache_read: Option<u64>,
    cache_write: Option<u64>,
) -> Option<f64> {
    let (input, output) = (input? as f64, output? as f64);
    let mut usd = (input * price.input_per_mtok + output * price.output_per_mtok) / 1e6;
    match cache_read {
        Some(n) if n > 0 => usd += n as f64 * price.cached_input_per_mtok? / 1e6,
        _ => {}
    }
    if cache_write.is_some_and(|n| n > 0) {
        return None;
    }
    Some(usd)
}

/// Drop requests for steps a later rewind cut off: they belong to the
/// archived branch, not to the steps that now carry the same numbers.
fn current_branch(mut rows: Vec<RunStepUsage>, rewinds: &[Rewind]) -> Vec<RunStepUsage> {
    rows.retain(|u| !rewinds.iter().any(|r| u.step > r.to_step && u.at <= r.at));
    rows
}

#[derive(Clone)]
pub struct RunTraceStore {
    db: Db,
}

impl RunTraceStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    /// Keep what one external launch reported. A launch that reported no
    /// usage at all is still kept, for its time.
    pub async fn record_cli(
        &self,
        run: RunId,
        report: &ExternalRunReport,
        provider: Option<ProviderKind>,
    ) -> CoreResult<()> {
        let u = report.usage.clone().unwrap_or_default();
        let count = |n: Option<u64>| n.map(|n| i64::try_from(n).unwrap_or(i64::MAX));
        let provider = provider
            .map(|p| serde_json::to_value(p).map(|v| v.as_str().unwrap_or_default().to_string()))
            .transpose()
            .map_err(|e| aai_core::CoreError::Internal(e.to_string()))?;
        sqlx::query(
            "INSERT INTO ext_run_usage (id, run_id, agent_id, model_id, price_provider, input_tokens, output_tokens,
             cache_read_tokens, cache_write_tokens, duration_ms, at) VALUES (?,?,?,?,?,?,?,?,?,?,?)",
        )
        .bind(aai_core::id::EventId::new().to_string())
        .bind(run.to_string())
        .bind(&report.agent_id)
        .bind(&u.model)
        .bind(provider)
        .bind(count(u.input_tokens))
        .bind(count(u.output_tokens))
        .bind(count(u.cache_read_tokens))
        .bind(count(u.cache_write_tokens))
        .bind(i64::try_from(report.duration.as_millis()).unwrap_or(i64::MAX))
        .bind(ts(aai_core::now()))
        .execute(self.db.pool())
        .await
        .map_err(aai_storage::StorageError::from)?;
        Ok(())
    }

    async fn cli_launches(
        &self,
        run: RunId,
        catalog: &CatalogStore,
    ) -> CoreResult<Vec<CliLaunchUsage>> {
        let rows = sqlx::query(
            "SELECT agent_id, model_id, price_provider, input_tokens, output_tokens, cache_read_tokens,
                    cache_write_tokens, duration_ms, at
             FROM ext_run_usage WHERE run_id = ? ORDER BY at, id",
        )
        .bind(run.to_string())
        .fetch_all(self.db.pool())
        .await
        .map_err(aai_storage::StorageError::from)?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let n = |col: &str| r.get::<Option<i64>, _>(col).map(|n| n.max(0) as u64);
            let model_id: Option<String> = r.get("model_id");
            let provider: Option<String> = r.get("price_provider");
            let provider: Option<ProviderKind> =
                provider.and_then(|p| serde_json::from_value(serde_json::Value::String(p)).ok());
            let price = match (provider, &model_id) {
                (Some(p), Some(m)) => catalog
                    .list_price(p, m)
                    .await
                    .map_err(crate::catalog::catalog_err)?,
                _ => None,
            };
            let (input, output) = (n("input_tokens"), n("output_tokens"));
            let (cache_read, cache_write) = (n("cache_read_tokens"), n("cache_write_tokens"));
            out.push(CliLaunchUsage {
                at: parse_ts(r.get("at"))?,
                agent_id: r.get("agent_id"),
                api_list_price_usd: price
                    .and_then(|p| list_price_estimate(&p, input, output, cache_read, cache_write)),
                model_id,
                input_tokens: input,
                output_tokens: output,
                cache_read_tokens: cache_read,
                cache_write_tokens: cache_write,
                duration_ms: r.get::<i64, _>("duration_ms").max(0) as u64,
            });
        }
        Ok(out)
    }

    /// The trace of one run.
    pub async fn trace(
        &self,
        run: RunId,
        usage: &aai_gateway::usage::UsageRepo,
        rewinds: &[Rewind],
        catalog: &CatalogStore,
    ) -> CoreResult<RunTrace> {
        Ok(RunTrace {
            model_requests: current_branch(usage.for_run(run).await?, rewinds),
            cli_launches: self.cli_launches(run, catalog).await?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_models::Source;

    fn price(cached: Option<f64>) -> PriceInfo {
        PriceInfo {
            input_per_mtok: 3.0,
            output_per_mtok: 15.0,
            cached_input_per_mtok: cached,
            currency: "USD".into(),
            source: Source::Manual,
            source_url: None,
            as_of: Utc::now(),
        }
    }

    #[test]
    fn estimate_needs_every_reported_token_kind_priced() {
        let p = price(Some(0.3));
        let usd = list_price_estimate(&p, Some(1_000_000), Some(100_000), None, None).unwrap();
        assert!((usd - 4.5).abs() < 1e-9);
        let with_reads = list_price_estimate(&p, Some(0), Some(0), Some(1_000_000), None).unwrap();
        assert!((with_reads - 0.3).abs() < 1e-9);
        // Reads with no cached price, writes (never priced), missing counts.
        assert_eq!(
            list_price_estimate(&price(None), Some(1), Some(1), Some(5), None),
            None
        );
        assert_eq!(
            list_price_estimate(&p, Some(1), Some(1), None, Some(5)),
            None
        );
        assert_eq!(list_price_estimate(&p, None, Some(1), None, None), None);
        // Zero cache counts need no price.
        assert!(list_price_estimate(&price(None), Some(1), Some(1), Some(0), Some(0)).is_some());
    }

    #[test]
    fn only_formats_that_name_a_vendor_are_priced() {
        assert_eq!(
            price_provider(OutputFormat::ClaudeStreamJson),
            Some(ProviderKind::Anthropic)
        );
        assert_eq!(
            price_provider(OutputFormat::GeminiStreamJson),
            Some(ProviderKind::Gemini)
        );
        assert_eq!(price_provider(OutputFormat::JsonLines), None);
        assert_eq!(price_provider(OutputFormat::PlainText), None);
    }
}
