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
//! * Claude Code also gives an estimate of its own (`total_cost_usd`), kept
//!   and shown as its own. Neither figure is spending: nothing here reaches
//!   `model_usage`, which budgets and analytics read.

use aai_core::CoreResult;
use aai_core::id::{RunId, TaskId};
use aai_extagent::{ExternalRunReport, ModelTokens, OutputFormat};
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
    /// Claude Code's own estimate, as it gave it. Not what the owner was
    /// billed. `None` when it gave none, and for every other CLI.
    pub cli_estimate_usd: Option<f64>,
    /// The tokens per model; empty when the CLI did not report them so.
    pub models: Vec<ModelTokens>,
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

/// The list-price estimate over every model of a launch. `None` as soon as
/// one of them has none: a partial sum would read low.
async fn list_price_total(
    catalog: &CatalogStore,
    provider: Option<ProviderKind>,
    parts: &[ModelTokens],
) -> CoreResult<Option<f64>> {
    let Some(provider) = provider.filter(|_| !parts.is_empty()) else {
        return Ok(None);
    };
    let mut usd = 0.0;
    for m in parts {
        let price = catalog
            .list_price(provider, &m.model)
            .await
            .map_err(crate::catalog::catalog_err)?;
        let part = price.and_then(|p| {
            list_price_estimate(
                &p,
                m.input_tokens,
                m.output_tokens,
                m.cache_read_tokens,
                m.cache_write_tokens,
            )
        });
        match part {
            Some(part) => usd += part,
            None => return Ok(None),
        }
    }
    Ok(Some(usd))
}

/// What Claude Code itself says the run would cost. Only its output format
/// documents such a figure, so no other CLI's number is taken for one.
fn own_estimate(report: &ExternalRunReport, provider: Option<ProviderKind>) -> Option<f64> {
    match provider {
        Some(ProviderKind::Anthropic) => report
            .usage
            .as_ref()?
            .cost_usd
            .and_then(aai_extagent::sane_estimate),
        _ => None,
    }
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

    /// The latest run of `task` in which an outside agent was launched.
    pub async fn last_cli_run(&self, task: TaskId) -> CoreResult<Option<RunId>> {
        let run: Option<String> = sqlx::query_scalar(
            "SELECT u.run_id FROM ext_run_usage u JOIN agent_runs r ON r.id = u.run_id \
             WHERE r.task_id = ? ORDER BY u.at DESC LIMIT 1",
        )
        .bind(task.to_string())
        .fetch_optional(self.db.pool())
        .await
        .map_err(aai_storage::StorageError::from)?;
        run.map(|r| r.parse())
            .transpose()
            .map_err(|e| aai_core::CoreError::Internal(format!("run id: {e}")))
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
        let estimate = own_estimate(report, provider);
        let id = aai_core::id::EventId::new().to_string();
        let count = |n: Option<u64>| n.map(|n| i64::try_from(n).unwrap_or(i64::MAX));
        let provider = provider
            .map(|p| serde_json::to_value(p).map(|v| v.as_str().unwrap_or_default().to_string()))
            .transpose()
            .map_err(|e| aai_core::CoreError::Internal(e.to_string()))?;
        let storage = aai_storage::StorageError::from;
        let mut tx = self.db.pool().begin().await.map_err(storage)?;
        sqlx::query(
            "INSERT INTO ext_run_usage (id, run_id, agent_id, model_id, price_provider, input_tokens, output_tokens,
             cache_read_tokens, cache_write_tokens, duration_ms, at, cli_estimate_usd) VALUES (?,?,?,?,?,?,?,?,?,?,?,?)",
        )
        .bind(&id)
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
        .bind(estimate)
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
        // Names that are the same after cutting share one row, so a clash
        // never costs the launch its whole usage row.
        for m in &aai_extagent::merge_models(u.models) {
            sqlx::query(
                "INSERT INTO ext_run_model_usage (usage_id, model_id, input_tokens, output_tokens,
                 cache_read_tokens, cache_write_tokens) VALUES (?,?,?,?,?,?)",
            )
            .bind(&id)
            .bind(&m.model)
            .bind(count(m.input_tokens))
            .bind(count(m.output_tokens))
            .bind(count(m.cache_read_tokens))
            .bind(count(m.cache_write_tokens))
            .execute(&mut *tx)
            .await
            .map_err(storage)?;
        }
        tx.commit().await.map_err(storage)?;
        Ok(())
    }

    async fn cli_launches(
        &self,
        run: RunId,
        catalog: &CatalogStore,
    ) -> CoreResult<Vec<CliLaunchUsage>> {
        let rows = sqlx::query(
            "SELECT id, agent_id, model_id, price_provider, input_tokens, output_tokens, cache_read_tokens,
                    cache_write_tokens, duration_ms, at, cli_estimate_usd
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
            let (input, output) = (n("input_tokens"), n("output_tokens"));
            let (cache_read, cache_write) = (n("cache_read_tokens"), n("cache_write_tokens"));
            let models = self.launch_models(r.get("id")).await?;
            // A launch on several models is priced model by model; one that
            // reported only a total, by its one model.
            let total = model_id.clone().map(|model| ModelTokens {
                model,
                input_tokens: input,
                output_tokens: output,
                cache_read_tokens: cache_read,
                cache_write_tokens: cache_write,
            });
            let parts = match (models.as_slice(), &total) {
                ([], Some(t)) => std::slice::from_ref(t),
                (m, _) => m,
            };
            out.push(CliLaunchUsage {
                at: parse_ts(r.get("at"))?,
                agent_id: r.get("agent_id"),
                api_list_price_usd: list_price_total(catalog, provider, parts).await?,
                cli_estimate_usd: r.get("cli_estimate_usd"),
                models,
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

    async fn launch_models(&self, usage_id: &str) -> CoreResult<Vec<ModelTokens>> {
        let rows = sqlx::query(
            "SELECT model_id, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens
             FROM ext_run_model_usage WHERE usage_id = ? ORDER BY model_id",
        )
        .bind(usage_id)
        .fetch_all(self.db.pool())
        .await
        .map_err(aai_storage::StorageError::from)?;
        Ok(rows
            .iter()
            .map(|r| {
                let n = |col: &str| r.get::<Option<i64>, _>(col).map(|n| n.max(0) as u64);
                ModelTokens {
                    model: r.get("model_id"),
                    input_tokens: n("input_tokens"),
                    output_tokens: n("output_tokens"),
                    cache_read_tokens: n("cache_read_tokens"),
                    cache_write_tokens: n("cache_write_tokens"),
                }
            })
            .collect())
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

    fn tokens(model: &str, cache_write: Option<u64>) -> ModelTokens {
        ModelTokens {
            model: model.into(),
            input_tokens: Some(1_000_000),
            output_tokens: Some(0),
            cache_read_tokens: None,
            cache_write_tokens: cache_write,
        }
    }

    fn report(cost: Option<f64>, models: Vec<ModelTokens>) -> ExternalRunReport {
        ExternalRunReport {
            denials: vec![],
            declined: 0,
            no_change_allowed: false,
            agent_id: "claude-code".into(),
            cli_version: None,
            exit_code: Some(0),
            timed_out: false,
            duration: std::time::Duration::from_secs(1),
            events: vec![],
            final_text: None,
            final_is_error: false,
            turn_ended: false,
            usage: Some(aai_extagent::Usage {
                input_tokens: Some(2_000_000),
                output_tokens: Some(0),
                cost_usd: cost,
                models,
                ..Default::default()
            }),
            usage_windows: vec![],
            handover: None,
            stdout_truncated: false,
            stderr_tail: String::new(),
            change_set: aai_extagent::ChangeSet {
                files: vec![],
                diff: String::new(),
                diff_truncated: false,
            },
            warnings: vec![],
            fenced_summary: String::new(),
        }
    }

    #[tokio::test]
    async fn a_launch_keeps_the_own_estimate_and_each_model_apart_from_spend() {
        let dir = tempfile::tempdir().unwrap();
        let core = crate::AppCore::open_in_memory_at(&dir.path().join("ws"))
            .await
            .unwrap();
        let now = Utc::now();
        let run = aai_runtime::Run {
            id: RunId::new(),
            employee_id: aai_core::id::EmployeeId::new(),
            company_id: None,
            task_id: None,
            status: aai_runtime::AgentStatus::Completed,
            objective: "x".into(),
            state: aai_runtime::RunState::default(),
            created_at: now,
            updated_at: now,
            finished_at: None,
        };
        aai_runtime::RunStore::new(&core.db)
            .insert(&run)
            .await
            .unwrap();
        let scope = aai_models::Scope::provider_wide(ProviderKind::Anthropic);
        for model in ["a", "b"] {
            let manual = aai_models::ManualModel {
                model_id: model.into(),
                display_name: None,
                context_window: None,
                max_output_tokens: None,
                capabilities: vec![],
            };
            core.catalog.add_manual(scope, &manual).await.unwrap();
            let price = aai_models::PriceInput {
                input_per_mtok: 3.0,
                output_per_mtok: 15.0,
                cached_input_per_mtok: None,
                currency: "USD".into(),
                source_url: None,
                as_of: None,
            };
            core.catalog
                .set_price(&aai_models::ModelKey::new(scope, model), Some(&price))
                .await
                .unwrap();
        }
        let store = RunTraceStore::new(core.db.clone());
        let claude = Some(ProviderKind::Anthropic);
        let both = vec![tokens("a", None), tokens("b", None)];
        let cached = vec![tokens("a", None), tokens("b", Some(9))];
        for (r, provider) in [
            (report(Some(0.42), both.clone()), claude),
            (report(Some(0.42), cached.clone()), claude),
            (report(None, vec![]), claude),
            // Another CLI's figure is not documented, so it is not taken.
            (report(Some(0.42), vec![]), None),
        ] {
            store.record_cli(run.id, &r, provider).await.unwrap();
        }
        let trace = store
            .trace(run.id, core.gateway.usage(), &[], &core.catalog)
            .await
            .unwrap();
        let seen: Vec<_> = trace
            .cli_launches
            .iter()
            .map(|l| (l.cli_estimate_usd, l.api_list_price_usd, l.models.clone()))
            .collect();
        for expected in [
            (Some(0.42), Some(6.0), both),
            (Some(0.42), None, cached),
            (None, None, vec![]),
        ] {
            assert!(seen.contains(&expected), "{expected:?} in {seen:?}");
        }
        assert_eq!(seen.iter().filter(|s| s.0.is_none()).count(), 2);
        // Budgets and analytics read `model_usage`: nothing is added there.
        assert!(trace.model_requests.is_empty());
        let spent: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM model_usage")
            .fetch_one(core.db.pool())
            .await
            .unwrap();
        assert_eq!(spent, 0);
    }

    #[tokio::test]
    async fn names_that_clash_after_cutting_share_one_row_and_absurd_figures_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let core = crate::AppCore::open_in_memory_at(&dir.path().join("ws"))
            .await
            .unwrap();
        let now = Utc::now();
        let run = aai_runtime::Run {
            id: RunId::new(),
            employee_id: aai_core::id::EmployeeId::new(),
            company_id: None,
            task_id: None,
            status: aai_runtime::AgentStatus::Completed,
            objective: "x".into(),
            state: aai_runtime::RunState::default(),
            created_at: now,
            updated_at: now,
            finished_at: None,
        };
        aai_runtime::RunStore::new(&core.db)
            .insert(&run)
            .await
            .unwrap();
        let store = RunTraceStore::new(core.db.clone());
        let long = "m".repeat(aai_extagent::MAX_MODEL_NAME);
        // Not cut by the parser here: the store must still not lose the row.
        let clash = vec![
            tokens(&format!("{long}x"), None),
            tokens(&format!("{long}y"), None),
        ];
        let claude = Some(ProviderKind::Anthropic);
        store
            .record_cli(run.id, &report(Some(1e308), clash), claude)
            .await
            .unwrap();
        let trace = store
            .trace(run.id, core.gateway.usage(), &[], &core.catalog)
            .await
            .unwrap();
        let [launch] = trace.cli_launches.as_slice() else {
            panic!("one launch: {:?}", trace.cli_launches.len());
        };
        assert_eq!(launch.cli_estimate_usd, None);
        assert_eq!(launch.models.len(), 1);
        assert_eq!(launch.models[0].model, long);
        assert_eq!(launch.models[0].input_tokens, Some(2_000_000));
    }
}
