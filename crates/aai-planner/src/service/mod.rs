//! [`PlannerService`]: the planning loop over the pure pieces.

mod apply;
mod draft;
mod replan;
mod review;

use crate::error::{PlannerError, PlannerResult};
use crate::ids::PlanSessionId;
use crate::schema::StructuredOutput;
use crate::session::PlanningSession;
use crate::store::Store;
use crate::validate::PlanLimits;
use crate::view::{CompanySnapshot, CompanyView, ContextDocument, PlanSink, PlannerModel};
use aai_core::id::CompanyId;
use aai_core::{Event, EventBus, EventKind};
use aai_storage::Db;
use chrono::{DateTime, SubsecRound, Utc};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Tunables of the planning loop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlannerConfig {
    /// Model id to request. `None` leaves the choice to the model router.
    pub model: Option<String>,
    /// Model calls allowed per structured output: the first attempt plus
    /// repairs. At least 1.
    pub max_attempts: u32,
    /// Run the critique (review) pass at all.
    pub critique: bool,
    /// Owner setting: review every accepted draft. When false (the default)
    /// the review runs only on a final draft (one without blocking open
    /// questions) whose plan changed materially since the last reviewed
    /// revision; an unchanged plan keeps that revision's review.
    pub review_every_draft: bool,
    pub limits: PlanLimits,
    /// Owner setting: budget for the context part of a prompt, in estimated
    /// tokens. Pinned sections (objective, owner feedback, answers, reviewer
    /// findings) are kept whatever the budget; reference material, the roster
    /// and existing projects share what is left.
    pub context_budget_tokens: u32,
    /// Owner override for `ChatRequest::max_tokens` on every call. `None`
    /// uses the per-call caps in `output_caps`.
    pub max_output_tokens: Option<u32>,
    /// Output token cap of each kind of call, used when `max_output_tokens`
    /// is not set.
    pub output_caps: OutputCaps,
    /// Passed through as `ChatRequest::temperature`.
    pub temperature: Option<f32>,
    /// How the output schema is passed to the model.
    pub structured_output: StructuredOutput,
    /// How many proposals may be made for one task before re-planning is
    /// refused and the task must be escalated.
    pub max_replans_per_task: u32,
}

impl Default for PlannerConfig {
    fn default() -> Self {
        Self {
            model: None,
            max_attempts: 3,
            critique: true,
            review_every_draft: false,
            limits: PlanLimits::default(),
            context_budget_tokens: DEFAULT_CONTEXT_BUDGET_TOKENS,
            max_output_tokens: None,
            output_caps: OutputCaps::default(),
            temperature: None,
            structured_output: StructuredOutput::default(),
            max_replans_per_task: 3,
        }
    }
}

/// Default context budget. Was 24,000; a company roster, the objective and a
/// few reference documents fit well inside 12,000, and pinned sections are
/// never squeezed by it.
pub const DEFAULT_CONTEXT_BUDGET_TOKENS: u32 = 12_000;

/// Output token caps per kind of call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputCaps {
    /// Drafting, revising and repairing a plan. A full plan at the size
    /// limits is the largest output the planner asks for.
    pub plan: u32,
    /// The review pass: a list of findings.
    pub critique: u32,
    /// One re-planning proposal.
    pub replan: u32,
}

impl Default for OutputCaps {
    fn default() -> Self {
        Self {
            plan: 8_192,
            critique: 2_000,
            replan: 3_000,
        }
    }
}

impl PlannerConfig {
    /// `max_tokens` for one call: the owner override, else the call's cap
    /// (0 means no cap).
    pub(crate) fn max_tokens(&self, cap: u32) -> Option<u32> {
        self.max_output_tokens.or((cap > 0).then_some(cap))
    }
}

/// The planner. Cheap to clone; clones share the database, the bus and the
/// apply lock.
///
/// Built from the database, the event bus and a configuration. The model,
/// the company view and the sink are attached with the `with_*` methods; an
/// operation that needs one that is missing fails with
/// [`PlannerError::NotConfigured`] and does nothing else. In particular there
/// is no built-in plan generator: without a [`PlannerModel`] nothing is planned.
#[derive(Clone)]
pub struct PlannerService {
    store: Store,
    bus: EventBus,
    config: Arc<PlannerConfig>,
    model: Option<Arc<dyn PlannerModel>>,
    view: Option<Arc<dyn CompanyView>>,
    sink: Option<Arc<dyn PlanSink>>,
    /// Serialises applying, so two callers cannot create the same work twice.
    apply_lock: Arc<tokio::sync::Mutex<()>>,
}

impl PlannerService {
    pub fn new(db: Db, bus: EventBus, config: PlannerConfig) -> Self {
        Self {
            store: Store::new(db),
            bus,
            config: Arc::new(config),
            model: None,
            view: None,
            sink: None,
            apply_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    /// Attach the model that drafts, critiques and re-plans.
    pub fn with_model(mut self, model: Arc<dyn PlannerModel>) -> Self {
        self.model = Some(model);
        self
    }

    /// Attach read access to companies.
    pub fn with_company_view(mut self, view: Arc<dyn CompanyView>) -> Self {
        self.view = Some(view);
        self
    }

    /// Attach the sink that creates and changes work.
    pub fn with_sink(mut self, sink: Arc<dyn PlanSink>) -> Self {
        self.sink = Some(sink);
        self
    }

    pub fn config(&self) -> &PlannerConfig {
        &self.config
    }

    pub(crate) fn store(&self) -> &Store {
        &self.store
    }

    pub(crate) fn model(&self) -> PlannerResult<&Arc<dyn PlannerModel>> {
        self.model
            .as_ref()
            .ok_or(PlannerError::NotConfigured("planner model", "with_model"))
    }

    pub(crate) fn view(&self) -> PlannerResult<&Arc<dyn CompanyView>> {
        self.view.as_ref().ok_or(PlannerError::NotConfigured(
            "company view",
            "with_company_view",
        ))
    }

    pub(crate) fn sink(&self) -> PlannerResult<&Arc<dyn PlanSink>> {
        self.sink
            .as_ref()
            .ok_or(PlannerError::NotConfigured("plan sink", "with_sink"))
    }

    pub(crate) async fn apply_guard(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.apply_lock.lock().await
    }

    /// Current time at the precision the database stores, so a value returned
    /// from a mutation equals the one read back later.
    pub(crate) fn now(&self) -> DateTime<Utc> {
        aai_core::now().trunc_subsecs(6)
    }

    pub(crate) fn publish(&self, kind: EventKind, summary: String, payload: serde_json::Value) {
        self.bus.publish(Event::new(kind, summary, payload));
    }

    /// Read the company through the view.
    pub(crate) async fn snapshot(
        &self,
        company: CompanyId,
        objective: &str,
    ) -> PlannerResult<CompanySnapshot> {
        let view = self.view()?;
        let as_view = |e: aai_core::CoreError| PlannerError::View(e.to_string());
        let profile = view
            .company_profile(company)
            .await
            .map_err(as_view)?
            .ok_or_else(|| PlannerError::NotFound {
                entity: "company",
                id: company.to_string(),
            })?;
        let roster = view.roster(company).await.map_err(as_view)?;
        let projects = view.existing_projects(company).await.map_err(as_view)?;
        let documents: Vec<ContextDocument> = view
            .context_documents(company, objective)
            .await
            .map_err(as_view)?;
        Ok(CompanySnapshot {
            profile,
            roster,
            projects,
            documents,
        })
    }

    // ----- queries -----

    pub async fn session(&self, id: PlanSessionId) -> PlannerResult<PlanningSession> {
        self.store().session(id).await
    }

    /// A company's sessions, newest first.
    pub async fn sessions(&self, company: CompanyId) -> PlannerResult<Vec<PlanningSession>> {
        self.store().sessions_of(company).await
    }
}
