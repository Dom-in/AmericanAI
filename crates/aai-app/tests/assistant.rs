//! The main assistant inside the assembled application, over the scripted
//! Mock account the desktop uses in development: a request becomes a task in
//! the named company, the follower reports its completion in the same
//! conversation, the pause switch turns delegations into proposals, and only
//! a signed-in person, outside an emergency stop, can create work this way.

use aai_app::AppCore;
use aai_assistant::{
    AssistantMessage, DelegationOutcome, LinkKind, MessageKind, ProposalStatus, TurnAction,
};
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_tasks::{CompletionReport, TaskFilter, TaskResult, TaskStatus, Transition};
use std::time::Duration;
use tokio::sync::broadcast;

struct World {
    core: AppCore,
    company: CompanyId,
    ceo: EmployeeId,
    owner: aai_security::Actor,
    _dir: tempfile::TempDir,
}

/// The development mock script format (`AAI_MOCK_SCRIPT`): one tool call per step.
fn script(steps: &str) -> Vec<MockStep> {
    aai_app::mock_script_from_json(steps).unwrap()
}

async fn world(steps: &str) -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let acc = core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Mock".into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: Some(1),
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    core.install_scripted_mock(script(steps)).await;
    core.gateway.discover_models(acc.id).await.unwrap();

    let company = core
        .org
        .create_company(NewCompany::named("Acme Studio"))
        .await
        .unwrap()
        .id;
    let ceo = core
        .org
        .hire_employee(NewEmployee::new(company, "Grace", "CEO", RoleKind::Ceo))
        .await
        .unwrap()
        .id;
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    World {
        core,
        company,
        ceo,
        owner,
        _dir: dir,
    }
}

const DELEGATE: &str = r#"[{"tool": "delegate_task", "arguments": {"company": "acme", "title": "Write the launch post", "description": "Two paragraphs for Friday's launch."}}]"#;

async fn company_tasks(w: &World) -> Vec<aai_tasks::Task> {
    w.core
        .tasks
        .list_tasks(&TaskFilter {
            company: Some(w.company),
            ..TaskFilter::default()
        })
        .await
        .unwrap()
}

async fn finish(w: &World, task: TaskId) {
    w.core
        .tasks
        .transition(task, Transition::to(TaskStatus::InProgress))
        .await
        .unwrap();
    w.core
        .tasks
        .complete(
            task,
            TaskResult {
                summary: "The launch post is written.".into(),
                completion_report: Some(CompletionReport {
                    summary: "The launch post is written.".into(),
                    what_changed: vec!["Added posts/launch.md".into()],
                    how_verified: vec![],
                    follow_ups: vec![],
                }),
                ..TaskResult::default()
            },
        )
        .await
        .unwrap();
}

/// The next report the assistant posts, as the desktop's forwarder sees it.
async fn next_report(rx: &mut broadcast::Receiver<AssistantMessage>) -> AssistantMessage {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match rx.recv().await {
                Ok(m) if m.kind == MessageKind::Report => return m,
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => panic!("assistant closed"),
            }
        }
    })
    .await
    .expect("the follower reports the completion")
}

#[tokio::test]
async fn a_request_becomes_a_task_and_its_completion_is_reported() {
    let w = world(DELEGATE).await;
    let thread = w.core.assistant_thread(None).await.unwrap();
    assert!(thread.messages.is_empty());
    assert!(!thread.paused);

    let out = w
        .core
        .assistant_send(
            &w.owner,
            thread.conversation.id,
            "Get Acme to write the launch post",
        )
        .await
        .unwrap();
    let TurnAction::Delegated { delegation } = out.action else {
        panic!("{:?}", out.action)
    };
    let tasks = company_tasks(&w).await;
    assert_eq!(tasks.len(), 1);
    let task = &tasks[0];
    assert_eq!(task.title, "Write the launch post");
    assert_eq!(task.assignee, Some(w.ceo));
    assert_eq!(out.replies[0].kind, MessageKind::Confirmation);
    assert!(out.replies[0].body.starts_with("Sent to Acme Studio:"));

    let views = w.core.assistant_delegations(true).await.unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].delegation.id, delegation);
    assert_eq!(views[0].company_name, "Acme Studio");
    assert_eq!(views[0].delegation.task_id, Some(task.id));
    // The owner's step is on the audit trail as task creation.
    let audit = w
        .core
        .security
        .query_audit(&w.owner, &aai_security::AuditQuery::default())
        .await
        .unwrap();
    assert!(
        audit
            .entries
            .iter()
            .any(|e| e.action == "task.create" && e.details["assistant"] == "send"),
        "{audit:?}"
    );

    // The follower spawned at assembly notices the completion on its own.
    let mut rx = w.core.assistant.subscribe();
    finish(&w, task.id).await;
    let report = next_report(&mut rx).await;
    assert_eq!(report.delegation_id, Some(delegation));
    assert!(
        report.body.starts_with("Acme Studio finished"),
        "{}",
        report.body
    );
    assert!(report.links.iter().any(|l| l.kind == LinkKind::Task));

    let closed = w.core.assistant_delegations(false).await.unwrap();
    assert_eq!(
        closed[0].delegation.outcome,
        Some(DelegationOutcome::Completed)
    );
    assert!(w.core.assistant_delegations(true).await.unwrap().is_empty());
    let thread = w.core.assistant_thread(None).await.unwrap();
    assert_eq!(
        thread.messages.iter().map(|m| m.kind).collect::<Vec<_>>(),
        [
            MessageKind::Owner,
            MessageKind::Confirmation,
            MessageKind::Report
        ]
    );
    let today = w.core.assistant_today().await.unwrap();
    assert!(
        today
            .done_today
            .iter()
            .any(|i| i.title == "Write the launch post")
    );
}

#[tokio::test]
async fn paused_requests_are_proposed_and_sent_only_when_confirmed() {
    let w = world(DELEGATE).await;
    assert!(w.core.assistant_set_pause(&w.owner, true).await.unwrap());
    let conv = w.core.assistant_thread(None).await.unwrap().conversation;
    let out = w
        .core
        .assistant_send(&w.owner, conv.id, "Get Acme to write the launch post")
        .await
        .unwrap();
    let TurnAction::Proposed { proposal, .. } = out.action else {
        panic!("{:?}", out.action)
    };
    assert!(
        company_tasks(&w).await.is_empty(),
        "nothing sent while paused"
    );
    assert_eq!(w.core.assistant_proposals(true).await.unwrap().len(), 1);

    let replies = w
        .core
        .assistant_confirm_proposal(&w.owner, proposal)
        .await
        .unwrap();
    assert_eq!(replies[0].kind, MessageKind::Confirmation);
    assert_eq!(company_tasks(&w).await.len(), 1);
    assert!(w.core.assistant_proposals(true).await.unwrap().is_empty());
    let all = w.core.assistant_proposals(false).await.unwrap();
    assert_eq!(all[0].status, ProposalStatus::Confirmed);
    assert!(all[0].decided_at.is_some());

    let again = w.core.assistant_confirm_proposal(&w.owner, proposal).await;
    assert!(matches!(again, Err(CoreError::Conflict(_))), "{again:?}");
}

#[tokio::test]
async fn only_a_signed_in_person_outside_an_emergency_stop_can_send() {
    let w = world(DELEGATE).await;
    let conv = w.core.assistant_thread(None).await.unwrap().conversation;

    let system = w
        .core
        .assistant_send(
            &aai_security::Actor::System,
            conv.id,
            "Write the launch post",
        )
        .await;
    assert!(system.is_err(), "{system:?}");
    let paused = w
        .core
        .assistant_set_pause(&aai_security::Actor::System, true)
        .await;
    assert!(paused.is_err());

    w.core.set_emergency_stop(true).await.unwrap();
    let stopped = w
        .core
        .assistant_send(&w.owner, conv.id, "Write the launch post")
        .await;
    assert!(stopped.is_err(), "{stopped:?}");

    assert!(company_tasks(&w).await.is_empty());
    assert!(
        w.core
            .assistant_thread(None)
            .await
            .unwrap()
            .messages
            .is_empty(),
        "refused before anything was stored"
    );
}
