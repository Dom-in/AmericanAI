//! A real company from a template: the scheduler picks an employee for a
//! task by skill, and that employee works it on a routed model.

use aai_core::EventBus;
use aai_gateway::*;
use aai_org::{EmploymentStatus, OrgService, RoleKind, TemplateOptions, templates};
use aai_router::Router;
use aai_runtime::{Engine, EngineConfig, NoTools, Run};
use aai_storage::Db;
use aai_tasks::{NewTask, TaskService, TaskStatus};
use aai_workforce::*;
use std::sync::Arc;

#[tokio::test]
async fn scheduler_picks_a_skilled_employee_who_then_does_the_task() {
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(4096);
    let gw = Gateway::new(&db, Arc::new(MemorySecretStore::default()), bus.clone());
    let router = Router::new(&db, gw.clone(), bus.clone());
    let engine = Engine::new(
        &db,
        bus.clone(),
        Arc::new(RoutedModels::new(&db, router)),
        Arc::new(NoTools),
        Arc::new(|_: &Run| None::<String>),
        EngineConfig::default(),
    );
    let tasks = TaskService::new(db.clone(), bus.clone());
    let org = OrgService::new(db.clone(), bus.clone());
    let staff = OrgStaff::new(org.clone());
    let dispatcher = Dispatcher::new(tasks.clone(), engine, Arc::new(staff.clone()));

    let mock = MockProvider::new(&["m"]);
    let acc = gw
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
    gw.install_provider(acc.id, Arc::new(mock.clone()));
    gw.discover_models(acc.id).await.unwrap();
    mock.push(MockStep::Text("Done.".into()));

    let studio = org
        .create_company_from_template(templates::SOFTWARE_STUDIO, TemplateOptions::default())
        .await
        .unwrap();
    let company = studio.company.id;
    // Pick a skill that a specialist in this company really has.
    let specialist = studio
        .employees
        .iter()
        .find(|e| e.role_kind == RoleKind::Specialist && !e.profile.skills.is_empty())
        .unwrap();
    let skill = specialist.profile.skills[0].name.clone();

    let mut new = NewTask::new(company, "Do the skilled thing");
    new.status = Some(TaskStatus::Ready);
    new.spec.required_skills = vec![skill.clone()];
    let task = tasks.create_task(new).await.unwrap();

    let proposals = tasks.next_assignments(company, &staff, 5).await.unwrap();
    let pick = proposals
        .iter()
        .find(|p| p.task == task.id)
        .expect("a proposal for the task");
    assert_eq!(pick.skill_coverage, 1.0);
    let chosen = org.get_employee(pick.employee).await.unwrap();
    assert!(
        chosen
            .profile
            .skills
            .iter()
            .any(|s| s.name.eq_ignore_ascii_case(&skill))
    );

    tasks.assign(task.id, pick.employee).await.unwrap();
    let out = dispatcher.work_on(task.id).await.unwrap();
    assert_eq!(out.task.status, TaskStatus::Completed);

    // The model was addressed as that employee, with their stored role.
    let sys = mock.requests()[0].system.clone().unwrap();
    assert!(
        sys.contains(&chosen.name) && sys.contains(&chosen.title),
        "{sys}"
    );
    assert!(sys.contains(&skill));

    // A suspended employee is never proposed for new work.
    org.change_status(pick.employee, EmploymentStatus::Suspended)
        .await
        .unwrap();
    let mut again = NewTask::new(company, "Another");
    again.status = Some(TaskStatus::Ready);
    again.spec.required_skills = vec![skill];
    let again = tasks.create_task(again).await.unwrap();
    let proposals = tasks.next_assignments(company, &staff, 50).await.unwrap();
    assert!(proposals.iter().all(|p| p.employee != pick.employee));
    let _ = again;
}

#[test]
fn an_employees_stored_model_policy_reaches_the_router() {
    let p = aai_org::ModelPolicy {
        preferred_tier: 5,
        allow_local_only: true,
        preferred_models: vec!["qwen3".into()],
        ..Default::default()
    };
    let m = aai_workforce::model_policy(&p);
    assert_eq!(m.complexity, Some(aai_router::Complexity::Frontier));
    assert!(m.preferences.local_only);
    assert_eq!(m.preferences.preferred_models, vec!["qwen3".to_string()]);
    // git and web.search are backed by the toolkit; browser and deploy have no tool yet.
    assert_eq!(
        aai_workforce::unbacked_tools(&[
            "git".into(),
            "fs.read".into(),
            "browser".into(),
            "web.search".into(),
            "deploy".into()
        ]),
        vec!["browser".to_string(), "deploy".to_string()]
    );
}
