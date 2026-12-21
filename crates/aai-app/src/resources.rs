//! AI Resources: every account and local model server as the workforce sees
//! it right now, plus the owner's default fallback order.
//!
//! Everything here is read from records: account health and cooldowns kept
//! by the gateway, `model_usage` rows written for every request, the open
//! runs in the run store, and the saved fallback order. Nothing is
//! estimated. In particular:
//!
//! - A limit is reported only where one is actually known. The gateway does
//!   not record providers' rate-limit headers (only `retry-after` on a
//!   refusal), so the one limit source today is the monthly budget the owner
//!   configured on an account. [`ResourcesOverview::rate_limit_headers_recorded`]
//!   says so explicitly, so screens never imply a provider quota.
//! - Cost is the sum of known costs; requests whose cost is unknown are
//!   counted separately and never treated as free.
//! - Access is either an API key (the provider bills the key's own plan), a
//!   server on this machine, an open endpoint, or the offline demo. This
//!   build has no subscription (sign-in based) access to any provider.

use crate::AppCore;
use aai_core::id::{AccountId, CompanyId, EmployeeId, RunId, TaskId};
use aai_core::{CoreError, CoreResult, Event, EventKind};
use aai_gateway::{
    AuthMethod, ChatRequest, Message, ProviderAccount, ProviderKind, ToolSpec, UsageGroup,
    UsageSummary,
};
use aai_router::{Capability, RoutingRequest};
use aai_runtime::{AgentStatus, ModelClient, ModelNeeds};
use aai_security::{Action, Actor, Resource};
use aai_storage::sqlx::{self, Row};
use aai_storage::{StorageError, parse_ts, ts};
pub use aai_workforce::FallbackEntry;
use aai_workforce::{
    AgentModelPolicy, RoutedModels, default_fallback_order, set_default_fallback_order,
};
use chrono::{DateTime, Datelike, Duration, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;

/// How the workforce reaches an account's models.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessKind {
    /// A cloud provider through an API key; the provider bills the key's plan.
    ApiKey,
    /// The owner's own plan through the provider's official sign-in (ChatGPT).
    Subscription,
    /// A cloud or custom endpoint used without a key.
    OpenEndpoint,
    /// A model server on this machine.
    LocalServer,
    /// Another computer of the owner's, over the Bridge Network.
    PairedComputer,
    /// The built-in offline demo provider.
    Demo,
}

pub fn access_kind(account: &ProviderAccount) -> AccessKind {
    let d = account.provider.descriptor();
    if account.provider == ProviderKind::Mock {
        AccessKind::Demo
    } else if account.provider == ProviderKind::PairedDevice {
        AccessKind::PairedComputer
    } else if d.local {
        AccessKind::LocalServer
    } else if account.auth_method == AuthMethod::Oauth {
        AccessKind::Subscription
    } else if account.auth_method == AuthMethod::ApiKey {
        AccessKind::ApiKey
    } else {
        AccessKind::OpenEndpoint
    }
}

/// The account is cooling down: the router will not use it before `until`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Cooldown {
    pub until: DateTime<Utc>,
    /// The failure kind that started it, e.g. `rate_limited`, `quota_exhausted`.
    pub reason_kind: Option<String>,
    /// The provider's message for that failure.
    pub reason: Option<String>,
    pub since: Option<DateTime<Utc>>,
}

/// Failed requests of one kind on one account in the failure window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FailureCount {
    /// `ProviderError::kind()`, e.g. `rate_limited`, `auth`, `server`.
    pub kind: String,
    pub count: i64,
    pub last_at: DateTime<Utc>,
    pub last_message: Option<String>,
}

/// Where a limit comes from. Only sources that are actually known exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitSource {
    /// The owner set a monthly spending limit on the account; the router stops
    /// using the account once known spend reaches it.
    ConfiguredMonthlyBudget,
}

/// One limit with its window and how much of it is used.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LimitBar {
    pub source: LimitSource,
    pub limit_usd: f64,
    /// Known spend in the window.
    pub used_usd: f64,
    /// Successful requests in the window whose cost is unknown: the real spend
    /// may be higher than `used_usd` by an amount nobody reported.
    pub requests_with_unknown_cost: i64,
    pub window_start: DateTime<Utc>,
    pub resets_at: DateTime<Utc>,
    /// Share of the window already elapsed (0 to 1): where spend would be at
    /// an even pace. Not a measure of usage.
    pub window_elapsed: f64,
    /// The router has stopped using the account for this window.
    pub reached: bool,
}

/// A run that is on this account right now.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ResourceUse {
    pub run_id: RunId,
    pub employee_id: EmployeeId,
    pub employee_name: String,
    pub company_id: Option<CompanyId>,
    pub task_id: Option<TaskId>,
    pub task_title: Option<String>,
    pub model_id: String,
    pub status: AgentStatus,
    /// A background worker is driving the run at this moment.
    pub executing: bool,
}

/// A model the account offers, for the default-model picker and the fallback editor.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ResourceModel {
    pub model_id: String,
    pub display_name: String,
    /// Present in the account's most recent listing.
    pub available: bool,
    /// Excluded from routing by the owner.
    pub disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AccountResource {
    pub account: ProviderAccount,
    pub provider_name: String,
    pub local: bool,
    pub access: AccessKind,
    pub cooldown: Option<Cooldown>,
    /// Failures in the failure window by kind, most frequent first.
    pub failures: Vec<FailureCount>,
    /// Since the start of the caller's day.
    pub today: UsageSummary,
    /// Since the start of the calendar month in UTC (the window budgets use).
    pub month: UsageSummary,
    pub limits: Vec<LimitBar>,
    pub in_use: Vec<ResourceUse>,
    pub models: Vec<ResourceModel>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ResourcesOverview {
    pub generated_at: DateTime<Utc>,
    pub day_start: DateTime<Utc>,
    pub month_start: DateTime<Utc>,
    pub failures_since: DateTime<Utc>,
    /// In the owner's priority order (lower priority number first).
    pub accounts: Vec<AccountResource>,
    /// The saved default fallback order, most preferred first.
    pub fallback_order: Vec<FallbackEntry>,
    /// Whether provider rate-limit headers are recorded. Always `false` in
    /// this build: the gateway keeps only `retry-after` on a refusal, so no
    /// provider quota or remaining amount can be shown.
    pub rate_limit_headers_recorded: bool,
}

/// What a sample task needs, for the routing preview.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SampleTask {
    /// e.g. `general`, `rust_development`. Empty means `general`.
    pub task_kind: Option<String>,
    pub tools: bool,
    pub vision: bool,
}

/// One model the work would be tried on, in order.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PreviewStep {
    pub account_id: AccountId,
    pub account_name: String,
    pub model_id: String,
    pub provider_name: String,
    pub local: bool,
    /// Its position (0-based) in the order being previewed; `None` when the
    /// router added it after the listed entries.
    pub listed_position: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PreviewExclusion {
    pub account_name: String,
    pub model_id: String,
    pub reason: String,
}

/// What the router would do for a sample task under a given fallback order,
/// computed by the same selection the runtime uses. Nothing is sent.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RoutingPreview {
    pub task_kind: String,
    /// The first model the work would start on, then where it would move if
    /// that one failed, and so on (at most [`PREVIEW_STEPS`]).
    pub steps: Vec<PreviewStep>,
    /// Further models that qualify beyond the steps shown.
    pub more: usize,
    /// Models that cannot take this task, and why.
    pub exclusions: Vec<PreviewExclusion>,
    /// The router's one-sentence explanation.
    pub summary: String,
}

pub const PREVIEW_STEPS: usize = 6;
/// How far back "recent failures" look.
pub const FAILURE_WINDOW_HOURS: i64 = 24;

/// Midnight of the caller's day (`utc_offset_minutes` east of UTC), in UTC.
pub fn local_day_start(now: DateTime<Utc>, utc_offset_minutes: i32) -> DateTime<Utc> {
    let offset = Duration::minutes(i64::from(utc_offset_minutes.clamp(-14 * 60, 14 * 60)));
    let local = (now + offset).date_naive();
    Utc.from_utc_datetime(&local.and_hms_opt(0, 0, 0).unwrap_or_default()) - offset
}

/// First instant of `now`'s calendar month in UTC, and of the next one.
pub fn utc_month(now: DateTime<Utc>) -> (DateTime<Utc>, DateTime<Utc>) {
    let start = Utc
        .with_ymd_and_hms(now.year(), now.month(), 1, 0, 0, 0)
        .single()
        .unwrap_or(now);
    let (y, m) = if now.month() == 12 {
        (now.year() + 1, 1)
    } else {
        (now.year(), now.month() + 1)
    };
    let end = Utc
        .with_ymd_and_hms(y, m, 1, 0, 0, 0)
        .single()
        .unwrap_or(now);
    (start, end)
}

impl AppCore {
    /// Every account with its health, cooldown, recent failures, usage, known
    /// limits, the runs using it now and its models; and the saved fallback order.
    pub async fn resources_overview(
        &self,
        utc_offset_minutes: i32,
    ) -> CoreResult<ResourcesOverview> {
        self.resources_overview_at(aai_core::now(), utc_offset_minutes)
            .await
    }

    pub async fn resources_overview_at(
        &self,
        now: DateTime<Utc>,
        utc_offset_minutes: i32,
    ) -> CoreResult<ResourcesOverview> {
        let day_start = local_day_start(now, utc_offset_minutes);
        let (month_start, month_end) = utc_month(now);
        let failures_since = now - Duration::hours(FAILURE_WINDOW_HOURS);

        let accounts = self.gateway.accounts().await?;
        let usage = self.gateway.usage();
        let by_account = |rows: Vec<aai_gateway::UsageBreakdown>| -> HashMap<String, UsageSummary> {
            rows.into_iter().map(|r| (r.key, r.summary)).collect()
        };
        let today = by_account(usage.breakdown(day_start, UsageGroup::Account).await?);
        let month = by_account(usage.breakdown(month_start, UsageGroup::Account).await?);
        let mut failures = self.failures_by_account(failures_since).await?;

        let mut models: HashMap<AccountId, Vec<ResourceModel>> = HashMap::new();
        for m in self.gateway.models(None).await? {
            models.entry(m.account_id).or_default().push(ResourceModel {
                display_name: m.info.display_name.clone(),
                model_id: m.info.model_id,
                available: m.available,
                disabled: m.overrides.disabled,
            });
        }
        for list in models.values_mut() {
            list.sort_by(|a, b| a.model_id.cmp(&b.model_id));
        }

        let mut in_use: HashMap<AccountId, Vec<ResourceUse>> = HashMap::new();
        for run in self.agent_runs(None, 0).await? {
            let Some(model) = &run.current_model else {
                continue;
            };
            if run.status.is_terminal() {
                continue;
            }
            in_use
                .entry(model.account_id)
                .or_default()
                .push(ResourceUse {
                    run_id: run.id,
                    employee_id: run.employee_id,
                    employee_name: run.employee_name.clone(),
                    company_id: run.company_id,
                    task_id: run.task_id,
                    task_title: run.task_title.clone(),
                    model_id: model.model_id.clone(),
                    status: run.status,
                    executing: run.executing,
                });
        }

        let window = (month_end - month_start).num_seconds().max(1) as f64;
        let elapsed = ((now - month_start).num_seconds() as f64 / window).clamp(0.0, 1.0);
        let out = accounts
            .into_iter()
            .map(|account| {
                let key = account.id.to_string();
                let d = account.provider.descriptor();
                let month_usage = month.get(&key).cloned().unwrap_or_default();
                let limits = account
                    .monthly_limit_usd
                    .map(|limit_usd| LimitBar {
                        source: LimitSource::ConfiguredMonthlyBudget,
                        limit_usd,
                        used_usd: month_usage.known_cost_usd,
                        requests_with_unknown_cost: month_usage.requests_with_unknown_cost,
                        window_start: month_start,
                        resets_at: month_end,
                        window_elapsed: elapsed,
                        reached: month_usage.known_cost_usd >= limit_usd,
                    })
                    .into_iter()
                    .collect();
                let cooldown = account
                    .health
                    .unavailable_until
                    .filter(|until| *until > now)
                    .map(|until| Cooldown {
                        until,
                        reason_kind: account.health.last_error_kind.clone(),
                        reason: account.health.last_error.clone(),
                        since: account.health.last_error_at,
                    });
                AccountResource {
                    provider_name: d.name.to_string(),
                    local: d.local,
                    access: access_kind(&account),
                    cooldown,
                    failures: failures.remove(&key).unwrap_or_default(),
                    today: today.get(&key).cloned().unwrap_or_default(),
                    month: month_usage,
                    limits,
                    in_use: in_use.remove(&account.id).unwrap_or_default(),
                    models: models.remove(&account.id).unwrap_or_default(),
                    account,
                }
            })
            .collect();

        Ok(ResourcesOverview {
            generated_at: now,
            day_start,
            month_start,
            failures_since,
            accounts: out,
            fallback_order: self.fallback_order().await?,
            rate_limit_headers_recorded: false,
        })
    }

    async fn failures_by_account(
        &self,
        since: DateTime<Utc>,
    ) -> CoreResult<HashMap<String, Vec<FailureCount>>> {
        // SQLite returns the bare `error_message` from the row holding MAX(at).
        let rows = sqlx::query(
            "SELECT account_id, COALESCE(error_kind, 'unknown') AS kind, COUNT(*) AS n, MAX(at) AS last_at, error_message
             FROM model_usage WHERE success = 0 AND at >= ? GROUP BY account_id, kind ORDER BY n DESC, last_at DESC",
        )
        .bind(ts(since))
        .fetch_all(self.db.pool())
        .await
        .map_err(StorageError::from)?;
        let mut out: HashMap<String, Vec<FailureCount>> = HashMap::new();
        for r in &rows {
            out.entry(r.get("account_id"))
                .or_default()
                .push(FailureCount {
                    kind: r.get("kind"),
                    count: r.get("n"),
                    last_at: parse_ts(r.get("last_at"))?,
                    last_message: r.get("error_message"),
                });
        }
        Ok(out)
    }

    /// The owner's default fallback order (empty when none is saved).
    pub async fn fallback_order(&self) -> CoreResult<Vec<FallbackEntry>> {
        default_fallback_order(&self.db)
            .await
            .map_err(|e| CoreError::Storage(e.message))
    }

    /// Save the owner's default fallback order, used by every employee whose
    /// own model policy sets none. Every account must exist; a named model
    /// must be one the account has listed. An entry may appear only once.
    /// An empty order removes it (the router's ranking applies alone).
    pub async fn set_fallback_order(
        &self,
        actor: &Actor,
        order: Vec<FallbackEntry>,
    ) -> CoreResult<()> {
        let accounts: HashMap<AccountId, ProviderAccount> = self
            .gateway
            .accounts()
            .await?
            .into_iter()
            .map(|a| (a.id, a))
            .collect();
        let models = self.gateway.models(None).await?;
        let mut names = Vec::with_capacity(order.len());
        for (i, entry) in order.iter().enumerate() {
            let Some(account) = accounts.get(&entry.account_id) else {
                return Err(CoreError::NotFound {
                    entity: "account",
                    id: entry.account_id.to_string(),
                });
            };
            if let Some(model) = &entry.model_id
                && !models
                    .iter()
                    .any(|m| m.account_id == entry.account_id && &m.info.model_id == model)
            {
                return Err(CoreError::Invalid(format!(
                    "\"{}\" does not list a model called {model}",
                    account.display_name
                )));
            }
            if order[..i].contains(entry) {
                return Err(CoreError::Invalid(format!(
                    "\"{}\"{} appears twice in the fallback order",
                    account.display_name,
                    entry
                        .model_id
                        .as_deref()
                        .map(|m| format!(" ({m})"))
                        .unwrap_or_default()
                )));
            }
            names.push(match &entry.model_id {
                Some(m) => format!("{} ({m})", account.display_name),
                None => account.display_name.clone(),
            });
        }
        // Routing for every company changes: authorised and recorded first.
        self.security
            .require_and_record(
                actor,
                Action::SettingsChange,
                &Resource::App,
                json!({ "setting": aai_workforce::DEFAULT_FALLBACK_ORDER_KEY, "order": order }),
            )
            .await?;
        set_default_fallback_order(&self.db, &order).await?;
        // Employee runs choose through the router's chain: keep it the same.
        self.router
            .set_default_fallback_chain(&crate::run_hooks::to_chain(&order, false))
            .await?;
        let summary = if names.is_empty() {
            "Default fallback order cleared: the router's ranking applies".to_string()
        } else {
            format!("Default fallback order set: {}", names.join(", then "))
        };
        self.bus.publish(Event::new(
            EventKind::SettingsChanged,
            summary,
            json!({"source": "routing", "key": aai_workforce::DEFAULT_FALLBACK_ORDER_KEY, "order": order}),
        ));
        Ok(())
    }

    /// Which models a sample task would be tried on, in order, under `order`
    /// (a draft or the saved order), using the runtime's own selection. Nothing is sent.
    pub async fn routing_preview(
        &self,
        order: Vec<FallbackEntry>,
        sample: SampleTask,
    ) -> CoreResult<RoutingPreview> {
        let task_kind = sample
            .task_kind
            .filter(|k| !k.trim().is_empty())
            .unwrap_or_else(|| "general".into());
        // The same request shape `RoutedModels` builds for a run without a
        // saved routing policy.
        let mut chat = ChatRequest {
            messages: vec![Message::user("")],
            ..Default::default()
        };
        if sample.tools {
            chat.tools = vec![ToolSpec {
                name: "tool".into(),
                description: String::new(),
                input_schema: json!({"type": "object"}),
            }];
        }
        let mut request = RoutingRequest::new(chat, task_kind.clone());
        if sample.vision {
            request = request.require(Capability::Vision);
        }
        let explanation = self.router.explain(&request).await?;
        let accounts: HashMap<AccountId, ProviderAccount> = self
            .gateway
            .accounts()
            .await?
            .into_iter()
            .map(|a| (a.id, a))
            .collect();
        let listed = |account: AccountId, model: &str| {
            order.iter().position(|e| {
                e.account_id == account && e.model_id.as_deref().is_none_or(|m| m == model)
            })
        };
        let step = |account_id: AccountId, model_id: String| {
            let account = accounts.get(&account_id);
            PreviewStep {
                account_name: account.map(|a| a.display_name.clone()).unwrap_or_default(),
                provider_name: account
                    .map(|a| a.provider.descriptor().name.to_string())
                    .unwrap_or_default(),
                local: account.is_some_and(|a| a.provider.descriptor().local),
                listed_position: listed(account_id, &model_id),
                account_id,
                model_id,
            }
        };

        let mut steps = Vec::new();
        if order.is_empty() {
            // With no order the runtime keeps the router's ranking as is.
            steps.extend(
                explanation
                    .candidates
                    .iter()
                    .take(PREVIEW_STEPS)
                    .map(|c| step(c.account_id, c.model_id.clone())),
            );
        } else {
            let client = RoutedModels::new(&self.db, self.router.clone());
            let policy = AgentModelPolicy {
                fallback_order: order.clone(),
                ..Default::default()
            };
            let needs = ModelNeeds {
                tools: sample.tools,
                vision: sample.vision,
                task_kind: Some(task_kind.clone()),
                policy: serde_json::to_value(&policy)
                    .map_err(|e| CoreError::Internal(e.to_string()))?,
            };
            let mut tried = Vec::new();
            while steps.len() < PREVIEW_STEPS {
                match client.select(&needs, 0, &tried).await {
                    Ok(pick) => {
                        steps.push(step(pick.account_id, pick.model_id.clone()));
                        tried.push(pick);
                    }
                    Err(_) => break,
                }
            }
        }
        let exclusions = explanation
            .exclusions
            .iter()
            .map(|x| PreviewExclusion {
                account_name: x.account_name.clone(),
                model_id: x.model_id.clone(),
                reason: x.reason.to_string(),
            })
            .collect();
        Ok(RoutingPreview {
            task_kind,
            more: explanation.candidates.len().saturating_sub(steps.len()),
            steps,
            exclusions,
            summary: explanation.summary,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_gateway::NewAccount;

    async fn account(core: &AppCore, name: &str, limit: Option<f64>) -> ProviderAccount {
        let a = core
            .gateway
            .add_account(NewAccount {
                provider: ProviderKind::Mock,
                display_name: name.into(),
                base_url: None,
                api_key: None,
                account_group: None,
                priority: None,
                monthly_limit_usd: limit,
            })
            .await
            .unwrap();
        core.gateway.discover_models(a.id).await.unwrap();
        a
    }

    async fn usage(
        core: &AppCore,
        account: AccountId,
        at: &str,
        cost: Option<f64>,
        error: Option<&str>,
    ) {
        sqlx::query(
            "INSERT INTO model_usage (id, at, account_id, model_id, input_tokens, output_tokens, cost_usd, latency_ms, success, error_kind, error_message)
             VALUES (?, ?, ?, 'mock-fast', 10, 5, ?, 12, ?, ?, ?)",
        )
        .bind(uuid::Uuid::now_v7().to_string())
        .bind(at)
        .bind(account.to_string())
        .bind(cost)
        .bind(error.is_none())
        .bind(error)
        .bind(error.map(|k| format!("{k} message")))
        .execute(core.db.pool())
        .await
        .unwrap();
    }

    #[test]
    fn day_and_month_windows() {
        let now: DateTime<Utc> = "2026-12-31T23:30:00Z".parse().unwrap();
        // One hour east of UTC it is already 1 January.
        assert_eq!(
            local_day_start(now, 60).to_rfc3339(),
            "2026-12-31T23:00:00+00:00"
        );
        assert_eq!(
            local_day_start(now, -300).to_rfc3339(),
            "2026-12-31T05:00:00+00:00"
        );
        let (start, end) = utc_month(now);
        assert_eq!(start.to_rfc3339(), "2026-12-01T00:00:00+00:00");
        assert_eq!(end.to_rfc3339(), "2027-01-01T00:00:00+00:00");
    }

    #[tokio::test]
    async fn overview_reports_recorded_usage_failures_and_only_configured_limits() {
        let core = AppCore::open_in_memory().await.unwrap();
        let budgeted = account(&core, "Budgeted", Some(10.0)).await;
        let plain = account(&core, "Plain", None).await;
        usage(
            &core,
            budgeted.id,
            "2026-12-18T09:00:00.000000Z",
            Some(2.5),
            None,
        )
        .await;
        usage(
            &core,
            budgeted.id,
            "2026-12-18T10:00:00.000000Z",
            None,
            None,
        )
        .await;
        usage(
            &core,
            budgeted.id,
            "2026-12-02T10:00:00.000000Z",
            Some(1.0),
            None,
        )
        .await;
        usage(
            &core,
            budgeted.id,
            "2026-11-30T10:00:00.000000Z",
            Some(100.0),
            None,
        )
        .await;
        usage(
            &core,
            plain.id,
            "2026-12-18T11:00:00.000000Z",
            None,
            Some("rate_limited"),
        )
        .await;
        usage(
            &core,
            plain.id,
            "2026-12-18T11:30:00.000000Z",
            None,
            Some("rate_limited"),
        )
        .await;
        usage(
            &core,
            plain.id,
            "2026-12-18T11:40:00.000000Z",
            None,
            Some("server"),
        )
        .await;
        usage(
            &core,
            plain.id,
            "2026-12-15T11:40:00.000000Z",
            None,
            Some("auth"),
        )
        .await;

        let now: DateTime<Utc> = "2026-12-18T12:00:00Z".parse().unwrap();
        let view = core.resources_overview_at(now, 0).await.unwrap();
        assert!(!view.rate_limit_headers_recorded);
        let b = view
            .accounts
            .iter()
            .find(|a| a.account.id == budgeted.id)
            .unwrap();
        assert_eq!(b.access, AccessKind::Demo);
        assert_eq!(b.today.requests, 2);
        assert_eq!(b.today.known_cost_usd, 2.5);
        assert_eq!(b.today.requests_with_unknown_cost, 1);
        assert_eq!(b.month.requests, 3, "November is outside the month");
        assert_eq!(b.limits.len(), 1);
        let limit = &b.limits[0];
        assert_eq!(limit.source, LimitSource::ConfiguredMonthlyBudget);
        assert_eq!(limit.used_usd, 3.5);
        assert_eq!(limit.requests_with_unknown_cost, 1);
        assert!(!limit.reached);
        assert_eq!(limit.resets_at.to_rfc3339(), "2027-01-01T00:00:00+00:00");
        assert!(limit.window_elapsed > 0.5 && limit.window_elapsed < 0.6);
        assert_eq!(
            b.models
                .iter()
                .map(|m| m.model_id.as_str())
                .collect::<Vec<_>>(),
            vec!["mock-fast", "mock-smart"]
        );

        let p = view
            .accounts
            .iter()
            .find(|a| a.account.id == plain.id)
            .unwrap();
        assert!(
            p.limits.is_empty(),
            "no limit is shown that nobody configured"
        );
        assert_eq!(
            p.failures
                .iter()
                .map(|f| (f.kind.as_str(), f.count))
                .collect::<Vec<_>>(),
            vec![("rate_limited", 2), ("server", 1)],
            "the auth failure is older than the window"
        );
        assert_eq!(
            p.failures[0].last_message.as_deref(),
            Some("rate_limited message")
        );
        assert_eq!(p.today.failures, 3);
        assert!(p.cooldown.is_none());
    }

    #[tokio::test]
    async fn a_cooldown_carries_its_reason_and_lapses() {
        let core = AppCore::open_in_memory().await.unwrap();
        let a = account(&core, "Cooling", None).await;
        let mut stored = core.gateway.account(a.id).await.unwrap();
        let now: DateTime<Utc> = "2026-12-18T12:00:00Z".parse().unwrap();
        stored.health.unavailable_until = Some(now + Duration::minutes(5));
        stored.health.last_error_kind = Some("quota_exhausted".into());
        stored.health.last_error = Some("quota exhausted: top up".into());
        aai_gateway::accounts::AccountRepo::new(core.db.pool().clone())
            .set_health(a.id, &stored.health)
            .await
            .unwrap();
        let view = core.resources_overview_at(now, 0).await.unwrap();
        let c = view.accounts[0].cooldown.as_ref().unwrap();
        assert_eq!(c.reason_kind.as_deref(), Some("quota_exhausted"));
        assert_eq!(c.until, now + Duration::minutes(5));
        let later = core
            .resources_overview_at(now + Duration::minutes(6), 0)
            .await
            .unwrap();
        assert!(later.accounts[0].cooldown.is_none());
    }

    #[tokio::test]
    async fn fallback_order_is_validated_saved_and_announced() {
        let core = AppCore::open_in_memory().await.unwrap();
        let a = account(&core, "First", None).await;
        let b = account(&core, "Second", None).await;
        let mut rx = core.bus.subscribe();
        let authority = core.security.take_session_authority().unwrap();
        authority.bootstrap_owner("Owner", None).await.unwrap();
        let owner = authority.start_unlocked_session().await.unwrap().0.actor();
        assert!(matches!(
            core.set_fallback_order(&Actor::System, vec![]).await,
            Err(CoreError::PermissionDenied(_))
        ));

        let bad_model = vec![FallbackEntry {
            account_id: a.id,
            model_id: Some("no-such-model".into()),
        }];
        assert!(matches!(
            core.set_fallback_order(&owner, bad_model).await,
            Err(CoreError::Invalid(_))
        ));
        let twice = vec![
            FallbackEntry {
                account_id: a.id,
                model_id: None,
            },
            FallbackEntry {
                account_id: a.id,
                model_id: None,
            },
        ];
        assert!(matches!(
            core.set_fallback_order(&owner, twice).await,
            Err(CoreError::Invalid(_))
        ));
        let missing = vec![FallbackEntry {
            account_id: AccountId::new(),
            model_id: None,
        }];
        assert!(matches!(
            core.set_fallback_order(&owner, missing).await,
            Err(CoreError::NotFound { .. })
        ));

        let order = vec![
            FallbackEntry {
                account_id: b.id,
                model_id: Some("mock-smart".into()),
            },
            FallbackEntry {
                account_id: a.id,
                model_id: None,
            },
        ];
        core.set_fallback_order(&owner, order.clone())
            .await
            .unwrap();
        assert_eq!(core.fallback_order().await.unwrap(), order);
        let ev = loop {
            let ev = rx.recv().await.unwrap();
            if ev.kind == EventKind::SettingsChanged {
                break ev;
            }
        };
        assert_eq!(
            ev.summary,
            "Default fallback order set: Second (mock-smart), then First"
        );
        let view = core.resources_overview(0).await.unwrap();
        assert_eq!(view.fallback_order, order);

        core.set_fallback_order(&owner, vec![]).await.unwrap();
        assert!(core.fallback_order().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn preview_follows_the_draft_order_then_the_routers_ranking() {
        let core = AppCore::open_in_memory().await.unwrap();
        let a = account(&core, "First", None).await;
        let b = account(&core, "Second", None).await;

        let unordered = core
            .routing_preview(vec![], SampleTask::default())
            .await
            .unwrap();
        assert_eq!(unordered.task_kind, "general");
        assert_eq!(
            unordered.steps.len(),
            4,
            "two models on each of two accounts"
        );
        assert!(unordered.steps.iter().all(|s| s.listed_position.is_none()));

        let draft = vec![
            FallbackEntry {
                account_id: b.id,
                model_id: Some("mock-fast".into()),
            },
            FallbackEntry {
                account_id: a.id,
                model_id: None,
            },
        ];
        let preview = core
            .routing_preview(draft, SampleTask::default())
            .await
            .unwrap();
        let got: Vec<_> = preview
            .steps
            .iter()
            .map(|s| {
                (
                    s.account_name.as_str(),
                    s.model_id.as_str(),
                    s.listed_position,
                )
            })
            .collect();
        assert_eq!(got[0], ("Second", "mock-fast", Some(0)));
        assert_eq!(got[1].0, "First");
        assert_eq!(got[1].2, Some(1));
        assert_eq!(got[2].0, "First");
        assert_eq!(got[3], ("Second", "mock-smart", None));
        assert_eq!(preview.more, 0);
        // The saved order is untouched by a preview.
        assert!(core.fallback_order().await.unwrap().is_empty());
    }
}
