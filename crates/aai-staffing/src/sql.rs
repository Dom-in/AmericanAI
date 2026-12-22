//! SQL of [`crate::store`]. Constants only: no statement is built at run time.

pub(crate) const BEGIN_IMMEDIATE: &str = "BEGIN IMMEDIATE";

pub(crate) const SELECT_TIERS: &str =
    "SELECT provider, model_id, tier, set_by_user, set_by_session, note, set_at
     FROM staffing_model_tiers ORDER BY provider, model_id";
pub(crate) const SELECT_TIER: &str =
    "SELECT tier FROM staffing_model_tiers WHERE provider = ? AND model_id = ?";
pub(crate) const UPSERT_TIER: &str = "INSERT INTO staffing_model_tiers
       (provider, model_id, tier, set_by_user, set_by_session, note, set_at)
     VALUES (?, ?, ?, ?, ?, ?, ?)
     ON CONFLICT(provider, model_id) DO UPDATE SET
       tier = excluded.tier, set_by_user = excluded.set_by_user,
       set_by_session = excluded.set_by_session, note = excluded.note, set_at = excluded.set_at";
pub(crate) const DELETE_TIER: &str =
    "DELETE FROM staffing_model_tiers WHERE provider = ? AND model_id = ?";
pub(crate) const INSERT_TIER_LOG: &str = "INSERT INTO staffing_tier_log
       (provider, model_id, old_tier, new_tier, set_by_user, set_by_session, note, set_at)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?)";
pub(crate) const SELECT_TIER_LOG: &str =
    "SELECT provider, model_id, old_tier, new_tier, set_by_user, set_by_session, note, set_at
     FROM staffing_tier_log WHERE provider = ? AND model_id = ? ORDER BY id";

pub(crate) const SELECT_SETTING: &str = "SELECT value FROM staffing_settings WHERE key = ?";
pub(crate) const UPSERT_SETTING: &str = "INSERT INTO staffing_settings
       (key, value, updated_by_user, updated_by_session, updated_at) VALUES (?, ?, ?, ?, ?)
     ON CONFLICT(key) DO UPDATE SET value = excluded.value,
       updated_by_user = excluded.updated_by_user,
       updated_by_session = excluded.updated_by_session, updated_at = excluded.updated_at";

pub(crate) const SELECT_ACTIVE_OVERRIDES: &str =
    "SELECT id, employee_id, provider, model_id, reason, granted_by_user, granted_by_session,
            granted_at, revoked_by_user, revoked_at, revoke_reason, accepts
     FROM staffing_overrides WHERE revoked_at IS NULL ORDER BY granted_at, id";
pub(crate) const SELECT_EMPLOYEE_OVERRIDES: &str =
    "SELECT id, employee_id, provider, model_id, reason, granted_by_user, granted_by_session,
            granted_at, revoked_by_user, revoked_at, revoke_reason, accepts
     FROM staffing_overrides WHERE employee_id = ? ORDER BY granted_at, id";
pub(crate) const SELECT_ACTIVE_OVERRIDE_FOR: &str = "SELECT id FROM staffing_overrides
     WHERE employee_id = ? AND provider = ? AND model_id = ? AND revoked_at IS NULL";
pub(crate) const INSERT_OVERRIDE: &str = "INSERT INTO staffing_overrides
       (id, employee_id, provider, model_id, reason, granted_by_user, granted_by_session, granted_at,
        accepts)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)";
pub(crate) const REVOKE_OVERRIDE: &str = "UPDATE staffing_overrides
     SET revoked_by_user = ?, revoked_by_session = ?, revoked_at = ?, revoke_reason = ?
     WHERE id = ? AND employee_id = ? AND revoked_at IS NULL";

pub(crate) const SELECT_CURRENT_CHAIN: &str =
    "SELECT version, chain, saved_by_user, saved_by_session, note, reverted_from, saved_at
     FROM staffing_chains WHERE employee_id = ? ORDER BY version DESC LIMIT 1";
pub(crate) const SELECT_CHAIN_VERSION: &str =
    "SELECT version, chain, saved_by_user, saved_by_session, note, reverted_from, saved_at
     FROM staffing_chains WHERE employee_id = ? AND version = ?";
pub(crate) const SELECT_CHAIN_HISTORY: &str =
    "SELECT version, chain, saved_by_user, saved_by_session, note, reverted_from, saved_at
     FROM staffing_chains WHERE employee_id = ? ORDER BY version DESC";
pub(crate) const SELECT_MAX_VERSION: &str =
    "SELECT MAX(version) AS v FROM staffing_chains WHERE employee_id = ?";
pub(crate) const INSERT_CHAIN: &str = "INSERT INTO staffing_chains
       (employee_id, version, chain, saved_by_user, saved_by_session, note, reverted_from, saved_at)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?)";
/// The organisation's employee row (schema owned by `aai-storage` migrations).
pub(crate) const SELECT_EMPLOYEE: &str =
    "SELECT id, company_id, name, role_kind, profile FROM employees WHERE id = ?";
