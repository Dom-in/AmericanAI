//! What a connected token reaches and may do, against the loopback GitHub.

mod support;

use RightState::{Granted, Missing, Unknown};
use aai_git::service::{NewGitAccount, RightState, TokenRight};
use aai_git::{
    DefaultProviderFactory, GitAccountId, GitCli, GitError, GitHubProvider, GitProvider,
    GitService, MemoryTokenStore, ProviderKind, RepoRef, TokenStore, token_ref,
};
use aai_storage::Db;
use serde_json::json;
use std::sync::Arc;
use support::{Fake, TOKEN, fake_github, repo_json};

struct Fx {
    fake: Fake,
    tokens: Arc<MemoryTokenStore>,
    service: GitService,
    account: GitAccountId,
}

async fn fx() -> Fx {
    let db = Db::open_in_memory().await.unwrap();
    let fake = fake_github().await;
    let tokens = Arc::new(MemoryTokenStore::default());
    let providers = Arc::new(DefaultProviderFactory::new(tokens.clone()).unwrap());
    let service = GitService::new(&db, tokens.clone(), providers, GitCli::new());
    let account = service
        .connect_account(NewGitAccount {
            provider: ProviderKind::GitHub,
            display_name: String::new(),
            base_url: Some(fake.base()),
            token: TOKEN.into(),
        })
        .await
        .unwrap();
    assert_eq!(account.display_name, "octo-owner");
    Fx {
        fake,
        tokens,
        service,
        account: account.id,
    }
}

impl Fx {
    async fn check(&self) -> (Option<String>, [RightState; 4]) {
        let a = self.service.account_access(self.account).await.unwrap();
        let of = |right: TokenRight| a.rights.iter().find(|r| r.right == right).unwrap().state;
        (
            a.tried_on.clone(),
            [
                of(TokenRight::Contents),
                of(TokenRight::PullRequests),
                of(TokenRight::Actions),
                of(TokenRight::Issues),
            ],
        )
    }
}

#[tokio::test]
async fn a_complete_token_passes_and_the_check_creates_nothing() {
    let f = fx().await;
    let (on, rights) = f.check().await;
    assert_eq!(on.as_deref(), Some("octo-owner/personal"));
    assert_eq!(rights, [Granted; 4]);
    // Both write requests were empty, so they could not have created anything.
    let writes = f.fake.lock().writes.clone();
    assert_eq!(writes.len(), 2);
    assert!(writes.iter().all(|(_, _, body)| *body == json!({})));
    assert!(f.fake.lock().pulls.is_empty());
}

#[tokio::test]
async fn each_missing_right_is_named() {
    let f = fx().await;
    f.fake.lock().lacks = vec![
        "POST /repos/octo-owner/personal/pulls".into(),
        "GET /repos/octo-owner/personal/actions/runs".into(),
        "GET /repos/octo-owner/personal/issues".into(),
    ];
    assert_eq!(f.check().await.1, [Granted, Missing, Missing, Missing]);
}

/// A public repository that was not chosen for the token refuses changes;
/// that must not hide the chosen one.
#[tokio::test]
async fn an_unchosen_public_repository_is_not_taken_for_a_missing_right() {
    let f = fx().await;
    {
        let mut s = f.fake.lock();
        s.repos = Some(vec![
            repo_json("octo-owner", "blog", false),
            repo_json("octo-owner", "chosen", false),
        ]);
        s.lacks = vec!["POST /repos/octo-owner/blog/git/refs".into()];
    }
    let (on, rights) = f.check().await;
    assert_eq!(on.as_deref(), Some("octo-owner/chosen"));
    assert_eq!(rights, [Granted; 4]);

    f.fake
        .lock()
        .lacks
        .push("POST /repos/octo-owner/chosen/git/refs".into());
    assert_eq!(f.check().await.1[0], Missing);
}

/// With more public repositories than are tried, refusals prove nothing.
#[tokio::test]
async fn too_many_refusals_to_try_them_all_stay_unknown() {
    let f = fx().await;
    {
        let mut s = f.fake.lock();
        let names: Vec<String> = (0..9).map(|n| format!("site{n}")).collect();
        s.repos = Some(
            names
                .iter()
                .map(|n| repo_json("octo-owner", n, false))
                .collect(),
        );
        s.lacks = names
            .iter()
            .map(|n| format!("POST /repos/octo-owner/{n}/git/refs"))
            .collect();
    }
    assert_eq!(f.check().await.1[0], Unknown);
    assert_eq!(f.fake.count("POST", "/git/refs"), 8);
}

#[tokio::test]
async fn nothing_to_try_or_an_unclear_answer_is_unknown() {
    let f = fx().await;
    f.fake.lock().repos = Some(Vec::new());
    assert_eq!(f.check().await, (None, [Unknown; 4]));

    let mut archived = repo_json("octo-owner", "old", true);
    archived["archived"] = json!(true);
    f.fake.lock().repos = Some(vec![archived]);
    assert_eq!(f.check().await, (None, [Unknown; 4]));

    // Another 403 (an organisation's sign-in rule) says nothing about the right.
    let provider = GitHubProvider::new(&f.fake.base(), TOKEN).unwrap();
    f.fake.fail_next(
        403,
        vec![],
        r#"{"message":"Resource protected by organization SAML enforcement."}"#,
    );
    let answer = provider
        .probe_right(&RepoRef::new("acme", "widgets"), TokenRight::Contents)
        .await;
    assert!(matches!(answer, Err(GitError::Forbidden(_))), "{answer:?}");
}

#[tokio::test]
async fn a_revoked_token_fails_the_check() {
    let f = fx().await;
    let revoked = "ghp_revokedrevokedrevokedrevokedrevoked1";
    f.tokens.set(&token_ref(f.account), revoked).unwrap();
    let e = f.service.account_access(f.account).await.unwrap_err();
    assert!(matches!(e, GitError::Auth(_)), "{e:?}");
    assert!(!e.to_string().contains("revokedrevoked"));
}

/// A failed replacement puts the old token back, also for a disabled account.
#[tokio::test]
async fn a_failed_replacement_keeps_the_old_token() {
    let f = fx().await;
    let newer = "ghp_newernewernewernewernewernewernewer1";
    assert!(f.service.rotate_token(f.account, newer).await.is_err());
    f.service
        .set_account_enabled(f.account, false)
        .await
        .unwrap();
    assert!(f.service.rotate_token(f.account, newer).await.is_err());
    let kept = f.tokens.get(&token_ref(f.account)).unwrap();
    assert_eq!(kept.as_deref(), Some(TOKEN));
}
