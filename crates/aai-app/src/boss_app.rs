//! The boss (CEO) on a coding app signed in with the owner's own account,
//! instead of a model in AI accounts.
//!
//! * [`AppCore::boss_app_choices`] lists every connected coding app for the
//!   boss pickers, each with whether it can be the boss and, when not, why
//!   in plain words.
//! * [`AppCore::boss_app_set`] puts a company's boss on such an app (or back
//!   on AI accounts). Only the owner: the app runs on the owner's own account
//!   and plan. Audited.
//!
//! Only an app that can answer by itself can be the boss: the boss plans and
//! answers in it (`boss_planner`, `cli_chat`). An app that only opens in a
//! terminal the owner drives (Freebuff), or one that can work on tasks but
//! cannot answer by itself, is refused here and in
//! [`AppCore::ext_agent_set_staffing`], whoever asks.

use crate::AppCore;
use crate::boss_planner::BossCli;
use crate::change_audit::ChangeRecord;
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_extagent::accounts::profile_of;
use aai_extagent::chat::can_chat;
use aai_extagent::spec::RunStyle;
use aai_extagent::{ConnectionStatus, ExternalAgentSpec, PERM_EXTERNAL_AGENT, connection_status};
use aai_org::RoleKind;
use aai_security::Actor;
use serde::Serialize;
use serde_json::json;

/// Why a coding app cannot be the boss.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BossAppBlock {
    /// It only opens in a terminal the owner drives (Freebuff).
    TerminalOnly,
    /// It works on tasks but cannot answer by itself.
    NoChat,
    /// Turned off in AI accounts.
    TurnedOff,
    /// Its own status check says it is not signed in.
    NotSignedIn,
    /// The program is not on this computer.
    NotInstalled,
}

/// One coding app as the boss pickers show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BossAppChoice {
    pub agent_id: String,
    /// The app, e.g. "Claude Code".
    pub app: String,
    /// The account as the owner named it, e.g. "Claude Code (your
    /// subscription)" or "Claude Code – Work".
    pub label: String,
    /// The preset it is, while it keeps the preset's name: the pickers show
    /// that name in the owner's language, `label` otherwise.
    pub preset: Option<&'static str>,
    /// Whose plan it uses, e.g. "Claude"; `None` when the app has no
    /// sign-in profile.
    pub plan_of: Option<String>,
    pub can_be_boss: bool,
    pub block: Option<BossAppBlock>,
    /// Why not, in plain words, when `block` is set.
    pub reason: Option<String>,
}

/// The app's own name, without the "(your subscription)" kind of note.
pub(crate) fn app_name(spec: &ExternalAgentSpec) -> String {
    match profile_of(spec) {
        Some(p) => p.app.to_string(),
        None => spec
            .display_name
            .split(" (")
            .next()
            .unwrap_or(&spec.display_name)
            .trim()
            .to_string(),
    }
}

fn label(spec: &ExternalAgentSpec) -> String {
    match &spec.account_of {
        Some(_) => format!("{} – {}", app_name(spec), spec.display_name),
        None => spec.display_name.clone(),
    }
}

/// Why `spec` can never be the boss, whatever its state.
pub(crate) fn boss_refusal(spec: &ExternalAgentSpec) -> Option<(BossAppBlock, String)> {
    let app = app_name(spec);
    if spec.run_style == RunStyle::VisibleTerminalOnly {
        return Some((
            BossAppBlock::TerminalOnly,
            format!(
                "{app} only opens in a terminal you drive, so it cannot plan or answer by itself"
            ),
        ));
    }
    if !can_chat(spec) {
        return Some((
            BossAppBlock::NoChat,
            format!("{app} can work on tasks but cannot plan or answer by itself"),
        ));
    }
    None
}

/// [`boss_refusal`] as the error a command returns.
pub(crate) fn require_boss_capable(spec: &ExternalAgentSpec) -> CoreResult<()> {
    match boss_refusal(spec) {
        Some((_, reason)) => Err(CoreError::Invalid(format!(
            "{reason}; it cannot be the boss"
        ))),
        None => Ok(()),
    }
}

impl AppCore {
    /// The parts a boss on a coding app plans with.
    pub(crate) fn boss_cli(&self) -> BossCli {
        BossCli {
            db: self.db.clone(),
            budget: self.budget.clone(),
            ext_agents: self.ext_agents.clone(),
            helper_apps: self.helper_apps.clone(),
            folder: self.workspaces_dir().join(".chat-answers"),
            owner_offset: self.owner_offset,
        }
    }

    /// The coding app a company's boss plans and answers in, if any.
    pub async fn boss_app_of(&self, ceo: EmployeeId) -> CoreResult<Option<String>> {
        self.boss_cli().app_of(ceo).await
    }

    /// Every coding app connected in AI accounts, for the boss pickers. Asks
    /// each app's own status command whether it is signed in; reads nothing
    /// of its login.
    pub async fn boss_app_choices(&self) -> CoreResult<Vec<BossAppChoice>> {
        let saved = self.ext_agents.store.list_specs().await?;
        let rows = saved.into_iter().map(|s| async move {
            let spec = s.spec;
            let mut block = boss_refusal(&spec);
            if block.is_none() && !s.enabled {
                block = Some((
                    BossAppBlock::TurnedOff,
                    format!("{} is turned off in AI accounts", label(&spec)),
                ));
            }
            if block.is_none() {
                block = match connection_status(&spec, self.secrets.as_ref()).await {
                    Ok(ConnectionStatus::NotSignedIn) => Some((
                        BossAppBlock::NotSignedIn,
                        format!("{} is not signed in", label(&spec)),
                    )),
                    Ok(ConnectionStatus::CliMissing { .. }) => Some((
                        BossAppBlock::NotInstalled,
                        format!("{} is not installed on this computer", app_name(&spec)),
                    )),
                    // Signed in, or it cannot tell: planning says so if not.
                    _ => None,
                };
            }
            BossAppChoice {
                app: app_name(&spec),
                label: label(&spec),
                preset: aai_extagent::presets::preset_key(&spec),
                plan_of: profile_of(&spec).map(|p| p.account.to_string()),
                can_be_boss: block.is_none(),
                block: block.as_ref().map(|b| b.0),
                reason: block.map(|b| b.1),
                agent_id: spec.id,
            }
        });
        Ok(futures::future::join_all(rows).await)
    }

    /// The company's boss, who is not suspended.
    async fn company_ceo(&self, company: CompanyId) -> CoreResult<aai_org::Employee> {
        self.org
            .list_employees(company, false)
            .await?
            .into_iter()
            .find(|e| {
                e.role_kind == RoleKind::Ceo && e.status != aai_org::EmploymentStatus::Suspended
            })
            .ok_or_else(|| crate::planning::no_boss(company))
    }

    /// Check that `agent` can be the boss, before anything changes.
    pub(crate) async fn check_boss_app(&self, actor: &Actor, agent: &str) -> CoreResult<()> {
        crate::ext_agents::require_owner(actor)?;
        let stored = self
            .ext_agents
            .store
            .get_spec(agent)
            .await?
            .ok_or_else(|| {
                CoreError::Invalid(format!("{agent} has not been added in AI accounts yet"))
            })?;
        require_boss_capable(&stored.spec)?;
        if !stored.enabled {
            return Err(CoreError::Invalid(format!(
                "{} is turned off in AI accounts",
                label(&stored.spec)
            )));
        }
        Ok(())
    }

    /// Put `company`'s boss on the coding app `agent`, or back on AI
    /// accounts (`None`: its fallback chain decides again). The owner only.
    /// The boss is given the agent apps and allowed to answer through this
    /// app, both recorded like the owner's own switches.
    pub async fn boss_app_set(
        &self,
        actor: &Actor,
        company: CompanyId,
        agent: Option<&str>,
    ) -> CoreResult<()> {
        crate::ext_agents::require_owner(actor)?;
        if let Some(agent) = agent {
            self.check_boss_app(actor, agent).await?;
        }
        let ceo = self.company_ceo(company).await?;
        self.put_boss_on_app(actor, &ceo, agent).await?;
        self.record_change(
            actor,
            ChangeRecord::new("staffing.boss_app", "employee")
                .id(ceo.id)
                .company(company)
                .details(json!({ "agent_id": agent })),
        )
        .await;
        Ok(())
    }

    /// The writes behind [`Self::boss_app_set`], also used by the "New
    /// company" wizard. The caller checked `agent` with
    /// [`Self::check_boss_app`].
    pub(crate) async fn put_boss_on_app(
        &self,
        actor: &Actor,
        ceo: &aai_org::Employee,
        agent: Option<&str>,
    ) -> CoreResult<()> {
        let Some(agent) = agent else {
            return self.ext_agent_set_staffing(actor, ceo.id, None).await;
        };
        let company = self.org.get_company(ceo.company_id).await?;
        if !company
            .policy
            .allowed_tools
            .iter()
            .any(|t| t == PERM_EXTERNAL_AGENT)
        {
            self.extension_grant_set(actor, company.id, None, PERM_EXTERNAL_AGENT, true)
                .await?;
        }
        if !ceo
            .profile
            .tool_permissions
            .iter()
            .any(|t| t == PERM_EXTERNAL_AGENT)
        {
            self.extension_grant_set(actor, company.id, Some(ceo.id), PERM_EXTERNAL_AGENT, true)
                .await?;
        }
        self.ext_agent_set_staffing(actor, ceo.id, Some(agent))
            .await?;
        self.cli_chat_allow(actor, ceo.id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_extagent::presets;

    #[test]
    fn only_an_app_that_answers_by_itself_can_be_the_boss() {
        assert_eq!(boss_refusal(&presets::claude_code_subscription()), None);
        let (block, reason) = boss_refusal(&presets::freebuff()).unwrap();
        assert_eq!(block, BossAppBlock::TerminalOnly);
        assert_eq!(
            reason,
            "Freebuff only opens in a terminal you drive, so it cannot plan or answer by itself"
        );
        let (block, _) = boss_refusal(&presets::copilot_cli()).unwrap();
        assert_eq!(block, BossAppBlock::NoChat);
        let (block, _) = boss_refusal(&presets::claude_code_api_key()).unwrap();
        assert_eq!(block, BossAppBlock::NoChat, "a key belongs in AI accounts");
    }
}
