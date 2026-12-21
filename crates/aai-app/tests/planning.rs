//! CEO planning end to end over a scripted Mock account: the owner states an
//! objective, the CEO drafts through the router, the owner asks for a change,
//! approves, and the project, milestones and tasks are created. Also: only a
//! signed-in human decides, every step is audited, and the emergency stop
//! keeps the CEO from calling a model.

use aai_app::AppCore;
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind, Skill};
use aai_planner::{Answer, SessionStatus};
use aai_tasks::{ProjectStatus, TaskStatus};
use serde_json::{Value, json};
use std::sync::Arc;

struct World {
    core: AppCore,
    mock: MockProvider,
    company: CompanyId,
    ceo: EmployeeId,
    writer: EmployeeId,
    owner: aai_security::Actor,
    _dir: tempfile::TempDir,
}

async fn world() -> World {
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

    let company = core
        .org
        .create_company(NewCompany::named("Docs Co"))
        .await
        .unwrap()
        .id;
    let ceo = core
        .org
        .hire_employee(NewEmployee::new(
            company,
            "Cora",
            "Chief Executive",
            RoleKind::Ceo,
        ))
        .await
        .unwrap()
        .id;
    let mut w = NewEmployee::new(company, "Wren", "Technical Writer", RoleKind::Specialist);
    w.profile.skills = vec![Skill {
        name: "technical writing".into(),
        level: 4,
    }];
    let writer = core.org.hire_employee(w).await.unwrap().id;

    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    World {
        core,
        mock,
        company,
        ceo,
        writer,
        owner,
        _dir: dir,
    }
}

fn tool_call(tool: &str, arguments: Value) -> MockStep {
    MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: "call-1".into(),
                name: tool.into(),
                arguments,
            }],
        },
        stop_reason: StopReason::ToolUse,
        usage: Usage {
            input_tokens: Some(10),
            output_tokens: Some(10),
            ..Default::default()
        },
    })
}

fn plan(writer: EmployeeId, question: bool) -> Value {
    let task = |key: &str, title: &str, deps: &[&str]| {
        json!({
            "key": key, "title": title,
            "description": format!("{title} for the command-line tool."),
            "kind": "documentation",
            "acceptance_criteria": [format!("The file docs/{key}.md exists and covers each command flag")],
            "required_skills": ["technical writing"], "required_tools": [],
            "priority": "normal", "estimate": null, "depends_on": deps, "milestone": "docs",
            "suggested_owner": {"employee_id": writer, "role": null, "skills": [], "reason": "Writes our docs"},
            "needs_human_approval": false, "approval_reason": null
        })
    };
    let questions = if question {
        json!([{"key": "audience", "question": "Who reads the guide?", "blocks": ["guide"]}])
    } else {
        json!([])
    };
    json!({
        "project_name": "CLI documentation",
        "summary": "Write a reference and a getting-started guide for the command-line tool.",
        "assumptions": [], "open_questions": questions, "risks": [],
        "milestones": [{"key": "docs", "title": "Docs published", "description": "Both documents written", "exit_criteria": ["Both files exist in docs/ and are linked from README.md"]}],
        "tasks": [task("reference", "Write the command reference", &[]), task("guide", "Write the getting-started guide", &["reference"])],
        "staffing_gaps": []
    })
}

fn critique() -> MockStep {
    tool_call(
        "submit_critique",
        json!({"findings": [], "verdict": "accept"}),
    )
}

#[tokio::test]
async fn the_ceo_drafts_the_owner_revises_and_approving_creates_the_work() {
    let w = world().await;
    w.mock.push(tool_call("submit_plan", plan(w.writer, true)));
    w.mock.push(critique());

    let session = w
        .core
        .plan_start(&w.owner, w.company, "Document the command-line tool")
        .await
        .unwrap();
    assert_eq!(
        session.status,
        SessionStatus::NeedsAnswers,
        "{:?}",
        session.failure_reason
    );
    assert_eq!(session.revisions.len(), 1);
    // The CEO's call went through the router, attributed to the CEO.
    let first = &w.mock.requests()[0];
    assert!(
        first.tools.iter().any(|t| t.name == "submit_plan"),
        "the plan contract is offered as a tool"
    );
    let by_employee = w
        .core
        .gateway
        .usage()
        .breakdown(
            chrono::DateTime::<chrono::Utc>::MIN_UTC,
            UsageGroup::Employee,
        )
        .await
        .unwrap();
    assert!(
        by_employee.iter().any(|b| b.key == w.ceo.to_string()),
        "usage is attributed to the CEO: {by_employee:?}"
    );
    assert!(
        w.core
            .planning_sessions(w.company)
            .await
            .unwrap()
            .iter()
            .any(|s| s.id == session.id)
    );

    // Nothing exists before approval.
    assert!(
        w.core
            .projects_overview(w.company)
            .await
            .unwrap()
            .is_empty()
    );
    let early = w.core.plan_approve(&w.owner, session.id).await;
    assert!(
        early.is_err(),
        "a plan with an unanswered blocking question cannot be approved"
    );

    // The owner answers and asks for a change; the CEO redrafts.
    w.mock.push(tool_call("submit_plan", plan(w.writer, false)));
    w.mock.push(critique());
    let revised = w
        .core
        .plan_revise(
            &w.owner,
            session.id,
            Some("Keep it short".into()),
            vec![Answer {
                question: "audience".into(),
                answer: "New users".into(),
            }],
        )
        .await
        .unwrap();
    assert_eq!(
        revised.status,
        SessionStatus::AwaitingApproval,
        "{:?}",
        revised.failure_reason
    );
    assert_eq!(revised.revisions.len(), 2);
    // The redraft request (before its critique) carries the owner's feedback and answer.
    let requests = w.mock.requests();
    let redraft = &requests[requests.len() - 2];
    let sent: String = redraft.messages.iter().map(Message::text).collect();
    assert!(
        sent.contains("Keep it short") && sent.contains("New users"),
        "the owner's input reaches the CEO"
    );

    // Under the emergency stop approving is refused and nothing is applied.
    w.core.set_emergency_stop(true).await.unwrap();
    let stopped = w.core.plan_approve(&w.owner, session.id).await;
    assert!(
        matches!(&stopped, Err(e) if e.is_refused_for(aai_core::RefusalCode::EmergencyStop)),
        "{stopped:?}"
    );
    w.core.set_emergency_stop(false).await.unwrap();
    assert!(
        w.core
            .projects_overview(w.company)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        w.core.planning_session(session.id).await.unwrap().status,
        SessionStatus::AwaitingApproval
    );

    let approved = w.core.plan_approve(&w.owner, session.id).await.unwrap();
    assert_eq!(approved.session.status, SessionStatus::Applied);
    assert_eq!(approved.report.tasks.len(), 2);
    assert_eq!(approved.report.milestones.len(), 1);

    let projects = w.core.projects_overview(w.company).await.unwrap();
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].project.name, "CLI documentation");
    assert_eq!(
        projects[0].project.status,
        ProjectStatus::Active,
        "released when everything exists"
    );
    let view = w.core.project_view(projects[0].project.id).await.unwrap();
    assert_eq!(view.tasks.len(), 2);
    assert_eq!(view.dashboard.milestones.len(), 1);
    let reference = view
        .tasks
        .iter()
        .find(|t| t.title == "Write the command reference")
        .unwrap();
    let guide = view
        .tasks
        .iter()
        .find(|t| t.title == "Write the getting-started guide")
        .unwrap();
    assert_eq!(reference.assignee, Some(w.writer));
    assert!(
        matches!(reference.status, TaskStatus::Ready | TaskStatus::Assigned),
        "no dependencies: startable, {:?}",
        reference.status
    );
    assert_eq!(guide.status, TaskStatus::Planned, "waits for the reference");
    assert!(
        reference
            .spec
            .attachments
            .iter()
            .any(|a| a.location.starts_with("planner://session/")),
        "the task says where it came from"
    );

    // Approving again creates nothing twice.
    let again = w.core.plan_approve(&w.owner, session.id).await;
    assert!(again.is_err() || again.as_ref().is_ok_and(|a| a.report.already_applied));
    assert_eq!(
        w.core
            .project_view(projects[0].project.id)
            .await
            .unwrap()
            .tasks
            .len(),
        2
    );

    // Every step is on record as the signed-in owner, and the trail is intact.
    let q = aai_security::AuditQuery {
        action: Some("task.create".into()),
        outcome: Some(aai_security::AuditOutcome::Allowed),
        ..Default::default()
    };
    let steps: Vec<String> = w
        .core
        .security
        .audit()
        .query(&q)
        .await
        .unwrap()
        .entries
        .iter()
        .map(|e| e.details["planning"].as_str().unwrap_or("").to_string())
        .collect();
    for step in ["start", "revise", "approve"] {
        assert!(
            steps.iter().any(|s| s == step),
            "{step} missing from {steps:?}"
        );
    }
    assert!(w.core.security.audit().verify_chain().await.unwrap().ok);
}

#[tokio::test]
async fn only_a_signed_in_human_plans_and_the_emergency_stop_holds_the_ceo() {
    let w = world().await;
    for actor in [
        aai_security::Actor::Employee(w.ceo),
        aai_security::Actor::System,
    ] {
        let r = w
            .core
            .plan_start(&actor, w.company, "Document the tool")
            .await;
        assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
    }
    assert!(
        w.mock.requests().is_empty(),
        "a refused request never reaches a model"
    );
    assert!(
        w.core
            .planning_sessions(w.company)
            .await
            .unwrap()
            .is_empty()
    );

    assert!(matches!(
        w.core.plan_start(&w.owner, w.company, "   ").await,
        Err(CoreError::Invalid(_))
    ));

    w.core.set_emergency_stop(true).await.unwrap();
    let stopped = w
        .core
        .plan_start(&w.owner, w.company, "Document the tool")
        .await;
    assert!(
        matches!(&stopped, Err(e) if e.is_refused_for(aai_core::RefusalCode::EmergencyStop)),
        "{stopped:?}"
    );
    assert!(w.mock.requests().is_empty());
    w.core.set_emergency_stop(false).await.unwrap();

    // A company without a CEO cannot plan; nothing is stored.
    let other = w
        .core
        .org
        .create_company(NewCompany::named("Headless"))
        .await
        .unwrap()
        .id;
    let headless = w.core.plan_start(&w.owner, other, "Anything").await;
    assert!(
        matches!(&headless, Err(e) if e.is_refused_for(aai_core::RefusalCode::NoBoss)),
        "{headless:?}"
    );

    // A rejected plan creates nothing.
    w.mock.push(tool_call("submit_plan", plan(w.writer, false)));
    w.mock.push(critique());
    let session = w
        .core
        .plan_start(&w.owner, w.company, "Document the tool")
        .await
        .unwrap();
    assert_eq!(
        session.status,
        SessionStatus::AwaitingApproval,
        "{:?}",
        session.failure_reason
    );
    assert!(matches!(
        w.core.plan_reject(&w.owner, session.id, " ").await,
        Err(CoreError::Invalid(_))
    ));
    let rejected = w
        .core
        .plan_reject(&w.owner, session.id, "Not now")
        .await
        .unwrap();
    assert_eq!(rejected.status, SessionStatus::Rejected);
    assert!(
        w.core
            .projects_overview(w.company)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(w.core.plan_approve(&w.owner, session.id).await.is_err());
}

#[tokio::test]
async fn a_model_that_never_produces_a_valid_plan_leaves_a_failed_session_that_can_be_retried() {
    let w = world().await;
    // The mock's echo is not a plan: every attempt is rejected.
    let session = w
        .core
        .plan_start(&w.owner, w.company, "Document the tool")
        .await
        .unwrap();
    assert_eq!(session.status, SessionStatus::Failed);
    assert!(
        session
            .failure_reason
            .as_deref()
            .is_some_and(|r| !r.is_empty())
    );
    assert!(
        w.core
            .projects_overview(w.company)
            .await
            .unwrap()
            .is_empty()
    );

    w.mock.push(tool_call("submit_plan", plan(w.writer, false)));
    w.mock.push(critique());
    let retried = w.core.plan_retry(&w.owner, session.id).await.unwrap();
    assert_eq!(
        retried.status,
        SessionStatus::AwaitingApproval,
        "{:?}",
        retried.failure_reason
    );
}

/// A model that never answers.
struct Silent(Arc<std::sync::atomic::AtomicUsize>);

#[async_trait::async_trait]
impl ModelProvider for Silent {
    async fn list_models(&self) -> ProviderResult<Vec<ModelInfo>> {
        MockProvider::new(&["m"]).list_models().await
    }
    async fn chat(&self, _: &ChatRequest) -> ProviderResult<ChatResponse> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        std::future::pending().await
    }
    async fn chat_stream(&self, _: &ChatRequest) -> ProviderResult<EventStream> {
        std::future::pending().await
    }
}

#[tokio::test]
async fn the_emergency_stop_ends_the_request_of_a_plan_being_drafted() {
    let w = world().await;
    let account = w.core.gateway.accounts().await.unwrap().remove(0).id;
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    w.core
        .gateway
        .install_provider(account, Arc::new(Silent(calls.clone())));

    let limit = std::time::Duration::from_secs(30);
    let asked = async {
        while calls.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        w.core.set_emergency_stop(true).await.unwrap();
    };
    let (drafted, ()) = tokio::time::timeout(limit, async {
        tokio::join!(
            w.core.plan_start(&w.owner, w.company, "Document the tool"),
            asked
        )
    })
    .await
    .expect("the stop must end the request");
    let said = drafted.unwrap_err().to_string();
    assert!(said.contains("everything was stopped"), "{said}");
    let mut kept = w.core.planning_sessions(w.company).await.unwrap();
    assert_eq!(kept.len(), 1);
    let session = kept.remove(0);
    assert_eq!(session.status, SessionStatus::Failed);
    let reason = session.failure_reason.clone().unwrap_or_default();
    assert!(reason.contains("everything was stopped"), "{reason}");
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "a stopped request is not tried again"
    );

    // Nothing is lost: after the stop the same plan can be drafted again.
    w.core.set_emergency_stop(false).await.unwrap();
    w.core
        .gateway
        .install_provider(account, Arc::new(w.mock.clone()));
    w.mock.push(tool_call("submit_plan", plan(w.writer, false)));
    w.mock.push(critique());
    let again = w.core.plan_retry(&w.owner, session.id).await.unwrap();
    assert_eq!(
        again.status,
        SessionStatus::AwaitingApproval,
        "{:?}",
        again.failure_reason
    );
}
