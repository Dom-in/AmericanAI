//! The switches of the Permissions screen: what a person can give an employee
//! or take back, each standing for one or more of the organisation's tools.
//!
//! Several tools can carry the same permission (`fs.write` and `docs.write`),
//! so taking an ability takes all of them; otherwise a switch could be off
//! while the employee still does it.

use super::Reason;
use super::lines::Group;
use aai_core::{CoreError, CoreResult};
use aai_org::tools as org;
use aai_tools::{ToolDescriptor, perm};
use aai_workforce::{BASELINE_PERMISSIONS, permissions_for};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ability {
    ReadFiles,
    InspectPrograms,
    ChangeFiles,
    RunCommands,
    BuildAndTest,
    UseInternet,
    SendMessages,
    UseGit,
    SuggestTasks,
}

pub(super) const ALL: [Ability; 9] = [
    Ability::ReadFiles,
    Ability::InspectPrograms,
    Ability::ChangeFiles,
    Ability::RunCommands,
    Ability::BuildAndTest,
    Ability::UseInternet,
    Ability::SendMessages,
    Ability::UseGit,
    Ability::SuggestTasks,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct AbilityState {
    pub ability: Ability,
    pub on: bool,
    /// The company allows it, so it can be switched on.
    pub company_allows: bool,
}

/// Permissions no employee can be given in this version.
const NOBODY: [&str; 3] = [
    perm::FS_SENSITIVE,
    perm::SHELL_UNRESTRICTED,
    perm::HTTP_LOCAL,
];

impl Ability {
    fn group(self) -> Group {
        match self {
            Self::ReadFiles => Group::FilesRead,
            Self::InspectPrograms => Group::Other,
            Self::ChangeFiles => Group::FilesChange,
            Self::RunCommands | Self::BuildAndTest => Group::Programs,
            Self::UseInternet => Group::Internet,
            Self::SendMessages => Group::Messages,
            Self::UseGit => Group::Git,
            Self::SuggestTasks => Group::OwnWork,
        }
    }

    /// `(given, taken)`: giving adds the first, taking removes all of them.
    fn tools(self) -> (&'static [&'static str], &'static [&'static str]) {
        match self {
            Self::ReadFiles => (&[org::FS_READ], &[org::FS_READ, org::CODE_SEARCH]),
            Self::InspectPrograms => (&["re.analyze"], &["re.analyze"]),
            Self::ChangeFiles => (&[org::FS_WRITE], &[org::FS_WRITE, org::DOCS_WRITE]),
            Self::RunCommands => (&[org::SHELL_RUN], &[org::SHELL_RUN]),
            Self::BuildAndTest => (
                &[org::BUILD_RUN, org::TESTS_RUN],
                &[org::BUILD_RUN, org::TESTS_RUN],
            ),
            Self::UseInternet => (
                &[org::WEB_SEARCH, org::WEB_FETCH],
                &[org::WEB_SEARCH, org::WEB_FETCH],
            ),
            Self::SendMessages => (&[org::MESSAGE_SEND], &[org::MESSAGE_SEND]),
            Self::UseGit => (&[org::GIT], &[org::GIT]),
            Self::SuggestTasks => (&[org::TASK_MANAGE], &[org::TASK_MANAGE]),
        }
    }

    pub(super) fn given(self) -> &'static [&'static str] {
        self.tools().0
    }

    /// Whether one of its tools carries `permission` (the baseline everyone
    /// has does not count).
    fn carries(self, permission: &str) -> bool {
        !BASELINE_PERMISSIONS.contains(&permission)
            && self
                .tools()
                .1
                .iter()
                .any(|t| permissions_for(&[t.to_string()]).has(permission))
    }

    fn company_allows(self, allowed: &[String]) -> bool {
        self.tools().0.iter().any(|t| has(allowed, t))
    }

    /// Change `tools` (an employee's stored list).
    pub(super) fn apply(
        self,
        tools: &mut Vec<String>,
        allowed: &[String],
        on: bool,
    ) -> CoreResult<()> {
        // A tool the company has stopped allowing does nothing, and would keep
        // any change of the list from being saved.
        tools.retain(|t| allowed.contains(t));
        let (given, taken) = self.tools();
        if !on {
            tools.retain(|t| !taken.contains(&t.as_str()));
            return Ok(());
        }
        if !self.company_allows(allowed) {
            return Err(CoreError::Conflict(
                "the company does not allow this for its employees".into(),
            ));
        }
        for t in given {
            if has(allowed, t) && !has(tools, t) {
                tools.push(t.to_string());
            }
        }
        Ok(())
    }
}

fn has(list: &[String], tool: &str) -> bool {
    list.iter().any(|t| t == tool)
}

/// The switches of `group`. An ability without any registered tool is left
/// out: switching it would do nothing.
pub(super) fn states(
    group: Group,
    registered: &[&ToolDescriptor],
    effective: &[String],
    allowed: &[String],
) -> Vec<AbilityState> {
    ALL.into_iter()
        .filter(|a| a.group() == group && registered.iter().any(|d| a.carries(&d.permission)))
        .map(|ability| AbilityState {
            ability,
            on: ability.tools().1.iter().any(|t| has(effective, t)),
            company_allows: ability.company_allows(allowed),
        })
        .collect()
}

/// Why an employee does not hold `permission`.
pub(super) fn why_missing(permission: &str, effective: &[String], allowed: &[String]) -> Reason {
    if NOBODY.contains(&permission) {
        return Reason::Nobody;
    }
    if BASELINE_PERMISSIONS.contains(&permission) {
        return Reason::NoAbilities;
    }
    let company_allows = if permission.starts_with("mcp.") {
        has(allowed, permission)
    } else {
        let mut carriers = ALL.into_iter().filter(|a| a.carries(permission)).peekable();
        if carriers.peek().is_none() {
            return Reason::Nobody;
        }
        carriers.any(|a| a.company_allows(allowed))
    };
    match (company_allows, effective.is_empty()) {
        (false, _) => Reason::CompanyOff,
        (true, true) => Reason::NoAbilities,
        (true, false) => Reason::NotGiven,
    }
}
