use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::{Bucket, UsagePoint};
use aai_core::id::AccountId;
use aai_gateway::{UsageBreakdown, UsageGroup, UsageSummary};
use chrono::{DateTime, Utc};
use tauri::State;

#[tauri::command]
pub async fn usage_summary(
    state: State<'_, AppState>,
    since: DateTime<Utc>,
    account_id: Option<AccountId>,
) -> ApiResult<UsageSummary> {
    Ok(state
        .reading(Readable::EveryCompany)
        .await?
        .gateway
        .usage()
        .summary(since, account_id)
        .await?)
}

#[tauri::command]
pub async fn usage_breakdown(
    state: State<'_, AppState>,
    since: DateTime<Utc>,
    by: UsageGroup,
) -> ApiResult<Vec<UsageBreakdown>> {
    Ok(state
        .reading(Readable::EveryCompany)
        .await?
        .gateway
        .usage()
        .breakdown(since, by)
        .await?)
}

/// `utc_offset_minutes` is the caller's offset east of UTC, so buckets match the user's clock.
#[tauri::command]
pub async fn usage_timeseries(
    state: State<'_, AppState>,
    since: DateTime<Utc>,
    bucket: Bucket,
    utc_offset_minutes: i32,
) -> ApiResult<Vec<UsagePoint>> {
    Ok(state
        .reading(Readable::EveryCompany)
        .await?
        .usage_timeseries(since, bucket, utc_offset_minutes)
        .await?)
}
