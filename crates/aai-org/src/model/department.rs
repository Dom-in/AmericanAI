use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// A department of a company. Departments form a tree through `parent_id`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Department {
    pub id: DepartmentId,
    pub company_id: CompanyId,
    pub parent_id: Option<DepartmentId>,
    pub name: String,
    pub description: String,
    /// The employee leading the department, if one is appointed.
    pub head_id: Option<EmployeeId>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Input for creating a department.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewDepartment {
    pub company_id: CompanyId,
    #[serde(default)]
    pub parent_id: Option<DepartmentId>,
    pub name: String,
    #[serde(default)]
    pub description: String,
}

impl NewDepartment {
    pub fn new(company_id: CompanyId, name: impl Into<String>) -> Self {
        Self {
            company_id,
            parent_id: None,
            name: name.into(),
            description: String::new(),
        }
    }
}
