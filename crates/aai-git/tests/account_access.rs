//! What a connected token reaches and may do, against the loopback GitHub.

mod support;

use RightState::{Granted, Missing, Unknown};
use aai_git::service::{NewGitAccount, RightState, TokenRight};
use aai_git::{
    DefaultProviderFactory, GitAccountId, GitCli, GitError, GitHubProvider, GitProvider, GitResult,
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
    async fn check(&self) -> (Option<String>, [RightState; 5]) {
        let a = self.service.account_access(self.account).await.unwrap();
        let of = |right: TokenRight| a.rights.iter().find(|r| r.right == right).unwrap().state;
        (
            a.tried_on.clone(),
            [
                of(TokenRight::Contents),
                of(TokenRight::PullRequests),
                of(TokenRight::Actions),
                of(TokenRight::Issues),
                of(TokenRight::Statuses),
            ],
        )
    }
}

#[tokio::test]
async fn a_complete_token_passes_and_the_check_creates_nothing() {
    let f = fx().await;
    let (on, rights) = f.check().await;
    assert_eq!(on.as_deref(), Some("octo-owner/personal"));
    assert_eq!(rights, [Granted; 5]);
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
        "GET /repos/octo-owner/personal/commits/main/status".into(),
    ];
    assert_eq!(
        f.check().await.1,
        [Granted, Missing, Missing, Missing, Missing]
    );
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
    assert_eq!(rights, [Granted; 5]);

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
    assert_eq!(f.check().await, (None, [Unknown; 5]));

    let mut archived = repo_json("octo-owner", "old", true);
    archived["archived"] = json!(true);
    f.fake.lock().repos = Some(vec![archived]);
    assert_eq!(f.check().await, (None, [Unknown; 5]));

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
    assert!(
        f.service
            .rotate_token(f.account, ProviderKind::GitHub, newer)
            .await
            .is_err()
    );
    f.service
        .set_account_enabled(f.account, false)
        .await
        .unwrap();
    assert!(
        f.service
            .rotate_token(f.account, ProviderKind::GitHub, newer)
            .await
            .is_err()
    );
    let kept = f.tokens.get(&token_ref(f.account)).unwrap();
    assert_eq!(kept.as_deref(), Some(TOKEN));
}

/// The result is kept with its time; reading it again asks GitHub nothing.
#[tokio::test]
async fn the_last_check_is_kept_until_the_token_changes() {
    let f = fx().await;
    let saved = async || f.service.saved_account_access(f.account).await.unwrap();
    assert_eq!(saved().await, None);
    let checked = f.service.account_access(f.account).await.unwrap();
    let asked = f.fake.lock().requests.len();
    assert_eq!(saved().await, Some(checked));
    assert_eq!(f.fake.lock().requests.len(), asked);
    f.service
        .rotate_token(f.account, ProviderKind::GitHub, TOKEN)
        .await
        .unwrap();
    assert_eq!(saved().await, None);
}

/// Records every token written to the store.
#[derive(Default)]
struct Writes(MemoryTokenStore, std::sync::Mutex<Vec<String>>);

impl TokenStore for Writes {
    fn get(&self, reference: &str) -> GitResult<Option<String>> {
        self.0.get(reference)
    }
    fn set(&self, reference: &str, token: &str) -> GitResult<()> {
        self.1.lock().unwrap().push(token.into());
        self.0.set(reference, token)
    }
    fn delete(&self, reference: &str) -> GitResult<()> {
        self.0.delete(reference)
    }
}

/// An unchecked replacement never reaches the store, not even for a moment.
#[tokio::test]
async fn a_replacement_is_checked_before_it_is_stored() {
    let db = Db::open_in_memory().await.unwrap();
    let fake = fake_github().await;
    let tokens = Arc::new(Writes::default());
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
    let newer = "ghp_newernewernewernewernewernewernewer1";
    assert!(
        service
            .rotate_token(account.id, ProviderKind::GitHub, newer)
            .await
            .is_err()
    );
    assert_eq!(*tokens.1.lock().unwrap(), vec![TOKEN.to_string()]);
    service
        .rotate_token(account.id, ProviderKind::GitHub, TOKEN)
        .await
        .unwrap();
    assert_eq!(tokens.1.lock().unwrap().len(), 2);
}
