//! A company's work started and stopped as a whole, and what was done today.

use aai_app::AppCore;
use aai_core::CoreError;
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_tasks::{NewTask, TaskStatus};
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn stop_holds_a_companys_work_until_start_and_done_today_counts_real_completions() {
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
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _) = authority.start_unlocked_session().await.unwrap();
    let owner = session.actor();

    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let ada = core
        .org
        .hire_employee(NewEmployee::new(
            company,
            "Ada",
            "Developer",
            RoleKind::Specialist,
        ))
        .await
        .unwrap()
        .id;
    let mut new = NewTask::new(company, "Tidy the docs");
    new.status = Some(TaskStatus::Ready);
    let task = core.owner_tasks().create_task(new).await.unwrap().id;
    core.owner_tasks().assign(task, ada).await.unwrap();

    // Only a person stops a company.
    assert!(matches!(
        core.company_work_stop(&aai_security::Actor::System, company)
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    let state = core.company_work_stop(&owner, company).await.unwrap();
    assert!(state.paused);
    assert!(matches!(
        core.start_task_work(task).await,
        Err(e) if e.is_refused_for(aai_core::RefusalCode::CompanyStopped)
    ));

    mock.push(MockStep::Text("Docs tidied.".into()));
    let report = core.company_work_start(&owner, company).await.unwrap();
    assert_eq!(report.started, vec![task], "{:?}", report.not_started);
    assert!(core.wait_for_idle(Duration::from_secs(20)).await);
    assert!(!core.company_work_state(company).await.unwrap().paused);

    let hour_ago = aai_core::now() - chrono::Duration::hours(1);
    let done = core.tasks_completed_since(hour_ago).await.unwrap();
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].id, task);
    assert_eq!(done[0].assignee_name.as_deref(), Some("Ada"));
    // A finished task is no longer read in full, but its runs still name it.
    let runs = core.agent_runs(Some(company), 20).await.unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].task_title.as_deref(), Some("Tidy the docs"));
    let overview = core.company_overview(company).await.unwrap();
    assert_eq!(overview.task_stats.counts.total, 1);
    assert_eq!(core.briefing().await.unwrap().companies[0].open_tasks, 0);
    let later = aai_core::now() + chrono::Duration::hours(1);
    assert!(core.tasks_completed_since(later).await.unwrap().is_empty());
}
