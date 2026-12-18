//! Company templates: ready-made organisations described as data.
//!
//! A [`CompanyTemplate`] is a plain tree (CEO, departments, heads, members,
//! sub-departments). `OrgService::create_company_from_template` walks that tree
//! generically, so adding a template means adding data, not code. The types are
//! serialisable so the UI can list them and users can later supply their own.

pub mod americasm_dev;
mod game_studio;
mod names;
mod research_lab;
mod software_studio;
mod solo_founder;
mod spec;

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
    pub description: String,
    pub mission: String,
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
            description: self.description.clone(),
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
    pub description: String,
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
mod tests {
    use super::*;

    #[test]
    fn builtin_templates_are_valid_under_the_default_policy() {
        let policy = CompanyPolicy::default();
        let templates = all();
        assert_eq!(templates.len(), 5);
        let mut ids = HashSet::new();
        for t in &templates {
            assert!(ids.insert(t.id.clone()), "duplicate template id {}", t.id);
            t.validate(&policy)
                .unwrap_or_else(|e| panic!("{}: {e}", t.id));
            for role in t.roles() {
                let ctx = format!("{} / {}", t.id, role.title);
                assert!(!role.description.is_empty(), "{ctx}: description");
                assert!(role.skills.len() >= 3, "{ctx}: skills");
                assert!(role.responsibilities.len() >= 2, "{ctx}: responsibilities");
                assert!(
                    !role.personality.communication_style.is_empty(),
                    "{ctx}: style"
                );
                assert!(!role.personality.traits.is_empty(), "{ctx}: traits");
                assert!(!role.tool_permissions.is_empty(), "{ctx}: tools");
                role.profile()
                    .sanitized(&role.title)
                    .unwrap_or_else(|e| panic!("{ctx}: {e}"));
            }
        }
    }

    #[test]
    fn software_studio_has_the_specified_structure() {
        let t = find(SOFTWARE_STUDIO).unwrap();
        let depts: Vec<&str> = t.departments.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            depts,
            [
                "Research",
                "Development",
                "Quality Assurance",
                "Design",
                "Operations",
                "Security",
                "Documentation"
            ]
        );
        for d in &t.departments {
            assert_eq!(d.head.role_kind, RoleKind::Director, "{}", d.name);
            assert!(!d.members.is_empty(), "{}", d.name);
            assert!(
                d.members
                    .iter()
                    .all(|m| m.role_kind == RoleKind::Specialist)
            );
        }
        let titles = |name: &str| -> Vec<String> {
            let d = t.departments.iter().find(|d| d.name == name).unwrap();
            d.members.iter().map(|m| m.title.clone()).collect()
        };
        assert_eq!(
            titles("Development"),
            [
                "Rust Developer",
                "Frontend Developer",
                "Backend Developer",
                "Database Engineer",
                "DevOps Engineer"
            ]
        );
        assert_eq!(
            titles("Quality Assurance"),
            [
                "Manual Tester",
                "Automated Tester",
                "Performance Tester",
                "Regression Tester"
            ]
        );
    }

    #[test]
    fn solo_founder_is_just_a_ceo() {
        let t = find(SOLO_FOUNDER).unwrap();
        assert_eq!(t.headcount(), 1);
        assert!(t.departments.is_empty());
        assert_eq!(t.ceo.role_kind, RoleKind::Ceo);
    }

    #[test]
    fn nested_departments_are_listed_parents_first() {
        let t = find(GAME_STUDIO).unwrap();
        let names: Vec<&str> = t
            .all_departments()
            .iter()
            .map(|d| d.name.as_str())
            .collect();
        let parent = names.iter().position(|n| *n == "Engineering").unwrap();
        let child = names.iter().position(|n| *n == "Tools & Pipeline").unwrap();
        assert!(parent < child);
        assert_eq!(
            t.headcount(),
            1 + t
                .all_departments()
                .iter()
                .map(|d| d.headcount())
                .sum::<usize>()
        );
    }

    #[test]
    fn validation_rejects_templates_that_do_not_fit_the_policy() {
        let t = find(SOFTWARE_STUDIO).unwrap();
        let small = CompanyPolicy {
            max_employees: 5,
            ..Default::default()
        };
        assert!(matches!(t.validate(&small), Err(OrgError::PolicyLimit(_))));
        let narrow = CompanyPolicy {
            max_employees_per_department: 2,
            ..Default::default()
        };
        assert!(matches!(t.validate(&narrow), Err(OrgError::PolicyLimit(_))));
        let no_tools = CompanyPolicy {
            allowed_tools: vec![tools::FS_READ.into()],
            ..Default::default()
        };
        assert!(matches!(
            t.validate(&no_tools),
            Err(OrgError::PermissionDenied(_))
        ));
    }

    #[test]
    fn validation_rejects_malformed_trees() {
        let policy = CompanyPolicy::default();
        let base = find(SOFTWARE_STUDIO).unwrap();

        let mut t = base.clone();
        t.ceo.role_kind = RoleKind::Director;
        assert!(matches!(t.validate(&policy), Err(OrgError::Invalid(_))));

        let mut t = base.clone();
        t.departments[1].name = "research".into();
        assert!(
            matches!(t.validate(&policy), Err(OrgError::Invalid(m)) if m.contains("more than once"))
        );

        let mut t = base.clone();
        t.departments[0].head.role_kind = RoleKind::Specialist;
        assert!(matches!(t.validate(&policy), Err(OrgError::Invalid(_))));

        let mut t = base.clone();
        t.departments[0].members[0].role_kind = RoleKind::Ceo;
        assert!(matches!(t.validate(&policy), Err(OrgError::Invalid(m)) if m.contains("outranks")));
    }

    #[test]
    fn templates_roundtrip_through_json() {
        for t in all() {
            let json = serde_json::to_string(&t).unwrap();
            assert_eq!(serde_json::from_str::<CompanyTemplate>(&json).unwrap(), t);
        }
        assert_eq!(catalog().len(), 5);
    }
}
