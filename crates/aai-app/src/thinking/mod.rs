//! How hard a model thinks: the owner's choice per employee and per
//! conversation.
//!
//! Only levels the current model is known to accept can be chosen (see
//! `aai_gateway::effort`). With no choice nothing is sent and nothing
//! changes. The gateway maps or drops the level for each model that answers,
//! so a fallback never receives a level it does not have, and records which
//! level went out.
//!
//! The choice changes cost, never permission: budgets, pauses, grants and
//! the emergency stop apply to every call as before.

mod models;
mod store;

pub(crate) use models::ThinkingModels;
pub use store::ThinkingChange;
pub(crate) use store::ThinkingStore;

use crate::AppCore;
use crate::change_audit::ChangeRecord;
use crate::conversations::ConversationId;
use aai_core::id::{AccountId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_gateway::{Effort, EffortSupport, effort};
use aai_runtime::{ModelClient, ModelNeeds};
use aai_security::{Action, Actor, Resource, Role};
use aai_workforce::{EmployeeDirectory, RoutedModels};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// What a choice applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "scope", content = "id", rename_all = "snake_case")]
pub enum ThinkingScope {
    /// Everything this employee does.
    Employee(EmployeeId),
    /// One conversation with a model.
    Conversation(ConversationId),
}

impl ThinkingScope {
    fn parts(self) -> (&'static str, String) {
        match self {
            Self::Employee(id) => ("employee", id.to_string()),
            Self::Conversation(id) => ("conversation", id.to_string()),
        }
    }
}

/// What more thinking costs the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThinkingCost {
    /// Thinking is billed as output tokens.
    Tokens,
    /// A model on the owner's own hardware: time, not money.
    Local,
    /// A vendor program on the owner's own plan: the plan's limits.
    Plan,
}

/// One employee's or conversation's choice, and what can be chosen.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ThinkingView {
    /// The owner's choice; `None` is the provider's own default.
    pub level: Option<Effort>,
    /// What the current model accepts, weakest first. Empty when that is
    /// not known: then there is nothing to choose.
    pub levels: Vec<Effort>,
    /// The provider's own default, when it says so.
    pub default_level: Option<Effort>,
    /// What the current model gets for `level`.
    pub used: Option<Effort>,
    /// The model (or vendor program) the levels belong to.
    pub model: Option<String>,
    pub cost: ThinkingCost,
    /// The employee's newest model call, when it got another level.
    pub last_change: Option<ThinkingChange>,
}

/// The model or program that would do the next piece of work.
struct Current {
    name: Option<String>,
    support: Option<EffortSupport>,
    cost: ThinkingCost,
}

impl Current {
    const NONE: Self = Self {
        name: None,
        support: None,
        cost: ThinkingCost::Tokens,
    };
}

impl AppCore {
    pub(crate) fn thinking(&self) -> ThinkingStore {
        ThinkingStore::new(self.db.pool().clone())
    }

    /// The choice at `scope` and the levels the current model accepts.
    /// Calls no model.
    pub async fn thinking_view(
        &self,
        actor: &Actor,
        scope: ThinkingScope,
    ) -> CoreResult<ThinkingView> {
        self.thinking_allowed(actor, scope, Action::EmployeeView)
            .await?;
        let store = self.thinking();
        let level = store.get(scope).await?;
        let current = self.thinking_current(scope).await?;
        let last_change = match (scope, level) {
            (ThinkingScope::Employee(e), Some(asked)) => store.last_change(e, asked).await?,
            _ => None,
        };
        let (levels, default_level) = current
            .support
            .map_or((Vec::new(), None), |s| (s.levels, s.default));
        Ok(ThinkingView {
            used: level.and_then(|l| effort::fit(l, &levels)),
            level,
            levels,
            default_level,
            model: current.name,
            cost: current.cost,
            last_change,
        })
    }

    /// Choose a level, or with `None` go back to the provider's default. A
    /// level the current model is not known to accept is refused.
    pub async fn set_thinking_level(
        &self,
        actor: &Actor,
        scope: ThinkingScope,
        level: Option<Effort>,
    ) -> CoreResult<ThinkingView> {
        let person = actor.human().ok_or_else(|| {
            CoreError::PermissionDenied(
                "only a signed-in person can change how hard a model thinks".into(),
            )
        })?;
        let resource = self
            .thinking_allowed(actor, scope, Action::EmployeeUpdate)
            .await?;
        if let Some(l) = level {
            let current = self.thinking_current(scope).await?;
            if !current.support.is_some_and(|s| s.levels.contains(&l)) {
                return Err(CoreError::Invalid(format!(
                    "{} is not known to accept the thinking level \"{l}\"",
                    current.name.as_deref().unwrap_or("the current model")
                )));
            }
        }
        let store = self.thinking();
        let before = store.get(scope).await?;
        let change = json!({ "thinking_level": { "before": before, "after": level } });
        match (scope, resource) {
            (ThinkingScope::Employee(_), Some(resource)) => {
                self.security
                    .require_and_record(actor, Action::EmployeeUpdate, &resource, change)
                    .await?;
            }
            (ThinkingScope::Conversation(id), _) => {
                // Recorded like the employee's choice. The conversation's
                // model choice is not audited; this changes what it costs.
                self.record_change(
                    actor,
                    ChangeRecord::new("conversation.thinking_level", "conversation")
                        .id(id)
                        .details(change),
                )
                .await;
            }
            (ThinkingScope::Employee(_), None) => {
                return Err(CoreError::Internal(
                    "an employee's thinking level without its resource".into(),
                ));
            }
        }
        store
            .set(scope, level, &format!("user:{}", person.user_id()))
            .await?;
        self.thinking_view(actor, scope).await
    }

    /// Check `action` for an employee. A conversation is like its model
    /// choice: whoever is signed in at the app may change it, it must exist,
    /// and there is no company to check.
    async fn thinking_allowed(
        &self,
        actor: &Actor,
        scope: ThinkingScope,
        action: Action,
    ) -> CoreResult<Option<Resource>> {
        match scope {
            ThinkingScope::Employee(id) => {
                let resource = Resource::Employee {
                    company: self.org.get_employee(id).await?.company_id,
                    employee: Some(id),
                };
                self.security.require(actor, action, &resource).await?;
                Ok(Some(resource))
            }
            ThinkingScope::Conversation(id) => {
                let Some(person) = actor.human() else {
                    return Err(CoreError::PermissionDenied(
                        "only a signed-in person can use a conversation".into(),
                    ));
                };
                // Reading is like reading the conversation. A change makes its
                // answers cost more, which a read-only account may not do.
                if action != Action::EmployeeView && person.role() == Role::Viewer {
                    return Err(CoreError::PermissionDenied(
                        "a read-only account cannot change how hard a model thinks".into(),
                    ));
                }
                self.conversations()
                    .get(id)
                    .await?
                    .ok_or_else(|| CoreError::not_found("conversation", id))?;
                Ok(None)
            }
        }
    }

    async fn thinking_current(&self, scope: ThinkingScope) -> CoreResult<Current> {
        match scope {
            ThinkingScope::Conversation(id) => {
                let c = self
                    .conversations()
                    .get(id)
                    .await?
                    .ok_or_else(|| CoreError::not_found("conversation", id))?;
                match (c.account_id, c.model_id) {
                    (Some(account), Some(model)) => {
                        self.thinking_model(account, &model, false).await
                    }
                    _ => Ok(Current::NONE),
                }
            }
            ThinkingScope::Employee(id) => {
                if let Some(agent) = self.ext_agent_staffing(id).await? {
                    let spec = self.ext_agent_spec(&agent).await?.0;
                    return Ok(Current {
                        support: aai_extagent::effort::support(&spec),
                        cost: match spec.auth.mode {
                            aai_extagent::AuthMode::VendorLogin => ThinkingCost::Plan,
                            aai_extagent::AuthMode::ApiKey => ThinkingCost::Tokens,
                        },
                        name: Some(spec.app_name().to_string()),
                    });
                }
                let profile = self
                    .staff
                    .profile(id)
                    .await?
                    .ok_or_else(|| CoreError::not_found("employee", id))?;
                let tools = profile.uses_tools;
                let needs = ModelNeeds {
                    tools,
                    vision: profile.needs_vision,
                    task_kind: None,
                    policy: profile.model_policy,
                };
                // The choice a run's first step makes, without calling a model.
                match RoutedModels::new(&self.db, self.router.clone())
                    .select(&needs, 0, &[])
                    .await
                {
                    Ok(m) => self.thinking_model(m.account_id, &m.model_id, tools).await,
                    Err(_) => Ok(Current::NONE), // no usable model yet
                }
            }
        }
    }

    async fn thinking_model(
        &self,
        account: AccountId,
        model: &str,
        tools: bool,
    ) -> CoreResult<Current> {
        // The conversation's account may have been removed since.
        let Some(a) = self
            .gateway
            .accounts()
            .await?
            .into_iter()
            .find(|a| a.id == account)
        else {
            return Ok(Current::NONE);
        };
        let info = self
            .gateway
            .models(Some(account))
            .await?
            .into_iter()
            .find(|m| m.info.model_id == model)
            .map(|m| m.info);
        let local = a.provider.descriptor().local
            && info
                .as_ref()
                .is_none_or(|i| i.pricing.as_ref().is_some_and(|p| p.is_free()));
        Ok(Current {
            support: self.gateway.effort_support(account, model, tools).await?,
            cost: if local {
                ThinkingCost::Local
            } else {
                ThinkingCost::Tokens
            },
            name: Some(info.map_or_else(|| model.to_string(), |i| i.display_name)),
        })
    }
}
