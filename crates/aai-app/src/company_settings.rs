//! Per-company safety switches that the settings screens read back.
//!
//! The switches are changed through their own services (`aai-budget`,
//! `aai-security` grants), which authorise and audit the change; this module
//! only reads them.

use crate::AppCore;
use aai_core::CoreResult;
use aai_core::id::CompanyId;
use serde::Serialize;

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
}
