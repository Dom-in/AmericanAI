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

use super::ask_once::{AiSkip, Skipped};
use super::hire::{HireModelRef, hiring_human};
use super::jobs_err;
use crate::AppCore;
use crate::change_audit::ChangeRecord;
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};
use aai_gateway::{ChatRequest, Message};
use aai_jobs::describe::{JobDraft, draft_from_description, draft_from_model_reply, model_prompt};
use aai_security::Actor;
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
        let (system, user) = model_prompt(description).map_err(jobs_err)?;
        let request = ChatRequest {
            model: model.model_id.clone(),
            system: Some(system),
            messages: vec![Message::user(user)],
            max_tokens: Some(MAX_OUTPUT),
            ..Default::default()
        };
        // An account signed in to with a plan is not offered for drafts.
        let reply = self
            .ask_once(company, model, &request, "job_draft", false)
            .await?;
        Ok(reply.map(|r| r.text()))
    }
}
