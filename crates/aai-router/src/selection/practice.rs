//! Practice mode answers nothing real. Once the owner connected a real AI,
//! work must wait when that AI fails, not be "done" by practice mode. It
//! still serves whoever the owner put on it.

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
    accounts
        .iter()
        .filter(|a| practice(a))
        .filter(|a| prefs.pinned_account != Some(a.id) && !prefs.named_accounts.contains(&a.id))
        .map(|a| a.id)
        .collect()
}
