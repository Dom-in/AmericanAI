use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::change_audit::ChangeRecord;
use aai_core::id::AccountId;
use aai_gateway::{
    AccountPatch, ConnectionTestOptions, ConnectionTestPlan, ConnectionTestReport, NewAccount,
    ProviderAccount, ProviderDescriptor, ProviderKind,
};
use aai_security::Action;
use serde::{Deserialize, Deserializer};
use serde_json::json;
use tauri::State;

/// The static provider catalogue: how to connect to each provider, never which models exist.
#[tauri::command]
pub fn provider_catalog() -> Vec<ProviderDescriptor> {
    ProviderKind::ALL
        .into_iter()
        .map(ProviderKind::descriptor)
        .collect()
}

#[tauri::command]
pub async fn accounts_list(state: State<'_, AppState>) -> ApiResult<Vec<ProviderAccount>> {
    Ok(state
        .app_action(Action::AccountView)
        .await?
        .gateway
        .accounts()
        .await?)
}

/// `account.api_key` goes straight to the OS credential store. The returned
/// account reports only `has_secret`. Authorised (`account.manage`) and audited.
#[tauri::command]
pub async fn account_add(
    state: State<'_, AppState>,
    account: NewAccount,
) -> ApiResult<ProviderAccount> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.admin_add_account(&actor, account).await?)
}

/// Wire form of [`AccountPatch`]: a missing field means "leave unchanged",
/// an explicit `null` on a nullable field means "clear it".
#[derive(Debug, Default, Deserialize)]
pub struct AccountPatchInput {
    pub display_name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub base_url: Option<Option<String>>,
    pub api_key: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub account_group: Option<Option<String>>,
    pub priority: Option<i64>,
    pub enabled: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    pub monthly_limit_usd: Option<Option<f64>>,
    /// `null` returns the account to automatic model choice.
    #[serde(default, deserialize_with = "present")]
    pub default_model: Option<Option<String>>,
}

fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

impl From<AccountPatchInput> for AccountPatch {
    fn from(p: AccountPatchInput) -> Self {
        Self {
            display_name: p.display_name,
            base_url: p.base_url,
            api_key: p.api_key,
            account_group: p.account_group,
            priority: p.priority,
            enabled: p.enabled,
            monthly_limit_usd: p.monthly_limit_usd,
            default_model: p.default_model,
        }
    }
}

#[tauri::command]
pub async fn account_update(
    state: State<'_, AppState>,
    id: AccountId,
    patch: AccountPatchInput,
) -> ApiResult<ProviderAccount> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .admin_update_account(&actor, id, patch.into())
        .await?)
}

#[tauri::command]
pub async fn account_remove(state: State<'_, AppState>, id: AccountId) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.admin_remove_account(&actor, id).await?)
}

/// Clear a cooldown and error state, e.g. after topping up credit.
#[tauri::command]
pub async fn account_reset_health(state: State<'_, AppState>, id: AccountId) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.admin_reset_account_health(&actor, id).await?)
}

/// What "Test connection" will send for this account and whether the
/// provider bills it. Sends nothing.
#[tauri::command]
pub async fn connection_test_plan(
    state: State<'_, AppState>,
    account_id: AccountId,
) -> ApiResult<ConnectionTestPlan> {
    Ok(state
        .app_action(Action::AccountView)
        .await?
        .gateway
        .connection_test_plan(account_id)
        .await?)
}

/// Prove the account's key works, by the method its provider allows.
/// A billed 1-token chat test runs only with `options.allow_paid_chat`
/// (the owner confirmed it); it is made as the signed-in session and audited.
#[tauri::command]
pub async fn test_connection(
    state: State<'_, AppState>,
    account_id: AccountId,
    options: Option<ConnectionTestOptions>,
) -> ApiResult<ConnectionTestReport> {
    let actor = state.owner.current().await?.actor();
    let options = options.unwrap_or_default();
    let paid = options.allow_paid_chat;
    let report = state
        .core
        .gateway
        .test_connection(account_id, options)
        .await?;
    if paid || report.sent_chat_request {
        state
            .core
            .record_change(
                &actor,
                ChangeRecord::new("account.connection_test", "provider_account")
                    .id(account_id.to_string())
                    .details(json!({
                        "billing": report.billing,
                        "sent_chat_request": report.sent_chat_request,
                    })),
            )
            .await;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_distinguishes_absent_from_null() {
        let p: AccountPatchInput =
            serde_json::from_str(r#"{"base_url":null,"monthly_limit_usd":25.5}"#).unwrap();
        assert_eq!(p.base_url, Some(None), "null clears");
        assert_eq!(p.monthly_limit_usd, Some(Some(25.5)));
        assert_eq!(p.account_group, None, "absent leaves unchanged");
        assert_eq!(p.enabled, None);
    }

    #[test]
    fn catalog_never_omits_a_provider() {
        assert_eq!(provider_catalog().len(), ProviderKind::ALL.len());
    }
}
