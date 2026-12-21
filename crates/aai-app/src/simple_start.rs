//! The simple start: from one connected AI to a chat with one employee.
//!
//! A newcomer has rated no model, so the "New company" wizard (whose CEO
//! needs a rated model) has nothing to offer them. This path hires one
//! specialist instead, a position the staffing rules fill with any connected
//! model, with no tools: in the chat it can write answers and nothing else.
//! The company keeps the default policy.
//!
//! Or the employee answers through the owner's own Claude account, in the
//! unmodified vendor app the owner signed in to ([`StartAi::Agent`]). Then
//! the company lets employees use such apps, this employee may, and "Start"
//! is the owner's "yes" to answers in the chat only: a task through the app
//! still asks first.
//!
//! Or there is no AI yet ([`StartAi::Later`]): the company and the employee
//! are made all the same, and their work waits until the owner connects one
//! with [`AppCore::simple_start_connect`]. Nothing answers in the meantime.
//!
//! [`AppCore::simple_start_models`] lists the models that employee could use,
//! best first; [`AppCore::simple_start_begin`] creates the company and the
//! employee. Neither calls a model: the first request leaves only when the
//! owner sends a message.

use crate::AppCore;
use crate::change_audit::ChangeRecord;
use crate::staffing::staffing_err;
use aai_core::id::{AccountId, CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_extagent::PERM_EXTERNAL_AGENT;
use aai_extagent::signin::{AccountState, Billing};
use aai_gateway::ProviderKind;
use aai_models::{Capability, infer};
use aai_org::{Company, CompanyPatch, Employee, NewCompany, NewEmployee, RoleKind};
use aai_security::{Action, Actor, Resource};
use aai_staffing::{
    AvailableModel, Chain, ChainStep, FailureCondition, ModelCatalogue, Position, Price, Tier,
    TryStep, TryTarget,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, HashSet};

/// Provider id of the built-in test provider, whose replies are scripted.
const MOCK: &str = "mock";
/// Provider id of a server at an address the owner gives.
const CUSTOM: &str = "custom";
/// The only vendor app that can answer in the chat (`crate::cli_chat`).
const CHAT_AGENT: &str = "claude-code";
/// Most models offered: a newcomer picks from a short list.
const MAX_OPTIONS: usize = 12;

/// What using a model costs, as far as it is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartCost {
    /// Runs on the owner's computer: nobody charges per message.
    Local,
    /// The provider lists this model at no charge. Its limits still apply.
    ListedFree,
    /// Paid by the owner's own plan with the provider, whose limits apply.
    Plan,
    /// The provider charges for use, or does not say what it charges.
    Metered,
    /// A server at an address the owner gave, on this computer, with no known
    /// price. Free per message unless it passes requests on to a paid service
    /// (a proxy), so it is never priced as local.
    LocalServer,
    /// A server at an address the owner gave, not on this computer, with no
    /// known price: its provider may charge for use.
    MayCharge,
    /// The built-in test provider: not a real AI.
    TestOnly,
}

/// One model the first employee could use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartModel {
    pub account_id: AccountId,
    pub account_name: String,
    pub provider: String,
    pub provider_name: String,
    pub model_id: String,
    pub display_name: String,
    pub cost: StartCost,
}

/// What the first employee answers with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StartAi {
    /// A model of a connected account.
    Model {
        account_id: AccountId,
        model_id: String,
    },
    /// A vendor app signed in with the owner's own account.
    Agent { agent_id: String },
    /// None yet: the employee's work waits until the owner connects one.
    Later,
}

/// [`StartAi`] once it was found ready.
enum ReadyAi {
    Model(Box<AvailableModel>),
    Agent(String),
    Later,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimpleStartRequest {
    /// Hire into this company; `None` creates one called `company_name`.
    #[serde(default)]
    pub company_id: Option<CompanyId>,
    #[serde(default)]
    pub company_name: String,
    pub employee_name: String,
    pub employee_title: String,
    /// What the owner wants help with, in their own words.
    #[serde(default)]
    pub goal: String,
    pub ai: StartAi,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimpleStarted {
    pub company_id: CompanyId,
    pub employee_id: EmployeeId,
}

/// Ids that name something other than a chat model. A hint from the name
/// only: such a model is not offered here, and stays available elsewhere.
pub(crate) fn looks_like_chat(provider: &str, model_id: &str) -> bool {
    const OTHER: &[&str] = &[
        "dall-e",
        "image",
        "sora",
        "video",
        "moderation",
        "realtime",
        "transcribe",
        "-ocr",
        "babbage",
        "davinci",
    ];
    // Served by OpenAI's other endpoints, not by chat completions.
    const OPENAI_OTHER: &[&str] = &[
        "-pro",
        "codex",
        "deep-research",
        "-instruct",
        "computer-use",
    ];
    let id = model_id.to_ascii_lowercase();
    let other_kind = infer::from_name(&id).iter().any(|(c, _)| {
        matches!(
            c,
            Capability::Embeddings | Capability::Rerank | Capability::Audio
        )
    });
    !other_kind
        && !OTHER.iter().any(|f| id.contains(f))
        && !(provider == "open_ai" && OPENAI_OTHER.iter().any(|f| id.contains(f)))
}

/// `on_this_computer`: the model's account has this computer's address.
fn cost_of(m: &AvailableModel, on_this_computer: bool) -> StartCost {
    match m.facts.price {
        _ if m.facts.key.provider == MOCK => StartCost::TestOnly,
        Price::Local => StartCost::Local,
        Price::FreeTier => StartCost::ListedFree,
        Price::Subscription => StartCost::Plan,
        Price::Unknown if m.facts.key.provider == CUSTOM && on_this_computer => {
            StartCost::LocalServer
        }
        Price::Unknown if m.facts.key.provider == CUSTOM => StartCost::MayCharge,
        _ => StartCost::Metered,
    }
}

fn option_of(m: &AvailableModel, on_this_computer: bool) -> StartModel {
    StartModel {
        account_id: m.account_id,
        account_name: m.account_name.clone(),
        provider: m.facts.key.provider.clone(),
        provider_name: m.provider_name.clone(),
        model_id: m.facts.key.model_id.clone(),
        display_name: m.facts.display_name.clone(),
        cost: cost_of(m, on_this_computer),
    }
}

/// When the provider says the model was made, as it listed it
/// (`created`: epoch seconds, `created_at`: RFC 3339).
fn listed_created(details: &serde_json::Value) -> Option<i64> {
    details["created"].as_i64().or_else(|| {
        let at = details["created_at"].as_str()?;
        Some(chrono::DateTime::parse_from_rfc3339(at).ok()?.timestamp())
    })
}

impl AppCore {
    /// An agent app or a ChatGPT plan answers on the owner's own account and
    /// plan: only the owner may start an employee on it.
    pub(crate) async fn owner_for_own_sign_in(
        &self,
        actor: &Actor,
        ai: &StartAi,
    ) -> CoreResult<()> {
        match ai {
            StartAi::Agent { .. } => crate::ext_agents::require_owner(actor),
            StartAi::Model { account_id, .. } => {
                let plan = self
                    .gateway
                    .account(*account_id)
                    .await
                    .is_ok_and(|a| a.provider == ProviderKind::ChatGptPlan);
                if plan {
                    crate::ext_agents::require_owner_of_plan(actor)?;
                }
                Ok(())
            }
            StartAi::Later => Ok(()),
        }
    }

    /// Connected models a first employee could use, best first: the staffing
    /// rules decide which are allowed and in what order, a tier nobody set is
    /// filled in from the rules' own suggestion (nothing is saved), and the
    /// newest comes first where a provider reports neither rating nor price.
    /// The test provider comes last. Empty when nothing usable is connected.
    /// For someone who may see the accounts.
    pub async fn simple_start_models(&self, actor: &Actor) -> CoreResult<Vec<StartModel>> {
        self.security
            .require(actor, Action::AccountView, &Resource::Account(None))
            .await?;
        let pool = self.connected_pool().await?;
        let stats = self.staffing_review_stats().await?;
        let tiers: HashMap<_, _> = self
            .staffing
            .suggest_tiers(&pool, &stats)
            .await
            .map_err(staffing_err)?
            .into_iter()
            .map(|r| {
                let tier = match r.current {
                    Tier::Unrated => r.suggestion.tier,
                    set => set,
                };
                (r.suggestion.model, tier.rank().unwrap_or(0))
            })
            .collect();
        let order = self
            .staffing_draft_order(Position::Specialist, false)
            .await?;
        let place: HashMap<_, _> = order.iter().enumerate().map(|(i, k)| (k, i)).collect();
        let created: HashMap<_, _> = self
            .gateway
            .models(None)
            .await?
            .into_iter()
            .filter_map(|m| {
                let at = listed_created(&m.info.details)?;
                Some(((m.account_id, m.info.model_id), at))
            })
            .collect();

        let mut models: Vec<(usize, AvailableModel)> = pool
            .available_models()
            .into_iter()
            .filter(|m| looks_like_chat(&m.facts.key.provider, &m.facts.key.model_id))
            .filter_map(|m| {
                // Practice mode is never proposed next to a real AI, but the
                // person may still pick it here.
                let practice = (m.facts.key.provider == MOCK).then_some(usize::MAX);
                Some((place.get(&m.facts.key).copied().or(practice)?, m))
            })
            .collect();
        let rank = |m: &AvailableModel| {
            (
                m.facts.key.provider == MOCK,
                std::cmp::Reverse(tiers.get(&m.facts.key).copied().unwrap_or(0)),
            )
        };
        models.sort_by_key(|(i, m)| (rank(m), *i, m.account_id));
        // Equal rank and no price, so the order so far is only the alphabet.
        for run in models.chunk_by_mut(|(_, a), (_, b)| {
            a.account_id == b.account_id
                && rank(a) == rank(b)
                && a.facts.price == Price::Unknown
                && b.facts.price == Price::Unknown
        }) {
            run.sort_by_key(|(_, m)| {
                std::cmp::Reverse(
                    created
                        .get(&(m.account_id, m.facts.key.model_id.clone()))
                        .copied(),
                )
            });
        }
        models.truncate(MAX_OPTIONS);
        let here: HashSet<_> = self
            .gateway
            .accounts()
            .await?
            .into_iter()
            .filter(|a| a.on_this_computer())
            .map(|a| a.id)
            .collect();
        Ok(models
            .iter()
            .map(|(_, m)| option_of(m, here.contains(&m.account_id)))
            .collect())
    }

    /// Create what the first chat needs. Everything is checked first. Asking
    /// again after a failure part-way picks up the company and the employee
    /// made before instead of making a second one.
    pub async fn simple_start_begin(
        &self,
        actor: &Actor,
        req: &SimpleStartRequest,
    ) -> CoreResult<SimpleStarted> {
        let name = req.employee_name.trim();
        let title = req.employee_title.trim();
        let company_name = req.company_name.trim();
        if name.is_empty() || title.is_empty() {
            return Err(CoreError::Invalid(
                "the employee needs a name and a job title".into(),
            ));
        }
        if req.company_id.is_none() && company_name.is_empty() {
            return Err(CoreError::Invalid("the company needs a name".into()));
        }
        self.owner_for_own_sign_in(actor, &req.ai).await?;
        let ai = self.ready_ai(&req.ai).await?;

        let company = self.start_company(actor, req, &ai, name, title).await?;
        let employee = self
            .start_employee(actor, &company, name, title, &ai)
            .await?;
        self.start_on(actor, employee.id, &ai).await?;
        self.record_change(
            actor,
            ChangeRecord::new("simple_start.begin", "company")
                .id(company.id)
                .company(company.id)
                .details(json!({ "employee_id": employee.id, "ai": req.ai })),
        )
        .await;
        Ok(SimpleStarted {
            company_id: company.id,
            employee_id: employee.id,
        })
    }

    /// Give an employee the guided start made without an AI, or on practice
    /// mode only, the one the owner has connected since. Refused for one that
    /// has a real AI already, so nothing chosen before is replaced. Asks no
    /// model anything: work that waits goes on when the owner says so.
    pub async fn simple_start_connect(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        ai: &StartAi,
    ) -> CoreResult<()> {
        // First, so the reason given is the one that holds for every role.
        self.owner_for_own_sign_in(actor, ai).await?;
        let e = self.org.get_employee(employee).await?;
        self.may_hire_into(actor, e.company_id).await?;
        if matches!(ai, StartAi::Later) {
            return Err(CoreError::Invalid("choose an AI to connect".into()));
        }
        let chain = self.staffing.chain(employee).await.map_err(staffing_err)?;
        let practice = match &chain {
            Some(stored) => self.practice_only(&stored.chain).await?,
            None => false,
        };
        let has_ai = chain.is_some() && !practice;
        if has_ai || self.ext_agent_staffing(employee).await?.is_some() {
            return Err(CoreError::Invalid(format!(
                "{} has an AI already; change it on their page",
                e.name
            )));
        }
        let ready = self.ready_ai(ai).await?;
        if let ReadyAi::Agent(_) = &ready {
            let company = self.org.get_company(e.company_id).await?;
            self.start_policy(actor, company, &ready).await?;
            if !e
                .profile
                .tool_permissions
                .iter()
                .any(|t| t == PERM_EXTERNAL_AGENT)
            {
                self.extension_grant_set(
                    actor,
                    e.company_id,
                    Some(employee),
                    PERM_EXTERNAL_AGENT,
                    true,
                )
                .await?;
            }
        }
        match (&ready, &chain) {
            // Practice mode gives way to the real model, as the next version of the chain.
            (ReadyAi::Model(model), Some(stored)) => {
                let pool = self.connected_pool().await?;
                self.staffing
                    .save_chain(
                        actor,
                        employee,
                        &first_chain(employee, model),
                        Some(stored.version),
                        "connected after practice mode",
                        &pool,
                    )
                    .await
                    .map_err(staffing_err)?;
            }
            // An agent app answers instead of the chain, which stays for later.
            _ => self.start_on(actor, employee, &ready).await?,
        }
        self.record_change(
            actor,
            ChangeRecord::new("simple_start.connect", "employee")
                .id(employee)
                .company(e.company_id)
                .details(json!({ "ai": ai, "after_practice": practice })),
        )
        .await;
        Ok(())
    }

    /// Whether every model the chain tries is practice mode (the built-in
    /// test service), which answers nothing real.
    async fn practice_only(&self, chain: &Chain) -> CoreResult<bool> {
        let mut tries = chain.steps.iter().filter_map(ChainStep::as_try).peekable();
        if tries.peek().is_none() {
            return Ok(false);
        }
        for step in tries {
            let practice = match &step.target {
                TryTarget::Provider { provider, .. } => provider == "mock",
                TryTarget::Account { account_id, .. } | TryTarget::Local { account_id, .. } => self
                    .gateway
                    .account(*account_id)
                    .await
                    .is_ok_and(|a| a.provider == ProviderKind::Mock),
            };
            if !practice {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Set the employee up to answer with `ai`. Nothing for [`ReadyAi::Later`].
    async fn start_on(&self, actor: &Actor, employee: EmployeeId, ai: &ReadyAi) -> CoreResult<()> {
        match ai {
            ReadyAi::Model(model) => self.start_on_model(actor, employee, model).await,
            ReadyAi::Agent(agent) => {
                self.ext_agent_set_staffing(actor, employee, Some(agent))
                    .await?;
                self.cli_chat_allow(actor, employee).await
            }
            ReadyAi::Later => Ok(()),
        }
    }

    /// The chosen AI, if it can answer now. Asks no model anything.
    async fn ready_ai(&self, ai: &StartAi) -> CoreResult<ReadyAi> {
        match ai {
            StartAi::Later => Ok(ReadyAi::Later),
            StartAi::Model {
                account_id,
                model_id,
            } => self
                .connected_pool()
                .await?
                .available_models()
                .into_iter()
                .find(|m| m.account_id == *account_id && m.facts.key.model_id == *model_id)
                .map(|m| ReadyAi::Model(Box::new(m)))
                .ok_or_else(|| {
                    CoreError::Invalid(format!(
                        "{model_id} is not ready on that connection; choose another one"
                    ))
                }),
            StartAi::Agent { agent_id } => {
                let further = self.ext_agents.store.get_spec(agent_id).await?;
                let of = further.as_ref().and_then(|s| s.spec.account_of.as_deref());
                if of.unwrap_or(agent_id) != CHAT_AGENT {
                    return Err(CoreError::Invalid(format!(
                        "{agent_id} cannot answer in the chat"
                    )));
                }
                let app = self.vendor_sign_in(agent_id).await?;
                // An API key inside the app would charge per use, which is
                // not what "your own account" says.
                let on_account = matches!(
                    app.account,
                    Some(AccountState::SignedIn {
                        billing: Billing::Plan | Billing::NotReported,
                        ..
                    })
                );
                if !(app.in_use && on_account) {
                    return Err(CoreError::Invalid(format!(
                        "{} is not signed in with your own account; sign in again",
                        app.app
                    )));
                }
                Ok(ReadyAi::Agent(agent_id.clone()))
            }
        }
    }

    pub(crate) async fn start_on_model(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        model: &AvailableModel,
    ) -> CoreResult<()> {
        let chain = self.staffing.chain(employee).await.map_err(staffing_err)?;
        if chain.is_some() {
            return Ok(());
        }
        let pool = self.connected_pool().await?;
        self.staffing
            .save_chain(
                actor,
                employee,
                &first_chain(employee, model),
                None,
                "set up by the guided start",
                &pool,
            )
            .await
            .map_err(staffing_err)?;
        Ok(())
    }

    /// The company to hire into: the one asked for, the one an earlier
    /// attempt left behind (same name, nobody else in it), or a new one. One
    /// that exists needs the right to hire there, also when the employee turns
    /// out to exist already, and one the actor may not see is never matched.
    async fn start_company(
        &self,
        actor: &Actor,
        req: &SimpleStartRequest,
        ai: &ReadyAi,
        name: &str,
        title: &str,
    ) -> CoreResult<Company> {
        if let Some(id) = req.company_id {
            self.may_hire_into(actor, id).await?;
            let company = self.org.get_company(id).await?;
            return self.start_policy(actor, company, ai).await;
        }
        let wanted = req.company_name.trim();
        for c in self.companies_for(actor).await? {
            if c.name != wanted {
                continue;
            }
            let people = self.org.list_employees(c.id, true).await?;
            if people.iter().all(|e| e.name == name && e.title == title) {
                self.may_hire_into(actor, c.id).await?;
                return self.start_policy(actor, c, ai).await;
            }
        }
        let mut new = NewCompany {
            name: wanted.to_string(),
            mission: req.goal.trim().to_string(),
            ..Default::default()
        };
        if matches!(ai, ReadyAi::Agent(_)) {
            new.policy.allowed_tools.push(PERM_EXTERNAL_AGENT.into());
        }
        self.admin_create_company(actor, new).await
    }

    /// A company that exists, letting employees use vendor apps when the
    /// first employee needs one.
    async fn start_policy(
        &self,
        actor: &Actor,
        company: Company,
        ai: &ReadyAi,
    ) -> CoreResult<Company> {
        if !matches!(ai, ReadyAi::Agent(_)) || company.policy.allows_tool(PERM_EXTERNAL_AGENT) {
            return Ok(company);
        }
        let mut policy = company.policy;
        policy.allowed_tools.push(PERM_EXTERNAL_AGENT.into());
        let patch = CompanyPatch {
            policy: Some(policy),
            ..Default::default()
        };
        self.admin_update_company(actor, company.id, patch).await
    }

    async fn may_hire_into(&self, actor: &Actor, company: CompanyId) -> CoreResult<()> {
        let resource = Resource::Employee {
            company,
            employee: None,
        };
        self.security
            .require(actor, Action::EmployeeHire, &resource)
            .await?;
        Ok(())
    }

    async fn start_employee(
        &self,
        actor: &Actor,
        company: &Company,
        name: &str,
        title: &str,
        ai: &ReadyAi,
    ) -> CoreResult<Employee> {
        let tools: Vec<String> = match ai {
            ReadyAi::Model(_) | ReadyAi::Later => Vec::new(),
            ReadyAi::Agent(_) => vec![PERM_EXTERNAL_AGENT.into()],
        };
        let existing = self
            .org
            .list_employees(company.id, false)
            .await?
            .into_iter()
            .find(|e| {
                e.name == name
                    && e.title == title
                    && e.role_kind == RoleKind::Specialist
                    && e.profile.tool_permissions == tools
            });
        if let Some(e) = existing {
            return Ok(e);
        }
        // No raised authority, and no tools except the vendor app itself.
        let mut new = NewEmployee::new(company.id, name, title, RoleKind::Specialist);
        new.profile.model_policy.requires_tools = false;
        new.profile.tool_permissions = tools;
        if let ReadyAi::Model(m) = ai {
            new.profile.model_policy.preferred_models = vec![m.facts.key.model_id.clone()];
        }
        self.admin_hire_employee(actor, new).await
    }
}

/// The chosen model, then ask the owner: never another model on its own.
fn first_chain(employee: EmployeeId, model: &AvailableModel) -> Chain {
    let (account_id, model_id) = (model.account_id, model.facts.key.model_id.clone());
    let target = if model.facts.local {
        TryTarget::Local {
            account_id,
            model_id,
        }
    } else {
        TryTarget::Account {
            account_id,
            model_id,
        }
    };
    Chain::new(
        employee,
        vec![
            ChainStep::Try(TryStep {
                id: "first".into(),
                target,
                max_attempts: 2,
                on_failure: vec![FailureCondition::Any],
            }),
            ChainStep::AskOwner { id: "end".into() },
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_chat_models_are_offered() {
        for id in [
            "text-embedding-3-large",
            "whisper-1",
            "tts-1-hd",
            "dall-e-3",
            "omni-moderation-latest",
            "gpt-4o-realtime-preview",
            "babbage-002",
            "gpt-3.5-turbo-instruct",
            "o3-pro",
        ] {
            assert!(!looks_like_chat("open_ai", id), "{id}");
        }
        assert!(looks_like_chat("open_ai", "gpt-4o"));
        assert!(looks_like_chat("gemini", "gemini-2.5-pro"));
        assert!(looks_like_chat("ollama", "llama3.2:3b-instruct"));
    }

    #[test]
    fn creation_dates_are_read_in_both_forms() {
        assert_eq!(
            listed_created(&json!({ "created": 1_700_000_000 })),
            Some(1_700_000_000)
        );
        assert_eq!(
            listed_created(&json!({ "created_at": "1970-01-01T00:01:00Z" })),
            Some(60)
        );
        assert_eq!(listed_created(&json!({ "created_at": "soon" })), None);
        assert_eq!(listed_created(&json!({})), None);
    }

    #[test]
    fn a_plan_is_paid_by_the_plan_and_an_unknown_price_counts_as_metered() {
        let priced = |price| AvailableModel {
            account_id: AccountId::new(),
            account_name: "a".into(),
            provider_name: "a".into(),
            facts: aai_staffing::ModelFacts {
                price,
                ..aai_staffing::ModelFacts::bare(aai_staffing::ModelKey {
                    provider: "chat_gpt_plan".into(),
                    model_id: "gpt-a".into(),
                })
            },
        };
        assert_eq!(
            cost_of(&priced(Price::Subscription), false),
            StartCost::Plan
        );
        assert_eq!(cost_of(&priced(Price::Unknown), false), StartCost::Metered);
    }

    #[test]
    fn a_custom_server_is_never_called_free_and_may_charge_elsewhere() {
        let custom = |price| AvailableModel {
            account_id: AccountId::new(),
            account_name: "a".into(),
            provider_name: "a".into(),
            facts: aai_staffing::ModelFacts {
                price,
                ..aai_staffing::ModelFacts::bare(aai_staffing::ModelKey {
                    provider: CUSTOM.into(),
                    model_id: "m".into(),
                })
            },
        };
        // On this computer it may still be a proxy to a paid service: not Local.
        assert_eq!(
            cost_of(&custom(Price::Unknown), true),
            StartCost::LocalServer
        );
        // Elsewhere, with no price known: never "free", never a certain charge.
        assert_eq!(
            cost_of(&custom(Price::Unknown), false),
            StartCost::MayCharge
        );
    }
}
