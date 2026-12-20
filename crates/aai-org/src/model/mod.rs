//! Domain types of the organisation subsystem.

mod company;
mod department;
mod employee;
mod profile;
mod status;

pub(crate) use company::validate_budget;
pub use company::{Company, CompanyPatch, CompanyPolicy, MAX_REVIEW_BACKLOG_LIMIT, NewCompany};
pub use department::{Department, NewDepartment};
pub use employee::{Employee, EmployeePatch, EmployeeSummary, NewEmployee, RoleKind};
pub use profile::{
    EmployeeProfile, ModelPolicy, Personality, Skill, avatar_seed, normalize_skill_name,
};
pub use status::{EmploymentStatus, TransitionDenied};

/// Trim a required text field, rejecting blank values with a clear message.
pub(crate) fn required_text(field: &str, value: &str) -> crate::OrgResult<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(crate::OrgError::Invalid(format!(
            "{field} must not be empty"
        )));
    }
    Ok(trimmed.to_string())
}

/// Serde helper distinguishing "field absent" (`None`) from "field set to null"
/// (`Some(None)`) in patch structs.
pub(crate) fn double_option<'de, T, D>(de: D) -> Result<Option<Option<T>>, D::Error>
where
    T: serde::Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    serde::Deserialize::deserialize(de).map(Some)
}
