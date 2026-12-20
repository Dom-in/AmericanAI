//! The simple start: from one connected AI to a chat with one employee.
//!
//! A newcomer has rated no model, so the "New company" wizard (whose CEO
//! needs a rated model) has nothing to offer them. This path hires one
//! specialist instead, a position the staffing rules fill with any connected
//! model, with no tools: in the chat it can write answers and nothing else.
//! The company keeps the default policy.
//!
//! [`AppCore::simple_start_models`] lists the models that employee could use,
//! best first; [`AppCore::simple_start_begin`] creates the company, the
//! employee, its model chain and an empty conversation. Neither calls a
//! model: the first request leaves only when the owner sends a message.

use crate::AppCore;
use crate::change_audit::ChangeRecord;
use crate::company_writes::Change;
use crate::conversations::{Conversation, ConversationId, NewConversation};
use crate::staffing::staffing_err;
use aai_core::id::{AccountId, CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_models::{Capability, infer};
use aai_org::{Company, Employee, NewCompany, NewEmployee, RoleKind};
use aai_security::{Action, Actor, Resource};
use aai_staffing::{
    AvailableModel, Chain, ChainStep, FailureCondition, ModelCatalogue, Position, Price, Tier,
    TryStep, TryTarget,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;

/// Provider id of the built-in test provider, whose replies are scripted.
const MOCK: &str = "mock";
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
    /// The provider charges for use, or does not say what it charges.
    Metered,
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
    pub account_id: AccountId,
    pub model_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimpleStarted {
    pub company_id: CompanyId,
    pub employee_id: EmployeeId,
    pub conversation_id: ConversationId,
}

/// Ids that name something other than a chat model. A hint from the name
/// only: such a model is not offered here, and stays available elsewhere.
fn looks_like_chat(provider: &str, model_id: &str) -> bool {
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

fn cost_of(m: &AvailableModel) -> StartCost {
    match m.facts.price {
        _ if m.facts.key.provider == MOCK => StartCost::TestOnly,
        Price::Local => StartCost::Local,
        Price::FreeTier => StartCost::ListedFree,
        _ => StartCost::Metered,
    }
}

fn option_of(m: &AvailableModel) -> StartModel {
    StartModel {
        account_id: m.account_id,
        account_name: m.account_name.clone(),
        provider: m.facts.key.provider.clone(),
        provider_name: m.provider_name.clone(),
        model_id: m.facts.key.model_id.clone(),
        display_name: m.facts.display_name.clone(),
        cost: cost_of(m),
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

/// What the employee is told about itself before the first message.
fn persona(e: &Employee, company: &str, goal: &str) -> String {
    let goal = goal.trim();
    let mut p = format!(
        "You are {}, {} at {company}. You talk directly with the owner of the company.\n\
         Answer in the language the owner writes in, in plain words, and give a useful result \
         straight away. Ask a question only when you cannot start without the answer.\n\
         In this chat you can only write replies. You cannot open files, use the internet, run \
         programs or send anything, so never say that you did. If that is needed, say so.",
        e.name, e.title
    );
    if !goal.is_empty() {
        p.push_str("\nThe owner hired you to help with this: ");
        p.push_str(goal);
    }
    p
}

impl AppCore {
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
            .filter_map(|m| Some((*place.get(&m.facts.key)?, m)))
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
        Ok(models.iter().map(|(_, m)| option_of(m)).collect())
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
        let pool = self.connected_pool().await?;
        let model = pool
            .available_models()
            .into_iter()
            .find(|m| m.account_id == req.account_id && m.facts.key.model_id == req.model_id)
            .ok_or_else(|| {
                CoreError::Invalid(format!(
                    "{} is not ready on that connection; choose another one",
                    req.model_id
                ))
            })?;

        let company = self.start_company(actor, req, name, title).await?;
        let employee = self
            .start_employee(actor, &company, name, title, &model)
            .await?;
        if self
            .staffing
            .chain(employee.id)
            .await
            .map_err(staffing_err)?
            .is_none()
        {
            self.staffing
                .save_chain(
                    actor,
                    employee.id,
                    &first_chain(employee.id, &model),
                    None,
                    "set up by the guided start",
                    &pool,
                )
                .await
                .map_err(staffing_err)?;
        }
        let conversation = self
            .conversations()
            .create(NewConversation {
                title: Some(employee.name.clone()),
                system_prompt: Some(persona(&employee, &company.name, &req.goal)),
                account_id: Some(req.account_id),
                model_id: Some(req.model_id.clone()),
            })
            .await?;
        self.record_change(
            actor,
            ChangeRecord::new("simple_start.begin", "company")
                .id(company.id)
                .company(company.id)
                .details(json!({
                    "employee_id": employee.id,
                    "account_id": req.account_id,
                    "model_id": req.model_id,
                    "conversation_id": conversation.id,
                })),
        )
        .await;
        Ok(SimpleStarted {
            company_id: company.id,
            employee_id: employee.id,
            conversation_id: conversation.id,
        })
    }

    /// An empty conversation with an employee that already has a model chain
    /// (the boss the "New company" wizard just hired). Calls no model. For
    /// someone who may give that company work.
    pub async fn simple_start_chat(
        &self,
        actor: &Actor,
        employee: EmployeeId,
    ) -> CoreResult<Conversation> {
        let e = self.org.get_employee(employee).await?;
        self.changing(actor, Change::NewTask(e.company_id)).await?;
        let company = self.org.get_company(e.company_id).await?;
        let chain = self
            .staffing
            .chain(employee)
            .await
            .map_err(staffing_err)?
            .ok_or_else(|| CoreError::Invalid(format!("{} has no AI chosen yet", e.name)))?;
        let ready = self.connected_pool().await?.available_models();
        let model = chain
            .chain
            .steps
            .iter()
            .filter_map(ChainStep::as_try)
            .find_map(|t| {
                ready.iter().find(|m| {
                    m.facts.key.model_id == t.target.model_id()
                        && match &t.target {
                            TryTarget::Provider { provider, .. } => {
                                *provider == m.facts.key.provider
                            }
                            TryTarget::Account { account_id, .. }
                            | TryTarget::Local { account_id, .. } => *account_id == m.account_id,
                        }
                })
            })
            .ok_or_else(|| CoreError::Invalid(format!("no AI chosen for {} is ready", e.name)))?;
        Ok(self
            .conversations()
            .create(NewConversation {
                title: Some(e.name.clone()),
                system_prompt: Some(persona(&e, &company.name, "")),
                account_id: Some(model.account_id),
                model_id: Some(model.facts.key.model_id.clone()),
            })
            .await?)
    }

    /// The company to hire into: the one asked for, the one an earlier
    /// attempt left behind (same name, nobody else in it), or a new one. One
    /// that exists needs the right to hire there, also when the employee turns
    /// out to exist already, and one the actor may not see is never matched.
    async fn start_company(
        &self,
        actor: &Actor,
        req: &SimpleStartRequest,
        name: &str,
        title: &str,
    ) -> CoreResult<Company> {
        if let Some(id) = req.company_id {
            self.may_hire_into(actor, id).await?;
            return Ok(self.org.get_company(id).await?);
        }
        let wanted = req.company_name.trim();
        for c in self.companies_for(actor).await? {
            if c.name != wanted {
                continue;
            }
            let people = self.org.list_employees(c.id, true).await?;
            if people.iter().all(|e| e.name == name && e.title == title) {
                self.may_hire_into(actor, c.id).await?;
                return Ok(c);
            }
        }
        self.admin_create_company(
            actor,
            NewCompany {
                name: wanted.to_string(),
                mission: req.goal.trim().to_string(),
                ..Default::default()
            },
        )
        .await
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
        model: &AvailableModel,
    ) -> CoreResult<Employee> {
        let existing = self
            .org
            .list_employees(company.id, false)
            .await?
            .into_iter()
            .find(|e| e.name == name && e.title == title && e.role_kind == RoleKind::Specialist);
        if let Some(e) = existing {
            return Ok(e);
        }
        // No tools and no raised authority: hiring here grants nothing.
        let mut new = NewEmployee::new(company.id, name, title, RoleKind::Specialist);
        new.profile.model_policy.requires_tools = false;
        new.profile.model_policy.preferred_models = vec![model.facts.key.model_id.clone()];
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
}
