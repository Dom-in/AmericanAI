//! Compact static notation for the built-in templates.
//!
//! The built-in organisations are written as `static` trees of these structs
//! (no allocation, checked at compile time) and converted into the public,
//! owned [`CompanyTemplate`] on demand. Role kinds follow from position: the
//! top role is the CEO, department heads are directors (managers for nested
//! departments) and members are specialists.

use super::{CompanyTemplate, DepartmentTemplate, RoleTemplate};
use crate::model::{ModelPolicy, Personality, RoleKind, Skill};
use crate::tools::*;
use aai_core::RiskLevel;

pub(super) struct Role {
    pub title: &'static str,
    pub about: &'static str,
    /// (skill name, level 1-5)
    pub skills: &'static [(&'static str, u8)],
    pub duties: &'static [&'static str],
    pub style: &'static str,
    pub traits: &'static [&'static str],
    pub tools: &'static [&'static str],
    /// Preferred model tier, 1-5.
    pub tier: u8,
    /// Needs a model that can look at images.
    pub vision: bool,
}

pub(super) struct Dept {
    pub name: &'static str,
    pub about: &'static str,
    pub head: Role,
    pub members: &'static [Role],
    pub subs: &'static [Dept],
}

pub(super) struct Org {
    pub id: &'static str,
    pub name: &'static str,
    /// One plain word the picker turns into a picture, e.g. `"store"`.
    pub icon: &'static str,
    pub about: &'static str,
    pub mission: &'static str,
    /// First tasks the owner could give the new company, in plain words.
    pub starter_tasks: &'static [&'static str],
    pub ceo: Role,
    pub depts: &'static [Dept],
}

// Tool sets shared by the built-in roles.
pub(super) const LEAD: &[&str] = &[
    FS_READ,
    CODE_SEARCH,
    WEB_SEARCH,
    DOCS_WRITE,
    TASK_MANAGE,
    MESSAGE_SEND,
];
pub(super) const ENG: &[&str] = &[
    FS_READ,
    FS_WRITE,
    CODE_SEARCH,
    SHELL_RUN,
    GIT,
    BUILD_RUN,
    TESTS_RUN,
    MESSAGE_SEND,
];
pub(super) const ENG_LEAD: &[&str] = &[
    FS_READ,
    FS_WRITE,
    CODE_SEARCH,
    SHELL_RUN,
    GIT,
    BUILD_RUN,
    TESTS_RUN,
    DOCS_WRITE,
    TASK_MANAGE,
    MESSAGE_SEND,
];
pub(super) const DATA: &[&str] = &[
    FS_READ,
    FS_WRITE,
    CODE_SEARCH,
    SHELL_RUN,
    DB_QUERY,
    DATA_ANALYZE,
    MESSAGE_SEND,
];
pub(super) const OPS: &[&str] = &[
    FS_READ,
    FS_WRITE,
    SHELL_RUN,
    GIT,
    BUILD_RUN,
    TESTS_RUN,
    DEPLOY,
    TASK_MANAGE,
    MESSAGE_SEND,
];
pub(super) const QA: &[&str] = &[
    FS_READ,
    FS_WRITE,
    CODE_SEARCH,
    SHELL_RUN,
    BUILD_RUN,
    TESTS_RUN,
    BROWSER,
    MESSAGE_SEND,
];
pub(super) const QA_LEAD: &[&str] = &[
    FS_READ,
    FS_WRITE,
    CODE_SEARCH,
    SHELL_RUN,
    BUILD_RUN,
    TESTS_RUN,
    BROWSER,
    DOCS_WRITE,
    TASK_MANAGE,
    MESSAGE_SEND,
];
pub(super) const RESEARCH: &[&str] = &[
    FS_READ,
    WEB_SEARCH,
    WEB_FETCH,
    BROWSER,
    DOCS_WRITE,
    DATA_ANALYZE,
    MESSAGE_SEND,
];
pub(super) const RESEARCH_LEAD: &[&str] = &[
    FS_READ,
    WEB_SEARCH,
    WEB_FETCH,
    BROWSER,
    DOCS_WRITE,
    DATA_ANALYZE,
    TASK_MANAGE,
    MESSAGE_SEND,
];
pub(super) const DESIGN: &[&str] = &[
    FS_READ,
    FS_WRITE,
    BROWSER,
    IMAGE_GENERATE,
    DOCS_WRITE,
    MESSAGE_SEND,
];
pub(super) const DESIGN_LEAD: &[&str] = &[
    FS_READ,
    FS_WRITE,
    BROWSER,
    IMAGE_GENERATE,
    DOCS_WRITE,
    WEB_SEARCH,
    TASK_MANAGE,
    MESSAGE_SEND,
];
pub(super) const SEC: &[&str] = &[
    FS_READ,
    CODE_SEARCH,
    SHELL_RUN,
    SECURITY_SCAN,
    WEB_SEARCH,
    DOCS_WRITE,
    MESSAGE_SEND,
];
pub(super) const SEC_LEAD: &[&str] = &[
    FS_READ,
    CODE_SEARCH,
    SHELL_RUN,
    SECURITY_SCAN,
    WEB_SEARCH,
    DOCS_WRITE,
    TASK_MANAGE,
    MESSAGE_SEND,
];
pub(super) const DOCS: &[&str] = &[
    FS_READ,
    FS_WRITE,
    CODE_SEARCH,
    DOCS_WRITE,
    WEB_SEARCH,
    MESSAGE_SEND,
];
pub(super) const DOCS_LEAD: &[&str] = &[
    FS_READ,
    FS_WRITE,
    CODE_SEARCH,
    DOCS_WRITE,
    WEB_SEARCH,
    TASK_MANAGE,
    MESSAGE_SEND,
];
/// A founder working alone does a bit of everything except shipping to production.
pub(super) const FOUNDER: &[&str] = &[
    FS_READ,
    FS_WRITE,
    CODE_SEARCH,
    SHELL_RUN,
    GIT,
    BUILD_RUN,
    TESTS_RUN,
    WEB_SEARCH,
    WEB_FETCH,
    DOCS_WRITE,
    TASK_MANAGE,
    MESSAGE_SEND,
];

// Small teams for newcomers: only grants that carry a real tool, and the
// fewest each role needs. Writing grants (`docs.write`) stay inside the
// company's workspace; nothing here can post, send mail or pay. Messages
// (`message.send`) go to colleagues and the owner, never outside the app.

/// Runs a small team: plans, looks things up, writes and hands out tasks.
pub(super) const SMALL_LEAD: &[&str] =
    &[FS_READ, WEB_SEARCH, DOCS_WRITE, TASK_MANAGE, MESSAGE_SEND];
/// Writes drafts from what the owner gives it.
pub(super) const WRITER: &[&str] = &[FS_READ, DOCS_WRITE, MESSAGE_SEND];
/// Writes drafts and may look things up on the web.
pub(super) const WRITER_WEB: &[&str] = &[FS_READ, WEB_SEARCH, DOCS_WRITE, MESSAGE_SEND];
/// Reads and checks; reports findings in its task, changes no file.
pub(super) const CHECKER_WEB: &[&str] = &[FS_READ, WEB_SEARCH, MESSAGE_SEND];
/// Reads code and runs the tests; changes no file.
pub(super) const CODE_REVIEW: &[&str] = &[FS_READ, CODE_SEARCH, SHELL_RUN, TESTS_RUN, MESSAGE_SEND];
/// Writes tests and runs them; no git, so nothing it does leaves the workspace.
pub(super) const TEST_WRITER: &[&str] = &[
    FS_READ,
    FS_WRITE,
    CODE_SEARCH,
    SHELL_RUN,
    TESTS_RUN,
    MESSAGE_SEND,
];

impl Role {
    fn build(&self, kind: RoleKind) -> RoleTemplate {
        let decision_authority = match kind {
            RoleKind::Ceo => RiskLevel::High,
            RoleKind::Director | RoleKind::Manager => RiskLevel::Medium,
            RoleKind::Specialist => RiskLevel::Low,
        };
        RoleTemplate {
            name: None,
            title: self.title.to_string(),
            role_kind: kind,
            description: self.about.to_string(),
            skills: self
                .skills
                .iter()
                .map(|(name, level)| Skill::new(*name, *level))
                .collect(),
            responsibilities: self.duties.iter().map(|d| (*d).to_string()).collect(),
            personality: Personality {
                communication_style: self.style.to_string(),
                traits: self.traits.iter().map(|t| (*t).to_string()).collect(),
            },
            tool_permissions: self.tools.iter().map(|t| (*t).to_string()).collect(),
            model_policy: ModelPolicy {
                preferred_tier: self.tier,
                requires_vision: self.vision,
                ..ModelPolicy::default()
            },
            decision_authority,
        }
    }
}

impl Dept {
    fn build(&self, head_kind: RoleKind) -> DepartmentTemplate {
        DepartmentTemplate {
            name: self.name.to_string(),
            description: self.about.to_string(),
            head: self.head.build(head_kind),
            members: self
                .members
                .iter()
                .map(|m| m.build(RoleKind::Specialist))
                .collect(),
            sub_departments: self
                .subs
                .iter()
                .map(|s| s.build(RoleKind::Manager))
                .collect(),
        }
    }
}

impl Org {
    pub(super) fn build(&self) -> CompanyTemplate {
        CompanyTemplate {
            id: self.id.to_string(),
            name: self.name.to_string(),
            icon: self.icon.to_string(),
            description: self.about.to_string(),
            mission: self.mission.to_string(),
            starter_tasks: self
                .starter_tasks
                .iter()
                .map(|t| (*t).to_string())
                .collect(),
            ceo: self.ceo.build(RoleKind::Ceo),
            departments: self
                .depts
                .iter()
                .map(|d| d.build(RoleKind::Director))
                .collect(),
        }
    }
}
