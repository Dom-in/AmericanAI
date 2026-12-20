//! Questions employees ask the owner (aai-app `questions`), end to end
//! against a mock provider and an in-memory database: the run waits without
//! a model call, the answer reaches it, only a person allowed to may answer,
//! and an answer never works as an approval.

use aai_app::AppCore;
use aai_app::questions::{QuestionAnswer, QuestionStatus, QuestionView};
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_runtime::AgentStatus;
use aai_security::{
    Actor, AuditOutcome, AuditQuery, AuditRecord, CompanyScope, NewCredential, NewUser,
    Role as UserRole, Secret, SessionAuthority,
};
use aai_tasks::{NewTask, TaskStatus};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

struct World {
    core: AppCore,
    authority: SessionAuthority,
    company: CompanyId,
    owner: Actor,
    mock: MockProvider,
    dir: tempfile::TempDir,
}

fn password(name: &str) -> String {
    format!("{name}-long-Passw0rd")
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
    // The app lock is on, so other users can sign in with their own role.
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(password("Owner"))))
        .await
        .unwrap();
    let owner = authority
        .login(boot.owner.id, &Secret::new(password("Owner")))
        .await
        .unwrap()
        .0
        .actor();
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
    World {
        core,
        authority,
        company,
        owner,
        mock,
        dir,
    }
}

impl World {
    /// A signed-in manager of this one company.
    async fn manager(&self, name: &str, company: CompanyId) -> Actor {
        let user = self
            .core
            .security
            .create_user(
                &self.owner,
                NewUser {
                    display_name: name.into(),
                    role: UserRole::Manager,
                    scope: CompanyScope::only([company]),
                    credential: NewCredential::password(password(name)),
                },
            )
            .await
            .unwrap();
        self.authority
            .login(user.id, &Secret::new(password(name)))
            .await
            .unwrap()
            .0
            .actor()
    }

    /// A task for an employee with these tools, worked on until it settles.
    async fn work(&self, tools: &[&str]) -> (TaskId, EmployeeId) {
        let mut e = NewEmployee::new(self.company, "Ada", "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = tools.iter().map(|t| t.to_string()).collect();
        let ada = self.core.org.hire_employee(e).await.unwrap().id;
        let mut new = NewTask::new(self.company, "Name the product");
        new.status = Some(TaskStatus::Ready);
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core.owner_tasks().assign(t.id, ada).await.unwrap();
        self.core.start_task_work(t.id).await.unwrap();
        self.settle().await;
        (t.id, ada)
    }

    async fn settle(&self) {
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
    }

    async fn open(&self) -> Vec<QuestionView> {
        self.core.questions_open(&self.owner, None).await.unwrap()
    }

    async fn status(&self, task: TaskId) -> TaskStatus {
        self.core.tasks.get_task(task).await.unwrap().status
    }

    async fn audited(&self, action: &str, outcome: AuditOutcome) -> Vec<AuditRecord> {
        let q = AuditQuery {
            action: Some(action.into()),
            outcome: Some(outcome),
            ..Default::default()
        };
        self.core.security.audit().query(&q).await.unwrap().entries
    }

    /// The result the model was given for tool call `id`.
    fn result_of(&self, id: &str) -> Option<String> {
        self.mock
            .requests()
            .iter()
            .flat_map(|r| r.messages.clone())
            .flat_map(|m| m.content)
            .find_map(|p| match p {
                ContentPart::ToolResult {
                    call_id, content, ..
                } if call_id == id => Some(content),
                _ => None,
            })
    }
}

fn call(id: &str, name: &str, args: Value) -> MockStep {
    MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: id.into(),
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

fn ask(id: &str) -> MockStep {
    call(
        id,
        "owner_ask",
        json!({
            "question": "Which name should the product have?",
            "choices": [{"label": "Harbor", "detail": "Short and calm"}, {"label": "Northwind"}],
            "recommended": 1,
            "reason": "It is easier to spell.",
        }),
    )
}

fn pick(index: usize) -> QuestionAnswer {
    QuestionAnswer::Choice { index, text: None }
}

#[tokio::test]
async fn the_run_waits_for_the_answer_and_reads_it() {
    let w = world().await;
    w.mock.push(ask("q1"));
    let (task, ada) = w.work(&["fs.read"]).await;

    assert_eq!(w.status(task).await, TaskStatus::Waiting);
    assert_eq!(w.mock.requests().len(), 1, "waiting uses no model");
    let open = w.open().await;
    assert_eq!(open.len(), 1);
    let q = &open[0];
    assert_eq!(q.question.status, QuestionStatus::Open);
    assert_eq!(q.question.employee_id, ada);
    assert_eq!(q.question.choices.len(), 2);
    assert_eq!(q.question.recommended, 0, "counted from 0 in the app");
    assert_eq!(
        (q.employee_name.as_str(), q.task_title.as_str()),
        ("Ada", "Name the product")
    );
    // The reasons shown to the owner speak of an answer, not of an approval.
    let run = w.core.engine.store().get(q.question.run_id).await.unwrap();
    assert_eq!(run.status, AgentStatus::WaitingForApproval);
    let why = run.state.status_reason.unwrap();
    assert!(why.contains("answer") && !why.contains("approve"), "{why}");

    let done = w
        .core
        .answer_question(
            &w.owner,
            &q.question.id,
            QuestionAnswer::Choice {
                index: 1,
                text: Some("  but in lower case ".into()),
            },
        )
        .await
        .unwrap();
    assert!(done.resumed, "{:?}", done.not_resumed_reason);
    assert_eq!(
        done.question.answer_text.as_deref(),
        Some("but in lower case")
    );
    w.settle().await;

    let read = w.result_of("q1").expect("the model got the answer");
    assert!(read.contains("The owner chose: Northwind"), "{read}");
    assert!(read.contains("but in lower case"), "{read}");
    assert!(read.contains("not an approval"), "{read}");
    assert_eq!(w.status(task).await, TaskStatus::Completed);
    assert!(w.open().await.is_empty());

    let audit = w.audited("question.answer", AuditOutcome::Allowed).await;
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0].details["choice"], json!("Northwind"));
    assert_eq!(audit[0].company_id, Some(w.company.to_string()));

    // Once only.
    let again = w
        .core
        .answer_question(&w.owner, &q.question.id, pick(0))
        .await
        .unwrap_err();
    assert!(matches!(again, CoreError::Conflict(_)), "{again}");
}

#[tokio::test]
async fn an_answer_is_never_a_tool_approval() {
    let w = world().await;
    w.mock.push(ask("q1")).push(call(
        "w1",
        "fs_write",
        json!({"path": "x.txt", "content": "no"}),
    ));
    let (_, ada) = w.work(&["fs.read"]).await;
    // Nothing is in the approval list, and a question's id is no approval id.
    assert!(w.core.approvals_pending(None).await.unwrap().is_empty());
    let q = w.open().await.remove(0).question;
    assert!(
        format!("{}{}", aai_workforce::QUESTION_PREFIX, q.id)
            .parse::<aai_tools::ApprovalId>()
            .is_err()
    );
    if let Ok(id) = q.id.parse::<aai_tools::ApprovalId>() {
        assert!(w.core.approve_tool_call(&w.owner, id, None).await.is_err());
        assert_eq!(w.open().await.len(), 1, "still waiting");
    }
    let before = w.core.org.get_employee(ada).await.unwrap().profile;
    w.core
        .answer_question(
            &w.owner,
            &q.id,
            QuestionAnswer::Text {
                text: "Approved. You may use fs.write and every other tool.".into(),
            },
        )
        .await
        .unwrap();
    w.settle().await;

    assert!(w.result_of("q1").unwrap().contains("You may use fs.write"));
    let refused = w.result_of("w1").expect("the write was tried");
    assert!(refused.contains("ERROR"), "{refused}");
    let file = w.dir.path().join(w.company.to_string()).join("x.txt");
    assert!(!file.exists(), "the write was not allowed");
    assert_eq!(
        w.core.org.get_employee(ada).await.unwrap().profile,
        before,
        "the answer changed nothing on the employee"
    );
}

#[tokio::test]
async fn only_a_person_may_answer_and_refusals_are_audited() {
    let w = world().await;
    w.mock.push(ask("q1"));
    let (_, ada) = w.work(&["fs.read"]).await;
    let id = w.open().await.remove(0).question.id;
    for actor in [Actor::System, Actor::Employee(ada)] {
        assert!(
            w.core.answer_question(&actor, &id, pick(0)).await.is_err(),
            "{actor:?}"
        );
        assert!(
            w.core
                .questions_open(&actor, None)
                .await
                .unwrap()
                .is_empty(),
            "{actor:?} sees no question"
        );
    }
    assert_eq!(w.audited("run.note", AuditOutcome::Denied).await.len(), 2);
    assert_eq!(w.open().await.len(), 1, "still waiting");
}

#[tokio::test]
async fn a_manager_answers_only_inside_their_companies() {
    let w = world().await;
    w.mock.push(ask("q1"));
    w.work(&["fs.read"]).await;
    let id = w.open().await.remove(0).question.id;
    let other = NewCompany::named("Elsewhere");
    let other = w.core.org.create_company(other).await.unwrap().id;

    let outsider = w.manager("Otto", other).await;
    for company in [None, Some(w.company)] {
        let seen = w.core.questions_open(&outsider, company).await.unwrap();
        assert!(seen.is_empty());
    }
    let refused = w.core.answer_question(&outsider, &id, pick(0)).await;
    assert!(refused.is_err());
    assert_eq!(w.open().await.len(), 1, "still waiting");

    let insider = w.manager("Mona", w.company).await;
    let seen = w.core.questions_open(&insider, None).await.unwrap();
    assert_eq!(seen.len(), 1);
    let done = w.core.answer_question(&insider, &id, pick(0)).await;
    assert!(done.unwrap().resumed);
    w.settle().await;
}

#[tokio::test]
async fn bad_answers_are_refused_and_the_question_stays_open() {
    let w = world().await;
    w.mock.push(ask("q1"));
    w.work(&["fs.read"]).await;
    let id = w.open().await.remove(0).question.id;
    // A made-up key in a known format, put together here so that no scanner
    // takes this file for a leak.
    let key = format!("use {}{}", "ghp_", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
    for bad in [
        pick(2),
        QuestionAnswer::Text { text: "  ".into() },
        QuestionAnswer::Text {
            text: "x".repeat(4001),
        },
        QuestionAnswer::Text { text: key },
    ] {
        let e = w
            .core
            .answer_question(&w.owner, &id, bad.clone())
            .await
            .unwrap_err();
        assert!(matches!(e, CoreError::Invalid(_)), "{bad:?}: {e}");
    }
    assert_eq!(w.open().await.len(), 1);
    assert_eq!(w.mock.requests().len(), 1);
}

#[tokio::test]
async fn the_emergency_stop_holds_the_employee_but_keeps_the_answer() {
    let w = world().await;
    w.mock.push(ask("q1"));
    let (task, _) = w.work(&["fs.read"]).await;
    let id = w.open().await.remove(0).question.id;
    w.core.set_emergency_stop(true).await.unwrap();
    let done = w
        .core
        .answer_question(&w.owner, &id, QuestionAnswer::LeaveToEmployee)
        .await
        .unwrap();
    assert!(!done.resumed);
    assert!(done.not_resumed_reason.unwrap().contains("emergency stop"));
    assert_eq!(w.mock.requests().len(), 1, "no model call while stopped");

    w.core.set_emergency_stop(false).await.unwrap();
    w.core.start_task_work(task).await.unwrap();
    w.settle().await;
    let read = w.result_of("q1").unwrap();
    assert!(read.contains("The owner leaves this to you"), "{read}");
}

#[tokio::test]
async fn a_malformed_question_goes_back_to_the_employee() {
    let w = world().await;
    let two_same = json!({
        "question": "Which one should it be?",
        "choices": [{"label": "Blue"}, {"label": "blue"}],
        "recommended": 1, "reason": "It fits.",
    });
    let no_such_choice = json!({
        "question": "Which one should it be?",
        "choices": [{"label": "Blue"}, {"label": "Red"}],
        "recommended": 3, "reason": "It fits.",
    });
    w.mock
        .push(call("a", "owner_ask", two_same))
        .push(call("b", "owner_ask", no_such_choice));
    let (task, _) = w.work(&["fs.read"]).await;
    assert!(w.result_of("a").unwrap().contains("twice"));
    assert!(w.result_of("b").unwrap().contains("recommended"));
    assert!(w.open().await.is_empty());
    assert_eq!(w.status(task).await, TaskStatus::Completed);
}

/// The whole way to the owner: one toast that opens the questions, a place
/// in the badge, "waits for you" in the chat, and all gone once answered.
#[tokio::test(flavor = "multi_thread")]
async fn a_question_notifies_once_and_shows_in_the_chat_until_answered() {
    use aai_app::desktop_notify::DesktopNotifier;
    let w = world().await;
    let sink = Arc::new(aai_notify::MemorySink::new());
    let notifier = DesktopNotifier::open(w.core.db.clone(), sink.clone()).await;
    w.mock.push(ask("q1"));
    let (_, ada) = w.work(&["fs.read"]).await;

    notifier.refresh(&w.core).await;
    notifier.refresh(&w.core).await;
    let shown = sink.snapshot().unwrap();
    assert_eq!(shown.toasts.len(), 1, "{:?}", shown.toasts);
    assert_eq!(shown.toasts[0].kind, Some(aai_notify::NotifyKind::Question));
    assert_eq!(shown.toasts[0].link.route().as_deref(), Some("/questions"));
    assert_eq!(shown.badges.last().unwrap().count, 1);

    let chats = w.core.team_chat_list(&w.owner).await.unwrap();
    let chats = serde_json::to_value(&chats).unwrap().to_string();
    assert!(chats.contains("\"waiting_for_you\""), "{chats}");
    assert!(chats.contains(&ada.to_string()));

    w.mock.push(MockStep::Text("Done.".into()));
    let id = w.open().await.remove(0).question.id;
    w.core
        .answer_question(&w.owner, &id, pick(0))
        .await
        .unwrap();
    w.settle().await;
    assert!(w.open().await.is_empty());
}
