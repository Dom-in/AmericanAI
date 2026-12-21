//! "Done" waits for the merge, end to end: a loopback stand-in for GitHub
//! says what became of the pull request, the owner accepts the work, and the
//! task completes only after the merge. Nothing here contacts GitHub.

use aai_app::{AppCore, CriterionVerdict};
use aai_core::id::{CompanyId, EmployeeId, ProjectId, TaskId};
use aai_gateway::{MockProvider, MockStep, NewAccount, ProviderKind};
use aai_git::pr::{BranchLink, PrMode, Templates, TracePrState};
use aai_git::provider::MergeStrategy;
use aai_git::service::{NewConnectedRepo, NewGitAccount};
use aai_git::{RepoPolicy, RepositoryId};
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::{
    Actor, AuditQuery, CompanyScope, NewCredential, NewUser, Role, Secret, SessionAuthority,
};
use aai_tasks::{NewProject, NewTask, TaskPrState, TaskStatus};
use chrono::Duration;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const CREATED: &str = "2099-01-01T00:00:00Z";

/// The pull request as "GitHub" has it, and how often it was asked.
#[derive(Default)]
struct Hosted {
    pull: Value,
    status: u16,
    requests: usize,
}

fn pull(state: &str, merged: bool) -> Value {
    json!({
        "number": 7, "title": "t", "body": "b", "state": state, "merged": merged,
        "head": {"ref": "ai/ada/fix", "sha": "1111111111111111111111111111111111111111"},
        "base": {"ref": "main"}, "user": {"login": "bot"},
        "html_url": "https://example.test/acme/widgets/pull/7",
        "created_at": CREATED, "updated_at": CREATED,
        "merged_at": if merged { json!(CREATED) } else { Value::Null },
    })
}

async fn github() -> (String, Arc<Mutex<Hosted>>) {
    let hosted = Arc::new(Mutex::new(Hosted {
        pull: pull("open", false),
        status: 200,
        requests: 0,
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let state = hosted.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let state = state.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16 * 1024];
                let mut len = 0;
                while !buf[..len].windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut buf[len..]).await {
                        Ok(n) if n > 0 => len += n,
                        _ => return,
                    }
                }
                let head = String::from_utf8_lossy(&buf[..len]).into_owned();
                let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
                let (status, body) = if path.contains("/pulls") {
                    let mut s = state.lock().unwrap();
                    s.requests += 1;
                    let body = if path.contains("/pulls?") {
                        json!([s.pull])
                    } else {
                        s.pull.clone()
                    };
                    (s.status, body)
                } else if path.starts_with("/repos/") {
                    (
                        200,
                        json!({"id": 1, "name": "widgets", "full_name": "acme/widgets",
                        "owner": {"login": "acme"}, "private": false, "default_branch": "main",
                        "html_url": "https://example.test/acme/widgets",
                        "clone_url": "https://example.test/acme/widgets.git",
                        "description": null, "archived": false, "updated_at": CREATED,
                        "permissions": {"push": true}}),
                    )
                } else {
                    (200, json!({"login": "owner", "id": 1, "name": "Owner"}))
                };
                let body = body.to_string();
                let _ = socket
                    .write_all(
                        format!(
                            "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
            });
        }
    });
    (base, hosted)
}

struct World {
    core: AppCore,
    authority: SessionAuthority,
    owner: Actor,
    company: CompanyId,
    project: ProjectId,
    ada: EmployeeId,
    mock: MockProvider,
    repo: RepositoryId,
    hosted: Arc<Mutex<Hosted>>,
    _dir: tempfile::TempDir,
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
    // A password, so that a second user can be added.
    let password = "Owner-long-Passw0rd".to_string();
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(password.clone())))
        .await
        .unwrap();
    let (session, _) = authority
        .login(boot.owner.id, &Secret::new(password))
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
    std::fs::create_dir_all(dir.path().join(company.to_string())).unwrap();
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
    let project = core
        .owner_tasks()
        .create_project(NewProject::new(company, "Site"))
        .await
        .unwrap()
        .id;
    let (base, hosted) = github().await;
    let account = core
        .git
        .connect_account(NewGitAccount {
            provider: aai_git::ProviderKind::GitHub,
            display_name: "Work".into(),
            base_url: Some(base),
            token: "test-token".into(),
        })
        .await
        .unwrap();
    let repo = core
        .git
        .connect_repository(NewConnectedRepo {
            account_id: Some(account.id),
            company_id: None,
            project_id: Some(project),
            owner: "acme".into(),
            name: "widgets".into(),
            default_branch: None,
            local_path: None,
            pr_mode: PrMode::AutoPr,
            merge_strategy: MergeStrategy::Squash,
            policy: RepoPolicy::default(),
            templates: Templates::default(),
        })
        .await
        .unwrap()
        .id;
    World {
        core,
        authority,
        owner: session.actor(),
        company,
        project,
        ada,
        mock,
        repo,
        hosted,
        _dir: dir,
    }
}

impl World {
    /// Ada works on a task whose branch has a pull request, and hands it in.
    async fn handed_in(&self, criteria: &[&str], state: TracePrState) -> TaskId {
        let tasks = self.core.owner_tasks();
        let mut new = NewTask::new(self.company, "Fix the crash");
        new.project = Some(self.project);
        new.status = Some(TaskStatus::Ready);
        new.spec.acceptance_criteria = criteria.iter().map(|c| c.to_string()).collect();
        let id = tasks.create_task(new).await.unwrap().id;
        tasks.assign(id, self.ada).await.unwrap();
        let trace = self.core.git.trace();
        let link = BranchLink {
            task_id: Some(id),
            employee_id: Some(self.ada),
            ..Default::default()
        };
        trace
            .link_branch(self.repo, "ai/ada/fix", &link)
            .await
            .unwrap();
        let number = (state != TracePrState::DraftPrepared).then_some(7);
        trace
            .set_pull_request(self.repo, "ai/ada/fix", number, None, state)
            .await
            .unwrap();
        self.mock.push(MockStep::Text("Done, it works.".into()));
        self.core.start_task_work(id).await.unwrap();
        assert!(
            self.core
                .wait_for_idle(std::time::Duration::from_secs(20))
                .await
        );
        id
    }

    async fn status(&self, id: TaskId) -> TaskStatus {
        self.core.tasks.get_task(id).await.unwrap().status
    }

    async fn accept(&self, id: TaskId) -> TaskStatus {
        let verdict = CriterionVerdict {
            index: 0,
            note: None,
        };
        self.core
            .review_complete(&self.owner, id, vec![verdict])
            .await
            .unwrap()
            .status
    }

    fn host(&self, pull: Value) {
        self.hosted.lock().unwrap().pull = pull;
    }

    fn requests(&self) -> usize {
        self.hosted.lock().unwrap().requests
    }
}

#[tokio::test]
async fn accepted_work_waits_for_the_merge_and_then_completes_by_itself() {
    let w = world().await;
    let id = w.handed_in(&["it works"], TracePrState::Open).await;
    assert_eq!(w.core.reviews_pending(None).await.unwrap().len(), 1);

    assert_eq!(w.accept(id).await, TaskStatus::Reviewing, "not merged yet");
    let status = w.core.task_merge_status(id).await.unwrap();
    assert!(status.required && status.waiting_since.is_some());
    assert_eq!(status.blocking, 1);
    assert!(status.pull_requests[0].last_checked_at.is_some());
    // The owner is not asked twice.
    assert!(w.core.reviews_pending(None).await.unwrap().is_empty());
    assert_eq!(w.core.merge_waits(Some(w.company)).await.unwrap().len(), 1);

    // Nothing is due right after a check, and nothing is asked during a stop.
    let now = aai_core::now();
    let asked = w.requests();
    w.core.merge_tick(now).await.unwrap();
    assert_eq!(w.requests(), asked);
    w.host(pull("closed", true));
    w.core.set_emergency_stop(true).await.unwrap();
    let later = now + Duration::minutes(5);
    let tick = w.core.merge_tick(later).await.unwrap();
    assert!(tick.completed.is_empty());
    assert_eq!(w.requests(), asked);
    let err = w.core.task_merge_check(&w.owner, id).await.unwrap_err();
    assert_eq!(err.code(), "permission_denied", "{err}");
    w.core.set_emergency_stop(false).await.unwrap();

    let tick = w.core.merge_tick(later).await.unwrap();
    assert_eq!(tick.completed, vec![id], "{tick:?}");
    assert_eq!(w.status(id).await, TaskStatus::Completed);
    let status = w.core.task_merge_status(id).await.unwrap();
    assert_eq!(status.pull_requests[0].state, TaskPrState::Merged);
    assert_eq!((status.blocking, status.waiting_since), (0, None));
}

#[tokio::test]
async fn a_merge_just_before_the_review_is_seen_at_once() {
    let w = world().await;
    let id = w.handed_in(&["it works"], TracePrState::Open).await;
    w.host(pull("closed", true));
    assert_eq!(w.accept(id).await, TaskStatus::Completed);
}

#[tokio::test]
async fn work_without_criteria_waits_too_and_a_hosting_error_never_completes_it() {
    let w = world().await;
    let id = w.handed_in(&[], TracePrState::Open).await;
    assert_eq!(w.status(id).await, TaskStatus::Reviewing);
    w.host(pull("closed", true));
    w.hosted.lock().unwrap().status = 500;
    let now = aai_core::now();
    let tick = w.core.merge_tick(now).await.unwrap();
    assert!(tick.failed == 1 && tick.completed.is_empty(), "{tick:?}");
    let status = w.core.task_merge_status(id).await.unwrap();
    assert!(status.pull_requests[0].last_error.is_some());
    w.hosted.lock().unwrap().status = 200;
    let tick = w.core.merge_tick(now + Duration::minutes(3)).await.unwrap();
    assert_eq!(tick.completed, vec![id], "{tick:?}");
}

#[tokio::test]
async fn closed_without_merging_returns_to_the_review_list() {
    let w = world().await;
    let id = w.handed_in(&["it works"], TracePrState::Open).await;
    w.accept(id).await;
    w.host(pull("closed", false));
    let status = w.core.task_merge_check(&w.owner, id).await.unwrap();
    assert_eq!(status.pull_requests[0].state, TaskPrState::Closed);
    assert_eq!(w.status(id).await, TaskStatus::Reviewing);
    assert_eq!(w.core.reviews_pending(None).await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_pull_request_opened_by_hand_from_a_prepared_branch_is_found() {
    let w = world().await;
    let id = w
        .handed_in(&["it works"], TracePrState::DraftPrepared)
        .await;
    assert_eq!(w.accept(id).await, TaskStatus::Reviewing);
    let status = w.core.task_merge_status(id).await.unwrap();
    assert_eq!(status.pull_requests[0].number, 7);
}

#[tokio::test]
async fn the_rule_is_a_persons_choice_and_is_audited() {
    let w = world().await;
    let id = w.handed_in(&["it works"], TracePrState::Open).await;
    assert!(w.core.project_merge_rule(w.project).await.unwrap().required);
    let err = w
        .core
        .project_merge_rule_set(&Actor::System, w.project, false)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "permission_denied", "{err}");
    let rule = w
        .core
        .project_merge_rule_set(&w.owner, w.project, false)
        .await
        .unwrap();
    assert!(!rule.required);
    let query = AuditQuery {
        action: Some("settings.change".into()),
        ..Default::default()
    };
    let audit = w.core.security.query_audit(&w.owner, &query).await.unwrap();
    assert!(
        audit
            .entries
            .iter()
            .any(|e| e.details["setting"] == "done_needs_merge" && e.details["after"] == false),
        "{:?}",
        audit.entries
    );
    assert_eq!(w.accept(id).await, TaskStatus::Completed);
}

#[tokio::test]
async fn someone_limited_to_another_company_sees_and_changes_nothing() {
    let w = world().await;
    let id = w.handed_in(&["it works"], TracePrState::Open).await;
    w.accept(id).await;
    let other = w
        .core
        .org
        .create_company(NewCompany::named("Other"))
        .await
        .unwrap()
        .id;
    let password = "Outsider-long-Passw0rd";
    let user = w
        .core
        .security
        .create_user(
            &w.owner,
            NewUser {
                display_name: "Outsider".into(),
                role: Role::Manager,
                scope: CompanyScope::only([other]),
                credential: NewCredential::password(password.to_string()),
            },
        )
        .await
        .unwrap();
    let (session, _) = w
        .authority
        .login(user.id, &Secret::new(password.to_string()))
        .await
        .unwrap();
    let outsider = session.actor();
    assert!(
        w.core
            .merge_waits_for(&outsider, None)
            .await
            .unwrap()
            .is_empty()
    );
    let waits = w.core.merge_waits_for(&w.owner, None).await.unwrap();
    assert_eq!(waits.len(), 1);
    w.host(pull("closed", true));
    let asked = w.requests();
    let check = w.core.task_merge_check(&outsider, id).await.unwrap_err();
    assert_eq!(check.code(), "permission_denied", "{check}");
    assert_eq!(w.requests(), asked);
    let set = w
        .core
        .project_merge_rule_set(&outsider, w.project, false)
        .await
        .unwrap_err();
    assert_eq!(set.code(), "permission_denied", "{set}");
    assert!(w.core.project_merge_rule(w.project).await.unwrap().required);
}
