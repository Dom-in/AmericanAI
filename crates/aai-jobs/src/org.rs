//! What this crate needs to know about the organisation, behind a trait.
//!
//! aai-jobs is a domain crate and does not depend on aai-org (see
//! ARCHITECTURE.md, "Dependency rule"). aai-app implements [`OrgDirectory`]
//! over `aai_org::OrgService`; tests use a fake. See WIRING.md.

use crate::error::JobsResult;
use aai_core::ApprovalPolicy;
use aai_core::id::{CompanyId, DepartmentId};
use serde::{Deserialize, Serialize};
use std::future::Future;

/// The parts of a company a job profile is checked against.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanyFacts {
    pub id: CompanyId,
    pub name: String,
    /// `CompanyPolicy::allowed_tools`: the hard ceiling on employee tools.
    pub allowed_tools: Vec<String>,
    /// `CompanyPolicy::approval_policy`.
    pub approval_policy: ApprovalPolicy,
}

impl CompanyFacts {
    pub fn allows_tool(&self, tool: &str) -> bool {
        self.allowed_tools.iter().any(|t| t == tool)
    }
}

/// Read-only access to the organisation.
pub trait OrgDirectory: Send + Sync {
    /// The company, or `None` if there is no such company.
    fn company(
        &self,
        id: CompanyId,
    ) -> impl Future<Output = JobsResult<Option<CompanyFacts>>> + Send;

    /// The company a department belongs to, or `None` if there is no such
    /// department.
    fn department_company(
        &self,
        id: DepartmentId,
    ) -> impl Future<Output = JobsResult<Option<CompanyId>>> + Send;
}
