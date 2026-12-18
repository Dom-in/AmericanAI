//! What a query is restricted to, and paging for long lists.

use aai_core::id::{AccountId, CompanyId, DepartmentId, EmployeeId, ProjectId};
use serde::{Deserialize, Serialize};

/// Restrictions shared by all queries. Every field is optional; `None` means
/// "do not restrict". Each query documents which dimensions it can honour,
/// and [`Filter::ignored_by`] names the ones it cannot, so a report can say
/// "the model filter does not apply to this section" instead of silently
/// showing unfiltered numbers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filter {
    pub company: Option<CompanyId>,
    pub department: Option<DepartmentId>,
    pub project: Option<ProjectId>,
    pub employee: Option<EmployeeId>,
    /// Provider label exactly as stored in `provider_accounts.provider`.
    pub provider: Option<String>,
    pub account: Option<AccountId>,
    pub model: Option<String>,
    /// `tasks.spec.kind`, e.g. "rust_development".
    pub task_kind: Option<String>,
}

/// One filterable dimension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dimension {
    Company,
    Department,
    Project,
    Employee,
    Provider,
    Account,
    Model,
    TaskKind,
}

impl Dimension {
    pub const ALL: [Dimension; 8] = [
        Dimension::Company,
        Dimension::Department,
        Dimension::Project,
        Dimension::Employee,
        Dimension::Provider,
        Dimension::Account,
        Dimension::Model,
        Dimension::TaskKind,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Dimension::Company => "company",
            Dimension::Department => "department",
            Dimension::Project => "project",
            Dimension::Employee => "employee",
            Dimension::Provider => "provider",
            Dimension::Account => "account",
            Dimension::Model => "model",
            Dimension::TaskKind => "task kind",
        }
    }
}

impl Filter {
    pub fn company(company: CompanyId) -> Self {
        Self {
            company: Some(company),
            ..Self::default()
        }
    }

    pub fn is_set(&self, d: Dimension) -> bool {
        match d {
            Dimension::Company => self.company.is_some(),
            Dimension::Department => self.department.is_some(),
            Dimension::Project => self.project.is_some(),
            Dimension::Employee => self.employee.is_some(),
            Dimension::Provider => self.provider.is_some(),
            Dimension::Account => self.account.is_some(),
            Dimension::Model => self.model.is_some(),
            Dimension::TaskKind => self.task_kind.is_some(),
        }
    }

    /// The dimensions that are set on this filter but that a query honouring
    /// only `supported` cannot apply.
    pub fn ignored_by(&self, supported: &[Dimension]) -> Vec<Dimension> {
        Dimension::ALL
            .into_iter()
            .filter(|d| self.is_set(*d) && !supported.contains(d))
            .collect()
    }
}

/// Paging for lists that can be long.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub limit: u32,
    pub offset: u32,
}

impl Page {
    pub const MAX_LIMIT: u32 = 500;

    pub fn new(limit: u32, offset: u32) -> Self {
        Self {
            limit: limit.clamp(1, Self::MAX_LIMIT),
            offset,
        }
    }

    pub fn first(limit: u32) -> Self {
        Self::new(limit, 0)
    }

    pub(crate) fn limit_i64(self) -> i64 {
        i64::from(self.limit.clamp(1, Self::MAX_LIMIT))
    }

    pub(crate) fn offset_i64(self) -> i64 {
        i64::from(self.offset)
    }
}

impl Default for Page {
    fn default() -> Self {
        Self::first(50)
    }
}

/// A page of a list, with the total so a UI can render a pager.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Paged<T> {
    pub items: Vec<T>,
    pub total: u64,
    pub page: Page,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignored_dimensions_are_reported() {
        let f = Filter {
            company: Some(CompanyId::new()),
            model: Some("m".into()),
            ..Filter::default()
        };
        assert_eq!(f.ignored_by(&[Dimension::Company]), vec![Dimension::Model]);
        assert!(f.ignored_by(&Dimension::ALL).is_empty());
    }

    #[test]
    fn page_limits_are_clamped() {
        assert_eq!(Page::new(0, 0).limit, 1);
        assert_eq!(Page::new(10_000, 3).limit, Page::MAX_LIMIT);
    }
}
