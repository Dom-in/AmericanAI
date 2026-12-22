//! Delegation: turning a decision into a task or a planning session.

use super::Assistant;
use crate::action::{Delegate, clip};
use crate::model::*;
use crate::planning::PlanningDesk;
use crate::routing::{self, RouteInput};
use crate::store::NewMessage;
use aai_core::id::{CompanyId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_org::{Employee, EmploymentStatus};
use aai_tasks::{Actor, NewTask, Origin, TaskCategory, TaskService, TaskStatus};
use std::cmp::Reverse;
use std::sync::Arc;

impl Assistant {
    // --- delegation ----------------------------------------------------

    /// The employee who takes delegated work: the CEO, else the most senior
    /// employee (first hired among equals). Suspended people are skipped.
    pub(crate) async fn lead_of(&self, company: CompanyId) -> CoreResult<Option<Employee>> {
        Ok(self
            .inner
            .org
            .list_employees(company, false)
            .await?
            .into_iter()
            .filter(|e| e.status != EmploymentStatus::Suspended)
            .min_by_key(|e| Reverse(e.role_kind.rank())))
    }

    /// The task engine acting for this conversation: attributed to the
    /// system, with origin `assistant:<conversation>`.
    fn tasks_for(&self, conversation: ConversationId) -> TaskService {
        let origin =
            Origin::new(format!("assistant:{conversation}")).expect("a uuid is a valid origin id");
        self.inner.tasks.acting_with_origin(Actor::System, origin)
    }

    /// Make one delegation and confirm it. A failure to create the record
    /// (company gone, planning unavailable) is reported in the conversation
    /// rather than returned.
    pub(crate) async fn delegate(
        &self,
        conversation: ConversationId,
        request: Option<AssistantMessageId>,
        d: &Delegate,
        route: RouteInput,
    ) -> CoreResult<(Vec<AssistantMessage>, TurnAction)> {
        match self.try_delegate(conversation, request, d, route).await {
            Ok((m, delegation)) => Ok((vec![m], TurnAction::Delegated { delegation })),
            Err(e) => {
                tracing::warn!(error = %e, company = %d.company, "assistant could not delegate");
                let body = match &e {
                    CoreError::NotFound { entity, .. } if *entity == "company" => {
                        format!("I couldn't send that: {} no longer exists.", d.company_name)
                    }
                    other => format!("I couldn't send that to {}: {other}", d.company_name),
                };
                let m = self
                    .post(
                        conversation,
                        NewMessage::assistant(MessageKind::Notice, body),
                    )
                    .await?;
                Ok((vec![m], TurnAction::Failed))
            }
        }
    }

    async fn try_delegate(
        &self,
        conversation: ConversationId,
        request: Option<AssistantMessageId>,
        d: &Delegate,
        route: RouteInput,
    ) -> CoreResult<(AssistantMessage, DelegationId)> {
        let company = self.inner.org.get_company(d.company).await?;
        let id = DelegationId::new();
        let now = self.now();
        let mut delegation = Delegation {
            id,
            conversation_id: conversation,
            request_message_id: request,
            kind: d.kind,
            company_id: company.id,
            title: d.title.clone(),
            detail: d.detail.clone(),
            task_id: None,
            plan_session_id: None,
            last_reported: None,
            outcome: None,
            created_at: now,
            updated_at: now,
            closed_at: None,
        };
        let company_link = Link::new(LinkKind::Company, company.id, company.name.clone());
        match d.kind {
            DelegationKind::Task | DelegationKind::Question => {
                let lead = self.lead_of(company.id).await?;
                let task = self
                    .tasks_for(conversation)
                    .create_task(task_for(d, lead.as_ref()))
                    .await?;
                delegation.task_id = Some(task.id);
                let who = match &lead {
                    Some(e) => format!("{} ({}) has it.", e.name, e.title),
                    None => format!(
                        "Nobody leads {} yet, so it waits on their board as ready work.",
                        company.name
                    ),
                };
                let body = match d.kind {
                    DelegationKind::Question => format!(
                        "Asked {}: \u{201c}{}\u{201d} {who} I'll tell you when the answer comes.",
                        company.name,
                        clip(&d.title, 200)
                    ),
                    _ => format!(
                        "Sent to {}: \u{201c}{}\u{201d}. {who} I'll tell you when it's done.",
                        company.name, d.title
                    ),
                };
                let body = with_reason(body, &route);
                let links = vec![task_link(task.id, &task.title), company_link];
                let route = route.route(
                    conversation,
                    request,
                    company.id,
                    lead.as_ref().map(|e| e.id),
                    now,
                );
                let m = self
                    .inner
                    .store
                    .insert_delegation_routed(
                        &delegation,
                        &route,
                        confirmation(body, links, &delegation),
                    )
                    .await?;
                self.emit(&m);
                Ok((m, id))
            }
            DelegationKind::Planning => {
                let desk = self.inner.planning.clone().ok_or_else(|| {
                    CoreError::Invalid(
                        "planning isn't set up, so I can't start a plan; I can send it as a task instead".into(),
                    )
                })?;
                let body = format!(
                    "Asked {} to plan: \u{201c}{}\u{201d}. Their CEO is drafting a plan; I'll tell you when it's ready for your approval.",
                    company.name,
                    clip(&d.title, 200)
                );
                let body = with_reason(body, &route);
                let route = route.route(conversation, request, company.id, None, now);
                let m = self
                    .inner
                    .store
                    .insert_delegation_routed(
                        &delegation,
                        &route,
                        confirmation(body, vec![company_link], &delegation),
                    )
                    .await?;
                self.emit(&m);
                let this = self.clone();
                let objective = d.title.clone();
                tokio::spawn(async move {
                    this.start_planning(desk, delegation, objective).await;
                });
                Ok((m, id))
            }
        }
    }

    /// Start the planning session behind a delegation (in the background:
    /// drafting a plan takes as long as the model does).
    async fn start_planning(
        &self,
        desk: Arc<dyn PlanningDesk>,
        delegation: Delegation,
        objective: String,
    ) {
        match desk.start(delegation.company_id, &objective).await {
            Ok(session) => {
                if let Err(e) = self
                    .inner
                    .store
                    .set_plan_session(delegation.id, session, self.now())
                    .await
                {
                    tracing::error!(error = %e, "assistant: could not record the planning session");
                    return;
                }
                if let Err(e) = self.follow_delegation(delegation.id).await {
                    tracing::warn!(error = %e, "assistant: follow-up after planning start failed");
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, "assistant: planning did not start");
                if let Err(e) = self.report_planning_not_started(&delegation, &e).await {
                    tracing::error!(error = %e, "assistant: could not report the planning failure");
                }
            }
        }
    }
}

/// The confirmation with the model's reason, when it gave one, so the
/// owner sees why it went there.
fn with_reason(body: String, route: &RouteInput) -> String {
    if route.source == routing::ReasonSource::Model {
        format!("{body}\nWhy there: {}", route.reason)
    } else {
        body
    }
}

fn confirmation(body: String, links: Vec<Link>, d: &Delegation) -> NewMessage {
    NewMessage::assistant(MessageKind::Confirmation, body)
        .links(links)
        .company(d.company_id)
        .delegation(d.id)
}

pub(crate) fn task_link(id: TaskId, title: &str) -> Link {
    Link::new(LinkKind::Task, id, clip(title, 120))
}

/// The task a delegation becomes, for the company's lead.
fn task_for(d: &Delegate, lead: Option<&Employee>) -> NewTask {
    let footer = "Requested by the owner through the main assistant.";
    let mut new = match d.kind {
        DelegationKind::Question => {
            let mut t = NewTask::new(
                d.company,
                format!("Question from the owner: {}", clip(&d.title, 150)),
            );
            t.description = format!(
                "The owner asks:\n\n{}\n\nWrite the answer in the completion report's summary; the assistant passes it on to the owner.\n\n{footer}",
                d.title
            );
            t.category = Some(TaskCategory::Research);
            t.spec.kind = Some("owner_question".into());
            t
        }
        _ => {
            let mut t = NewTask::new(d.company, d.title.clone());
            t.description = if d.detail.is_empty() {
                footer.to_string()
            } else {
                format!("{}\n\n{footer}", d.detail)
            };
            t.spec.acceptance_criteria = d.acceptance_criteria.clone();
            t
        }
    };
    new.status = Some(TaskStatus::Ready);
    new.assignee = lead.map(|e| e.id);
    new
}
