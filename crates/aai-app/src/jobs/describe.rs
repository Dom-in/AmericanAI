//! "Describe the job": a job draft from one sentence, for the owner to change
//! and accept (the pure half is `aai_jobs::describe`).
//!
//! Without a model in the request nothing leaves this computer: the draft is
//! the closest job in the library. With one, the owner has picked that exact
//! model for this one request, and it is asked once, never another instead.
//! Before the request the emergency stop, the company's Stop and pauses, the
//! connection and the spending limits are checked; unlike the owner's chat, a
//! draft is not worth going over a limit for. Whatever prevents it, the owner
//! still gets the draft made without a model, and [`AiPart`] says why.
//!
//! A draft is not stored and grants nothing. Saving it as a job profile and
//! hiring from that are separate, confirmed steps.

use super::hire::{HireModelRef, hiring_human};
use super::jobs_err;
use crate::AppCore;
use crate::change_audit::ChangeRecord;
use aai_budget::{Decision, Estimate, Origin};
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_gateway::{CallContext, ChatRequest, Message};
use aai_jobs::describe::{JobDraft, draft_from_description, draft_from_model_reply, model_prompt};
use aai_org::{PauseScope, RoleKind};
use aai_security::Actor;
use aai_staffing::ConnectionKind;
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Output limit of the one request (models that think first need the room).
const MAX_OUTPUT: u32 = 4_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DraftRequest {
    /// The job in the owner's words.
    pub description: String,
    /// Who pays for a model's draft; needed only with `model`.
    #[serde(default)]
    pub company_id: Option<CompanyId>,
    /// The model the owner picked to write the draft; `None`: no model.
    #[serde(default)]
    pub model: Option<HireModelRef>,
}

/// Why the picked model did not write the draft.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiSkip {
    EmergencyStop,
    /// The company's work is stopped or paused.
    Paused,
    /// That model is not ready on that connection.
    NotReady,
    SpendingLimit,
    /// The company has a spending limit but no boss its use could be counted
    /// to, so the limit could not hold.
    NoBoss,
    /// The request was sent and failed.
    Failed,
    /// The model answered, but not with a job.
    Unusable,
}

/// What a model did for this draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AiPart {
    NotAsked,
    Wrote {
        model: String,
    },
    NotUsed {
        why: AiSkip,
        detail: Option<String>,
        /// Whether a request was sent, so it may have cost something.
        request_sent: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftedJob {
    pub draft: JobDraft,
    pub ai: AiPart,
}

/// Why no model's draft came back: reason, detail, request sent.
struct Skipped(AiSkip, Option<String>, bool);

impl Skipped {
    fn before(why: AiSkip, detail: Option<String>) -> Self {
        Self(why, detail, false)
    }
}

impl AppCore {
    /// Draft a job from a description. See the module docs.
    pub async fn job_draft(&self, actor: &Actor, req: &DraftRequest) -> CoreResult<DraftedJob> {
        let profiles = self.jobs.list().await.map_err(jobs_err)?;
        let plain = draft_from_description(&profiles, &req.description).map_err(jobs_err)?;
        let Some(model) = &req.model else {
            return Ok(DraftedJob {
                draft: plain,
                ai: AiPart::NotAsked,
            });
        };
        let company = req.company_id.ok_or_else(|| {
            CoreError::Invalid("choose the company a model's draft is for".into())
        })?;
        hiring_human(actor, company)?;

        let (draft, ai) = match self.ask_for_draft(company, model, &req.description).await? {
            Err(Skipped(why, detail, request_sent)) => (
                plain,
                AiPart::NotUsed {
                    why,
                    detail,
                    request_sent,
                },
            ),
            Ok(reply) => match draft_from_model_reply(&profiles, &reply) {
                Ok(draft) => (
                    draft,
                    AiPart::Wrote {
                        model: model.model_id.clone(),
                    },
                ),
                Err(e) => (
                    plain,
                    AiPart::NotUsed {
                        why: AiSkip::Unusable,
                        detail: Some(e.to_string()),
                        request_sent: true,
                    },
                ),
            },
        };
        self.record_change(
            actor,
            ChangeRecord::new("job.draft", "company")
                .id(company)
                .company(company)
                .details(json!({
                    "account_id": model.account_id,
                    "model_id": model.model_id,
                    "ai": ai,
                })),
        )
        .await;
        Ok(DraftedJob { draft, ai })
    }

    /// One request to exactly `model`: its reply, or why there is none.
    async fn ask_for_draft(
        &self,
        company: CompanyId,
        model: &HireModelRef,
        description: &str,
    ) -> CoreResult<Result<String, Skipped>> {
        // Taken before the check, so a stop in between still cancels it.
        let stopped = self.cancellation.app_token();
        if self.is_stopped() {
            return Ok(Err(Skipped::before(AiSkip::EmergencyStop, None)));
        }
        let boss = self.company_boss(company).await?;
        if self.company_work_paused(company).await? {
            return Ok(Err(Skipped::before(AiSkip::Paused, None)));
        }
        let pause = match boss {
            Some(b) => self.org.is_paused(b).await?.map(|p| p.reason),
            None => self
                .org
                .active_pause(PauseScope::Company(company))
                .await?
                .map(|p| p.reason),
        };
        if let Some(reason) = pause {
            return Ok(Err(Skipped::before(AiSkip::Paused, Some(reason))));
        }
        let ready = self
            .connected_pool()
            .await?
            .ready()
            // A vendor's own app is not reached through the gateway.
            .filter(|e| e.kind != ConnectionKind::Subscription)
            .any(|e| e.connection_id == model.account_id && e.facts.key.model_id == model.model_id);
        if !ready {
            return Ok(Err(Skipped::before(AiSkip::NotReady, None)));
        }

        let (system, user) = model_prompt(description).map_err(jobs_err)?;
        let request = ChatRequest {
            model: model.model_id.clone(),
            system: Some(system),
            messages: vec![Message::user(user)],
            tools: Vec::new(),
            max_tokens: Some(MAX_OUTPUT),
            temperature: None,
            json_schema: None,
            cache_breakpoints: Vec::new(),
            effort: None,
        };
        if let Some(skip) = self.over_limit(company, boss, model, &request).await? {
            return Ok(Err(skip));
        }
        let ctx = CallContext {
            employee_id: boss,
            purpose: Some("job_draft".into()),
            ..Default::default()
        };
        tokio::select! {
            biased;
            () = stopped.cancelled() => {
                Ok(Err(Skipped(AiSkip::EmergencyStop, None, true)))
            }
            reply = self.gateway.chat(model.account_id, &request, &ctx) => Ok(match reply {
                Ok(r) => Ok(r.text()),
                Err(e) => Err(Skipped(AiSkip::Failed, Some(e.to_string()), true)),
            }),
        }
    }

    /// The company's working CEO, to whom planning costs are counted too.
    async fn company_boss(&self, company: CompanyId) -> CoreResult<Option<EmployeeId>> {
        Ok(self
            .org
            .list_employees(company, false)
            .await?
            .into_iter()
            .find(|e| {
                e.role_kind == RoleKind::Ceo && e.status != aai_org::EmploymentStatus::Suspended
            })
            .map(|e| e.id))
    }

    async fn over_limit(
        &self,
        company: CompanyId,
        boss: Option<EmployeeId>,
        model: &HireModelRef,
        request: &ChatRequest,
    ) -> CoreResult<Option<Skipped>> {
        let limits = self.budget.status(company, boss).await?;
        if limits.is_empty() {
            return Ok(None);
        }
        if boss.is_none() {
            return Ok(Some(Skipped::before(AiSkip::NoBoss, None)));
        }
        let (input, output) = (request.estimate_tokens(), MAX_OUTPUT);
        let cost = self
            .gateway
            .models(Some(model.account_id))
            .await?
            .into_iter()
            .find(|m| m.info.model_id == model.model_id)
            .and_then(|m| m.info.pricing)
            .map(|p| {
                (f64::from(input) * p.input_per_mtok + f64::from(output) * p.output_per_mtok)
                    / 1_000_000.0
            });
        let estimate = Estimate::from_usd(cost, u64::from(input) + u64::from(output))?;
        // Asked as the owner's own request, so no "work was stopped" incident
        // is opened, but what would stop unattended work stops this as well.
        Ok(
            match self
                .budget
                .check(company, boss, Origin::Owner, estimate)
                .await?
            {
                Decision::Allow
                | Decision::Warn {
                    owner_exempt: false,
                    ..
                } => None,
                Decision::Warn { .. } => Some(Skipped::before(AiSkip::SpendingLimit, None)),
                Decision::Block { reason, .. } => Some(Skipped::before(
                    AiSkip::SpendingLimit,
                    Some(reason.message()),
                )),
            },
        )
    }
}
