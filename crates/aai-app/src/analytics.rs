//! Usage over time, derived only from recorded `model_usage` rows.

use crate::AppCore;
use aai_core::CoreResult;
use aai_gateway::UsageSummary;
use aai_storage::sqlx::{self, Row};
use aai_storage::{StorageError, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bucket {
    Hour,
    Day,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UsagePoint {
    /// Start of the bucket in the caller's local time: `YYYY-MM-DD` or `YYYY-MM-DDTHH:00`.
    pub bucket: String,
    pub summary: UsageSummary,
}

impl AppCore {
    /// Usage grouped into hour or day buckets since `since`. Buckets follow the
    /// caller's clock (`utc_offset_minutes` east of UTC), so "today" means the
    /// user's today. Buckets with no requests are omitted, not zero-filled.
    pub async fn usage_timeseries(
        &self,
        since: DateTime<Utc>,
        bucket: Bucket,
        utc_offset_minutes: i32,
    ) -> CoreResult<Vec<UsagePoint>> {
        let format = match bucket {
            Bucket::Hour => "%Y-%m-%dT%H:00",
            Bucket::Day => "%Y-%m-%d",
        };
        let shift = format!("{:+} minutes", utc_offset_minutes.clamp(-14 * 60, 14 * 60));
        let rows = sqlx::query(
            "SELECT strftime(?1, at, ?2) AS bucket, COUNT(*) AS requests, COALESCE(SUM(success = 0), 0) AS failures,
                    COALESCE(SUM(input_tokens), 0) AS input_tokens, COALESCE(SUM(output_tokens), 0) AS output_tokens,
                    COALESCE(SUM(cost_usd), 0.0) AS cost, COALESCE(SUM(success = 1 AND cost_usd IS NULL), 0) AS unknown_cost
             FROM model_usage WHERE at >= ?3 GROUP BY bucket ORDER BY bucket",
        )
        .bind(format)
        .bind(shift)
        .bind(ts(since))
        .fetch_all(self.db.pool())
        .await
        .map_err(StorageError::from)?;
        rows.iter()
            .map(|r| {
                let bucket: Option<String> = r.get("bucket");
                Ok(UsagePoint {
                    bucket: bucket.ok_or_else(|| {
                        StorageError::Corrupt("usage row with unparseable timestamp".into())
                    })?,
                    summary: UsageSummary {
                        requests: r.get("requests"),
                        failures: r.get("failures"),
                        input_tokens: r.get("input_tokens"),
                        output_tokens: r.get("output_tokens"),
                        known_cost_usd: r.get("cost"),
                        requests_with_unknown_cost: r.get("unknown_cost"),
                        ..Default::default()
                    },
                })
            })
            .collect::<Result<Vec<_>, StorageError>>()
            .map_err(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn insert(core: &AppCore, id: &str, at: &str, cost: Option<f64>, success: bool) {
        sqlx::query(
            "INSERT INTO model_usage (id, at, account_id, model_id, input_tokens, output_tokens, cost_usd, latency_ms, success)
             VALUES (?, ?, 'acc', 'm', 10, 5, ?, 12, ?)",
        )
        .bind(id)
        .bind(at)
        .bind(cost)
        .bind(success)
        .execute(core.db.pool())
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn buckets_follow_the_callers_clock_and_keep_unknown_cost_separate() {
        let core = AppCore::open_in_memory().await.unwrap();
        // Stored exactly as the gateway writes them: RFC3339, microseconds, Z.
        insert(&core, "1", "2026-03-10T23:30:00.000000Z", Some(0.25), true).await;
        insert(&core, "2", "2026-03-11T00:10:00.000000Z", None, true).await;
        insert(&core, "3", "2026-03-11T09:00:00.123456Z", None, false).await;
        let since = "2026-03-01T00:00:00Z".parse().unwrap();

        let utc = core.usage_timeseries(since, Bucket::Day, 0).await.unwrap();
        assert_eq!(
            utc.iter()
                .map(|p| (p.bucket.as_str(), p.summary.requests))
                .collect::<Vec<_>>(),
            vec![("2026-03-10", 1), ("2026-03-11", 2)]
        );
        assert_eq!(
            utc[1].summary.requests_with_unknown_cost, 1,
            "a failed request is a failure, not an unknown cost"
        );
        assert_eq!(utc[1].summary.failures, 1);
        assert_eq!(utc[0].summary.known_cost_usd, 0.25);

        // One hour east of UTC, 23:30Z is already the next day.
        let east = core.usage_timeseries(since, Bucket::Day, 60).await.unwrap();
        assert_eq!(
            east.iter()
                .map(|p| (p.bucket.as_str(), p.summary.requests))
                .collect::<Vec<_>>(),
            vec![("2026-03-11", 3)]
        );

        let hours = core
            .usage_timeseries(since, Bucket::Hour, -300)
            .await
            .unwrap();
        assert_eq!(
            hours.iter().map(|p| p.bucket.as_str()).collect::<Vec<_>>(),
            vec!["2026-03-10T18:00", "2026-03-10T19:00", "2026-03-11T04:00"]
        );

        let later = core
            .usage_timeseries("2026-03-11T00:00:00Z".parse().unwrap(), Bucket::Day, 0)
            .await
            .unwrap();
        assert_eq!(later.len(), 1);
    }
}
