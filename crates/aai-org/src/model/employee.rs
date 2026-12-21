use super::{EmployeeProfile, EmploymentStatus};
use aai_core::ApprovalPolicy;
use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Position of an employee in the hierarchy.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum RoleKind {
    Ceo,
    Director,
    Manager,
    #[default]
    Specialist,
}

impl RoleKind {
    pub const ALL: [Self; 4] = [Self::Ceo, Self::Director, Self::Manager, Self::Specialist];

    /// Seniority: higher outranks lower.
    pub fn rank(self) -> u8 {
        match self {
            Self::Ceo => 3,
            Self::Director => 2,
            Self::Manager => 1,
            Self::Specialist => 0,
        }
    }

    /// Whether employees of this kind may have people reporting to them.
    pub fn can_manage(self) -> bool {
        self != Self::Specialist
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ceo => "ceo",
            Self::Director => "director",
            Self::Manager => "manager",
            Self::Specialist => "specialist",
        }
    }
}

impl fmt::Display for RoleKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A persistent AI employee.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Employee {
    pub id: EmployeeId,
    pub company_id: CompanyId,
    pub department_id: Option<DepartmentId>,
    pub manager_id: Option<EmployeeId>,
    pub name: String,
    pub title: String,
    pub role_kind: RoleKind,
    pub description: String,
    pub status: EmploymentStatus,
    pub profile: EmployeeProfile,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Last time the employee entered an engaged status.
    pub last_active_at: Option<DateTime<Utc>>,
}

impl Employee {
    pub fn is_employed(&self) -> bool {
        self.status.is_employed()
    }
}

/// Input for hiring an employee directly (an owner-level operation).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewEmployee {
    pub company_id: CompanyId,
    #[serde(default)]
    pub department_id: Option<DepartmentId>,
    #[serde(default)]
    pub manager_id: Option<EmployeeId>,
    pub name: String,
    pub title: String,
    #[serde(default)]
    pub role_kind: RoleKind,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub profile: EmployeeProfile,
}

impl NewEmployee {
    pub fn new(
        company_id: CompanyId,
        name: impl Into<String>,
        title: impl Into<String>,
        role_kind: RoleKind,
    ) -> Self {
        Self {
            company_id,
            department_id: None,
            manager_id: None,
            name: name.into(),
            title: title.into(),
            role_kind,
            description: String::new(),
            profile: EmployeeProfile::default(),
        }
    }
}

/// Partial update of an employee's descriptive fields.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EmployeePatch {
    pub name: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    /// When they ask a person; see `EmployeeProfile::approval_policy`.
    pub approval_policy: Option<ApprovalPolicy>,
}

/// Compact view of an employee for org charts, lists and decisions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmployeeSummary {
    pub id: EmployeeId,
    pub name: String,
    pub title: String,
    pub role_kind: RoleKind,
    pub status: EmploymentStatus,
    pub department_id: Option<DepartmentId>,
    pub department_name: Option<String>,
    pub manager_id: Option<EmployeeId>,
    pub avatar: String,
}

impl EmployeeSummary {
    pub fn of(e: &Employee, department_name: Option<String>) -> Self {
        Self {
            id: e.id,
            name: e.name.clone(),
            title: e.title.clone(),
            role_kind: e.role_kind,
            status: e.status,
            department_id: e.department_id,
            department_name,
            manager_id: e.manager_id,
            avatar: e.profile.avatar.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_are_strictly_ordered() {
        assert!(RoleKind::Ceo.rank() > RoleKind::Director.rank());
        assert!(RoleKind::Director.rank() > RoleKind::Manager.rank());
        assert!(RoleKind::Manager.rank() > RoleKind::Specialist.rank());
        assert!(!RoleKind::Specialist.can_manage());
        assert!(RoleKind::Manager.can_manage());
    }

    #[test]
    fn as_str_matches_serde_representation() {
        for r in RoleKind::ALL {
            assert_eq!(
                serde_json::to_value(r).unwrap(),
                serde_json::Value::String(r.as_str().into())
            );
        }
    }
}
