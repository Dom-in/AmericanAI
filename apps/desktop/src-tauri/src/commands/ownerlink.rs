//! Phone approvals over Telegram (aai-ownerlink through `aai_app::phone_link`).
//!
//! Desk only: none of these can be reached from the phone. Setting up,
//! pairing, unpairing, resuming and turning off take the signed-in person's
//! actor; the status and event log need `device.view`, a test message
//! `device.pair`. Pausing takes none, because stopping must always be
//! possible.

use crate::desk_phone::PhoneLinkState;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use aai_core::CoreError;
use aai_ownerlink::store::StoredEvent;
use aai_ownerlink::{LinkError, OwnerLink, PairingCode, StatusView};
use aai_security::Action;
use tauri::State;

/// Most events a details drawer asks for.
const MAX_EVENTS: i64 = 200;

pub(crate) fn api(e: LinkError) -> ApiError {
    let message = e.to_string();
    match e {
        LinkError::Invalid(_) | LinkError::NeedsConfirmation => CoreError::Invalid(message),
        LinkError::NotSetUp | LinkError::NotPaired | LinkError::Channel(_) => {
            CoreError::Conflict(message)
        }
        LinkError::NotAuthorised => CoreError::PermissionDenied(message),
        LinkError::Storage(_) => CoreError::Storage(message),
        LinkError::Secret => CoreError::Internal(message),
    }
    .into()
}

fn link<'a>(state: &'a State<'_, PhoneLinkState>) -> ApiResult<&'a OwnerLink> {
    match &state.link {
        Ok(l) => Ok(l.link()),
        Err(why) => {
            Err(CoreError::Internal(format!("the phone link is unavailable: {why}")).into())
        }
    }
}

#[tauri::command]
pub async fn ownerlink_status(
    state: State<'_, AppState>,
    phone: State<'_, PhoneLinkState>,
) -> ApiResult<StatusView> {
    state.app_action(Action::DeviceView).await?;
    link(&phone)?.status().await.map_err(api)
}

/// Check the bot token once (`getMe`) and keep it only in the OS credential store.
#[tauri::command]
pub async fn ownerlink_setup(
    state: State<'_, AppState>,
    phone: State<'_, PhoneLinkState>,
    token: String,
) -> ApiResult<StatusView> {
    let actor = state.owner.current().await?.actor();
    link(&phone)?.enable(&actor, &token).await.map_err(api)
}

#[tauri::command]
pub async fn ownerlink_pair(
    state: State<'_, AppState>,
    phone: State<'_, PhoneLinkState>,
) -> ApiResult<PairingCode> {
    let actor = state.owner.current().await?.actor();
    link(&phone)?.begin_pairing(&actor).await.map_err(api)
}

#[tauri::command]
pub async fn ownerlink_cancel_pairing(
    state: State<'_, AppState>,
    phone: State<'_, PhoneLinkState>,
) -> ApiResult<StatusView> {
    let actor = state.owner.current().await?.actor();
    let l = link(&phone)?;
    l.cancel_pairing(&actor).await.map_err(api)?;
    l.status().await.map_err(api)
}

#[tauri::command]
pub async fn ownerlink_unpair(
    state: State<'_, AppState>,
    phone: State<'_, PhoneLinkState>,
) -> ApiResult<StatusView> {
    let actor = state.owner.current().await?.actor();
    let l = link(&phone)?;
    l.unpair(&actor).await.map_err(api)?;
    l.status().await.map_err(api)
}

#[tauri::command]
pub async fn ownerlink_pause(phone: State<'_, PhoneLinkState>) -> ApiResult<StatusView> {
    let l = link(&phone)?;
    l.pause().await.map_err(api)?;
    l.status().await.map_err(api)
}

#[tauri::command]
pub async fn ownerlink_resume(
    state: State<'_, AppState>,
    phone: State<'_, PhoneLinkState>,
) -> ApiResult<StatusView> {
    let actor = state.owner.current().await?.actor();
    let l = link(&phone)?;
    l.resume(&actor).await.map_err(api)?;
    l.status().await.map_err(api)
}

/// Queue a test message to the paired phone.
#[tauri::command]
pub async fn ownerlink_test(
    state: State<'_, AppState>,
    phone: State<'_, PhoneLinkState>,
) -> ApiResult<StatusView> {
    state.app_action(Action::DevicePair).await?;
    let l = link(&phone)?;
    l.send_test().await.map_err(api)?;
    l.status().await.map_err(api)
}

/// Delete the bot token, the pairing and the queue. Needs `confirmed: true`.
#[tauri::command]
pub async fn ownerlink_disable(
    state: State<'_, AppState>,
    phone: State<'_, PhoneLinkState>,
    confirmed: bool,
) -> ApiResult<StatusView> {
    let actor = state.owner.current().await?.actor();
    let l = link(&phone)?;
    l.disable(&actor, confirmed).await.map_err(api)?;
    l.status().await.map_err(api)
}

/// Recent link events, newest first.
#[tauri::command]
pub async fn ownerlink_events(
    state: State<'_, AppState>,
    phone: State<'_, PhoneLinkState>,
    limit: i64,
) -> ApiResult<Vec<StoredEvent>> {
    state.app_action(Action::DeviceView).await?;
    link(&phone)?
        .events(limit.clamp(1, MAX_EVENTS))
        .await
        .map_err(api)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_map_to_the_codes_the_screen_expects() {
        assert_eq!(api(LinkError::NotAuthorised).code, "permission_denied");
        assert_eq!(api(LinkError::NeedsConfirmation).code, "invalid");
        assert_eq!(api(LinkError::NotPaired).code, "conflict");
        // A credential-store message never reaches the webview.
        let secret = api(LinkError::Secret);
        assert_eq!(secret.code, "internal");
        assert!(
            secret
                .message
                .contains("the credential store could not be used")
        );
    }
}
