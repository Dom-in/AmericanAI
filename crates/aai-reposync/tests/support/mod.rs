//! Real git repositories in a temp dir: a bare "remote", the managed clone
//! agents' worktrees come from, and an "outsider" clone that plays the owner
//! or another contributor pushing to the remote.
#![allow(dead_code)]

use aai_core::EventBus;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_git::local::{GitCli, Identity, PushOptions, Repo};
use aai_git::pr::{BranchLink, TemplateVars, TracePrState};
use aai_git::service::NewConnectedRepo;
use aai_git::worktree::NewWorktree;
use aai_git::{
    ConnectedRepo, DefaultProviderFactory, GitService, ManagedWorktree, MemoryTokenStore, PrMode,
    RepoPolicy, Templates, WorktreeManager,
};
use aai_reposync::{
    ApprovalTicket, CleanupApproval, OwnerNotice, PushRequest, RepoSync, RetargetRequest,
    RetargetResult, SettingsPatch, SyncGuard, SyncResult, TaskServiceRebaseTasks,
};
use aai_storage::Db;
use aai_tasks::TaskService;
use async_trait::async_trait;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct FakeGuard {
    pub stopped: AtomicBool,
    pub busy: Mutex<HashSet<String>>,
    pub needs_approval: AtomicBool,
    pub approvals: Mutex<Vec<PushRequest>>,
    pub notices: Mutex<Vec<OwnerNotice>>,
    pub cleanups: Mutex<Vec<CleanupApproval>>,
    pub cleanup_approved: AtomicBool,
}

#[async_trait]
impl SyncGuard for FakeGuard {
    fn emergency_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }
    async fn employee_paused(&self, _: EmployeeId) -> SyncResult<Option<String>> {
        Ok(None)
    }
    async fn worktree_busy(&self, w: &ManagedWorktree) -> SyncResult<Option<String>> {
        Ok(self
            .busy
            .lock()
            .unwrap()
            .contains(&w.branch)
            .then(|| "a run is using this worktree".to_string()))
    }
    async fn push_needs_approval(&self, _: &PushRequest) -> SyncResult<bool> {
        Ok(self.needs_approval.load(Ordering::SeqCst))
    }
    async fn request_push_approval(&self, p: &PushRequest) -> SyncResult<String> {
        self.approvals.lock().unwrap().push(p.clone());
        Ok("approval-1".into())
    }
    async fn notify_owner(&self, n: &OwnerNotice) -> SyncResult<()> {
        self.notices.lock().unwrap().push(n.clone());
        Ok(())
    }
    async fn retarget_pull_request(&self, _: &RetargetRequest) -> SyncResult<RetargetResult> {
        Ok(RetargetResult::Done)
    }
    async fn request_cleanup_approval(&self, c: &CleanupApproval) -> SyncResult<ApprovalTicket> {
        self.cleanups.lock().unwrap().push(c.clone());
        Ok(ApprovalTicket {
            id: "cleanup-approval-1".into(),
            approved: false,
        })
    }
    async fn approval_granted(&self, id: &str) -> SyncResult<bool> {
        Ok(id == "cleanup-approval-1" && self.cleanup_approved.load(Ordering::SeqCst))
    }
}

pub struct Fx {
    pub tmp: tempfile::TempDir,
    pub cli: GitCli,
    pub db: Db,
    pub git: GitService,
    pub guard: Arc<FakeGuard>,
    pub tasks: TaskService,
    pub sync: RepoSync,
    pub repo: ConnectedRepo,
    pub clone: Repo,
    pub outsider: Repo,
    pub worktrees: WorktreeManager,
    pub company: CompanyId,
    pub ada: EmployeeId,
    pub owner: aai_security::Actor,
}

/// A real owner session, as the application's session layer creates it.
pub async fn owner_session(db: &Db) -> aai_security::Actor {
    let security = aai_security::SecurityService::new(
        db.clone(),
        EventBus::default(),
        Arc::new(aai_security::MemoryKeyProvider::new()),
    );
    let authority = security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    authority.start_unlocked_session().await.unwrap().0.actor()
}

pub fn ident(name: &str) -> Identity {
    Identity::new(
        name,
        format!("{}@test.invalid", name.to_lowercase().replace(' ', "-")),
    )
}

pub fn write(dir: &Path, rel: &str, content: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, content).unwrap();
}

pub async fn commit(repo: &Repo, rel: &str, content: &str, msg: &str) -> String {
    write(repo.dir(), rel, content);
    repo.add_all().await.unwrap();
    repo.commit(msg, &ident("Someone")).await.unwrap()
}

pub async fn push(repo: &Repo, branch: &str) {
    let opts = PushOptions {
        set_upstream: true,
        ..PushOptions::default()
    };
    repo.push("origin", branch, &opts).await.unwrap();
}

/// `None` (with a message) when git is not installed.
pub async fn fixture(policy: RepoPolicy) -> Option<Fx> {
    let tmp = tempfile::tempdir().unwrap();
    let cli = GitCli::new().hermetic(tmp.path().join("no-global-gitconfig"));
    if cli.version().await.is_err() {
        eprintln!("SKIPPED: git is not installed; repository sync tests need a git executable");
        return None;
    }
    let origin = tmp.path().join("origin.git");
    cli.init_bare(&origin, "main").await.unwrap();
    let url = origin.to_string_lossy().into_owned();

    let clone_dir = tmp.path().join("clone");
    let clone = cli.init(&clone_dir, "main").await.unwrap();
    commit(&clone, "README.md", "# widgets\n", "initial").await;
    commit(
        &clone,
        "src/lib.rs",
        "pub fn one() -> u32 {\n    1\n}\n",
        "lib",
    )
    .await;
    clone.add_remote("origin", &url).await.unwrap();
    push(&clone, "main").await;
    clone.fetch("origin", None).await.unwrap();

    let outsider_dir = tmp.path().join("outsider");
    let outsider = cli.init(&outsider_dir, "scratch").await.unwrap();
    outsider.add_remote("origin", &url).await.unwrap();
    outsider.fetch("origin", None).await.unwrap();
    outsider
        .create_and_switch("main", Some("origin/main"))
        .await
        .unwrap();

    let db = Db::open_in_memory().await.unwrap();
    let tokens = Arc::new(MemoryTokenStore::default());
    let providers = Arc::new(DefaultProviderFactory::new(tokens.clone()).unwrap());
    let git = GitService::new(&db, tokens, providers, cli.clone());
    let repo = git
        .connect_repository(NewConnectedRepo {
            account_id: None,
            company_id: None,
            project_id: None,
            owner: "acme".into(),
            name: "widgets".into(),
            default_branch: Some("main".into()),
            local_path: Some(clone_dir.clone()),
            pr_mode: PrMode::AutoPr,
            merge_strategy: aai_git::provider::MergeStrategy::Squash,
            policy,
            templates: Templates::default(),
        })
        .await
        .unwrap();

    let company = CompanyId::new();
    sqlx::query("INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, 'Acme', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')")
        .bind(company.to_string())
        .execute(db.pool())
        .await
        .unwrap();
    let ada = add_employee(&db, company, "Ada").await;
    let owner = owner_session(&db).await;
    let tasks = TaskService::new(db.clone(), EventBus::new(256));
    let guard = Arc::new(FakeGuard::default());
    let sink = Arc::new(TaskServiceRebaseTasks::new(
        tasks.clone(),
        db.pool().clone(),
    ));
    let sync = RepoSync::new(&db, git.clone(), guard.clone(), sink);
    let worktrees =
        WorktreeManager::new(db.pool().clone(), cli.clone(), tmp.path().join("worktrees"));
    Some(Fx {
        tmp,
        cli,
        db,
        git,
        guard,
        tasks,
        sync,
        repo,
        clone,
        outsider,
        worktrees,
        company,
        ada,
        owner,
    })
}

pub async fn add_employee(db: &Db, company: CompanyId, name: &str) -> EmployeeId {
    let id = EmployeeId::new();
    sqlx::query(
        "INSERT INTO employees (id, company_id, name, title, role_kind, status, created_at)
         VALUES (?, ?, ?, 'Engineer', 'specialist', 'active', '2026-01-01T00:00:00Z')",
    )
    .bind(id.to_string())
    .bind(company.to_string())
    .bind(name)
    .execute(db.pool())
    .await
    .unwrap();
    id
}

impl Fx {
    /// Select the repository and tick "Keep up to date".
    pub async fn keep_up_to_date(&self) {
        self.sync
            .set_settings(
                self.repo.id,
                SettingsPatch {
                    selected_for_agents: Some(true),
                    keep_up_to_date: Some(true),
                    ..SettingsPatch::default()
                },
                &self.owner,
            )
            .await
            .unwrap();
    }

    /// An agent worktree on `branch` from `main` (the default branch, as the
    /// app asks for it; here the same commit as `origin/main`) with one commit
    /// touching `file` (none when empty). `employee: None` makes it the owner's.
    pub async fn agent_branch(
        &self,
        branch: &str,
        employee: Option<EmployeeId>,
        file: &str,
    ) -> (ManagedWorktree, Repo) {
        let w = self
            .worktrees
            .create(NewWorktree {
                repo_root: self.clone.dir().to_path_buf(),
                repository_id: Some(self.repo.id),
                base_ref: "main".into(),
                vars: TemplateVars {
                    task_id: Some(TaskId::new()),
                    title: "Work".into(),
                    employee: "Ada".into(),
                    employee_id: employee,
                    ..TemplateVars::default()
                },
                branch: Some(branch.into()),
            })
            .await
            .unwrap();
        let wt = self.cli.open(&w.path).await.unwrap();
        if !file.is_empty() {
            commit(&wt, file, &format!("{branch} change\n"), "agent work").await;
        }
        (w, wt)
    }

    /// Push the branch through the service and record an open PR.
    pub async fn open_pr(&self, w: &ManagedWorktree, number: u64) {
        self.git
            .push(&self.repo, &w.path, &w.branch, false)
            .await
            .unwrap();
        let link = BranchLink {
            task_id: w.task_id,
            employee_id: w.employee_id,
            issue_number: None,
            base_branch: Some("main".into()),
        };
        self.git
            .trace()
            .link_branch(self.repo.id, &w.branch, &link)
            .await
            .unwrap();
        self.git
            .trace()
            .set_pull_request(
                self.repo.id,
                &w.branch,
                Some(number),
                None,
                TracePrState::Open,
            )
            .await
            .unwrap();
    }

    /// Someone moves `main` on the remote, touching `file`.
    pub async fn advance_main(&self, file: &str, content: &str) -> String {
        self.outsider.fetch("origin", None).await.unwrap();
        self.outsider.switch("main").await.unwrap();
        self.outsider
            .merge("origin/main", &Default::default())
            .await
            .unwrap();
        let sha = commit(&self.outsider, file, content, "upstream change").await;
        push(&self.outsider, "main").await;
        sha
    }

    pub async fn remote_sha(&self, branch: &str) -> Option<String> {
        self.outsider.fetch("origin", None).await.unwrap();
        self.outsider
            .rev_parse(&format!("refs/remotes/origin/{branch}"))
            .await
            .ok()
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.tmp.path().join(rel)
    }
}

pub fn force_policy() -> RepoPolicy {
    RepoPolicy {
        allow_force_push: true,
        ..RepoPolicy::default()
    }
}
