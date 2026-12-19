//! "Check my setup" (aai-checkup): running the read-only checks and applying
//! one offered fix after the owner's click.
//!
//! A fix is only a descriptor ([`FixAction`]). Each one is carried out by the
//! existing authorised call it names (see aai-checkup's README), so the
//! permission check and the audit entry happen there. Every fix may only make
//! the setup stricter: a fix that would loosen a setting is refused here, even
//! though the underlying call would allow the owner to do it on its own screen.

use crate::AppCore;
use aai_checkup::{CheckContext, CheckupConfig, FixAction, Report};
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{ApprovalPolicy, CoreError, CoreResult};
use aai_org::CompanyPatch;
use aai_security::{Action, Actor, Resource};
use serde::Serialize;
use serde_json::json;
use std::str::FromStr;

/// What applying a fix did.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum FixOutcome {
    /// Nothing was changed: the front end opens `route`.
    Navigate { route: String },
    /// The change was made; `summary` says what, in plain words.
    Applied { summary: String },
}

/// How strict an approval policy is; higher is stricter.
fn strictness(p: ApprovalPolicy) -> u8 {
    match p {
        ApprovalPolicy::AllowWithinLimits => 0,
        ApprovalPolicy::AskForHighRisk => 1,
        ApprovalPolicy::AlwaysAsk => 2,
    }
}

fn parse<T: FromStr>(what: &str, raw: &str) -> CoreResult<T> {
    raw.parse()
        .map_err(|_| CoreError::Invalid(format!("the fix names an invalid {what}: {raw}")))
}

impl AppCore {
    /// Run every check against this installation's data.
    pub async fn checkup(&self, config: &CheckupConfig) -> Report {
        aai_checkup::run_checkup(&self.db, config, &CheckContext::from_environment()).await
    }

    /// Apply one fix the owner clicked. `actor` must be the signed-in human;
    /// the authorised call behind each fix checks and audits it.
    pub async fn checkup_apply_fix(
        &self,
        actor: &Actor,
        fix: &FixAction,
    ) -> CoreResult<FixOutcome> {
        if !matches!(actor, Actor::Human(_)) {
            return Err(CoreError::PermissionDenied(
                "only a signed-in person can apply a setup fix".into(),
            ));
        }
        match fix {
            FixAction::OpenScreen { route } => Ok(FixOutcome::Navigate {
                route: route.clone(),
            }),
            FixAction::BackUpNow => {
                self.backup_create(actor, None).await?;
                Ok(applied("A backup was made"))
            }
            FixAction::SetCompanyApprovalPolicy { company_id, policy } => {
                let id: CompanyId = parse("company", company_id)?;
                let current = self.org.get_company(id).await?;
                if strictness(*policy) < strictness(current.policy.approval_policy) {
                    return Err(CoreError::Invalid(
                        "a setup fix may only make the approval policy stricter".into(),
                    ));
                }
                let mut policy_after = current.policy.clone();
                policy_after.approval_policy = *policy;
                self.admin_update_company(actor, id, policy_patch(policy_after))
                    .await?;
                Ok(applied(&format!(
                    "The approval policy of {} was changed",
                    current.name
                )))
            }
            FixAction::RequireRecruitmentApproval { company_id } => {
                let id: CompanyId = parse("company", company_id)?;
                let current = self.org.get_company(id).await?;
                let mut policy_after = current.policy.clone();
                policy_after.recruitment_requires_approval = true;
                self.admin_update_company(actor, id, policy_patch(policy_after))
                    .await?;
                Ok(applied(&format!(
                    "Hires in {} now need your approval",
                    current.name
                )))
            }
            FixAction::SetEmployeeDecisionAuthority { employee_id, level } => {
                let id: EmployeeId = parse("employee", employee_id)?;
                let employee = self.org.get_employee(id).await?;
                let before = employee.profile.decision_authority;
                if *level > before {
                    return Err(CoreError::Invalid(
                        "a setup fix may only lower an employee's decision authority".into(),
                    ));
                }
                self.security
                    .require_and_record(
                        actor,
                        Action::EmployeeUpdate,
                        &Resource::Employee {
                            company: employee.company_id,
                            employee: Some(id),
                        },
                        json!({
                            "change": "decision_authority",
                            "before": before,
                            "after": level,
                            "via": "checkup",
                        }),
                    )
                    .await?;
                let mut profile = employee.profile.clone();
                profile.decision_authority = *level;
                self.org.update_profile(id, profile).await?;
                Ok(applied(&format!(
                    "The decision authority of {} was lowered",
                    employee.name
                )))
            }
            FixAction::RequireMcpToolApproval { server_id, tool } => {
                let id: aai_mcp::McpServerId = parse("MCP server", server_id)?;
                self.mcp_set_tool_approval(actor, id, tool, true).await?;
                Ok(applied(&format!(
                    "Every call of {tool} now waits for approval"
                )))
            }
            FixAction::DisableSkillPackage { package_id } => {
                self.skill_package_set_enabled(actor, package_id, false)
                    .await?;
                Ok(applied("The skill package was switched off"))
            }
            FixAction::RevokeBridgePeer { .. } => Err(CoreError::Invalid(
                "unpairing a device is not available yet: the app has no Bridge device command; \
                 unpair it on the device screen of the Bridge service"
                    .into(),
            )),
        }
    }
}

fn applied(summary: &str) -> FixOutcome {
    FixOutcome::Applied {
        summary: summary.to_string(),
    }
}

fn policy_patch(policy: aai_org::CompanyPolicy) -> CompanyPatch {
    CompanyPatch {
        policy: Some(policy),
        ..Default::default()
    }
}
