//! What needs the owner's attention, the "waiting on you" badges and the
//! Today summary (aai-digest). Read-only; no model is used.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_core::CoreError;
use aai_digest::{
    AttentionItem, AttentionOptions, BadgeOptions, Badges, TodayDigest, TodayOptions,
};
use tauri::State;

#[tauri::command]
pub async fn digest_needs_attention(state: State<'_, AppState>) -> ApiResult<Vec<AttentionItem>> {
    Ok(state
        .reading(Readable::EveryCompany)
        .await?
        .digest
        .needs_attention(
            aai_digest::OWNER,
            aai_core::now(),
            &AttentionOptions::default(),
        )
        .await?)
}

#[tauri::command]
pub async fn digest_badges(state: State<'_, AppState>) -> ApiResult<Badges> {
    Ok(state
        .reading(Readable::EveryCompany)
        .await?
        .digest
        .badges(aai_digest::OWNER, &BadgeOptions::default())
        .await?)
}

/// The Today summary for `date` (`YYYY-MM-DD`) in the caller's time zone
/// (`utc_offset_minutes` east of UTC).
#[tauri::command]
pub async fn digest_today(
    state: State<'_, AppState>,
    date: String,
    utc_offset_minutes: i32,
) -> ApiResult<TodayDigest> {
    let date = chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d")
        .map_err(|_| CoreError::Invalid(format!("{date:?} is not a date (YYYY-MM-DD)")))?;
    Ok(state
        .reading(Readable::EveryCompany)
        .await?
        .digest
        .today(
            aai_digest::OWNER,
            date,
            utc_offset_minutes,
            &TodayOptions::default(),
        )
        .await?)
}
