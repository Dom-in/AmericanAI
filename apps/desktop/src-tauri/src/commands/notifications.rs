//! The notification centre: what the platform has told the owner.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_comms::{Notification, NotificationFilter, NotificationId};
use tauri::State;

/// Unread first, then newest first.
#[tauri::command]
pub async fn notifications_list(
    state: State<'_, AppState>,
    unread_only: bool,
    limit: u32,
) -> ApiResult<Vec<Notification>> {
    let filter = NotificationFilter {
        unread_only,
        limit,
        ..Default::default()
    };
    Ok(state.core.notifications.list(&filter).await?)
}

#[tauri::command]
pub async fn notifications_unread_count(state: State<'_, AppState>) -> ApiResult<u64> {
    Ok(state.core.notifications.unread_count().await?)
}

#[tauri::command]
pub async fn notification_mark_read(
    state: State<'_, AppState>,
    id: NotificationId,
) -> ApiResult<Notification> {
    Ok(state.core.notifications.mark_read(id).await?)
}

/// Returns how many were marked.
#[tauri::command]
pub async fn notifications_mark_all_read(state: State<'_, AppState>) -> ApiResult<u64> {
    Ok(state.core.notifications.mark_all_read().await?)
}
