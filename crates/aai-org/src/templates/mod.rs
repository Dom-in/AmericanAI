//! Company templates: ready-made organisations described as data.
//!
//! A [`CompanyTemplate`] is a plain tree (CEO, departments, heads, members,
//! sub-departments). `OrgService::create_company_from_template` walks that tree
//! generically, so adding a template means adding data, not code. The types are
//! serialisable so the UI can list them and users can later supply their own.

pub mod americasm_dev;
mod content_creator;
mod freelance_dev;
mod game_studio;
mod local_business;
mod names;
mod online_shop;
mod research_lab;
mod research_team;
mod software_studio;
mod solo_founder;
mod spec;
mod study_helper;

pub(crate) use names::persona_name;

use crate::error::{OrgError, OrgResult};
use crate::model::{CompanyPolicy, EmployeeProfile, ModelPolicy, Personality, RoleKind, Skill};
use crate::tools;
use aai_core::RiskLevel;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const SOFTWARE_STUDIO: &str = "software_studio";
pub const GAME_STUDIO: &str = "game_studio";
pub const RESEARCH_LAB: &str = "research_lab";
pub const SOLO_FOUNDER: &str = "solo_founder";
pub const AMERICASM_DEV: &str = "americasm_dev";
pub const ONLINE_SHOP: &str = "online_shop";
pub const CONTENT_CREATOR: &str = "content_creator";
pub const FREELANCE_DEV: &str = "freelance_dev";
pub const STUDY_HELPER: &str = "study_helper";
pub const LOCAL_BUSINESS: &str = "local_business";
pub const RESEARCH_TEAM: &str = "research_team";

/// One position in a template.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoleTemplate {
    /// Fixed employee name; when `None` a persona name is assigned at creation.
    #[serde(default)]
    pub name: Option<String>,
    pub title: String,
    pub role_kind: RoleKind,
    pub description: String,
    pub skills: Vec<Skill>,
    pub responsibilities: Vec<String>,
    pub personality: Personality,
    pub tool_permissions: Vec<String>,
    pub model_policy: ModelPolicy,
    pub decision_authority: RiskLevel,
}

impl RoleTemplate {
    /// The employee profile this role starts with.
    pub fn profile(&self) -> EmployeeProfile {
        EmployeeProfile {
            personality: self.personality.clone(),
            skills: self.skills.clone(),
            responsibilities: self.responsibilities.clone(),
            tool_permissions: self.tool_permissions.clone(),
            model_policy: self.model_policy.clone(),
            decision_authority: self.decision_authority,
            approval_policy: None,
            dotted_line_departments: Vec::new(),
            avatar: String::new(),
        }
    }
}

/// A department with its head, members and nested departments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DepartmentTemplate {
    pub name: String,
    pub description: String,
    /// Leads the department; reports to the parent department's head (or the CEO).
    pub head: RoleTemplate,
    /// Report to `head`.
    pub members: Vec<RoleTemplate>,
    #[serde(default)]
    pub sub_departments: Vec<DepartmentTemplate>,
}

impl DepartmentTemplate {
    /// Employees placed directly in this department (head included).
    pub fn headcount(&self) -> usize {
        1 + self.members.len()
    }
}

/// A whole organisation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompanyTemplate {
    /// Stable identifier, e.g. `"software_studio"`.
    pub id: String,
    pub name: String,
    /// One plain word the picker turns into a picture (`"store"`, `"code"`).
    /// Empty for templates saved before icons existed.
    #[serde(default)]
    pub icon: String,
    pub description: String,
    pub mission: String,
    /// First tasks the owner could give the new company, in plain words.
    #[serde(default)]
    pub starter_tasks: Vec<String>,
    pub ceo: RoleTemplate,
    pub departments: Vec<DepartmentTemplate>,
}

impl CompanyTemplate {
    /// Every department at any depth, parents before children.
    pub fn all_departments(&self) -> Vec<&DepartmentTemplate> {
        let mut out = Vec::new();
        let mut stack: Vec<&DepartmentTemplate> = self.departments.iter().rev().collect();
        while let Some(d) = stack.pop() {
            out.push(d);
            stack.extend(d.sub_departments.iter().rev());
        }
        out
    }

    /// Every role in the template, CEO first.
    pub fn roles(&self) -> Vec<&RoleTemplate> {
        let mut out = vec![&self.ceo];
        for d in self.all_departments() {
            out.push(&d.head);
            out.extend(d.members.iter());
        }
        out
    }

    /// Total number of employees the template creates.
    pub fn headcount(&self) -> usize {
        self.roles().len()
    }

    /// Check that the template is well-formed and fits inside `policy`.
    /// Run before anything is written, so a template either applies fully or not at all.
    pub fn validate(&self, policy: &CompanyPolicy) -> OrgResult<()> {
        if self.ceo.role_kind != RoleKind::Ceo {
            return Err(OrgError::Invalid(format!(
                "template \"{}\": the top role must be a CEO",
                self.name
            )));
        }
        let mut names = HashSet::new();
        let mut pending: Vec<(&DepartmentTemplate, RoleKind)> = self
            .departments
            .iter()
            .map(|d| (d, RoleKind::Ceo))
            .collect();
        while let Some((d, parent_kind)) = pending.pop() {
            if d.name.trim().is_empty() {
                return Err(OrgError::Invalid(format!(
                    "template \"{}\" has a department without a name",
                    self.name
                )));
            }
            if !names.insert(d.name.trim().to_lowercase()) {
                return Err(OrgError::Invalid(format!(
                    "template \"{}\" defines department \"{}\" more than once",
                    self.name, d.name
                )));
            }
            let head = d.head.role_kind;
            if head == RoleKind::Ceo || !head.can_manage() || head.rank() > parent_kind.rank() {
                return Err(OrgError::Invalid(format!(
                    "template \"{}\": department \"{}\" must be headed by a director or manager who does not outrank \
                     the level above",
                    self.name, d.name
                )));
            }
            if let Some(m) = d
                .members
                .iter()
                .find(|m| m.role_kind == RoleKind::Ceo || m.role_kind.rank() > head.rank())
            {
                return Err(OrgError::Invalid(format!(
                    "template \"{}\": \"{}\" in department \"{}\" outranks the department head",
                    self.name, m.title, d.name
                )));
            }
            if d.headcount() > policy.max_employees_per_department as usize {
                return Err(OrgError::PolicyLimit(format!(
                    "template department \"{}\" needs {} employees but the policy allows {} per department",
                    d.name,
                    d.headcount(),
                    policy.max_employees_per_department
                )));
            }
            pending.extend(d.sub_departments.iter().map(|s| (s, head)));
        }
        if self.headcount() > policy.max_employees as usize {
            return Err(OrgError::PolicyLimit(format!(
                "template \"{}\" needs {} employees but the policy allows {}",
                self.name,
                self.headcount(),
                policy.max_employees
            )));
        }
        for role in self.roles() {
            if role.title.trim().is_empty() {
                return Err(OrgError::Invalid(format!(
                    "template \"{}\" has a role without a title",
                    self.name
                )));
            }
            let forbidden = tools::missing_from(&role.tool_permissions, &policy.allowed_tools);
            if !forbidden.is_empty() {
                return Err(OrgError::PermissionDenied(format!(
                    "template role \"{}\" needs tools the company policy does not allow: {}",
                    role.title,
                    forbidden.join(", ")
                )));
            }
        }
        Ok(())
    }

    pub fn summary(&self) -> TemplateSummary {
        TemplateSummary {
            id: self.id.clone(),
            name: self.name.clone(),
            icon: self.icon.clone(),
            description: self.description.clone(),
            starter_tasks: self.starter_tasks.clone(),
            headcount: self.headcount(),
            departments: self
                .all_departments()
                .into_iter()
                .map(|d| d.name.clone())
                .collect(),
        }
    }
}

/// What a template picker needs to show.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateSummary {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub icon: String,
    pub description: String,
    #[serde(default)]
    pub starter_tasks: Vec<String>,
    pub headcount: usize,
    pub departments: Vec<String>,
}

/// All built-in templates.
pub fn all() -> Vec<CompanyTemplate> {
    [
        &software_studio::ORG,
        &game_studio::ORG,
        &research_lab::ORG,
        &solo_founder::ORG,
        &online_shop::ORG,
        &content_creator::ORG,
        &freelance_dev::ORG,
        &study_helper::ORG,
        &local_business::ORG,
        &research_team::ORG,
        &americasm_dev::ORG,
    ]
    .into_iter()
    .map(|org| org.build())
    .collect()
}

/// Look up a built-in template by id.
pub fn find(id: &str) -> Option<CompanyTemplate> {
    all().into_iter().find(|t| t.id == id)
}

/// Repository defaults (work branch, branch pattern, PR base, check plan) a
/// built-in template ships with, if any. Applying them is up to the caller.
pub fn repo_defaults(id: &str) -> Option<&'static americasm_dev::RepoDefaults> {
    (id == AMERICASM_DEV).then_some(&americasm_dev::REPO_DEFAULTS)
}

/// Summaries of all built-in templates, for a picker.
pub fn catalog() -> Vec<TemplateSummary> {
    all().iter().map(CompanyTemplate::summary).collect()
}

#[cfg(test)]
mod tests;
