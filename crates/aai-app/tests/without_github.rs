//! A new user with no GitHub and no repository: from the first start an
//! employee answers a message and finishes a task. Only the calls behind the
//! desktop app's own buttons are made, against a mock model.

use aai_app::AppCore;
use aai_app::simple_start::{SimpleStartRequest, StartAi};
use aai_comms::{Page, Participant};
use aai_gateway::{MockProvider, MockStep, NewAccount, ProviderKind};
use aai_tasks::{NewTask, TaskStatus};
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

/// Nothing of GitHub, of any other git service, and no folder of code.
async fn no_code_anywhere(core: &AppCore) {
    assert!(core.git.list_accounts().await.unwrap().is_empty());
    assert!(core.git.list_repositories().await.unwrap().is_empty());
    assert!(core.mcp.list_servers().await.unwrap().is_empty());
}

#[tokio::test]
async fn an_employee_answers_and_finishes_a_task_without_github_or_a_repository() {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    no_code_anywhere(&core).await;

    // Connect an AI, then the guided start, with the first model it offers.
    let mock = MockProvider::new(&["m"]);
    let account = core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Main".into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: None,
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    core.gateway
        .install_provider(account.id, Arc::new(mock.clone()));
    core.gateway.discover_models(account.id).await.unwrap();
    let model = core.simple_start_models(&owner).await.unwrap().remove(0);
    let request = SimpleStartRequest {
        company_id: None,
        company_name: "Bakery".into(),
        employee_name: "Ola".into(),
        employee_title: "Assistant".into(),
        goal: "Answering customers".into(),
        ai: StartAi::Model {
            account_id: model.account_id,
            model_id: model.model_id,
        },
    };
    let made = core.simple_start_begin(&owner, &request).await.unwrap();

    // A message is answered.
    mock.push(MockStep::Text("Good morning! Ready to help.".into()));
    core.team_chat_post(&owner, made.employee_id, "Good morning")
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + WAIT;
    let answer = loop {
        let page = core
            .team_chat_page(&owner, made.employee_id, Page::default())
            .await
            .unwrap();
        if let Some(m) = page
            .messages
            .iter()
            .find(|m| m.author == Participant::Employee(made.employee_id))
        {
            break m.body.clone();
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "no answer: {page:#?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(answer, "Good morning! Ready to help.");
    assert!(core.wait_for_idle(WAIT).await);

    // A task is created, given to the employee, started and finished.
    mock.push(MockStep::Text("We open at 7.".into()));
    let task = core
        .owner_tasks()
        .create_task(NewTask::new(made.company_id, "Write the opening hours"))
        .await
        .unwrap();
    core.assign_and_start(task.id, made.employee_id)
        .await
        .unwrap();
    assert!(core.wait_for_idle(WAIT).await);
    let view = core.task_view_for(&owner, task.id).await.unwrap();
    assert_eq!(view.detail.task.status, TaskStatus::Completed);
    assert_eq!(view.last_error, None);
    assert_eq!(view.detail.task.result.unwrap().summary, "We open at 7.");

    no_code_anywhere(&core).await;
}
