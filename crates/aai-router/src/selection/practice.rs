//! Practice mode answers nothing real. Once the owner connected a real AI,
//! work must wait when that AI fails, not be "done" by practice mode. It
//! still serves whoever the owner put on it. As one step of a longer list it
//! does not count as chosen: earlier versions proposed it there by themselves.

use crate::request::ModelPreferences;
use aai_core::id::AccountId;
use aai_gateway::{ProviderAccount, ProviderKind};
use std::collections::HashSet;

/// Practice accounts that may not serve this request. Decided without looking
/// at the accounts' health, so an outage cannot change the answer.
pub(super) fn barred_accounts(
    prefs: &ModelPreferences,
    accounts: &[ProviderAccount],
) -> HashSet<AccountId> {
    let practice = |a: &ProviderAccount| a.provider == ProviderKind::Mock;
    if !accounts.iter().any(|a| a.enabled && !practice(a)) {
        return HashSet::new();
    }
    let is_practice = |id: &AccountId| accounts.iter().any(|a| a.id == *id && practice(a));
    let nothing_else_named =
        prefs.pinned_account.is_none() && prefs.named_accounts.iter().all(is_practice);
    let chosen = |id: AccountId| {
        prefs.pinned_account == Some(id)
            || (nothing_else_named && prefs.named_accounts.contains(&id))
    };
    accounts
        .iter()
        .filter(|a| practice(a) && !chosen(a.id))
        .map(|a| a.id)
        .collect()
}
