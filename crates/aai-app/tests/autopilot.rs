//! Boss autopilot end to end over a scripted Mock account: the owner gives
//! the CEO one goal, the CEO plans work that needs a skill nobody has,
//! autopilot hires for it, approves the plan and starts what can start.
//! Also: questions wait for the owner, the hiring limit holds, only a
//! signed-in person may start it, and a stopped autopilot starts nothing.

use aai_app::{AppCore, AutopilotLimits, AutopilotState};
use aai_core::id::{CompanyId, EmployeeId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_tasks::TaskStatus;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

struct World {
    core: AppCore,
    mock: MockProvider,
    company: CompanyId,
    ceo: EmployeeId,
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

    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    core.staffing
        .set_tier(
            &owner,
            &aai_staffing::ModelKey::new("mock", "m"),
            aai_staffing::Tier::Strong,
            "test",
        )
        .await
        .unwrap();
    World {
        core,
        mock,
        company,
        ceo,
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

/// Two documentation tasks needing a skill nobody employed has; the guide
/// waits for the reference.
fn plan(question: bool) -> Value {
    let task = |key: &str, title: &str, deps: &[&str]| {
        json!({
            "key": key, "title": title,
            "description": format!("{title} for the command-line tool."),
            "kind": "documentation",
            "acceptance_criteria": [format!("The file docs/{key}.md exists and covers each command flag")],
            "required_skills": ["technical writing"], "required_tools": [],
            "priority": "normal", "estimate": null, "depends_on": deps, "milestone": "docs",
            "suggested_owner": {"employee_id": null, "role": "specialist", "skills": ["technical writing"], "reason": "Needs a writer"},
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
        "assumptions": ["Readers are developers"], "open_questions": questions, "risks": [],
        "milestones": [{"key": "docs", "title": "Docs published", "description": "Both documents written", "exit_criteria": ["Both files exist in docs/"]}],
        "tasks": [task("reference", "Write the command reference", &[]), task("guide", "Write the getting-started guide", &["reference"])],
        "staffing_gaps": [{"skill": "technical writing", "needed_by": ["reference", "guide"], "suggestion": "Hire a technical writer"}]
    })
}

fn critique() -> MockStep {
    tool_call(
        "submit_critique",
        json!({"findings": [], "verdict": "accept"}),
    )
}

#[tokio::test]
async fn one_goal_hires_for_the_gap_approves_and_starts_the_work() {
    let w = world().await;
    w.mock.push(tool_call("submit_plan", plan(false)));
    w.mock.push(critique());
    w.mock
        .push(MockStep::Text("The reference is written.".into()));

    let report = w
        .core
        .autopilot_start(
            &w.owner,
            w.company,
            "Document the command-line tool",
            AutopilotLimits::default(),
        )
        .await
        .unwrap();
    assert_eq!(report.state, AutopilotState::Running, "{report:?}");
    assert!(report.gaps_left.is_empty(), "{:?}", report.gaps_left);

    // A Technical Writer was hired on the rated model, once for the gap.
    assert_eq!(report.hires.len(), 1, "{:?}", report.hires);
    let hire = &report.hires[0];
    assert_eq!(hire.job_title, "Technical Writer");
    assert!(!hire.reused);
    let staff = w.core.org.list_employees(w.company, false).await.unwrap();
    assert_eq!(staff.len(), 2, "the CEO and the new writer");
    assert!(staff.iter().any(|e| e.id == hire.employee_id));

    // The CEO was told to plan for autopilot; the objective is the owner's words.
    let first = &w.mock.requests()[0];
    assert!(
        format!("{first:?}").contains("How to plan for autopilot"),
        "the planning note reaches the CEO"
    );
    assert_eq!(report.session.objective, "Document the command-line tool");

    // Both tasks are the writer's; only the one without dependencies started.
    let project = report.project_id.expect("the plan was applied");
    let tasks = w
        .core
        .tasks
        .list_tasks(&aai_tasks::TaskFilter {
            project: Some(project),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(tasks.len(), 2);
    assert!(tasks.iter().all(|t| t.assignee == Some(hire.employee_id)));
    let reference = tasks
        .iter()
        .find(|t| t.title.contains("reference"))
        .unwrap();
    let guide = tasks.iter().find(|t| t.title.contains("guide")).unwrap();
    assert_eq!(report.started, vec![reference.id]);
    assert!(!report.started.contains(&guide.id));
    assert!(w.core.wait_for_idle(Duration::from_secs(20)).await);

    // The project is listed with its progress, and the start is audited.
    let list = w.core.autopilot_list(w.company).await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].tasks_total, 2);
    assert_eq!(list[0].record.started_tasks, vec![reference.id]);
}

#[tokio::test]
async fn a_blocking_question_waits_for_the_owner_and_nobody_is_hired() {
    let w = world().await;
    w.mock.push(tool_call("submit_plan", plan(true)));
    w.mock.push(critique());

    let report = w
        .core
        .autopilot_start(
            &w.owner,
            w.company,
            "Document the CLI",
            AutopilotLimits::default(),
        )
        .await
        .unwrap();
    assert_eq!(report.state, AutopilotState::NeedsAnswers);
    assert!(report.hires.is_empty());
    assert!(report.project_id.is_none());
    assert_eq!(
        w.core
            .org
            .list_employees(w.company, false)
            .await
            .unwrap()
            .len(),
        1,
        "only the CEO"
    );
}

#[tokio::test]
async fn the_hiring_limit_holds_and_the_boss_takes_the_work() {
    let w = world().await;
    w.mock.push(tool_call("submit_plan", plan(false)));
    w.mock.push(critique());
    w.mock.push(MockStep::Text("Done.".into()));

    let report = w
        .core
        .autopilot_start(
            &w.owner,
            w.company,
            "Document the CLI",
            AutopilotLimits { max_hires: 0 },
        )
        .await
        .unwrap();
    assert!(report.hires.is_empty());
    assert_eq!(report.gaps_left.len(), 1);
    assert!(
        report.gaps_left[0].reason.contains("hiring limit"),
        "{:?}",
        report.gaps_left
    );
    assert_eq!(
        w.core
            .org
            .list_employees(w.company, false)
            .await
            .unwrap()
            .len(),
        1,
        "nobody was hired"
    );
    // The ready task still gets an owner: here only the CEO is left.
    let project = report.project_id.unwrap();
    let tasks = w
        .core
        .tasks
        .list_tasks(&aai_tasks::TaskFilter {
            project: Some(project),
            statuses: vec![
                TaskStatus::Assigned,
                TaskStatus::InProgress,
                TaskStatus::Ready,
            ],
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(tasks.iter().any(|t| t.assignee == Some(w.ceo)), "{tasks:?}");
    assert!(w.core.wait_for_idle(Duration::from_secs(20)).await);
}

#[tokio::test]
async fn only_a_signed_in_person_starts_autopilot_and_stopping_it_starts_nothing() {
    let w = world().await;
    let refused = w
        .core
        .autopilot_start(
            &aai_security::Actor::System,
            w.company,
            "Document the CLI",
            AutopilotLimits::default(),
        )
        .await;
    assert!(refused.is_err(), "the system actor is not a person");
    assert!(w.mock.requests().is_empty(), "no model was asked");

    w.mock.push(tool_call("submit_plan", plan(false)));
    w.mock.push(critique());
    w.mock.push(MockStep::Text("Done.".into()));
    let report = w
        .core
        .autopilot_start(
            &w.owner,
            w.company,
            "Document the CLI",
            AutopilotLimits::default(),
        )
        .await
        .unwrap();
    let project = report.project_id.unwrap();
    assert!(w.core.wait_for_idle(Duration::from_secs(20)).await);

    w.core.autopilot_stop(&w.owner, project).await.unwrap();
    let list = w.core.autopilot_list(w.company).await.unwrap();
    assert_eq!(list[0].record.state, AutopilotState::Stopped);
    let before = w.mock.requests().len();
    // Even when the guide becomes ready, a stopped autopilot leaves it alone.
    w.core.autopilot_tick().await.unwrap();
    assert!(w.core.wait_for_idle(Duration::from_secs(5)).await);
    assert_eq!(w.mock.requests().len(), before, "nothing new was started");
}

#[tokio::test]
async fn when_a_task_is_done_the_next_one_starts_and_the_end_is_announced() {
    let w = world().await;
    w.mock.push(tool_call("submit_plan", plan(false)));
    w.mock.push(critique());
    w.mock
        .push(MockStep::Text("The reference is written.".into()));
    let report = w
        .core
        .autopilot_start(
            &w.owner,
            w.company,
            "Document the CLI",
            AutopilotLimits::default(),
        )
        .await
        .unwrap();
    let project = report.project_id.unwrap();
    assert!(w.core.wait_for_idle(Duration::from_secs(20)).await);
    let tasks = |statuses: Vec<TaskStatus>| {
        let core = w.core.clone();
        async move {
            core.tasks
                .list_tasks(&aai_tasks::TaskFilter {
                    project: Some(project),
                    statuses,
                    ..Default::default()
                })
                .await
                .unwrap()
        }
    };
    let all = tasks(vec![]).await;
    let reference = all
        .iter()
        .find(|t| t.title.contains("reference"))
        .unwrap()
        .id;
    let guide = all.iter().find(|t| t.title.contains("guide")).unwrap().id;

    // The reference is accepted (as a person would after review).
    let owner_tasks = w.core.owner_tasks();
    owner_tasks
        .transition(
            reference,
            aai_tasks::Transition::to(TaskStatus::Completed).with_result(proven()),
        )
        .await
        .unwrap();
    w.mock.push(MockStep::Text("The guide is written.".into()));
    w.core.autopilot_tick().await.unwrap();
    let list = w.core.autopilot_list(w.company).await.unwrap();
    assert!(
        list[0].record.started_tasks.contains(&guide),
        "the guide started once the reference was done: {:?}",
        list[0].record
    );
    assert!(w.core.wait_for_idle(Duration::from_secs(20)).await);

    // Both done: autopilot finishes and says so.
    let mut events = w.core.bus.subscribe();
    owner_tasks
        .transition(
            guide,
            aai_tasks::Transition::to(TaskStatus::Completed).with_result(proven()),
        )
        .await
        .unwrap();
    w.core.autopilot_tick().await.unwrap();
    let list = w.core.autopilot_list(w.company).await.unwrap();
    assert_eq!(list[0].record.state, AutopilotState::Finished);
    assert!(list[0].record.finished_at.is_some());
    let mut announced = false;
    while let Ok(e) = events.try_recv() {
        announced |= e.summary.contains("Autopilot finished");
    }
    assert!(announced, "the finish is announced");
}

/// A result that proves the one acceptance criterion of a planned task.
fn proven() -> aai_tasks::TaskResult {
    aai_tasks::TaskResult {
        summary: "Done".into(),
        evidence: vec![aai_tasks::Evidence {
            criterion_index: Some(0),
            kind: aai_tasks::EvidenceKind::Review,
            description: "Read it".into(),
            passed: true,
            verified_by: None,
            reference: None,
        }],
        ..Default::default()
    }
}

#[tokio::test]
async fn a_reviewed_plan_can_be_handed_to_autopilot_once() {
    let w = world().await;
    w.mock.push(tool_call("submit_plan", plan(false)));
    w.mock.push(critique());
    w.mock.push(MockStep::Text("Done.".into()));
    let session = w
        .core
        .plan_start(&w.owner, w.company, "Document the CLI")
        .await
        .unwrap();
    assert_eq!(session.status, aai_planner::SessionStatus::AwaitingApproval);

    let first = w
        .core
        .autopilot_session(&w.owner, session.id, AutopilotLimits::default())
        .await
        .unwrap();
    assert_eq!(first.state, AutopilotState::Running);
    assert_eq!(first.hires.len(), 1);
    assert!(w.core.wait_for_idle(Duration::from_secs(20)).await);

    // Again on the applied plan: nothing new is hired or created.
    let again = w
        .core
        .autopilot_session(&w.owner, session.id, AutopilotLimits::default())
        .await
        .unwrap();
    assert!(again.hires.is_empty());
    assert_eq!(again.project_id, first.project_id);
    assert_eq!(
        w.core
            .org
            .list_employees(w.company, false)
            .await
            .unwrap()
            .len(),
        2,
        "the CEO and the one writer"
    );
}
