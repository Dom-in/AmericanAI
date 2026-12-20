//! An OpenAI API key and a ChatGPT plan reach the same company but are paid
//! for differently. The router never moves work from one to the other by
//! itself: the owner's choice (a pinned account or the fallback chain)
//! decides, else the first account by priority.

use crate::request::ModelPreferences;
use aai_core::id::AccountId;
use aai_gateway::{ProviderAccount, ProviderKind};
use std::collections::HashSet;

/// Accounts that may not serve this request. Decided without looking at the
/// accounts' health, so a limit or an outage cannot change the answer.
pub(super) fn barred_accounts(
    prefs: &ModelPreferences,
    accounts: &[ProviderAccount],
) -> HashSet<AccountId> {
    let is_plan = |a: &ProviderAccount| a.provider == ProviderKind::ChatGptPlan;
    let pinned = |a: &ProviderAccount| prefs.pinned_account == Some(a.id);
    let named = |a: &ProviderAccount| prefs.named_accounts.contains(&a.id);
    let family: Vec<&ProviderAccount> = accounts
        .iter()
        .filter(|a| is_plan(a) || a.provider == ProviderKind::OpenAi)
        // A switched-off account still counts when the owner chose it: being
        // signed out must not hand its work to the other way of paying.
        .filter(|a| a.enabled || pinned(a) || named(a))
        .collect();
    let mut chosen: Vec<&ProviderAccount> = family
        .iter()
        .copied()
        .filter(|a| pinned(a) || named(a))
        .collect();
    if chosen.is_empty() {
        chosen.extend(
            family
                .iter()
                .copied()
                .min_by_key(|a| (a.priority, a.created_at, a.id)),
        );
    }
    let plan_chosen = chosen.iter().any(|a| is_plan(a));
    family
        .iter()
        .filter(|a| !chosen.iter().any(|c| c.id == a.id) && (plan_chosen || is_plan(a)))
        .map(|a| a.id)
        .collect()
}
