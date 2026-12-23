//! Service layer: accounts and tokens, policy enforcement at commit / push /
//! pull-request time, pull-request modes, the auto-merge gate and traceability.

mod support;

use aai_core::id::{EmployeeId, ProjectId, TaskId};
use aai_git::local::{PushOptions, Repo};
use aai_git::policy::{KeywordRule, RepoPolicy, Rule};
use aai_git::pr::{PrMode, ProposalState, TemplateVars, Templates, TracePrState};
use aai_git::provider::{MergeStrategy, NewRelease, ProviderKind, RepoQuery};
use aai_git::service::*;
use aai_git::{
    ConnectedRepo, DefaultProviderFactory, GitError, GitService, MemoryTokenStore, TokenStore,
};
use aai_storage::Db;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use support::{Fake, TOKEN, cli, dump_git_tables, fake_github, ident, init_repo, pull, write};

struct Fixture {
    tmp: tempfile::TempDir,
    db: Db,
    fake: Fake,
    tokens: Arc<MemoryTokenStore>,
    service: GitService,
    /// Local clone with `origin` pointing at a bare repository in the temp dir.
    local: Repo,
    dir: PathBuf,
}

async fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let git = cli(tmp.path());
    let origin = tmp.path().join("origin.git");
    git.init_bare(&origin, "main").await.unwrap();
    let dir = tmp.path().join("widgets");
    let local = init_repo(&git, &dir).await;
    local
        .add_remote("origin", &origin.to_string_lossy())
        .await
        .unwrap();
    local
        .push(
            "origin",
            "main",
            &PushOptions {
                set_upstream: true,
                ..PushOptions::default()
            },
        )
        .await
        .unwrap();

    let db = Db::open_in_memory().await.unwrap();
    let fake = fake_github().await;
    let tokens = Arc::new(MemoryTokenStore::default());
    let providers = Arc::new(DefaultProviderFactory::new(tokens.clone()).unwrap());
    let service = GitService::new(&db, tokens.clone(), providers, git);
    Fixture {
        tmp,
        db,
        fake,
        tokens,
        service,
        local,
        dir,
    }
}

impl Fixture {
    async fn account(&self) -> aai_git::GitAccount {
        self.service
            .connect_account(NewGitAccount {
                provider: ProviderKind::GitHub,
                display_name: "Work".into(),
                base_url: Some(self.fake.base()),
                token: TOKEN.into(),
            })
            .await
            .unwrap()
    }

    async fn connect(&self, mode: PrMode, policy: RepoPolicy) -> ConnectedRepo {
        let account = self.account().await;
        self.service
            .connect_repository(NewConnectedRepo {
                account_id: Some(account.id),
                company_id: None,
                project_id: Some(ProjectId::new()),
                owner: "Acme".into(),
                name: "Widgets".into(),
                default_branch: None,
                local_path: Some(self.dir.clone()),
                pr_mode: mode,
                merge_strategy: MergeStrategy::Squash,
                policy,
                templates: Templates::default(),
            })
            .await
            .unwrap()
    }

    /// Create `branch` from main with one committed file, via the service.
    async fn work_branch(
        &self,
        repo: &ConnectedRepo,
        branch: &str,
        file: &str,
        content: &str,
    ) -> String {
        self.local
            .create_and_switch(branch, Some("main"))
            .await
            .unwrap();
        write(&self.dir, file, content);
        self.local.add_all().await.unwrap();
        self.service
            .commit(
                repo,
                &self.dir,
                "Implement the change",
                &ident("Ada Lovelace"),
            )
            .await
            .unwrap()
            .commit
    }
}

fn vars(task: TaskId) -> TemplateVars {
    TemplateVars {
        task_id: Some(task),
        title: "Fix crash on save".into(),
        employee: "Ada Lovelace".into(),
        employee_id: Some(EmployeeId::new()),
        issue_number: Some(7),
        summary: "Guards the empty buffer.".into(),
    }
}

fn denied_rules(err: GitError, operation: &str) -> Vec<Rule> {
    match err {
        GitError::PolicyDenied {
            operation: op,
            report,
        } => {
            assert_eq!(op, operation);
            assert!(!report.allowed);
            report.violations.iter().map(|v| v.rule).collect()
        }
        other => panic!("expected a policy denial, got {other:?}"),
    }
}

#[tokio::test]
async fn tokens_live_in_the_token_store_never_in_the_database() {
    let f = fixture().await;
    let account = f.account().await;
    assert_eq!(account.login.as_deref(), Some("octo-owner"));
    assert!(account.has_token);
    assert_eq!(
        f.tokens.get(&account.token_ref()).unwrap().as_deref(),
        Some(TOKEN)
    );
    assert_eq!(account.token_ref(), format!("git-account:{}", account.id));

    let repo = f.connect(PrMode::AutoPr, RepoPolicy::default()).await;
    // Canonical casing from the provider, default branch looked up.
    assert_eq!(
        (
            repo.owner.as_str(),
            repo.name.as_str(),
            repo.default_branch.as_str()
        ),
        ("acme", "widgets", "main")
    );

    let dump = dump_git_tables(&f.db).await;
    assert!(dump.contains("git-account:"), "the reference is stored");
    assert!(!dump.contains(TOKEN), "the token must never be persisted");
    assert!(!serde_json::to_string(&account).unwrap().contains(TOKEN));

    // Multiple accounts and several repositories per project.
    assert_eq!(f.service.list_accounts().await.unwrap().len(), 2);
    let project = repo.project_id.unwrap();
    assert_eq!(
        f.service
            .list_project_repositories(project)
            .await
            .unwrap()
            .len(),
        1
    );
    let remote = f
        .service
        .list_remote_repositories(account.id, &RepoQuery::default())
        .await
        .unwrap();
    assert_eq!(remote.items.len(), 3);

    // The same repository cannot be connected twice on one account.
    let dup = f
        .service
        .connect_repository(NewConnectedRepo {
            account_id: repo.account_id,
            company_id: None,
            project_id: None,
            owner: "acme".into(),
            name: "widgets".into(),
            default_branch: None,
            local_path: None,
            pr_mode: PrMode::Manual,
            merge_strategy: MergeStrategy::Merge,
            policy: RepoPolicy::default(),
            templates: Templates::default(),
        })
        .await;
    assert!(matches!(dup, Err(GitError::Conflict(_))), "{dup:?}");

    // Removing an account removes its token and cascades to its repositories.
    assert!(
        f.service
            .remove_account(repo.account_id.unwrap())
            .await
            .unwrap()
    );
    assert!(matches!(
        f.service.get_repository(repo.id).await,
        Err(GitError::NotFound { .. })
    ));
    assert!(
        f.tokens
            .get(&format!("git-account:{}", repo.account_id.unwrap()))
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn a_rejected_token_leaves_nothing_behind() {
    let f = fixture().await;
    let bad = "ghp_badbadbadbadbadbadbadbadbadbadbadbad1";
    let err = f
        .service
        .connect_account(NewGitAccount {
            provider: ProviderKind::GitHub,
            display_name: "x".into(),
            base_url: Some(f.fake.base()),
            token: bad.into(),
        })
        .await
        .unwrap_err();
    assert!(matches!(err, GitError::Auth(_)));
    assert!(!format!("{err} {err:?}").contains(bad));
    assert!(f.service.list_accounts().await.unwrap().is_empty());
    assert!(!dump_git_tables(&f.db).await.contains(bad));

    // Providers that are not implemented say so instead of pretending.
    for kind in [
        ProviderKind::GitLab,
        ProviderKind::Gitea,
        ProviderKind::Bitbucket,
    ] {
        let r = f
            .service
            .connect_account(NewGitAccount {
                provider: kind,
                display_name: "x".into(),
                base_url: None,
                token: "t".into(),
            })
            .await;
        assert!(matches!(r, Err(GitError::Unsupported(_))), "{kind:?}");
    }

    // Forgejo has no default server: without an address nothing is kept.
    let r = f
        .service
        .connect_account(NewGitAccount {
            provider: ProviderKind::Forgejo,
            display_name: "x".into(),
            base_url: None,
            token: "t".into(),
        })
        .await;
    assert!(matches!(r, Err(GitError::Invalid(_))), "{r:?}");
    assert!(f.service.list_accounts().await.unwrap().is_empty());

    // Rotating to a bad token keeps the working one.
    let account = f.account().await;
    assert!(matches!(
        f.service
            .rotate_token(account.id, ProviderKind::GitHub, bad)
            .await,
        Err(GitError::Auth(_))
    ));
    assert_eq!(
        f.tokens.get(&account.token_ref()).unwrap().as_deref(),
        Some(TOKEN)
    );

    // A token entered for another provider is refused before it is sent.
    let err = f
        .service
        .rotate_token(account.id, ProviderKind::Forgejo, "0123456789abcdef")
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            GitError::ProviderMismatch {
                account: ProviderKind::GitHub,
                requested: ProviderKind::Forgejo
            }
        ),
        "{err:?}"
    );
    assert_eq!(err.kind(), "provider_mismatch");
    assert_eq!(
        f.tokens.get(&account.token_ref()).unwrap().as_deref(),
        Some(TOKEN)
    );
}

#[tokio::test]
async fn commits_are_refused_when_the_policy_forbids_them() {
    let f = fixture().await;
    let policy = RepoPolicy {
        blocked_paths: vec!["infra/**".into()],
        blocked_keywords: vec![KeywordRule {
            exclude_paths: vec!["docs/**".into()],
            ..KeywordRule::substring("DO-NOT-SHIP")
        }],
        ..RepoPolicy::default()
    };
    let repo = f.connect(PrMode::AutoPr, policy).await;
    let ada = ident("Ada Lovelace");
    let head_before = f.local.head_commit().await.unwrap();

    // Direct commit to the protected default branch.
    write(&f.dir, "src/a.rs", "fn a() {}\n");
    f.local.add_all().await.unwrap();
    assert_eq!(
        denied_rules(
            f.service
                .commit(&repo, &f.dir, "on main", &ada)
                .await
                .unwrap_err(),
            "commit"
        ),
        vec![Rule::ProtectedBranch]
    );

    f.local
        .create_and_switch("aai/ada/work", None)
        .await
        .unwrap();

    // Blocked path.
    write(&f.dir, "infra/prod.tf", "resource {}\n");
    f.local.add_all().await.unwrap();
    assert_eq!(
        denied_rules(
            f.service
                .commit(&repo, &f.dir, "infra", &ada)
                .await
                .unwrap_err(),
            "commit"
        ),
        vec![Rule::BlockedPath]
    );
    f.local.unstage(&["infra/prod.tf"]).await.unwrap();
    std::fs::remove_dir_all(f.dir.join("infra")).unwrap();

    // A credential in the diff. The error names the file, not the value.
    let secret = format!("ghp_{}", "Zx9Yw8Vu7".repeat(4));
    write(
        &f.dir,
        "src/config.rs",
        &format!("pub const TOKEN: &str = \"{secret}\";\n"),
    );
    f.local.add_all().await.unwrap();
    let err = f
        .service
        .commit(&repo, &f.dir, "config", &ada)
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("src/config.rs") && !format!("{err} {err:?}").contains(&secret),
        "{err}"
    );
    assert_eq!(denied_rules(err, "commit"), vec![Rule::SecretDetected]);
    write(
        &f.dir,
        "src/config.rs",
        "pub fn token() -> String { std::env::var(\"TOKEN\").unwrap_or_default() }\n",
    );

    // Blocked keyword, but the excluded docs path may mention it.
    write(&f.dir, "src/b.rs", "// DO-NOT-SHIP debugging aid\n");
    f.local.add_all().await.unwrap();
    assert_eq!(
        denied_rules(
            f.service
                .commit(&repo, &f.dir, "kw", &ada)
                .await
                .unwrap_err(),
            "commit"
        ),
        vec![Rule::BlockedKeyword]
    );
    std::fs::remove_file(f.dir.join("src/b.rs")).unwrap();
    write(
        &f.dir,
        "docs/policy.md",
        "Never leave DO-NOT-SHIP markers in code.\n",
    );
    f.local.add_all().await.unwrap();

    // Nothing was committed by any refused attempt.
    assert_eq!(f.local.head_commit().await.unwrap(), head_before);

    // The clean change goes through, under the employee's identity, and is traced.
    let done = f
        .service
        .commit(&repo, &f.dir, "Add config and docs", &ada)
        .await
        .unwrap();
    assert_eq!(done.branch, "aai/ada/work");
    assert!(done.report.allowed);
    assert_eq!(
        f.local.log("HEAD", 1).await.unwrap()[0].author_name,
        "Ada Lovelace"
    );
    let trace = f
        .service
        .trace()
        .for_branch(repo.id, "aai/ada/work")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(trace.commits, vec![done.commit]);
}

#[tokio::test]
async fn pushes_respect_protection_and_never_force_without_permission() {
    let f = fixture().await;
    let repo = f.connect(PrMode::AutoPr, RepoPolicy::default()).await;
    f.work_branch(
        &repo,
        "aai/ada/feature",
        "src/feature.rs",
        "pub fn feature() {}\n",
    )
    .await;

    // Direct push to the protected branch: refused before git runs.
    assert_eq!(
        denied_rules(
            f.service
                .push(&repo, &f.dir, "main", false)
                .await
                .unwrap_err(),
            "push"
        ),
        vec![Rule::ProtectedBranch]
    );
    // Force: refused unless the policy allows it.
    assert_eq!(
        denied_rules(
            f.service
                .push(&repo, &f.dir, "aai/ada/feature", true)
                .await
                .unwrap_err(),
            "push"
        ),
        vec![Rule::ForcePush]
    );

    // A normal push of the work branch succeeds.
    assert!(
        f.service
            .push(&repo, &f.dir, "aai/ada/feature", false)
            .await
            .unwrap()
            .allowed
    );
    assert_eq!(
        f.local.rev_parse("origin/aai/ada/feature").await.unwrap(),
        f.local.rev_parse("aai/ada/feature").await.unwrap()
    );

    // Work committed behind the service's back is still inspected at push time.
    let secret = format!("ghp_{}", "Qw3Er4Ty5".repeat(4));
    write(
        &f.dir,
        "src/leak.rs",
        &format!("const K: &str = \"{secret}\";\n"),
    );
    f.local.add_all().await.unwrap();
    f.local
        .commit("sneaky", &ident("Ada Lovelace"))
        .await
        .unwrap();
    assert_eq!(
        denied_rules(
            f.service
                .push(&repo, &f.dir, "aai/ada/feature", false)
                .await
                .unwrap_err(),
            "push"
        ),
        vec![Rule::SecretDetected]
    );
    assert_ne!(
        f.local.rev_parse("origin/aai/ada/feature").await.unwrap(),
        f.local.rev_parse("aai/ada/feature").await.unwrap(),
        "the leak was not pushed"
    );

    // With force allowed by policy, protected branches still cannot be forced.
    let mut lax = repo.clone();
    lax.policy.allow_force_push = true;
    lax.policy.allow_direct_push = true;
    lax.policy.secret_detection.enabled = false;
    f.service.update_repository(&lax).await.unwrap();
    assert_eq!(
        denied_rules(
            f.service
                .push(&lax, &f.dir, "main", true)
                .await
                .unwrap_err(),
            "push"
        ),
        vec![Rule::ForcePush]
    );
    assert!(
        f.service
            .push(&lax, &f.dir, "aai/ada/feature", true)
            .await
            .is_ok()
    );

    // The token never reached the repository's configuration.
    let config = std::fs::read_to_string(f.dir.join(".git/config")).unwrap();
    assert!(
        !config.contains(TOKEN) && !config.contains("extraheader"),
        "{config}"
    );
}

#[tokio::test]
async fn manual_mode_prepares_and_waits_auto_pr_opens() {
    let f = fixture().await;
    let mut repo = f.connect(PrMode::Manual, RepoPolicy::default()).await;
    let mut opened = f.service.subscribe_pull_requests_opened();
    let task = TaskId::new();
    let commit = f
        .work_branch(
            &repo,
            "aai/ada/fix-crash",
            "src/fix.rs",
            "pub fn fix() {}\n",
        )
        .await;
    let request = PullRequestRequest {
        workdir: f.dir.clone(),
        head: "aai/ada/fix-crash".into(),
        base: None,
        vars: vars(task),
        draft: false,
        labels: vec!["aai".into()],
        reviewers: vec!["grace".into()],
    };

    // Manual: a description is prepared; nothing is created on the provider.
    let PullRequestOutcome::Prepared { draft, report } = f
        .service
        .open_pull_request(&repo, request.clone(), None)
        .await
        .unwrap()
    else {
        panic!("manual mode must not open a PR")
    };
    assert!(report.allowed);
    assert_eq!(
        (
            draft.title.as_str(),
            draft.head.as_str(),
            draft.base.as_str()
        ),
        ("Fix crash on save", "aai/ada/fix-crash", "main")
    );
    assert!(
        draft.body.contains("Guards the empty buffer.")
            && draft.body.contains(&task.to_string())
            && draft.body.contains("Ada Lovelace")
            && draft.body.ends_with("Closes #7")
    );
    assert_eq!(f.fake.count("POST", "/pulls"), 0);
    assert!(
        opened.try_recv().is_err(),
        "a prepared draft is not an opened PR"
    );
    let trace = f
        .service
        .trace()
        .for_branch(repo.id, "aai/ada/fix-crash")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            trace.pr_state,
            trace.pr_number,
            trace.task_id,
            trace.issue_number
        ),
        (Some(TracePrState::DraftPrepared), None, Some(task), Some(7))
    );
    // It is kept with its commit and files, so a person can open it.
    let prepared = f
        .service
        .proposals()
        .for_branch(repo.id, "aai/ada/fix-crash")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (prepared.state, prepared.task_id, prepared.pr_number),
        (ProposalState::Ready, Some(task), None)
    );
    assert_eq!(prepared.head_commit, commit);
    assert_eq!(prepared.files.len(), 1);
    assert_eq!(prepared.files[0].path, "src/fix.rs");

    // AutoPr: the pull request is created from the templates.
    repo.pr_mode = PrMode::AutoPr;
    f.service.update_repository(&repo).await.unwrap();
    let PullRequestOutcome::Opened { pull_request, .. } = f
        .service
        .open_pull_request(&repo, request.clone(), None)
        .await
        .unwrap()
    else {
        panic!("auto_pr must open a PR")
    };
    assert_eq!(pull_request.number, 100);
    let prepared = f
        .service
        .proposals()
        .for_branch(repo.id, "aai/ada/fix-crash")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (prepared.state, prepared.pr_number),
        (ProposalState::Open, Some(100))
    );
    let notice = opened.try_recv().expect("an opened PR is announced");
    assert_eq!(
        (
            notice.repository_id,
            notice.number,
            notice.head.as_str(),
            notice.base.as_str(),
            notice.task_id
        ),
        (repo.id, 100, "aai/ada/fix-crash", "main", Some(task))
    );
    let sent = &f.fake.writes_to("POST", "/widgets/pulls")[0];
    assert_eq!(
        (
            sent["title"].as_str(),
            sent["head"].as_str(),
            sent["base"].as_str(),
            sent["draft"].as_bool()
        ),
        (
            Some("Fix crash on save"),
            Some("aai/ada/fix-crash"),
            Some("main"),
            Some(false)
        )
    );
    assert!(sent["body"].as_str().unwrap().contains("Closes #7"));
    assert_eq!(
        f.fake.writes_to("POST", "/pulls/100/requested_reviewers"),
        vec![json!({"reviewers": ["grace"]})]
    );

    // Traceability: task → branch → commit → PR.
    let by_task = f.service.trace().for_task(task).await.unwrap();
    assert_eq!(by_task.len(), 1);
    assert_eq!(
        (
            by_task[0].branch.as_str(),
            by_task[0].commits.clone(),
            by_task[0].pr_number,
            by_task[0].pr_state
        ),
        (
            "aai/ada/fix-crash",
            vec![commit],
            Some(100),
            Some(TracePrState::Open)
        )
    );
    assert_eq!(
        f.service
            .trace()
            .for_pull_request(repo.id, 100)
            .await
            .unwrap()
            .unwrap()
            .id,
        by_task[0].id
    );

    // Invalid requests.
    let same = PullRequestRequest {
        head: "main".into(),
        ..request.clone()
    };
    assert!(matches!(
        f.service.open_pull_request(&repo, same, None).await,
        Err(GitError::Invalid(_))
    ));
    f.local.create_branch("empty", Some("main")).await.unwrap();
    let empty = PullRequestRequest {
        head: "empty".into(),
        ..request
    };
    assert!(
        matches!(f.service.open_pull_request(&repo, empty, None).await, Err(GitError::Invalid(m)) if m.contains("no changes"))
    );
}

#[tokio::test]
async fn pull_requests_are_refused_on_policy_violations() {
    let f = fixture().await;
    let policy = RepoPolicy {
        require_tests: true,
        max_changed_files: Some(1),
        ..RepoPolicy::default()
    };
    let repo = f.connect(PrMode::AutoPr, policy).await;
    f.work_branch(
        &repo,
        "aai/ada/untested",
        "src/new.rs",
        "pub fn new_thing() {}\n",
    )
    .await;
    let request = PullRequestRequest {
        workdir: f.dir.clone(),
        head: "aai/ada/untested".into(),
        base: Some("main".into()),
        vars: vars(TaskId::new()),
        draft: false,
        labels: vec![],
        reviewers: vec![],
    };
    assert_eq!(
        denied_rules(
            f.service
                .open_pull_request(&repo, request.clone(), None)
                .await
                .unwrap_err(),
            "pull request"
        ),
        vec![Rule::RequireTests]
    );
    assert_eq!(f.fake.count("POST", "/pulls"), 0);

    // Adding a test fixes that, but now two files changed and the limit is one.
    write(&f.dir, "tests/new.rs", "#[test]\nfn works() {}\n");
    f.local.add_all().await.unwrap();
    f.service
        .commit(&repo, &f.dir, "Add test", &ident("Ada Lovelace"))
        .await
        .unwrap();
    assert_eq!(
        denied_rules(
            f.service
                .open_pull_request(&repo, request, None)
                .await
                .unwrap_err(),
            "pull request"
        ),
        vec![Rule::MaxChangedFiles]
    );
    assert_eq!(f.fake.count("POST", "/pulls"), 0);
}

/// A pushed work branch plus a matching open PR (#5) on the fake provider.
async fn pr_fixture(mode: PrMode, policy: RepoPolicy) -> (Fixture, ConnectedRepo, String) {
    let f = fixture().await;
    let repo = f.connect(mode, policy).await;
    let sha = f
        .work_branch(&repo, "aai/ada/fix", "src/fix.rs", "pub fn fix() {}\n")
        .await;
    f.service
        .push(&repo, &f.dir, "aai/ada/fix", false)
        .await
        .unwrap();
    f.service
        .trace()
        .link_branch(repo.id, "aai/ada/fix", &aai_git::pr::BranchLink::default())
        .await
        .unwrap();
    f.service
        .trace()
        .set_pull_request(
            repo.id,
            "aai/ada/fix",
            Some(5),
            Some("https://example.test/pull/5"),
            TracePrState::Open,
        )
        .await
        .unwrap();
    {
        let mut s = f.fake.lock();
        s.pulls = vec![pull(5, "aai/ada/fix", &sha, "main")];
        s.statuses = vec![json!({"context": "ci/test", "state": "success"})];
        s.reviews = vec![
            json!({"user": {"login": "grace"}, "state": "APPROVED", "body": "", "commit_id": sha, "submitted_at": support::ts(support::T0)}),
        ];
        s.branch_protected = true;
        s.protection_detail = Some((
            200,
            json!({"required_status_checks": {"strict": false, "contexts": ["ci/test"]}, "required_pull_request_reviews": {"required_approving_review_count": 1}}),
        ));
    }
    (f, repo, sha)
}

fn merge_policy() -> RepoPolicy {
    RepoPolicy {
        allow_automatic_merge: true,
        required_checks: vec!["ci/test".into()],
        ..RepoPolicy::default()
    }
}

#[tokio::test]
async fn auto_merge_merges_only_when_everything_holds() {
    let (f, repo, sha) = pr_fixture(PrMode::AutoMerge, merge_policy()).await;
    let outcome = f.service.try_auto_merge(&repo, 5, None).await.unwrap();
    let AutoMergeOutcome::Merged {
        sha: merged_sha,
        readiness,
    } = outcome
    else {
        panic!("expected a merge, got {outcome:?}")
    };
    assert!(readiness.ready && readiness.blockers.is_empty());
    assert!(merged_sha.is_some());
    // Pinned to the assessed head commit, using the repository's strategy.
    assert_eq!(
        f.fake.writes_to("PUT", "/pulls/5/merge"),
        vec![json!({"merge_method": "squash", "sha": sha})]
    );

    // Traceability through merge and release.
    let trace = f
        .service
        .trace()
        .for_pull_request(repo.id, 5)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (trace.pr_state, trace.merge_commit.clone()),
        (Some(TracePrState::Merged), merged_sha)
    );
    assert!(trace.merged_at.is_some() && trace.commits == vec![sha]);
    let release = f
        .service
        .create_release(
            &repo,
            &NewRelease {
                tag_name: "v1.0.1".into(),
                body: "Fixes".into(),
                ..NewRelease::default()
            },
            &[5],
        )
        .await
        .unwrap();
    assert_eq!(release.tag_name, "v1.0.1");
    assert_eq!(
        f.service
            .trace()
            .for_pull_request(repo.id, 5)
            .await
            .unwrap()
            .unwrap()
            .release_tag
            .as_deref(),
        Some("v1.0.1")
    );
    assert_eq!(
        f.service
            .trace()
            .for_repository(repo.id, 10)
            .await
            .unwrap()
            .len(),
        1
    );

    // A second attempt does not merge again: the PR is no longer open.
    let again = f.service.try_auto_merge(&repo, 5, None).await.unwrap();
    assert!(
        matches!(again, AutoMergeOutcome::NotReady(r) if r.blockers.iter().any(|b| b.contains("already merged")))
    );
    assert_eq!(f.fake.count("PUT", "/pulls/5/merge"), 1);
}

async fn assert_not_merged(f: &Fixture, repo: &ConnectedRepo, mode: Option<PrMode>, needle: &str) {
    match f.service.try_auto_merge(repo, 5, mode).await.unwrap() {
        AutoMergeOutcome::NotReady(r) => assert!(
            r.blockers.iter().any(|b| b.contains(needle)),
            "no blocker containing {needle:?}: {:?}",
            r.blockers
        ),
        other => panic!("must not merge ({needle}), got {other:?}"),
    }
    assert_eq!(
        f.fake.count("PUT", "/pulls/5/merge"),
        0,
        "the merge endpoint must not be called"
    );
}

#[tokio::test]
async fn auto_merge_never_merges_failing_unreviewed_or_unconfigured_work() {
    // Failing check.
    let (f, repo, sha) = pr_fixture(PrMode::AutoMerge, merge_policy()).await;
    f.fake.lock().statuses = vec![json!({"context": "ci/test", "state": "failure"})];
    assert_not_merged(&f, &repo, None, "check 'ci/test' failed").await;
    // Still running.
    f.fake.lock().statuses = vec![json!({"context": "ci/test", "state": "pending"})];
    assert_not_merged(&f, &repo, None, "still running").await;
    // Required check never reported.
    f.fake.lock().statuses = vec![];
    assert_not_merged(
        &f,
        &repo,
        None,
        "required check 'ci/test' has not been reported",
    )
    .await;
    f.fake.lock().statuses = vec![json!({"context": "ci/test", "state": "success"})];

    // No approval.
    f.fake.lock().reviews = vec![];
    assert_not_merged(&f, &repo, None, "0 of 1 required approving review").await;
    // Changes requested.
    f.fake.lock().reviews = vec![
        json!({"user": {"login": "grace"}, "state": "CHANGES_REQUESTED", "body": "", "commit_id": sha}),
    ];
    assert_not_merged(&f, &repo, None, "changes requested by grace").await;
    // Approval for an older commit.
    f.fake.lock().reviews = vec![
        json!({"user": {"login": "grace"}, "state": "APPROVED", "body": "", "commit_id": "0000000"}),
    ];
    assert_not_merged(&f, &repo, None, "0 of 1 required approving review").await;
    f.fake.lock().reviews = vec![
        json!({"user": {"login": "grace"}, "state": "APPROVED", "body": "", "commit_id": sha}),
    ];

    // Branch protection that cannot be read is not assumed to be satisfied.
    f.fake.lock().protection_detail = Some((
        403,
        json!({"message": "Resource not accessible by personal access token"}),
    ));
    assert_not_merged(&f, &repo, None, "rules cannot be read").await;
    f.fake.lock().protection_detail = Some((
        200,
        json!({"required_pull_request_reviews": {"required_approving_review_count": 2}}),
    ));
    assert_not_merged(&f, &repo, None, "1 of 2 required approving review").await;
    f.fake.lock().protection_detail = Some((200, json!({})));

    // The provider itself says blocked.
    f.fake.lock().pulls[0]["mergeable_state"] = json!("blocked");
    assert_not_merged(&f, &repo, None, "merge state 'blocked'").await;
    f.fake.lock().pulls[0]["mergeable_state"] = json!("clean");

    // Mode and policy gates.
    assert_not_merged(&f, &repo, Some(PrMode::AutoPr), "automatic merge needs").await;
    let mut no_auto = repo.clone();
    no_auto.policy.allow_automatic_merge = false;
    assert_not_merged(&f, &no_auto, None, "does not allow automatic merges").await;

    // With everything restored the very same PR merges: the blockers above were the only obstacle.
    assert!(matches!(
        f.service.try_auto_merge(&repo, 5, None).await.unwrap(),
        AutoMergeOutcome::Merged { .. }
    ));
}

/// A fine-grained token in a private repository: everything that can be read
/// passed and GitHub says "clean", but some results could not be read.
#[tokio::test]
async fn auto_merge_never_merges_with_unread_check_results() {
    let (f, repo, sha) = pr_fixture(PrMode::AutoMerge, merge_policy()).await;
    let path = |end: &str| {
        format!(
            "GET /repos/{}/{}/commits/{sha}/{end}",
            repo.owner, repo.name
        )
    };
    {
        let mut s = f.fake.lock();
        s.lacks = vec![path("check-runs")];
        s.runs = Some(vec![
            json!({"id": 1, "name": "CI", "head_sha": sha, "status": "completed", "conclusion": "success"}),
        ]);
        s.jobs = vec![json!({"name": "build", "status": "completed", "conclusion": "success"})];
        s.pulls[0]["mergeable_state"] = json!("clean");
    }
    assert_not_merged(&f, &repo, None, "check runs of other services").await;
    f.fake.lock().lacks = vec![path("status")];
    assert_not_merged(&f, &repo, None, "Commit statuses: read").await;
    // With every result readable the same pull request merges.
    f.fake.lock().lacks.clear();
    assert!(matches!(
        f.service.try_auto_merge(&repo, 5, None).await.unwrap(),
        AutoMergeOutcome::Merged { .. }
    ));
}

#[tokio::test]
async fn auto_merge_evaluates_the_real_pr_content_against_policy() {
    let (f, repo, _) = pr_fixture(PrMode::AutoMerge, merge_policy()).await;
    // A commit with a credential is pushed straight to the PR branch, bypassing the service.
    let secret = format!("ghp_{}", "Mn7Bv6Cx5".repeat(4));
    write(
        &f.dir,
        "src/leak.rs",
        &format!("const K: &str = \"{secret}\";\n"),
    );
    f.local.add_all().await.unwrap();
    let new_head = f.local.commit("sneaky", &ident("Mallory")).await.unwrap();
    f.local
        .push("origin", "aai/ada/fix", &PushOptions::default())
        .await
        .unwrap();
    {
        let mut s = f.fake.lock();
        s.pulls[0]["head"]["sha"] = json!(new_head);
        s.reviews = vec![
            json!({"user": {"login": "grace"}, "state": "APPROVED", "body": "", "commit_id": new_head}),
        ];
    }
    let assessment = f.service.assess_merge(&repo, 5, None).await.unwrap();
    assert!(!assessment.report.allowed);
    assert_not_merged(&f, &repo, None, "policy violation").await;

    // A PR whose head commit is unknown locally cannot be assessed - an error, never a merge.
    f.fake.lock().pulls[0]["head"]["sha"] = json!("1234567890123456789012345678901234567890");
    assert!(f.service.try_auto_merge(&repo, 5, None).await.is_err());
    assert_eq!(f.fake.count("PUT", "/pulls/5/merge"), 0);
}

#[tokio::test]
async fn a_provider_refusal_at_merge_time_is_an_error_not_a_success() {
    let (f, repo, _) = pr_fixture(PrMode::AutoMerge, merge_policy()).await;
    f.fake.lock().merge_response = Some((
        405,
        json!({"message": "Required status check \"ci/test\" is expected."}),
    ));
    assert!(matches!(
        f.service.try_auto_merge(&repo, 5, None).await,
        Err(GitError::Conflict(_))
    ));
    let trace = f
        .service
        .trace()
        .for_pull_request(repo.id, 5)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        trace.pr_state,
        Some(TracePrState::Open),
        "a refused merge is not recorded as merged"
    );
    let _ = &f.tmp;
}

// ---- what the app publishes itself -----------------------------------------------------

struct Stored(Result<&'static str, String>);

#[async_trait::async_trait]
impl aai_git::StoredCredentials for Stored {
    async fn stored(&self) -> Result<Arc<aai_security::KnownSecrets>, String> {
        let secret = self.0.clone()?;
        Ok(Arc::new(aai_security::KnownSecrets::new([secret])))
    }
}

#[tokio::test]
async fn what_the_app_publishes_itself_must_not_hold_a_secret() {
    let f = fixture().await;
    let repo = f.connect(PrMode::Manual, RepoPolicy::permissive()).await;
    let base = f.local.head_commit().await.unwrap();
    // Assembled at run time: no scanner should flag this file.
    let key = ["ghp_", "aB3dE5gH7jK9mN1pQ2rS4tU6vW8xY0zC1dEf"].concat();
    let odd = "plum7Harbour2Violet9Ostrich4Kettle";
    let clean = f.work_branch(&repo, "work", "a.txt", "fine\n").await;
    let with = |answer| {
        f.service
            .clone()
            .with_stored_credentials(Arc::new(Stored(answer)))
    };
    let service = with(Ok(odd));
    let check = async |commit: &str, texts: &[&str]| {
        service
            .check_leaving(&repo, &f.local, &base, commit, texts)
            .await
    };
    check(&clean, &["Add a", "Adds a."]).await.unwrap();
    for body in [format!("Test with {key}"), format!("Test with {odd}")] {
        let e = check(&clean, &["Add a", &body]).await.unwrap_err();
        let said = e.to_string();
        assert!(matches!(e, GitError::Forbidden(_)), "{said}");
        assert!(!said.contains(&body[10..22]), "{said}");
    }
    // Without the stored credentials the answer would be a guess.
    let blind = with(Err("locked".into()));
    let e = blind
        .check_leaving(&repo, &f.local, &base, &clean, &[])
        .await;
    assert!(e.is_err());

    // In a file, although this repository has no rule against it, and also
    // after a later commit took it out.
    write(&f.dir, "a.txt", &format!("{odd}\n"));
    f.local.add_all().await.unwrap();
    let held = f.local.commit("Add it", &ident("Ada")).await.unwrap();
    write(&f.dir, "a.txt", "fine\n");
    f.local.add_all().await.unwrap();
    f.local.commit("Remove it", &ident("Ada")).await.unwrap();
    let now = f.local.head_commit().await.unwrap();
    assert!(check(&now, &[]).await.is_err());
    // What the host already has is not published again.
    let held = f.local.rev_parse(&held).await.unwrap();
    service
        .check_leaving(&repo, &f.local, &held, &now, &[])
        .await
        .unwrap();
}
