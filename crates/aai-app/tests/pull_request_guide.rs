//! The checklist from "connect GitHub" to the first pull request: followed
//! from a fresh profile to its end with only what the desktop app's buttons
//! do, and with each step missing, undone later or failing. "GitHub" is a
//! loopback stand-in over bare repositories on disk; nothing here contacts
//! GitHub.

use aai_app::AppCore;
use aai_app::ext_agents::PlaceChoice;
use aai_app::repos::sync::SettingsPatch;
use aai_app::repos::{
    ConnectRepositoryInput, GuideBlocker, GuideFor, GuidePrState, GuideProblem, GuideStepId,
    PullRequestGuide,
};
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_extagent::{
    Allowance, AuthConfig, AuthMode, ExternalAgentSpec, OutputFormat, PERM_EXTERNAL_AGENT,
    PromptDelivery, RunStyle,
};
use aai_git::service::{NewGitAccount, TokenRight};
use aai_git::{GitAccountId, RepositoryId};
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::Actor;
use aai_tasks::NewTask;
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const FAKE: &str = env!("CARGO_BIN_EXE_aai-app-fake-cli");
const AT: &str = "2099-01-01T00:00:00Z";
const WAIT: Duration = Duration::from_secs(60);

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "git {args:?}: {said}");
}

#[derive(Default)]
struct Hosted {
    /// `acme/widgets` and `acme/shop` are served from here.
    clone_url: String,
    pulls: Vec<Value>,
    /// The token may not open pull requests.
    no_pulls: bool,
}

fn answer(s: &mut Hosted, method: &str, path: &str, body: &[u8]) -> (u16, Value) {
    let path = path.split('?').next().unwrap_or_default();
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    let clone_url = s.clone_url.clone();
    let repo = |owner: &str, name: &str| {
        json!({"id": 1, "name": name, "full_name": format!("{owner}/{name}"),
            "owner": {"login": owner}, "private": true, "default_branch": "main",
            "html_url": "https://example.test/r", "clone_url": clone_url,
            "description": null, "archived": false, "updated_at": AT,
            "permissions": {"push": true}})
    };
    match (method, parts.as_slice()) {
        ("GET", ["user"]) => (200, json!({"login": "owner", "id": 1, "name": "Owner"})),
        ("GET", ["user", "repos"]) => (200, json!([repo("acme", "widgets")])),
        ("GET", ["repos", owner, name]) => (200, repo(owner, name)),
        ("POST", ["repos", _, _, "git", "refs"]) => (422, json!({"message": "Invalid request."})),
        ("POST", ["repos", ..]) if s.no_pulls => (
            403,
            json!({"message": "Resource not accessible by personal access token"}),
        ),
        ("POST", ["repos", owner, name, "pulls"]) => {
            let new: Value = serde_json::from_slice(body).unwrap_or_default();
            let Some(head) = new["head"].as_str() else {
                return (422, json!({"message": "Invalid request."}));
            };
            let number = s.pulls.len() + 1;
            let pull = json!({
                "number": number, "title": new["title"], "body": new["body"], "state": "open",
                "merged": false, "head": {"ref": head, "sha": "1".repeat(40)},
                "base": {"ref": new["base"]}, "user": {"login": "owner"},
                "html_url": format!("https://example.test/{owner}/{name}/pull/{number}"),
                "created_at": AT, "updated_at": AT, "merged_at": null,
            });
            s.pulls.push(pull.clone());
            (201, pull)
        }
        ("GET", ["repos", _, _, "actions", "runs"]) => (200, json!({"workflow_runs": []})),
        ("GET", ["repos", _, _, "commits", _, "status"]) => (200, json!({"statuses": []})),
        ("GET", ["repos", _, _, "pulls" | "issues"]) => (200, json!([])),
        ("GET", ["repos", _, _, "pulls", n]) => {
            (200, s.pulls[n.parse::<usize>().unwrap() - 1].clone())
        }
        _ => (404, json!({"message": "Not Found"})),
    }
}

async fn github(hosted: Arc<Mutex<Hosted>>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let hosted = hosted.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 8192];
                let (head, start) = loop {
                    match socket.read(&mut chunk).await {
                        Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
                        _ => return,
                    }
                    if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break (String::from_utf8_lossy(&buf[..end]).to_string(), end + 4);
                    }
                };
                let length: usize = head
                    .lines()
                    .filter_map(|l| l.split_once(':'))
                    .find(|(n, _)| n.eq_ignore_ascii_case("content-length"))
                    .and_then(|(_, v)| v.trim().parse().ok())
                    .unwrap_or(0);
                while buf.len() < start + length {
                    match socket.read(&mut chunk).await {
                        Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
                        _ => return,
                    }
                }
                let mut words = head.split_whitespace();
                let method = words.next().unwrap_or_default();
                let path = words.next().unwrap_or_default();
                let (status, body) =
                    answer(&mut hosted.lock().unwrap(), method, path, &buf[start..]);
                let body = body.to_string();
                let reply = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            });
        }
    });
    base
}

fn agent(script: &Path) -> ExternalAgentSpec {
    ExternalAgentSpec {
        id: "fake".into(),
        display_name: "Fake agent".into(),
        executable: FAKE.into(),
        args: vec![
            "script".into(),
            script.display().to_string(),
            "{prompt_file}".into(),
        ],
        prompt_delivery: PromptDelivery::FileArgument,
        output_format: OutputFormat::ClaudeStreamJson,
        env_passthrough: vec![],
        timeout_secs: 60,
        max_output_bytes: 1024 * 1024,
        version_args: vec!["--version".into()],
        default_model: None,
        auth: AuthConfig {
            mode: AuthMode::VendorLogin,
            vendor_login: Allowance::Allowed,
            api_key: Allowance::Allowed,
            terms_source: "test".into(),
            login: None,
            status: None,
            key: None,
        },
        run_style: RunStyle::Headless,
        max_concurrent_runs: 1,
        concurrency_warning_acknowledged: false,
        concurrency_group: None,
        custom_cli_acknowledged: true,
        api_key_exposure_acknowledged: false,
        sandbox_notes: String::new(),
        account_of: None,
        account_dir: None,
    }
}

struct World {
    core: AppCore,
    owner: Actor,
    hosted: Arc<Mutex<Hosted>>,
    web: String,
    dir: tempfile::TempDir,
}

/// A fresh profile: somebody opened the app for the first time.
async fn fresh() -> World {
    let dir = tempfile::tempdir().unwrap();
    let seed = dir.path().join("seed");
    std::fs::create_dir_all(&seed).unwrap();
    git(&seed, &["init", "-q", "-b", "main"]);
    std::fs::write(seed.join("README.md"), "# Widgets\n").unwrap();
    git(&seed, &["add", "--all"]);
    git(&seed, &["commit", "-q", "-m", "initial"]);
    git(dir.path(), &["clone", "-q", "--bare", "seed", "origin.git"]);
    let hosted = Arc::new(Mutex::new(Hosted {
        clone_url: dir.path().join("origin.git").display().to_string(),
        ..Hosted::default()
    }));
    let web = github(hosted.clone()).await;
    let core = AppCore::open_in_memory_at(&dir.path().join("ws"))
        .await
        .unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    World {
        core,
        owner,
        hosted,
        web,
        dir,
    }
}

impl World {
    async fn guide(&self, about: GuideFor) -> PullRequestGuide {
        let g = self.core.pull_request_guide(&self.owner, about).await;
        g.unwrap()
    }

    /// The open step and what is missing for it.
    async fn now(&self) -> (Option<GuideStepId>, Option<GuideProblem>) {
        let g = self.guide(GuideFor::Latest).await;
        let step = g.steps.iter().find(|s| Some(s.id) == g.current);
        (g.current, step.and_then(|s| s.problem))
    }

    async fn at(&self, step: GuideStepId, problem: GuideProblem) {
        assert_eq!(self.now().await, (Some(step), Some(problem)));
    }

    async fn blocker(&self) -> Option<GuideBlocker> {
        let g = self.guide(GuideFor::Latest).await;
        g.employees[0].blocker
    }

    /// "Connect GitHub" (the dialog also needs a real token's shape, which
    /// repos/github_account_tests.rs covers).
    async fn account(&self) -> GitAccountId {
        let new = NewGitAccount {
            provider: aai_git::ProviderKind::GitHub,
            display_name: "Work".into(),
            base_url: Some(self.web.clone()),
            token: "test-token".into(),
        };
        self.core.git.connect_account(new).await.unwrap().id
    }

    /// "Check access".
    async fn check(&self, id: GitAccountId) {
        self.core.github_access(&self.owner, id).await.unwrap();
    }

    async fn connect(&self, account: GitAccountId, name: &str, itself: Option<bool>) -> String {
        let input = ConnectRepositoryInput {
            account_id: Some(account),
            owner: "acme".into(),
            name: name.into(),
            local_path: self.dir.path().join(name),
            clone_url: None,
            company_id: None,
            project_id: None,
            open_pull_requests: itself,
        };
        let done = self.core.connect_repository(&self.owner, input).await;
        done.unwrap().repository.id.to_string()
    }

    async fn company(&self, name: &str) -> CompanyId {
        let new = NewCompany::named(name);
        let made = self.core.admin_create_company(&self.owner, new).await;
        made.unwrap().id
    }

    async fn hire(&self, company: CompanyId, name: &str) -> EmployeeId {
        let new = NewEmployee::new(company, name, "Developer", RoleKind::Specialist);
        let hired = self.core.admin_hire_employee(&self.owner, new).await;
        hired.unwrap().id
    }

    async fn works_through_the_agent(&self, who: EmployeeId) {
        let spec = agent(&self.dir.path().join("script.json"));
        self.core.ext_agent_save(&self.owner, spec).await.unwrap();
        self.core
            .ext_agent_set_staffing(&self.owner, who, Some("fake"))
            .await
            .unwrap();
    }

    /// "Allow agent apps", as features/external-agents/allow.ts does.
    async fn allow_agent(&self, company: CompanyId, who: EmployeeId) {
        for employee in [None, Some(who)] {
            self.core
                .extension_grant_set(&self.owner, company, employee, PERM_EXTERNAL_AGENT, true)
                .await
                .unwrap();
        }
    }

    /// "Allow Ada to change files".
    async fn allow_files(&self, who: EmployeeId) {
        let going_on = self.core.ext_agent_allow_files(&self.owner, who).await;
        going_on.unwrap();
    }

    async fn trust(&self, company: CompanyId, repo: &str) {
        self.core
            .ext_agent_set_repo_trusted(&self.owner, company, repo, true)
            .await
            .unwrap();
    }

    async fn settings(&self, repo: &str, patch: SettingsPatch) {
        self.core
            .repo_sync_settings_set(&self.owner, repo, patch)
            .await
            .unwrap();
    }

    async fn open_to_employees(&self, repo: &str, on: bool) {
        let patch = SettingsPatch {
            selected_for_agents: Some(on),
            ..Default::default()
        };
        self.settings(repo, patch).await;
    }

    fn agent_will(&self, script: Value) {
        std::fs::write(self.dir.path().join("script.json"), script.to_string()).unwrap();
    }

    /// "Give the task and start": the checklist's own form.
    async fn give(&self, company: CompanyId, who: EmployeeId, repo: &str) -> (TaskId, bool) {
        let mut new = NewTask::new(company, "Say hello");
        new.assignee = Some(who);
        let made = self.core.owner_tasks().create_task(new).await;
        let id = made.unwrap().id;
        (id, self.start(id, repo).await)
    }

    async fn start(&self, id: TaskId, repo: &str) -> bool {
        let repository_id: RepositoryId = repo.parse().unwrap();
        let started = self
            .core
            .task_work_place_choose(&self.owner, id, PlaceChoice::Repository { repository_id })
            .await
            .is_ok();
        assert!(self.core.wait_for_idle(WAIT).await);
        started
    }

    /// Where a task stands, for a test that fails.
    async fn why(&self, id: TaskId) -> String {
        let task = self.core.tasks.get_task(id).await.unwrap();
        let runs = self.core.engine.store().list_for_task(id).await.unwrap();
        let causes: Vec<_> = runs.iter().map(|r| &r.state.stop_cause).collect();
        format!("{} {:?} {causes:?}", task.status, task.status_reason)
    }

    /// The first use of an agent waits for the owner.
    async fn approve(&self, id: TaskId) {
        let asked = self.core.ext_agent_approvals().await.unwrap();
        assert_eq!(asked.len(), 1, "{}", self.why(id).await);
        self.core
            .ext_agent_decide(&self.owner, &asked[0].id, true)
            .await
            .unwrap();
        // The worker may have gone on by itself already.
        let _ = self.core.start_task_work(id).await;
        assert!(self.core.wait_for_idle(WAIT).await);
    }
}

/// Everything up to the first task is done.
struct Ready {
    w: World,
    account: GitAccountId,
    company: CompanyId,
    ada: EmployeeId,
    repo: String,
}

async fn ready() -> Ready {
    let w = fresh().await;
    let account = w.account().await;
    w.check(account).await;
    let company = w.company("Studio").await;
    let ada = w.hire(company, "Ada").await;
    let repo = w.connect(account, "widgets", Some(false)).await;
    w.works_through_the_agent(ada).await;
    w.allow_agent(company, ada).await;
    w.allow_files(ada).await;
    w.trust(company, &repo).await;
    w.open_to_employees(&repo, true).await;
    w.at(GuideStepId::Task, GuideProblem::NoTask).await;
    Ready {
        w,
        account,
        company,
        ada,
        repo,
    }
}

impl Ready {
    /// A task the agent has worked on, with the first use approved.
    async fn worked(&self, script: Value) -> TaskId {
        self.w.agent_will(script);
        let (id, started) = self.w.give(self.company, self.ada, &self.repo).await;
        assert!(started);
        self.w.approve(id).await;
        id
    }
}

#[tokio::test]
async fn a_fresh_profile_is_led_to_its_first_pull_request() {
    let w = fresh().await;
    w.at(GuideStepId::Github, GuideProblem::NotConnected).await;
    let account = w.account().await;
    w.at(GuideStepId::Github, GuideProblem::NotChecked).await;
    w.check(account).await;
    w.at(GuideStepId::Repository, GuideProblem::NoRepository)
        .await;

    // The dialog's preselected answer: prepare, and let me open it.
    let repo = w.connect(account, "widgets", Some(false)).await;
    w.at(GuideStepId::Company, GuideProblem::NoCompany).await;
    let company = w.company("Studio").await;
    w.at(GuideStepId::Employee, GuideProblem::NobodyHired).await;
    let ada = w.hire(company, "Ada").await;
    w.at(GuideStepId::Employee, GuideProblem::NobodyReady).await;
    assert_eq!(w.blocker().await, Some(GuideBlocker::NoCodeTools));
    w.works_through_the_agent(ada).await;
    assert_eq!(w.blocker().await, Some(GuideBlocker::AppNotAllowed));
    w.allow_agent(company, ada).await;
    assert_eq!(w.blocker().await, Some(GuideBlocker::FilesNotAllowed));
    w.allow_files(ada).await;
    assert_eq!(w.blocker().await, Some(GuideBlocker::RepositoryNotTrusted));
    w.trust(company, &repo).await;
    w.at(GuideStepId::Employee, GuideProblem::ClosedToEmployees)
        .await;
    w.open_to_employees(&repo, true).await;
    w.at(GuideStepId::Task, GuideProblem::NoTask).await;

    w.agent_will(json!({"files": {"hello.txt": "hello\n"}, "say": "Said hello."}));
    let (task, started) = w.give(company, ada, &repo).await;
    assert!(started);
    // The first use of the agent waits for a yes; the run says so.
    w.at(GuideStepId::Task, GuideProblem::TaskHeld).await;
    let held = w.guide(GuideFor::Latest).await.task.unwrap();
    assert_eq!((held.id, held.working), (task, false));
    assert!(held.run_id.is_some());
    w.approve(task).await;

    w.at(GuideStepId::PullRequest, GuideProblem::ReadyToOpen)
        .await;
    assert!(
        w.hosted.lock().unwrap().pulls.is_empty(),
        "nothing by itself"
    );
    let prepared = w.guide(GuideFor::Latest).await.prepared.unwrap();
    w.core
        .pull_request_open(
            &w.owner,
            prepared.proposal.id,
            &prepared.proposal.head_commit,
        )
        .await
        .unwrap();

    let end = w.guide(GuideFor::Latest).await;
    assert_eq!(end.current, None, "{end:#?}");
    assert!(end.steps.iter().all(|s| s.done));
    let pr = end.pull_request.unwrap();
    assert_eq!((pr.number, pr.state), (1, GuidePrState::Open));
    assert_eq!(
        pr.url.as_deref(),
        Some("https://example.test/acme/widgets/pull/1")
    );
    assert_eq!(w.hosted.lock().unwrap().pulls.len(), 1);

    // Again, for a second repository.
    let another = w.guide(GuideFor::Another).await;
    assert_eq!(another.current, Some(GuideStepId::Repository));
    assert_eq!((another.repository, another.pull_request), (None, None));
    let shop = w.connect(account, "shop", Some(false)).await;
    let latest = w.guide(GuideFor::Latest).await;
    assert_eq!(latest.repository.unwrap().to_string(), shop);
    assert_eq!(latest.current, Some(GuideStepId::Employee));
    let first = GuideFor::Repository(repo.parse().unwrap());
    assert_eq!(w.guide(first).await.current, None);
}

#[tokio::test]
async fn only_a_person_who_may_change_repositories_sees_it() {
    let r = ready().await;
    for other in [Actor::Employee(r.ada), Actor::System] {
        let refused = r.w.core.pull_request_guide(&other, GuideFor::Latest).await;
        assert!(matches!(refused, Err(CoreError::PermissionDenied(_))));
    }
    let unknown = GuideFor::Repository(RepositoryId::new());
    let gone = r.w.core.pull_request_guide(&r.w.owner, unknown).await;
    assert!(matches!(gone, Err(CoreError::NotFound { .. })));
}

#[tokio::test]
async fn github_undone_later_is_open_again() {
    let r = ready().await;
    // Its owner took a right away on GitHub.
    r.w.hosted.lock().unwrap().no_pulls = true;
    r.w.check(r.account).await;
    r.w.at(GuideStepId::Github, GuideProblem::RightsMissing)
        .await;
    let g = r.w.guide(GuideFor::Latest).await;
    assert_eq!(g.missing_rights, vec![TokenRight::PullRequests]);
    let done = |id| g.steps.iter().find(|s| s.id == id).unwrap().done;
    assert!(done(GuideStepId::Repository) && done(GuideStepId::Employee));
    r.w.hosted.lock().unwrap().no_pulls = false;
    r.w.check(r.account).await;
    r.w.at(GuideStepId::Task, GuideProblem::NoTask).await;

    let core = &r.w.core;
    core.disconnect_github(&r.w.owner, r.account).await.unwrap();
    r.w.at(GuideStepId::Github, GuideProblem::NotConnected)
        .await;
    let g = r.w.guide(GuideFor::Latest).await;
    assert!(g.repositories.is_empty() && g.repository.is_none());
}

#[tokio::test]
async fn a_moved_copy_is_downloaded_again() {
    let r = ready().await;
    let id: RepositoryId = r.repo.parse().unwrap();
    let again = r.w.dir.path().join("again");
    let core = &r.w.core;
    let there = core
        .repository_download(&r.w.owner, id, again.clone())
        .await;
    assert!(matches!(there, Err(CoreError::Conflict(_))));
    let copy = r.w.dir.path().join("widgets");
    std::fs::rename(&copy, r.w.dir.path().join("elsewhere")).unwrap();
    r.w.at(GuideStepId::Repository, GuideProblem::FolderGone)
        .await;
    core.repository_download(&r.w.owner, id, again)
        .await
        .unwrap();
    r.w.at(GuideStepId::Task, GuideProblem::NoTask).await;
}

#[tokio::test]
async fn a_company_and_the_way_back_are_asked_when_nobody_chose() {
    let w = fresh().await;
    let account = w.account().await;
    w.check(account).await;
    let studio = w.company("Studio").await;
    w.company("Bakery").await;
    let repo = w.connect(account, "widgets", None).await;
    w.at(GuideStepId::Company, GuideProblem::NoCompanyChosen)
        .await;
    let id: RepositoryId = repo.parse().unwrap();
    w.core
        .repository_assign(&w.owner, id, studio, None)
        .await
        .unwrap();
    w.at(GuideStepId::Employee, GuideProblem::NobodyHired).await;
    let ada = w.hire(studio, "Ada").await;
    w.works_through_the_agent(ada).await;
    w.allow_agent(studio, ada).await;
    w.allow_files(ada).await;
    w.trust(studio, &repo).await;
    w.open_to_employees(&repo, true).await;
    w.at(GuideStepId::Finish, GuideProblem::NotChosen).await;
    // Until then it is the cautious one.
    let g = w.guide(GuideFor::Latest).await;
    assert!(!g.finish.unwrap().opens_itself);
    w.core
        .repo_set_finish_choice(&w.owner, &repo, false)
        .await
        .unwrap();
    w.at(GuideStepId::Task, GuideProblem::NoTask).await;
}

#[tokio::test]
async fn an_employee_who_no_longer_can_is_named_with_the_reason() {
    let r = ready().await;
    r.w.open_to_employees(&r.repo, false).await;
    r.w.at(GuideStepId::Employee, GuideProblem::ClosedToEmployees)
        .await;
    let branches = |on| SettingsPatch {
        selected_for_agents: Some(true),
        allow_new_branches: Some(on),
        ..Default::default()
    };
    r.w.settings(&r.repo, branches(false)).await;
    r.w.at(GuideStepId::Employee, GuideProblem::NoNewBranches)
        .await;
    r.w.settings(&r.repo, branches(true)).await;

    let core = &r.w.core;
    core.extension_grant_set(
        &r.w.owner,
        r.company,
        Some(r.ada),
        PERM_EXTERNAL_AGENT,
        false,
    )
    .await
    .unwrap();
    r.w.at(GuideStepId::Employee, GuideProblem::NobodyReady)
        .await;
    assert_eq!(r.w.blocker().await, Some(GuideBlocker::AppNotAllowed));
    r.w.allow_agent(r.company, r.ada).await;

    let mut gone = agent(&r.w.dir.path().join("script.json"));
    gone.id = "gone".into();
    gone.executable = "aai-no-such-program".into();
    core.ext_agent_save(&r.w.owner, gone).await.unwrap();
    core.ext_agent_set_staffing(&r.w.owner, r.ada, Some("gone"))
        .await
        .unwrap();
    assert_eq!(r.w.blocker().await, Some(GuideBlocker::AppMissing));

    // Somebody on the app's own engine, with the tools but without an AI.
    let mut company = core.org.get_company(r.company).await.unwrap();
    company.policy.allowed_tools.push("git".into());
    let patch = aai_org::CompanyPatch {
        policy: Some(company.policy),
        ..Default::default()
    };
    core.admin_update_company(&r.w.owner, r.company, patch)
        .await
        .unwrap();
    let mut new = NewEmployee::new(r.company, "Bob", "Developer", RoleKind::Specialist);
    new.profile.tool_permissions = ["fs.write", "git"].map(String::from).to_vec();
    core.admin_hire_employee(&r.w.owner, new).await.unwrap();
    let g = r.w.guide(GuideFor::Latest).await;
    let bob = g.employees.iter().find(|e| e.name == "Bob").unwrap();
    assert_eq!((bob.blocker, &bob.app), (Some(GuideBlocker::NoAi), &None));
}

#[tokio::test]
async fn a_task_that_did_not_start_waits_with_its_button() {
    let r = ready().await;
    r.w.agent_will(json!({"files": {"hello.txt": "hello\n"}, "say": "Hello."}));
    r.w.core.set_emergency_stop(true).await.unwrap();
    let (id, started) = r.w.give(r.company, r.ada, &r.repo).await;
    assert!(!started);
    r.w.at(GuideStepId::Task, GuideProblem::TaskNotStarted)
        .await;
    assert!(r.w.guide(GuideFor::Latest).await.stopped);
    r.w.core.set_emergency_stop(false).await.unwrap();
    assert!(r.w.start(id, &r.repo).await);
    r.w.approve(id).await;
    r.w.at(GuideStepId::PullRequest, GuideProblem::ReadyToOpen)
        .await;
}

#[tokio::test]
async fn work_without_changes_asks_for_another_task() {
    let r = ready().await;
    r.worked(json!({"files": {}, "say": "Nothing to do."}))
        .await;
    r.w.at(GuideStepId::Task, GuideProblem::TaskWithoutChanges)
        .await;
    r.w.agent_will(json!({"files": {"hello.txt": "hello\n"}, "say": "Hello."}));
    r.w.give(r.company, r.ada, &r.repo).await;
    r.w.at(GuideStepId::PullRequest, GuideProblem::ReadyToOpen)
        .await;
}

#[tokio::test]
async fn failed_work_is_an_open_step_with_its_run() {
    let r = ready().await;
    let id = r
        .worked(json!({"files": {"half.txt": "x\n"}, "say": "Oops.", "exit": 3}))
        .await;
    let (step, problem) = r.w.now().await;
    assert_eq!(step, Some(GuideStepId::Task));
    assert!(
        matches!(
            problem,
            Some(GuideProblem::TaskFailed | GuideProblem::TaskHeld)
        ),
        "{problem:?}"
    );
    let task = r.w.guide(GuideFor::Latest).await.task.unwrap();
    assert_eq!(task.id, id);
    assert!(task.run_id.is_some());
}

#[tokio::test]
async fn a_pull_request_github_refuses_says_why_and_can_be_tried_again() {
    let r = ready().await;
    r.worked(json!({"files": {"hello.txt": "hello\n"}, "say": "Hello."}))
        .await;
    let prepared = r.w.guide(GuideFor::Latest).await.prepared.unwrap();
    let (id, commit) = (prepared.proposal.id, prepared.proposal.head_commit);
    let core = &r.w.core;
    r.w.hosted.lock().unwrap().no_pulls = true;
    assert!(
        core.pull_request_open(&r.w.owner, id, &commit)
            .await
            .is_err()
    );
    r.w.at(GuideStepId::PullRequest, GuideProblem::ReadyToOpen)
        .await;
    let said = r.w.guide(GuideFor::Latest).await.prepared.unwrap();
    assert!(said.proposal.problem.unwrap().contains("not accessible"));
    r.w.hosted.lock().unwrap().no_pulls = false;
    core.pull_request_open(&r.w.owner, id, &commit)
        .await
        .unwrap();
    assert_eq!(r.w.now().await, (None, None));
}

#[tokio::test]
async fn work_against_the_repositorys_rules_is_refused_there() {
    let r = ready().await;
    let secret = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
    r.worked(json!({"files": {"config.txt": format!("token = {secret}\n")}, "say": "Done."}))
        .await;
    r.w.at(GuideStepId::PullRequest, GuideProblem::Refused)
        .await;
    let g = r.w.guide(GuideFor::Latest).await;
    assert!(g.prepared.is_some());
    assert!(!serde_json::to_string(&g).unwrap().contains(&secret));
}

/// Started by the next test with an empty PATH, which this process cannot
/// give itself while other tests run.
#[tokio::test]
#[ignore = "run by without_git_that_is_the_first_step"]
async fn child_without_git() {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    let g = core
        .pull_request_guide(&owner, GuideFor::Latest)
        .await
        .unwrap();
    assert_eq!(g.current, Some(GuideStepId::Git));
    assert_eq!(g.steps[0].problem, Some(GuideProblem::GitMissing));
}

#[test]
fn without_git_that_is_the_first_step() {
    let empty = tempfile::tempdir().unwrap();
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_without_git", "--ignored"])
        .env("PATH", empty.path())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && said.contains("1 passed"), "{said}");
}
