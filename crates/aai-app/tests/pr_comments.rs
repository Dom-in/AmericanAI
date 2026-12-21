//! Settings for tasks from review comments, through the application: who may
//! change and who may read them. GitHub is a loopback stand-in that knows one
//! user.

use aai_app::AppCore;
use aai_app::repos::ci::CommentSettings;
use aai_core::CoreError;
use aai_core::id::{CompanyId, ProjectId};
use aai_git::{
    AccountStore, AuthKind, ConnectedRepo, GitAccount, GitAccountId, ProviderKind, RepoStore,
    RepositoryId,
};
use aai_org::NewCompany;
use aai_security::{
    Actor, AuditOutcome, AuditQuery, CompanyScope, NewCredential, NewUser, Role, Secret,
    SessionAuthority,
};
use aai_tasks::NewProject;
use chrono::Utc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Answers `GET /users/ann`; everything else is a 404.
async fn github() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let mut head = Vec::new();
            let mut chunk = [0u8; 2048];
            while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                match sock.read(&mut chunk).await {
                    Ok(n) if n > 0 => head.extend_from_slice(&chunk[..n]),
                    _ => break,
                }
            }
            let (status, body) = if head.starts_with(b"GET /users/ann ") {
                (200, r#"{"login":"Ann","id":1,"type":"User"}"#)
            } else {
                (404, r#"{"message":"Not Found"}"#)
            };
            let answer = format!(
                "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(answer.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    });
    base
}

struct World {
    core: AppCore,
    authority: SessionAuthority,
    owner: Actor,
    company: CompanyId,
    other: CompanyId,
    /// In a project of `company`.
    repo: String,
    /// In no project.
    loose: String,
    _dir: tempfile::TempDir,
}

async fn repository(core: &AppCore, account: GitAccountId, project: Option<ProjectId>) -> String {
    let now = Utc::now();
    let repo = ConnectedRepo {
        id: RepositoryId::new(),
        account_id: Some(account),
        company_id: None,
        project_id: project,
        owner: "acme".into(),
        name: if project.is_some() { "app" } else { "loose" }.into(),
        default_branch: "dev".into(),
        local_path: None,
        pr_mode: Default::default(),
        merge_strategy: Default::default(),
        policy: Default::default(),
        templates: Default::default(),
        created_at: now,
        updated_at: now,
    };
    let store = RepoStore::new(core.db.pool().clone());
    store.insert(&repo).await.unwrap();
    repo.id.to_string()
}

const PASSWORD: &str = "a-long-Passw0rd";

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(PASSWORD.to_string())))
        .await
        .unwrap();
    let (session, _) = authority
        .login(boot.owner.id, &Secret::new(PASSWORD.to_string()))
        .await
        .unwrap();
    let mut ids = Vec::new();
    for name in ["Bank", "Farm"] {
        let c = core.org.create_company(NewCompany::named(name)).await;
        ids.push(c.unwrap().id);
    }
    let project = core
        .owner_tasks()
        .create_project(NewProject::new(ids[0], "App"))
        .await
        .unwrap()
        .id;
    let now = Utc::now();
    let account = GitAccount {
        id: GitAccountId::new(),
        provider: ProviderKind::GitHub,
        display_name: "stand-in".into(),
        auth_kind: AuthKind::PersonalAccessToken,
        base_url: Some(github().await),
        login: None,
        has_token: true,
        enabled: true,
        created_at: now,
        updated_at: now,
    };
    let accounts = AccountStore::new(core.db.pool().clone());
    accounts.insert(&account).await.unwrap();
    core.git_tokens
        .set(&account.token_ref(), "stand-in-token")
        .unwrap();
    World {
        repo: repository(&core, account.id, Some(project)).await,
        loose: repository(&core, account.id, None).await,
        owner: session.actor(),
        company: ids[0],
        other: ids[1],
        authority,
        core,
        _dir: dir,
    }
}

impl World {
    async fn person(&self, name: &str, role: Role, company: CompanyId) -> Actor {
        let new = NewUser {
            display_name: name.into(),
            role,
            scope: CompanyScope::only([company]),
            credential: NewCredential::password(PASSWORD.to_string()),
        };
        let user = self.core.security.create_user(&self.owner, new);
        let id = user.await.unwrap().id;
        let password = Secret::new(PASSWORD.to_string());
        let login = self.authority.login(id, &password);
        login.await.unwrap().0.actor()
    }

    async fn saves(&self) -> usize {
        let q = AuditQuery {
            action: Some("pr_comments.settings.set".into()),
            outcome: Some(AuditOutcome::Allowed),
            ..Default::default()
        };
        let found = self.core.security.audit().query(&q).await.unwrap();
        found.entries.len()
    }
}

fn on(logins: &[&str]) -> CommentSettings {
    CommentSettings {
        enabled: true,
        max_fix_tasks: 2,
        reviewers: logins.iter().map(|s| s.to_string()).collect(),
    }
}

#[tokio::test]
async fn settings_are_owner_only_checked_and_audited() {
    let w = world().await;
    let read = || w.core.pr_comments_settings(&w.owner, &w.repo);
    assert!(!read().await.unwrap().enabled);
    let saved = w
        .core
        .pr_comments_settings_set(&w.owner, &w.repo, on(&["@ann", "Ann"]))
        .await
        .unwrap();
    assert_eq!(saved, on(&["Ann"]), "the name as GitHub writes it");
    let viewer = w.person("Vera", Role::Viewer, w.company).await;
    for (actor, settings) in [
        (&w.owner, on(&[])),
        (&w.owner, on(&["not a login"])),
        (&w.owner, on(&["ann", "nobody"])),
        (&viewer, on(&["ann"])),
        (&Actor::System, on(&["ann"])),
    ] {
        let refused = w
            .core
            .pr_comments_settings_set(actor, &w.repo, settings)
            .await;
        assert!(refused.is_err());
    }
    assert_eq!(read().await.unwrap(), saved);
    assert_eq!(w.saves().await, 1);
}

#[tokio::test]
async fn reading_needs_the_repositorys_company() {
    let w = world().await;
    let insider = w.person("Vera", Role::Viewer, w.company).await;
    let outsider = w.person("Otto", Role::Viewer, w.other).await;
    for (actor, repo) in [
        (&insider, &w.repo),
        (&w.owner, &w.repo),
        (&w.owner, &w.loose),
    ] {
        w.core.pr_comments_settings(actor, repo).await.unwrap();
        let status = w.core.pr_comments_status(actor, repo).await.unwrap();
        assert!(status.is_empty());
    }
    // A repository in no project is for people who may see every company.
    for (actor, repo) in [
        (&outsider, &w.repo),
        (&outsider, &w.loose),
        (&insider, &w.loose),
        (&Actor::System, &w.repo),
    ] {
        let settings = w.core.pr_comments_settings(actor, repo).await;
        assert!(matches!(settings, Err(CoreError::PermissionDenied(_))));
        let status = w.core.pr_comments_status(actor, repo).await;
        assert!(matches!(status, Err(CoreError::PermissionDenied(_))));
    }
}
