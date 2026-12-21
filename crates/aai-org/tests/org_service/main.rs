//! Integration tests for `OrgService`: companies, departments, employees, hierarchy.

#[path = "../common/mod.rs"]
mod common;

use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_core::{CoreError, EventKind, RiskLevel};
use aai_org::repo::EmployeeRepo;
use aai_org::{
    CompanyPatch, CompanyPolicy, EmployeePatch, EmploymentStatus, NewCompany, NewDepartment,
    OrgError, OrgService, RoleKind, tools,
};
use common::{Harness, ids, new_employee, profile};

mod chart;
mod comeback;
mod companies;
mod concurrency;
mod departments;
mod hierarchy;
mod hiring;
mod retirement;
mod status;
mod updates;
