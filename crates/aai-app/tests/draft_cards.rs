//! Draft cards end to end, against a mock provider and an in-memory
//! database: the owner edits a held message, exactly that text is sent, the
//! employee is told, and nobody but a person can do it.

use aai_app::AppCore;
use aai_app::draft_cards::DraftApproval;
use aai_core::id::{CompanyId, TaskId};
use aai_core::{ApprovalPolicy, CoreError};
use aai_gateway::*;
use aai_org::{CompanyPatch, NewCompany, NewEmployee, RoleKind};
use aai_storage::sqlx;
use aai_tasks::{NewTask, TaskStatus};
use aai_tools::{ApprovalId, ApprovalStatus};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);
const DRAFT: &str = "Teh release is redy.";
const FIXED: &str = "The release is ready.";

struct World {
    core: AppCore,
    mock: MockProvider,
    company: CompanyId,
    owner: aai_security::Actor,
    task: TaskId,
    /// The held message to the owner.
    id: ApprovalId,
    _dir: tempfile::TempDir,
}

/// An employee's message to the owner, held by an "always ask" company.
async fn held_message() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let mock = MockProvider::new(&["m"]);
    let acc = core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Main".into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: Some(1),
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    core.gateway
        .install_provider(acc.id, Arc::new(mock.clone()));
    core.gateway.discover_models(acc.id).await.unwrap();
    let mut new = NewCompany::named("Studio");
    new.policy.approval_policy = ApprovalPolicy::AlwaysAsk;
    let company = core.org.create_company(new).await.unwrap().id;
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _token) = authority.start_unlocked_session().await.unwrap();

    let mut e = NewEmployee::new(company, "Ada", "Developer", RoleKind::Specialist);
    e.profile.tool_permissions = vec!["message.send".into()];
    let ada = core.org.hire_employee(e).await.unwrap().id;
    mock.push(MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: "c1".into(),
                name: "message_send".into(),
                arguments: json!({"to": "owner", "body": DRAFT}),
            }],
        },
        stop_reason: StopReason::ToolUse,
        usage: Usage {
            input_tokens: Some(1),
            output_tokens: Some(1),
            ..Default::default()
        },
    }))
    .push(MockStep::Text("Finished.".into()));
    let mut t = NewTask::new(company, "Tell the owner");
    t.status = Some(TaskStatus::Ready);
    let task = core.owner_tasks().create_task(t).await.unwrap().id;
    core.owner_tasks().assign(task, ada).await.unwrap();
    core.start_task_work(task).await.unwrap();
    assert!(core.wait_for_idle(WAIT).await);
    let pending = core.approvals_pending(Some(company)).await.unwrap();
    assert_eq!(pending.len(), 1, "the message is held");
    World {
        id: pending[0].request.id,
        owner: session.actor(),
        core,
        mock,
        company,
        task,
        _dir: dir,
    }
}

impl World {
    async fn approval(&self, name: &str, text: &str) -> DraftApproval {
        DraftApproval {
            digest: self
                .core
                .draft_card(&self.owner, self.id)
                .await
                .unwrap()
                .digest,
            texts: BTreeMap::from([(name.to_string(), text.to_string())]),
            fingerprint: None,
            note: None,
        }
    }

    async fn sent(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT body FROM comms_messages ORDER BY seq")
            .fetch_all(self.core.db.pool())
            .await
            .unwrap()
    }

    async fn assert_untouched(&self) {
        let pending = self.core.approvals_pending(None).await.unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].request.status, ApprovalStatus::Pending);
        assert_eq!(pending[0].request.arguments["body"], DRAFT);
        assert!(self.sent().await.iter().all(|b| b != DRAFT && b != FIXED));
    }
}

#[tokio::test]
async fn the_edited_text_is_sent_once_and_the_employee_is_told() {
    let w = held_message().await;
    let card = w.core.draft_card(&w.owner, w.id).await.unwrap();
    assert_eq!(card.fields.len(), 1, "only the text, not the recipient");
    assert_eq!(
        (&*card.fields[0].name, &*card.fields[0].text),
        ("body", DRAFT)
    );

    let mut approval = w.approval("body", FIXED).await;
    let key = format!("approval:{}", w.id);
    approval.fingerprint = Some(w.core.review_inbox_fingerprint(&key).await.unwrap());
    let outcome = w
        .core
        .approve_with_edits(&w.owner, w.id, approval)
        .await
        .unwrap();
    assert!(
        outcome.result.as_ref().unwrap().is_success(),
        "{:?}",
        outcome.result
    );
    assert_eq!(outcome.request.status, ApprovalStatus::Executed);
    assert_eq!(outcome.request.arguments["body"], FIXED);
    assert!(outcome.resumed, "{:?}", outcome.not_resumed_reason);
    assert!(w.core.wait_for_idle(WAIT).await);
    assert_eq!(
        w.core.tasks.get_task(w.task).await.unwrap().status,
        TaskStatus::Completed
    );

    let sent = w.sent().await;
    assert_eq!(sent.iter().filter(|b| *b == FIXED).count(), 1, "{sent:?}");
    assert!(!sent.iter().any(|b| b == DRAFT), "{sent:?}");

    // The model is told that its wording was changed, and to what.
    let last = w.mock.requests().last().cloned().unwrap();
    let told = last
        .messages
        .iter()
        .flat_map(|m| &m.content)
        .find_map(|p| match p {
            ContentPart::ToolResult { content, .. } => Some(content.clone()),
            _ => None,
        })
        .unwrap();
    assert!(
        told.contains("owner changed the text") && told.contains(FIXED),
        "{told}"
    );

    // Before and after stay on record, and the audit trail is intact.
    let edits = w.core.draft_edits(&w.owner, &[w.id]).await.unwrap();
    assert_eq!(edits.len(), 1);
    let change = &edits[0].changes[0];
    assert_eq!(
        (&*change.name, &*change.before, &*change.after),
        ("body", DRAFT, FIXED)
    );
    assert!(w.core.security.audit().verify_chain().await.unwrap().ok);

    // Decided: nothing left to edit, and no second send.
    let after = w.core.draft_card(&w.owner, w.id).await.unwrap();
    assert!(after.fields.is_empty());
    let again = w.approval("body", "Once more").await;
    assert!(matches!(
        w.core.approve_with_edits(&w.owner, w.id, again).await,
        Err(CoreError::Conflict(_))
    ));
}

#[tokio::test]
async fn an_employee_cannot_edit_or_read_a_draft() {
    let w = held_message().await;
    let requester = w.core.approvals_pending(None).await.unwrap()[0]
        .request
        .employee_id;
    for actor in [
        aai_security::Actor::Employee(requester),
        aai_security::Actor::System,
    ] {
        let approval = w.approval("body", FIXED).await;
        let r = w.core.approve_with_edits(&actor, w.id, approval).await;
        assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
    }
    let r = w
        .core
        .draft_card(&aai_security::Actor::Employee(requester), w.id)
        .await;
    assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
    w.assert_untouched().await;
}

#[tokio::test]
async fn a_refused_edit_leaves_the_request_waiting() {
    let w = held_message().await;
    // Where it goes cannot be edited.
    let to = w.approval("to", "announcements").await;
    let r = w.core.approve_with_edits(&w.owner, w.id, to).await;
    assert!(matches!(r, Err(CoreError::Invalid(_))), "{r:?}");
    // Not what was on screen.
    let mut stale = w.approval("body", FIXED).await;
    stale.digest = "0".repeat(64);
    let r = w.core.approve_with_edits(&w.owner, w.id, stale).await;
    assert!(matches!(r, Err(CoreError::Conflict(_))), "{r:?}");
    let mut stale = w.approval("body", FIXED).await;
    stale.fingerprint = Some("old".into());
    let r = w.core.approve_with_edits(&w.owner, w.id, stale).await;
    assert!(matches!(r, Err(CoreError::Conflict(_))), "{r:?}");
    w.assert_untouched().await;

    // The employee may no longer send messages: checked again after the edit.
    let mut policy = w.core.org.get_company(w.company).await.unwrap().policy;
    policy.allowed_tools.retain(|t| t != "message.send");
    w.core
        .org
        .update_company(
            w.company,
            CompanyPatch {
                policy: Some(policy),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let edit = w.approval("body", FIXED).await;
    let r = w.core.approve_with_edits(&w.owner, w.id, edit).await;
    assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
    w.assert_untouched().await;

    // It can still be denied.
    let denied = w.core.reject_tool_call(&w.owner, w.id, None).await.unwrap();
    assert_eq!(denied.request.status, ApprovalStatus::Rejected);
}

#[tokio::test]
async fn nothing_is_sent_while_everything_is_stopped() {
    let w = held_message().await;
    let approval = w.approval("body", FIXED).await;
    w.core.set_emergency_stop(true).await.unwrap();
    let r = w.core.approve_with_edits(&w.owner, w.id, approval).await;
    assert!(
        matches!(&r, Err(e) if e.is_refused_for(aai_core::RefusalCode::EmergencyStop)),
        "{r:?}"
    );
    w.assert_untouched().await;
}
