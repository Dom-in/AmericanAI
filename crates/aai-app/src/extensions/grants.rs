//! Granting MCP servers, skills and the agent apps on this PC: the company must allow the grant
//! (`allowed_tools`) and the employee must hold it (`tool_permissions`).
//! Either one alone gives nothing.

use crate::AppCore;
use crate::ext_agents::staffed_on;
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_extagent::{PERM_CHANGE_FILES, PERM_EXTERNAL_AGENT};
use aai_org::{CompanyPatch, EmployeeProfile};
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Resource};
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionKind {
    Mcp,
    Skill,
    /// The agent apps on this PC, signed in with the owner's own account.
    AgentApps,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ExtensionGrant {
    /// `mcp.<slug>`, `skill.<package>/<name>` or `external_agent.run`.
    pub tool: String,
    pub kind: ExtensionKind,
    pub label: String,
    /// The server or skill still exists. A grant for one that does not can only be removed.
    pub known: bool,
    pub company_allows: bool,
    /// `None` when looking at the company only.
    pub employee_has: Option<bool>,
}

fn kind_of(tool: &str) -> Option<ExtensionKind> {
    if tool == PERM_EXTERNAL_AGENT {
        Some(ExtensionKind::AgentApps)
    } else if tool.starts_with("mcp.") && tool.len() > 4 {
        Some(ExtensionKind::Mcp)
    } else if tool.starts_with("skill.") && tool.len() > 6 {
        Some(ExtensionKind::Skill)
    } else {
        None
    }
}

/// Something an employee was given that has no effect: a run offers tools only
/// to work that uses them, and the first employee is set up without
/// (simple_start.rs).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Held {
    pub tool: String,
    /// The name of the app or skill; the tool itself for an own one.
    pub label: String,
}

/// What `profile` holds without effect, within what the company allows. The
/// vendor app does not count: it brings its own tools.
pub(crate) fn without_effect(profile: &EmployeeProfile, allowed: &[String]) -> Vec<String> {
    if profile.model_policy.requires_tools {
        return Vec::new();
    }
    let held = profile.tool_permissions.iter();
    held.filter(|t| *t != PERM_EXTERNAL_AGENT && allowed.contains(t))
        .cloned()
        .collect()
}

/// What else comes into effect when a person gives `given`.
pub(crate) fn also_in_effect(
    profile: &EmployeeProfile,
    allowed: &[String],
    given: &[&str],
) -> Vec<String> {
    let mut also = without_effect(profile, allowed);
    also.retain(|t| !given.contains(&t.as_str()));
    also
}

/// Refused unless `named`, what the screen showed the person, is exactly what
/// comes along (`given` itself does not matter).
pub(crate) fn same_as_named(also: &[String], given: &[&str], named: &[String]) -> CoreResult<()> {
    let shown: BTreeSet<&str> = named.iter().map(String::as_str).collect();
    let mut comes: BTreeSet<&str> = also.iter().map(String::as_str).collect();
    comes.extend(given.iter().filter(|t| shown.contains(*t)));
    if shown == comes {
        return Ok(());
    }
    Err(CoreError::Conflict(
        "what comes into effect with this has changed; look at the list again".into(),
    ))
}

/// After a person gave or took tools with a switch of their own: what is given
/// takes effect. Taking one back never puts others into effect; with the last
/// one gone, no AI that can use tools is needed any more. For someone who
/// works through an outside app, changing files is that app's, not a tool of
/// ours.
pub(crate) fn match_tool_use(profile: &mut EmployeeProfile, given: bool, outside: bool) {
    let mut tools = profile.tool_permissions.iter();
    let holds = tools.any(|t| t != PERM_EXTERNAL_AGENT && !(outside && t == PERM_CHANGE_FILES));
    let uses = &mut profile.model_policy.requires_tools;
    *uses = given || (holds && *uses);
}

impl AppCore {
    /// The agent apps, every MCP server and installed skill, and whether the company allows
    /// it and (with `employee`) whether the employee holds it.
    pub async fn extension_grants(
        &self,
        company: CompanyId,
        employee: Option<EmployeeId>,
    ) -> CoreResult<Vec<ExtensionGrant>> {
        let c = self.org.get_company(company).await?;
        let held = match employee {
            Some(e) => {
                let e = self.org.get_employee(e).await?;
                if e.company_id != company {
                    return Err(CoreError::Invalid(
                        "the employee does not work for this company".into(),
                    ));
                }
                Some(e.profile.tool_permissions)
            }
            None => None,
        };
        let mut known = self.mcp_slugs().await?;
        known.extend(self.skill_grants_available().await?);
        let mut items: Vec<ExtensionGrant> = Vec::new();
        let mut push = |tool: String, label: String, known: bool| {
            let Some(kind) = kind_of(&tool) else { return };
            if items.iter().any(|i| i.tool == tool) {
                return;
            }
            items.push(ExtensionGrant {
                company_allows: c.policy.allowed_tools.contains(&tool),
                employee_has: held.as_ref().map(|h| h.contains(&tool)),
                kind,
                label,
                known,
                tool,
            });
        };
        push(
            PERM_EXTERNAL_AGENT.to_string(),
            "Agent apps on this PC".to_string(),
            true,
        );
        for (tool, label) in known {
            push(tool, label, true);
        }
        // Grants left behind by a removed server or skill, so they can be removed too.
        for tool in c.policy.allowed_tools.iter().chain(held.iter().flatten()) {
            push(tool.clone(), tool.clone(), false);
        }
        Ok(items)
    }

    /// Allow or withdraw a grant for the company (`employee == None`) or give
    /// or take it from an employee. Taking back the agent apps also stops what
    /// runs in them on this grant. Human only, authorised and audited:
    /// giving an employee a grant widens its permissions.
    ///
    /// Someone whose work is set up without tools holds it without effect.
    pub async fn extension_grant_set(
        &self,
        actor: &Actor,
        company: CompanyId,
        employee: Option<EmployeeId>,
        tool: &str,
        granted: bool,
    ) -> CoreResult<()> {
        self.set_grant(actor, company, employee, tool, granted, None)
            .await
    }

    /// The switch a person clicks for one employee: what is given takes
    /// effect. `named`: see [`also_in_effect`].
    pub async fn extension_grant_switch(
        &self,
        actor: &Actor,
        company: CompanyId,
        employee: Option<EmployeeId>,
        tool: &str,
        granted: bool,
        named: &[String],
    ) -> CoreResult<()> {
        self.set_grant(actor, company, employee, tool, granted, Some(named))
            .await
    }

    async fn set_grant(
        &self,
        actor: &Actor,
        company: CompanyId,
        employee: Option<EmployeeId>,
        tool: &str,
        granted: bool,
        named: Option<&[String]>,
    ) -> CoreResult<()> {
        let tool = tool.trim();
        if kind_of(tool).is_none() {
            return Err(CoreError::Invalid(
                "only mcp.<server>, skill.<package>/<name> and external_agent.run grants are changed here".into(),
            ));
        }
        if granted {
            let current = self.extension_grants(company, employee).await?;
            if !current.iter().any(|g| g.tool == tool && g.known) {
                return Err(CoreError::NotFound {
                    entity: "MCP server or skill",
                    id: tool.to_string(),
                });
            }
        }
        let switch = named.filter(|_| tool != PERM_EXTERNAL_AGENT);
        let mut details = json!({ "grant": tool, "granted": granted, "company_id": company });
        let mut also = Vec::new();
        if let (true, Some(e), Some(_)) = (granted, employee, switch) {
            let allowed = self.org.get_company(company).await?.policy.allowed_tools;
            let profile = self.org.get_employee(e).await?.profile;
            also = also_in_effect(&profile, &allowed, &[tool]);
            details["also_in_effect"] = json!(also);
        }
        let (action, resource) = match employee {
            // Employees would work through the owner's own signed-in account,
            // so this is the owner's decision, as in the company's settings.
            None if granted && kind_of(tool) == Some(ExtensionKind::AgentApps) => {
                (Action::PolicyChange, Resource::Policy)
            }
            None => (Action::CompanyUpdate, Resource::Company(company)),
            Some(e) => (
                if granted {
                    Action::EmployeeGrantPermissions
                } else {
                    Action::EmployeeUpdate
                },
                Resource::Employee {
                    company,
                    employee: Some(e),
                },
            ),
        };
        self.security
            .require_and_record(actor, action, &resource, details)
            .await?;
        let r = match same_as_named(
            &also,
            &[tool],
            switch.filter(|_| granted).unwrap_or_default(),
        ) {
            Ok(()) => {
                self.store_grant(company, employee, tool, granted, switch.is_some())
                    .await
            }
            Err(e) => Err(e),
        };
        if r.is_ok()
            && granted
            && let Some(e) = employee
            && kind_of(tool) == Some(ExtensionKind::AgentApps)
        {
            crate::ext_agents::confirm_if_owner(&self.db, actor, e, &[tool.to_string()]).await;
        }
        if let Err(e) = &r {
            let entry = AuditEntry::new(actor, action, &resource, AuditOutcome::Failed)
                .with_reason(e.to_string())
                .with_details(json!({ "grant": tool, "company_id": company }));
            if let Err(audit) = self.security.audit().record(entry).await {
                tracing::error!(error = %audit, "could not record that a grant change was not applied");
            }
        } else if !granted && tool == PERM_EXTERNAL_AGENT {
            // The gate reads the permission only when an app starts.
            self.stop_ext_work_no_longer_allowed(company).await;
        }
        r
    }

    pub(crate) async fn apply_grant(
        &self,
        company: CompanyId,
        employee: Option<EmployeeId>,
        tool: &str,
        granted: bool,
    ) -> CoreResult<()> {
        self.store_grant(company, employee, tool, granted, false)
            .await
    }

    async fn store_grant(
        &self,
        company: CompanyId,
        employee: Option<EmployeeId>,
        tool: &str,
        granted: bool,
        switch: bool,
    ) -> CoreResult<()> {
        let set = |list: &mut Vec<String>| {
            list.retain(|t| t != tool);
            if granted {
                list.push(tool.to_string());
            }
        };
        match employee {
            None => {
                let mut policy = self.org.get_company(company).await?.policy;
                set(&mut policy.allowed_tools);
                self.org
                    .update_company(
                        company,
                        CompanyPatch {
                            policy: Some(policy),
                            ..Default::default()
                        },
                    )
                    .await?;
            }
            Some(e) => {
                let current = self.org.get_employee(e).await?;
                if current.company_id != company {
                    return Err(CoreError::Invalid(
                        "the employee does not work for this company".into(),
                    ));
                }
                let mut profile = current.profile;
                set(&mut profile.tool_permissions);
                if switch {
                    let outside = staffed_on(&self.db, e).await?.is_some();
                    match_tool_use(&mut profile, granted, outside);
                }
                self.org.update_profile(e, profile).await?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_extension_grants_are_handled_here() {
        assert_eq!(kind_of("mcp.github"), Some(ExtensionKind::Mcp));
        assert_eq!(kind_of("skill.builtin/writing"), Some(ExtensionKind::Skill));
        assert_eq!(kind_of(PERM_EXTERNAL_AGENT), Some(ExtensionKind::AgentApps));
        assert_eq!(kind_of("external_agent.other"), None);
        assert_eq!(kind_of("shell"), None);
        assert_eq!(kind_of("mcp."), None);
    }

    fn profile(tools: &[&str], uses: bool) -> EmployeeProfile {
        let mut p = EmployeeProfile {
            tool_permissions: tools.iter().map(|t| t.to_string()).collect(),
            ..Default::default()
        };
        p.model_policy.requires_tools = uses;
        p
    }

    #[test]
    fn only_giving_puts_tools_into_effect() {
        let after = |tools: &[&str], uses, given, outside| {
            let mut p = profile(tools, uses);
            match_tool_use(&mut p, given, outside);
            p.model_policy.requires_tools
        };
        assert!(after(&["shell.run"], false, true, false));
        assert!(!after(&["shell.run"], false, false, false));
        assert!(after(&["shell.run"], true, false, false));
        assert!(!after(&[], true, false, false));
        assert!(!after(&[PERM_EXTERNAL_AGENT], true, false, false));
        // Changing files belongs to the outside app they work through.
        let app = [PERM_EXTERNAL_AGENT, PERM_CHANGE_FILES];
        assert!(!after(&app, true, false, true));
        assert!(after(&app, true, false, false));
    }

    #[test]
    fn what_comes_along_must_be_exactly_what_was_shown() {
        let all: Vec<String> = ["fs.read", "shell.run", PERM_EXTERNAL_AGENT]
            .map(String::from)
            .into();
        let p = profile(&["fs.read", "shell.run", "git", PERM_EXTERNAL_AGENT], false);
        // Not what the company forbids, not the outside app, not itself.
        assert_eq!(without_effect(&p, &all), ["fs.read", "shell.run"]);
        let also = also_in_effect(&p, &all, &["fs.read"]);
        assert_eq!(also, ["shell.run"]);
        let ok = |named: &[&str]| {
            let named: Vec<String> = named.iter().map(|t| t.to_string()).collect();
            same_as_named(&also, &["fs.read"], &named).is_ok()
        };
        assert!(ok(&["shell.run"]) && ok(&["fs.read", "shell.run"]));
        assert!(!ok(&[]) && !ok(&["fs.read"]) && !ok(&["shell.run", "git"]));
        let in_effect = profile(&["shell.run"], true);
        assert!(without_effect(&in_effect, &all).is_empty());
    }
}
