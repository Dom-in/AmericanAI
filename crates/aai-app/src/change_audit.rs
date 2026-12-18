//! Audit entries for changes made through the integration crates.
//!
//! Several of those crates authorise a change themselves (from the verified
//! `Actor`) and hand back what to record, because only `aai-security` writes
//! the audit trail. These helpers write that entry as the same actor. The
//! change has already been committed when they run, so a failure to record is
//! logged as an error rather than undoing it.

use crate::AppCore;
use aai_core::id::CompanyId;
use aai_security::{Actor, AuditEntry, AuditOutcome};
use serde_json::Value;

/// One change to record.
#[derive(Debug, Clone)]
pub struct ChangeRecord {
    /// Dotted action name, e.g. `budget.cap.set`.
    pub action: String,
    pub resource_kind: String,
    pub resource_id: Option<String>,
    pub company: Option<CompanyId>,
    pub details: Value,
}

impl ChangeRecord {
    pub fn new(action: impl Into<String>, resource_kind: impl Into<String>) -> Self {
        Self {
            action: action.into(),
            resource_kind: resource_kind.into(),
            resource_id: None,
            company: None,
            details: Value::Null,
        }
    }
    pub fn id(mut self, id: impl ToString) -> Self {
        self.resource_id = Some(id.to_string());
        self
    }
    pub fn company(mut self, company: CompanyId) -> Self {
        self.company = Some(company);
        self
    }
    pub fn details(mut self, details: Value) -> Self {
        self.details = details;
        self
    }
}

impl AppCore {
    /// Record a committed change made by `actor` in the audit trail.
    pub async fn record_change(&self, actor: &Actor, change: ChangeRecord) {
        let mut entry = AuditEntry::custom(
            actor,
            change.action.clone(),
            change.resource_kind,
            AuditOutcome::Allowed,
        )
        .with_details(change.details);
        if let Some(id) = change.resource_id {
            entry = entry.with_resource_id(id);
        }
        if let Some(company) = change.company {
            entry = entry.with_company(company);
        }
        if let Err(e) = self.security.audit().record(entry).await {
            tracing::error!(error = %e, action = %change.action, "a change was applied but could not be recorded in the audit trail");
        }
    }

    /// Record an aai-budget change from the audit data the budget gate returned.
    pub async fn record_budget_change(&self, actor: &Actor, data: &aai_budget::AuditData) {
        let mut details = serde_json::json!({
            "summary": data.summary,
            "details": data.details,
        });
        if let Some(e) = data.employee_id {
            details["employee_id"] = Value::String(e.to_string());
        }
        self.record_change(
            actor,
            ChangeRecord::new(data.action.clone(), data.resource_kind.clone())
                .id(&data.resource_id)
                .company(data.company_id)
                .details(details),
        )
        .await;
    }
}
