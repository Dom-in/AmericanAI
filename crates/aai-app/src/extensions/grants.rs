//! Granting MCP servers, skills and the agent apps on this PC: the company must allow the grant
//! (`allowed_tools`) and the employee must hold it (`tool_permissions`).
//! Either one alone gives nothing.

use crate::AppCore;
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_extagent::PERM_EXTERNAL_AGENT;
use aai_org::{CompanyPatch, EmployeeProfile};
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Resource};
use serde::Serialize;
use serde_json::json;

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

/// After the owner gave or took tools. A run offers tools only to work that
/// uses them, and the first employee is set up without (simple_start.rs), so
/// what is given would otherwise do nothing. The vendor app does not count:
/// it brings its own tools. Taking one back never puts others into effect;
/// with the last one gone, no AI that can use tools is needed any more.
pub(crate) fn match_tool_use(profile: &mut EmployeeProfile, given: bool) {
    let mut tools = profile.tool_permissions.iter();
    let holds = tools.any(|t| t != PERM_EXTERNAL_AGENT);
    let uses = &mut profile.model_policy.requires_tools;
    *uses = holds && (given || *uses);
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
    pub async fn extension_grant_set(
        &self,
        actor: &Actor,
        company: CompanyId,
        employee: Option<EmployeeId>,
        tool: &str,
        granted: bool,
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
            .require_and_record(
                actor,
                action,
                &resource,
                json!({ "grant": tool, "granted": granted, "company_id": company }),
            )
            .await?;
        let r = self.apply_grant(company, employee, tool, granted).await;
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
                if tool != PERM_EXTERNAL_AGENT {
                    match_tool_use(&mut profile, granted);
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
}
