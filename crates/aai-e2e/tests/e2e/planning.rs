//! Scenario 5: CEO planning. Objective -> draft -> approve creates the tasks;
//! objective -> draft -> reject creates nothing.

use crate::support::*;
use aai_core::id::{CompanyId, EmployeeId};
use aai_gateway::{ChatResponse, ContentPart, Message, MockStep, Role, StopReason, Usage};
use aai_org::{NewEmployee, RoleKind, Skill};
use aai_planner::SessionStatus;
use aai_tasks::TaskFilter;
use serde_json::{Value, json};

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

fn plan(writer: EmployeeId) -> Value {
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
    json!({
        "project_name": "CLI documentation",
        "summary": "Write a reference and a getting-started guide for the command-line tool.",
        "assumptions": [], "open_questions": [], "risks": [],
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

async fn staff(w: &World) -> EmployeeId {
    w.core
        .org
        .hire_employee(NewEmployee::new(
            w.company,
            "Cora",
            "Chief Executive",
            RoleKind::Ceo,
        ))
        .await
        .unwrap();
    let mut e = NewEmployee::new(w.company, "Wren", "Technical Writer", RoleKind::Specialist);
    e.profile.skills = vec![Skill {
        name: "technical writing".into(),
        level: 4,
    }];
    w.core.org.hire_employee(e).await.unwrap().id
}

async fn task_count(w: &World, company: CompanyId) -> usize {
    w.core
        .tasks
        .list_tasks(&TaskFilter {
            company: Some(company),
            ..Default::default()
        })
        .await
        .unwrap()
        .len()
}

#[tokio::test]
async fn an_approved_plan_creates_the_tasks() {
    let w = world().await;
    let writer = staff(&w).await;
    assert_eq!(task_count(&w, w.company).await, 0);

    w.mock.push(tool_call("submit_plan", plan(writer)));
    w.mock.push(critique());
    let session = w
        .core
        .plan_start(&w.owner, w.company, "Document the command-line tool")
        .await
        .unwrap();
    assert_eq!(
        session.status,
        SessionStatus::AwaitingApproval,
        "{:?}",
        session.failure_reason
    );
    // A draft is not work: nothing exists before approval.
    assert_eq!(task_count(&w, w.company).await, 0);
    assert!(
        w.core
            .projects_overview(w.company)
            .await
            .unwrap()
            .is_empty()
    );

    let approved = w.core.plan_approve(&w.owner, session.id).await.unwrap();
    assert_eq!(approved.session.status, SessionStatus::Applied);
    assert_eq!(approved.report.tasks.len(), 2);
    assert_eq!(task_count(&w, w.company).await, 2);
    let projects = w.core.projects_overview(w.company).await.unwrap();
    assert_eq!(projects.len(), 1);
    let view = w.core.project_view(projects[0].project.id).await.unwrap();
    let mut titles: Vec<_> = view.tasks.iter().map(|t| t.title.clone()).collect();
    titles.sort();
    assert_eq!(
        titles,
        [
            "Write the command reference",
            "Write the getting-started guide"
        ]
    );
    assert!(
        view.tasks
            .iter()
            .all(|t| t.assignee == Some(writer) && !t.spec.acceptance_criteria.is_empty())
    );
    assert!(w.core.security.audit().verify_chain().await.unwrap().ok);
}

#[tokio::test]
async fn a_rejected_plan_creates_nothing() {
    let w = world().await;
    let writer = staff(&w).await;

    w.mock.push(tool_call("submit_plan", plan(writer)));
    w.mock.push(critique());
    let session = w
        .core
        .plan_start(&w.owner, w.company, "Document the command-line tool")
        .await
        .unwrap();
    assert_eq!(
        session.status,
        SessionStatus::AwaitingApproval,
        "{:?}",
        session.failure_reason
    );

    let rejected = w
        .core
        .plan_reject(&w.owner, session.id, "Not this quarter")
        .await
        .unwrap();
    assert_eq!(rejected.status, SessionStatus::Rejected);
    assert_eq!(task_count(&w, w.company).await, 0);
    assert!(
        w.core
            .projects_overview(w.company)
            .await
            .unwrap()
            .is_empty()
    );
    // A rejected plan cannot be approved afterwards.
    assert!(w.core.plan_approve(&w.owner, session.id).await.is_err());
    assert_eq!(task_count(&w, w.company).await, 0);
    assert!(
        w.core
            .projects_overview(w.company)
            .await
            .unwrap()
            .is_empty()
    );
}
