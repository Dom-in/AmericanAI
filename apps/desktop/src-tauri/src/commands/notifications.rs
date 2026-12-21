//! The notification centre: what the platform has told the owner. A user
//! limited to some companies sees and marks only notifications about them.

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
    let actor = state.owner.current().await?.actor();
    Ok(state.core.notifications_for(&actor, &filter).await?)
}

#[tauri::command]
pub async fn notifications_unread_count(state: State<'_, AppState>) -> ApiResult<u64> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.notifications_unread_for(&actor).await?)
}

#[tauri::command]
pub async fn notification_mark_read(
    state: State<'_, AppState>,
    id: NotificationId,
) -> ApiResult<Notification> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.notification_mark_read_for(&actor, id).await?)
}

/// Returns how many were marked.
#[tauri::command]
pub async fn notifications_mark_all_read(state: State<'_, AppState>) -> ApiResult<u64> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.notifications_mark_all_read_for(&actor).await?)
}
