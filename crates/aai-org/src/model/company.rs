use crate::error::{OrgError, OrgResult};
use crate::tools;
use aai_core::id::CompanyId;
use aai_core::{ApprovalPolicy, OverlapMode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// A company of AI employees owned by the human user.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Company {
    pub id: CompanyId,
    pub name: String,
    pub description: String,
    pub mission: String,
    /// Spending cap for the whole company; `None` means no cap configured.
    pub monthly_budget_usd: Option<f64>,
    pub policy: CompanyPolicy,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Recruitment and approval settings of a company.
///
/// These are hard limits enforced in code; no employee (and no model output)
/// can exceed them. Only the owner changes them, through `update_company`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompanyPolicy {
    /// Maximum number of non-retired employees.
    pub max_employees: u32,
    /// Maximum number of non-retired employees in any single department.
    pub max_employees_per_department: u32,
    /// Whether hires requested by employees need approval before they happen.
    pub recruitment_requires_approval: bool,
    /// Maximum number of employees in the `working` status at the same time.
    pub max_concurrent_working: u32,
    /// Tool ids employees of this company may be granted at all.
    pub allowed_tools: Vec<String>,
    /// How risky actions are gated for this company.
    pub approval_policy: ApprovalPolicy,
    /// Tasks predicted to change the same files: run one after the other
    /// (default) or at the same time with a warning.
    pub parallel_overlap: OverlapMode,
    /// Hold new task starts while this many items (or more) wait in the
    /// owner's review inbox. `None` (the default) means no limit. Work
    /// already under way is never held by it.
    pub review_backlog_limit: Option<u32>,
}

/// Largest review-backlog limit the owner can set.
pub const MAX_REVIEW_BACKLOG_LIMIT: u32 = 50;

impl Default for CompanyPolicy {
    fn default() -> Self {
        Self {
            max_employees: 50,
            max_employees_per_department: 12,
            recruitment_requires_approval: true,
            max_concurrent_working: 4,
            allowed_tools: tools::standard_set(),
            approval_policy: ApprovalPolicy::default(),
            parallel_overlap: OverlapMode::default(),
            review_backlog_limit: None,
        }
    }
}

impl CompanyPolicy {
    pub fn allows_tool(&self, tool: &str) -> bool {
        self.allowed_tools.iter().any(|t| t == tool)
    }

    /// Validate the limits and normalise the tool list.
    pub(crate) fn sanitized(mut self) -> OrgResult<Self> {
        if self.max_employees == 0 {
            return Err(OrgError::Invalid(
                "policy.max_employees must be at least 1".into(),
            ));
        }
        if self.max_employees_per_department == 0 {
            return Err(OrgError::Invalid(
                "policy.max_employees_per_department must be at least 1".into(),
            ));
        }
        if self.max_concurrent_working == 0 {
            return Err(OrgError::Invalid(
                "policy.max_concurrent_working must be at least 1".into(),
            ));
        }
        if let Some(n) = self.review_backlog_limit
            && !(1..=MAX_REVIEW_BACKLOG_LIMIT).contains(&n)
        {
            return Err(OrgError::Invalid(format!(
                "policy.review_backlog_limit must be between 1 and {MAX_REVIEW_BACKLOG_LIMIT}"
            )));
        }
        self.allowed_tools = tools::normalize(self.allowed_tools);
        Ok(self)
    }
}

/// Input for creating a company.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewCompany {
    pub name: String,
    pub description: String,
    pub mission: String,
    pub monthly_budget_usd: Option<f64>,
    pub policy: CompanyPolicy,
}

impl NewCompany {
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Default::default()
        }
    }
}

/// Partial update of a company; `None` fields are left untouched.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompanyPatch {
    pub name: Option<String>,
    pub description: Option<String>,
    pub mission: Option<String>,
    /// `Some(None)` clears the budget, `Some(Some(x))` sets it.
    #[serde(deserialize_with = "super::double_option")]
    pub monthly_budget_usd: Option<Option<f64>>,
    pub policy: Option<CompanyPolicy>,
}

pub(crate) fn validate_budget(budget: Option<f64>) -> OrgResult<Option<f64>> {
    match budget {
        Some(b) if !b.is_finite() || b < 0.0 => Err(OrgError::Invalid(
            "monthly budget must be a non-negative, finite amount".into(),
        )),
        other => Ok(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_json_policy_gets_defaults() {
        let p: CompanyPolicy = serde_json::from_str("{}").unwrap();
        assert_eq!(p, CompanyPolicy::default());
        assert!(p.allows_tool(tools::GIT));
        assert!(!p.allows_tool("launch.missiles"));
    }

    #[test]
    fn zero_limits_are_rejected() {
        for p in [
            CompanyPolicy {
                max_employees: 0,
                ..Default::default()
            },
            CompanyPolicy {
                max_employees_per_department: 0,
                ..Default::default()
            },
            CompanyPolicy {
                max_concurrent_working: 0,
                ..Default::default()
            },
            CompanyPolicy {
                review_backlog_limit: Some(0),
                ..Default::default()
            },
            CompanyPolicy {
                review_backlog_limit: Some(MAX_REVIEW_BACKLOG_LIMIT + 1),
                ..Default::default()
            },
        ] {
            assert!(matches!(p.sanitized(), Err(OrgError::Invalid(_))));
        }
    }

    #[test]
    fn review_backlog_limit_is_off_by_default_and_kept_in_range() {
        assert_eq!(CompanyPolicy::default().review_backlog_limit, None);
        for n in [1, MAX_REVIEW_BACKLOG_LIMIT] {
            let p = CompanyPolicy {
                review_backlog_limit: Some(n),
                ..Default::default()
            };
            assert_eq!(p.sanitized().unwrap().review_backlog_limit, Some(n));
        }
    }

    #[test]
    fn patch_distinguishes_absent_from_null_budget() {
        let absent: CompanyPatch = serde_json::from_str(r#"{"name":"x"}"#).unwrap();
        assert_eq!(absent.monthly_budget_usd, None);
        let cleared: CompanyPatch = serde_json::from_str(r#"{"monthly_budget_usd":null}"#).unwrap();
        assert_eq!(cleared.monthly_budget_usd, Some(None));
        let set: CompanyPatch = serde_json::from_str(r#"{"monthly_budget_usd":12.5}"#).unwrap();
        assert_eq!(set.monthly_budget_usd, Some(Some(12.5)));
    }

    #[test]
    fn budget_must_be_sane() {
        assert!(validate_budget(Some(-1.0)).is_err());
        assert!(validate_budget(Some(f64::NAN)).is_err());
        assert_eq!(validate_budget(Some(10.0)).unwrap(), Some(10.0));
        assert_eq!(validate_budget(None).unwrap(), None);
    }
}
