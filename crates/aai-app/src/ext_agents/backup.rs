//! What happens when the agent app an employee works through reports that its
//! usage limit is reached: the task waits for the reset (the default), or the
//! owner's backups carry it on until then ([`super::handover`]).
//!
//! A backup is another vendor's agent app, or a model the app's engine runs
//! through the router on an API key or on this computer. Never another account
//! or login of the same vendor's app, nor two apps of one company in a list:
//! that would get around the vendor's limit for one account. An app whose
//! company cannot be told for sure is never a backup, and while any app of a
//! company reports its limit, none of that company's carries on. An app on the
//! owner's own sign-in is the owner's to choose, not an admin's. These rules
//! are checked here, when the list is saved, and again before every handover,
//! whatever the list says.

use super::staffing::staffed_on;
use super::usage::{observed, waiting_for_reset};
use crate::AppCore;
use aai_core::id::{AccountId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_extagent::accounts::{same_vendor, vendor_of};
use aai_extagent::{AuthMode, ExternalAgentSpec, FileWork, PERM_CHANGE_FILES, RunStyle};
use aai_gateway::AuthMethod;
use aai_security::{Action, Actor, Resource};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// More than anyone needs in turn.
pub const MAX_BACKUPS: usize = 5;

fn plan_key(employee: EmployeeId) -> String {
    format!("ext_agent.at_limit.{employee}")
}

/// What happens when the employee's agent app reaches its limit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AtLimit {
    /// The task waits for the reset the vendor reported.
    #[default]
    Wait,
    /// The first usable backup carries the task on until the reset.
    HandOver,
}

/// One backup the owner chose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Backup {
    /// Another vendor's agent app, by its id.
    App { agent: String },
    /// A model the engine runs.
    Model {
        account_id: AccountId,
        model_id: String,
    },
}

/// The owner's choice for one employee.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitPlan {
    #[serde(default)]
    pub at_limit: AtLimit,
    /// Tried in this order.
    #[serde(default)]
    pub backups: Vec<Backup>,
}

/// The list as it is kept: also whether the owner saved it, as only the
/// owner may hand work to an app on the owner's own sign-in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct SavedPlan {
    #[serde(flatten)]
    pub plan: LimitPlan,
    #[serde(default)]
    pub by_owner: bool,
}

/// What a backup costs, as far as it is known. No quota is ever invented.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupCost {
    /// Another vendor's app on its own plan, with that vendor's own limits.
    OwnPlan,
    /// Billed per message on an API key.
    PaidPerMessage,
    /// A model on this computer.
    Free,
}

/// Why a backup cannot carry a task on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unusable {
    /// The same vendor as the employee's app: never.
    SameVendor,
    /// Not there (any more).
    NotFound,
    /// Switched off, or not added yet.
    Off,
    /// It only opens a window for the owner to drive.
    VisibleOnly,
    /// It refuses to change files when nobody is there to ask.
    NoFileChanges,
    /// A personal sign-in plan, not an API key or a local model.
    NotKeyOrLocal,
    /// The employee may not change files.
    FilesNotAllowed,
    /// It, or another app of its company, reported a limit; it is skipped
    /// until the reset.
    AtLimit,
    /// Which company makes it, or the employee's app, cannot be told for
    /// sure (started through another program, renamed, a custom program).
    UnknownVendor,
    /// Another backup in the list is of the same company.
    TwoOfOneVendor,
    /// It runs on the owner's own sign-in and the owner did not choose it.
    OwnerOnly,
}

impl Unusable {
    /// As the screen knows it.
    pub fn code(self) -> &'static str {
        match self {
            Self::SameVendor => "same_vendor",
            Self::NotFound => "not_found",
            Self::Off => "off",
            Self::VisibleOnly => "visible_only",
            Self::NoFileChanges => "no_file_changes",
            Self::NotKeyOrLocal => "not_key_or_local",
            Self::FilesNotAllowed => "files_not_allowed",
            Self::AtLimit => "at_limit",
            Self::UnknownVendor => "unknown_vendor",
            Self::TwoOfOneVendor => "two_of_one_vendor",
            Self::OwnerOnly => "owner_only",
        }
    }

    /// Refused when the owner saves the list; the others may come right.
    fn refused_on_save(self) -> bool {
        matches!(
            self,
            Self::SameVendor
                | Self::NotFound
                | Self::NotKeyOrLocal
                | Self::UnknownVendor
                | Self::TwoOfOneVendor
        )
    }
}

/// A backup as the employee's page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BackupView {
    pub backup: Backup,
    pub name: String,
    /// For an app: the preset it is, while it keeps the preset's name, so the
    /// screen shows the same name as everywhere else in the owner's language.
    pub preset: Option<&'static str>,
    /// For a model: the parts `name` is made of, so the screen can word them.
    pub model: Option<BackupModelName>,
    pub cost: Option<BackupCost>,
    pub unusable: Option<Unusable>,
    /// When it reported a limit of its own: the reset it reported.
    pub resets_at: Option<DateTime<Utc>>,
}

/// What a model backup is called, in parts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BackupModelName {
    /// The account as it was named when it was added.
    pub account: String,
    pub provider: aai_gateway::ProviderKind,
    pub model_id: String,
}

/// The setting on the employee's page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LimitPlanView {
    /// The agent app the employee works through; nothing to set without one.
    pub agent: Option<String>,
    pub agent_name: Option<String>,
    /// The preset that app is, while it keeps the preset's name.
    pub agent_preset: Option<&'static str>,
    pub at_limit: AtLimit,
    pub backups: Vec<BackupView>,
    /// What else could be added, refused ones with the reason.
    pub choices: Vec<BackupView>,
    /// Only the owner or an admin changes it.
    pub may_change: bool,
}

pub(super) async fn load(db: &aai_storage::Db, employee: EmployeeId) -> CoreResult<SavedPlan> {
    Ok(db
        .settings()
        .get::<SavedPlan>(&plan_key(employee))
        .await?
        .unwrap_or_default())
}

/// The app's own name ("Claude Code"), without whose plan it is on.
pub(super) fn short_name(spec: &ExternalAgentSpec) -> String {
    aai_extagent::accounts::profile_of(spec)
        .map_or_else(|| spec.app_name(), |p| p.app)
        .to_string()
}

impl AppCore {
    /// `b` as a backup of `from` for `employee`, checked now. `owners`: the
    /// owner's own names may be shown. `by_owner`: the owner chose it.
    pub(super) async fn backup_view(
        &self,
        from: &ExternalAgentSpec,
        employee: EmployeeId,
        b: &Backup,
        owners: bool,
        by_owner: bool,
    ) -> CoreResult<BackupView> {
        let mut view = BackupView {
            backup: b.clone(),
            name: String::new(),
            preset: None,
            model: None,
            cost: None,
            unusable: None,
            resets_at: None,
        };
        let files = self
            .org
            .effective_tools(employee)
            .await?
            .iter()
            .any(|t| t == PERM_CHANGE_FILES);
        match b {
            Backup::App { agent } => {
                let Some(stored) = self.ext_agents.store.get_spec(agent).await? else {
                    view.name.clone_from(agent);
                    view.unusable = Some(Unusable::NotFound);
                    return Ok(view);
                };
                let spec = &stored.spec;
                view.name = short_name(spec);
                view.preset = aai_extagent::presets::preset_key(spec);
                // What the owner called a further account is the owner's own.
                if owners && spec.account_of.is_some() {
                    view.name.clone_from(&spec.display_name);
                }
                view.cost = Some(match spec.auth.mode {
                    AuthMode::ApiKey => BackupCost::PaidPerMessage,
                    AuthMode::VendorLogin => BackupCost::OwnPlan,
                });
                view.resets_at = self.vendor_reset(spec).await?;
                view.unusable = if vendor_of(spec).is_none() || vendor_of(from).is_none() {
                    Some(Unusable::UnknownVendor)
                } else if same_vendor(from, spec) {
                    Some(Unusable::SameVendor)
                } else if !by_owner && super::may_use_owners_sign_in(spec) {
                    Some(Unusable::OwnerOnly)
                } else if !stored.enabled {
                    Some(Unusable::Off)
                } else if spec.run_style == RunStyle::VisibleTerminalOnly {
                    Some(Unusable::VisibleOnly)
                } else if aai_extagent::file_work(spec) == FileWork::Refused {
                    Some(Unusable::NoFileChanges)
                } else if !files {
                    Some(Unusable::FilesNotAllowed)
                } else if view.resets_at.is_some() {
                    Some(Unusable::AtLimit)
                } else {
                    None
                };
            }
            Backup::Model {
                account_id,
                model_id,
            } => {
                view.name.clone_from(model_id);
                let account = match self.gateway.account(*account_id).await {
                    Ok(a) => a,
                    Err(aai_gateway::GatewayError::AccountNotFound(_)) => {
                        view.unusable = Some(Unusable::NotFound);
                        return Ok(view);
                    }
                    Err(e) => return Err(e.into()),
                };
                view.name = format!("{} / {model_id}", account.display_name);
                view.model = Some(BackupModelName {
                    account: account.display_name.clone(),
                    provider: account.provider,
                    model_id: model_id.clone(),
                });
                let known = self
                    .gateway
                    .models(Some(*account_id))
                    .await?
                    .iter()
                    .any(|m| &m.info.model_id == model_id);
                let local = account.provider.on_this_computer();
                view.cost = if local {
                    Some(BackupCost::Free)
                } else if account.auth_method == AuthMethod::ApiKey {
                    Some(BackupCost::PaidPerMessage)
                } else {
                    None
                };
                view.unusable = if !known {
                    Some(Unusable::NotFound)
                } else if view.cost.is_none() || account.provider.is_personal_plan() {
                    Some(Unusable::NotKeyOrLocal)
                } else if !account.enabled {
                    Some(Unusable::Off)
                } else if !files {
                    Some(Unusable::FilesNotAllowed)
                } else {
                    None
                };
            }
        }
        Ok(view)
    }

    /// The latest reset any app of `spec`'s company is waiting for: one of
    /// them at its limit holds them all, so no other login of that company
    /// takes its work on.
    async fn vendor_reset(&self, spec: &ExternalAgentSpec) -> CoreResult<Option<DateTime<Utc>>> {
        let vendor = vendor_of(spec);
        let now = Utc::now();
        let mut latest = None;
        for other in self.ext_agents.store.list_specs().await? {
            let kin = aai_extagent::accounts::root_of(&other.spec)
                == aai_extagent::accounts::root_of(spec)
                || (vendor.is_some() && vendor_of(&other.spec) == vendor);
            if !kin {
                continue;
            }
            if let Some(seen) = observed(&self.db, &other.spec.id).await?
                && let Some((_, at)) = waiting_for_reset(&seen, now)
            {
                latest = latest.max(Some(at));
            }
        }
        Ok(latest)
    }

    /// Marks each app backup after the first of its company.
    async fn mark_two_of_one(&self, views: &mut [BackupView]) -> CoreResult<()> {
        let mut seen: Vec<&'static str> = Vec::new();
        for v in views.iter_mut() {
            let Backup::App { agent } = &v.backup else {
                continue;
            };
            let Some(stored) = self.ext_agents.store.get_spec(agent).await? else {
                continue;
            };
            let Some(vendor) = vendor_of(&stored.spec) else {
                continue;
            };
            if seen.contains(&vendor) {
                v.unusable = Some(Unusable::TwoOfOneVendor);
            } else {
                seen.push(vendor);
            }
        }
        Ok(())
    }

    /// The setting for `employee`, as `actor` may see it.
    pub async fn ext_agent_limit_plan(
        &self,
        actor: &Actor,
        employee: EmployeeId,
    ) -> CoreResult<LimitPlanView> {
        let e = self.org.get_employee(employee).await?;
        self.security
            .require(
                actor,
                Action::EmployeeView,
                &Resource::Employee {
                    company: e.company_id,
                    employee: Some(employee),
                },
            )
            .await?;
        let may_change = self
            .security
            .authorize(actor, Action::OwnerDataView, &Resource::App)
            .await?
            .is_allowed()
            && actor.human().is_some();
        let SavedPlan { plan, by_owner } = load(&self.db, employee).await?;
        let Some(agent) = staffed_on(&self.db, employee).await? else {
            return Ok(LimitPlanView {
                agent: None,
                agent_name: None,
                agent_preset: None,
                at_limit: plan.at_limit,
                backups: Vec::new(),
                choices: Vec::new(),
                may_change,
            });
        };
        let (from, _, _) = self.ext_agent_spec(&agent).await?;
        let mut backups = Vec::new();
        for b in &plan.backups {
            backups.push(
                self.backup_view(&from, employee, b, may_change, by_owner)
                    .await?,
            );
        }
        self.mark_two_of_one(&mut backups).await?;
        // The names of the owner's other apps and accounts are the owner's.
        let mut choices = Vec::new();
        if may_change {
            let owner = super::require_owner(actor).is_ok();
            for b in self.backup_candidates(&agent).await? {
                if !plan.backups.contains(&b) {
                    choices.push(self.backup_view(&from, employee, &b, true, owner).await?);
                }
            }
        }
        Ok(LimitPlanView {
            agent_name: Some(short_name(&from)),
            agent_preset: aai_extagent::presets::preset_key(&from),
            agent: Some(agent),
            at_limit: plan.at_limit,
            backups,
            choices,
            may_change,
        })
    }

    async fn backup_candidates(&self, agent: &str) -> CoreResult<Vec<Backup>> {
        let mut all: Vec<Backup> = self
            .ext_agents
            .store
            .list_specs()
            .await?
            .into_iter()
            .filter(|s| s.spec.id != agent)
            .map(|s| Backup::App { agent: s.spec.id })
            .collect();
        for m in self.gateway.models(None).await? {
            if m.available {
                all.push(Backup::Model {
                    account_id: m.account_id,
                    model_id: m.info.model_id,
                });
            }
        }
        Ok(all)
    }

    /// Set what happens when `employee`'s agent app reaches its limit. The
    /// owner or an admin only, audited; an app on the owner's own sign-in the
    /// owner only. A backup of the same vendor, two of one company, one whose
    /// company cannot be told, one that is not there, and a model on a
    /// personal sign-in plan are refused.
    pub async fn ext_agent_set_limit_plan(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        plan: LimitPlan,
    ) -> CoreResult<LimitPlanView> {
        super::require_human(actor, "choose what happens at an agent app's limit")?;
        self.security
            .require(actor, Action::OwnerDataView, &Resource::App)
            .await?;
        let e = self.org.get_employee(employee).await?;
        let agent = staffed_on(&self.db, employee)
            .await?
            .ok_or_else(|| CoreError::Invalid(format!("{} works through no agent app", e.name)))?;
        let (from, _, _) = self.ext_agent_spec(&agent).await?;
        if plan.backups.len() > MAX_BACKUPS {
            return Err(CoreError::Invalid(format!("at most {MAX_BACKUPS} backups")));
        }
        let by_owner = super::require_owner(actor).is_ok();
        let mut views = Vec::new();
        for (i, b) in plan.backups.iter().enumerate() {
            if plan.backups[..i].contains(b) {
                return Err(CoreError::Invalid("a backup is in the list twice".into()));
            }
            if let Backup::App { agent } = b
                && let Some(stored) = self.ext_agents.store.get_spec(agent).await?
            {
                super::require_owner_for(actor, &stored.spec)?;
            }
            views.push(self.backup_view(&from, employee, b, true, by_owner).await?);
        }
        self.mark_two_of_one(&mut views).await?;
        for view in views {
            if let Some(why) = view.unusable.filter(|u| u.refused_on_save()) {
                return Err(CoreError::Invalid(format!(
                    "{} cannot be a backup for {}: {}",
                    view.name,
                    from.app_name(),
                    why.code()
                )));
            }
        }
        self.security
            .require_and_record(
                actor,
                Action::EmployeeUpdate,
                &Resource::Employee {
                    company: e.company_id,
                    employee: Some(employee),
                },
                json!({
                    "ext_agent_at_limit": plan.at_limit,
                    "backups": plan.backups,
                    "chosen_by_owner": by_owner,
                }),
            )
            .await?;
        let saved = SavedPlan { plan, by_owner };
        self.db.settings().set(&plan_key(employee), &saved).await?;
        self.ext_agent_limit_plan(actor, employee).await
    }
}
