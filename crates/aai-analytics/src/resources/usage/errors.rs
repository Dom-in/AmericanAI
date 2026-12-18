//! Error breakdowns and latency over recorded model requests.

use super::*;

/// How the gateway's router treats a failure. Mirrors
/// `aai_gateway::ProviderError::{kind, class}`; a kind this crate does not
/// know is reported as `Unclassified`, never forced into a class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureClass {
    /// Network blips, 5xx, rate limits, timeouts.
    Transient,
    /// Quota exhausted, bad or missing credentials.
    AccountUnavailable,
    /// The model cannot serve this request (not found, context too long, unsupported).
    ModelIncompatible,
    /// The request itself was bad.
    Fatal,
    /// No error kind recorded, or one this crate does not know.
    Unclassified,
}

impl FailureClass {
    pub fn of(error_kind: Option<&str>) -> Self {
        match error_kind {
            Some("rate_limited" | "server" | "network" | "timeout") => Self::Transient,
            Some("quota_exhausted" | "auth" | "missing_credential") => Self::AccountUnavailable,
            Some("model_not_found" | "context_too_long" | "unsupported") => Self::ModelIncompatible,
            Some("invalid_request" | "decode") => Self::Fatal,
            _ => Self::Unclassified,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Transient => "transient",
            Self::AccountUnavailable => "account unavailable",
            Self::ModelIncompatible => "model incompatible",
            Self::Fatal => "fatal",
            Self::Unclassified => "unclassified",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorKindRow {
    /// `model_usage.error_kind`; `None` when a failure was stored without one.
    pub kind: Option<String>,
    pub class: FailureClass,
    pub count: u64,
    /// `count / all requests in the selection`.
    pub rate: Measured<f64>,
    pub last_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorClassRow {
    pub class: FailureClass,
    pub count: u64,
    pub rate: Measured<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorBreakdown {
    pub requests: Measured<u64>,
    pub failed: Measured<u64>,
    pub error_rate: Measured<f64>,
    /// Only kinds that occurred, most frequent first.
    pub by_kind: Vec<ErrorKindRow>,
    /// Only classes that occurred.
    pub by_class: Vec<ErrorClassRow>,
}

pub(crate) async fn errors(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
) -> AnalyticsResult<ErrorBreakdown> {
    let scope = usage_scope(filter, range, Joins::default());
    let mut sql = Sql::new(
        "SELECT u.success AS success, u.error_kind AS kind, COUNT(*) AS n, MAX(u.at) AS last_at",
    );
    sql.append(&scope);
    sql.push("GROUP BY u.success, u.error_kind");
    let rows = sql.fetch_all(pool).await?;
    let mut requests = 0u64;
    let mut failures: Vec<(Option<String>, u64, Option<DateTime<Utc>>)> = Vec::new();
    for r in &rows {
        let n = get_u64(r, "n")?;
        requests += n;
        let success: bool = r.try_get("success")?;
        if !success {
            failures.push((
                get_opt_string(r, "kind")?,
                n,
                get_opt_ts(r, "last_at", "model_usage")?,
            ));
        }
    }
    failures.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let failed: u64 = failures.iter().map(|f| f.1).sum();
    let mut classes: BTreeMap<FailureClass, u64> = BTreeMap::new();
    let by_kind = failures
        .into_iter()
        .map(|(kind, count, last_at)| {
            let class = FailureClass::of(kind.as_deref());
            *classes.entry(class).or_default() += count;
            ErrorKindRow {
                kind,
                class,
                count,
                rate: Measured::ratio(count, requests, "requests"),
                last_at,
            }
        })
        .collect();
    Ok(ErrorBreakdown {
        requests: Measured::count(requests, "requests"),
        failed: Measured::count(failed, "requests"),
        error_rate: Measured::ratio(failed, requests, "requests"),
        by_kind,
        by_class: classes
            .into_iter()
            .map(|(class, count)| ErrorClassRow {
                class,
                count,
                rate: Measured::ratio(count, requests, "requests"),
            })
            .collect(),
    })
}

/// Latency distribution in milliseconds over *successful* requests (a failed
/// request's duration is time-to-error, a different quantity).
pub(crate) async fn latency(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
) -> AnalyticsResult<Measured<Distribution>> {
    let scope = usage_scope(filter, range, Joins::default());
    let mut sql = Sql::new("SELECT u.latency_ms AS ms");
    sql.append(&scope);
    sql.push("AND u.success = 1");
    let rows = sql.fetch_all(pool).await?;
    let mut samples = Vec::with_capacity(rows.len());
    for r in &rows {
        let ms: i64 = r.try_get("ms")?;
        samples.push(ms as f64);
    }
    Ok(match Distribution::from_samples(samples) {
        Some(d) => {
            let n = d.count;
            Measured::computed(d, n, "successful requests")
        }
        None => Measured::unknown_with(
            "no successful requests recorded in this selection",
            Coverage::none("successful requests"),
        ),
    })
}
