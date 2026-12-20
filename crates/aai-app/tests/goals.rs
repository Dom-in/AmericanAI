//! Company goals, through the application: who may change them, that links
//! stay inside one company, which goal a task works towards, and that the
//! employee doing the task is told the active goal and nothing more.

use aai_app::AppCore;
use aai_app::goals::{Goal, GoalEdit, GoalStatus, GoalTarget, GoalVia};
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId, ProjectId, TaskId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::{
    Actor, AuditOutcome, AuditQuery, CompanyScope, NewCredential, NewUser, Role as UserRole,
    Secret, SessionAuthority,
};
use aai_tasks::{NewProject, NewTask, TaskStatus};
use aai_workforce::{GOAL_BEGIN, GOAL_END};
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);
const PASSWORD: &str = "a-long-Passw0rd";

struct World {
    core: AppCore,
    authority: SessionAuthority,
    company: CompanyId,
    other: CompanyId,
    owner: Actor,
    mock: MockProvider,
    _dir: tempfile::TempDir,
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let mut companies = Vec::new();
    for name in ["Studio", "Elsewhere"] {
        let c = core.org.create_company(NewCompany::named(name)).await;
        companies.push(c.unwrap().id);
    }
    let authority = core.security.take_session_authority().unwrap();
    let boot = authority
        .bootstrap_owner("Olga", Some(NewCredential::password(PASSWORD)))
        .await
        .unwrap();
    let login = authority
        .login(boot.owner.id, &Secret::new(PASSWORD.to_string()))
        .await
        .unwrap();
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
        company: companies[0],
        other: companies[1],
        owner: login.0.actor(),
        mock,
        _dir: dir,
    }
}

fn edit(title: &str, why: &str, status: GoalStatus) -> GoalEdit {
    GoalEdit {
        title: title.into(),
        why: why.into(),
        status,
    }
}

impl World {
    async fn member(&self) -> Actor {
        let user = self
            .core
            .security
            .create_user(
                &self.owner,
                NewUser {
                    display_name: "Max".into(),
                    role: UserRole::Member,
                    scope: CompanyScope::only([self.company]),
                    credential: NewCredential::password(PASSWORD),
                },
            )
            .await
            .unwrap();
        let login = self
            .authority
            .login(user.id, &Secret::new(PASSWORD.to_string()))
            .await;
        login.unwrap().0.actor()
    }

    async fn goal(&self, company: CompanyId, title: &str) -> Goal {
        self.core
            .company_goal_save(
                &self.owner,
                company,
                None,
                edit(title, "Players asked for it.", GoalStatus::Active),
            )
            .await
            .unwrap()
    }

    async fn project(&self, company: CompanyId) -> ProjectId {
        let new = NewProject::new(company, "Demo");
        self.core
            .owner_tasks()
            .create_project(new)
            .await
            .unwrap()
            .id
    }

    async fn task(
        &self,
        company: CompanyId,
        project: Option<ProjectId>,
        parent: Option<TaskId>,
    ) -> TaskId {
        let mut new = NewTask::new(company, "Write the guide");
        new.status = Some(TaskStatus::Ready);
        new.project = project;
        new.parent = parent;
        self.core.owner_tasks().create_task(new).await.unwrap().id
    }

    async fn link(&self, target: GoalTarget, goal: Option<&Goal>) {
        self.core
            .company_goal_link(&self.owner, self.company, target, goal.map(|g| g.id))
            .await
            .unwrap();
    }

    async fn employee(&self) -> EmployeeId {
        let e = NewEmployee::new(self.company, "Ada", "Developer", RoleKind::Specialist);
        self.core.org.hire_employee(e).await.unwrap().id
    }

    /// Work on `task` and return the instructions the model was given.
    async fn run(&self, task: TaskId, who: EmployeeId) -> String {
        self.core.owner_tasks().assign(task, who).await.unwrap();
        self.mock.push(MockStep::Text("Done.".into()));
        self.core.start_task_work(task).await.unwrap();
        assert!(self.core.wait_for_idle(WAIT).await);
        let requests = self.mock.requests();
        requests.last().unwrap().system.clone().unwrap_or_default()
    }

    async fn audited(&self, outcome: AuditOutcome) -> usize {
        let q = AuditQuery {
            action: Some("company.update".into()),
            outcome: Some(outcome),
            ..Default::default()
        };
        let page = self.core.security.audit().query(&q).await.unwrap();
        page.entries.len()
    }
}

#[tokio::test]
async fn a_task_takes_the_nearest_goal_and_its_employee_is_told_why() {
    let w = world().await;
    let demo = w.goal(w.company, "Ship  the\ndemo").await;
    assert_eq!(demo.title, "Ship the demo");
    let jam = w.goal(w.company, "Win the jam").await;
    let project = w.project(w.company).await;
    let in_project = w.task(w.company, Some(project), None).await;
    let parent = w.task(w.company, Some(project), None).await;
    let child = w.task(w.company, Some(project), Some(parent)).await;
    let loose = w.task(w.company, None, None).await;
    w.link(GoalTarget::Project(project), Some(&demo)).await;
    w.link(GoalTarget::Task(parent), Some(&jam)).await;

    let goals = w.core.company_goals(&w.owner, w.company).await.unwrap();
    let of = |id: TaskId| {
        goals
            .tasks
            .iter()
            .find(|t| t.task_id == id)
            .map(|t| (t.goal_id, t.via))
    };
    assert_eq!(of(in_project), Some((demo.id, GoalVia::Project)));
    assert_eq!(of(parent), Some((jam.id, GoalVia::Task)));
    assert_eq!(of(child), Some((jam.id, GoalVia::Parent)));
    assert_eq!(of(loose), None);
    assert_eq!(goals.projects.len(), 1);

    let ada = w.employee().await;
    let system = w.run(in_project, ada).await;
    let start = system.find(GOAL_BEGIN).expect("the goal is in the prompt");
    let block = &system[start..system.find(GOAL_END).unwrap()];
    assert!(block.contains("Goal: Ship the demo"), "{block}");
    assert!(block.contains("Players asked for it."), "{block}");
    assert!(block.contains("grants no permission"), "{block}");
    assert!(!w.run(loose, ada).await.contains(GOAL_BEGIN));

    // A paused goal keeps its links, but employees no longer hear about it.
    let paused = edit("Win the jam", "", GoalStatus::Paused);
    w.core
        .company_goal_save(&w.owner, w.company, Some(jam.id), paused)
        .await
        .unwrap();
    assert!(!w.run(child, ada).await.contains(GOAL_BEGIN));

    // Without its own link the parent falls back to its project's goal.
    w.link(GoalTarget::Task(parent), None).await;
    let goals = w.core.company_goals(&w.owner, w.company).await.unwrap();
    assert!(goals.tasks.iter().all(|t| t.goal_id == demo.id));
    assert_eq!(goals.tasks.len(), 3);
}

#[tokio::test]
async fn links_never_cross_companies() {
    let w = world().await;
    let ours = w.goal(w.company, "Ours").await;
    let theirs = w.goal(w.other, "Theirs").await;
    let task = w.task(w.company, None, None).await;
    let foreign_task = w.task(w.other, None, None).await;
    let foreign_project = w.project(w.other).await;
    for (company, target, goal) in [
        (w.company, GoalTarget::Task(task), theirs.id),
        (w.company, GoalTarget::Task(foreign_task), ours.id),
        (w.company, GoalTarget::Project(foreign_project), ours.id),
        (w.other, GoalTarget::Task(task), theirs.id),
    ] {
        let refused = w
            .core
            .company_goal_link(&w.owner, company, target, Some(goal))
            .await;
        assert!(
            matches!(refused, Err(CoreError::NotFound { .. })),
            "{target:?}: {refused:?}"
        );
    }
    // Nor can another company's goal be changed through this one.
    let stolen = edit("Mine", "", GoalStatus::Active);
    let refused = w
        .core
        .company_goal_save(&w.owner, w.company, Some(theirs.id), stolen)
        .await;
    assert!(matches!(refused, Err(CoreError::NotFound { .. })));
    for company in [w.company, w.other] {
        let goals = w.core.company_goals(&w.owner, company).await.unwrap();
        assert!(goals.tasks.is_empty() && goals.projects.is_empty());
        assert_eq!(goals.goals.len(), 1);
        assert_ne!(goals.goals[0].title, "Mine");
    }
    // The five refusals were recorded as changes that were not applied.
    assert_eq!(w.audited(AuditOutcome::Failed).await, 5);
}

#[tokio::test]
async fn only_people_who_run_the_company_change_goals_and_bad_input_is_refused() {
    let w = world().await;
    let goal = w.goal(w.company, "Ship").await;
    let task = w.task(w.company, None, None).await;
    let allowed = w.audited(AuditOutcome::Allowed).await;
    let member = w.member().await;
    for actor in [&member, &Actor::System] {
        let save = edit("Other", "", GoalStatus::Active);
        let saved = w
            .core
            .company_goal_save(actor, w.company, Some(goal.id), save)
            .await;
        assert!(saved.is_err(), "{actor:?}");
        let linked = w
            .core
            .company_goal_link(actor, w.company, GoalTarget::Task(task), Some(goal.id))
            .await;
        assert!(linked.is_err(), "{actor:?}");
    }
    assert_eq!(w.audited(AuditOutcome::Allowed).await, allowed);
    // A member reads their own company's goals, not another company's.
    assert!(w.core.company_goals(&member, w.company).await.is_ok());
    assert!(matches!(
        w.core.company_goals(&member, w.other).await,
        Err(CoreError::PermissionDenied(_))
    ));

    for bad in [
        edit("  ", "", GoalStatus::Active),
        edit(&"x".repeat(161), "", GoalStatus::Active),
        edit("Ship", &"x".repeat(1_001), GoalStatus::Active),
    ] {
        let saved = w
            .core
            .company_goal_save(&w.owner, w.company, None, bad)
            .await;
        assert!(matches!(saved, Err(CoreError::Invalid(_))));
    }
    // A closed goal takes no new work.
    let reached = edit("Ship", "", GoalStatus::Reached);
    w.core
        .company_goal_save(&w.owner, w.company, Some(goal.id), reached)
        .await
        .unwrap();
    let linked = w
        .core
        .company_goal_link(&w.owner, w.company, GoalTarget::Task(task), Some(goal.id))
        .await;
    assert!(matches!(linked, Err(CoreError::Invalid(_))));
    let goals = w.core.company_goals(&w.owner, w.company).await.unwrap();
    assert_eq!(goals.goals.len(), 1);
    assert_eq!(goals.goals[0].status, GoalStatus::Reached);
    assert!(goals.tasks.is_empty());
}
