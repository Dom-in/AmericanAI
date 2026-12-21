//! Shared fixtures: a fake CLI spec, a git worktree, a gate, a test DB.
#![allow(dead_code)]

use aai_core::ApprovalPolicy;
use aai_core::id::{CompanyId, EmployeeId};
use aai_extagent::*;
use aai_storage::Db;
use async_trait::async_trait;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

pub const FAKE: &str = env!("CARGO_BIN_EXE_aai-extagent-fake-cli");
pub const KEY: &str = "sk-test-0123456789abcdef";

/// A spec for the fake CLI (a custom CLI, acknowledged by the "owner").
pub fn spec(id: &str, args: &[&str], format: OutputFormat) -> ExternalAgentSpec {
    let delivery = if args.iter().any(|a| a.contains("{prompt_file}")) {
        PromptDelivery::FileArgument
    } else {
        PromptDelivery::Stdin
    };
    ExternalAgentSpec {
        id: id.into(),
        display_name: format!("Fake {id}"),
        executable: FAKE.into(),
        args: args.iter().map(|s| s.to_string()).collect(),
        prompt_delivery: delivery,
        output_format: format,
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
            login: Some(LoginCommand {
                args: vec!["login".into()],
                instructions: "sign in".into(),
            }),
            status: None,
            key: Some(ApiKeyConfig {
                env_var: "FAKE_API_KEY".into(),
                secret_ref: "extagent.fake".into(),
            }),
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

/// `<tmp>/worktrees/w1`, a git repo with one commit on branch `base`.
/// Returns (tmp, root, worktree).
pub fn worktree() -> (tempfile::TempDir, PathBuf, Worktree) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("worktrees");
    let dir = root.join("w1");
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q"]);
    std::fs::write(dir.join("README.md"), "hello\n").unwrap();
    git(&dir, &["add", "README.md"]);
    commit(&dir, "init");
    git(&dir, &["branch", "base"]);
    let wt = Worktree::open(&dir, &root).unwrap();
    (tmp, root, wt)
}

pub fn git(dir: &Path, args: &[&str]) {
    let st = Command::new("git")
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(st.success(), "git {args:?}");
}

pub fn commit(dir: &Path, msg: &str) {
    git(
        dir,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            msg,
        ],
    );
}

pub struct Gate {
    pub stop: AtomicBool,
    pub company_paused: AtomicBool,
    pub paused: AtomicBool,
    pub permitted: AtomicBool,
    /// May change files.
    pub files: AtomicBool,
    pub trusted: AtomicBool,
    pub policy: Mutex<ApprovalPolicy>,
    /// What the spending limits answer.
    pub spend: Mutex<SpendCheck>,
}

impl Default for Gate {
    fn default() -> Self {
        Self {
            stop: AtomicBool::new(false),
            company_paused: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            permitted: AtomicBool::new(true),
            files: AtomicBool::new(true),
            trusted: AtomicBool::new(true),
            policy: Mutex::new(ApprovalPolicy::AskForHighRisk),
            spend: Mutex::new(SpendCheck::Allowed),
        }
    }
}

#[async_trait]
impl LaunchGate for Gate {
    fn emergency_stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }
    async fn company_paused(&self, _c: CompanyId) -> ExtResult<bool> {
        Ok(self.company_paused.load(Ordering::SeqCst))
    }
    async fn employee_paused(&self, _e: EmployeeId) -> ExtResult<bool> {
        Ok(self.paused.load(Ordering::SeqCst))
    }
    async fn employee_has_permission(&self, _e: EmployeeId, perm: &str) -> ExtResult<bool> {
        if perm == PERM_CHANGE_FILES {
            return Ok(self.files.load(Ordering::SeqCst));
        }
        assert_eq!(perm, PERM_EXTERNAL_AGENT);
        Ok(self.permitted.load(Ordering::SeqCst))
    }
    async fn approval_policy(&self, _e: EmployeeId) -> ExtResult<ApprovalPolicy> {
        Ok(*self.policy.lock().unwrap())
    }
    async fn repo_trusted(&self, _c: CompanyId, repository: &str) -> ExtResult<bool> {
        assert_eq!(repository, "repo-1");
        Ok(self.trusted.load(Ordering::SeqCst))
    }
    async fn spending(
        &self,
        _c: CompanyId,
        _e: EmployeeId,
        _launch_ref: &str,
        _run_tokens: Option<u64>,
    ) -> ExtResult<SpendCheck> {
        Ok(self.spend.lock().unwrap().clone())
    }
}

/// Single-connection in-memory database with all migrations.
pub async fn store() -> ExtAgentStore {
    ExtAgentStore::new(Db::open_in_memory().await.unwrap())
}

pub fn ctx(launch_ref: &str) -> LaunchContext {
    LaunchContext {
        company: CompanyId(uuid::Uuid::from_u128(1)),
        employee: EmployeeId(uuid::Uuid::from_u128(2)),
        launch_ref: launch_ref.into(),
        repository: "repo-1".into(),
        own_folder: None,
    }
}

pub fn request(spec_id: &str, wt: &Worktree, prompt: &str) -> RunRequest {
    RunRequest {
        context: ctx("run-1"),
        spec_id: spec_id.into(),
        worktree: wt.clone(),
        prompt: prompt.into(),
        model: None,
        effort: None,
        base_ref: Some("base".into()),
        cancel: CancellationToken::new(),
        permissions: None,
    }
}

/// Approve whatever the outcome asks for; panics if it is not a request.
pub async fn approve(store: &ExtAgentStore, outcome: &RunOutcome) {
    match outcome {
        RunOutcome::NeedsApproval { request } => {
            store.decide(&request.id, true).await.unwrap();
        }
        other => panic!("expected an approval request, got {other:?}"),
    }
}

pub fn finished(outcome: RunOutcome) -> ExternalRunReport {
    match outcome {
        RunOutcome::Finished(r) => *r,
        other => panic!("expected a finished run, got {other:?}"),
    }
}

pub fn denied(outcome: RunOutcome) -> String {
    match outcome {
        RunOutcome::Denied { reason } => reason,
        other => panic!("expected a denial, got {other:?}"),
    }
}
