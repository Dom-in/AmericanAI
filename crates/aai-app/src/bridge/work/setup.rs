//! What the owner of the working computer allows, and for how long.

use super::*;
use aai_bridge::peers::PeerRole;
use aai_budget::{Limit, Money, Period, Scope};
use aai_core::id::AccountId;
use aai_gateway::ProviderKind;
use aai_org::{CompanyPatch, NewCompany, NewEmployee, RoleKind};
use aai_security::{Action, Actor, Resource};
use aai_staffing::{AvailableModel, ChainStep, ModelCatalogue, Support, TryTarget};
use aai_workforce::GatewayInferenceBackend;
use serde_json::json;

/// The longest "without asking" the owner can allow at once.
const MAX_HOURS: u32 = 12;

/// The owner's choices for the work of one main computer.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct WorkRules {
    pub folder: String,
    /// Make, change and delete files there; otherwise only read.
    pub change_files: bool,
    pub account_id: AccountId,
    pub model_id: String,
    /// A model that is not on this computer, on the owner's account.
    pub paid: bool,
    /// Needed with `paid`: the most it may cost in a month.
    pub monthly_limit_usd: Option<f64>,
    /// What the company and its employee are called, in the owner's language.
    pub company_name: String,
    pub employee_name: String,
    pub employee_title: String,
}

/// The same, as the page shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WorkSetup {
    pub company_id: CompanyId,
    pub folder: String,
    pub change_files: bool,
    pub account_id: AccountId,
    pub model_id: String,
    pub paid: bool,
    pub monthly_limit_usd: Option<f64>,
    /// No question before a task until then.
    pub without_asking_until: Option<DateTime<Utc>>,
}

impl From<Allowed> for WorkSetup {
    fn from(a: Allowed) -> Self {
        let until = a.without_asking().then_some(a.until).flatten();
        Self {
            company_id: a.company,
            folder: a.folder.to_string_lossy().into_owned(),
            change_files: a.change_files,
            account_id: a.account_id,
            model_id: a.model_id,
            paid: a.paid,
            monthly_limit_usd: a.monthly_limit_cents.map(|c| c as f64 / 100.0),
            without_asking_until: until,
        }
    }
}

/// A model the owner can choose for this work.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WorkModel {
    pub account_id: AccountId,
    pub account_name: String,
    pub model_id: String,
    pub display_name: String,
    /// Runs here. The others need the permission for paid accounts.
    pub on_this_computer: bool,
    /// Known to use tools, which this work needs. False: nobody knows yet, and
    /// the owner has to have it checked first.
    pub tools_checked: bool,
}

fn cents(rules: &WorkRules) -> CoreResult<Option<i64>> {
    if !rules.paid {
        return Ok(None);
    }
    match rules.monthly_limit_usd {
        Some(usd) if (0.01..=10_000.0).contains(&usd) => Ok(Some((usd * 100.0).round() as i64)),
        _ => Err(CoreError::Invalid(
            "a paid account needs a monthly limit".into(),
        )),
    }
}

impl AppCore {
    /// Let the main computer send tasks here, on these terms. Setting it up
    /// again replaces the earlier terms; time allowed without asking ends.
    pub async fn bridge_work_allow(
        &self,
        actor: &Actor,
        main: DeviceId,
        rules: WorkRules,
    ) -> CoreResult<()> {
        self.not_during_stop()?;
        let peer = self.bridge_peer(main).await?;
        if peer.role != PeerRole::Hub || !peer.is_trusted() {
            return Err(CoreError::Conflict(
                "compare the numbers on both computers and confirm first".into(),
            ));
        }
        let app_data = self.folders.workspaces();
        let app_data = match app_data.file_name() {
            Some(n) if n == std::ffi::OsStr::new(crate::backups::WORKSPACES_DIR_NAME) => {
                app_data.parent().unwrap_or(app_data)
            }
            _ => app_data,
        };
        let folder = folder::checked(&rules.folder, app_data)?;
        let limit = cents(&rules)?;
        let model = self.work_model(actor, &rules).await?;
        self.may_pair(
            actor,
            Some(main),
            json!({ "change": "allow_tasks", "name": peer.name, "folder": folder,
                    "change_files": rules.change_files, "model": rules.model_id,
                    "account_id": rules.account_id, "paid": rules.paid,
                    "monthly_limit_cents": limit }),
        )
        .await?;
        let _change = self.bridge.change.lock().await;
        // What runs under the old terms ends with them.
        self.end_requests(None, "its owner changed the settings for this work")
            .await?;
        let _nobody_works = self.bridge.work_turn.lock().await;
        let before = self.work_allowed().await?;
        let company = self.work_company(actor, before.as_ref(), &rules).await?;
        if let Some(cents) = limit {
            let amount = Money::usd_cents(cents).map_err(CoreError::from)?;
            let cap = self
                .budget
                .set_cap(
                    Scope::company(company),
                    Period::Monthly,
                    Limit::Money { amount },
                    actor,
                )
                .await
                .map_err(CoreError::from)?;
            self.record_budget_change(actor, &cap.audit).await;
        }
        let mut new = NewEmployee::new(
            company,
            rules.employee_name.trim(),
            rules.employee_title.trim(),
            RoleKind::Specialist,
        );
        new.profile.tool_permissions = tools(rules.change_files);
        new.profile.model_policy.allow_local_only = !rules.paid;
        new.profile.model_policy.preferred_models = vec![rules.model_id.clone()];
        let employee = self.admin_hire_employee(actor, new).await?;
        self.start_on_model(actor, employee.id, &model).await?;
        self.undo
            .roots()
            .add(&folder)
            .map_err(|e| CoreError::Invalid(format!("the folder cannot be used: {e}")))?;
        self.folders.choose(company, folder.clone());
        self.save_work_allowed(&Allowed {
            main,
            company,
            employee: employee.id,
            folder,
            change_files: rules.change_files,
            account_id: rules.account_id,
            model_id: rules.model_id,
            paid: rules.paid,
            monthly_limit_cents: limit,
            until: None,
        })
        .await?;
        let engine = self.bridge_engine().await?;
        let mut grants = self.bridge_peer(main).await?.grants;
        grants.run_tasks = true;
        engine.node.set_hub_grants(main, grants).await?;
        Ok(())
    }

    /// Models that can do this work, those on this computer first.
    pub async fn bridge_work_models(&self, actor: &Actor) -> CoreResult<Vec<WorkModel>> {
        self.security
            .require(actor, Action::AccountView, &Resource::Account(None))
            .await?;
        let own = GatewayInferenceBackend::new(self.gateway.clone()).on_this_pc_only();
        let mut found = Vec::new();
        let accounts = self.gateway.accounts().await?;
        for m in self.connected_pool().await?.available_models() {
            let id = m.facts.key.model_id.clone();
            let provider = accounts.iter().find(|a| a.id == m.account_id);
            if provider.is_none_or(|a| a.provider == ProviderKind::PairedDevice)
                || !crate::simple_start::looks_like_chat(&m.facts.key.provider, &id)
                || m.facts.tools() == Support::No
            {
                continue;
            }
            found.push(WorkModel {
                on_this_computer: own.has(m.account_id, &id).await?,
                tools_checked: m.facts.tools() == Support::Yes,
                account_id: m.account_id,
                account_name: m.account_name.clone(),
                display_name: m.facts.display_name.clone(),
                model_id: id,
            });
        }
        found.sort_by(|a, b| {
            (!a.on_this_computer, &a.account_name, &a.display_name).cmp(&(
                !b.on_this_computer,
                &b.account_name,
                &b.display_name,
            ))
        });
        Ok(found)
    }

    /// The model the owner picked, if it may be used for this.
    async fn work_model(&self, actor: &Actor, rules: &WorkRules) -> CoreResult<AvailableModel> {
        let (account, id) = (rules.account_id, rules.model_id.as_str());
        let connected = self.gateway.account(account).await?;
        if connected.provider == ProviderKind::PairedDevice {
            return Err(CoreError::Invalid(
                "a model of another linked computer cannot be passed on".into(),
            ));
        }
        let own = GatewayInferenceBackend::new(self.gateway.clone()).on_this_pc_only();
        if !rules.paid && !own.has(account, id).await? {
            return Err(CoreError::Invalid(format!(
                "{id} does not run on this computer; it needs its own permission"
            )));
        }
        self.owner_for_own_sign_in(
            actor,
            &crate::simple_start::StartAi::Model {
                account_id: account,
                model_id: id.into(),
            },
        )
        .await?;
        let model = self
            .connected_pool()
            .await?
            .available_models()
            .into_iter()
            .find(|m| m.account_id == account && m.facts.key.model_id == id)
            .ok_or_else(|| {
                CoreError::Invalid(format!("{id} is not ready; choose another model"))
            })?;
        // Said here, before a company and an employee are made for it.
        match model.facts.tools() {
            Support::Yes => Ok(model),
            Support::No => Err(CoreError::Invalid(format!(
                "{id} cannot use tools, so it cannot work with files; choose another model"
            ))),
            Support::Unknown => Err(CoreError::Invalid(format!(
                "it is not known whether {id} can use tools; have it checked first or choose another model"
            ))),
        }
    }

    /// Whether the employee still answers with the model that was chosen and
    /// no other, whatever has been edited since.
    pub(super) async fn works_with_chosen_model(&self, a: &Allowed) -> CoreResult<bool> {
        let chain = self
            .staffing
            .chain(a.employee)
            .await
            .map_err(crate::staffing::staffing_err)?;
        let Some(chain) = chain else {
            return Ok(false);
        };
        Ok(chain
            .chain
            .steps
            .iter()
            .filter_map(ChainStep::as_try)
            .all(|step| {
                matches!(&step.target,
                    TryTarget::Account { account_id, model_id }
                    | TryTarget::Local { account_id, model_id }
                        if *account_id == a.account_id && *model_id == a.model_id)
            }))
    }

    /// The company that does this work: the one made before, or a new one.
    async fn work_company(
        &self,
        actor: &Actor,
        before: Option<&Allowed>,
        rules: &WorkRules,
    ) -> CoreResult<CompanyId> {
        let tools = tools(rules.change_files);
        if let Some(before) = before
            && let Ok(company) = self.org.get_company(before.company).await
        {
            if let Ok(old) = self.org.get_employee(before.employee).await
                && old.is_employed()
            {
                self.admin_retire_employee(actor, old.id).await?;
            }
            let mut policy = company.policy;
            policy.allowed_tools = tools;
            let patch = CompanyPatch {
                policy: Some(policy),
                ..Default::default()
            };
            self.admin_update_company(actor, company.id, patch).await?;
            return Ok(company.id);
        }
        let mut new = NewCompany::named(rules.company_name.trim());
        new.policy.allowed_tools = tools;
        new.policy.max_concurrent_working = 1;
        Ok(self.admin_create_company(actor, new).await?.id)
    }

    /// Start tasks without asking for some hours, or (0) ask again from now
    /// on, which also ends what was started that way.
    pub async fn bridge_work_without_asking(
        &self,
        actor: &Actor,
        main: DeviceId,
        hours: u32,
    ) -> CoreResult<()> {
        let peer = self.bridge_peer(main).await?;
        let what = json!({ "change": "without_asking", "name": peer.name, "hours": hours });
        if hours == 0 {
            self.may_close(actor, Some(main), what).await?;
        } else {
            self.not_during_stop()?;
            if hours > MAX_HOURS {
                return Err(CoreError::Invalid(format!(
                    "at most {MAX_HOURS} hours can be allowed at once"
                )));
            }
            self.work_allowed_for(main).await?;
            self.may_pair(actor, Some(main), what).await?;
        }
        let _change = self.bridge.change.lock().await;
        let Some(mut allowed) = self.work_allowed().await?.filter(|a| a.main == main) else {
            return Err(CoreError::Conflict("tasks are not set up here".into()));
        };
        allowed.until = (hours > 0).then(|| Utc::now() + chrono::Duration::hours(hours.into()));
        self.save_work_allowed(&allowed).await?;
        self.bridge.requests_changed.notify_waiters();
        Ok(())
    }

    /// Yes or no to one task. Only a signed-in person here can say it.
    pub async fn bridge_work_answer(
        &self,
        actor: &Actor,
        id: RequestId,
        yes: bool,
    ) -> CoreResult<()> {
        let requests = Requests::new(&self.db);
        let request = requests
            .get(id)
            .await?
            .ok_or_else(|| CoreError::not_found("task from a linked computer", id))?;
        let company = self.work_allowed().await?.map(|a| a.company);
        let resource = Resource::Approval {
            company,
            id: Some(id.to_string()),
        };
        let what = json!({ "name": request.device_name, "title": request.title });
        if yes {
            self.not_during_stop()?;
            self.work_allowed_for(request.device_id).await?;
            self.security
                .require_and_record(actor, Action::ApproveHigh, &resource, what)
                .await?;
        } else {
            self.security
                .require_and_record(actor, Action::ApprovalReject, &resource, what)
                .await?;
        }
        let applied = if yes {
            requests.start(id, false).await?
        } else {
            let why = "its owner said no";
            requests.end(id, RequestState::Refused, Some(why)).await?
        };
        self.bridge.requests_changed.notify_waiters();
        if !applied {
            return Err(CoreError::Conflict(
                "this task was answered or taken back already".into(),
            ));
        }
        Ok(())
    }

    /// Stop one task that runs here for the main computer.
    pub async fn bridge_work_stop(&self, actor: &Actor, id: RequestId) -> CoreResult<()> {
        self.may_close(actor, None, json!({ "change": "stop_task", "request": id }))
            .await?;
        self.end_requests(Some(id), "its owner stopped it").await
    }

    /// End open requests. Their workers notice and stop the task.
    pub(in crate::bridge) async fn end_requests(
        &self,
        only: Option<RequestId>,
        why: &str,
    ) -> CoreResult<()> {
        let requests = Requests::new(&self.db);
        for r in requests.open().await? {
            if only.is_none_or(|id| id == r.id) {
                requests.end(r.id, RequestState::Stopped, Some(why)).await?;
            }
        }
        self.bridge.requests_changed.notify_waiters();
        Ok(())
    }
}
