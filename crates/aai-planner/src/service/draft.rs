//! Producing structured output from the model: the bounded repair loop,
//! plan drafting and the critique pass.

use super::PlannerService;
use crate::context::{PlanContext, critique_context, plan_context};
use crate::critique::{Critique, CritiqueOutcome};
use crate::error::{PlannerError, PlannerResult};
use crate::ids::PlanSessionId;
use crate::output::extract;
use crate::plan::Plan;
use crate::prompts::{
    CRITIQUE_SYSTEM, PLAN_SYSTEM, REPAIR_TEMPLATE, ROSTER_RULE, UNTRUSTED_DATA_RULE,
};
use crate::resolve::resolve_plan;
use crate::schema::{CRITIQUE_TOOL, PLAN_TOOL, attach, critique_schema, plan_schema};
use crate::session::{NewSession, PlanningSession, Producer, Revision, SessionStatus};
use crate::validate::{ValidationIssue, validate_plan};
use crate::view::{CompanySnapshot, PlannerModel};
use aai_gateway::types::{ChatRequest, ContentPart, Message, Role};
use serde_json::{Value, json};

/// An output the checks accepted.
pub(crate) struct Accepted<T> {
    pub value: T,
    pub warnings: Vec<ValidationIssue>,
    pub model: Option<String>,
    pub attempts: u32,
}

pub(crate) enum LoopOutcome<T> {
    Accepted(Accepted<T>),
    /// Every attempt was rejected.
    GaveUp {
        reason: String,
        attempts: u32,
        model: Option<String>,
    },
}

/// One output contract: the tool it is submitted through and its schema.
pub(crate) struct Contract {
    pub tool: &'static str,
    pub description: &'static str,
    pub schema: Value,
}

/// The system prompt: the task's own rules plus the two rules every call shares.
pub(crate) fn system_prompt(task_rules: &str) -> String {
    format!("{task_rules}\n\n{ROSTER_RULE}\n\n{UNTRUSTED_DATA_RULE}")
}

fn numbered(errors: &[String]) -> String {
    errors
        .iter()
        .enumerate()
        .map(|(i, e)| format!("{}. {e}", i + 1))
        .collect::<Vec<_>>()
        .join("\n")
}

impl PlannerService {
    /// Ask the model for one structured output, feeding the exact errors
    /// back until `accept` takes an output or the attempts run out.
    ///
    /// `accept` gets the submitted JSON object and returns the accepted value
    /// with its warnings, or the errors to show the model. A provider failure
    /// ends the loop with [`PlannerError::Model`].
    pub(crate) async fn structured_loop<T, F>(
        &self,
        model: &dyn PlannerModel,
        system: String,
        user: String,
        contract: Contract,
        mut accept: F,
    ) -> PlannerResult<LoopOutcome<T>>
    where
        F: FnMut(Value) -> Result<(T, Vec<ValidationIssue>), Vec<String>>,
    {
        let cfg = self.config();
        let max_attempts = cfg.max_attempts.max(1);
        let mut messages = vec![Message::user(user)];
        let mut last_model: Option<String> = None;
        let mut last_errors: Vec<String> = Vec::new();

        for attempt in 1..=max_attempts {
            let mut request = ChatRequest {
                model: cfg.model.clone().unwrap_or_default(),
                system: Some(system.clone()),
                messages: messages.clone(),
                tools: Vec::new(),
                max_tokens: cfg.max_output_tokens,
                temperature: cfg.temperature,
                json_schema: None,
            };
            attach(
                &mut request,
                cfg.structured_output,
                contract.tool,
                contract.description,
                contract.schema.clone(),
            );

            let response = model
                .complete(request)
                .await
                .map_err(|e| PlannerError::Model(e.to_string()))?;
            if !response.model.is_empty() {
                last_model = Some(response.model.clone());
            }

            let errors = match extract(&response, contract.tool) {
                Ok(value) => match accept(value) {
                    Ok((value, warnings)) => {
                        return Ok(LoopOutcome::Accepted(Accepted {
                            value,
                            warnings,
                            model: last_model,
                            attempts: attempt,
                        }));
                    }
                    Err(errors) => errors,
                },
                Err(e) => vec![e],
            };
            tracing::info!(
                tool = contract.tool,
                attempt,
                errors = errors.len(),
                "planner output rejected"
            );

            // Show the model its own output and exactly what was wrong with it.
            let feedback = REPAIR_TEMPLATE.replace("{errors}", &numbered(&errors));
            let call_ids: Vec<String> = response
                .tool_calls()
                .map(|(id, _, _)| id.to_string())
                .collect();
            if !response.message.content.is_empty() {
                messages.push(response.message.clone());
            }
            if call_ids.is_empty() {
                messages.push(Message::user(feedback));
            } else {
                // Every tool call must be answered; the first carries the errors.
                let content = call_ids
                    .into_iter()
                    .enumerate()
                    .map(|(i, call_id)| ContentPart::ToolResult {
                        call_id,
                        content: if i == 0 {
                            feedback.clone()
                        } else {
                            "Not accepted; see the first result.".to_string()
                        },
                        is_error: true,
                    })
                    .collect();
                messages.push(Message {
                    role: Role::Tool,
                    content,
                });
            }
            last_errors = errors;
        }

        Ok(LoopOutcome::GaveUp {
            reason: format!(
                "the model produced no valid output in {max_attempts} attempt(s); errors of the last attempt: {}",
                last_errors.join("; ")
            ),
            attempts: max_attempts,
            model: last_model,
        })
    }

    /// Start a planning session for an objective and draft its first plan.
    ///
    /// Returns the session in `NeedsAnswers` or `AwaitingApproval`, or in
    /// `Failed` (with `failure_reason`) when the model produced no valid plan
    /// within the configured attempts. A provider or view failure is returned
    /// as an error after the session has been marked `Failed`; either way
    /// [`PlannerService::resume`] tries again.
    pub async fn start_session(&self, new: NewSession) -> PlannerResult<PlanningSession> {
        // Nothing is stored unless planning can actually happen.
        self.model()?;
        self.view()?;
        if new.objective.trim().is_empty() {
            return Err(PlannerError::Invalid("the objective is empty".into()));
        }
        if let Some(problem) = new.requested_by.problem() {
            return Err(PlannerError::Invalid(problem.into()));
        }
        let view = self.view()?;
        if view
            .company_profile(new.company)
            .await
            .map_err(|e| PlannerError::View(e.to_string()))?
            .is_none()
        {
            return Err(PlannerError::NotFound {
                entity: "company",
                id: new.company.to_string(),
            });
        }

        let id = PlanSessionId::new();
        self.store().insert_session(id, &new, self.now()).await?;
        tracing::info!(session = %id, company = %new.company, "planning session started");
        self.run_draft(id).await
    }

    /// Continue a session that was interrupted while `Drafting`, or try a
    /// `Failed` one again with the same input.
    pub async fn resume(&self, id: PlanSessionId) -> PlannerResult<PlanningSession> {
        self.model()?;
        self.view()?;
        let session = self.store().session(id).await?;
        match session.status {
            SessionStatus::Drafting => {}
            SessionStatus::Failed => {
                self.store()
                    .begin_draft(id, None, &session.answers, self.now())
                    .await?;
            }
            other => {
                return Err(PlannerError::InvalidState {
                    action: "resume drafting",
                    subject: format!("planning session {id}"),
                    status: other.to_string(),
                });
            }
        }
        self.run_draft(id).await
    }

    /// Draft the next revision of a session that is `Drafting`, and record
    /// the outcome on the session whatever it is.
    pub(crate) async fn run_draft(&self, id: PlanSessionId) -> PlannerResult<PlanningSession> {
        match self.draft(id).await {
            Ok(session) => Ok(session),
            Err(e) => {
                if let Err(secondary) = self
                    .store()
                    .fail_session(id, &e.to_string(), self.now())
                    .await
                {
                    tracing::error!(session = %id, error = %secondary, "could not record the failed draft");
                }
                Err(e)
            }
        }
    }

    async fn draft(&self, id: PlanSessionId) -> PlannerResult<PlanningSession> {
        let model = self.model()?.clone();
        let session = self.store().session(id).await?;
        let cfg = self.config();
        let company = self.snapshot(session.company, &session.objective).await?;

        let previous = session.latest();
        let pending = session.pending_input.as_ref();
        let critique = match (pending, previous) {
            (Some(p), Some(prev)) if p.address_critique => prev.critique.critique(),
            _ => None,
        };
        let built = plan_context(&PlanContext {
            objective: &session.objective,
            company: &company,
            extra_documents: &session.context,
            previous: previous.map(|r| &r.plan),
            feedback: pending.and_then(|p| p.feedback.as_deref()),
            answers: &session.answers,
            critique,
            limits: &cfg.limits,
            budget_tokens: cfg.context_budget_tokens,
        })?;

        let outcome = self
            .structured_loop(
                model.as_ref(),
                system_prompt(PLAN_SYSTEM),
                built.text,
                Contract {
                    tool: PLAN_TOOL,
                    description: "Submit the complete plan.",
                    schema: plan_schema(),
                },
                |value| {
                    let mut plan: Plan = serde_json::from_value(value)
                        .map_err(|e| vec![format!("the output does not match the schema: {e}")])?;
                    resolve_plan(&mut plan, &session.objective, &company, &session.answers);
                    let report = validate_plan(&plan, &company, &cfg.limits);
                    if report.is_valid() {
                        Ok((plan, report.warnings))
                    } else {
                        Err(report.render_errors())
                    }
                },
            )
            .await?;

        let accepted = match outcome {
            LoopOutcome::Accepted(a) => a,
            LoopOutcome::GaveUp {
                reason, attempts, ..
            } => {
                self.store().fail_session(id, &reason, self.now()).await?;
                tracing::warn!(session = %id, attempts, "planning failed: no valid plan");
                return self.store().session(id).await;
            }
        };

        let critique = if cfg.critique {
            self.critique(model.as_ref(), &accepted.value, &company)
                .await
        } else {
            CritiqueOutcome::NotRequested
        };

        let produced_by = match pending {
            None => Producer::InitialDraft {
                requested_by: session.requested_by.clone(),
            },
            Some(p) => Producer::Revision {
                by: p.by.clone(),
                feedback: p.feedback.clone(),
                answered: p.answers.iter().map(|a| a.question.clone()).collect(),
                addressed_critique: p.address_critique,
            },
        };
        let number = session.revisions.last().map_or(1, |r| r.number + 1);
        let status = if accepted.value.blocking_questions().next().is_some() {
            SessionStatus::NeedsAnswers
        } else {
            SessionStatus::AwaitingApproval
        };
        let revision = Revision {
            number,
            plan: accepted.value,
            critique,
            produced_by,
            model: accepted.model,
            attempts: accepted.attempts,
            warnings: accepted.warnings,
            notes: built.notes,
            created_at: self.now(),
        };
        self.store().add_revision(id, &revision, status).await?;
        tracing::info!(session = %id, revision = number, status = %status, "plan revision accepted");
        self.store().session(id).await
    }

    /// The critique pass. Never fails the plan: an unusable critique is
    /// recorded as such on the revision.
    async fn critique(
        &self,
        model: &dyn PlannerModel,
        plan: &Plan,
        company: &CompanySnapshot,
    ) -> CritiqueOutcome {
        let built = match critique_context(plan, company, self.config().context_budget_tokens) {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!(error = %e, "critique context could not be built");
                return CritiqueOutcome::Unavailable {
                    reason: format!("the plan could not be serialised for review: {e}"),
                };
            }
        };
        let keys: Vec<&str> = plan.tasks.iter().map(|t| t.key.as_str()).collect();
        let outcome = self
            .structured_loop(
                model,
                system_prompt(CRITIQUE_SYSTEM),
                built.text,
                Contract {
                    tool: CRITIQUE_TOOL,
                    description: "Submit the review findings.",
                    schema: critique_schema(),
                },
                |value| {
                    let critique: Critique = serde_json::from_value(value)
                        .map_err(|e| vec![format!("the output does not match the schema: {e}")])?;
                    let problems = critique.problems(&keys);
                    if problems.is_empty() {
                        Ok((critique, Vec::new()))
                    } else {
                        Err(problems)
                    }
                },
            )
            .await;
        match outcome {
            Ok(LoopOutcome::Accepted(a)) => CritiqueOutcome::Completed {
                critique: a.value,
                model: a.model,
            },
            Ok(LoopOutcome::GaveUp { reason, .. }) => {
                tracing::warn!(%reason, "critique pass produced nothing usable");
                CritiqueOutcome::Unavailable { reason }
            }
            Err(e) => {
                tracing::warn!(error = %e, "critique pass failed");
                CritiqueOutcome::Unavailable {
                    reason: e.to_string(),
                }
            }
        }
    }
}

/// Payload shared by the planner's events.
pub(crate) fn event_payload(source: &str, extra: Value) -> Value {
    let mut payload = json!({"source": "planner", "action": source});
    if let (Some(target), Some(extra)) = (payload.as_object_mut(), extra.as_object()) {
        for (k, v) in extra {
            target.insert(k.clone(), v.clone());
        }
    }
    payload
}
