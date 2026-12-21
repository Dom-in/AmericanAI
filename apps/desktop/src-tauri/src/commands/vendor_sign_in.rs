//! "Use your own account": signing in to a vendor's own app, as the
//! `VendorSignIn` card shows it (`aai_app::ext_agents::sign_in`). The sign-in
//! is the vendor's, on the vendor's website; no password, code or token
//! crosses this layer. Every change takes the signed-in person from the
//! session and is authorised and audited in the core.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::ext_agents::{SignInVia, VendorPage, VendorSignInView};
use tauri::State;

/// Every vendor whose terms let the owner use their own account here, with the
/// app's first account only: nobody's name is in it.
#[tauri::command]
pub async fn vendor_sign_ins(state: State<'_, AppState>) -> ApiResult<Vec<VendorSignInView>> {
    Ok(state.signed_in().await?.vendor_sign_ins().await?)
}

/// One vendor: installed, signed in, a sign-in in progress, how it ended.
#[tauri::command]
pub async fn vendor_sign_in(state: State<'_, AppState>, id: String) -> ApiResult<VendorSignInView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.vendor_sign_in_for(&actor, &id).await?)
}

/// Starts the vendor's own sign-in and resolves at once; poll
/// `vendor_sign_in` while `running` is set.
#[tauri::command]
pub async fn vendor_sign_in_start(
    state: State<'_, AppState>,
    id: String,
    via: SignInVia,
) -> ApiResult<VendorSignInView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.vendor_sign_in_start(&actor, &id, via).await?)
}

#[tauri::command]
pub async fn vendor_sign_in_cancel(
    state: State<'_, AppState>,
    id: String,
) -> ApiResult<VendorSignInView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.vendor_sign_in_cancel(&actor, &id).await?)
}

/// Signs the vendor's app out for everything on this computer, or a further
/// account by itself. The screen
/// asks the owner first.
#[tauri::command]
pub async fn vendor_sign_out(
    state: State<'_, AppState>,
    id: String,
) -> ApiResult<VendorSignInView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.vendor_sign_out(&actor, &id).await?)
}

/// Every account of one vendor app: its first one, then the further ones.
#[tauri::command]
pub async fn vendor_accounts(
    state: State<'_, AppState>,
    id: String,
) -> ApiResult<Vec<VendorSignInView>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.vendor_accounts_for(&actor, &id).await?)
}

/// Adds a further account of the app `id`, called `name` by the owner. It
/// still has to be signed in (`vendor_sign_in_start` with its own id).
#[tauri::command]
pub async fn vendor_account_add(
    state: State<'_, AppState>,
    id: String,
    name: String,
) -> ApiResult<VendorSignInView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.vendor_account_add(&actor, &id, &name).await?)
}

/// Signs a further account out and removes it. The screen asks first.
#[tauri::command]
pub async fn vendor_account_remove(state: State<'_, AppState>, id: String) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.vendor_account_remove(&actor, &id).await?)
}

/// New employees work through this app; `null` puts them on AmericanAI's own
/// engine again.
#[tauri::command]
pub async fn vendor_set_default(state: State<'_, AppState>, id: Option<String>) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.vendor_set_default(&actor, id.as_deref()).await?)
}

/// Opens one of the vendor's own pages in the default browser.
#[tauri::command]
pub async fn vendor_open_page(
    state: State<'_, AppState>,
    id: String,
    page: VendorPage,
) -> ApiResult<()> {
    Ok(state.signed_in().await?.vendor_open_page(&id, page)?)
}
