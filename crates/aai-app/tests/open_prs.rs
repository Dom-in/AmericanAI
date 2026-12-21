//! Finished work of an outside agent becomes a pull request, through what
//! the desktop app can do: connecting a repository, choosing what happens
//! with finished work, giving an employee an agent, a task, and "Open pull
//! request". A loopback stand-in for GitHub over bare repositories on disk;
//! nothing here contacts GitHub.

use aai_app::AppCore;
use aai_app::company_delete::CompanyDeletion;
use aai_app::repos::sync::{RemoteMode, SettingsPatch};
use aai_app::repos::{ConnectRepositoryInput, PullRequestView};
use aai_app::review_inbox::{InboxItem, task_key};
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_core::{ApprovalPolicy, CoreError, RefusalCode, RiskLevel};
use aai_digest::review_risk::RiskFactor;
use aai_extagent::{
    Allowance, AuthConfig, AuthMode, ExternalAgentSpec, OutputFormat, PERM_EXTERNAL_AGENT,
    PromptDelivery, RunStyle,
};
use aai_gateway::{NewAccount, ProviderKind};
use aai_git::PrMode;
use aai_git::pr::ProposalState;
use aai_git::service::NewGitAccount;
use aai_org::{CompanyPatch, NewCompany, NewEmployee, RoleKind};
use aai_projectkit::{CheckStep, StepKind, StepShell, Trigger};
use aai_security::{Actor, AuditQuery};
use aai_tasks::{NewTask, TaskStatus};
use aai_undo::{ChangeKind, Diff};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const FAKE: &str = env!("CARGO_BIN_EXE_aai-app-fake-cli");
const AT: &str = "2099-01-01T00:00:00Z";

/// Runs git in `dir` and returns what it printed.
fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// "GitHub": repositories by `owner/name` with where they are on disk, and
/// the pull requests opened on them.
#[derive(Default)]
struct Hosted {
    repos: Vec<(String, PathBuf)>,
    /// `(repository, pull request)`, numbered from 1.
    pulls: Vec<(String, Value)>,
    /// Answer the next requests to open one with this status.
    refuse: Option<u16>,
    /// Engage the emergency stop when open pull requests are listed, which
    /// is after the push and before one is opened.
    stop: Option<Arc<OnceLock<AppCore>>>,
    /// Press Stop on the work under way when a path with this in it is read.
    stop_work: Option<(&'static str, AppCore)>,
}

fn answer(state: &Mutex<Hosted>, method: &str, path: &str, body: &[u8]) -> (u16, Value) {
    let mut s = state.lock().unwrap();
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    let ["repos", owner, name, rest @ ..] = parts.as_slice() else {
        return (200, json!({"login": "owner", "id": 1, "name": "Owner"}));
    };
    let full = format!("{owner}/{name}");
    let Some((_, dir)) = s.repos.iter().find(|(n, _)| *n == full) else {
        return (404, json!({"message": "Not Found"}));
    };
    match (method, rest) {
        ("GET", []) => (
            200,
            json!({"id": 1, "name": name, "full_name": full,
                "owner": {"login": owner}, "private": false, "default_branch": "main",
                "html_url": "https://example.test/r", "clone_url": dir.display().to_string(),
                "description": null, "archived": false, "updated_at": AT,
                "permissions": {"push": true}}),
        ),
        ("GET", ["pulls"]) => {
            let head = query
                .split('&')
                .find_map(|p| p.strip_prefix("head="))
                .unwrap_or_default()
                .replace("%3A", ":")
                .replace("%2F", "/");
            let found: Vec<&Value> = s
                .pulls
                .iter()
                .filter(|(r, p)| *r == full && p["state"] == "open" && p["label"] == *head)
                .map(|(_, p)| p)
                .collect();
            (200, json!(found))
        }
        ("GET", ["pulls", n]) => {
            let n: usize = n.parse().unwrap();
            (200, s.pulls[n - 1].1.clone())
        }
        ("POST", ["pulls"]) => {
            if let Some(status) = s.refuse {
                return (
                    status,
                    json!({"message": "Resource not accessible by token"}),
                );
            }
            let new: Value = serde_json::from_slice(body).unwrap();
            let head = new["head"].as_str().unwrap();
            let label = if head.contains(':') {
                head.to_string()
            } else {
                format!("{owner}:{head}")
            };
            let number = s.pulls.len() + 1;
            let pull = json!({
                "number": number, "title": new["title"], "body": new["body"], "state": "open",
                "merged": false, "label": label,
                "head": {"ref": head.split(':').next_back(), "sha": "1".repeat(40)},
                "base": {"ref": new["base"]}, "user": {"login": "owner"},
                "html_url": format!("https://example.test/{full}/pull/{number}"),
                "created_at": AT, "updated_at": AT, "merged_at": null,
            });
            s.pulls.push((full, pull.clone()));
            (201, pull)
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
                let (head, start, length) = loop {
                    match socket.read(&mut chunk).await {
                        Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
                        _ => return,
                    }
                    if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..end]).to_string();
                        let length = head
                            .lines()
                            .filter_map(|l| l.split_once(':'))
                            .find(|(n, _)| n.eq_ignore_ascii_case("content-length"))
                            .and_then(|(_, v)| v.trim().parse().ok())
                            .unwrap_or(0usize);
                        break (head, end + 4, length);
                    }
                };
                while buf.len() < start + length {
                    match socket.read(&mut chunk).await {
                        Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
                        _ => return,
                    }
                }
                let mut words = head.split_whitespace();
                let method = words.next().unwrap_or_default().to_string();
                let path = words.next().unwrap_or_default().to_string();
                // The lock is not held while the stop is engaged.
                let stop = if method == "GET" && path.contains("/pulls?") {
                    hosted.lock().unwrap().stop.take()
                } else {
                    None
                };
                if let Some(core) = stop {
                    let _ = core.get().unwrap().engage_emergency_stop().await;
                }
                let pressed = {
                    let mut s = hosted.lock().unwrap();
                    s.stop_work
                        .take_if(|(at, _)| method == "GET" && path.contains(*at))
                };
                if let Some((_, core)) = pressed {
                    press_stop(&core).await;
                }
                let (status, body) = answer(&hosted, &method, &path, &buf[start..]);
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
    base
}

/// Stop on everything under way, without waiting for its end.
async fn press_stop(core: &AppCore) {
    for work in core.work_running() {
        let _ = core.stop_task_work(work.task_id, Duration::ZERO).await;
    }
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
    company: CompanyId,
    ada: EmployeeId,
    hosted: Arc<Mutex<Hosted>>,
    web: String,
    repo: String,
    dir: tempfile::TempDir,
}

/// The owner connected `acme/widgets` with the work branch `dev`, answering
/// `opens_itself` in the dialog, and gave Ada an outside agent.
async fn world(opens_itself: bool) -> World {
    world_with(opens_itself, &[]).await
}

/// `world`, where Ada may also use these tools without asking.
async fn world_with(opens_itself: bool, tools: &[&str]) -> World {
    let dir = tempfile::tempdir().unwrap();
    let origin = dir.path().join("origin.git");
    let seed = dir.path().join("seed");
    std::fs::create_dir_all(&seed).unwrap();
    git(&seed, &["init", "-q", "-b", "main"]);
    std::fs::write(seed.join("README.md"), "# Widgets\n").unwrap();
    git(&seed, &["add", "--all"]);
    git(&seed, &["commit", "-q", "-m", "initial"]);
    git(&seed, &["checkout", "-q", "-b", "dev"]);
    std::fs::write(seed.join("dev.txt"), "dev\n").unwrap();
    git(&seed, &["add", "--all"]);
    git(&seed, &["commit", "-q", "-m", "dev work"]);
    git(dir.path(), &["clone", "-q", "--bare", "seed", "origin.git"]);

    let hosted = Arc::new(Mutex::new(Hosted {
        repos: vec![("acme/widgets".into(), origin)],
        ..Hosted::default()
    }));
    let web = github(hosted.clone()).await;
    let core = AppCore::open_in_memory_at(&dir.path().join("ws"))
        .await
        .unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap();
    let mut policy = company.policy.clone();
    policy.allowed_tools.push(PERM_EXTERNAL_AGENT.into());
    if !tools.is_empty() {
        policy
            .allowed_tools
            .extend(tools.iter().map(|t| t.to_string()));
        policy.approval_policy = ApprovalPolicy::AllowWithinLimits;
    }
    let patch = CompanyPatch {
        policy: Some(policy),
        ..Default::default()
    };
    core.org.update_company(company.id, patch).await.unwrap();
    let mut hire = NewEmployee::new(company.id, "Ada", "Developer", RoleKind::Specialist);
    hire.profile.tool_permissions = vec![PERM_EXTERNAL_AGENT.into()];
    let tools = tools.iter().map(|t| t.to_string());
    hire.profile.tool_permissions.extend(tools);
    let ada = core.admin_hire_employee(&owner, hire).await.unwrap().id;
    core.ext_agent_allow_files(&owner, ada).await.unwrap();

    let account = core
        .git
        .connect_account(NewGitAccount {
            provider: aai_git::ProviderKind::GitHub,
            display_name: "Work".into(),
            base_url: Some(web.clone()),
            token: "test-token".into(),
        })
        .await
        .unwrap();
    let connected = core
        .connect_repository(
            &owner,
            ConnectRepositoryInput {
                account_id: Some(account.id),
                owner: "acme".into(),
                name: "widgets".into(),
                local_path: dir.path().join("clone"),
                clone_url: None,
                company_id: None,
                project_id: None,
                open_pull_requests: Some(opens_itself),
            },
        )
        .await
        .unwrap();
    assert_eq!(connected.open_pull_requests_error, None);
    let repo = connected.repository.id.to_string();
    core.repo_sync_settings_set(
        &owner,
        &repo,
        SettingsPatch {
            selected_for_agents: Some(true),
            work_branch: Some(Some("dev".into())),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    core.ext_agent_save(&owner, agent(&dir.path().join("script.json")))
        .await
        .unwrap();
    core.ext_agent_set_staffing(&owner, ada, Some("fake"))
        .await
        .unwrap();
    core.ext_agent_set_repo_trusted(&owner, company.id, &repo, true)
        .await
        .unwrap();
    World {
        core,
        owner,
        company: company.id,
        ada,
        hosted,
        web,
        repo,
        dir,
    }
}

impl World {
    /// What the agent does the next time it runs.
    fn agent_will(&self, script: Value) {
        std::fs::write(self.dir.path().join("script.json"), script.to_string()).unwrap();
    }

    async fn idle(&self) {
        assert!(self.core.wait_for_idle(Duration::from_secs(60)).await);
    }

    /// Two checks that start a script of the project each. The scripts, which
    /// the agent brings, write to a file again and again until they are ended.
    async fn endless_checks(&self) -> ([PathBuf; 2], Value) {
        let repo = self.repo.parse().unwrap();
        let found = self.core.project_setup_detect(repo).await.unwrap();
        let record = found.plan.unwrap();
        let beats = [
            self.dir.path().join("beat-1"),
            self.dir.path().join("beat-2"),
        ];
        let mut plan = record.effective.clone();
        plan.steps = (0..beats.len())
            .map(|n| CheckStep {
                id: format!("check-{n}"),
                title: "Endless".into(),
                command: format!("node test-{n}.js"),
                shell: StepShell::Direct,
                env: Default::default(),
                working_directory: None,
                trigger: Trigger::Always,
                kind: StepKind::Test,
                enabled: true,
                needs_review: None,
                sources: Vec::new(),
                test_args: Vec::new(),
            })
            .collect();
        self.core
            .project_plan_save(&self.owner, repo, plan, record.revision)
            .await
            .unwrap();
        let mut files = json!({"hello.txt": "one\n"});
        for (n, beat) in beats.iter().enumerate() {
            files[format!("test-{n}.js")] = json!(format!(
                "setInterval(() => require('fs').appendFileSync({}, '.'), 50);\n",
                json!(beat)
            ));
        }
        (beats, files)
    }

    /// The owner makes a task for Ada and starts it, approving the first use
    /// of the agent.
    async fn task(&self, title: &str) -> TaskId {
        self.task_about(title, "").await
    }

    async fn task_about(&self, title: &str, about: &str) -> TaskId {
        let tasks = self.core.owner_tasks();
        let mut new = NewTask::new(self.company, title);
        new.description = about.into();
        new.status = Some(TaskStatus::Ready);
        let id = tasks.create_task(new).await.unwrap().id;
        tasks.assign(id, self.ada).await.unwrap();
        self.core.start_task_work(id).await.unwrap();
        self.idle().await;
        let asked = self.core.ext_agent_approvals().await.unwrap();
        if let [request] = asked.as_slice() {
            self.core
                .ext_agent_decide(&self.owner, &request.id, true)
                .await
                .unwrap();
            // The background worker may have continued it already.
            let _ = self.core.start_task_work(id).await;
            self.idle().await;
        }
        id
    }

    async fn sent_back(&self, id: TaskId) {
        self.core
            .review_send_back(&self.owner, id, "Please go on.", true)
            .await
            .unwrap();
        self.idle().await;
    }

    async fn said(&self, id: TaskId) -> String {
        let task = self.core.tasks.get_task(id).await.unwrap();
        format!(
            "{} {:?} {}",
            task.status,
            task.status_reason,
            task.result.map(|r| r.summary).unwrap_or_default()
        )
    }

    async fn work_folder(&self, id: TaskId) -> PathBuf {
        let path: String =
            aai_storage::sqlx::query_scalar("SELECT path FROM git_worktrees WHERE task_id=?")
                .bind(id.to_string())
                .fetch_one(self.core.db.pool())
                .await
                .unwrap();
        // git does not take the long form of a Windows path.
        PathBuf::from(path.trim_start_matches(r"\\?\"))
    }

    /// Everything the task's engine runs said and got back.
    async fn transcript(&self, id: TaskId) -> String {
        let store = self.core.engine.store();
        let mut out = self.said(id).await;
        for run in store.list_for_task(id).await.unwrap() {
            for m in store.messages(run.id).await.unwrap() {
                out.push_str(&format!("\n{m:?}"));
            }
        }
        out
    }

    async fn prepared(&self, id: TaskId) -> PullRequestView {
        let mut all = self.core.task_pull_requests(id).await.unwrap();
        assert_eq!(all.len(), 1, "{all:?}; {}", self.said(id).await);
        all.remove(0)
    }

    fn pulls(&self) -> Vec<Value> {
        let s = self.hosted.lock().unwrap();
        s.pulls.iter().map(|(_, p)| p.clone()).collect()
    }

    fn origin(&self) -> PathBuf {
        self.dir.path().join("origin.git")
    }

    /// The branches "GitHub" has besides `main` and `dev`.
    fn pushed(&self, origin: &Path) -> Vec<String> {
        git(
            origin,
            &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
        )
        .lines()
        .filter(|b| !["main", "dev"].contains(b))
        .map(str::to_string)
        .collect()
    }

    /// The task as the owner sees it before accepting it.
    async fn review(&self, id: TaskId) -> InboxItem {
        let inbox = self.core.review_inbox(&self.owner, None).await.unwrap();
        let mut items = inbox.items.into_iter();
        let found = items.find(|i| i.key == task_key(id));
        found.unwrap_or_else(|| panic!("not waiting for review"))
    }

    async fn audited(&self, action: &str) -> usize {
        let query = AuditQuery {
            action: Some(action.into()),
            ..Default::default()
        };
        let found = self.core.security.query_audit(&self.owner, &query).await;
        found.unwrap().entries.len()
    }
}

#[tokio::test]
async fn by_itself_opens_one_pull_request_into_the_work_branch_and_updates_it() {
    let w = world(true).await;
    let dev = git(&w.origin(), &["rev-parse", "dev"]);
    // The agent commits by itself, under the name on this computer.
    w.agent_will(json!({
        "files": {"hello.txt": "one\n"}, "commit": true,
        "say": "Said hello. Thanks @maria",
    }));
    let id = w.task("Say hello").await;
    let pr = w.prepared(id).await;
    assert_eq!(pr.proposal.state, ProposalState::Open, "{pr:?}");
    assert_eq!(pr.proposal.pr_number, Some(1));
    assert_eq!(pr.employee.as_deref(), Some("Ada"));
    let pulls = w.pulls();
    assert_eq!(pulls.len(), 1);
    assert_eq!(pulls[0]["base"]["ref"], "dev");
    assert_eq!(pulls[0]["title"], "Say hello");
    let body = pulls[0]["body"].as_str().unwrap();
    assert!(
        body.contains("Said hello") && !body.contains("@maria"),
        "{body}"
    );
    assert!(body.contains("No checks were recorded"), "{body}");
    let branch = pr.proposal.branch.clone();
    assert_eq!(w.pushed(&w.origin()), vec![branch.clone()]);
    let range = format!("dev..{branch}");
    let log = git(&w.origin(), &["log", "--format=%an %ae %cn %ce", &range]);
    assert_eq!(log.lines().count(), 1, "one commit by the app: {log}");
    assert!(log.contains("Ada ") && log.contains("@employees.americanai.invalid"));
    assert!(
        !log.contains("private-person") && !log.contains("example.com"),
        "{log}"
    );
    assert_eq!(w.audited("git.pull_request.open_by_itself").await, 1);
    assert!(w.said(id).await.contains("Pull request #1 opened"));

    // More work on the task goes into the same pull request.
    w.agent_will(json!({"files": {"hello.txt": "two\n"}, "say": "Said it again."}));
    w.sent_back(id).await;
    let pr = w.prepared(id).await;
    assert_eq!(
        (pr.proposal.state, pr.proposal.pr_number),
        (ProposalState::Open, Some(1))
    );
    assert_eq!(w.pulls().len(), 1);
    let file = format!("{branch}:hello.txt");
    assert_eq!(git(&w.origin(), &["show", &file]), "two");
    assert_eq!(
        git(&w.origin(), &["log", "--format=%h", &range])
            .lines()
            .count(),
        2
    );

    // Nothing new: nothing happens.
    w.sent_back(id).await;
    assert_eq!(w.audited("git.pull_request.open_by_itself").await, 2);
    assert_eq!(git(&w.origin(), &["rev-parse", "dev"]), dev, "never pushed");

    // Closed by a person: not opened again without a click.
    w.hosted.lock().unwrap().pulls[0].1["state"] = json!("closed");
    w.agent_will(json!({"files": {"hello.txt": "three\n"}, "say": "Third."}));
    w.sent_back(id).await;
    let pr = w.prepared(id).await;
    assert_eq!(pr.proposal.state, ProposalState::Ready);
    assert!(pr.proposal.problem.unwrap().contains("closed"));
    assert_eq!(w.pulls().len(), 1);
    let opened = w
        .core
        .pull_request_open(&w.owner, pr.proposal.id, &pr.proposal.head_commit)
        .await;
    assert_eq!(opened.unwrap().proposal.pr_number, Some(2));
}

#[tokio::test]
async fn prepared_work_waits_for_the_owners_click() {
    let w = world(false).await;
    w.agent_will(json!({"files": {"hello.txt": "one\n"}, "say": "Said hello."}));
    let id = w.task("Say hello").await;
    let pr = w.prepared(id).await;
    assert_eq!(pr.proposal.state, ProposalState::Ready, "{pr:?}");
    assert_eq!(pr.proposal.title, "Say hello");
    assert!(pr.proposal.body.contains("Said hello."));
    assert_eq!(pr.proposal.files.len(), 1);
    assert_eq!(pr.proposal.files[0].path, "hello.txt");
    assert!(w.pulls().is_empty() && w.pushed(&w.origin()).is_empty());
    assert_eq!(
        w.core.repo_pull_requests(&w.repo).await.unwrap(),
        vec![pr.clone()]
    );

    for other in [Actor::Employee(w.ada), Actor::System] {
        let refused = w
            .core
            .pull_request_open(&other, pr.proposal.id, &pr.proposal.head_commit)
            .await;
        assert!(matches!(refused, Err(CoreError::PermissionDenied(_))));
    }
    w.core.set_emergency_stop(true).await.unwrap();
    let refused = w
        .core
        .pull_request_open(&w.owner, pr.proposal.id, &pr.proposal.head_commit)
        .await
        .unwrap_err();
    assert!(
        matches!(&refused, CoreError::Refused(r) if r.code == RefusalCode::EmergencyStop),
        "{refused:?}"
    );
    w.core.set_emergency_stop(false).await.unwrap();
    assert!(w.pulls().is_empty() && w.pushed(&w.origin()).is_empty());

    let done = w
        .core
        .pull_request_open(&w.owner, pr.proposal.id, &pr.proposal.head_commit)
        .await
        .unwrap();
    assert_eq!(
        (done.proposal.state, done.proposal.pr_number),
        (ProposalState::Open, Some(1))
    );
    // A second click opens nothing more.
    w.core
        .pull_request_open(&w.owner, pr.proposal.id, &pr.proposal.head_commit)
        .await
        .unwrap();
    assert_eq!(w.pulls().len(), 1);
    assert_eq!(w.audited("git.pull_request.open_by_itself").await, 0);
    // The task now waits for the merge, like any other pull request.
    let merge = w.core.task_merge_status(id).await.unwrap();
    assert_eq!(merge.pull_requests[0].number, 1);
}

#[tokio::test]
async fn only_a_person_gives_the_standing_permission_and_can_take_it_back() {
    let w = world(false).await;
    for other in [Actor::Employee(w.ada), Actor::System] {
        let refused = w.core.repo_set_finish_choice(&other, &w.repo, true).await;
        assert!(matches!(refused, Err(CoreError::PermissionDenied(_))));
    }
    let on = w.core.repo_set_finish_choice(&w.owner, &w.repo, true).await;
    assert!(on.unwrap().opens_itself);
    let off = w
        .core
        .repo_set_finish_choice(&w.owner, &w.repo, false)
        .await;
    let off = off.unwrap();
    assert!(!off.opens_itself && off.chosen);
    assert_eq!(off.work_branch, "dev");
    assert_eq!(w.audited("git.repository.finished_work.set").await, 3);
    w.agent_will(json!({"files": {"hello.txt": "one\n"}, "say": "Hello."}));
    let id = w.task("Say hello").await;
    assert_eq!(w.prepared(id).await.proposal.state, ProposalState::Ready);
    assert!(w.pulls().is_empty());
}

/// Whether pull requests open by themselves: the choice, and what the
/// engine's own employees go by.
async fn opens_itself(w: &World) -> (bool, bool) {
    let id = w.repo.parse().unwrap();
    let mode = w.core.git.get_repository(id).await.unwrap().pr_mode;
    let choices = w.core.repo_finish_choices(&w.owner).await.unwrap();
    (choices[0].opens_itself, mode != PrMode::Manual)
}

#[tokio::test]
async fn another_company_does_not_take_over_the_standing_permission() {
    let w = world(true).await;
    let id = w.repo.parse().unwrap();
    let new = NewCompany::named("Globex");
    let globex = w.core.org.create_company(new).await.unwrap().id;
    // Kept while it stays where it is.
    let same = w.core.repository_assign(&w.owner, id, w.company, None);
    same.await.unwrap();
    assert_eq!(opens_itself(&w).await, (true, true));

    let moved = w.core.repository_assign(&w.owner, id, globex, None);
    let moved = moved.await.unwrap();
    assert_eq!(moved.repository.company_id, Some(globex));
    assert_eq!(moved.repository.pr_mode, PrMode::Manual);
    assert_eq!(opens_itself(&w).await, (false, false));
    // The owner can choose it again for the new company.
    let again = w.core.repo_set_finish_choice(&w.owner, &w.repo, true).await;
    assert!(again.unwrap().opens_itself);
    assert_eq!(opens_itself(&w).await, (true, true));
}

#[tokio::test]
async fn a_deleted_companys_permission_and_prepared_pull_requests_go_with_it() {
    let w = world(false).await;
    w.agent_will(json!({"files": {"hello.txt": "one\n"}, "say": "Hello."}));
    let task = w.task("Say hello").await;
    assert_eq!(w.prepared(task).await.proposal.state, ProposalState::Ready);
    let on = w.core.repo_set_finish_choice(&w.owner, &w.repo, true).await;
    assert!(on.unwrap().opens_itself);

    let done = w.core.company_delete(&w.owner, w.company, "Studio").await;
    let done = done.unwrap();
    assert!(matches!(done, CompanyDeletion::Deleted { .. }), "{done:?}");
    assert_eq!(opens_itself(&w).await, (false, false));
    let left = w.core.repo_pull_requests(&w.repo).await.unwrap();
    assert!(left.is_empty(), "{left:?}");

    // The next company it is given to starts without the permission.
    let new = NewCompany::named("Globex");
    let globex = w.core.org.create_company(new).await.unwrap().id;
    let id = w.repo.parse().unwrap();
    let given = w.core.repository_assign(&w.owner, id, globex, None).await;
    assert_eq!(given.unwrap().repository.company_id, Some(globex));
    assert_eq!(opens_itself(&w).await, (false, false));
    assert!(w.pulls().is_empty());
}

#[tokio::test]
async fn a_secret_or_a_failed_or_empty_run_publishes_nothing() {
    let w = world(true).await;
    let secret = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
    w.agent_will(json!({
        "files": {"config.txt": format!("token = {secret}\n")}, "commit": true, "say": "Done.",
    }));
    let id = w.task("Set it up").await;
    let pr = w.prepared(id).await;
    assert_eq!(pr.proposal.state, ProposalState::Blocked, "{pr:?}");
    assert!(!format!("{pr:?}").contains(&secret));
    let refused = w
        .core
        .pull_request_open(&w.owner, pr.proposal.id, &pr.proposal.head_commit)
        .await;
    assert!(matches!(refused, Err(CoreError::PermissionDenied(_))));

    w.agent_will(json!({"files": {"half.txt": "x\n"}, "say": "Oops.", "exit": 3}));
    let failed = w.task("Fail").await;
    w.agent_will(json!({"files": {}, "say": "Nothing to do."}));
    let empty = w.task("Look around").await;
    for id in [failed, empty] {
        assert!(w.core.task_pull_requests(id).await.unwrap().is_empty());
    }
    assert!(w.pulls().is_empty() && w.pushed(&w.origin()).is_empty());

    // Without the secret the same task gets its pull request, and the
    // agent's own commit with the secret is not in it.
    w.agent_will(
        json!({"files": {"config.txt": "token = from the environment\n"}, "say": "Fixed."}),
    );
    w.sent_back(id).await;
    assert_eq!(w.prepared(id).await.proposal.state, ProposalState::Open);
    let all = git(&w.origin(), &["log", "--all", "-p"]);
    assert!(!all.contains(&secret));
}

/// The agent marks its files as binary, which hides them from the
/// repository's rules. Nothing with a secret leaves all the same: neither in
/// a new pull request nor in an update of an open one.
#[tokio::test]
async fn a_hidden_secret_is_found_before_anything_is_sent() {
    let w = world(true).await;
    let secret = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
    let hidden = json!({
        "files": {".gitattributes": "* -diff\n", "notes.txt": format!("use {secret}\n")},
        "say": "Done.",
    });
    let held = async |id: TaskId| {
        let pr = w.prepared(id).await;
        assert_eq!(pr.proposal.state, ProposalState::Ready, "{pr:?}");
        let why = pr.proposal.problem.clone().unwrap();
        assert!(why.contains("looks like a secret"), "{why}");
        assert!(!format!("{pr:?}").contains(&secret));
        let click = w
            .core
            .pull_request_open(&w.owner, pr.proposal.id, &pr.proposal.head_commit)
            .await;
        assert!(click.is_err(), "a click sends it no more than the app does");
    };
    w.agent_will(hidden.clone());
    let new = w.task("Write notes").await;
    held(new).await;
    assert!(w.pulls().is_empty() && w.pushed(&w.origin()).is_empty());

    w.agent_will(json!({"files": {"hello.txt": "one\n"}, "say": "Hello."}));
    let open = w.task("Say hello").await;
    let before = w.prepared(open).await.proposal;
    assert_eq!(before.state, ProposalState::Open);
    w.agent_will(hidden);
    w.sent_back(open).await;
    held(open).await;
    assert_eq!(
        git(&w.origin(), &["rev-parse", &before.branch]),
        before.head_commit
    );
    assert_eq!(w.pulls().len(), 1);
}

#[tokio::test]
async fn an_emergency_stop_halfway_and_a_refusal_leave_it_prepared() {
    let w = world(true).await;
    let cell = Arc::new(OnceLock::new());
    assert!(cell.set(w.core.clone()).is_ok());
    w.hosted.lock().unwrap().stop = Some(cell);
    w.agent_will(json!({"files": {"hello.txt": "one\n"}, "say": "Hello."}));
    let id = w.task("Say hello").await;
    let pr = w.prepared(id).await;
    assert_eq!(pr.proposal.state, ProposalState::Ready);
    assert!(pr.proposal.problem.unwrap().contains("emergency stop"));
    assert!(w.pulls().is_empty());
    w.core.set_emergency_stop(false).await.unwrap();

    // GitHub says no: the reason is kept, and the button tries again.
    w.hosted.lock().unwrap().refuse = Some(403);
    assert!(
        w.core
            .pull_request_open(&w.owner, pr.proposal.id, &pr.proposal.head_commit)
            .await
            .is_err()
    );
    let pr = w.prepared(id).await;
    assert_eq!(pr.proposal.state, ProposalState::Ready);
    assert!(pr.proposal.problem.unwrap().contains("not accessible"));
    w.hosted.lock().unwrap().refuse = None;
    let done = w
        .core
        .pull_request_open(&w.owner, pr.proposal.id, &pr.proposal.head_commit)
        .await
        .unwrap();
    assert_eq!(
        (done.proposal.state, done.proposal.problem),
        (ProposalState::Open, None)
    );
}

/// The agent is done, the project's checks run: Stop ends the check, starts
/// no other, and nothing leaves this computer.
#[tokio::test]
async fn a_stop_during_a_check_sends_nothing() {
    let w = world_with(true, &["shell.run"]).await;
    let (beats, files) = w.endless_checks().await;
    w.agent_will(json!({"files": files, "say": "Hello."}));
    let (core, first) = (w.core.clone(), beats[0].clone());
    let owner = tokio::spawn(async move {
        while !first.exists() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        press_stop(&core).await;
    });
    let id = w.task("Say hello").await;
    let said = w.said(id).await;
    let pr = w.prepared(id).await;
    let body = &pr.proposal.body;
    assert!(owner.is_finished(), "the check never ran: {said}\n{body}");
    assert!(said.contains("The run was stopped"), "{said}");
    assert_eq!(pr.proposal.state, ProposalState::Ready, "{pr:?}");
    assert_eq!(body.matches("the work was stopped").count(), 2, "{body}");
    assert!(!beats[1].exists(), "no check starts after a Stop");
    assert!(w.pulls().is_empty() && w.pushed(&w.origin()).is_empty());
    // The prepared one is still the owner's to open.
    w.core
        .pull_request_open(&w.owner, pr.proposal.id, &pr.proposal.head_commit)
        .await
        .unwrap();
    assert_eq!(w.pulls().len(), 1);
}

/// What the owner declined could be in a script that a check starts.
#[tokio::test]
async fn no_check_runs_after_a_refused_request() {
    let w = world_with(true, &["shell.run"]).await;
    let (beats, files) = w.endless_checks().await;
    w.agent_will(json!({
        "files": files, "denied_command": "deploy --prod", "say": "Wrote a test.",
    }));
    let id = w.task("Write a test").await;
    let said = w.said(id).await;
    assert!(said.contains("The project's checks were skipped"), "{said}");
    let pr = w.prepared(id).await;
    assert_eq!(pr.proposal.state, ProposalState::Open, "{pr:?}");
    let pulls = w.pulls();
    let body = pulls[0]["body"].as_str().unwrap();
    assert_eq!(body.matches("requests were not allowed").count(), 2);
    assert!(!body.contains("deploy --prod"), "{body}");
    assert!(beats.iter().all(|b| !b.exists()));
}

/// Without a check plan: Stop while it is being sent keeps back every step
/// that is not done yet.
#[tokio::test]
async fn a_stop_without_checks_keeps_the_pull_request_back() {
    let w = world(true).await;
    // After the push, before a pull request is opened.
    w.hosted.lock().unwrap().stop_work = Some(("/pulls?", w.core.clone()));
    w.agent_will(json!({"files": {"hello.txt": "one\n"}, "say": "Hello."}));
    let id = w.task("Say hello").await;
    let pr = w.prepared(id).await;
    assert_eq!(pr.proposal.state, ProposalState::Ready, "{pr:?}");
    let problem = pr.proposal.problem.unwrap();
    assert!(problem.contains("the work was stopped"), "{problem}");
    assert!(w.pulls().is_empty());

    // Before the push: its pull request is open, and there is new work.
    let w = world(true).await;
    w.agent_will(json!({"files": {"hello.txt": "one\n"}, "say": "Hello."}));
    let id = w.task("Say hello").await;
    let branch = w.pushed(&w.origin()).remove(0);
    let sent = git(&w.origin(), &["rev-parse", &branch]);
    w.hosted.lock().unwrap().stop_work = Some(("/pulls/1", w.core.clone()));
    w.agent_will(json!({"files": {"hello.txt": "two\n"}, "say": "Again."}));
    w.sent_back(id).await;
    let pr = w.prepared(id).await;
    assert_eq!(pr.proposal.state, ProposalState::Ready, "{pr:?}");
    let problem = pr.proposal.problem.unwrap();
    assert!(problem.contains("the work was stopped"), "{problem}");
    assert_eq!(git(&w.origin(), &["rev-parse", &branch]), sent);
}

#[tokio::test]
async fn a_protected_name_is_never_pushed() {
    let w = world(true).await;
    // After the work folder was made, its branch name becomes protected.
    w.agent_will(json!({"files": {}, "say": "Nothing yet."}));
    let id = w.task("Say hello").await;
    let repo = w.repo.parse().unwrap();
    let mut settings = w.core.git.get_repository(repo).await.unwrap();
    settings.policy.protected_branches.push("**".into());
    settings.policy.allow_direct_push = true;
    w.core.git.update_repository(&settings).await.unwrap();
    w.agent_will(json!({"files": {"hello.txt": "one\n"}, "say": "Hello."}));
    w.sent_back(id).await;
    assert!(w.pulls().is_empty() && w.pushed(&w.origin()).is_empty());
    assert!(w.said(id).await.contains("not a branch of the task's own"));
}

/// Git follows a Windows junction, so the files behind one could reach
/// GitHub: those the agent left lying, and those it committed itself.
#[cfg(windows)]
#[tokio::test]
async fn files_behind_a_junction_never_reach_the_pull_request() {
    let w = world(true).await;
    w.agent_will(json!({"files": {"hello.txt": "one\n"}, "say": "First."}));
    let id = w.task("Say hello").await;
    let folder = w.work_folder(id).await;
    let outside = w.dir.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("private.txt"), "private").unwrap();
    let link = |name: &str| {
        let out = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(folder.join(name))
            .arg(&outside)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    link("committed");
    git(&folder, &["add", "--all"]);
    git(&folder, &["commit", "-q", "-m", "by the agent"]);
    let stored = git(&folder, &["ls-files", "committed"]);
    assert_eq!(stored, "committed/private.txt", "git follows it");
    link("lying");

    w.agent_will(json!({"files": {"hello.txt": "two\n"}, "say": "Second."}));
    w.sent_back(id).await;
    let said = w.said(id).await;
    assert!(
        said.contains("outside the work folder: committed, lying."),
        "{said}"
    );
    let branch = w.prepared(id).await.proposal.branch;
    let files = git(&w.origin(), &["ls-tree", "-r", "--name-only", &branch]);
    assert_eq!(files, "README.md\ndev.txt\nhello.txt");
    assert_eq!(
        git(&w.origin(), &["show", &format!("{branch}:hello.txt")]),
        "two"
    );
}

#[tokio::test]
async fn a_click_opens_only_the_work_that_was_shown() {
    let w = world(false).await;
    w.agent_will(json!({"files": {"hello.txt": "one\n"}, "say": "First."}));
    let id = w.task("Say hello").await;
    let shown = w.prepared(id).await.proposal;
    // More work arrives while the owner still looks at the first.
    w.agent_will(json!({"files": {"hello.txt": "two\n"}, "say": "Second."}));
    w.sent_back(id).await;
    let newer = w.prepared(id).await;
    assert_eq!(newer.proposal.id, shown.id);
    assert_ne!(newer.proposal.head_commit, shown.head_commit);
    let refused = w
        .core
        .pull_request_open(&w.owner, shown.id, &shown.head_commit)
        .await;
    assert!(matches!(&refused, Err(CoreError::Conflict(why)) if why.contains("newer work")));
    assert!(w.pulls().is_empty() && w.pushed(&w.origin()).is_empty());
    assert_eq!(w.prepared(id).await, newer);

    let opened = w
        .core
        .pull_request_open(&w.owner, shown.id, &newer.proposal.head_commit)
        .await
        .unwrap();
    assert_eq!(opened.proposal.state, ProposalState::Open);
    assert_eq!(w.pulls().len(), 1);
}

#[tokio::test]
async fn a_forks_pull_request_goes_to_the_original() {
    let w = world(true).await;
    let upstream = w.dir.path().join("upstream.git");
    git(
        w.dir.path(),
        &["clone", "-q", "--bare", "origin.git", "upstream.git"],
    );
    let named = ("up/widgets".to_string(), upstream.clone());
    w.hosted.lock().unwrap().repos.push(named);
    // In the test the original is on disk; its address is the host's.
    git(
        &w.dir.path().join("clone"),
        &["remote", "add", "upstream", &upstream.display().to_string()],
    );
    w.core
        .repo_sync_settings_set(
            &w.owner,
            &w.repo,
            SettingsPatch {
                mode: Some(RemoteMode::Fork {
                    upstream_remote: "upstream".into(),
                    upstream_url: Some(format!("{}/up/widgets.git", w.web)),
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    w.agent_will(json!({"files": {"hello.txt": "one\n"}, "say": "Hello."}));
    let id = w.task("Say hello").await;
    let pr = w.prepared(id).await;
    assert_eq!(pr.proposal.state, ProposalState::Open, "{pr:?}");
    let hosted = w.hosted.lock().unwrap().pulls.clone();
    assert_eq!(hosted[0].0, "up/widgets");
    assert_eq!(hosted[0].1["label"], format!("acme:{}", pr.proposal.branch));
    assert_eq!(w.pushed(&w.origin()).len(), 1);
    assert!(w.pushed(&upstream).is_empty());
}

const NOTES: &str = "Adds the notes people asked for.";

/// Bob works on the app's own engine: he changes a file on his branch,
/// pushes it and asks for a pull request into `base`.
async fn engine_task(w: &World, base: Option<&str>, summary: &str, about: &str) -> TaskId {
    let account = w
        .core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Mock".into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: Some(1),
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    let mut open = json!({ "summary": summary });
    if let Some(base) = base {
        open["base"] = json!(base);
    }
    let steps = json!([
        {"tool": "git_branch", "arguments": {"action": "start", "name": "bob/notes"}},
        {"tool": "fs_write", "arguments": {"path": "worktrees/clone/bob-notes/NOTES.md", "content": "# Notes\n"}},
        {"tool": "git_commit", "arguments": {"message": "Add notes", "all": true}},
        {"tool": "git_push", "arguments": {}},
        {"tool": "git_open_pull_request", "arguments": open},
        {"text": "The notes are in."},
    ]);
    let script = aai_app::mock_script_from_json(&steps.to_string()).unwrap();
    w.core.install_scripted_mock(script).await;
    w.core.gateway.discover_models(account.id).await.unwrap();
    let mut hire = NewEmployee::new(w.company, "Bob", "Developer", RoleKind::Specialist);
    hire.profile.tool_permissions = ["fs.read", "fs.write", "git"].map(String::from).to_vec();
    let bob = w.core.admin_hire_employee(&w.owner, hire).await.unwrap().id;
    let tasks = w.core.owner_tasks();
    let mut new = NewTask::new(w.company, "Add notes");
    new.description = about.into();
    new.status = Some(TaskStatus::Ready);
    let id = tasks.create_task(new).await.unwrap().id;
    tasks.assign(id, bob).await.unwrap();
    w.core.start_task_work(id).await.unwrap();
    w.idle().await;
    id
}

#[tokio::test]
async fn the_engines_employees_open_into_the_work_branch_without_asking() {
    let w = world(true).await;
    let id = engine_task(&w, None, NOTES, "").await;
    let pulls = w.pulls();
    assert_eq!(pulls.len(), 1, "{}", w.transcript(id).await);
    assert_eq!(pulls[0]["base"]["ref"], "dev");
    assert_eq!(w.pushed(&w.origin()), vec!["bob/notes".to_string()]);
    // It started from the work branch.
    assert_eq!(git(&w.origin(), &["show", "bob/notes:dev.txt"]), "dev");
}

#[tokio::test]
async fn the_engines_employees_ask_where_the_owner_did_not_allow_it() {
    // Only prepared pull requests: the push waits for the owner.
    let w = world(false).await;
    engine_task(&w, None, NOTES, "").await;
    assert!(w.pulls().is_empty() && w.pushed(&w.origin()).is_empty());

    // Allowed, but not into another branch than the work branch.
    let w = world(true).await;
    let id = engine_task(&w, Some("main"), NOTES, "").await;
    let all = w.transcript(id).await;
    assert!(w.pulls().is_empty(), "{all}");
    assert_eq!(w.pushed(&w.origin()), vec!["bob/notes"], "{all}");
}

/// The owner's permission does not cover text that holds a secret.
#[tokio::test]
async fn the_engines_employees_ask_before_sending_a_secret() {
    let w = world(true).await;
    let secret = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
    let id = engine_task(&w, None, &format!("Try it with {secret}"), "").await;
    assert!(w.pulls().is_empty(), "{}", w.said(id).await);
    assert_eq!(w.pushed(&w.origin()), vec!["bob/notes".to_string()]);
    let task = w.core.tasks.get_task(id).await.unwrap();
    assert_eq!(task.status, TaskStatus::Waiting, "{}", w.said(id).await);
}

/// Where only a part of the changes was allowed, the work may be half done:
/// it waits for the owner. Where none was, nothing is prepared, whatever an
/// earlier run left in the folder.
#[tokio::test]
async fn work_with_refused_changes_is_never_sent_by_itself() {
    let w = world(true).await;
    w.agent_will(json!({
        "files": {"half.txt": "one\n"}, "denied": ["../other.txt"], "say": "Half of it.",
    }));
    let id = w.task("Change two files").await;
    let pr = w.prepared(id).await;
    assert_eq!(pr.proposal.state, ProposalState::Ready, "{pr:?}");
    assert!(w.said(id).await.contains("Some changes were not allowed"));
    assert!(w.pulls().is_empty() && w.pushed(&w.origin()).is_empty());

    // A failed run leaves a file; the next one may change nothing at all.
    w.agent_will(json!({"files": {"left.txt": "x\n"}, "say": "Oops.", "exit": 3}));
    let id = w.task("Change nothing").await;
    w.agent_will(json!({"files": {}, "denied": ["../other.txt"], "say": "Done."}));
    w.core.start_task_work(id).await.unwrap();
    w.idle().await;
    let runs = w.core.engine.store().list_for_task(id).await.unwrap();
    assert_eq!(runs.len(), 2, "{}", w.said(id).await);
    assert!(w.core.task_pull_requests(id).await.unwrap().is_empty());
    assert!(w.pulls().is_empty() && w.pushed(&w.origin()).is_empty());
}

/// How the app marks a task that an automation made.
fn by_automation() -> String {
    format!(
        "Created by automation \"Nightly\" ({}{}?run=r&depth=1).",
        aai_workforce::AUTOMATION_ORIGIN_PREFIX,
        uuid::Uuid::now_v7()
    )
}

/// It could publish what it just read, with nobody watching.
#[tokio::test]
async fn work_an_automation_started_is_never_sent_by_itself() {
    let w = world(true).await;
    engine_task(&w, None, NOTES, &by_automation()).await;
    assert!(w.pulls().is_empty() && w.pushed(&w.origin()).is_empty());

    // An outside agent: the owner's own task goes out, the automation's waits.
    let w = world(true).await;
    w.agent_will(json!({"files": {"hello.txt": "one\n"}, "say": "Hello."}));
    w.task("Say hello").await;
    assert_eq!(w.pulls().len(), 1);
    w.agent_will(json!({"files": {"news.txt": "read\n"}, "say": "The news."}));
    let id = w.task_about("Collect the news", &by_automation()).await;
    let pr = w.prepared(id).await;
    assert_eq!(pr.proposal.state, ProposalState::Ready, "{pr:?}");
    assert!(w.said(id).await.contains("An automation started this work"));
    assert_eq!((w.pulls().len(), w.pushed(&w.origin()).len()), (1, 1));
    w.core
        .pull_request_open(&w.owner, pr.proposal.id, &pr.proposal.head_commit)
        .await
        .unwrap();
    assert_eq!(w.pulls().len(), 2, "a person's click sends it");
}

/// The owner's choice does not reach work an automation started: it may read
/// on there, and what it read stays here.
#[tokio::test]
async fn an_automations_employee_reads_but_neither_pushes_nor_opens() {
    let w = world(true).await;
    let id = engine_task(&w, None, NOTES, "").await;
    let sent = (
        w.pulls().len(),
        git(&w.origin(), &["rev-parse", "bob/notes"]),
    );
    assert_eq!(sent.0, 1, "{}", w.transcript(id).await);
    let store = w.core.engine.store();
    let before = store.list_for_task(id).await.unwrap();

    // The same branch and repository, now as an automation's work.
    aai_storage::sqlx::query("UPDATE tasks SET description = ? WHERE id = ?")
        .bind(by_automation())
        .bind(id.to_string())
        .execute(w.core.db.pool())
        .await
        .unwrap();
    let steps = json!([
        {"tool": "fs_read", "arguments": {"path": "worktrees/clone/bob-notes/NOTES.md"}},
        {"tool": "git_push", "arguments": {}},
        {"tool": "git_open_pull_request", "arguments": {"summary": NOTES}},
        {"text": "I could only read."},
    ]);
    let script = aai_app::mock_script_from_json(&steps.to_string()).unwrap();
    w.core.install_scripted_mock(script).await;
    w.sent_back(id).await;
    let mut decided = Vec::new();
    for run in store.list_for_task(id).await.unwrap() {
        if before.iter().all(|b| b.id != run.id) {
            decided.extend(w.core.tools.audit().for_run(run.id).await.unwrap());
        }
    }
    let decided: Vec<_> = decided
        .iter()
        .map(|r| (r.tool.as_str(), serde_json::to_value(r.decision).unwrap()))
        .collect();
    assert_eq!(
        decided,
        [
            ("fs.read", json!("allowed")),
            ("git.push", json!("denied_policy")),
            ("git.open_pull_request", json!("denied_policy")),
        ],
        "{}",
        w.transcript(id).await
    );
    assert_eq!(
        (
            w.pulls().len(),
            git(&w.origin(), &["rev-parse", "bob/notes"])
        ),
        sent
    );
}

/// What the page says about pushing and opening a pull request, against what
/// the gatekeeper recorded for Bob's calls.
#[tokio::test]
async fn the_page_says_when_employees_push_without_asking() {
    use aai_app::unasked::{Answer, Reason};
    use aai_core::ApprovalPolicy;
    for (itself, policy, answer, reason, decision) in [
        (
            false,
            ApprovalPolicy::AskForHighRisk,
            Answer::Asks,
            Reason::Policy,
            "approval_required",
        ),
        (
            false,
            ApprovalPolicy::AllowWithinLimits,
            Answer::Alone,
            Reason::Routine,
            "allowed",
        ),
        (
            true,
            ApprovalPolicy::AskForHighRisk,
            Answer::Depends,
            Reason::RepositoryChoice,
            "allowed",
        ),
    ] {
        let w = world(itself).await;
        let mut rules = w.core.org.get_company(w.company).await.unwrap().policy;
        rules.approval_policy = policy;
        let patch = CompanyPatch {
            policy: Some(rules),
            ..Default::default()
        };
        w.core.org.update_company(w.company, patch).await.unwrap();
        let id = engine_task(&w, None, NOTES, "").await;
        let staff = w.core.org.list_employees(w.company, false).await.unwrap();
        let bob = staff.iter().find(|e| e.name == "Bob").unwrap().id;
        let view = w.core.unasked_view(bob).await.unwrap();
        let runs = w.core.engine.store().list_for_task(id).await.unwrap();
        let mut recorded = Vec::new();
        for run in runs {
            recorded.extend(w.core.tools.audit().for_run(run.id).await.unwrap());
        }
        for (line, tool) in [
            ("git_push", "git.push"),
            ("git_pull_request", "git.open_pull_request"),
        ] {
            let shown = view
                .groups
                .iter()
                .flat_map(|g| &g.lines)
                .find(|l| l.key == line)
                .unwrap();
            assert_eq!(
                (shown.answer, shown.reason),
                (answer, reason),
                "{line} {itself} {policy:?}"
            );
            let real = recorded.iter().find(|r| r.tool == tool);
            let Some(real) = real else {
                // Bob waits for the push before he gets to the pull request.
                assert_eq!((line, decision), ("git_pull_request", "approval_required"));
                continue;
            };
            let real = serde_json::to_value(real.decision).unwrap();
            assert_eq!(real, decision, "{line} {itself} {policy:?}");
        }
    }
}

/// The files come from git: those already committed, and those the agent did
/// not mention, too.
#[tokio::test]
async fn the_review_shows_what_an_outside_agent_changed() {
    let w = world(false).await;
    w.agent_will(json!({"files": {"hello.txt": "one\ntwo\n"}, "say": "Nothing changed."}));
    let id = w.task("Say hello").await;
    let folder = w.work_folder(id).await;
    std::fs::write(folder.join("dev.txt"), "dev\nmore\n").unwrap();
    std::fs::write(folder.join("new.txt"), "new\n").unwrap();
    std::fs::write(folder.join("logo.bin"), [0u8, 1, 2]).unwrap();
    std::fs::remove_file(folder.join("README.md")).unwrap();

    let item = w.review(id).await;
    assert!(item.problems.is_empty(), "{:?}", item.problems);
    assert!(!item.diff.files_unknown);
    let mut seen: Vec<_> = item.diff.files.iter().collect();
    seen.sort_by(|a, b| a.path.cmp(&b.path));
    let short: Vec<_> = seen
        .iter()
        .map(|f| (f.path.as_str(), f.kind, f.lines_changed))
        .collect();
    assert_eq!(
        short,
        [
            ("README.md", ChangeKind::Deleted, Some(1)),
            ("dev.txt", ChangeKind::Modified, Some(1)),
            ("hello.txt", ChangeKind::Created, Some(2)),
            ("logo.bin", ChangeKind::Created, None),
            ("new.txt", ChangeKind::Created, Some(1)),
        ]
    );
    let text = |n: usize| match &seen[n].diff {
        Some(Diff::Text { unified }) => unified.clone(),
        other => panic!("{other:?}"),
    };
    assert!(text(1).contains("\n+more\n"), "{}", text(1));
    assert!(text(2).ends_with("+one\n+two\n"), "{}", text(2));
    assert!(text(4).ends_with("@@ -0,0 +1,1 @@\n+new\n"), "{}", text(4));
    assert!(matches!(seen[3].diff, Some(Diff::Summary { .. })));
    assert!(item.risk.level > RiskLevel::Low, "{:?}", item.risk);
    let factor = RiskFactor::OutsideAgent { count: 5 };
    assert!(item.risk.reasons.iter().any(|r| r.factor == factor));

    // The same files are the same item, and another content is not.
    assert_eq!(w.review(id).await.fingerprint, item.fingerprint);
    for (file, content) in [
        ("new.txt", "now"),
        ("logo.bin", "\0\0\0"),
        ("dev.txt", "x\n"),
    ] {
        let before = w.review(id).await.fingerprint;
        std::fs::write(folder.join(file), content).unwrap();
        assert_ne!(w.review(id).await.fingerprint, before, "{file}");
    }
    let refused = w
        .core
        .review_inbox_complete(&w.owner, id, &item.fingerprint, vec![])
        .await;
    assert!(matches!(refused, Err(CoreError::Conflict(_))));
}

#[tokio::test]
async fn an_outside_agents_files_that_cannot_be_read_are_unknown() {
    let w = world(false).await;
    w.agent_will(json!({"files": {"hello.txt": "one\n"}, "say": "Done."}));
    let id = w.task("Say hello").await;
    let folder = w.work_folder(id).await;
    std::fs::remove_file(folder.join(".git")).unwrap();
    std::fs::write(folder.join(".git"), "gitdir: nowhere\n").unwrap();

    let item = w.review(id).await;
    assert!(item.diff.files_unknown && item.diff.files.is_empty());
    assert!(!item.problems.is_empty());
    assert!(item.risk.level > RiskLevel::Low, "{:?}", item.risk);
    let reasons = &item.risk.reasons;
    assert!(reasons.iter().any(|r| r.factor == RiskFactor::FilesUnknown));
}
