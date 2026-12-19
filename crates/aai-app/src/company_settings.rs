//! Per-company safety switches that the settings screens read back, and the
//! owner's acceptance of a looser permission in a setup import.
//!
//! The switches are changed through their own services (`aai-budget`,
//! `aai-security` grants), which authorise and audit the change; this module
//! only reads them. Accepting an import permission is a security decision:
//! only a verified person may make it, and it is put on the audit trail
//! before the plan changes.

use crate::AppCore;
use aai_bundle::{ImportPlan, PermissionChange};
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};
use aai_security::{Action, Actor, Resource};
use serde::Serialize;
use serde_json::json;

/// The company switches the Budgets and Permissions screens show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CompanySafetySettings {
    /// Unattended work may go on under a money cap when some prices are
    /// unknown. Default: no.
    pub allow_unpriced: bool,
    /// Standing approval grants are forbidden in this company. Default: no.
    pub forbid_standing_grants: bool,
}

impl AppCore {
    /// The stored safety switches of one company.
    pub async fn company_safety_settings(
        &self,
        company: CompanyId,
    ) -> CoreResult<CompanySafetySettings> {
        // Unknown companies are refused rather than read as defaults.
        self.org.get_company(company).await?;
        Ok(CompanySafetySettings {
            allow_unpriced: self.budget.allow_unpriced(company).await?,
            forbid_standing_grants: self.grants.forbids_standing(company).await?,
        })
    }

    /// Accept one permission change of an import preview: the bundle's looser
    /// setting is then applied instead of this installation's default.
    ///
    /// Only a verified person may accept, and the acceptance needs the
    /// `policy.change` permission. It is recorded in the audit trail (what
    /// the bundle asked for, and the default it replaces) before the plan
    /// changes. Returns the accepted change.
    pub async fn accept_import_permission(
        &self,
        actor: &Actor,
        plan: &mut ImportPlan,
        change_id: &str,
    ) -> CoreResult<PermissionChange> {
        if !actor.is_human() {
            return Err(CoreError::PermissionDenied(
                "only a signed-in person can accept a looser permission from an import".into(),
            ));
        }
        let change = plan
            .permission_changes
            .iter()
            .find(|c| c.id == change_id)
            .cloned()
            .ok_or_else(|| CoreError::not_found("permission change", change_id))?;
        if change.accepted {
            return Ok(change);
        }
        self.security
            .require_and_record(
                actor,
                Action::PolicyChange,
                &Resource::App,
                json!({
                    "bundle_permission_accepted": change.id,
                    "company_name": plan.company_name,
                    "subject": change.subject_label,
                    "setting": change.setting,
                    "requested": change.requested,
                    "default": change.default,
                }),
            )
            .await?;
        plan.accept_permission(change_id)
            .map_err(|e| CoreError::Invalid(e.to_string()))?;
        Ok(PermissionChange {
            accepted: true,
            ..change
        })
    }
}
