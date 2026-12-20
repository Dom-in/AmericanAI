//! The review inbox (aai-app `review_inbox`, FG-06), end to end against a
//! mock provider and an in-memory database: ranking with reasons, seen
//! tracking, stale approvals, and decisions that still go through the usual
//! approval and review paths.

use aai_app::review_inbox::{InboxKind, SeenState};
use aai_app::{AppCore, CriterionVerdict};
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_digest::review_risk::RiskFactor;
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_tasks::{NewTask, TaskStatus};
use aai_tools::ApprovalStatus;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

struct World {
    core: AppCore,
    company: CompanyId,
    owner: aai_security::Actor,
    mock: MockProvider,
    dir: tempfile::TempDir,
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _token) = authority.start_unlocked_session().await.unwrap();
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
    std::fs::create_dir_all(dir.path().join(company.to_string())).unwrap();
    World {
        core,
        company,
        owner: session.actor(),
        mock,
        dir,
    }
}

impl World {
    async fn employee(&self) -> EmployeeId {
        let mut e = NewEmployee::new(self.company, "Ada", "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = vec!["fs.read".into(), "fs.write".into()];
        self.core.org.hire_employee(e).await.unwrap().id
    }

    async fn start(&self, title: &str, who: EmployeeId, criteria: &[&str]) -> TaskId {
        let mut new = NewTask::new(self.company, title);
        new.status = Some(TaskStatus::Ready);
        new.spec.acceptance_criteria = criteria.iter().map(|c| c.to_string()).collect();
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core.owner_tasks().assign(t.id, who).await.unwrap();
        self.core.start_task_work(t.id).await.unwrap();
        self.idle().await;
        t.id
    }

    async fn idle(&self) {
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
    }

    fn workspace(&self) -> std::path::PathBuf {
        self.dir.path().join(self.company.to_string())
    }
}

fn tool_call(name: &str, args: serde_json::Value) -> MockStep {
    MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: format!("c-{name}-{}", args["path"].as_str().unwrap_or("")),
                name: name.into(),
                arguments: args,
            }],
        },
        stop_reason: StopReason::ToolUse,
        usage: Usage {
            input_tokens: Some(1),
            output_tokens: Some(1),
            ..Default::default()
        },
    })
}

#[tokio::test]
async fn a_held_delete_is_ranked_with_reasons_and_approved_only_through_the_approval_path() {
    let w = world().await;
    let ada = w.employee().await;
    std::fs::write(w.workspace().join("old.txt"), "stale\n").unwrap();
    w.mock
        .push(tool_call(
            "fs_write",
            json!({"path": "notes.txt", "content": "one\ntwo\n"}),
        ))
        .push(tool_call("fs_delete", json!({"path": "old.txt"})))
        .push(MockStep::Text("Removed it.".into()));
    w.start("Tidy the folder", ada, &[]).await;

    let inbox = w.core.review_inbox(&w.owner, None).await.unwrap();
    assert_eq!(inbox.items.len(), 1, "{inbox:?}");
    let item = &inbox.items[0];
    assert_eq!(item.kind, InboxKind::ToolApproval);
    assert_eq!(item.seen, SeenState::Unseen);
    assert_eq!(inbox.unseen, 1);
    assert!(
        item.risk
            .reasons
            .iter()
            .any(|r| r.factor == RiskFactor::ActionDeletes && r.points == 20),
        "{:?}",
        item.risk
    );
    assert!(
        item.diff
            .files
            .iter()
            .any(|f| f.path.ends_with("notes.txt") && f.lines_changed == Some(2)),
        "the run's earlier write is part of what is approved: {:?}",
        item.diff
    );
    let id = item.approval.as_ref().unwrap().request.id;

    // Seen tracking belongs to the signed-in person.
    let ada_actor = aai_security::Actor::Employee(ada);
    assert!(matches!(
        w.core
            .review_inbox_mark_seen(&ada_actor, &item.key, &item.fingerprint)
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    w.core
        .review_inbox_mark_seen(&w.owner, &item.key, &item.fingerprint)
        .await
        .unwrap();
    let again = w.core.review_inbox(&w.owner, None).await.unwrap();
    assert_eq!(again.items[0].seen, SeenState::Seen);
    assert_eq!(again.items[0].fingerprint, item.fingerprint);

    // A stale fingerprint is refused before anything is decided.
    let stale = w
        .core
        .review_inbox_approve(&w.owner, id, "not-what-you-saw", None)
        .await;
    assert!(matches!(stale, Err(CoreError::Conflict(_))), "{stale:?}");
    // The employee who asked cannot approve its own call through the inbox.
    let own = w
        .core
        .review_inbox_approve(&ada_actor, id, &item.fingerprint, None)
        .await;
    assert!(
        matches!(own, Err(CoreError::PermissionDenied(_))),
        "{own:?}"
    );
    let pending = w.core.tools.approvals().get(id).await.unwrap().unwrap();
    assert_eq!(pending.status, ApprovalStatus::Pending);
    assert!(w.workspace().join("old.txt").exists());

    let outcome = w
        .core
        .review_inbox_approve(&w.owner, id, &item.fingerprint, Some("checked".into()))
        .await
        .unwrap();
    assert_eq!(outcome.request.status, ApprovalStatus::Executed);
    w.idle().await;
    assert!(!w.workspace().join("old.txt").exists());
    assert!(
        w.core
            .review_inbox(&w.owner, None)
            .await
            .unwrap()
            .items
            .is_empty()
    );
}

#[tokio::test]
async fn reviewed_work_goes_stale_when_new_work_changes_its_diff() {
    let w = world().await;
    let ada = w.employee().await;
    w.mock
        .push(tool_call(
            "fs_write",
            json!({"path": "guide.md", "content": "# Guide\n"}),
        ))
        .push(MockStep::Text("Guide written.".into()));
    let task = w.start("Write the guide", ada, &["Has a title"]).await;
    assert_eq!(
        w.core.tasks.get_task(task).await.unwrap().status,
        TaskStatus::Reviewing
    );

    let inbox = w.core.review_inbox(&w.owner, None).await.unwrap();
    assert_eq!(inbox.items.len(), 1);
    let first = inbox.items[0].clone();
    assert_eq!(first.kind, InboxKind::WorkReview);
    assert!(first.report.is_some(), "the run report is part of the item");
    assert!(
        first
            .risk
            .reasons
            .iter()
            .any(|r| r.factor == RiskFactor::NoTests),
        "files changed and no test was recorded: {:?}",
        first.risk
    );
    w.core
        .review_inbox_mark_seen(&w.owner, &first.key, &first.fingerprint)
        .await
        .unwrap();

    // More work lands on the same task: what the owner saw is no longer it.
    w.mock
        .push(tool_call(
            "fs_write",
            json!({"path": "guide.md", "content": "# Guide\n\nTroubleshooting\n"}),
        ))
        .push(MockStep::Text("Added troubleshooting.".into()));
    w.core
        .review_send_back(&w.owner, task, "Add troubleshooting", true)
        .await
        .unwrap();
    w.idle().await;

    let inbox = w.core.review_inbox(&w.owner, None).await.unwrap();
    let now = &inbox.items[0];
    assert_eq!(now.key, first.key);
    assert_ne!(now.fingerprint, first.fingerprint);
    assert_eq!(now.seen, SeenState::ChangedSinceSeen);
    assert_eq!(inbox.changed_since_seen, 1);

    let verified = || {
        vec![CriterionVerdict {
            index: 0,
            note: None,
        }]
    };
    let stale = w
        .core
        .review_inbox_complete(&w.owner, task, &first.fingerprint, verified())
        .await;
    assert!(matches!(stale, Err(CoreError::Conflict(_))), "{stale:?}");
    assert!(matches!(
        w.core
            .review_inbox_mark_seen(&w.owner, &first.key, &first.fingerprint)
            .await,
        Err(CoreError::Conflict(_))
    ));
    assert_eq!(
        w.core.tasks.get_task(task).await.unwrap().status,
        TaskStatus::Reviewing
    );

    let done = w
        .core
        .review_inbox_complete(&w.owner, task, &now.fingerprint, verified())
        .await
        .unwrap();
    assert_eq!(done.status, TaskStatus::Completed);
}

#[tokio::test]
async fn items_are_ordered_by_score_then_by_who_waited_longest() {
    let w = world().await;
    let ada = w.employee().await;
    // A plain hand-in with no file changes, then a held delete: the delete ranks first.
    w.mock.push(MockStep::Text("Read it.".into()));
    w.start("Read the notes", ada, &["Read"]).await;
    std::fs::write(w.workspace().join("old.txt"), "stale\n").unwrap();
    w.mock
        .push(tool_call("fs_delete", json!({"path": "old.txt"})))
        .push(MockStep::Text("Removed it.".into()));
    w.start("Remove the stale file", ada, &[]).await;

    let inbox = w
        .core
        .review_inbox(&w.owner, Some(w.company))
        .await
        .unwrap();
    let kinds: Vec<InboxKind> = inbox.items.iter().map(|i| i.kind).collect();
    assert_eq!(kinds, [InboxKind::ToolApproval, InboxKind::WorkReview]);
    assert!(inbox.items[0].risk.score > inbox.items[1].risk.score);
    assert!(matches!(
        w.core.review_inbox_fingerprint("task:nope").await,
        Err(CoreError::Invalid(_))
    ));
}
