//! A model for the work one automation starts, instead of the employee's
//! usual one.
//!
//! * It applies to the tasks the automation creates and only to those: not to
//!   the employee's other work, and not to tasks the employee makes out of
//!   them.
//! * While it cannot be used the employee's own order decides, among models
//!   that cost no more ([`aai_router::Router::choose_for_work`]). If none is
//!   left the task waits. Either way the owner is told once and the
//!   automation says so until the model works again.
//! * Company budgets and limits are checked around this, as for every call.

use super::checks::task_for;
use super::{automation_action, automation_resource};
use crate::AppCore;
use aai_automation::{Workflow, WorkflowId};
use aai_comms::{NewNotification, NotificationKind, NotificationService, Severity};
use aai_core::id::{AccountId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_router::fallback::{Choice, CostClass, FailureKind, FallbackChain};
use aai_router::{ExclusionReason, ModelRef, Router, RouterError, RoutingRequest};
use aai_runtime::ModelNeeds;
use aai_security::Actor;
use aai_storage::sqlx::{self, Row, SqlitePool, sqlite::SqliteRow};
use aai_storage::{StorageError, parse_ts, ts};
use aai_workforce::{AgentModelPolicy, EmployeeDirectory, RoutedModels};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// What the owner picks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelPick {
    pub account_id: AccountId,
    pub model_id: String,
}

impl ModelPick {
    pub(super) fn to_ref(&self) -> ModelRef {
        ModelRef::new(self.account_id, self.model_id.clone())
    }
}

/// Whether the chosen model can do the work now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelState {
    Ready,
    /// The account was removed from the app.
    AccountGone,
    /// The account's key or sign-in no longer works.
    SignedOut,
    AccountOff,
    /// The account no longer offers the model.
    ModelGone,
    ModelOff,
    /// It cannot do what this employee's work needs.
    Unfit,
    /// The account reached its limit, or the service refuses for now.
    Resting,
    /// The employee works through another company's app, which picks the model.
    OtherApp,
}

impl ModelState {
    fn of(why: &ExclusionReason) -> Self {
        use ExclusionReason as E;
        match why {
            E::AccountMissing => Self::AccountGone,
            E::AccountDisabled => Self::AccountOff,
            E::ModelUnavailable => Self::ModelGone,
            E::ModelDisabled => Self::ModelOff,
            E::CircuitOpen {
                cause: FailureKind::Auth,
                ..
            } => Self::SignedOut,
            E::CircuitOpen {
                cause: FailureKind::ModelUnavailable,
                ..
            } => Self::ModelGone,
            E::CircuitOpen { .. }
            | E::MonthlyLimitReached { .. }
            | E::AccountCoolingDown { .. }
            | E::AlreadyFailed => Self::Resting,
            _ => Self::Unfit,
        }
    }
}

/// An automation's own model, as its screen shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelView {
    #[serde(flatten)]
    pub pick: ModelPick,
    /// As it was called when it was chosen, so it can be named when it is gone.
    pub account_name: String,
    pub model_name: String,
    pub state: ModelState,
    /// Since when its work has not used this model.
    pub away_since: Option<DateTime<Utc>>,
    /// The model used instead; without one its work waits.
    pub away_model: Option<String>,
}

/// A stored choice.
#[derive(Debug, Clone, PartialEq)]
pub struct AutomationModel {
    pick: ModelPick,
    account_name: String,
    model_name: String,
    cost: CostClass,
    away: Option<Away>,
}

#[derive(Debug, Clone, PartialEq)]
struct Away {
    since: DateTime<Utc>,
    why: String,
    /// `None`: the work waits.
    model: Option<String>,
}

impl AutomationModel {
    fn from_row(row: &SqliteRow) -> CoreResult<Self> {
        let get = |c: &str| row.try_get::<String, _>(c).map_err(StorageError::from);
        let maybe = |c: &str| {
            row.try_get::<Option<String>, _>(c)
                .map_err(StorageError::from)
        };
        let away = match maybe("away_since")? {
            Some(since) => Some(Away {
                since: parse_ts(&since)?,
                why: maybe("away_why")?.unwrap_or_default(),
                model: maybe("away_model")?,
            }),
            None => None,
        };
        Ok(Self {
            pick: ModelPick {
                account_id: get("account_id")?
                    .parse()
                    .map_err(|e| CoreError::Storage(format!("a stored account id: {e}")))?,
                model_id: get("model_id")?,
            },
            account_name: get("account_name")?,
            model_name: get("model_name")?,
            // Unreadable is unknown: nothing that costs money stands in then.
            cost: serde_json::from_str(&get("cost_class")?).unwrap_or(CostClass::Unknown),
            away,
        })
    }

    fn label(&self) -> String {
        format!("{} ({})", self.model_name, self.account_name)
    }
}

/// How the reason of waiting work begins (`lib/backendText.ts` knows it).
const WAITS: &str = "the model chosen for this automation is not available:";

fn cost_text(cost: CostClass) -> String {
    serde_json::to_string(&cost).unwrap_or_default()
}

/// What a run needs to be given a model.
pub(crate) struct Turn<'a> {
    pub employee: EmployeeId,
    /// The employee's own order.
    pub chain: &'a FallbackChain,
    pub request: &'a RoutingRequest,
    /// What already failed for this work.
    pub exclude: &'a [ModelRef],
}

/// The models chosen for single automations (migration
/// `0133_automation_checks.sql`), and how each run's choice is made.
#[derive(Clone)]
pub struct AutomationModels {
    pool: SqlitePool,
    notifications: NotificationService,
}

impl AutomationModels {
    pub(crate) fn new(pool: SqlitePool, notifications: NotificationService) -> Self {
        Self {
            pool,
            notifications,
        }
    }

    pub(crate) async fn get(&self, id: WorkflowId) -> CoreResult<Option<AutomationModel>> {
        sqlx::query("SELECT * FROM automation_models WHERE workflow_id = ?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await
            .map_err(StorageError::from)?
            .as_ref()
            .map(AutomationModel::from_row)
            .transpose()
    }

    pub(super) async fn set(&self, id: WorkflowId, m: &AutomationModel) -> CoreResult<()> {
        sqlx::query(
            "INSERT INTO automation_models (workflow_id, account_id, model_id, account_name, model_name, cost_class, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(workflow_id) DO UPDATE SET account_id = excluded.account_id, model_id = excluded.model_id,
                 account_name = excluded.account_name, model_name = excluded.model_name, cost_class = excluded.cost_class,
                 updated_at = excluded.updated_at, away_since = NULL, away_why = NULL, away_model = NULL",
        )
        .bind(id.to_string())
        .bind(m.pick.account_id.to_string())
        .bind(&m.pick.model_id)
        .bind(&m.account_name)
        .bind(&m.model_name)
        .bind(cost_text(m.cost))
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await
        .map_err(StorageError::from)?;
        Ok(())
    }

    pub(super) async fn clear(&self, id: WorkflowId) -> CoreResult<()> {
        sqlx::query("DELETE FROM automation_models WHERE workflow_id = ?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await
            .map_err(StorageError::from)?;
        Ok(())
    }

    /// The model for the next turn of work this automation started, or why
    /// it has to wait, in words for the owner.
    pub(crate) async fn choose(
        &self,
        router: &Router,
        id: WorkflowId,
        chosen: &AutomationModel,
        turn: Turn<'_>,
    ) -> Result<Choice, String> {
        let wanted = chosen.pick.to_ref();
        let picked = router
            .choose_for_work(
                turn.employee,
                (&wanted, chosen.cost),
                turn.chain,
                turn.request,
                turn.exclude,
            )
            .await;
        match picked {
            Ok(w) => {
                match &w.stand_in {
                    None => self.back(id, chosen, w.cost).await,
                    Some(why) => {
                        let c = &w.choice.candidate;
                        let used = format!("{} ({})", c.model_id, c.account_name);
                        self.away(id, chosen, &why.to_string(), Some(used)).await;
                    }
                }
                Ok(w.choice)
            }
            Err(e @ (RouterError::OptionsExhausted(_) | RouterError::NoEligibleOption(_))) => {
                let why = router
                    .why_not(turn.employee, &wanted, turn.request)
                    .await
                    .map_err(|e| e.to_string())?
                    .unwrap_or(ExclusionReason::AlreadyFailed)
                    .to_string();
                self.away(id, chosen, &why, None).await;
                Err(format!(
                    "{WAITS} {}: {why}. No other model that costs no more is free either. Make it work again, \
                     or choose another model for the automation. ({e})",
                    chosen.label()
                ))
            }
            Err(e) => Err(e.to_string()),
        }
    }

    /// The chosen model does the work.
    async fn back(&self, id: WorkflowId, chosen: &AutomationModel, cost: CostClass) {
        if chosen.away.is_none() && chosen.cost == cost {
            return;
        }
        let done = sqlx::query(
            "UPDATE automation_models SET cost_class = ?, away_since = NULL, away_why = NULL, away_model = NULL
             WHERE workflow_id = ? AND account_id = ? AND model_id = ?",
        )
        .bind(cost_text(cost))
        .bind(id.to_string())
        .bind(chosen.pick.account_id.to_string())
        .bind(&chosen.pick.model_id)
        .execute(&self.pool)
        .await;
        if let Err(e) = done {
            tracing::error!(workflow = %id, error = %e, "could not record that an automation is back on its model");
        }
    }

    /// Another model does the work, or none can. Told once, not every turn.
    async fn away(
        &self,
        id: WorkflowId,
        chosen: &AutomationModel,
        why: &str,
        instead: Option<String>,
    ) {
        let known = chosen.away.as_ref();
        if known.is_some_and(|a| a.model == instead && a.why == why) {
            return;
        }
        let done = sqlx::query(
            "UPDATE automation_models SET away_since = COALESCE(away_since, ?), away_why = ?, away_model = ?
             WHERE workflow_id = ? AND account_id = ? AND model_id = ?",
        )
        .bind(ts(aai_core::now()))
        .bind(why)
        .bind(&instead)
        .bind(id.to_string())
        .bind(chosen.pick.account_id.to_string())
        .bind(&chosen.pick.model_id)
        .execute(&self.pool)
        .await;
        if let Err(e) = done {
            tracing::error!(workflow = %id, error = %e, "could not record that an automation's model is not used");
        }
        // Another reason alone (a rest that was prolonged) is not news.
        if known.is_some_and(|a| a.model.is_some() == instead.is_some()) {
            return;
        }
        let name = self.name_of(id).await;
        let model = chosen.label();
        let (severity, title, body) = match &instead {
            Some(used) => (
                Severity::Info,
                format!("\"{name}\" uses another AI model for now"),
                format!("{model} cannot be used: {why}. {used} does the work and costs no more."),
            ),
            None => (
                Severity::Warning,
                format!("\"{name}\" waits for its AI model"),
                format!(
                    "{model} cannot be used: {why}. No other model that costs no more is free. \
                     Make it work again, or choose another model for the automation."
                ),
            ),
        };
        let note = NewNotification::new(NotificationKind::AgentSwitchedProvider, severity, title)
            .body(body);
        if let Err(e) = self.notifications.notify(note).await {
            tracing::error!(workflow = %id, error = %e, "could not tell the owner about an automation's model");
        }
    }

    async fn name_of(&self, id: WorkflowId) -> String {
        let found: Result<Option<String>, _> =
            sqlx::query_scalar("SELECT name FROM automation_workflows WHERE id = ?")
                .bind(id.to_string())
                .fetch_optional(&self.pool)
                .await;
        match found {
            Ok(Some(name)) => name,
            Ok(None) => "An automation".into(),
            Err(e) => {
                tracing::error!(workflow = %id, error = %e, "could not read an automation's name");
                "An automation".into()
            }
        }
    }
}

impl AppCore {
    pub(super) fn automation_models(&self) -> AutomationModels {
        AutomationModels::new(self.db.pool().clone(), self.notifications.clone())
    }

    /// Why `employee` cannot work with `model` now.
    async fn model_problem(
        &self,
        employee: EmployeeId,
        model: &ModelRef,
    ) -> CoreResult<Option<ExclusionReason>> {
        let profile = self
            .staff
            .profile(employee)
            .await?
            .ok_or_else(|| CoreError::not_found("employee", employee))?;
        let policy: AgentModelPolicy = serde_json::from_value(profile.model_policy.clone())
            .map_err(|e| CoreError::Invalid(format!("the employee's model settings: {e}")))?;
        let needs = ModelNeeds {
            tools: profile.uses_tools,
            vision: profile.needs_vision,
            task_kind: None,
            policy: profile.model_policy,
        };
        let request = RoutedModels::new(&self.db, self.router.clone())
            .routing_request(&needs, &policy)
            .await
            .map_err(|e| CoreError::Invalid(e.message))?;
        Ok(self.router.why_not(employee, model, &request).await?)
    }

    /// A pick with what is known about it, refused when it is not one of the
    /// connected models or could not do this employee's work.
    pub(super) async fn checked_model(
        &self,
        employee: Option<EmployeeId>,
        pick: &ModelPick,
    ) -> CoreResult<AutomationModel> {
        let employee = employee.ok_or_else(|| {
            CoreError::Invalid("choose who does the work before choosing a model for it".into())
        })?;
        if self.ext_agent_staffing(employee).await?.is_some() {
            return Err(CoreError::Invalid(
                "this employee works through another company's app, which picks the model itself"
                    .into(),
            ));
        }
        let account = self
            .gateway
            .accounts()
            .await?
            .into_iter()
            .find(|a| a.id == pick.account_id)
            .ok_or_else(|| CoreError::not_found("AI connection", pick.account_id))?;
        let model = self
            .gateway
            .models(Some(pick.account_id))
            .await?
            .into_iter()
            .find(|m| m.info.model_id == pick.model_id)
            .ok_or_else(|| CoreError::not_found("AI model", &pick.model_id))?;
        // A model that only rests now is a fine choice for later.
        if let Some(why) = self.model_problem(employee, &pick.to_ref()).await?
            && ModelState::of(&why) != ModelState::Resting
        {
            return Err(CoreError::Invalid(format!(
                "{} ({}) cannot be used: {why}",
                model.info.display_name, account.display_name
            )));
        }
        Ok(AutomationModel {
            cost: self.router.cost_of(&account, &model.info),
            pick: pick.clone(),
            account_name: account.display_name,
            model_name: model.info.display_name,
            away: None,
        })
    }

    /// Give an automation a model of its own (`Some`), or go back to the
    /// employee's usual one (`None`). Authorised and audited like any change
    /// to an automation; also applies to its work that is waiting for a model.
    pub async fn automation_model_set(
        &self,
        actor: &Actor,
        id: WorkflowId,
        pick: Option<&ModelPick>,
    ) -> CoreResult<()> {
        let wf = self.automation.get(id).await?;
        let company = wf.spec.company;
        self.security
            .require(
                actor,
                automation_action(company),
                &automation_resource(company),
            )
            .await?;
        let model = match pick {
            Some(pick) => {
                let employee = task_for(&wf.spec).ok_or_else(|| {
                    CoreError::Invalid(
                        "this automation gives no employee a task, so there is no model to choose"
                            .into(),
                    )
                })?;
                Some(self.checked_model(Some(employee), pick).await?)
            }
            None => None,
        };
        self.security
            .require_and_record(
                actor,
                automation_action(company),
                &automation_resource(company),
                json!({ "automation": "model_set", "workflow_id": id.to_string(), "model": pick }),
            )
            .await?;
        let models = self.automation_models();
        let outcome = match &model {
            Some(m) => models.set(id, m).await,
            None => models.clear(id).await,
        };
        self.audit_automation_failure(actor, company, "model_set", &outcome)
            .await;
        // Work that waits for the old choice has a new one to try.
        self.retry_waiting_soon();
        outcome
    }

    /// The account's last request was refused for its key or sign-in.
    async fn is_signed_out(&self, id: AccountId) -> CoreResult<bool> {
        let account = self
            .gateway
            .accounts()
            .await?
            .into_iter()
            .find(|a| a.id == id);
        Ok(account.is_some_and(|a| {
            a.health.status == aai_gateway::HealthStatus::Unavailable
                && matches!(
                    a.health.last_error_kind.as_deref(),
                    Some("auth" | "missing_credential")
                )
        }))
    }

    pub(super) async fn model_view(&self, wf: &Workflow) -> CoreResult<Option<ModelView>> {
        let Some(m) = self.automation_models().get(wf.id).await? else {
            return Ok(None);
        };
        let state = match task_for(&wf.spec) {
            None => ModelState::Unfit,
            Some(e) if self.ext_agent_staffing(e).await?.is_some() => ModelState::OtherApp,
            Some(e) => self
                .model_problem(e, &m.pick.to_ref())
                .await?
                .map_or(ModelState::Ready, |why| ModelState::of(&why)),
        };
        // A refused key or sign-in first shows as an account that rests.
        let state = if state == ModelState::Resting && self.is_signed_out(m.pick.account_id).await?
        {
            ModelState::SignedOut
        } else {
            state
        };
        Ok(Some(ModelView {
            state,
            pick: m.pick,
            account_name: m.account_name,
            model_name: m.model_name,
            away_since: m.away.as_ref().map(|a| a.since),
            away_model: m.away.and_then(|a| a.model),
        }))
    }
}
